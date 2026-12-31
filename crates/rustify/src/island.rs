//! The floating island, the third version of the interface. The player is a piece of glass in the middle
//! at the bottom, and how far the song is runs around it as light. The library is a rail of covers on
//! the left, the places are words above the page, and the ground is dark and plain: the color of the
//! song is only seen as the light around the island.
use super::*;
use rust_glass::{context::Order, geometry::{lerp, smoothstep}, paint::{Feather, Painter}};
use shell::SLIDE;
use std::f32::consts::{FRAC_PI_2, PI};

/// The island at rest, and with all of its buttons under the pointer. It grows upwards and to the sides.
const REST: Vec2 = vec2(660., 88.);
const WIDE: Vec2 = vec2(820., 136.);
/// It is as round as it is high at rest.
const ROUND: f32 = REST.y * 0.5;
/// The narrowest one that holds the song and its buttons.
const LEAST: f32 = 540.;
/// Between the island and the bottom of the window.
const BELOW: f32 = 26.;
/// Between the glass and the middle of the light around it, and how thick that is.
const AROUND: f32 = 7.;
const LINE: f32 = 3.5;
/// From the right end of the resting island to the play button, and to the three buttons after it.
const PLAY: f32 = 244.;
const TOOLS: [f32; 3] = [118., 78., 38.];
/// Width of the rail with the covers of the library, and height of one of them with the space below.
const RAIL: f32 = 72.;
pub const RAIL_ITEM: f32 = 61.;
/// Between the rail and the page, on top of the gap.
const GUTTER: f32 = 14.;
/// Height of the line above the page.
const HEAD: f32 = 44.;
/// The page keeps this next to an open panel. With less the panel lies over it.
const PAGE_MIN: f32 = 380.;
/// The search is at least this wide before a word more has room, and at most this.
const FIELD: (f32, f32) = (170., 330.);
/// On a phone: between the island above the tabs and the light around it.
const PHONE_AROUND: f32 = 5.;

/// How the island is, from one frame to the next.
#[derive(Clone, Copy, Debug, Default)]
pub struct Island {
    /// All of its buttons are there.
    open: bool,
    /// Since when that is no longer what the pointer wants.
    since: f64,
    /// What a panel on the right takes away from the window.
    taken: f32,
}

/// Where the island is at rest and where with all of its buttons, in the window `s` up to `right`. It
/// stands in the middle of the window as long as the larger one fits there.
fn places(s: Rect, gap: f32, right: f32) -> (Rect, Rect) {
    let edge = gap.max(AROUND + 6.);
    let room = right - s.left() - 2. * edge;
    let (rest, wide) = (REST.x.min(room), WIDE.x.min(room));
    let mid = s.center().x.min(right - edge - wide * 0.5).round();
    let at = |w: f32, h: f32| rect((mid - w * 0.5).round(), s.bottom() - BELOW - h, w.round(), h);
    (at(rest, REST.y), at(wide, WIDE.y))
}
/// The color of the light for that of a song, stronger than what stands out on a page.
pub fn light_of(color: Color) -> Color {
    let (hue, sat, _) = color.to_hsv();
    Color::from_hsv(hue, (sat * 1.9).min(0.78), 0.96)
}
fn light() -> Color {
    light_of(accent_color())
}

/// A way around the rounded rectangle `a`, clockwise from the left end of its upper side.
struct Way {
    a: Rect,
    r: f32,
    /// The length of the upper side, of a corner and of the right side.
    parts: [f32; 3],
}
impl Way {
    fn new(a: Rect, r: f32) -> Self {
        let r = r.min(a.width() * 0.5).min(a.height() * 0.5);
        Self { a, r, parts: [a.width() - 2. * r, r * FRAC_PI_2, a.height() - 2. * r] }
    }
    fn long(&self) -> f32 {
        let [w, q, h] = self.parts;
        2. * (w + h) + 4. * q
    }
    /// The four sides, and the middle of the corner behind each of them.
    fn sides(&self) -> [(Vec2, Vec2, Vec2, f32); 4] {
        let (a, r) = (self.a, self.r);
        let (l, t, e, b) = (a.left() + r, a.top() + r, a.right() - r, a.bottom() - r);
        [
            (vec2(l, a.top()), vec2(e, a.top()), vec2(e, t), -FRAC_PI_2),
            (vec2(a.right(), t), vec2(a.right(), b), vec2(e, b), 0.),
            (vec2(e, a.bottom()), vec2(l, a.bottom()), vec2(l, b), FRAC_PI_2),
            (vec2(a.left(), b), vec2(a.left(), t), vec2(l, t), PI),
        ]
    }
    /// The place that is `at` points along it.
    fn point(&self, at: f32) -> Vec2 {
        let mut left = at.clamp(0., self.long());
        let q = self.parts[1];
        for (from, to, mid, start) in self.sides() {
            let side = (to - from).length();
            if left <= side {
                return if side < 0.001 { from } else { from.lerp(to, left / side) };
            }
            left -= side;
            if left <= q {
                let angle = start + left / self.r.max(0.001);
                return mid + vec2(angle.cos(), angle.sin()) * self.r;
            }
            left -= q
        }
        self.sides()[0].0
    }
}
/// How the light around something is drawn.
pub struct Ring {
    pub line: f32,
    /// How much of the way it has gone, from 0 to 1.
    pub done: f32,
    pub from: Color,
    pub to: Color,
    /// How far it shines. 0 draws the line alone.
    pub shine: f32,
}
/// The light that runs around `a` with corners of `r`, over a faint line for the whole way.
pub fn ring(p: &mut Painter, a: Rect, r: f32, ring: Ring) {
    let (way, line) = (Way::new(a, r), ring.line);
    let around = |p: &mut Painter, width: f32, color: Color| p.stroke(a.expand(width * 0.5), Corner::Circular(way.r + width * 0.5), width, color);
    around(p, line, Color::white(0.1));
    let at = ring.done.clamp(0., 1.) * way.long();
    if at < 0.5 {
        return;
    }
    let head = way.point(at);
    if ring.shine > 0. {
        // The glow is the whole way drawn wide and faint, of which only the part behind the head shows.
        let [w, q, h] = way.parts;
        let (first, second) = (w + q + h * 0.5, 2. * w + 3. * q + h * 1.5);
        let (far, soft, mid) = (ring.shine * 3., ring.shine * 1.4, a.center().y);
        let (left, right) = (a.left() - far, a.right() + far);
        let (up, down) = ((a.top() - far, mid), (mid, a.bottom() + far));
        let start = a.left() + way.r - soft;
        let mut seen = vec![(start, if at < first { head.x + soft * 0.5 } else { right }, up, (soft, if at < first { soft } else { 0. }))];
        if at > first {
            let part = at < second;
            seen.push((if part { head.x - soft * 0.5 } else { left }, right, down, (if part { soft } else { 0. }, 0.)))
        }
        if at > second {
            seen.push((left, head.x.max(left + 1.), up, (0., soft)))
        }
        for (from, to, (top, bottom), (fade_in, fade_out)) in seen {
            let part = Rect { min: vec2(from, top), max: vec2(to, bottom) };
            if part.width() < 1. {
                continue;
            }
            let mask = p.add_mask(part, 0., false, Feather { left: fade_in, right: fade_out, ..Default::default() });
            p.with_mask(mask, |p| {
                for (width, alpha) in [(1.9, 0.05), (1.25, 0.08), (0.65, 0.14)] {
                    around(p, line + ring.shine * width, ring.to.fade(alpha))
                }
            })
        }
    }
    // The line itself, side after side and corner after corner.
    let color = |x: f32| ring.from.lerp(ring.to, (x / at).clamp(0., 1.));
    let mut gone = 0.;
    for (from, to, mid, start) in way.sides() {
        let side = (to - from).length();
        let part = (at - gone).min(side);
        if part > 0.01 {
            let end = from.lerp(to, part / side);
            let b = Rect { min: from.min(end), max: from.max(end) }.expand(line * 0.5);
            let (first, last) = (color(gone), color(gone + part));
            let back = end.x < from.x || end.y < from.y;
            let (first, last) = if back { (last, first) } else { (first, last) };
            p.gradient(b, Corner::Capsule, first, last, if (end.x - from.x).abs() > (end.y - from.y).abs() { vec2(1., 0.) } else { vec2(0., 1.) })
        }
        gone += side;
        let part = (at - gone).min(way.parts[1]);
        if part > 0.01 {
            p.arc(mid, way.r + line * 0.5, line, start, part / way.r, color(gone), color(gone + part))
        }
        gone += way.parts[1];
        if gone >= at {
            break;
        }
    }
    p.fill(Rect::from_center_size(head, Vec2::splat(line * 1.5)), Corner::Capsule, ring.to.lerp(Color::WHITE, 0.55))
}

/// What is said on Home at a time on the clock of this computer, in milliseconds.
fn greeting(now: i64) -> &'static str {
    match now.div_euclid(3_600_000).rem_euclid(24) {
        5..=11 => tr("Good morning"),
        12..=17 => tr("Good afternoon"),
        18..=21 => tr("Good evening"),
        _ => tr("Good night"),
    }
}
/// The three words above the page. What else there is follows in a menu.
fn words() -> [(Icon, &'static str, Route); 3] {
    [(Icon::Home, "Home", Route::home()), (Icon::Books, "Library", Route::library()), (Icon::Search, "Discover", Route::Search(String::new()))]
}
/// Where the parts of the line above the page are, `widths` being those of the words: the arrows, the
/// words, the menu with the rest, the search and the picture. Returns also how many words have room.
fn head_parts(a: Rect, widths: &[f32]) -> ([Rect; 5], usize) {
    let (w, h) = (a.width(), a.height());
    let back = rect(a.left() - 8., a.top(), if w < 460. { 36. } else { 72. }, h);
    let me = sub(a, w - h, 0., h, h);
    let from = back.right() + if w < 460. { 2. } else { 10. };
    let room = me.left() - 10. - from - FIELD.0 - 14. - 36.;
    let mut used = 0.;
    let fit = widths.iter().take_while(|w| {
        used += **w;
        used <= room
    }).count();
    let words = rect(from, a.top(), widths[..fit].iter().sum(), h);
    let more = rect(words.right(), a.top(), 36., h);
    let field = (me.left() - 10. - more.right() - 14.).clamp(60., FIELD.1);
    ([back, words, more, rect(me.left() - 10. - field, a.top() + (h - 40.) * 0.5, field, 40.), me], fit)
}

impl Desk {
    /// Whether the island shows all of its buttons, and how far that has come. `a` is where it was.
    fn island_opens(&mut self, ctx: &mut Context, a: Rect) -> f32 {
        let over = ctx.input.pointer.is_some_and(|p| a.expand(AROUND + 4.).contains(p)) && self.v.menu.is_none();
        let held = self.v.island.open && (ctx.any_active() || ctx.popup_open(Self::more_id()) || self.dj.open);
        // A finger does not rest on it, so all of it is always there.
        let wants = phone::touch() || held || over && (self.v.island.open || !ctx.any_active());
        let (now, v) = (ctx.time, &mut self.v.island);
        if wants == v.open {
            v.since = now
        } else {
            // It neither jumps up at a pointer on its way elsewhere, nor away from one that slips off.
            let wait = if wants { 0.09 } else { 0.35 };
            if now - v.since >= wait {
                (v.open, v.since) = (wants, now)
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(wait - (now - v.since) + 0.001))
            }
        }
        ctx.animate_bool(Id::new("island-open"), self.v.island.open, Tuning::new(0.32, 1.)).clamp(0., 1.)
    }
    /// The light of the song on the ground, around the island `a`.
    pub fn island_glow(&self, ctx: &mut Context, g: ImageId, a: Rect, wide: f32) {
        let plays = self.audio.now_playing.is_some();
        let on = ctx.animate(Id::new("island-glow"), if !plays { 0.3 } else if self.audio.is_playing() { 1. } else { 0.62 }, Tuning::new(0.8, 1.));
        let color = css::active().bg_glow.filter(|c| c.a > 0.).unwrap_or_else(|| light().fade(0.4));
        let size = vec2(a.width() * lerp(1.75, 2.6, wide), lerp(a.height() * 6., ctx.screen.height() * 1.3, wide));
        ctx.background().image(Rect::from_center_size(vec2(a.center().x, a.bottom() + 6.), size), 0., g, UV, color.fade(on))
    }
    /// How far the song is, for the light around the island.
    fn island_done(&self) -> f32 {
        let speaks = self.audio.now_playing.as_ref().is_none_or(|t| t.narration.is_some());
        if speaks || self.audio.duration_ms == 0 {
            return 0.;
        }
        playback::displayed_progress(self.audio.position_ms, self.audio.duration_ms, self.v.seek)
    }
    /// The light around the island `a`, under its glass.
    fn island_ring(&self, ctx: &mut Context, a: Rect, around: f32, line: f32, shown: f32) {
        let plain = ctx.quality_in_effect() == rust_glass::Quality::Plain;
        let layer = ctx.layer(Id::new("island-light"), Order::Bar);
        let mut p = ctx.painter(layer, Rect::EVERYTHING);
        p.opacity = shown;
        // Nothing of the page is seen between the light and the glass.
        let round = ROUND.min(a.height() * 0.5) + around;
        p.fill(a.expand(around), Corner::Circular(round), css::active().bg_bottom.unwrap_or(GLASS_GROUND.1).fade(0.72));
        let ground = Ring { line, done: self.island_done(), from: light(), to: accent_color(), shine: if plain { 0. } else { 9. } };
        ring(&mut p, a.expand(around), round, ground)
    }

    pub fn island_layout(&mut self, ctx: &mut Context, g: ImageId) {
        let (t, s) = (self.look, ctx.screen);
        let gap = t.gap;
        self.v.library_typing = false;
        // It is always folded to covers. The page of the library has everything else.
        self.v.rail = true;
        self.v.library_edge = Rect::default();
        let top = if self.v.fullscreen { gap } else { chrome::top_inset(42.) };
        let side_open = self.v.pane != Pane::None;
        if side_open {
            self.v.last_pane = self.v.pane;
        }
        let editing = self.editing_mix();
        let (mix_t, mix_full) = if editing { self.mix_panel_motion(ctx) } else { (0., 0.) };
        let alone = mix_full >= 0.999;
        let slide = |ctx: &mut Context, name: &str, on: bool| ctx.animate_bool(Id::new(name), on, SLIDE).clamp(0., 1.);
        let pane = slide(ctx, "inspector", side_open);
        let away = slide(ctx, "library-away", self.v.fullscreen && self.v.expanded);
        let expand = slide(ctx, "expand", self.v.expanded);
        let lang_ease = if self.v.lang_at > 0. && !self.extra.reduce {
            let v = ((ctx.time - self.v.lang_at) / 0.34).clamp(0., 1.) as f32;
            if v < 1. {
                ctx.request_repaint();
            }
            Some(v * v * (3. - 2. * v))
        } else {
            None
        };
        let lang_alpha = lang_ease.unwrap_or(1.);
        let lang_slide = lang_ease.map_or(0., |e| 8. * (1. - e));

        // The island ends before an open panel, unless too little of it would be left. It goes there
        // once the pointer is off it: a button that was pressed stays where it is.
        let edge = s.right() - t.side - gap;
        let beside = edge - s.left() - 2. * gap >= LEAST;
        if !self.v.island.open {
            self.v.island.taken = if side_open && beside { t.side + gap } else { 0. }
        }
        let taken = ctx.animate(Id::new("island-taken"), self.v.island.taken, SLIDE);
        let (rest, wide) = places(s, gap, s.right() - taken);
        let before = rest.lerp(&wide, ctx.get::<f32>(Id::new("island-was")));
        let open = if expand < 0.5 { self.island_opens(ctx, before) } else { 0. };
        ctx.set(Id::new("island-was"), open);
        let bar = rest.lerp(&wide, open).snap(ctx.pixels_per_point);
        self.island_glow(ctx, g, rest, expand);

        // The panel and the rail go down to the bottom where the island leaves them room.
        let above = wide.top() - AROUND - gap;
        let bottom = s.bottom() - gap;
        let low = lerp(if beside { bottom } else { above }, bottom, expand);
        // In a small window the panel lies over the page, below the search.
        let covers = edge - gap - RAIL - gap - 2. * (gap + GUTTER) < PAGE_MIN;
        let from = if covers { lerp(top + HEAD + 8., top, expand) } else { top };
        let inspector = Rect { min: vec2(s.right() - (t.side + gap) * pane, from), max: vec2(s.right() - (t.side + gap) * pane + t.side, low) };
        let count = self.found(true).map_or(3, |i| i.len().max(1));
        let floor = if wide.left() - AROUND - 6. < gap + RAIL + 6. { lerp(above, bottom, expand) } else { bottom };
        let tall = (count as f32 * RAIL_ITEM + 20.).min(floor - top);
        let y = ((s.center().y - tall * 0.5).max(top)).min(floor - tall).round();
        let shelf = rect(gap - (RAIL + gap) * away, y, RAIL, tall);
        let mix = self.mix_place(s, shelf.right(), (top, above), mix_t, mix_full);
        let free = if editing { mix.docked.left().min(inspector.left()) } else { inspector.left() };
        let right = if covers && !editing || free - shelf.right() - 2. * gap < 310. { s.right() } else { free };
        let area = Rect { min: vec2(shelf.right() + gap, s.top()), max: vec2(right - gap, s.bottom()) };
        let page = area.shrink2(vec2(GUTTER, 0.));

        if away < 0.999 && !alone {
            Panel::new("library", shelf).padding(0.).corner(Corner::Circular(RAIL * 0.5)).presence(1. - mix_full).show(ctx, |ui| {
                let opacity = ui.opacity;
                ui.opacity = opacity * lang_alpha;
                // What scrolls ends within the round ends of the glass.
                let inside = ui.painter().add_mask(shelf, Corner::Circular(RAIL * 0.5), false, Default::default());
                let mask = std::mem::replace(&mut ui.mask, inside);
                self.items(ui, shelf.shrink2(vec2(0., 4.)), true);
                (ui.mask, ui.opacity) = (mask, opacity)
            });
        }
        let bare = (1. - expand * 2.).max(0.);
        let chrome = bare * (1. - mix_full);
        self.v.floating = Default::default();
        if bare > 0.001 {
            self.v.floating[0] = bar.expand(AROUND)
        }
        if editing {
            self.v.floating[4] = mix.now
        } else if covers && side_open {
            self.v.floating[4] = inspector
        }
        if chrome > 0.001 {
            let right = page.right().min(if editing { free - gap - GUTTER } else { page.right() });
            self.island_head(ctx, rect(page.left(), top, right - page.left(), HEAD), chrome, lang_alpha)
        }
        if !alone {
            // The page dissolves before the island, whose light then lies on the bare ground.
            let body = Rect { min: vec2(page.left(), top + HEAD), max: page.max };
            let insets = (16., s.bottom() - rest.top() + AROUND + 26.);
            self.content(ctx, body, chrome, insets, insets, (28., 176.), lang_alpha, lang_slide);
        }
        self.v.page_targets = self.v.right_targets.len();
        self.dj.anchor = dj::NOWHERE;
        if expand > 0.001 {
            let area = |left: f32, right: f32| Rect { min: vec2(left, top), max: vec2(right, s.bottom() - gap) };
            let left = if self.v.fullscreen { 0. } else { gap + RAIL };
            let end = s.right() - if side_open { t.side + gap } else { 0. };
            let now = Rect { max: vec2(lerp(page.right(), inspector.left() - gap - GUTTER, if covers { pane } else { 1. }).min(page.right()), page.max.y), ..page };
            self.stage(ctx, area(now.left(), now.right()), area(left + gap + GUTTER, end - gap - GUTTER), expand)
        }
        if editing && mix_t > 0.001 && expand < 0.999 {
            if mix_full < 0.001 && mix_t >= 0.999 {
                self.mix_edge(ctx, &mix)
            }
            let dense = Material { dark_range: (0.1, 0.2), ..ctx.theme.thick };
            Panel::new("mix-panel", mix.now).padding(0.).corner(t.radius).material(dense).presence(1. - expand).show(ctx, |ui| {
                ui.clip = ui.clip.intersect(mix.now);
                self.mix_panel(ui)
            });
        }
        if pane > 0.001 {
            // Over the page it has to be easier to read than glass is.
            let dense = if covers { Material { dark_range: (0.1, 0.16), ..ctx.theme.thick } } else { ctx.theme.thick };
            Panel::new("inspector", inspector).padding(16.).corner(t.radius).material(dense).show(ctx, |ui| {
                let opacity = ui.opacity;
                ui.opacity = opacity * lang_alpha;
                self.inspector(ui);
                ui.opacity = opacity;
            });
        }
        if expand < 0.999 {
            self.island_ring(ctx, bar, AROUND, LINE, 1. - expand);
            let dense = Material { dark_range: phone::DOCK, ..ctx.theme.thick };
            Panel::new("player", bar).padding(0.).corner(Corner::Circular(ROUND)).material(dense).presence(1. - expand).show(ctx, |ui| {
                let opacity = ui.opacity;
                ui.opacity = opacity * lang_alpha;
                self.island(ui, bar, rest, wide, open);
                ui.opacity = opacity;
            });
        }
        self.recent_searches(ctx);
        self.library_menu(ctx);
        self.places_menu(ctx);
        // What the island has no button for is in the menu.
        self.more_menu(ctx, if expand > 0.5 || self.v.island.open { f32::MAX } else { 0. });
        self.leave_mix(ctx)
    }

    /// What is on the island `a`: the song, its transport and three buttons, and with `t` on its way to 1
    /// also everything else. What is there at rest stays in its place while the island grows from
    /// `rest` to `wide`, so nothing moves away under the pointer.
    fn island(&mut self, ui: &mut Ui, a: Rect, rest: Rect, wide: Rect, t: f32) {
        let y = rest.center().y;
        let speaking = self.audio.now_playing.as_ref().is_some_and(|t| t.narration.is_some());
        if speaking {
            self.v.seek = None
        }
        let art = Rect::from_center_size(vec2(a.left() + ROUND, y), Vec2::splat(60.));
        self.now_cover_round(ui, art);
        let (r, h) = hit(ui, "expand", art, tr("Expand player"));
        ui.painter().fill(art, Corner::Capsule, Color::black(0.5 * h));
        ui.painter().icon(art.center(), 20., Icon::ArrowsOut, WHITE.fade(h));
        if r.clicked() {
            self.expand_player()
        } else if r.secondary_clicked {
            self.song_menu(ui.ctx)
        }
        let place = |x: f32, y: f32, z: f32| Rect::from_center_size(vec2(x, y), Vec2::splat(z));
        let play = rest.right() - PLAY;
        let from = art.right() + 14.;
        self.track_line(ui, rect(from, y - 22., play - 55. - 19. - 12. - from, 44.), 15.);

        let audio = self.audio.clone();
        if play_in(ui, "play", place(play, y, 48.), audio.is_playing(), audio.audio_loading || self.v.pending_play.is_some(), true) {
            self.toggle()
        }
        for (x, i, label, step) in [(play - 55., Icon::SkipBack, tr("Previous"), -1), (play + 55., Icon::SkipForward, tr("Next"), 1)] {
            if icon(ui, step, place(x, y, 38.), i, label, false) {
                self.skip(step)
            }
        }
        let pane = |ui: &mut Ui, desk: &mut Self, x: f32, i: Icon, label: &'static str, pane: Pane| {
            if icon(ui, label, place(x, y, 38.), i, tr(label), desk.v.pane == pane) {
                desk.flip(pane)
            }
        };
        pane(ui, self, rest.right() - TOOLS[0], Icon::Lyrics, "Lyrics", Pane::Lyrics);
        pane(ui, self, rest.right() - TOOLS[1], Icon::MusicQueue, "Queue", Pane::Queue);
        self.more_button(ui, place(rest.right() - TOOLS[2], y, 38.), self.v.island.open);

        let shown = smoothstep(0.45, 1., t);
        if shown <= 0.001 {
            return;
        }
        let opacity = ui.opacity;
        ui.opacity = opacity * shown;
        // Two more come in at the right end, where the island has the room.
        let more = wide.right() - rest.right();
        for (n, (i, label, what)) in [(Icon::Connect, "Devices", Pane::Connect), (Icon::TrackDetails, "Song details", Pane::Details)].into_iter().enumerate() {
            let x = 2. + n as f32 * 40.;
            if more >= x + 36. {
                pane(ui, self, rest.right() + x, i, label, what)
            }
        }
        let line = a.top() + 31.;
        // The DJ decides the order of its set, and its speech can be skipped.
        let dj = audio.context_uri == rustify_core::dj::URI;
        let (i, label) = match audio.repeat {
            _ if dj => (Icon::Music, tr("Skip speech")),
            RepeatMode::Off => (Icon::Repeat, tr("Repeat is off")),
            RepeatMode::Context => (Icon::Repeat, tr("Repeating all")),
            RepeatMode::Track => (Icon::RepeatOne, tr("Repeating this song")),
        };
        if !dj && icon(ui, "shuffle", place(a.left() + ROUND, line, 38.), Icon::Shuffle, tr("Shuffle"), audio.shuffle) {
            self.toggle_shuffle_active()
        }
        let mut x = a.left() + ROUND + 40.;
        if (!dj || speaking) && icon(ui, "repeat", place(x, line, 38.), i, label, !dj && audio.repeat != RepeatMode::Off) {
            if dj { self.dj_skip_speech(ui.ctx) } else { self.cycle_repeat_active() }
        }
        x += 24.;
        if self.dj_access == Some(true) {
            self.dj_button(ui, rect(x, line - 18., 36., 36.));
            x += 40.
        }
        let volume = 146.;
        let end = a.right() - 20. - volume;
        if !speaking {
            self.progress(ui, rect(x, line - 16., end - 8. - x, 32.))
        }
        self.volume(ui, rect(end, line - 17., volume, 34.));
        ui.opacity = opacity
    }

    /// The line above the page: back and forward, the places as words, the search and the listener.
    fn island_head(&mut self, ctx: &mut Context, a: Rect, shown: f32, lang_alpha: f32) {
        let ppp = ctx.pixels_per_point;
        let widths = words().map(|(_, label, _)| (ctx.measure(tr(label), 15., Weight::Bold).x + 24.).ceil());
        let (parts, fit) = head_parts(a, &widths);
        let [back, line, more, field, me] = parts.map(|r| r.snap(ppp));
        self.v.floating[1..4].copy_from_slice(&[back.union(more), field, me]);
        toolbar::afloat(ctx, "history", back, shown, |ui| self.history_pair(ui, back));
        toolbar::afloat(ctx, "words", line.union(more), shown, |ui| {
            let mut x = line.left();
            for ((_, label, route), w) in words().into_iter().zip(widths).take(fit) {
                let b = rect(x, line.top() + 4., w, line.height() - 8.);
                x += w;
                let (r, h) = hit(ui, label, b, tr(label));
                let on = self.word_open(&route);
                let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
                let gel = PressEffect::update(ui.ctx, &r, 1.);
                ui.painter().fill(gel.rect, Corner::Capsule, Color::white(0.07 * h * (1. - t)));
                center(ui, gel.rect, tr(label), 15., if on { Weight::Bold } else { Weight::Medium }, muted_color().lerp(text_color(), t.max(h * 0.8)));
                if r.clicked() {
                    self.open_word(route)
                }
            }
            self.v.more_places = Some((more, fit));
            let button = Rect::from_center_size(more.center(), Vec2::splat(36.));
            if toolbar::plain_icon(ui, "More pages", button, Icon::Ellipsis, ui.ctx.popup_open(Self::more_places_id())) {
                ui.ctx.toggle_popup(Self::more_places_id())
            }
        });
        Panel::new("search", field).presence(shown).corner(button_corner(field.height())).padding(0.).show(ctx, |ui| {
            let opacity = ui.opacity;
            ui.opacity = opacity * lang_alpha;
            let usual = std::mem::replace(&mut ui.ctx.theme.control_height, field.height());
            self.search_box(ui, field.width(), tr("What do you want to play?"));
            ui.ctx.theme.control_height = usual;
            ui.opacity = opacity;
        });
        region(ctx, "me", me, |ui| {
            ui.opacity = shown;
            self.me(ui, me.shrink(4.))
        })
    }
    /// All places of the line above the page in their order, the words first.
    pub fn island_places(&self) -> Vec<(Icon, &'static str, Route)> {
        words().into_iter().chain(self.places_above()).collect()
    }
    pub fn word_open(&self, route: &Route) -> bool {
        match route {
            Route::Search(_) => matches!(&self.route, Route::Search(q) if q.trim().is_empty()),
            Route::Library(_) => matches!(self.route, Route::Library(_)),
            _ => sidebar_index(&self.route) == sidebar_index(route),
        }
    }
    /// Goes to a place of that line. To discover something is no search yet, so the field stays alone.
    pub fn open_word(&mut self, route: Route) {
        if matches!(route, Route::Search(_)) {
            self.v.query.clear();
            (self.v.search_at, self.v.searching) = (None, false);
            let index = sidebar_index(&route).unwrap_or(usize::MAX);
            return self.navigate_side(route, index);
        }
        self.visit(route)
    }

    /// The greeting on Home with the kinds of music next to it. Returns another one that was pressed.
    pub fn island_welcome(&mut self, ui: &mut Ui, labels: &[&str], on: usize) -> Option<usize> {
        let title = greeting(stats::now_local());
        let (w, small) = (ui.available_width(), phone::on());
        let a = row(ui, if small { 42. } else { 54. });
        mark_heading(ui, a, title);
        let size = fit_title(ui, title, w, if small { &[30., 26., 22.] } else { &[40., 34., 28.] });
        text(ui, a, title, size, Weight::Bold, WHITE);
        let x = ui.ctx.measure(title, size, Weight::Bold).x + 26.;
        let all: f32 = labels.iter().map(|l| ui.ctx.measure(l, 13.5, Weight::Semibold).x + 32.).sum();
        if small || w - x < all.min(300.) {
            ui.space(10.);
            return pages::choice_line(ui, "facets", labels, on);
        }
        chip_line(ui, "facets", sub(a, x, 13., w - x, 32.), 0., labels, 13.5, Some(on)).filter(|n| *n != on)
    }
    /// The first cards of Home: a few of them as large pictures with their names on them, the others in
    /// lines below.
    pub fn island_first(&mut self, ui: &mut Ui, cards: &[Card]) {
        let w = ui.available_width();
        let cols = if w < 560. { 1 } else if w < 900. { 2 } else { 3 };
        let large = cols.min(cards.len());
        if large == 0 {
            return;
        }
        let gap = 18.;
        let wide = (w - gap * (cols - 1) as f32) / cols as f32;
        for (i, b) in cells(ui, large, cols, vec2(gap, gap), (wide * 0.56).clamp(150., 260.).round()) {
            let c = &cards[i];
            self.island_card(ui, i, b, c, self.audio.is_context_active(&c.uri))
        }
        let rest = &cards[large..];
        if rest.is_empty() {
            return;
        }
        ui.space(14.);
        // In one line where they have the room.
        let line = rest.len() as f32 * 232. - 12. <= w;
        let cols = if line { rest.len() } else { pages::columns(ui) };
        for (i, b) in cells(ui, rest.len(), cols, vec2(12., 10.), pages::entry_height()) {
            let c = &rest[i];
            self.entry(ui, large + i, b, c, self.audio.is_context_active(&c.uri))
        }
    }
    /// A card as a picture, with its name at the bottom.
    fn island_card(&mut self, ui: &mut Ui, n: usize, b: Rect, c: &Card, on: bool) {
        self.card(ui, ("entry", n, &c.uri), b, c, self.card_target(c), (b, false), |d, ui, r, h| {
            let b = b.shrink(press(ui, r) * 2.);
            d.cover(ui, b, &c.art, false, pages::fallback(c));
            let corner = Corner::Radius(cover_radius(b.width()));
            // The name has to be easy to read on any picture.
            ui.painter().gradient(b, corner, Color::black(0.), Color::black(0.74), vec2(0., 1.));
            ui.painter().fill(b, corner, Color::white(0.05 * h));
            let (z, side) = (46., 22.);
            let shown = d.play_shown(c, h);
            let w = b.width() - 2. * side - (z + 12.) * shown;
            text(ui, sub(b, side, b.height() - 65., w, 28.), item_title(&c.uri, &c.title), 21., Weight::Bold, if on { accent_color() } else { Color::WHITE });
            text(ui, sub(b, side, b.height() - 38., w, 20.), &i18n::subtitle(&strip_html(&c.subtitle)), 14., Weight::Regular, Color::white(0.78));
            d.card_play(ui, r.id, sub(b, b.width() - z - side + 2., b.height() - z - side + 4., z, z), c, shown)
        })
    }

    /// The light of the song on the ground of a phone, below what is on it.
    pub fn phone_glow(&self, ctx: &mut Context, g: ImageId) {
        if css::island() {
            let a = Self::phone_island(ctx.screen, ctx.screen.bottom() - phone::TABS, phone::MINI);
            let wide = ctx.animate_bool(Id::new("phone-glow"), self.v.expanded, SLIDE).clamp(0., 1.);
            self.island_glow(ctx, g, a, wide)
        }
    }
    /// Where the island is on a phone, above its `tabs`.
    pub fn phone_island(s: Rect, tabs: f32, high: f32) -> Rect {
        let edge = 14. + PHONE_AROUND;
        rect(s.left() + edge, tabs - high - PHONE_AROUND - 4., s.width() - 2. * edge, high)
    }
    /// The island above the tabs of a phone. The page fades into the ground behind them.
    pub fn island_dock(&mut self, ctx: &mut Context, mini: Option<Rect>, tabs: Rect, shown: f32) {
        let ground = css::active().bg_bottom.unwrap_or(Color::BLACK);
        let top = mini.map_or(tabs.top(), |m| m.center().y) - 44.;
        let layer = ctx.layer(Id::new("phone-shade"), Order::Bar);
        let mut p = ctx.painter(layer, ctx.screen);
        p.gradient(Rect { min: vec2(0., top), max: vec2(tabs.right(), tabs.top()) }, 0., ground.fade(0.), ground.fade(0.86 * shown), vec2(0., 1.));
        p.gradient(tabs, 0., ground.fade(0.86 * shown), ground.fade(0.98 * shown), vec2(0., 1.));
        drop(p);
        if let Some(m) = mini {
            self.island_ring(ctx, m, PHONE_AROUND, 3., shown);
            let dense = Material { dark_range: phone::DOCK, ..ctx.theme.thick };
            Panel::new("player", m).padding(0.).corner(Corner::Capsule).material(dense).presence(shown).show(ctx, |ui| self.mini_player(ui, m))
        }
        let id = Id::new("phone-tabs");
        let layer = ctx.layer(id, Order::Bar);
        let mut ui = Ui::new(ctx, layer, id, tabs);
        ui.opacity = shown;
        self.tab_row(&mut ui, tabs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_island_stays_in_the_window_and_its_buttons_in_their_places() {
        for w in 760..2400 {
            let (s, gap, side) = (rect(0., 0., w as f32, 700.), 18., 340.);
            let edge = s.right() - side - gap;
            for right in [s.right(), edge] {
                if right - 2. * gap < LEAST {
                    continue;
                }
                let (rest, wide) = places(s, gap, right);
                assert!(rest.left() >= AROUND && wide.left() >= AROUND && wide.right() <= right - AROUND, "{w}: {wide:?}");
                assert!(rest.width() >= LEAST - 30. && wide.width() >= rest.width() && rest.bottom() == wide.bottom(), "{w}: {rest:?}");
                // The name of the song keeps some room next to the play button.
                assert!(rest.width() - PLAY - 55. - 19. - 12. - 88. >= 90., "{w}: {rest:?}");
                assert!((wide.center().x - rest.center().x).abs() <= 1.);
            }
            assert!((places(s, gap, s.right()).0.center().x - s.center().x).abs() <= 1., "in the middle without a panel");
        }
    }
    #[test]
    fn the_light_goes_once_around() {
        for (a, r) in [(rect(10., 20., 674., 102.), 51.), (rect(0., 0., 834., 150.), 51.), (rect(5., 5., 300., 70.), 90.)] {
            let way = Way::new(a, r);
            let steps = 4000;
            let step = way.long() / steps as f32;
            assert!((way.point(0.) - way.point(way.long())).length() < 0.01, "it ends where it began");
            let mut before = way.point(0.);
            for n in 1..=steps {
                let now = way.point(n as f32 * step);
                assert!((now - before).length() <= step * 1.01, "it never jumps");
                assert!(now.x >= a.left() - 0.01 && now.x <= a.right() + 0.01 && now.y >= a.top() - 0.01 && now.y <= a.bottom() + 0.01);
                before = now
            }
            // Clockwise: from the top over the right to the bottom.
            assert!(way.point(way.long() * 0.25).x > way.point(0.).x && way.point(way.long() * 0.5).y > a.center().y);
        }
    }
    #[test]
    fn the_words_give_way_to_the_search() {
        let widths = [99., 84., 72.];
        let mut most = 0;
        for w in 300..1500 {
            let a = rect(122., 42., w as f32, HEAD);
            let ([back, words, more, field, me], fit) = head_parts(a, &widths);
            assert!(back.right() <= words.left() && words.right() <= more.left() && me.right() == a.right(), "{w}");
            assert!(more.right() <= field.left() && field.right() < me.left(), "{w}: {more:?} {field:?}");
            assert!(field.width() <= FIELD.1 && (fit == 0 || field.width() >= FIELD.0), "{w}: {field:?}");
            assert!(fit >= most, "more room never takes a word away");
            most = fit
        }
        assert_eq!(most, 3);
        // The smallest window has room for all of them.
        assert_eq!(head_parts(rect(122., 42., 760. - 122. - 32., HEAD), &widths).1, 3);
    }
    #[test]
    fn home_greets_by_the_clock() {
        let at = |h: i64, m: i64| greeting((20_000 * 24 + h) * 3_600_000 + m * 60_000);
        for (h, m, words) in [(4, 59, "Good night"), (5, 0, "Good morning"), (11, 59, "Good morning"), (12, 0, "Good afternoon"), (17, 59, "Good afternoon"), (18, 0, "Good evening"), (21, 59, "Good evening"), (22, 0, "Good night"), (0, 0, "Good night")] {
            assert_eq!(at(h, m), tr(words), "{h}:{m}")
        }
    }
}
