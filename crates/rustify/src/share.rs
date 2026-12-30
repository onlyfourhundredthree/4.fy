//! Cards to share: a picture of what was heard in a span, or of a few lines of a song.
//!
//! A card is drawn away from the window, on a thread of its own with a GPU device of its own that
//! goes again once the card is made, so a card leaves nothing behind in the memory of the GPU. One
//! is made at a time. Nothing of it leaves this computer: it goes to the clipboard on Copy and to
//! the Pictures folder on Save, and nowhere else. On a phone, Share hands it to the app picked in
//! the share menu of Android, and to no other.
use super::*;
use image::{DynamicImage, ImageEncoder};
use rust_glass::{headless::Headless, text::TextAlign};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The size of a card in points, and its pixels: 1080 by 1350, the portrait of the apps that
/// show pictures.
const W: f32 = 540.;
const H: f32 = 675.;
const SCALE: f32 = 2.;
const PIXELS: (u32, u32) = (1080, 1350);
/// Between the edge of a card and what is on it.
const PAD: f32 = 36.;
/// The largest side of a cover on a card, in pixels.
const SMALL_PX: u32 = 160;
/// The side of the blurred cover behind lyrics.
const BACKDROP_PX: u32 = 72;
const SONGS: usize = 5;
const ARTISTS: usize = 3;
const LINES: usize = 4;
/// The color of a card without covers.
const PLAIN: u32 = 0x8056fa;
const BRAND: &str = "Fourify";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Stats,
    Lyrics,
}
impl Kind {
    /// The name in the file of a card.
    fn name(self) -> &'static str {
        match self {
            Kind::Stats => tr("Stats"),
            Kind::Lyrics => tr("Lyrics"),
        }
    }
}

/// RGBA pixels, from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}
impl Picture {
    /// `img` no larger than `most` pixels on its longest side.
    fn of(img: &DynamicImage, most: u32) -> Self {
        let (w, h) = if img.width().max(img.height()) > most { worker::fitted(img.width(), img.height(), most) } else { (img.width(), img.height()) };
        let img = if (w, h) == (img.width(), img.height()) { img.clone() } else { worker::resized(img, w, h, fast_image_resize::FilterType::Lanczos3) };
        Self { w, h, rgba: img.into_rgba8().into_raw() }
    }
    /// `img` small, blurred and a little more colorful, to lie behind words.
    fn blurred(img: &DynamicImage) -> Self {
        let (w, h) = worker::fitted(img.width(), img.height(), BACKDROP_PX);
        let mut rgba = worker::resized(img, w, h, fast_image_resize::FilterType::Bilinear).blur(3.6).into_rgba8().into_raw();
        for px in rgba.chunks_exact_mut(4) {
            let l = (f32::from(px[0]) + f32::from(px[1]) + f32::from(px[2])) / 3.;
            for c in &mut px[..3] {
                *c = (l + (f32::from(*c) - l) * 1.4).clamp(0., 255.) as u8
            }
        }
        Self { w, h, rgba }
    }
    /// The color of all of it, as `0xRRGGBB`.
    fn average(&self) -> u32 {
        let mut sum = [0u64; 3];
        let n = (self.rgba.len() / 4).max(1) as u64;
        for px in self.rgba.chunks_exact(4) {
            for (s, &c) in sum.iter_mut().zip(px) {
                *s += u64::from(c)
            }
        }
        let [r, g, b] = sum.map(|s| (s / n) as u32);
        r << 16 | g << 8 | b
    }
}

/// A song or an artist on a card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub detail: String,
    /// What stands on the right of a song: how often it was heard.
    pub note: String,
    /// The address of its cover.
    pub art: String,
    pub picture: Option<Picture>,
}

/// The days of a span, shaded by the time heard as on the calendar of the Stats page.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    /// A column for each week from Monday, or else a line of days.
    pub weeks: bool,
    /// The day of the week of the first day, from Monday as 0.
    pub first: usize,
    /// All the days of the span.
    pub total: usize,
    /// The shade of each day up to today, from 0 for nothing to 4.
    pub days: Vec<u8>,
}

/// What was heard in a span.
#[derive(Clone, Debug, PartialEq)]
pub struct Period {
    pub period: String,
    pub minutes: String,
    pub minutes_label: String,
    pub plays: String,
    /// The days in a row, for the span of today.
    pub streak: Option<String>,
    pub songs_label: String,
    pub songs: Vec<Entry>,
    pub artists_label: String,
    pub artists: Vec<Entry>,
    pub strip: Option<Strip>,
}

/// Lines of a song.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub lines: Vec<String>,
    /// Written from right to left.
    pub rtl: bool,
    /// The song: its title, its artists and its cover.
    pub song: Entry,
    pub backdrop: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Period(Period),
    Words(Words),
}

/// All that is on a card, with its pictures decoded, so that drawing it needs nothing else.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub kind: Kind,
    pub body: Body,
    /// The color it takes after, `0xRRGGBB`. Without one it takes after its first cover.
    pub tint: Option<u32>,
}
impl Card {
    /// The addresses of its covers, each once.
    fn urls(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let entries: Vec<&Entry> = match &self.body {
            Body::Period(p) => p.songs.iter().chain(&p.artists).collect(),
            Body::Words(w) => vec![&w.song],
        };
        for e in entries {
            if !e.art.is_empty() && !out.contains(&e.art) {
                out.push(e.art.clone())
            }
        }
        out
    }
    /// Gives it the covers of `images`, by their addresses.
    fn dress(&mut self, images: &HashMap<String, DynamicImage>) {
        let mut colors = Vec::new();
        match &mut self.body {
            Body::Period(p) => {
                for e in p.songs.iter_mut().chain(p.artists.iter_mut()) {
                    if let Some(img) = images.get(&e.art) {
                        let pic = Picture::of(img, SMALL_PX);
                        colors.push(pic.average());
                        e.picture = Some(pic)
                    }
                }
            }
            Body::Words(w) => {
                if let Some(img) = images.get(&w.song.art) {
                    let pic = Picture::of(img, SMALL_PX);
                    colors.push(pic.average());
                    w.song.picture = Some(pic);
                    w.backdrop = Some(Picture::blurred(img))
                }
            }
        }
        if self.tint.is_none() {
            self.tint = colors.first().copied()
        }
    }
    /// Its pictures in the order [`draw`] finds them: the songs and then the artists, or the
    /// cover and then what lies behind the words.
    fn pictures(&self) -> Vec<Option<&Picture>> {
        match &self.body {
            Body::Period(p) => p.songs.iter().chain(&p.artists).map(|e| e.picture.as_ref()).collect(),
            Body::Words(w) => vec![w.song.picture.as_ref(), w.backdrop.as_ref()],
        }
    }
}

/// The day of the week of `day`, from Monday as 0. 1970-01-01 was a Thursday.
fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

/// The card of `s`, which is `back` spans before the one of `today`, or whose days are over when
/// `back` is not 0. Nothing when nothing was heard in it. `calendar` has the streak, `all` the days of a year.
pub fn stats_card(s: &stats::Summary, back: i64, calendar: Option<&history::Calendar>, all: Option<&history::History>, today: i64) -> Option<Card> {
    if s.plays == 0 {
        return None;
    }
    let plays = |n: u32| i18n::tn("{count} play", "{count} plays", u64::from(n));
    let songs = s
        .top_songs
        .iter()
        .take(SONGS)
        .map(|r| Entry { name: r.name.clone(), detail: r.detail.clone(), note: plays(r.plays), art: r.art.clone(), picture: None })
        .collect();
    let artists = s
        .top_artists
        .iter()
        .take(ARTISTS)
        .map(|r| Entry { name: r.name.clone(), detail: plays(r.plays), note: String::new(), art: r.art.clone(), picture: None })
        .collect();
    // The streak is the one of today, which a span gone by does not have.
    let streak = calendar
        .filter(|c| back == 0 && !c.empty && c.streak.current > 0)
        .map(|c| i18n::tn("{count}-day streak", "{count}-day streak", u64::from(c.streak.current)));
    let period = Period {
        period: stats::title(s.reach, back, s.from, s.to),
        minutes: format_count(s.ms / 60_000),
        minutes_label: tr("Minutes listened").into(),
        plays: plays(s.plays),
        streak,
        songs_label: tr("Top songs").into(),
        songs,
        artists_label: tr("Top artists").into(),
        artists,
        strip: strip(s, all, today),
    };
    Some(Card { kind: Kind::Stats, body: Body::Period(period), tint: None })
}

/// The days of a month or a year. A year needs `all`, the days of every year.
fn strip(s: &stats::Summary, all: Option<&history::History>, today: i64) -> Option<Strip> {
    let shown = (today + 1).min(s.to);
    match s.reach {
        stats::Reach::Span(stats::Span::Month) => {
            let n = (shown - s.from).clamp(0, s.bars.len() as i64) as usize;
            let t = history::thresholds(s.bars.iter().copied());
            let days = s.bars[..n].iter().map(|&ms| history::shade(ms, &t)).collect();
            Some(Strip { weeks: false, first: weekday(s.from), total: s.bars.len(), days })
        }
        stats::Reach::Span(stats::Span::Year) => {
            let h = all?;
            let ms: Vec<u64> = (s.from..shown).map(|d| h.days.get(&d).map_or(0, |v| v.ms)).collect();
            let t = history::thresholds(ms.iter().copied());
            let days = ms.iter().map(|&m| history::shade(m, &t)).collect();
            Some(Strip { weeks: true, first: weekday(s.from), total: (s.to - s.from).max(0) as usize, days })
        }
        _ => None,
    }
}

/// The lines of `l` at `chosen`, in the order of the song, without those that have no words,
/// four at most.
pub fn chosen_lines(l: &lyrics::Lyrics, chosen: &[usize]) -> Vec<String> {
    let mut at: Vec<usize> = chosen.iter().copied().filter(|&i| i < l.lines.len()).collect();
    at.sort_unstable();
    at.dedup();
    at.into_iter()
        .map(|i| l.lines[i].words.trim().to_owned())
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .take(LINES)
        .collect()
}

/// Whether the first letter of `s` is one of a script written from right to left.
fn starts_rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c as u32, 0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff))
}

/// The card of the lines of `l` at `chosen`, of `song`. Nothing when none of them has words.
pub fn words_card(song: &Track, l: &lyrics::Lyrics, chosen: &[usize]) -> Option<Card> {
    let lines = chosen_lines(l, chosen);
    if lines.is_empty() {
        return None;
    }
    let artist = if song.artist_names.is_empty() {
        song.artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")
    } else {
        song.artist_names.clone()
    };
    let rtl = l.is_rtl || starts_rtl(&lines[0]);
    let song_entry = Entry {
        name: item_title(&song.uri, &song.title).to_owned(),
        detail: i18n::label(&artist).to_owned(),
        note: String::new(),
        art: song.art.pick(300).unwrap_or_default(),
        picture: None,
    };
    Some(Card { kind: Kind::Lyrics, body: Body::Words(Words { lines, rtl, song: song_entry, backdrop: None }), tint: song.color })
}

/// The colors of a card that takes after `tint`: dark enough below white words, whatever the
/// cover is.
struct Palette {
    top: Color,
    bottom: Color,
    accent: Color,
    glow: Color,
}
fn palette(tint: Option<u32>) -> Palette {
    let (hue, sat, _) = Color::hex(tint.unwrap_or(PLAIN)).to_hsv();
    // A grey cover makes a grey card, not one of the hue its noise has.
    let sat = if sat < 0.12 { 0. } else { sat };
    Palette {
        top: Color::from_hsv(hue, (sat * 0.85).min(0.7), 0.3),
        bottom: Color::from_hsv(hue, (sat * 0.7).min(0.6), 0.075),
        accent: Color::from_hsv(hue, (sat * 0.6).min(0.42), 1.),
        glow: Color::from_hsv(hue, if sat > 0. { sat.max(0.5) } else { 0. }, 0.9),
    }
}

/// The part of a picture `w` by `h` that fills a place `aspect` times as wide as high, from its
/// middle.
fn crop(w: u32, h: u32, aspect: f32) -> Rect {
    let own = w as f32 / h.max(1) as f32;
    if own > aspect {
        let f = aspect / own;
        rect(0.5 - f * 0.5, 0., f, 1.)
    } else {
        let f = own / aspect;
        rect(0., 0.5 - f * 0.5, 1., f)
    }
}

/// One line of `s` in `a`, cut short when it does not fit.
fn words(ui: &mut Ui, a: Rect, s: &str, size: f32, weight: Weight, c: Color, align: TextAlign) {
    let s = s.lines().next().unwrap_or("").trim();
    if s.is_empty() || a.width() < 4. {
        return;
    }
    let style = TextStyle::new(size).weight(weight);
    let short = fitted(ui, s, &style, a.width());
    let s = short.as_ref().map_or(s, |t| t.as_str());
    let l = match align {
        TextAlign::Left => ui.layout_text(s, &style),
        _ => ui.layout_text(s, &style.wrap(a.width() + 1.).align(align)),
    };
    ui.painter().text(vec2(a.left(), a.center().y - l.size.y * 0.5), &l, c)
}

/// The cover of `e` in `a`, `round` for an artist, or a note in its place.
fn art(ui: &mut Ui, a: Rect, e: &Entry, id: Option<ImageId>, round: bool) {
    let corner = if round { Corner::Capsule } else { Corner::Radius((a.width() * 0.16).round()) };
    let mut p = ui.painter();
    match (id, e.picture.as_ref()) {
        (Some(id), Some(pic)) => p.image(a, corner, id, crop(pic.w, pic.h, 1.), Color::WHITE),
        _ => {
            p.fill(a, corner, Color::white(0.12));
            p.icon(a.center(), a.width() * 0.42, if round { Icon::User } else { Icon::Music }, Color::white(0.6))
        }
    }
}

/// The mark of Fourify and its name in `a`, at its right end when `right`.
fn brand(ui: &mut Ui, a: Rect, right: bool) {
    const MARK: f32 = 26.;
    const GAP: f32 = 8.;
    let l = ui.layout_text(BRAND, &TextStyle::new(16.).weight(Weight::Bold));
    let x = if right { a.right() - MARK - GAP - l.size.x } else { a.left() };
    fourify_mark(ui, vec2(x + MARK * 0.5, a.center().y), MARK);
    ui.painter().text(vec2(x + MARK + GAP, a.center().y - l.size.y * 0.5), &l, Color::white(0.94))
}
fn brand_width(ui: &mut Ui) -> f32 {
    26. + 8. + ui.layout_text(BRAND, &TextStyle::new(16.).weight(Weight::Bold)).size.x
}

/// The colors of a card behind all of it, with light from above.
fn backdrop(ui: &mut Ui, a: Rect, p: &Palette, glow: ImageId) {
    let mut pt = ui.painter();
    pt.gradient(a, 0., p.top, p.bottom, vec2(0.25, 1.));
    pt.image(Rect::from_center_size(vec2(a.width() * 0.9, -a.height() * 0.04), Vec2::splat(a.width() * 1.6)), 0., glow, UV, p.glow.fade(0.4));
    pt.image(Rect::from_center_size(vec2(-a.width() * 0.1, a.height() * 1.02), Vec2::splat(a.width() * 1.2)), 0., glow, UV, p.glow.fade(0.14))
}

/// A word with an icon on a capsule. Returns its width.
fn chip(ui: &mut Ui, at: Vec2, i: Icon, s: &str, tint: Color) -> f32 {
    let l = ui.layout_text(s, &TextStyle::new(14.).weight(Weight::Semibold));
    let r = rect(at.x, at.y, chip_width(ui, s), 32.);
    let mut p = ui.painter();
    p.fill(r, Corner::Capsule, Color::white(0.1));
    p.icon(vec2(r.left() + 12. + 7.5, r.center().y), 15., i, tint);
    p.text(vec2(r.left() + 12. + 15. + 7., r.center().y - l.size.y * 0.5), &l, WHITE);
    r.width()
}
fn chip_width(ui: &mut Ui, s: &str) -> f32 {
    12. + 15. + 7. + ui.layout_text(s, &TextStyle::new(14.).weight(Weight::Semibold)).size.x.ceil() + 14.
}

/// The size of a day of `s` in a strip `w` wide, the room between two, and how high it is.
fn day_cells(s: &Strip, w: f32) -> (f32, f32, f32) {
    if s.weeks {
        let gap = 2.;
        let cols = (s.first + s.total).div_ceil(7).max(1);
        let cell = ((w + gap) / cols as f32 - gap).min(14.);
        (cell, gap, 7. * cell + 6. * gap)
    } else {
        let gap = 3.;
        let cell = ((w + gap) / s.total.max(1) as f32 - gap).min(18.);
        (cell, gap, cell)
    }
}

/// The days of `s` from the top left of `a`.
fn days(ui: &mut Ui, a: Rect, s: &Strip, p: &Palette) {
    let shades = [Color::white(0.08), p.accent.fade(0.3), p.accent.fade(0.5), p.accent.fade(0.74), p.accent];
    let color = |i: usize| s.days.get(i).map_or(Color::white(0.035), |&k| shades[usize::from(k.min(4))]);
    let (cell, gap, _) = day_cells(s, a.width());
    let mut pt = ui.painter();
    for i in 0..s.total {
        let (c, r) = if s.weeks { ((s.first + i) / 7, (s.first + i) % 7) } else { (i, 0) };
        let at = rect(a.left() + c as f32 * (cell + gap), a.top() + r as f32 * (cell + gap), cell, cell);
        pt.fill(at, cell * 0.28, color(i))
    }
}

/// Draws `card` over all of `ui`, with the pictures of [`Card::pictures`] at `ids`.
fn draw(ui: &mut Ui, card: &Card, ids: &[Option<ImageId>], glow: ImageId) {
    let a = rect(0., 0., W, H);
    let p = palette(card.tint);
    match &card.body {
        Body::Period(d) => draw_period(ui, a, d, &p, ids, glow),
        Body::Words(d) => draw_words(ui, a, d, &p, ids, glow),
    }
}

fn draw_period(ui: &mut Ui, a: Rect, d: &Period, p: &Palette, ids: &[Option<ImageId>], glow: ImageId) {
    backdrop(ui, a, p, glow);
    let inner = a.shrink(PAD);
    let (x, w) = (inner.left(), inner.width());
    let head = rect(x, inner.top(), w, 30.);
    brand(ui, head, true);
    let bw = brand_width(ui);
    words(ui, rect(x, head.top(), w - bw - 20., 30.), &d.period, 21., Weight::Bold, WHITE, TextAlign::Left);
    // The plays and the streak at the end of the line of the minutes, or under it.
    let label = ui.layout_text(&d.minutes_label, &TextStyle::new(17.).weight(Weight::Semibold)).size.x;
    let chips: Vec<(Icon, &str)> = std::iter::once((Icon::Play, d.plays.as_str())).chain(d.streak.as_deref().map(|s| (Icon::Sparkles, s))).collect();
    let chips_w = chips.iter().map(|(_, s)| chip_width(ui, s) + 8.).sum::<f32>() - 8.;
    let beside = label + 20. + chips_w <= w;
    // The artists keep the bottom, and the songs at least this much above them.
    const ROW: f32 = 44.;
    let n = d.songs.len().max(1);
    let artists_h = if d.artists.is_empty() { 0. } else { 26. + 48. };
    let strip_h = d.strip.as_ref().map_or(0., |s| day_cells(s, w).2 + 24.);
    let rest = 14. + 32. + if beside { 0. } else { 40. } + 24. + strip_h + 26. + n as f32 * ROW + 18. + artists_h;
    // The minutes as large as they fit, in the width and in what the rest leaves.
    let room = inner.height() - head.height() - rest;
    let mut size = 96.;
    let big = loop {
        let l = ui.layout_text(&d.minutes, &TextStyle::new(size).weight(Weight::Black));
        if (l.size.x <= w && l.size.y * 0.94 <= room) || size <= 48. {
            break l;
        }
        size -= 4.
    };
    let mut y = head.bottom() + 14.;
    ui.painter().text(vec2(x - size * 0.03, y), &big, WHITE);
    y += big.size.y * 0.94;
    words(ui, rect(x, y, w, 32.), &d.minutes_label, 17., Weight::Semibold, p.accent, TextAlign::Left);
    let (mut cx, cy) = if beside { (x + w - chips_w, y) } else { (x, y + 40.) };
    for (i, s) in chips {
        cx += chip(ui, vec2(cx, cy), i, s, p.accent) + 8.
    }
    y = cy + 32. + 24.;
    if let Some(s) = &d.strip {
        days(ui, rect(x, y, w, 0.), s, p);
        y += strip_h;
    }
    let artists_top = inner.bottom() - artists_h;
    words(ui, rect(x, y, w, 18.), &d.songs_label, 14., Weight::Bold, p.accent, TextAlign::Left);
    y += 26.;
    let rh = ((artists_top - 18. - y) / n as f32).clamp(36., 60.);
    let note_w = d.songs.iter().map(|e| ui.layout_text(&e.note, &TextStyle::new(13.5).weight(Weight::Medium)).size.x.ceil()).fold(0., f32::max).min(w * 0.3);
    for (i, e) in d.songs.iter().enumerate() {
        let row = rect(x, y + i as f32 * rh, w, rh);
        let mid = row.center().y;
        words(ui, rect(x, row.top(), 20., rh), &(i + 1).to_string(), 15., Weight::Bold, Color::white(0.62), TextAlign::Center);
        let c = (rh - 10.).min(48.);
        art(ui, rect(x + 30., mid - c * 0.5, c, c), e, ids.get(i).copied().flatten(), false);
        let tx = x + 30. + c + 14.;
        let tw = row.right() - tx - note_w - 14.;
        if e.detail.is_empty() {
            words(ui, rect(tx, row.top(), tw, rh), &e.name, 16.5, Weight::Semibold, WHITE, TextAlign::Left);
        } else {
            words(ui, rect(tx, mid - 21., tw, 22.), &e.name, 16.5, Weight::Semibold, WHITE, TextAlign::Left);
            words(ui, rect(tx, mid + 1., tw, 19.), &e.detail, 13.5, Weight::Regular, Color::white(0.66), TextAlign::Left);
        }
        words(ui, rect(row.right() - note_w, row.top(), note_w, rh), &e.note, 13.5, Weight::Medium, Color::white(0.72), TextAlign::Right);
    }
    if d.artists.is_empty() {
        return;
    }
    words(ui, rect(x, artists_top, w, 18.), &d.artists_label, 14., Weight::Bold, p.accent, TextAlign::Left);
    let top = artists_top + 26.;
    const GAP: f32 = 12.;
    let cw = (w - GAP * (ARTISTS - 1) as f32) / ARTISTS as f32;
    for (i, e) in d.artists.iter().enumerate() {
        let cx = x + i as f32 * (cw + GAP);
        art(ui, rect(cx, top + 2., 44., 44.), e, ids.get(d.songs.len() + i).copied().flatten(), true);
        words(ui, rect(cx + 54., top + 4., cw - 54., 21.), &e.name, 15., Weight::Semibold, WHITE, TextAlign::Left);
        words(ui, rect(cx + 54., top + 25., cw - 54., 18.), &e.detail, 12.5, Weight::Regular, Color::white(0.66), TextAlign::Left);
    }
}

fn draw_words(ui: &mut Ui, a: Rect, d: &Words, p: &Palette, ids: &[Option<ImageId>], glow: ImageId) {
    match (ids.get(1).copied().flatten(), d.backdrop.as_ref()) {
        (Some(id), Some(b)) => {
            let mut pt = ui.painter();
            pt.fill(a, 0., p.bottom);
            pt.image(a, 0., id, crop(b.w, b.h, a.width() / a.height()), Color::WHITE);
            pt.fill(a, 0., p.bottom.fade(0.22));
            pt.gradient(a, 0., Color::black(0.28), Color::black(0.7), vec2(0., 1.))
        }
        _ => backdrop(ui, a, p, glow),
    }
    let inner = a.shrink(PAD);
    let (x, w, rtl) = (inner.left(), inner.width(), d.rtl);
    let align = if rtl { TextAlign::Right } else { TextAlign::Left };
    brand(ui, rect(x, inner.top(), w, 30.), rtl);
    // The song at the bottom: its cover, its title and its artists.
    const COVER: f32 = 64.;
    let foot = rect(x, inner.bottom() - COVER, w, COVER);
    let cover_x = if rtl { foot.right() - COVER } else { foot.left() };
    art(ui, rect(cover_x, foot.top(), COVER, COVER), &d.song, ids.first().copied().flatten(), false);
    let tx = if rtl { foot.left() } else { foot.left() + COVER + 16. };
    let tw = w - COVER - 16.;
    words(ui, rect(tx, foot.top() + 7., tw, 26.), &d.song.name, 19., Weight::Bold, WHITE, align);
    words(ui, rect(tx, foot.top() + 35., tw, 22.), &d.song.detail, 15., Weight::Medium, Color::white(0.74), align);
    // The lines, as large as they fit between.
    let top = inner.top() + 30. + 32.;
    let room = foot.top() - 32. - top;
    let mut size = 46.;
    let (lines, gap) = loop {
        let style = TextStyle::new(size).weight(Weight::Bold).wrap(w).align(align);
        let lines: Vec<_> = d.lines.iter().map(|s| ui.layout_text(s, &style)).collect();
        let gap = size * 0.42;
        let high = lines.iter().map(|l| l.size.y).sum::<f32>() + gap * lines.len().saturating_sub(1) as f32;
        if high <= room || size <= 18. {
            break (lines, gap);
        }
        size -= 2.
    };
    let high = lines.iter().map(|l| l.size.y).sum::<f32>() + gap * lines.len().saturating_sub(1) as f32;
    // A little above the middle, where the eye looks first.
    let mut y = top + ((room - high) * 0.46).max(0.);
    for l in &lines {
        ui.painter().text(vec2(x, y), l, WHITE);
        y += l.size.y + gap
    }
}

/// The window of [`render`]: it uploads the pictures of the card once and draws it.
struct Painting<'a> {
    card: &'a Card,
    ids: Option<Vec<Option<ImageId>>>,
    glow: Option<ImageId>,
}
impl App for Painting<'_> {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let glow = *self.glow.get_or_insert_with(|| crate::ui_kit::glow(ctx));
        let card = self.card;
        let ids = self
            .ids
            .get_or_insert_with(|| {
                let add = |ctx: &mut Context, p: &Picture| ctx.add_image_with_mips(p.w, p.h, p.rgba.clone(), rust_glass::mip_levels(&p.rgba, p.w, p.h));
                card.pictures().into_iter().map(|p| p.map(|p| add(ctx, p))).collect()
            })
            .clone();
        let id = Id::new("share-card");
        let layer = ctx.layer(id, Order::Content);
        let screen = ctx.screen;
        let mut ui = Ui::new(ctx, layer, id, screen);
        draw(&mut ui, card, &ids, glow)
    }
}

/// A card made: its pixels, opaque, and the same as a PNG.
pub struct Made {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub png: Vec<u8>,
    /// The color under it, for programs that take no alpha.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub under: [u8; 3],
}

/// One card at a time has a GPU of its own.
static ONE: Mutex<()> = Mutex::new(());

/// Draws `card` with a GPU device of its own, which is gone again once it returns.
pub fn render(card: &Card) -> Result<Made, String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (w, h) = PIXELS;
    let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Vec<u8>, String> {
        // The device, its textures and the glyphs of the fonts all go with `host`.
        let mut host = Headless::new(w, h, SCALE)?;
        host.ctx.theme.dark = true;
        crate::add_fonts(&mut host.ctx);
        let mut app = Painting { card, ids: None, glow: None };
        host.step(&mut app, 1. / 60., &[]);
        host.step(&mut app, 1. / 60., &[]);
        Ok(host.pixels())
    }));
    let mut rgba = drawn.map_err(|_| "the card could not be drawn".to_owned())??;
    if rgba.len() != (w * h * 4) as usize {
        return Err("the card came back without its pixels".into());
    }
    let [_, r, g, b] = palette(card.tint).bottom.to_hex().to_be_bytes();
    let under = [r, g, b];
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        for (c, u) in px[..3].iter_mut().zip(under) {
            *c = ((u32::from(*c) * a + u32::from(u) * (255 - a) + 127) / 255) as u8
        }
        px[3] = 255
    }
    let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&rgb, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
    Ok(Made { w, h, rgba, png, under })
}

/// Gets the covers of `card` from the cache of covers or the web, as the window does.
fn fetch(rt: &tokio::runtime::Handle, jobs: &Jobs, card: &mut Card) {
    let urls = card.urls();
    if urls.is_empty() {
        return;
    }
    let got = rt.block_on(futures_util::future::join_all(urls.iter().map(|u| jobs.picture(u))));
    let images: HashMap<String, DynamicImage> =
        urls.into_iter().zip(got).filter_map(|(u, bytes)| Some((u, image::load_from_memory(&bytes?).ok()?))).collect();
    card.dress(&images)
}

/// A card made, and a picture of it for the screen with its smaller levels, so that the window
/// only hands them on.
pub struct Ready {
    made: Arc<Made>,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    mips: Vec<Vec<u8>>,
}
impl Ready {
    /// `made` with a picture no higher than `px`.
    fn of(made: Made, px: u32) -> Self {
        let (w, h) = if px < made.h { worker::fitted(made.w, made.h, px) } else { (made.w, made.h) };
        let rgba = if (w, h) == (made.w, made.h) {
            made.rgba.clone()
        } else {
            let full = image::RgbaImage::from_raw(made.w, made.h, made.rgba.clone()).map(DynamicImage::ImageRgba8).unwrap_or_default();
            worker::resized(&full, w, h, fast_image_resize::FilterType::Lanczos3).into_rgba8().into_raw()
        };
        let mips = rust_glass::mip_levels(&rgba, w, h);
        Self { made: Arc::new(made), w, h, rgba, mips }
    }
}

/// The card on screen: made on its way, then shown to be copied or saved.
pub struct Preview {
    kind: Kind,
    opened: f64,
    closing: Option<f64>,
    rx: Option<mpsc::Receiver<Result<Ready, String>>>,
    made: Option<Arc<Made>>,
    image: Option<ImageId>,
}

/// The size of the card in the dialog on `screen`, in points.
fn frame(screen: Rect) -> (f32, f32) {
    let high = screen.height() - 60. - (48. + 38. + 14. + 18. + 40.);
    let wide = screen.width() - 60. - 48.;
    let h = high.min(wide * H / W).clamp(160., 540.);
    (h * W / H, h)
}

/// What a copy or a save on its thread has to tell, for the next frame of the window.
static NEWS: Mutex<Vec<(Icon, String)>> = Mutex::new(Vec::new());
static FRESH: AtomicBool = AtomicBool::new(false);
fn tell_later(icon: Icon, text: String) {
    NEWS.lock().unwrap_or_else(|e| e.into_inner()).push((icon, text));
    FRESH.store(true, Ordering::Release);
    tray::wake()
}
fn tell(ctx: &mut Context) {
    if !FRESH.load(Ordering::Acquire) || !FRESH.swap(false, Ordering::AcqRel) {
        return;
    }
    for (icon, text) in NEWS.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
        ctx.toast(Some(icon), text)
    }
}

/// The folder of pictures of this account. A phone has [`PHONE_PICTURES`] instead.
#[cfg(not(target_os = "android"))]
fn pictures() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        setup::pictures_dir()
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Pictures"))
    }
}

/// "Fourify Stats 2026-12-26 14.03.22", at `local_ms` on the clock of this computer, without what
/// a file name cannot have.
fn file_name(kind: &str, local_ms: i64) -> String {
    let (y, m, d) = model::civil_from_days(local_ms.div_euclid(stats::DAY));
    let s = local_ms.rem_euclid(stats::DAY) / 1000;
    let name = format!("{BRAND} {kind} {y:04}-{m:02}-{d:02} {:02}.{:02}.{:02}", s / 3600, s / 60 % 60, s % 60);
    name.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).collect()
}

/// A file `stem.png` in `dir` that is not there yet: `stem (2).png` and on when it is.
fn free_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.png"));
    if !first.exists() {
        return first;
    }
    (2..1000).map(|n| dir.join(format!("{stem} ({n}).png"))).find(|p| !p.exists()).unwrap_or(first)
}

/// Writes `png` to a new file of `dir`, which is made when it is not there. Returns the file.
fn save_in(dir: &Path, stem: &str, png: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = free_path(dir, stem);
    std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?.write_all(png)?;
    Ok(path)
}

/// Where a phone saves cards, which its gallery shows: see `crate::android::save_picture`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub const PHONE_PICTURES: &str = "Pictures/Fourify";
/// How long a card that was shared waits for the app it went to, which may read it only when
/// the message is sent.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const SHARED_FOR: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// "Fourify Stats 2026-12-26 14.03.22" for a card of `kind` made now.
fn file_name_now(kind: Kind) -> String {
    let local = session::now_ms() as i64 + i64::from(stats::utc_offset()) * 60_000;
    file_name(kind.name(), local)
}

/// The folder where a phone keeps a card to save or share until Android has taken it, the one of
/// res/xml/updates.xml.
#[cfg(target_os = "android")]
fn cards_dir() -> PathBuf {
    rustify_core::user_data::data_dir().join("cards")
}

/// Removes the cards of `dir` that are older than [`SHARED_FOR`] at `now`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn forget_shared(dir: &Path, now: std::time::SystemTime) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for entry in list.flatten() {
        let path = entry.path();
        let made = entry.metadata().and_then(|m| m.modified());
        let old = made.is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > SHARED_FOR));
        if old && path.extension().is_some_and(|e| e == "png") {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn save_card(made: Arc<Made>, kind: Kind) {
    let stem = file_name_now(kind);
    #[cfg(not(target_os = "android"))]
    let run = move || {
        let dir = pictures().map(|p| p.join(BRAND));
        match dir.as_deref().map(|d| save_in(d, &stem, &made.png)) {
            Some(Ok(_)) => {
                let folder = dir.map(|d| d.display().to_string()).unwrap_or_default();
                tell_later(Icon::Check, tf("Saved to {folder}", &[("folder", &folder)]))
            }
            _ => tell_later(Icon::Warning, tr("Couldn't save the card").into()),
        }
    };
    // An app writes only to its own folders on Android, which the gallery does not show. The card
    // waits in one until Android has put it in `PHONE_PICTURES`.
    #[cfg(target_os = "android")]
    let run = move || {
        let saved = save_in(&cards_dir(), &stem, &made.png).is_ok_and(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let saved = crate::android::save_picture(&path, &name);
            let _ = std::fs::remove_file(&path);
            saved
        });
        if saved {
            tell_later(Icon::Check, tf("Saved to {folder}", &[("folder", PHONE_PICTURES)]))
        } else {
            tell_later(Icon::Warning, tr("Couldn't save the card").into())
        }
    };
    if std::thread::Builder::new().name("Save card".into()).spawn(run).is_err() {
        tell_later(Icon::Warning, tr("Couldn't save the card").into())
    }
}

/// Opens the share menu of Android for the card. The card stays in [`cards_dir`] for the app it
/// goes to, and the next share removes it after a day.
#[cfg(target_os = "android")]
fn share_card(made: Arc<Made>, kind: Kind) {
    let stem = file_name_now(kind);
    let run = move || {
        let dir = cards_dir();
        forget_shared(&dir, std::time::SystemTime::now());
        let shared = save_in(&dir, &stem, &made.png).is_ok_and(|path| crate::android::share_picture(&path, tr("Share")));
        if !shared {
            tell_later(Icon::Warning, tr("Couldn't share the card").into())
        }
    };
    if std::thread::Builder::new().name("Share card".into()).spawn(run).is_err() {
        tell_later(Icon::Warning, tr("Couldn't share the card").into())
    }
}

/// What was pressed in the dialog.
#[derive(Default)]
struct Pressed {
    close: bool,
    save: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    copy: bool,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    share: bool,
}

/// The dialog of `m` above the window, `t` of the way in: the card, or a place for it while it is
/// made, and its buttons.
fn dialog(ctx: &mut Context, m: &Preview, t: f32, reduce: bool) -> Pressed {
    let closing = m.closing.is_some();
    let screen = ctx.screen;
    let (iw, ih) = frame(screen);
    let area = Rect::from_center_size(screen.center(), vec2((iw + 48.).max(340.), 48. + 38. + 14. + ih + 18. + 40.));
    let block = ctx.layer(Id::new("share-scrim"), Order::Modal);
    ctx.interact(Id::new("share-block"), screen, screen, block, Sense::Click);
    {
        let mut p = ctx.painter(block, screen);
        if !reduce && t > 0.01 {
            p.blur(screen, 0., 16. * t);
        }
        p.fill(screen, 0., Color::black(0.44 * t));
    }
    let mut pressed = Pressed { close: (!closing && ctx.pressed_outside(area)) || ctx.input.take_key(Key::Escape), ..Default::default() };
    let ready = m.made.is_some() && !closing;
    let panel_rect = area.scale_from_center(1. - 0.05 * (1. - t), 1. - 0.05 * (1. - t));
    ctx.clear_focus_list();
    Panel::new(("share-modal", m.opened.to_bits()), panel_rect)
        .presence(t)
        .order(Order::Popup)
        .padding(24.)
        .corner(30.)
        .show(ctx, |ui| {
            ui.opacity = t;
            ui.spacing = 0.;
            let head = row(ui, 38.);
            text(ui, sub(head, 0., 0., head.width() - 48., 38.), tr("Share"), 23., Weight::Bold, WHITE);
            if icon(ui, "share-close", sub(head, head.width() - 38., 0., 38., 38.), Icon::Close, tr("Close"), false) {
                pressed.close = true
            }
            ui.space(14.);
            let r = row(ui, ih);
            let pic = Rect::from_center_size(r.center(), vec2(iw, ih));
            match m.image {
                Some(id) => {
                    let mut p = ui.painter();
                    p.shadow(pic, 16., 18., Color::black(0.32));
                    p.image(pic, 16., id, UV, Color::WHITE)
                }
                None => {
                    ui.painter().fill(pic, 16., Color::white(0.05));
                    spinner(ui, pic.center(), 0.7)
                }
            }
            ui.space(18.);
            let b = row(ui, 40.);
            let save_w = button_width(ui, tr("Save"), 14., 52., 112.);
            ui.add_enabled(ready, |ui| {
                // A phone sends it on most of the time, and saves it to the gallery beside that.
                if cfg!(target_os = "android") {
                    let share_w = button_width(ui, tr("Share"), 14., 52., 112.);
                    pressed.share = pill(ui, "share-send", sub(b, b.width() - share_w, 0., share_w, 40.), tr("Share"), Some(Icon::Share), true);
                    pressed.save = pill(ui, "share-save", sub(b, b.width() - share_w - 10. - save_w, 0., save_w, 40.), tr("Save"), Some(Icon::Download), false);
                } else {
                    let copy_w = if cfg!(windows) { button_width(ui, tr("Copy"), 14., 52., 112.) } else { 0. };
                    pressed.save = pill(ui, "share-save", sub(b, b.width() - save_w, 0., save_w, 40.), tr("Save"), Some(Icon::Download), true);
                    pressed.copy = cfg!(windows) && pill(ui, "share-copy", sub(b, b.width() - save_w - 10. - copy_w, 0., copy_w, 40.), tr("Copy"), Some(Icon::Copy), false);
                }
            });
        });
    pressed
}

#[cfg(windows)]
fn copy_card(made: Arc<Made>) {
    let run = move || {
        let dib = clipboard::dib(&made.rgba, made.w, made.h, made.under);
        match clipboard::put_image(&made.png, &dib) {
            Ok(()) => tell_later(Icon::Check, tr("Copied").into()),
            Err(_) => tell_later(Icon::Warning, tr("Couldn't copy the card").into()),
        }
    };
    if std::thread::Builder::new().name("Copy card".into()).spawn(run).is_err() {
        tell_later(Icon::Warning, tr("Couldn't copy the card").into())
    }
}

impl Desk {
    /// Shares the lines of the lyrics of `song` at `lines`: makes a card of them and shows it, to
    /// be copied or saved. The lyrics are those the window has already, and `lines` are indexes
    /// of their `lines`; four at most count, in the order of the song, and those without words are
    /// left out.
    pub fn lyrics_card(&mut self, ctx: &mut Context, song: &Track, lines: Vec<usize>) {
        let page = self.pages.get(&Route::Lyrics(song.uri.clone())).cloned();
        let card = match page.as_deref() {
            Some(Page::Lyrics(l)) => words_card(song, l, &lines),
            _ => None,
        };
        match card {
            Some(card) => self.share(ctx, card),
            None => ctx.toast(Some(Icon::Info), tr("Lyrics unavailable")),
        }
    }

    /// Shares what was heard in the span on the Stats page.
    pub fn share_stats(&mut self, ctx: &mut Context, s: &stats::Summary) {
        let calendar = self.v.stats.index.calendar(ctx);
        let all = history::history(ctx).map(|h| h.days_with(&stats::live(&h)));
        let today = stats::today();
        let choice = self.v.stats.choice;
        let back = if choice.going(today) { 0 } else { choice.back.max(1) };
        if let Some(card) = stats_card(s, back, calendar.as_deref(), all.as_ref(), today) {
            self.share(ctx, card)
        }
    }

    /// Opens the dialog of `card` at once, and makes the card on a thread of its own.
    fn share(&mut self, ctx: &mut Context, card: Card) {
        self.drop_share(ctx);
        let kind = card.kind;
        let (tx, rx) = mpsc::channel();
        let px = (frame(ctx.screen).1 * ctx.pixels_per_point).round().max(64.) as u32;
        let jobs = self.jobs.clone();
        let rt = tokio::runtime::Handle::try_current().ok();
        let made = std::thread::Builder::new().name("Share card".into()).spawn(move || {
            let mut card = card;
            if let Some(rt) = rt {
                fetch(&rt, &jobs, &mut card)
            }
            let _ = tx.send(render(&card).map(|m| Ready::of(m, px)));
            tray::wake()
        });
        if made.is_err() {
            ctx.toast(Some(Icon::Warning), tr("Couldn't make the card"));
            return;
        }
        self.v.share = Some(Preview { kind, opened: ctx.time, closing: None, rx: Some(rx), made: None, image: None });
        ctx.request_repaint()
    }

    pub fn close_share(&mut self, now: f64) {
        if let Some(m) = self.v.share.as_mut().filter(|m| m.closing.is_none()) {
            m.closing = Some(now)
        }
    }

    /// Closes the dialog at once and frees its picture.
    pub fn drop_share(&mut self, ctx: &mut Context) {
        if let Some(id) = self.v.share.take().and_then(|m| m.image) {
            ctx.remove_image(id)
        }
    }

    /// The dialog of a card to share, and what a copy or a save had to tell.
    pub fn share_modal(&mut self, ctx: &mut Context) {
        tell(ctx);
        let Some(mut m) = self.v.share.take() else {
            return;
        };
        let now = ctx.time;
        if m.closing.is_none() {
            match m.rx.as_ref().map(mpsc::Receiver::try_recv) {
                Some(Ok(Ok(r))) => {
                    m.image = Some(ctx.add_image_with_mips(r.w, r.h, r.rgba, r.mips));
                    m.made = Some(r.made);
                    m.rx = None;
                    ctx.request_repaint()
                }
                Some(Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected)) => {
                    m.rx = None;
                    m.closing = Some(now);
                    ctx.toast(Some(Icon::Warning), tr("Couldn't make the card"))
                }
                Some(Err(mpsc::TryRecvError::Empty)) | None => {}
            }
        }
        let reduce = self.extra.reduce;
        let closing = m.closing.is_some();
        let t = if reduce {
            if closing {
                0.
            } else {
                1.
            }
        } else if let Some(closed) = m.closing {
            (1. - stage::phase(now, closed, 0.20)).clamp(0., 1.)
        } else {
            stage::phase(now, m.opened, 0.24)
        };
        if closing && t <= 0.001 {
            if let Some(id) = m.image.take() {
                ctx.remove_image(id)
            }
            return;
        }
        if t < 1. {
            ctx.request_repaint();
        }
        let pressed = dialog(ctx, &m, t, reduce);
        if let Some(made) = m.made.as_ref().filter(|_| !closing) {
            if pressed.save {
                save_card(made.clone(), m.kind)
            }
            #[cfg(windows)]
            if pressed.copy {
                copy_card(made.clone())
            }
            #[cfg(target_os = "android")]
            if pressed.share {
                share_card(made.clone(), m.kind)
            }
        }
        if pressed.close && !closing {
            m.closing = Some(now)
        }
        self.v.share = Some(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(uri: &str, artist: &str, day: i64, ms: u64) -> stats::Play {
        stats::Play {
            at: (day * stats::DAY) as u64 + 12 * 3_600_000,
            ms,
            tz: 0,
            uri: uri.into(),
            title: format!("Song {uri}"),
            artists: vec![ArtistRef { uri: format!("spotify:artist:{artist}"), name: artist.into() }],
            art: format!("https://i.scdn.co/image/{uri}"),
            ..Default::default()
        }
    }

    fn english() -> bool {
        i18n::current() == i18n::Language::English
    }

    /// Seven songs heard 7 to 1 times this week, by four artists.
    fn week(today: i64) -> stats::Summary {
        let mut plays = Vec::new();
        for (n, artist) in ["Ada", "Ada", "Bo", "Cy", "Cy", "Dee", "Ada"].iter().enumerate() {
            for _ in 0..7 - n {
                plays.push(play(&format!("s{n}"), artist, today, 180_000))
            }
        }
        let (from, to) = stats::Span::Week.days(today, 0);
        stats::summarize(stats::Span::Week, from, to, &plays, 0)
    }

    #[test]
    fn a_stats_card_has_the_top_five_songs_and_three_artists() {
        let today = model::days_from_civil(2026, 12, 26);
        let s = week(today);
        let card = stats_card(&s, 0, None, None, today).unwrap();
        assert_eq!((card.kind, card.tint), (Kind::Stats, None));
        let Body::Period(p) = &card.body else { panic!("a period") };
        let songs: Vec<&str> = p.songs.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(songs, ["Song s0", "Song s1", "Song s2", "Song s3", "Song s4"]);
        assert_eq!((p.songs[0].detail.as_str(), p.songs[0].art.as_str()), ("Ada", "https://i.scdn.co/image/s0"));
        let artists: Vec<&str> = p.artists.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(artists, ["Ada", "Cy", "Bo"], "Ada 7 + 6 + 1, Cy 4 + 3, Bo 5");
        assert_eq!(p.minutes, format_count(28 * 3));
        assert_eq!((p.strip.as_ref(), p.streak.as_ref()), (None, None), "a week has no strip, and no streak without a calendar");
        let urls: Vec<String> = (0..5).chain([6]).map(|n| format!("https://i.scdn.co/image/s{n}")).collect();
        assert_eq!(card.urls(), urls, "an artist has the cover of their last song, and Cy and Bo that of one there already");
        if english() {
            assert_eq!(p.period, "This week");
            assert_eq!((p.plays.as_str(), p.songs[0].note.as_str(), p.songs[4].note.as_str()), ("28 plays", "7 plays", "3 plays"));
            assert_eq!(p.artists[0].detail, "14 plays");
        }
    }

    #[test]
    fn nothing_heard_makes_no_card() {
        let today = model::days_from_civil(2026, 12, 26);
        let (from, to) = stats::Span::Day.days(today, 0);
        assert!(stats_card(&stats::summarize(stats::Span::Day, from, to, &[], 0), 0, None, None, today).is_none());
    }

    #[test]
    fn a_month_shows_its_days_up_to_today() {
        let today = model::days_from_civil(2026, 12, 10);
        let (from, to) = stats::Span::Month.days(today, 0);
        let plays = [play("a", "Ada", from, 60_000), play("b", "Ada", today, 600_000)];
        let s = stats::summarize(stats::Span::Month, from, to, &plays, 0);
        let card = stats_card(&s, 0, None, None, today).unwrap();
        let Body::Period(p) = &card.body else { panic!("a period") };
        let strip = p.strip.as_ref().unwrap();
        assert!(!strip.weeks);
        assert_eq!((strip.total, strip.days.len()), (31, 10));
        assert_eq!(strip.first, 1, "1 December 2026 is a Tuesday");
        assert!(strip.days[0] > 0 && strip.days[9] >= strip.days[0] && strip.days[1..9].iter().all(|&d| d == 0));
        if english() {
            assert_eq!(p.period, "December 2026");
        }
    }

    #[test]
    fn a_year_takes_its_days_from_all_that_was_heard() {
        let today = model::days_from_civil(2026, 3, 1);
        let (from, to) = stats::Span::Year.days(today, 0);
        let plays = [play("a", "Ada", from + 2, 60_000), play("b", "Bo", today, 60_000)];
        let mut all = history::History::default();
        for p in &plays {
            all.add(p)
        }
        let s = stats::summarize(stats::Span::Year, from, to, &plays, 0);
        let without = stats_card(&s, 0, None, None, today).unwrap();
        let Body::Period(p) = &without.body else { panic!("a period") };
        assert!(p.strip.is_none(), "not before the history is read");
        let card = stats_card(&s, 0, None, Some(&all), today).unwrap();
        let Body::Period(p) = &card.body else { panic!("a period") };
        let strip = p.strip.as_ref().unwrap();
        assert!(strip.weeks);
        assert_eq!((strip.total, strip.days.len(), strip.first), (365, (today - from + 1) as usize, 3));
        assert_eq!(strip.days.iter().filter(|&&d| d > 0).count(), 2);
        if english() {
            assert_eq!(p.period, "2026");
        }
    }

    #[test]
    fn only_the_span_of_today_has_the_streak() {
        let today = model::days_from_civil(2026, 12, 26);
        let mut all = history::History::default();
        for day in today - 2..=today {
            all.add(&play("a", "Ada", day, 60_000))
        }
        let calendar = history::Calendar::of(&all, today);
        let streak = |back| {
            let card = stats_card(&week(today), back, Some(&calendar), None, today).unwrap();
            let Body::Period(p) = card.body else { panic!("a period") };
            p.streak
        };
        assert!(streak(1).is_none());
        let now = streak(0).unwrap();
        if english() {
            assert_eq!(now, "3-day streak")
        }
    }

    fn lyrics(lines: &[&str], rtl: bool) -> lyrics::Lyrics {
        lyrics::Lyrics { lines: lines.iter().map(|w| lyrics::LyricLine { words: (*w).into(), ..Default::default() }).collect(), is_rtl: rtl, ..Default::default() }
    }

    #[test]
    fn the_lines_chosen_go_in_the_order_of_the_song() {
        let l = lyrics(&["One", "  Two  ", "♪", "", "Three", "Four", "Five", "Six"], false);
        assert_eq!(chosen_lines(&l, &[4, 1, 1, 99]), ["Two", "Three"], "sorted, once each, and only lines there are");
        assert_eq!(chosen_lines(&l, &[2, 3, 0]), ["One"], "no line without words");
        assert_eq!(chosen_lines(&l, &[0, 1, 4, 5, 6, 7]), ["One", "Two", "Three", "Four"], "four at most");
        assert!(chosen_lines(&l, &[]).is_empty());
    }

    #[test]
    fn a_lyrics_card_has_the_song_and_its_direction() {
        let song = Track {
            uri: "spotify:track:x".into(),
            title: "Gece".into(),
            artists: vec![ArtistRef { uri: "spotify:artist:a".into(), name: "Ada".into() }, ArtistRef { uri: String::new(), name: "Bo".into() }],
            color: Some(0x335577),
            ..Default::default()
        };
        assert!(words_card(&song, &lyrics(&["♪"], false), &[0]).is_none());
        assert!(words_card(&song, &lyrics(&["One"], false), &[3]).is_none());
        let card = words_card(&song, &lyrics(&["Bir", "İki"], false), &[1, 0]).unwrap();
        assert_eq!((card.kind, card.tint), (Kind::Lyrics, Some(0x335577)));
        let Body::Words(w) = &card.body else { panic!("words") };
        assert_eq!((w.lines.clone(), w.rtl), (vec!["Bir".to_owned(), "İki".to_owned()], false));
        assert_eq!((w.song.name.as_str(), w.song.detail.as_str(), w.song.art.as_str()), ("Gece", "Ada, Bo", ""));
        let Body::Words(w) = words_card(&song, &lyrics(&["قلبي"], false), &[0]).unwrap().body else { panic!("words") };
        assert!(w.rtl, "Arabic goes from the right even when the lyrics do not say so");
        let Body::Words(w) = words_card(&song, &lyrics(&["1 2 3"], true), &[0]).unwrap().body else { panic!("words") };
        assert!(w.rtl);
    }

    #[test]
    fn the_card_is_dark_whatever_its_cover() {
        for tint in [None, Some(0xffffff), Some(0xffee00), Some(0x00ff66), Some(0x0000ff), Some(0x000000), Some(0x808080)] {
            let p = palette(tint);
            assert!(p.bottom.luma() < 0.1 && p.top.luma() < 0.36, "{tint:?}");
            assert!(p.accent.luma() > 0.6, "{tint:?}: the accent reads on it");
        }
        let (_, sat, _) = palette(Some(0x808080)).top.to_hsv();
        assert_eq!(sat, 0., "grey stays grey");
    }

    #[test]
    fn covers_are_cut_from_their_middle() {
        assert_eq!(crop(100, 100, 1.), rect(0., 0., 1., 1.));
        assert_eq!(crop(160, 90, 1.), rect(0.5 - 90. / 320., 0., 90. / 160., 1.));
        let r = crop(100, 100, 0.8);
        assert!((r.left() - 0.1).abs() < 1e-6 && (r.width() - 0.8).abs() < 1e-6);
    }

    #[test]
    fn a_card_takes_its_covers_and_their_color() {
        let today = model::days_from_civil(2026, 12, 26);
        let mut card = stats_card(&week(today), 0, None, None, today).unwrap();
        let red = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(400, 400, image::Rgb([200, 20, 20])));
        let images = HashMap::from([("https://i.scdn.co/image/s0".to_owned(), red.clone()), ("https://i.scdn.co/image/s2".to_owned(), red)]);
        card.dress(&images);
        let [_, r, g, b] = card.tint.unwrap().to_be_bytes();
        assert!(r.abs_diff(200) <= 1 && g.abs_diff(20) <= 1 && b.abs_diff(20) <= 1, "the color of the top song");
        let pictures = card.pictures();
        assert_eq!(pictures.len(), 5 + 3);
        // Bo, the third artist, has the cover of s2.
        assert_eq!(pictures.iter().map(|p| p.is_some()).collect::<Vec<_>>(), [true, false, true, false, false, false, false, true]);
        let p = pictures[0].unwrap();
        assert_eq!((p.w, p.h, p.rgba.len()), (SMALL_PX, SMALL_PX, (SMALL_PX * SMALL_PX * 4) as usize));
    }

    #[test]
    fn a_card_is_saved_in_a_file_of_its_own() {
        let ms = (model::days_from_civil(2026, 12, 26) * stats::DAY) + ((14 * 60 + 3) * 60 + 22) * 1000 + 999;
        assert_eq!(file_name("Stats", ms), "Fourify Stats 2026-12-26 14.03.22");
        assert_eq!(file_name("A/B: C?", 0), "Fourify AB C 1970-01-01 00.00.00");
        let dir = std::env::temp_dir().join(format!("fourify-share-{}", uuid::Uuid::new_v4())).join(BRAND);
        let first = save_in(&dir, "Fourify Stats", b"one").unwrap();
        let second = save_in(&dir, "Fourify Stats", b"two").unwrap();
        assert_eq!((first.file_name().unwrap(), second.file_name().unwrap()), ("Fourify Stats.png".as_ref(), "Fourify Stats (2).png".as_ref()));
        assert_eq!((std::fs::read(&first).unwrap(), std::fs::read(&second).unwrap()), (b"one".to_vec(), b"two".to_vec()));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn a_shared_card_waits_a_day_for_the_app_it_went_to() {
        let dir = std::env::temp_dir().join(format!("fourify-shared-{}", uuid::Uuid::new_v4()));
        let card = save_in(&dir, "Fourify Stats", b"card").unwrap();
        let other = dir.join("notes.txt");
        std::fs::write(&other, b"not a card").unwrap();
        let made = std::fs::metadata(&card).unwrap().modified().unwrap();
        forget_shared(&dir, made + SHARED_FOR - std::time::Duration::from_secs(60));
        assert!(card.exists(), "still on its way");
        forget_shared(&dir, made - std::time::Duration::from_secs(3600));
        assert!(card.exists(), "a clock that went back");
        forget_shared(&dir, made + SHARED_FOR + std::time::Duration::from_secs(60));
        assert!(!card.exists());
        assert!(other.exists(), "only cards go");
        forget_shared(&dir.join("none"), made);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_dialog_shows_the_card_as_large_as_it_fits() {
        let (w, h) = frame(rect(0., 0., 1400., 900.));
        assert!((w / h - 0.8).abs() < 1e-4 && h <= 540. && h > 400.);
        let (w, h) = frame(rect(0., 0., 400., 2000.));
        assert!(w <= 400. - 60. - 48. + 0.01 && (w / h - 0.8).abs() < 1e-4);
        let made = Made { w: 20, h: 25, rgba: vec![255; 20 * 25 * 4], png: Vec::new(), under: [0; 3] };
        let r = Ready::of(made, 10);
        assert_eq!((r.w, r.h, r.rgba.len()), (8, 10, 8 * 10 * 4));
        assert_eq!(r.mips, rust_glass::mip_levels(&r.rgba, 8, 10));
    }

    /// A cover of made up colors: stripes, rings or a gradient.
    fn fake_cover(seed: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(300, 300, |x, y| {
            let (fx, fy) = (x as f32 / 300., y as f32 / 300.);
            let ring = (((fx - 0.5).hypot(fy - 0.5) * (8. + seed as f32)).sin() * 0.5 + 0.5) * 255.;
            match seed % 4 {
                0 => image::Rgb([(230. * fx) as u8 + 20, 60, (200. * fy) as u8 + 40]),
                1 => image::Rgb([ring as u8, 120, 200]),
                2 => image::Rgb([30, (180. * fy) as u8 + 60, ring as u8]),
                _ => image::Rgb([240, (ring * 0.8) as u8, 40]),
            }
        }))
    }

    /// Draws the cards with the real renderer, from made up plays and covers, as PNGs in
    /// `SHARE_SHOTS`.
    #[test]
    #[ignore = "needs a GPU and SHARE_SHOTS"]
    fn share_shots() {
        let out = PathBuf::from(std::env::var_os("SHARE_SHOTS").expect("SHARE_SHOTS"));
        std::fs::create_dir_all(&out).unwrap();
        let today = model::days_from_civil(2026, 12, 26);
        let names = ["Midnight City (Extended Version) — Live at the Royal Albert Hall", "Slow Lights", "Gül Rengi Şafak", "Paper Roads", "Northern Glow"];
        let singers = ["M83", "Sezen Aksu & Ajda Pekkan", "Bo", "Cy", "Dee"];
        let mut plays = Vec::new();
        let mut all = history::History::default();
        for day in today - 400..=today {
            if (day * 7919).rem_euclid(9) == 0 {
                continue;
            }
            for i in 0..(day * 31).rem_euclid(12) {
                let k = ((day + i) * 13).rem_euclid(5) as usize;
                let mut p = play(&format!("t{k}"), singers[k], day, 150_000 + (i as u64 * 7_000));
                p.title = names[k].into();
                all.add(&p);
                plays.push(p)
            }
        }
        let calendar = history::Calendar::of(&all, today);
        let summary = |span: stats::Span| {
            let (from, to) = span.days(today, 0);
            let some: Vec<_> = plays.iter().filter(|p| (from..to).contains(&p.day())).cloned().collect();
            stats::summarize(span, from, to, &some, 0)
        };
        let images: HashMap<String, DynamicImage> = (0..5).map(|k| (format!("https://i.scdn.co/image/t{k}"), fake_cover(k))).collect();
        let song = |title: &str, artist: &str| Track {
            uri: "spotify:track:x".into(),
            title: title.into(),
            artist_names: artist.into(),
            art: ImageSet { sources: vec![ImageSource { url: "https://i.scdn.co/image/t1".into(), width: Some(300), height: Some(300) }] },
            ..Default::default()
        };
        let stats = |span| stats_card(&summary(span), 0, Some(&calendar), Some(&all), today);
        // A day long ago with two plays of a file without a cover.
        let lone = [play("file", "", today - 30, 200_000), play("file", "", today - 30, 200_000)].map(|mut p| {
            (p.title, p.art, p.artists) = ("Ocean Hours (demo).mp3".into(), String::new(), Vec::new());
            p
        });
        let sparse = stats_card(&stats::summarize(stats::Span::Day, today - 30, today - 29, &lone, 0), 30, Some(&calendar), Some(&all), today);
        let turkish = lyrics(&["Bir şarkı söyle bana", "Gecenin en karanlık yerinden", "♪", "Işıklar sönünce şehirde yalnız kalırım, çünkü sen yoksun"], false);
        let long = song("Gül Rengi Şafak Vakti Gelince Bütün Şehir Uyanır (Akustik Versiyon)", "Sezen Aksu, Ajda Pekkan, Tarkan");
        let make = |name: &str| match name {
            "card-stats-en" => stats(stats::Span::Month),
            "card-stats-year" => stats(stats::Span::Year),
            "card-stats-tr" => stats(stats::Span::Week),
            "card-stats-day" => stats(stats::Span::Day),
            "card-stats-sparse" => sparse.clone(),
            "card-lyrics" => words_card(&long, &turkish, &[0, 1, 2, 3]),
            "card-lyrics-plain" => words_card(&Track { art: ImageSet::default(), color: Some(0x1d6f5a), ..long.clone() }, &turkish, &[1]),
            _ => words_card(&song("أغنية الليل", "فيروز"), &lyrics(&["أنا لحبيبي وحبيبي إلي", "يا عصفورة بيضا لا بقى تسألي"], true), &[0, 1]),
        };
        let shots = [
            ("card-stats-en", i18n::Language::English),
            ("card-stats-year", i18n::Language::English),
            ("card-stats-tr", i18n::Language::Turkish),
            ("card-stats-day", i18n::Language::Turkish),
            ("card-stats-sparse", i18n::Language::English),
            ("card-lyrics", i18n::Language::Turkish),
            ("card-lyrics-plain", i18n::Language::Turkish),
            ("card-lyrics-rtl", i18n::Language::English),
        ];
        for (name, language) in shots {
            i18n::set(language);
            let mut card = make(name).unwrap();
            card.dress(&images);
            let made = render(&card).unwrap();
            assert_eq!((made.w, made.h, made.rgba.len()), (1080, 1350, 1080 * 1350 * 4));
            assert!(made.rgba.chunks_exact(4).all(|p| p[3] == 255), "opaque");
            std::fs::write(out.join(format!("{name}.png")), &made.png).unwrap();
        }
        i18n::set(i18n::Language::English);
    }

    /// Draws the dialog over a page, with a card and while one is made, as PNGs in `SHARE_SHOTS`.
    #[test]
    #[ignore = "needs a GPU and SHARE_SHOTS"]
    fn share_dialog_shots() {
        struct Shot {
            ready: Option<Ready>,
            preview: Option<Preview>,
            glow: Option<ImageId>,
        }
        impl App for Shot {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let g = *self.glow.get_or_insert_with(|| glow(ctx));
                background(ctx, g, 0x8056fa);
                let id = Id::new("dialog-shot");
                let layer = ctx.layer(id, Order::Content);
                let area = ctx.screen.shrink(28.);
                let mut ui = Ui::new(ctx, layer, id, area);
                page_title(&mut ui, tr("Stats"));
                para(&mut ui, "Fourify counts what this computer plays from Spotify, YouTube Music and your files.");
                if self.preview.is_none() {
                    let (made, image) = match self.ready.take() {
                        Some(r) => (Some(r.made), Some(ctx.add_image_with_mips(r.w, r.h, r.rgba, r.mips))),
                        None => (None, None),
                    };
                    self.preview = Some(Preview { kind: Kind::Stats, opened: 0., closing: None, rx: None, made, image });
                }
                if let Some(m) = &self.preview {
                    dialog(ctx, m, 1., false);
                }
            }
        }
        let out = PathBuf::from(std::env::var_os("SHARE_SHOTS").expect("SHARE_SHOTS"));
        std::fs::create_dir_all(&out).unwrap();
        let today = model::days_from_civil(2026, 12, 26);
        let mut card = stats_card(&week(today), 0, None, None, today).unwrap();
        let images: HashMap<String, DynamicImage> = (0..7).map(|k| (format!("https://i.scdn.co/image/s{k}"), fake_cover(k))).collect();
        card.dress(&images);
        let (w, h) = (1200, 860);
        let made = render(&card).unwrap();
        let px = (frame(rect(0., 0., w as f32, h as f32)).1).round() as u32;
        for (name, ready) in [("card-dialog", Some(Ready::of(made, px))), ("card-dialog-loading", None)] {
            let mut host = Headless::new(w, h, 1.).unwrap();
            host.ctx.theme.dark = true;
            host.ctx.theme.accent = ACCENT;
            host.ctx.theme.body_size = 15.;
            crate::add_fonts(&mut host.ctx);
            let mut app = Shot { ready, preview: None, glow: None };
            host.step(&mut app, 0.02, &[rust_glass::input::Event::Focus(true)]);
            host.settle(&mut app, 0.5);
            image::RgbaImage::from_raw(w, h, host.pixels()).unwrap().save(out.join(format!("{name}.png"))).unwrap();
        }
    }
}
