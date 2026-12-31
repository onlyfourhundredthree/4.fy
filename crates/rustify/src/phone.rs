//! The window on a phone: a line with the back button and the places on top, the page over the
//! whole width below it, and the song that plays above three tabs at the bottom. The big player
//! and the panels take the whole screen.
use super::*;
use rust_glass::geometry::lerp;
use shell::SLIDE;
use std::sync::atomic::{AtomicBool, Ordering};

/// Narrower windows than this are laid out as on a phone.
const NARROW: f32 = 600.;
/// From the edge of the screen to a page of the Spotify version, which has no room for the margins
/// of a window.
pub const MARGIN: f32 = 16.;
/// Whether the frame that is being drawn is laid out as on a phone.
static ON: AtomicBool = AtomicBool::new(false);
/// Height of the line above the page.
const HEAD: f32 = 52.;
/// Where toasts start: below that line, whose buttons they would cover.
pub const TOAST_TOP: f32 = HEAD + 6.;
/// Height of the tabs at the bottom.
pub const TABS: f32 = 58.;
/// Height of the song that plays, above the tabs.
pub const MINI: f32 = 60.;
/// Between the page and the edge of the screen in the glass version.
const EDGE: f32 = 12.;
/// The places in the line above the page, in the order they give way when there is no room.
const PLACES: [(Icon, &str); 6] = [
    (Icon::Heart, "Liked Songs"),
    (Icon::Chart, "Stats"),
    (Icon::Clock, "Recents"),
    (Icon::Flash, "Song quiz"),
    (Icon::Palette, "Themes"),
    (Icon::Folder, "Local files"),
];

/// Pixels per point a phone draws with at most, and with the energy saver. A phone's screen has
/// about three, more than its GPU fills in time while a page moves. With two text is still
/// sharp, and the GPU fills about half of them.
const DRAWN_PPP: f32 = 2.;
const DRAWN_PPP_SAVER: f32 = 1.5;

/// The part of the pixels of a screen with `scale` pixels per point that Android draws with, see
/// [`App::render_scale`]. The zoom of the app stays as it is.
pub fn render_scale(scale: f64, saver: bool) -> f32 {
    let most = if saver { DRAWN_PPP_SAVER } else { DRAWN_PPP };
    (most / scale as f32).min(1.)
}

/// Whether a window of this size gets the phone layout.
pub fn is_phone(screen: Rect) -> bool {
    screen.width() < NARROW
}
/// Settles at the start of a frame whether it is laid out as on a phone, and says so.
pub fn begin(screen: Rect) -> bool {
    let on = is_phone(screen);
    ON.store(on, Ordering::Relaxed);
    on
}
/// Whether the frame that is being drawn is laid out as on a phone. Pages ask this for their
/// margins.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Whether fingers do what a pointer does elsewhere: nothing rests on a row, so what a pointer
/// brings has to be there already.
pub fn touch() -> bool {
    cfg!(any(target_os = "android", target_os = "ios")) || on()
}
/// How much of a button shows that a pointer on its row brings, `h` being how much the pointer has.
pub fn shown(h: f32) -> f32 {
    if touch() { 1. } else { h }
}
/// How to queue a song, for a queue without any.
pub fn queue_words() -> &'static str {
    if touch() { tr("Swipe a song to the right to queue it") } else { tr("Right-click a song to queue it") }
}

/// How far a song goes to the right before letting go of it queues it, in points.
const PULL: f32 = 72.;
/// How much further than that it gives.
const PULL_GIVE: f32 = 30.;

/// A row under a finger that goes to the right.
#[derive(Clone, Copy, Default)]
struct Pull {
    /// How far the finger has gone.
    far: f32,
    /// Where the row is.
    at: rust_glass::animation::Spring,
    /// The last frame it was drawn in. One that comes back into view starts anew.
    frame: u64,
}
/// Lets a finger pull the row `b` to the right, on a phone. Draws what is behind it, and returns how
/// far it is and whether it was let go far enough to queue its song.
pub fn pull(ui: &mut Ui, id: Id, b: Rect) -> (f32, bool) {
    if touch() { pull_row(ui, id, b) } else { (0., false) }
}
fn pull_row(ui: &mut Ui, id: Id, b: Rect) -> (f32, bool) {
    let moved = ui.scroll_wheel(id, b, true, false).x;
    let (frame, finger) = (ui.ctx.frame, ui.ctx.input.swiped && !ui.ctx.input.glides);
    let mut s = ui.ctx.try_get::<Pull>(id).filter(|s| s.frame + 1 >= frame).unwrap_or_default();
    if moved != 0. && finger {
        s.far = (s.far + moved).max(0.)
    }
    let far_enough = s.far >= PULL;
    let mut done = false;
    if s.far > 0. && !ui.ctx.input.swiping {
        done = far_enough && ui.ctx.input.swipe_done;
        s.far = 0.
    }
    if s.far > 0. {
        s.at.set(s.far.min(PULL) + rust_glass::widgets::press::rubber_band((s.far - PULL).max(0.), PULL_GIVE))
    } else if s.at.value != 0. {
        // Back to its place.
        if s.at.step_within(0., Tuning::SNAP, ui.ctx.dt, 0.4) {
            ui.ctx.request_repaint()
        } else {
            s.at.set(0.)
        }
    } else {
        return (0., done);
    }
    s.frame = frame;
    ui.ctx.set(id, s);
    let x = s.at.value.max(0.);
    let lit = ui.ctx.animate_bool(id.with("far"), far_enough, Tuning::SNAP).clamp(0., 1.);
    let a = Rect { max: vec2(b.left() + (x - 4.).max(0.), b.bottom()), ..b };
    if a.width() > 1. {
        let clip = ui.clip;
        ui.clip = clip.intersect(a);
        let mut p = ui.painter();
        p.fill(a, (a.width() * 0.5).min(10.), accent_color().fade(lerp(0.2, 0.95, lit)));
        p.icon(a.center(), 20. + 3. * lit, Icon::Queue, accent_color().lerp(ink_color(), lit));
        drop(p);
        ui.clip = clip
    }
    (x, done)
}

/// How far the song above the tabs goes to a side before letting go of it changes the song, in points.
const TURN: f32 = 52.;
/// How far a song goes that was let go there, and from how far the next one comes.
const TURN_AWAY: f32 = 140.;
const TURN_IN: f32 = 60.;
/// How long it stays away for the next one to come, in seconds. Another device may take a while.
const TURN_WAIT: f64 = 1.;

/// The song above the tabs under a finger that goes to a side.
#[derive(Clone, Copy, Default)]
struct Turn {
    /// How far the finger has gone, to the left below 0.
    far: f32,
    /// Where the song is.
    at: rust_glass::animation::Spring,
    /// The side it was let go to, and until when it waits there.
    away: Option<(f32, f64)>,
    /// Until when the song that took its place comes in.
    comes: f64,
    song: Option<Id>,
    /// The last frame it was drawn in, as in [`Pull`].
    frame: u64,
}
/// What a [`Turn`] looks like in a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Turned {
    x: f32,
    /// 1 where letting go would change the song.
    lit: f32,
    /// This is the song that a swipe asked for, on its way in.
    comes: bool,
    /// The step to take, in the frame it was let go.
    step: i8,
}
impl Turned {
    /// How much of the song is seen.
    fn seen(&self) -> f32 {
        1. - (self.x / TURN_AWAY).powi(2).min(1.)
    }
    /// How much of the arrow is seen that it uncovers.
    fn arrow(&self) -> f32 {
        if self.comes { 0. } else { ((self.x.abs() - 16.) / (TURN - 16.)).clamp(0., 1.) }
    }
}
/// Lets a finger take the song in `b` to a side, on to the next one or back to the one before, as far
/// as `can` lets it. `song` tells when another one has come, and `still` leaves out what moves by itself.
fn turn(ui: &mut Ui, id: Id, b: Rect, song: Id, can: impl Fn(i8) -> bool, still: bool) -> Turned {
    let moved = ui.scroll_wheel(id, b, true, false).x;
    let (frame, now, dt) = (ui.ctx.frame, ui.ctx.time, ui.ctx.dt);
    let mut s = ui.ctx.try_get::<Turn>(id).filter(|s| s.frame + 1 >= frame).unwrap_or_default();
    if moved != 0. && ui.ctx.input.swiped && !ui.ctx.input.glides {
        s.far += moved;
        s.away = None
    }
    // To the left is on, as with the pages of a book.
    let way = if s.far < 0. { 1 } else { -1 };
    let far_enough = s.far.abs() >= TURN && can(way);
    let mut step = 0;
    if s.far != 0. && !ui.ctx.input.swiping {
        if far_enough && ui.ctx.input.swipe_done {
            step = way;
            s.away = Some((s.far.signum(), now + TURN_WAIT))
        }
        s.far = 0.
    }
    if s.song.replace(song) != Some(song) {
        if let Some((side, _)) = s.away.take() {
            s.at.set(-side * TURN_IN);
            s.comes = now + 0.4
        }
    }
    s.away = s.away.filter(|a| now < a.1);
    if s.far != 0. {
        s.at.set(if can(way) { s.far } else { rust_glass::widgets::press::rubber_band(s.far, 24.) })
    } else {
        let to = s.away.map_or(0., |a| a.0 * TURN_AWAY);
        if !still && s.at.value != to && s.at.step_within(to, Tuning::SNAP, dt, 0.4) {
            ui.ctx.request_repaint()
        } else {
            s.at.set(to)
        }
        if let Some((_, until)) = s.away {
            ui.ctx.request_repaint_after(Duration::from_secs_f64((until - now).max(0.)))
        }
    }
    s.frame = frame;
    ui.ctx.set(id, s);
    let lit = ui.ctx.animate_bool(id.with("far"), far_enough || s.away.is_some(), Tuning::SNAP).clamp(0., 1.);
    Turned { x: s.at.value, lit, comes: now < s.comes, step }
}

/// A plain region in front of the page. In a `region`, which is on the layer of the page, whatever was
/// pressed last is in front, and that would be the page.
fn in_front(ctx: &mut Context, id: &str, a: Rect, f: impl FnOnce(&mut Ui)) {
    let id = Id::new(id);
    let layer = ctx.layer(id, Order::Bar);
    f(&mut Ui::new(ctx, layer, id, a))
}

/// How dark the glass of the dock and of the player is, from the darkest to the lightest behind it.
pub const DOCK: (f32, f32) = (0.12, 0.26);

/// Play or pause as an icon alone.
fn plain_play(ui: &mut Ui, key: &str, a: Rect, playing: bool, busy: bool) -> bool {
    let (r, h) = hit(ui, key, a, if playing { tr("Pause") } else { tr("Play") });
    let gel = rust_glass::widgets::press::PressEffect::update(ui.ctx, &r, 1.);
    ui.painter().fill(gel.rect, Corner::Capsule, Color::white(0.1 * h));
    if busy {
        ui.in_rect("phone-wait", Rect::from_center_size(a.center(), Vec2::splat(22.)), |ui| ui.add(Spinner::new().size(22.).color(text_color())));
    } else {
        ui.painter().icon(gel.rect.center(), 27. * gel.scale, if playing { Icon::Pause } else { Icon::Play }, text_color())
    }
    r.clicked()
}

fn place_route(label: &str) -> Route {
    match label {
        "Liked Songs" => Route::item(LIKED),
        "Stats" => Route::Stats,
        "Recents" => Route::Recents(0),
        "Song quiz" => Route::Quiz,
        "Themes" => Route::Themes,
        _ => Route::Files,
    }
}

/// The three tabs: their icon, name and page.
fn tabs() -> [(Icon, &'static str, Route); 3] {
    let library = if css::spotify() { "Your Library" } else { "Library" };
    [(Icon::Home, "Home", Route::home()), (Icon::Search, "Search", Route::Search(String::new())), (Icon::Books, library, Route::library())]
}

impl Desk {
    pub fn phone_layout(&mut self, ctx: &mut Context) {
        let s = ctx.screen;
        let spotify = css::spotify();
        self.v.library_typing = false;
        let open = self.v.pane != Pane::None;
        if open {
            self.v.last_pane = self.v.pane
        }
        let slide = |ctx: &mut Context, name: &str, on: bool| ctx.animate_bool(Id::new(name), on, SLIDE).clamp(0., 1.);
        let expand = slide(ctx, "expand", self.v.expanded);
        let sheet = slide(ctx, "phone-sheet", open);
        let song = self.audio.now_playing.clone();
        // Under the big player and a panel that has come up there is nothing to see.
        let bare = (1. - expand * 2.).max(0.) * (1. - sheet).max(0.);
        let tabs = rect(0., s.bottom() - TABS, s.width(), TABS);
        let mini = song.as_ref().map(|_| if spotify {
            rect(8., tabs.top() - MINI, s.width() - 16., MINI - 4.)
        } else if css::island() {
            Self::phone_island(s, tabs.top(), MINI)
        } else {
            rect(EDGE, tabs.top() - MINI, s.width() - 2. * EDGE, MINI)
        });
        let dock = Rect { min: vec2(0., mini.map_or(tabs.top(), |m| m.top())), max: s.max };
        let head = rect(0., 0., s.width(), HEAD);
        self.v.floating = [dock, head, Rect::default(), Rect::default(), Rect::default()];
        self.dj.anchor = dj::NOWHERE;

        // The page runs on below the tabs, which leave room at its end.
        let insets = (if spotify { spotify::SIDE } else { EDGE }, s.bottom() - dock.top() + 16.);
        let main = Rect { min: vec2(0., HEAD), max: s.max };
        if spotify {
            let search = matches!(&self.route, Route::Search(q) if !q.is_empty());
            let body = if search { main.shrink2(vec2(MARGIN, 0.)) } else { main };
            self.content(ctx, body, bare, insets, insets, (0., 0.), 1., 0.);
            self.page_panel(ctx, main, 1. - expand);
            self.profile_sticky(ctx, main, bare);
        } else {
            let body = main.shrink2(vec2(EDGE, 0.));
            let below = if css::island() { 184. } else { 72. };
            self.content(ctx, body, bare, insets, insets, (28., below), 1., 0.);
        }
        self.v.page_targets = self.v.right_targets.len();
        if bare > 0.001 {
            self.phone_head(ctx, head, bare);
            self.dock(ctx, mini, tabs, bare)
        }
        if expand > 0.001 {
            if spotify {
                let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color)));
                let black = Color::BLACK;
                ctx.background().gradient(s, 0., color.lerp(black, 0.35).fade(expand), color.lerp(black, 0.82).fade(expand), vec2(0., 1.));
            }
            let area = Rect { min: vec2(16., 10.), max: s.max - vec2(16., 16.) };
            self.stage(ctx, area, area, expand)
        }
        if self.editing_mix() {
            let (t, _) = self.mix_panel_motion(ctx);
            let a = self.sheet_place(s, t);
            self.v.floating[4] = a;
            if t > 0.001 {
                self.sheet(ctx, "mix-panel", a, t, |d, ui| {
                    ui.clip = ui.clip.intersect(a);
                    d.mix_panel(ui)
                })
            }
        }
        // The glass panel says what it was while it goes. The Spotify one only knows what is open.
        if sheet > 0.001 && (open || !spotify) {
            let a = self.sheet_place(s, sheet);
            self.v.floating[2] = a;
            if spotify {
                // It comes up from below, so it does not come in from the side as well.
                if self.v.pane_seen.is_none() {
                    self.v.pane_seen = Some(self.v.pane)
                }
                self.sheet(ctx, "inspector", a, 1., |d, ui| d.side_panel(ui))
            } else {
                self.sheet(ctx, "inspector", a, 1., |d, ui| d.inspector(ui))
            }
        }
        self.recent_searches(ctx);
        self.library_menu(ctx);
        self.more_menu(ctx, f32::MAX);
        self.leave_mix(ctx)
    }
    /// Where a panel over the whole screen is when it has come up `t` of the way.
    fn sheet_place(&self, s: Rect, t: f32) -> Rect {
        let gap = if css::spotify() { 0. } else { self.look.gap * 0.5 };
        let a = s.shrink(gap);
        a.translate(vec2(0., (lerp(s.height(), 0., t)).round()))
    }
    /// A panel over the whole screen: glass, or the plain panel of the Spotify version.
    fn sheet(&mut self, ctx: &mut Context, id: &str, a: Rect, shown: f32, f: impl FnOnce(&mut Self, &mut Ui)) {
        if css::spotify() {
            spotify::slab(id, a).presence(shown).show(ctx, |ui| f(self, ui));
        } else {
            let dense = Material { dark_range: (0.1, 0.2), ..ctx.theme.thick };
            Panel::new(id, a).padding(16.).corner(self.look.radius).material(dense).presence(shown).show(ctx, |ui| f(self, ui));
        }
    }
    /// Something in the line above the page, which is not on glass in either version.
    fn piece(&mut self, ctx: &mut Context, id: &str, a: Rect, shown: f32, f: impl FnOnce(&mut Self, &mut Ui)) {
        region(ctx, id, a, |ui| {
            ui.opacity = shown;
            f(self, ui)
        })
    }
    /// Back, the search or the places, and the listener's picture.
    fn phone_head(&mut self, ctx: &mut Context, a: Rect, shown: f32) {
        let h = 44.;
        let y = a.top() + ((a.height() - h) * 0.5).round();
        let me = rect(a.right() - EDGE - h, y, h, h);
        let mut from = a.left() + EDGE;
        if !self.v.past.is_empty() {
            // Without glass around it the arrow itself stands where the page begins.
            let b = rect(from - if css::spotify() { 0. } else { 10. }, y, h, h);
            self.piece(ctx, "phone-back", b, shown, |d, ui| {
                if icon(ui, "Back", b.shrink(2.), Icon::ChevronLeft, tr("Back"), false) {
                    d.history_back()
                }
            });
            from = b.right() + 8.
        }
        let room = me.left() - 8. - from;
        if matches!(self.route, Route::Search(_)) {
            let field = rect(from, y, room, h);
            if css::spotify() {
                region(ctx, "find", field, |ui| {
                    ui.opacity = shown;
                    let usual = std::mem::replace(&mut ui.ctx.theme.control_height, h);
                    self.search_box(ui, field.width(), tr("What do you want to play?"));
                    ui.ctx.theme.control_height = usual
                })
            } else {
                Panel::new("search", field).presence(shown).corner(button_corner(h)).padding(0.).show(ctx, |ui| {
                    let usual = std::mem::replace(&mut ui.ctx.theme.control_height, h);
                    self.search_box(ui, field.width(), tr("Search or paste a link"));
                    ui.ctx.theme.control_height = usual
                })
            }
        } else {
            let mut places: Vec<_> = PLACES.into_iter().filter(|(_, label)| self.place_shown(label)).collect();
            places.truncate(((room - 8.) / 40.).max(0.) as usize);
            if !places.is_empty() {
                let w = places.len() as f32 * 40. + 4.;
                let b = rect(me.left() - 8. - w, y, w, h);
                self.piece(ctx, "phone-places", b, shown, |d, ui| {
                    for (i, (glyph, label)) in places.into_iter().enumerate() {
                        let route = place_route(label);
                        let on = d.route == route || route == Route::Themes && matches!(d.route, Route::Theme(_));
                        let place = sub(b, 4. + i as f32 * 40., 4., 36., 36.);
                        if css::spotify() {
                            if icon(ui, label, place, glyph, tr(label), on) {
                                d.visit(route)
                            }
                        } else if toolbar::plain_icon(ui, label, place, if glyph == Icon::Heart { Icon::HeartLine } else { glyph }, on) {
                            d.visit(route)
                        }
                    }
                })
            }
        }
        region(ctx, "me", me, |ui| {
            ui.opacity = shown;
            self.me(ui, me.shrink(5.))
        })
    }
    /// The song that plays and the tabs below it. In glass they are one piece.
    fn dock(&mut self, ctx: &mut Context, mini: Option<Rect>, tabs: Rect, shown: f32) {
        if css::spotify() {
            // The page fades into black behind the song, and is gone behind the tabs.
            let top = mini.map_or(tabs.top(), |m| m.top()) - 32.;
            let black = css::active().bg_top.unwrap_or(Color::BLACK);
            let fade = Rect { min: vec2(0., top), max: vec2(ctx.screen.right(), tabs.top()) };
            let layer = ctx.layer(Id::new("phone-shade"), Order::Bar);
            let mut p = ctx.painter(layer, ctx.screen);
            p.gradient(fade, 0., black.fade(0.), black.fade(0.88 * shown), vec2(0., 1.));
            p.gradient(tabs, 0., black.fade(0.88 * shown), black.fade(0.98 * shown), vec2(0., 1.));
            drop(p);
            if let Some(m) = mini {
                in_front(ctx, "phone-mini", m, |ui| {
                    ui.opacity = shown;
                    let song = self.audio.now_playing.clone();
                    let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color)));
                    ui.painter().fill(m, 6., color.lerp(Color::BLACK, 0.25));
                    self.mini_player(ui, m)
                })
            }
            in_front(ctx, "phone-tabs", tabs, |ui| {
                ui.opacity = shown;
                self.tab_row(ui, tabs)
            });
            return;
        }
        if css::island() {
            return self.island_dock(ctx, mini, tabs, shown);
        }
        let tabs = Rect { min: vec2(EDGE, tabs.top()), max: tabs.max - vec2(EDGE, 8.) };
        let a = Rect { min: vec2(tabs.left(), mini.map_or(tabs.top(), |m| m.top())), max: tabs.max };
        // Denser than other glass: whatever the page shows runs right below the small names.
        let dense = Material { dark_range: DOCK, ..ctx.theme.thick };
        let corner = if self.look.radius == Look::default().radius { 24. } else { self.look.radius };
        Panel::new("player", a).padding(0.).corner(corner).material(dense).presence(shown).show(ctx, |ui| {
            if let Some(m) = mini {
                self.mini_player(ui, m)
            }
            self.tab_row(ui, tabs)
        });
    }
    /// The cover, title and play button of the song. A press anywhere else opens the big player.
    pub fn mini_player(&mut self, ui: &mut Ui, m: Rect) {
        let (r, _) = hit(ui, "phone-mini", m, tr("Expand player"));
        if r.clicked() {
            self.expand_player()
        } else if r.secondary_clicked {
            self.song_menu(ui.ctx)
        }
        let side = 44f32.min(m.height() - 12.);
        let art = sub(m, 8., ((m.height() - side) * 0.5).round(), side, side);
        if css::island() { self.now_cover_round(ui, art) } else { self.now_cover(ui, art) }
        let button = sub(m, m.width() - 50., (m.height() * 0.5 - 20.).round(), 40., 40.);
        let x = art.right() + 10. - m.left();
        self.turned_line(ui, m, sub(m, x, (m.height() * 0.5 - 20.).round(), button.left() - m.left() - x - 4., 40.));
        let (playing, busy) = (self.audio.is_playing(), self.audio.audio_loading || self.v.pending_play.is_some());
        let pressed = if css::spotify() {
            icon(ui, "phone-play", button, if playing { Icon::Pause } else { Icon::Play }, if playing { tr("Pause") } else { tr("Play") }, false)
        } else {
            plain_play(ui, "phone-play", button, playing, busy)
        };
        if pressed {
            self.toggle()
        }
        let (at, long) = (self.audio.position_ms as f32, self.audio.duration_ms as f32);
        if long > 0. {
            // The island has it around itself.
            if !css::island() {
                let line = rect(m.left() + 10., m.bottom() - 3., m.width() - 20., 2.);
                let done = (at / long).clamp(0., 1.);
                let mut p = ui.painter();
                p.fill(line, Corner::Capsule, Color::white(0.18));
                p.fill(Rect { max: vec2(lerp(line.left(), line.right(), done), line.bottom()), ..line }, Corner::Capsule, text_color())
            }
            if playing {
                ui.ctx.request_repaint_after(Duration::from_millis(250))
            }
        }
    }
    /// The names of the song in `line`. A finger anywhere on `m` takes them to a side, to change the song.
    fn turned_line(&mut self, ui: &mut Ui, m: Rect, line: Rect) {
        let song = self.audio.now_playing.as_ref().map(|t| Id::new((&t.uri, self.audio.playback_generation)));
        let Some(song) = song.filter(|_| touch()) else {
            return self.track_line(ui, line, 14.);
        };
        let can = [-1, 1].map(|step| self.can_skip(step));
        let t = turn(ui, ui.make_id("turn"), m, song, |step| can[(step > 0) as usize], self.extra.reduce);
        if t.step != 0 {
            self.turn_to(t.step)
        }
        // It comes in from the side on its own, without what a song does otherwise.
        let old = if t.comes { self.v.bar_old.take() } else { None };
        let (opacity, mask) = (ui.opacity, ui.mask);
        if t.x != 0. {
            let (glyph, at) = if t.x < 0. { (Icon::SkipForward, line.right() - 14.) } else { (Icon::SkipBack, line.left() + 12.) };
            let color = muted_color().lerp(text_color(), t.lit).fade(t.arrow());
            ui.painter().icon(vec2(at, line.center().y), 17. + 3. * t.lit, glyph, color);
            let soft = (t.x.abs() * 0.5).min(12.);
            ui.mask = ui.painter().add_mask(line, 0., false, rust_glass::paint::Feather { left: soft, right: soft, ..Default::default() });
            ui.opacity *= t.seen()
        }
        self.track_line(ui, line.translate(vec2(t.x, 0.)), 14.);
        (ui.opacity, ui.mask) = (opacity, mask);
        if t.x != 0. {
            // It lies over the names, so that none lights up under the finger that takes them along.
            let id = ui.make_id("taken");
            ui.interact(id, line, rust_glass::context::Sense::Hover);
        }
        if t.comes {
            self.v.bar_old = old
        }
    }
    /// Home, Search and the library, side by side.
    pub fn tab_row(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width() / 3.;
        for (i, (glyph, label, route)) in tabs().into_iter().enumerate() {
            let b = sub(a, i as f32 * w, 0., w, a.height());
            let on = match route {
                Route::Home(_) => matches!(self.route, Route::Home(_)),
                Route::Search(_) => matches!(self.route, Route::Search(_)),
                _ => self.route == route,
            };
            let (r, h) = hit(ui, ("tab", i), b, tr(label));
            let color = if on { text_color() } else { muted_color().lerp(text_color(), h) };
            ui.painter().icon(vec2(b.center().x, b.top() + 19.), 23., glyph, color);
            center(ui, sub(b, 2., 33., w - 4., 18.), tr(label), 11., Weight::Semibold, color);
            if r.clicked() {
                match route {
                    Route::Search(_) if on => self.v.focus_search = true,
                    // The search that was there before stays.
                    Route::Search(_) => {
                        let q = self.v.query.trim().to_owned();
                        self.visit(Route::Search(q))
                    }
                    route if !on => self.visit(route),
                    _ => (),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_narrow_windows_are_phones() {
        assert!(is_phone(rect(0., 0., 412., 892.)));
        assert!(is_phone(rect(0., 0., 599., 400.)));
        assert!(!is_phone(rect(0., 0., 760., 540.)), "the smallest window is not one");
    }

    /// Where a row is in each frame of `frames`, and whether it was let go far enough.
    fn pulled(frames: &[Vec<rust_glass::input::Event>]) -> Vec<(f32, bool)> {
        let mut ctx = Context::new();
        let mut out = Vec::new();
        let start = vec![rust_glass::input::Event::PointerMoved(vec2(120., 30.))];
        for (t, ev) in [&start, &start].into_iter().chain(frames).enumerate() {
            ctx.begin_frame(vec2(400., 300.), 1., t as f64 / 60., ev);
            region(&mut ctx, "page", rect(0., 0., 400., 300.), |ui| {
                let id = ui.make_id("row");
                out.push(pull_row(ui, id, rect(0., 10., 400., 48.)));
                // The one below it is left alone.
                let id = ui.make_id("other");
                assert_eq!(pull_row(ui, id, rect(0., 58., 400., 48.)), (0., false))
            });
            ctx.end_frame()
        }
        out.split_off(2)
    }

    #[test]
    fn a_song_pulled_far_enough_is_queued_once() {
        use rust_glass::input::Event as E;
        let go = |x: f32| vec![E::Swipe(vec2(x, 0.))];
        let ended = |frames: Vec<Vec<E>>, end: E| {
            let n = frames.len();
            let mut all = frames;
            all.push(vec![end]);
            all.extend(vec![vec![]; 40]);
            let out = pulled(&all);
            assert_eq!(out.last(), Some(&(0., false)), "back in its place");
            assert!(out[..n].iter().all(|o| !o.1), "not before it is let go");
            (out[n - 1].0, out.iter().filter(|o| o.1).count())
        };
        let (at, queued) = ended(vec![go(30.), go(30.), go(30.)], E::SwipeEnd(true));
        assert!(at > PULL && at < PULL + PULL_GIVE && queued == 1, "{at} {queued}");
        assert_eq!(ended(vec![go(30.), go(30.)], E::SwipeEnd(true)), (60., 0), "not far enough");
        assert_eq!(ended(vec![go(90.), go(-40.)], E::SwipeEnd(true)), (50., 0), "taken back");
        assert_eq!(ended(vec![go(90.)], E::SwipeEnd(false)).1, 0, "the system took the finger, to go back");
        assert_eq!(ended(vec![go(-90.)], E::SwipeEnd(true)), (0., 0), "to the left is nothing");
        assert_eq!(ended(vec![vec![E::Swipe(vec2(0., 90.))]], E::SwipeEnd(true)), (0., 0), "nor is up and down");
        assert_eq!(ended(vec![vec![E::Glide(vec2(90., 0.))]], E::PointerLeft), (0., 0), "a glide pulls nothing");
        assert_eq!(ended(vec![vec![E::Scroll(vec2(90., 0.))]], E::PointerLeft), (0., 0), "nor does a wheel");
    }

    /// The song above the tabs in each frame of `frames`, which are what comes in and which song plays.
    /// The one with the name 9 is the last one.
    fn turned(frames: &[(Vec<rust_glass::input::Event>, u32)]) -> Vec<Turned> {
        let mut ctx = Context::new();
        let start = (vec![rust_glass::input::Event::PointerMoved(vec2(120., 30.))], frames[0].1);
        let mut out = Vec::new();
        for (t, (ev, song)) in [&start, &start].into_iter().chain(frames).enumerate() {
            ctx.begin_frame(vec2(400., 300.), 1., t as f64 / 60., ev);
            region(&mut ctx, "mini", rect(0., 0., 400., 60.), |ui| {
                let id = ui.make_id("turn");
                out.push(turn(ui, id, rect(0., 0., 400., 60.), Id::new(song), |step| *song != 9 || step < 0, false))
            });
            ctx.end_frame()
        }
        out.split_off(2)
    }

    #[test]
    fn a_swipe_turns_the_song_once_and_the_next_one_comes_from_the_other_side() {
        use rust_glass::input::Event as E;
        let go = |x: f32| (vec![E::Swipe(vec2(x, 0.))], 1);
        let rest = |song: u32, frames: usize| vec![(vec![], song); frames];
        let steps = |out: &[Turned]| out.iter().map(|t| t.step).filter(|s| *s != 0).collect::<Vec<_>>();
        for side in [-1., 1.] {
            let mut all = vec![go(side * 30.), go(side * 40.), (vec![E::SwipeEnd(true)], 1)];
            all.extend(rest(1, 20));
            all.extend(rest(2, 60));
            let out = turned(&all);
            assert_eq!((out[1].x, out[1].step), (side * 70., 0), "it follows the finger");
            assert_eq!(steps(&out), [-side as i8], "to the left is on, and once");
            assert!(out[22].x * side > TURN_AWAY - 5. && out[22].seen() < 0.1, "away until the next one is there: {:?}", out[22]);
            assert!(out[23].x * side < -40. && out[23].comes, "from the other side: {:?}", out[23]);
            assert!(out[23..].iter().all(|t| t.x * side < 3.), "and not past its place");
            assert_eq!(out.last(), Some(&Turned::default()));
            // Nothing comes, as after the last song of all: the old one is back.
            all.truncate(3);
            all.extend(rest(1, 120));
            let out = turned(&all);
            assert!(out[50].x * side > 100.);
            assert_eq!((steps(&out).len(), out.last()), (1, Some(&Turned::default())));
        }
        let none = |mut frames: Vec<(Vec<E>, u32)>, end: E| {
            let song = frames[0].1;
            frames.push((vec![end], song));
            frames.extend(rest(song, 60));
            let out = turned(&frames);
            assert_eq!((steps(&out), out.last()), (vec![], Some(&Turned::default())), "{frames:?}");
            out[0].x
        };
        none(vec![go(-40.)], E::SwipeEnd(true));
        none(vec![go(-90.), go(60.)], E::SwipeEnd(true));
        none(vec![go(90.)], E::SwipeEnd(false));
        let last = none(vec![(vec![E::Swipe(vec2(-90., 0.))], 9)], E::SwipeEnd(true));
        assert!(last < 0. && last > -24., "there is nothing after it: {last}");
        assert_eq!(none(vec![(vec![E::Swipe(vec2(0., 90.))], 1)], E::SwipeEnd(true)), 0.);
        assert_eq!(none(vec![(vec![E::Glide(vec2(90., 0.))], 1)], E::PointerLeft), 0.);
        assert_eq!(none(vec![(vec![E::Scroll(vec2(90., 0.))], 1)], E::PointerLeft), 0.);
    }

    #[test]
    fn a_dense_phone_draws_with_fewer_pixels() {
        assert!((render_scale(2.75, false) - 2. / 2.75).abs() < 1e-6);
        assert!((render_scale(3., true) - 0.5).abs() < 1e-6);
        assert_eq!(render_scale(2., false), 1.);
        assert_eq!(render_scale(1.5, true), 1.);
        assert_eq!(render_scale(1., false), 1., "never more pixels than the screen has");
    }

    #[test]
    fn every_place_has_its_own_page() {
        for (_, label) in PLACES {
            assert_eq!(place_route(label) == Route::Files, label == "Local files", "{label}");
        }
    }
}

#[cfg(all(test, feature = "lab"))]
mod frames {
    use super::*;
    use rust_glass::headless::Headless;
    use rust_glass::input::Event as E;

    struct Demo(Desk, ImageId, Option<Track>);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            self.0.tick(ctx);
            if self.2.is_some() {
                let audio = Arc::make_mut(&mut self.0.audio);
                audio.now_playing = self.2.clone();
                (audio.position_ms, audio.duration_ms) = (74_000, 210_000);
                self.0.v.bar_old = None
            }
            self.0.shell(ctx, self.1)
        }
    }

    /// The window on a narrow phone, under a finger: a song taken to the side for the next one or
    /// pulled to the queue, a list that scrolls, and what is open from a tap, as PNGs in `LAB_OUT`.
    /// `LOOKS` names the versions of the interface that are drawn, such as `glass,island`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn phone_frames() {
        assert!(crate::lab::fixture::active());
        std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
        let out = PathBuf::from(std::env::var_os("LAB_OUT").unwrap());
        for (tag, skin) in [("glass", Skin::Glass), ("spotify", Skin::Spotify), ("island", Skin::Island)] {
            if std::env::var("LOOKS").is_ok_and(|only| !only.split(',').any(|o| o == tag)) {
                continue;
            }
            let (w, h) = (720u32, 1600u32);
            let mut host = Headless::new(w, h, 2.).unwrap();
            host.ctx.theme.dark = true;
            add_fonts(&mut host.ctx);
            css::set_skin(skin);
            Look::of(skin, &Default::default()).apply(&mut host.ctx);
            let mut desk = Desk::new(AuthSession::from_default().await.unwrap());
            desk.extra.skin = Some(skin);
            desk.extra.language = Some(i18n::Language::Turkish);
            i18n::set(i18n::Language::Turkish);
            // What a new release has to say would lie over all of it.
            (desk.updater, desk.news) = (Default::default(), None);
            let songs = crate::lab::fixture::all_tracks();
            desk.extra.local_recent = songs[..3]
                .iter()
                .map(|t| RecentItem { uri: t.uri.clone(), title: t.title.clone(), subtitle: format!("Song • {}", t.artist_names), ..Default::default() })
                .collect();
            let g = glow(&mut host.ctx);
            let mut app = Demo(desk, g, None);
            let mut run = |app: &mut Demo, name: &str, frames: usize, events: &[E]| {
                host.step(app, 1. / 60., events);
                for _ in 1..frames {
                    host.step(app, 1. / 60., &[]);
                    std::thread::sleep(Duration::from_millis(4))
                }
                if !name.is_empty() {
                    image::RgbaImage::from_raw(w, h, host.pixels()).unwrap().save(out.join(format!("phone-{tag}-{name}.png"))).unwrap()
                }
            };
            run(&mut app, "", 20, &[]);
            app.0.v.pane = Pane::Queue;
            run(&mut app, "queue-empty", 40, &[]);
            app.0.v.pane = Pane::None;
            run(&mut app, "home", 60, &[]);
            app.0.go(Route::library());
            run(&mut app, "library", 90, &[]);
            // The play button of the playlist in the second line plays it and does not open it.
            let play = if css::spotify() { vec2(141., 475.) } else { vec2(141., 472.) };
            run(&mut app, "", 2, &[E::PointerMoved(play), E::PointerDown]);
            run(&mut app, "", 1, &[E::PointerUp, E::PointerLeft]);
            assert_eq!(app.0.v.pending_play.take(), Some(Route::item("spotify:playlist:m_road")), "{tag}");
            assert_eq!(app.0.route, Route::library(), "{tag}");
            run(&mut app, "", 40, &[]);
            app.0.go(Route::item("spotify:show:pod_city"));
            run(&mut app, "episodes", 90, &[]);
            // The song above the tabs, taken to the side.
            app.2 = Some(songs[1].clone());
            let mini = vec2(150., h as f32 / 2. - 90.);
            run(&mut app, "mini", 30, &[]);
            run(&mut app, "", 2, &[E::PointerMoved(mini), E::PointerDown]);
            run(&mut app, "turn", 6, &[E::PointerCanceled, E::Swipe(vec2(-34., 0.))]);
            run(&mut app, "turned", 20, &[E::Swipe(vec2(-30., 0.))]);
            run(&mut app, "", 1, &[E::SwipeEnd(true), E::PointerLeft]);
            assert_eq!(app.0.v.stage.requested, 1, "{tag}: on to the next song");
            run(&mut app, "turn-away", 12, &[]);
            app.2 = Some(songs[5].clone());
            run(&mut app, "turn-in", 4, &[]);
            run(&mut app, "turn-done", 40, &[]);
            run(&mut app, "", 2, &[E::PointerMoved(mini), E::PointerDown]);
            run(&mut app, "turn-back", 8, &[E::PointerCanceled, E::Swipe(vec2(64., 0.))]);
            run(&mut app, "", 1, &[E::SwipeEnd(true), E::PointerLeft]);
            assert_eq!(app.0.v.stage.requested, -1, "{tag}: and back to the one before");
            assert!(!app.0.v.expanded, "a swipe is no press");
            app.2 = None;
            run(&mut app, "", 80, &[]);
            app.0.go(Route::item("spotify:playlist:m_road"));
            run(&mut app, "list", 120, &[]);
            let finger = vec2(150., 620.);
            run(&mut app, "", 2, &[E::PointerMoved(finger), E::PointerDown]);
            run(&mut app, "pull", 8, &[E::PointerCanceled, E::Swipe(vec2(48., 0.))]);
            run(&mut app, "pulled", 20, &[E::Swipe(vec2(44., 0.))]);
            run(&mut app, "queued", 24, &[E::SwipeEnd(true), E::PointerLeft]);
            assert_eq!(app.0.audio.upcoming.len(), 1, "one song in the queue");
            // Down the list with a finger on it.
            run(&mut app, "", 1, &[E::PointerMoved(finger)]);
            for _ in 0..12 {
                run(&mut app, "", 1, &[E::Swipe(vec2(0., -14.))])
            }
            run(&mut app, "scrolling", 1, &[E::Swipe(vec2(0., -14.))]);
            run(&mut app, "", 200, &[E::SwipeEnd(true), E::PointerLeft]);
            assert_eq!(app.0.audio.upcoming.len(), 1, "scrolling queues nothing");
            // The dots of a song, with nothing on the row before the finger.
            let right = w as f32 / 2.;
            let tap = |name: &'static str, p: Vec2| [("", 2, vec![E::PointerMoved(p), E::PointerDown]), (name, 40, vec![E::PointerMoved(p), E::PointerUp, E::PointerLeft])];
            for (name, frames, events) in tap("dots", vec2(right - 34., 430.)) {
                run(&mut app, name, frames, &events)
            }
            assert!(app.0.v.menu.is_some(), "the dots open the menu of the song");
            app.0.v.menu = None;
            run(&mut app, "", 40, &[]);
            // The page was touched last, and the tabs are in front of it all the same.
            for (name, frames, events) in tap("tabs", vec2(60., h as f32 / 2. - 35.)) {
                run(&mut app, name, frames, &events)
            }
            assert!(matches!(app.0.route, Route::Home(_)), "{tag}: the tabs take the tap, not a song below them");
            app.0.v.pane = Pane::Queue;
            run(&mut app, "queue", 60, &[]);
            let dots = if css::spotify() { vec2(right - 30., 175.) } else { vec2(right - 44., 128.) };
            for (name, frames, events) in tap("queue-dots", dots) {
                run(&mut app, name, frames, &events)
            }
            assert!(app.0.v.menu.is_some(), "and in the queue");
            assert_eq!(app.0.audio.upcoming.len(), 1, "without playing it");
            app.0.v.menu = None;
            app.2 = Some(songs[2].clone());
            app.0.v.pane = Pane::Details;
            run(&mut app, "now", 60, &[]);
            app.2 = None;
            app.0.v.pane = Pane::None;
            app.0.go(Route::Search(String::new()));
            run(&mut app, "", 40, &[]);
            for (name, frames, events) in tap("searches", vec2(200., 26.)) {
                run(&mut app, name, frames, &events)
            }
            assert!(app.0.v.search_history_open);
        }
        i18n::set(i18n::Language::English)
    }
}
