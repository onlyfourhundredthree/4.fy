//! The drawer and the stage share the playback timeline and highlight settings.
use super::*;
use rust_glass::{
    text::TextLayout,
    widgets::scroll::{restore_scroll_offset, scroll_to},
};
use std::rc::Rc;
use sung::{look_of, looks, rest, rows, Row};

/// The player tells its position 40 times a second, which light that moves over a letter shows.
/// This goes on evenly in between.
fn clock(ui: &mut Ui, pos: u64, playing: bool) -> u64 {
    let (id, time) = (ui.make_id("clock"), ui.ctx.time);
    let ms = match ui.ctx.try_get::<(f64, f64)>(id) {
        Some((ms, at)) if playing => steady(ms, (time - at) * 1000., pos as f64),
        _ => pos as f64,
    };
    ui.ctx.set(id, (ms, time));
    ms as u64
}
fn steady(shown: f64, passed: f64, told: f64) -> f64 {
    let off = told - shown - passed;
    if off.abs() > 250. { told } else { (shown + passed + off * 0.12).max(shown) }
}

/// A line laid out, and how high it stands.
fn laid_line(ui: &mut Ui, words: &str, style: &TextStyle) -> (Rc<TextLayout>, f32) {
    let main = ui.layout_text(words, style);
    let height = main.size.y.max(style.size);
    (main, height)
}

/// Three dots that light up one after the other until the singing goes on.
fn dots(ui: &mut Ui, at: Vec2, size: f32, part: f32, shown: f32, dim: Color, still: bool) {
    let r = size * 0.14;
    for k in 0..3 {
        let x = (part * 3. - k as f32).clamp(0., 1.);
        let hop = if still { 0. } else { (x * std::f32::consts::PI).sin() };
        let c = at + vec2((k as f32 - 1.) * size * 0.46, -hop * size * 0.14);
        let r = r * (1. + hop * 0.22) * shown;
        ui.painter().fill(Rect::from_center_size(c, Vec2::splat(r * 2.)), r, dim.lerp(WHITE, x * x * (3. - 2. * x)).fade(shown))
    }
}

/// A card has room for this many lines.
pub const CARD_LINES: usize = 4;
/// A pick that was not drawn for longer than this many frames was left behind.
const LEFT: u64 = 3;
/// Height of the bar under lyrics whose lines are being picked.
const BAR: f32 = 44.;

/// Lines of a song's lyrics picked for a card. Meanwhile a press picks a line instead of going to
/// it, and the lyrics stay where they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricPick {
    pub uri: String,
    /// Indices into the lines of the lyrics, in the order they are sung.
    pub lines: Vec<usize>,
    /// Where in the song the lyrics stand still, once they were shown.
    pub at: Option<u64>,
    /// The frame it began in, and the last one it was drawn in.
    pub since: u64,
    pub seen: u64,
}
/// What a press on a line did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picked {
    Added,
    Removed,
    /// There are as many as a card holds.
    Full,
    /// A line without words, or none at all.
    Blank,
}
impl LyricPick {
    pub fn new(uri: &str, frame: u64) -> Self {
        Self { uri: uri.into(), since: frame, seen: frame, ..Default::default() }
    }
    pub fn has(&self, line: usize) -> bool {
        self.lines.binary_search(&line).is_ok()
    }
    /// Picks line `i` of `l`, or puts it back.
    pub fn toggle(&mut self, l: &lyrics::Lyrics, i: usize) -> Picked {
        if !l.lines.get(i).is_some_and(pickable) {
            return Picked::Blank;
        }
        match self.lines.binary_search(&i) {
            Ok(n) => {
                self.lines.remove(n);
                Picked::Removed
            }
            Err(_) if self.lines.len() >= CARD_LINES => Picked::Full,
            Err(n) => {
                self.lines.insert(n, i);
                Picked::Added
            }
        }
    }
    /// What Create asks for: the song and its picked lines. Nothing while none is picked.
    pub fn card(&self) -> Option<(String, Vec<usize>)> {
        (!self.lines.is_empty()).then(|| (self.uri.clone(), self.lines.clone()))
    }
    /// Drawn in the frame before `frame`, so in sight now.
    pub fn shown(&self, frame: u64) -> bool {
        frame <= self.seen + 1
    }
    /// Out of sight in `frame` for no longer than going from one place of the lyrics to another
    /// takes.
    fn kept(&self, frame: u64) -> bool {
        frame <= self.seen + LEFT
    }
}
/// A line with words, which a card can show.
pub fn pickable(line: &lyrics::LyricLine) -> bool {
    !sung::silent(&line.words)
}

/// A translation of lyrics on its way, there, or not to be had.
#[derive(Clone, Debug)]
pub enum Translated {
    Loading,
    Ready(Arc<translation::Translation>),
    Failed,
    /// The translators were asked too often and are left alone for a few minutes.
    Busy,
}
/// Lyrics that can be shown in `lang` as well: they have words in another language, as far as
/// Spotify or the translator knows.
pub fn translatable(l: &lyrics::Lyrics, lang: &str, known: Option<&Translated>) -> bool {
    l.lines.iter().any(pickable)
        && !translation::same_language(l.language.as_deref(), lang)
        && !matches!(known, Some(Translated::Ready(t)) if t.is_in(lang))
}
/// What goes under line `j` of `l`: its translation, unless that says the same.
fn under<'a>(t: Option<&'a translation::Translation>, l: &lyrics::Lyrics, j: usize) -> Option<&'a str> {
    let said = t?.lines.get(j)?.trim();
    (!said.is_empty() && !said.eq_ignore_ascii_case(l.lines.get(j)?.words.trim())).then_some(said)
}
/// A pick ends when another song plays or its lyrics were out of sight. Otherwise its lyrics are
/// drawn in `frame`.
pub fn keep_pick(pick: &mut Option<LyricPick>, uri: &str, frame: u64) {
    if pick.as_ref().is_some_and(|p| p.uri != uri || !p.kept(frame)) {
        *pick = None
    }
    if let Some(p) = pick {
        p.seen = frame
    }
}

/// Colors of lyrics while lines are picked: the others, under the pointer, a picked one and what
/// lies under that.
#[derive(Clone, Copy)]
struct Inks {
    rest: Color,
    hover: Color,
    picked: Color,
    fill: Color,
}
impl Inks {
    /// On the color of the cover the picked ones are white, elsewhere in the accent, which is
    /// mostly light so that it shows on dark glass.
    fn new(flat: bool, dark: bool, tint: Color) -> Self {
        let ink = Color::black(0.86);
        match (flat, dark) {
            (true, true) => Self { rest: Color::white(0.42), hover: WHITE, picked: ink, fill: Color::white(0.94) },
            (true, false) => Self { rest: Color::black(0.5), hover: ink, picked: ink, fill: Color::white(0.94) },
            _ => {
                let fill = accent_color();
                Self { rest: tint.fade(0.5), hover: WHITE, picked: if fill.luma() > 0.5 { ink } else { WHITE }, fill }
            }
        }
    }
}
/// A line while lines are picked. `t` is how far it is picked, `h` how much the pointer is on it.
/// What is under it stays within `span` across.
#[allow(clippy::too_many_arguments)]
fn pick_line(ui: &mut Ui, at: Vec2, text: &Rc<TextLayout>, height: f32, size: f32, span: (f32, f32), t: f32, h: f32, can: bool, inks: Inks) {
    let mut back = Rect::from_min_size(at, vec2(text.size.x, height)).expand2(vec2(size * 0.36, size * 0.11));
    (back.min.x, back.max.x) = (back.min.x.max(span.0), back.max.x.min(span.1));
    let corner = size * 0.34;
    if t > 0.003 {
        ui.painter().fill(back, corner, inks.fill.fade(t))
    }
    if can && h > 0.003 {
        ui.painter().fill(back, corner, Color::white(0.08 * h * (1. - t)))
    }
    let rest = if can { inks.rest.lerp(inks.hover, h * 0.45) } else { inks.rest.fade(0.5) };
    ui.painter().text(at, text, rest.lerp(inks.picked, t))
}
/// What was pressed in the bar under the picked lines.
#[derive(Clone, Copy, Debug, PartialEq)]
enum BarPress {
    Create,
    Cancel,
}
/// The bar under lyrics whose lines are being picked: how many there are, what makes a card of
/// them and the way out.
fn pick_bar(ui: &mut Ui, a: Rect, count: usize) -> Option<BarPress> {
    ui.painter().fill(a, 14., Color::black(0.3));
    let (size, h) = (14., 32.);
    let y = a.center().y - h * 0.5;
    let (create, cancel) = (tr("Create card"), tr("Cancel"));
    let label = tf("{count} of 4 lines", &[("count", &count.to_string())]);
    let make = button_width(ui, create, size, 32., 104.);
    let words = button_width(ui, cancel, size, 30., 72.);
    let said = ui.ctx.measure(&label, size, Weight::Semibold).x;
    // A narrow panel has room for a cross only.
    let quit = if said + words + make + 42. <= a.width() { words } else { h };
    let go = rect(a.right() - 6. - make, y, make, h);
    let back = rect(go.left() - 8. - quit, y, quit, h);
    draw_text(ui, rect(a.left() + 14., a.top(), (back.left() - a.left() - 22.).max(0.), a.height()), &label, size, Weight::Semibold, WHITE, false);
    let cancelled = if quit < words {
        icon(ui, "pick-cancel", back, Icon::Close, cancel, false)
    } else {
        button(ui, "pick-cancel", back, cancel, None, size, Tone::Main, false)
    };
    let old = ui.enabled;
    ui.enabled = old && count > 0;
    let made = button(ui, "pick-create", go, create, None, size, Tone::Main, true);
    ui.enabled = old;
    if made && count > 0 {
        Some(BarPress::Create)
    } else if cancelled {
        Some(BarPress::Cancel)
    } else {
        None
    }
}

impl Desk {
    /// Opens the lyrics of what plays, to pick lines of them for a card.
    pub fn pick_lyrics(&mut self, uri: &str, frame: u64) {
        if self.audio.now_playing.as_ref().is_none_or(|t| t.uri != uri) {
            return;
        }
        if self.v.expanded {
            self.show_mode(1)
        } else {
            self.v.pane = Pane::Lyrics
        }
        // Lines picked a moment ago stay picked.
        match self.v.lyric_pick.as_mut() {
            Some(p) if p.uri == uri && p.kept(frame) => p.seen = frame,
            _ => self.v.lyric_pick = Some(LyricPick::new(uri, frame)),
        }
    }
    /// Whether a card can be made of the lyrics of `uri`: it plays, and its lyrics have words or
    /// are not there yet.
    pub fn lyric_card_possible(&self, uri: &str) -> bool {
        if self.audio.now_playing.as_ref().is_none_or(|t| t.uri != uri) {
            return false;
        }
        match self.pages.get(&Route::Lyrics(uri.into())).map(|p| &**p) {
            Some(Page::Lyrics(l)) => l.lines.iter().any(pickable),
            Some(_) => false,
            None => has_lyrics(uri),
        }
    }
    /// Lines are being picked where the lyrics are in sight.
    pub fn picking_lyrics(&self, frame: u64) -> bool {
        self.v.lyric_pick.as_ref().is_some_and(|p| p.shown(frame))
    }
    /// How the translation under the lyrics goes, while there is one. Who wrote them down is not
    /// said. `room` at the right end stays free.
    fn verse_foot(ui: &mut Ui, a: Rect, flat: bool, note: Option<&str>, room: f32) {
        let Some(said) = note else { return };
        let (size, color) = if flat { (13., Color::white(0.7)) } else { (12., MUTED) };
        let free = a.width() - 12. - if flat { room } else { room * 2. };
        let wide = (ui.ctx.measure(said, size, Weight::Medium).x + 2.).min(free.max(0.));
        let x = if flat { 6. } else { (a.width() - wide) * 0.5 };
        text(ui, sub(a, x, 0., wide, a.height()), said, size, Weight::Medium, color);
    }
    /// The translation to show under the lines of `l`, the lyrics of `uri`. It is asked for once it
    /// is wanted and not there yet, or there for other lines or another language.
    fn translation(&mut self, uri: &str, l: &lyrics::Lyrics, lang: &str) -> Option<Arc<translation::Translation>> {
        if !self.extra.translate_lyrics || !translatable(l, lang, self.v.translations.get(uri)) {
            return None;
        }
        match self.v.translations.get(uri) {
            Some(Translated::Ready(t)) if t.lines.len() == l.lines.len() && t.to == lang => return Some(t.clone()),
            Some(Translated::Loading | Translated::Failed | Translated::Busy) => return None,
            _ => (),
        }
        if self.v.translations.len() >= 64 {
            self.v.translations.retain(|u, _| u == uri)
        }
        self.v.translations.insert(uri.into(), Translated::Loading);
        self.jobs.translate(uri.into(), l.lines.iter().map(|x| x.words.clone()).collect(), lang.into());
        None
    }
    /// Shows lyrics with their translation, or without.
    pub fn toggle_translation(&mut self, uri: &str) {
        self.extra.translate_lyrics ^= true;
        if self.extra.translate_lyrics {
            // Asked again, what failed is tried again. While the translators rest, the answer
            // comes at once and without asking them.
            if matches!(self.v.translations.get(uri), Some(Translated::Failed | Translated::Busy)) {
                self.v.translations.remove(uri);
            }
            self.v.translate_asked = Some(uri.into())
        }
    }
    pub fn translated(&mut self, ctx: &mut Context, uri: String, state: Translated) {
        // Only who just asked hears of it. Songs that come later say it under their lyrics.
        let asked = self.v.translate_asked.as_deref() == Some(uri.as_str());
        if asked {
            self.v.translate_asked = None
        }
        match &state {
            Translated::Ready(t) if asked && t.is_in(&t.to) => ctx.toast(Some(Icon::Info), tr("These lyrics are already in your language")),
            Translated::Failed if asked => ctx.toast(Some(Icon::Warning), tr("Couldn’t translate the lyrics")),
            Translated::Busy if asked => ctx.toast(Some(Icon::Warning), tr("Translation is unavailable right now. Try again in a few minutes.")),
            _ => (),
        }
        self.v.translations.insert(uri, state);
    }
    pub fn verse(&mut self, ui: &mut Ui, a: Rect, song: &Track, pos: u64, big: bool) {
        let key = Route::Lyrics(song.uri.clone());
        if has_lyrics(&song.uri) {
            self.ensure(&key)
        }
        keep_pick(&mut self.v.lyric_pick, &song.uri, ui.ctx.frame);
        let page = self.pages.get(&key).cloned();
        let Some(Page::Lyrics(l)) = page.as_deref() else {
            if self.loading.contains_key(&key) {
                spinner(ui, a.center(), 1.);
                return;
            }
            self.v.lyric_pick = None;
            center(ui, a, tr("Lyrics unavailable"), 21., Weight::Bold, WHITE);
            if has_lyrics(&song.uri)
                && pill(
                    ui,
                    "retry",
                    Rect::from_center_size(a.center() + vec2(0., 54.), vec2(112., 36.)),
                    tr("Retry"),
                    Some(Icon::Repeat),
                    false,
                )
            {
                self.reload(key)
            }
            return;
        };
        let synced = l.sync_type != "UNSYNCED";
        // A card shows lines with words, so there have to be some.
        let words = l.lines.iter().any(pickable);
        if !words {
            self.v.lyric_pick = None
        }
        let lang = translation::target();
        let can_translate = translatable(l, &lang, self.v.translations.get(&song.uri));
        let translated = self.translation(&song.uri, l, &lang);
        let shown = translated.as_deref();
        let picking = self.v.lyric_pick.is_some();
        let playing = self.audio.is_playing();
        let width = a.width().min(1380.);
        // Left aligned on the color of the cover, and what is sung stays white.
        let flat = css::spotify() && (big || !self.v.expanded);
        // Black text needs a cover that is bright enough, and the big player is dark at the bottom.
        let dark = self.v.expanded || self.cover_color(Some((&song.art, song.color))).luma() < 0.36;
        let size = if flat && big {
            (width * 0.034).clamp(24., 48.)
        } else if big {
            (width * 0.042).clamp(25., 44.)
        } else {
            20.
        } * [0.85, 1., 1.16][self.extra.lyric_size.min(2)];

        let wrap = width * if big { 0.83 } else { 0.90 };
        let style = TextStyle::new(size).weight(Weight::Bold).wrap(wrap).align(if l.is_rtl { TextAlign::Right } else { TextAlign::Left });
        let small_style = TextStyle { size: size * 0.72, weight: Weight::Semibold, ..style };
        // A translation goes smaller and quieter under its line.
        let said_style = TextStyle { size: size * 0.6, weight: Weight::Medium, ..style };
        let said_gap = size * 0.14;
        let b = rect(a.center().x - width * 0.5, a.top(), width, a.height() - 34.);
        let done = ui.in_rect(("verse", &song.uri, big), b, |ui| {
            let live = clock(ui, pos, playing).saturating_add_signed(self.extra.offset as i64);
            // While lines are picked the lyrics stand still, whatever plays meanwhile.
            let now = self.v.lyric_pick.as_mut().map_or(live, |p| *p.at.get_or_insert(live));
            let source = Arc::as_ptr(page.as_ref().unwrap()) as usize;
            let said_source = shown.map_or(0, |t| t as *const _ as usize);
            let id = ui.make_id(("metric", wrap.to_bits(), size.to_bits(), source, song.duration_ms, said_source));
            let pad = size * 0.78;
            let voice_gap = size * 0.24;
            // The rows and how high they are while they are shown.
            let laid: Rc<Vec<(Row, f32)>> = ui.ctx.try_get(id).unwrap_or_else(|| {
                let said = |ui: &mut Ui, j: usize| under(shown, l, j).map_or(0., |t| said_gap + laid_line(ui, t, &said_style).1);
                let height = |r: &Row| match r.line {
                    Some(i) => {
                        let mut h = laid_line(ui, &l.lines[i].words, &style).1 + said(ui, i);
                        for (j, _) in &r.also {
                            h += voice_gap + laid_line(ui, &l.lines[*j].words, &small_style).1 + said(ui, *j);
                        }
                        h
                    }
                    None => size * 1.28,
                };
                let heights: Vec<f32> = rows(l, song.duration_ms).iter().map(height).collect();
                let v = Rc::new(rows(l, song.duration_ms).into_iter().zip(heights).map(|(r, h)| (r, h + pad)).collect::<Vec<_>>());
                ui.ctx.set(id, v.clone());
                v
            });
            if laid.is_empty() {
                return false;
            }
            let active = if synced { laid.partition_point(|r| r.0.from <= now).checked_sub(1) } else { None };
            // Dots take no room before and after their time.
            let height = |n: usize| if laid[n].0.line.is_some() || active == Some(n) { laid[n].1 } else { 0. };
            let (lead, tail) = if synced { ((b.height() - size - pad).max(0.) * 0.5, (b.height() - laid.last().unwrap().1).max(0.) * 0.5) } else { (0., 0.) };
            let manual = ui.make_id("manual");
            if ui.ctx.input.scroll.y != 0. && ui.ctx.input.pointer.is_some_and(|p| b.contains(p)) {
                ui.ctx.set(manual, ui.ctx.time + 3.)
            }
            // Lyrics that come into sight are at their line already and have it lit. Only one that
            // comes next rolls and lights up.
            let (drawn, frame) = (id.with("drawn"), ui.ctx.frame);
            let opens = ui.ctx.try_get::<u64>(drawn).is_none_or(|f| f + 1 < frame);
            ui.ctx.set(drawn, frame);
            if opens {
                ui.ctx.set(manual, 0f64);
                for n in 0..laid.len() {
                    ui.ctx.set(id.with(("focus", n)), Spring::new((active == Some(n)) as u8 as f32))
                }
            }
            let resume = ui.ctx.try_get::<f64>(manual).unwrap_or(0.);
            let n = active.unwrap_or(0);
            let last = ui.ctx.try_get::<usize>(id.with("last")).filter(|_| !opens);
            let follow = !picking && synced && ui.ctx.time >= resume && (last != Some(n) || resume > 0.);
            let line_y = (lead + (0..n).map(height).sum::<f32>() + (height(n) - b.height()) * 0.5).max(0.);
            if follow && last.is_none() {
                restore_scroll_offset(ui, "lines", vec2(0., line_y))
            }
            let mode = if self.extra.reduce { LyricMode::Line } else { self.extra.lyric_mode };
            let tint = if css::spotify() { song.color.map(Color::hex).unwrap_or(accent_color()).lerp(WHITE, 0.80) } else { text_color() };
            let mut next = laid.get(active.map_or(0, |n| n + 1)).map(|r| r.0.from.saturating_sub(now).max(1));
            let mut wake = |ms: u64| next = Some(next.map_or(ms, |n| n.min(ms)));
            let fade = (b.height() * 0.22).min(size * 2.7);
            let (inks, since, span) = (picking.then(|| Inks::new(flat, dark, tint)), self.v.lyric_pick.as_ref().map_or(0, |p| p.since), (b.left(), b.right()));
            // The bar under picked lines is higher than the name of who wrote them down.
            let view = b.height() - if picking { BAR - 34. } else { 0. };
            // Animation of the big (full screen) lyrics. While lines are picked they stand still,
            // so that a card is made from still words.
            let fx = if big && !self.extra.reduce && !picking { self.extra.lyric_fx } else { LyricFx::Classic };
            let fx_area = rect(b.left(), b.top(), b.width(), view);
            let active_sing = active.map_or(0., |n| {
                let (from, until) = (laid[n].0.from, laid[n].0.until);
                now.saturating_sub(from) as f32 / until.saturating_sub(from).max(1) as f32
            }).clamp(0., 1.);
            if lyric_fx::backdrop(ui, fx_area, fx, ui.ctx.time, active_sing, playing, size) {
                ui.ctx.request_repaint_after(Duration::from_millis(if self.extra.eco { 34 } else { 16 }));
            }
            ScrollArea::new().id("lines").height(view).fade(fade, fade).show(ui, |ui| {
                ui.spacing = 0.;
                ui.space(lead);
                for (n, (line, full)) in laid.iter().enumerate() {
                    let on = active == Some(n);
                    let lit = ui.ctx.animate_bool(id.with(("focus", n)), on, Tuning::new(0.42, 0.86)).clamp(0., 1.);
                    let r = row(ui, if line.line.is_some() { *full } else { full * lit });
                    if !ui.clip.intersects(&r) {
                        continue;
                    }
                    let distance = ((r.center().y - b.center().y) / b.height()).abs();
                    let shade = |sung: bool, h: f32| {
                        if !synced {
                            WHITE
                        } else if flat {
                            match (sung, dark) {
                                (true, _) => Color::white(0.7),
                                (_, true) => Color::white(0.42),
                                _ => Color::black(0.62),
                            }
                            .lerp(WHITE, h)
                        } else {
                            tint.fade((0.43 - distance * 0.78).clamp(0.16, 0.43)).lerp(WHITE, h * 0.24)
                        }
                    };
                    // Lines grow from here.
                    let origin = vec2(if l.is_rtl { b.right() - 8. } else { b.left() + 6. }, r.center().y);
                    let Some(i) = line.line else {
                        if lit > 0.02 {
                            let side = if l.is_rtl { -0.6 } else { 0.6 };
                            let part = now.saturating_sub(line.from) as f32 / (line.until - line.from).max(1) as f32;
                            dots(ui, origin + vec2(side * size, 0.), size, part, lit, shade(false, 0.), self.extra.reduce || picking);
                            if on && !picking {
                                wake(if self.extra.reduce { 100 } else { 0 })
                            }
                        }
                        continue;
                    };
                    let voices = std::iter::once((i, &line.words, &style))
                        .chain(line.also.iter().map(|(j, words)| (*j, words, &small_style)));
                    let mut voice_y = r.top() + pad * 0.5;
                    for (j, vwords, vstyle) in voices {
                        let text = &l.lines[j].words;
                        let (main, height) = laid_line(ui, text, vstyle);
                        let vr = rect(r.left(), voice_y, r.width(), height);
                        voice_y += height + voice_gap;
                        let said = under(shown, l, j).map(|t| laid_line(ui, t, &said_style).0);
                        if let Some(t) = &said {
                            voice_y += said_gap + t.size.y.max(said_style.size)
                        }
                        let (response, h) = hit(ui, j, vr, text);
                        let origin = vec2(origin.x, vr.center().y);
                        let left = |x: &TextLayout| origin.x - if l.is_rtl { x.size.x } else { 0. };
                        let at = vec2(left(&main), vr.center().y - height * 0.5);
                        let said_at = said.as_ref().map(|t| (vec2(left(t), vr.bottom() + said_gap), t));
                        if let (Some(p), Some(inks)) = (self.v.lyric_pick.as_mut(), inks) {
                            if response.clicked() && p.toggle(l, j) == Picked::Full {
                                ui.ctx.toast(Some(Icon::Info), tr("Up to 4 lines"))
                            }
                            let t = ui.ctx.animate_bool(id.with(("picked", since, j)), p.has(j), Tuning::SNAP).clamp(0., 1.);
                            pick_line(ui, at, &main, height, vstyle.size, span, t, h, pickable(&l.lines[j]), inks);
                            if let Some((p, said)) = said_at {
                                ui.painter().text(p, said, inks.rest.fade(0.8))
                            }
                            continue;
                        }
                        if response.clicked() && synced {
                            self.seek_active(l.lines[j].start_ms.saturating_add_signed(-(self.extra.offset as i64)));
                            ui.ctx.set(manual, 0.01f64)
                        }
                        let distance = ((vr.center().y - b.center().y) / b.height()).abs();
                        let shade = |sung: bool, h: f32| {
                            if !synced {
                                WHITE
                            } else if flat {
                                match (sung, dark) {
                                    (true, _) => Color::white(0.7),
                                    (_, true) => Color::white(0.42),
                                    _ => Color::black(0.62),
                                }
                                .lerp(WHITE, h)
                            } else {
                                tint.fade((0.43 - distance * 0.78).clamp(0.16, 0.43)).lerp(WHITE, h * 0.24)
                            }
                        };
                        let scale = 1. + if self.extra.reduce { 0. } else { lit * if flat { 0.07 } else if big { 0.12 } else { 0.065 } };
                        let dim = shade(active.is_some_and(|x| n < x), h);
                        let bright = dim.lerp(WHITE, if on { 1. } else { lit.max(if flat { 0. } else { h * 0.5 }) });
                        let fx_sung = fx != LyricFx::Classic && synced;
                        let time = ui.ctx.time as f32;
                        if fx_sung && on {
                            if fx == LyricFx::Echo {
                                let mut p = ui.painter();
                                lyric_fx::echoes(&mut p, at, &main, scale, origin, time, 1. - lit);
                            }
                            let mut p = ui.painter();
                            lyric_fx::halo(&mut p, fx, at, &main, scale, origin, time, active_sing);
                        }
                        // The last letters settle while the next line begins.
                        if synced && (mode != LyricMode::Line || fx_sung) && (on || lit > 0.01) {
                            let mut looks = if fx_sung && fx == LyricFx::Typewriter && on {
                                lyric_fx::typed_looks(vwords, now)
                            } else {
                                looks(vwords, text, &main, now, l.is_rtl, mode == LyricMode::Word)
                            };
                            if fx_sung {
                                lyric_fx::shape_looks(fx, &mut looks, vwords, text, &main, now, time, on, n);
                            }
                            if !on {
                                for l in &mut looks {
                                    (l.1.lift, l.1.grow) = (l.1.lift * lit, l.1.grow * lit)
                                }
                            }
                            ui.painter().text_sung(at, &main, [dim, bright], scale, origin, |byte| look_of(&looks, byte));
                            if fx_sung && fx == LyricFx::Shimmer && on {
                                let (band, half) = lyric_fx::shower(fx_area, time);
                                let shine = lyric_fx::shine_color();
                                ui.painter().text_sung(at, &main, [Color::TRANSPARENT, shine], scale, origin, |byte| {
                                    lyric_fx::shone(look_of(&looks, byte), lyric_fx::shine_amount(&main, at.x, text, byte, band, half))
                                });
                            }
                            if let Some(ms) = rest(vwords, now).filter(|_| on) {
                                wake(ms)
                            }
                        } else {
                            ui.painter().text_scaled(at, &main, bright, scale, origin);
                        }
                        if fx_sung && on && j == i {
                            if fx == LyricFx::Typewriter {
                                let mut p = ui.painter();
                                lyric_fx::caret(&mut p, vwords, &main, at, vr, l.is_rtl, now, time, vstyle.size, bright);
                            }
                            if fx == LyricFx::Neon {
                                let mut p = ui.painter();
                                lyric_fx::neon_underline(&mut p, at, &main, vr, vstyle.size, active_sing, time, l.is_rtl);
                            }
                        }
                        if let Some((p, said)) = said_at {
                            ui.painter().text_scaled(p, said, bright.fade(0.72), scale, origin)
                        }
                    }
                }
                ui.space(tail);
            });
            if let Some(ms) = next.filter(|_| synced && playing && !picking) {
                ui.ctx.request_repaint_after(Duration::from_millis(ms.max(if self.extra.eco { 33 } else { 8 })))
            }
            if follow {
                if last.is_some() {
                    scroll_to(ui, "lines", vec2(0., line_y))
                }
                ui.ctx.set(id.with("last"), n);
                ui.ctx.set(manual, 0f64)
            }
            true
        });
        if !done {
            center(ui, a, tr("Instrumental"), 22., Weight::Bold, MUTED);
            return;
        }
        if let Some(count) = self.v.lyric_pick.as_ref().map(|p| p.lines.len()) {
            // Under the lines, the way they stand.
            let w = if big { width.min(560.) } else { width };
            let x = if l.is_rtl { b.right() - w } else { b.left() };
            match pick_bar(ui, rect(x, a.bottom() - BAR, w, BAR), count) {
                Some(BarPress::Create) => self.v.lyric_card = self.v.lyric_pick.take().and_then(|p| p.card()),
                Some(BarPress::Cancel) => self.v.lyric_pick = None,
                None => (),
            }
            return;
        }
        let foot = rect(b.left(), b.bottom() + 6., width, 26.);
        let on = self.extra.translate_lyrics && can_translate;
        let note = on.then(|| match self.v.translations.get(&song.uri) {
            Some(Translated::Ready(_)) => tr("Machine translation"),
            Some(Translated::Failed) => tr("Couldn’t translate"),
            Some(Translated::Busy) => tr("Translation is unavailable right now"),
            _ => tr("Translating…"),
        });
        let room = if can_translate { 74. } else if words { 40. } else { 0. };
        Self::verse_foot(ui, foot, flat, note, room);
        // Beside who wrote them down, under the lyrics, where nothing else is.
        let card = rect(foot.right() - 32., foot.center().y - 15., 30., 30.);
        if words && icon(ui, "lyric-card", card, Icon::Share, tr("Make a card from lyrics"), false) {
            self.v.lyric_pick = Some(LyricPick::new(&song.uri, ui.ctx.frame))
        }
        let label = if on { tr("Hide translation") } else { tr("Translate lyrics") };
        if can_translate && icon(ui, "lyric-translate", rect(card.left() - 34., card.top(), 30., 30.), Icon::Translate, label, on) {
            self.toggle_translation(&song.uri)
        }
    }
}

#[test]
fn the_clock_runs_evenly_and_jumps_with_a_seek() {
    // Told every 25 ms, shown every 7.
    let (mut shown, mut steps) = (1000f64, Vec::new());
    for n in 1..200 {
        let told = 1000. + ((n * 7) / 25 * 25) as f64;
        let next = steady(shown, 7., told);
        steps.push(next - shown);
        shown = next
    }
    assert!((shown - 2393.).abs() < 25., "{shown}");
    assert!(steps[20..].iter().all(|s| (4. ..10.).contains(s)), "{steps:?}");
    assert_eq!(steady(5000., 7., 90_000.), 90_000.);
    assert_eq!(steady(5000., 7., 4900.), 5000., "never backwards for a little");
}

#[test]
#[ignore = "requires a graphics adapter"]
fn render_lyric_progress() {
    struct Demo;
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            let a = ctx.screen;
            ctx.background().fill(a, 0., Color::hex(0x191927));
            region(ctx, "steps", a, |ui| {
                let line = lyrics::LyricLine { words: "Fourify".into(), ..Default::default() };
                let words = sung::words(&line, 1000);
                let layout = ui.layout_text(&line.words, &TextStyle::new(44.).weight(Weight::Bold));
                for (i, ms) in [0, 250, 500, 2000].into_iter().enumerate() {
                    let p = vec2(236., 92. + 65. * i as f32);
                    let looks = looks(&words, &line.words, &layout, ms, false, false);
                    ui.painter().text_sung(p - layout.size * 0.5, &layout, [WHITE.fade(0.39), WHITE], 1., p, |byte| look_of(&looks, byte));
                }
            });
        }
    }
    let mut host = rust_glass::headless::Headless::new(472, 340, 1.).unwrap();
    host.settle(&mut Demo, 0.5);
    let frame = host.pixels();
    if let Some(path) = std::env::var_os("RUSTIFY_TEST_PREVIEW") {
        image::save_buffer(path, &frame, 472, 340, image::ColorType::Rgba8).unwrap();
    }
    let light = |y: usize| {
        frame[472 * 4 * y..472 * 4 * (y + 60)]
            .chunks_exact(4)
            .map(|p| p[0] as u64)
            .sum::<u64>()
    };
    assert!(light(62) < light(127) && light(127) < light(192) && light(192) < light(257));
}

#[cfg(test)]
mod translating {
    use super::*;

    fn line(words: &str) -> lyrics::LyricLine {
        lyrics::LyricLine { words: words.into(), ..Default::default() }
    }
    fn translated(from: &str, lines: &[&str]) -> translation::Translation {
        translation::Translation { from: from.into(), to: "tr".into(), lines: lines.iter().map(|s| s.to_string()).collect() }
    }
    #[test]
    fn a_translation_goes_under_the_lines_it_changes() {
        let l = lyrics::Lyrics { language: Some("en".into()), lines: vec![line("Hello"), line("♪"), line("Oh oh")], ..Default::default() };
        let t = translated("en", &["Merhaba", "", " oh OH "]);
        assert_eq!(under(Some(&t), &l, 0), Some("Merhaba"));
        assert_eq!(under(Some(&t), &l, 1), None);
        assert_eq!(under(Some(&t), &l, 2), None, "it says the same");
        assert_eq!(under(Some(&t), &l, 9), None);
        assert_eq!(under(None, &l, 0), None);
    }
    #[test]
    fn only_lyrics_in_another_language_are_translated() {
        let l = lyrics::Lyrics { language: Some("en".into()), lines: vec![line("Hello"), line("World")], ..Default::default() };
        assert!(translatable(&l, "tr", None));
        assert!(!translatable(&l, "en", None), "Spotify says they are in English");
        // Where neither LRCLIB nor the words say it surely, the translator does.
        let unknown = lyrics::Lyrics { language: None, ..l.clone() };
        assert!(translatable(&unknown, "tr", None));
        let heard = Translated::Ready(Arc::new(translated("tr", &[])));
        assert!(!translatable(&unknown, "tr", Some(&heard)));
        assert!(translatable(&unknown, "tr", Some(&Translated::Failed)), "the button stays, to try again");
        assert!(translatable(&unknown, "tr", Some(&Translated::Busy)), "and while the translators rest");
        let turkish = lyrics::Lyrics { language: None, lines: ["Bu akşam eve erken dönmek istiyorum", "Yağmur yağarken pencereden dışarı bakıyorum", "Kahvemi içip kitabımı okuyacağım"].map(line).to_vec(), ..Default::default() };
        assert!(!translatable(&turkish.heard(), "tr", None), "Turkish lyrics from LRCLIB are not sent");
        let silent = lyrics::Lyrics { lines: vec![line("♪"), line("")], ..Default::default() };
        assert!(!translatable(&silent, "tr", None));
    }
}

#[cfg(test)]
mod picking {
    use super::*;

    fn lyrics_of(words: &[&str]) -> lyrics::Lyrics {
        let line = |(n, w): (usize, &&str)| lyrics::LyricLine { start_ms: n as u64 * 1000, words: (*w).into(), ..Default::default() };
        lyrics::Lyrics { lines: words.iter().enumerate().map(line).collect(), ..Default::default() }
    }
    #[test]
    fn lines_are_picked_in_their_order_and_put_back() {
        let l = lyrics_of(&["one", "two", "three", "four", "five"]);
        let mut p = LyricPick::new("spotify:track:a", 7);
        for i in [4, 1, 2] {
            assert_eq!(p.toggle(&l, i), Picked::Added)
        }
        assert_eq!(p.lines, [1, 2, 4], "in the order they are sung");
        assert_eq!(p.toggle(&l, 2), Picked::Removed);
        assert_eq!(p.lines, [1, 4]);
        assert!(p.has(4) && !p.has(2));
    }
    #[test]
    fn a_card_holds_four_lines() {
        let l = lyrics_of(&["a", "b", "c", "d", "e"]);
        let mut p = LyricPick::new("u", 0);
        for i in [3, 0, 2, 1] {
            assert_eq!(p.toggle(&l, i), Picked::Added)
        }
        assert_eq!(p.toggle(&l, 4), Picked::Full);
        assert_eq!(p.lines, [0, 1, 2, 3]);
        // One put back makes room again.
        assert_eq!(p.toggle(&l, 0), Picked::Removed);
        assert_eq!(p.toggle(&l, 4), Picked::Added);
        assert_eq!(p.lines, [1, 2, 3, 4]);
    }
    #[test]
    fn lines_without_words_are_not_picked() {
        let l = lyrics_of(&["", "  ", "♪", "♫ ♪", "Words", "• ·"]);
        let mut p = LyricPick::new("u", 0);
        for i in [0, 1, 2, 3, 5, 6, 99] {
            assert_eq!(p.toggle(&l, i), Picked::Blank, "line {i}")
        }
        assert!(p.lines.is_empty());
        assert_eq!(p.toggle(&l, 4), Picked::Added);
        assert_eq!(l.lines.iter().filter(|x| pickable(x)).count(), 1);
    }
    #[test]
    fn a_pick_ends_with_its_song_or_out_of_sight() {
        let mut pick = Some(LyricPick::new("spotify:track:a", 10));
        keep_pick(&mut pick, "spotify:track:a", 11);
        assert_eq!(pick.as_ref().map(|p| p.seen), Some(11));
        keep_pick(&mut pick, "spotify:track:a", 11 + LEFT);
        assert!(pick.is_some(), "a few frames without it are a change of place");
        keep_pick(&mut pick, "spotify:track:b", 15);
        assert!(pick.is_none(), "another song ends it");
        let mut pick = Some(LyricPick::new("spotify:track:a", 10));
        let p = pick.as_ref().unwrap();
        assert!(p.kept(10 + LEFT) && !p.kept(11 + LEFT));
        // Escape goes to the pick only while it is in sight.
        assert!(p.shown(11) && !p.shown(12));
        keep_pick(&mut pick, "spotify:track:a", 11 + LEFT);
        assert!(pick.is_none(), "lyrics that were out of sight end it");
        let mut none = None;
        keep_pick(&mut none, "spotify:track:a", 3);
        assert!(none.is_none());
    }
    #[test]
    fn create_asks_for_the_song_and_its_lines() {
        let l = lyrics_of(&["a", "b", "c"]);
        let mut p = LyricPick::new("spotify:track:a", 0);
        assert_eq!(p.card(), None, "nothing to make a card of");
        p.toggle(&l, 2);
        p.toggle(&l, 0);
        assert_eq!(p.card(), Some(("spotify:track:a".to_string(), vec![0, 2])));
    }

    /// The panel, the big player and the lyrics page of the Spotify look while lines are picked,
    /// and a bar with nothing picked yet. `RUSTIFY_PICK_PREVIEW` names a PNG to save it to.
    #[test]
    #[ignore = "requires a graphics adapter"]
    fn render_picking() {
        const SIZE: (u32, u32) = (1200, 620);
        /// Where the edge of a line is, whether it is picked, and the color around it.
        #[derive(Default)]
        struct Demo(Vec<(Vec2, bool, Color)>);
        impl App for Demo {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                self.0.clear();
                let a = ctx.screen;
                ctx.background().fill(a, 0., Color::hex(0x101018));
                let lines = ["I walked along the water", "Every lamp along the harbour", "♪", "And start again from two", "Hold on"];
                let tint = WHITE.lerp(Color::hex(0x7aa2ff), 0.2);
                let places = [
                    (rect(16., 16., 320., 520.), 20., false, false, Color::hex(0x23233a), vec![1, 3], 0),
                    (rect(352., 16., 480., 520.), 34., true, false, Color::hex(0x161622), vec![0], 3),
                    (rect(848., 16., 336., 520.), 26., false, true, Color::hex(0x7a3b2e), vec![1, 3, 4], 0),
                ];
                for (n, (place, size, centered, flat, back, picked, hover)) in places.into_iter().enumerate() {
                    region(ctx, ("pick", n), place, |ui| {
                        ui.painter().fill(place, 18., back);
                        let b = place.shrink(16.);
                        let align = if centered { TextAlign::Center } else { TextAlign::Left };
                        let style = TextStyle::new(size).weight(Weight::Bold).wrap(b.width() * 0.9).align(align);
                        let mut y = b.top() + 8.;
                        for (i, words) in lines.iter().enumerate() {
                            let text = ui.layout_text(words, &style);
                            let height = text.size.y.max(size);
                            let x = if centered { b.center().x - text.size.x * 0.5 } else { b.left() + 6. };
                            let on = picked.contains(&i);
                            let h = if i == hover { 1. } else { 0. };
                            pick_line(ui, vec2(x, y), &text, height, size, (b.left(), b.right()), on as u8 as f32, h, pickable(&lyrics::LyricLine { words: (*words).into(), ..Default::default() }), Inks::new(flat, true, tint));
                            if i != hover {
                                self.0.push((vec2(x - size * 0.2, y + height * 0.5), on, back))
                            }
                            y += height + size * 0.78;
                        }
                        pick_bar(ui, rect(b.left(), b.bottom() - BAR, b.width(), BAR), picked.len());
                    });
                }
                region(ctx, "nothing", rect(352., 552., 480., 52.), |ui| {
                    pick_bar(ui, rect(356., 556., 472., BAR), 0);
                });
            }
        }
        let mut demo = Demo::default();
        let mut host = rust_glass::headless::Headless::new(SIZE.0, SIZE.1, 1.).unwrap();
        host.settle(&mut demo, 0.6);
        let frame = host.pixels();
        if let Some(path) = std::env::var_os("RUSTIFY_PICK_PREVIEW") {
            image::save_buffer(path, &frame, SIZE.0, SIZE.1, image::ColorType::Rgba8).unwrap();
        }
        for (p, on, back) in &demo.0 {
            let at = (p.y as usize * SIZE.0 as usize + p.x as usize) * 4;
            let off: i32 = (0..3).map(|c| (frame[at + c] as i32 - (back.to_array()[c] * 255.) as i32).abs()).sum();
            assert_eq!(off > 90, *on, "at {p:?} {off}");
        }
    }
}
