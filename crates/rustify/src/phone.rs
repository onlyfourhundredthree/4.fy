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
const TABS: f32 = 58.;
/// Height of the song that plays, above the tabs.
const MINI: f32 = 60.;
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
        let mini = song.as_ref().map(|_| if spotify { rect(8., tabs.top() - MINI, s.width() - 16., MINI - 4.) } else { rect(EDGE, tabs.top() - MINI, s.width() - 2. * EDGE, MINI) });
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
            self.content(ctx, body, bare, insets, insets, (28., 72.), 1., 0.);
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
            match song.as_ref().filter(|_| spotify && self.v.pane == Pane::Lyrics) {
                Some(song) => self.lyrics_page(ctx, a, song, 1.),
                None if spotify => {
                    // It comes up from below, so it does not come in from the side as well.
                    if self.v.pane_seen.is_none() {
                        self.v.pane_seen = Some(self.v.pane)
                    }
                    self.sheet(ctx, "inspector", a, 1., |d, ui| d.side_panel(ui))
                }
                None => self.sheet(ctx, "inspector", a, 1., |d, ui| d.inspector(ui)),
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
            let dense = Material { dark_range: (0.05, 0.16), ..ctx.theme.thick };
            Panel::new(id, a).padding(16.).corner(self.look.radius).material(dense).presence(shown).show(ctx, |ui| f(self, ui));
        }
    }
    /// Something in the line above the page or in the dock: a piece of glass, or nothing in the
    /// Spotify version.
    fn piece(&mut self, ctx: &mut Context, id: &str, a: Rect, shown: f32, f: impl FnOnce(&mut Self, &mut Ui)) {
        if css::spotify() {
            region(ctx, id, a, |ui| {
                ui.opacity = shown;
                f(self, ui)
            })
        } else {
            let dense = Material { dark_range: (0.05, 0.2), ..ctx.theme.thick };
            Panel::new(id, a).padding(0.).corner(button_corner(a.height().min(48.))).material(dense).presence(shown).show(ctx, |ui| f(self, ui))
        }
    }
    /// Back, the search or the places, and the listener's picture.
    fn phone_head(&mut self, ctx: &mut Context, a: Rect, shown: f32) {
        let h = 44.;
        let y = a.top() + ((a.height() - h) * 0.5).round();
        let me = rect(a.right() - EDGE - h, y, h, h);
        let mut from = a.left() + EDGE;
        if !self.v.past.is_empty() {
            let b = rect(from, y, h, h);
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
                Panel::new("search", field).presence(shown).corner(button_corner(h)).padding(4.).show(ctx, |ui| {
                    self.search_box(ui, field.width() - 8., tr("Search or paste a link"))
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
                        if icon(ui, label, sub(b, 4. + i as f32 * 40., 4., 36., 36.), glyph, tr(label), on) {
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
            let layer = ctx.layer(Id::new("phone-shade"), Order::Content);
            let mut p = ctx.painter(layer, ctx.screen);
            p.gradient(fade, 0., black.fade(0.), black.fade(0.88 * shown), vec2(0., 1.));
            p.gradient(tabs, 0., black.fade(0.88 * shown), black.fade(0.98 * shown), vec2(0., 1.));
            drop(p);
            if let Some(m) = mini {
                region(ctx, "phone-mini", m, |ui| {
                    ui.opacity = shown;
                    let song = self.audio.now_playing.clone();
                    let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color)));
                    ui.painter().fill(m, 6., color.lerp(Color::BLACK, 0.25));
                    self.mini_player(ui, m)
                })
            }
            region(ctx, "phone-tabs", tabs, |ui| {
                ui.opacity = shown;
                self.tab_row(ui, tabs)
            });
            return;
        }
        let tabs = Rect { min: vec2(EDGE, tabs.top()), max: tabs.max - vec2(EDGE, 8.) };
        let a = Rect { min: vec2(tabs.left(), mini.map_or(tabs.top(), |m| m.top())), max: tabs.max };
        let dense = Material { dark_range: (0.05, 0.2), ..ctx.theme.thick };
        Panel::new("player", a).padding(0.).corner(self.look.radius).material(dense).presence(shown).show(ctx, |ui| {
            if let Some(m) = mini {
                self.mini_player(ui, m);
                ui.painter().fill(rect(m.left() + 14., m.bottom(), m.width() - 28., 1.), 0., Color::white(0.1))
            }
            self.tab_row(ui, tabs)
        });
    }
    /// The cover, title and play button of the song. A press anywhere else opens the big player.
    fn mini_player(&mut self, ui: &mut Ui, m: Rect) {
        let (r, _) = hit(ui, "phone-mini", m, tr("Expand player"));
        if r.clicked() {
            self.expand_player()
        } else if r.secondary_clicked {
            self.song_menu(ui.ctx)
        }
        let side = 44f32.min(m.height() - 12.);
        let art = sub(m, 8., ((m.height() - side) * 0.5).round(), side, side);
        self.now_cover(ui, art);
        let button = sub(m, m.width() - 50., (m.height() * 0.5 - 20.).round(), 40., 40.);
        let x = art.right() + 10. - m.left();
        self.track_line(ui, sub(m, x, (m.height() * 0.5 - 20.).round(), button.left() - m.left() - x - 4., 40.), 14.);
        let (playing, busy) = (self.audio.is_playing(), self.audio.audio_loading || self.v.pending_play.is_some());
        let pressed = if css::spotify() {
            icon(ui, "phone-play", button, if playing { Icon::Pause } else { Icon::Play }, if playing { tr("Pause") } else { tr("Play") }, false)
        } else {
            play(ui, "phone-play", button.shrink(2.), playing, busy)
        };
        if pressed {
            self.toggle()
        }
        let (at, long) = (self.audio.position_ms as f32, self.audio.duration_ms as f32);
        if long > 0. {
            let line = rect(m.left() + 10., m.bottom() - 3., m.width() - 20., 2.);
            let done = (at / long).clamp(0., 1.);
            let mut p = ui.painter();
            p.fill(line, Corner::Capsule, Color::white(0.18));
            p.fill(Rect { max: vec2(lerp(line.left(), line.right(), done), line.bottom()), ..line }, Corner::Capsule, text_color());
            if playing {
                ui.ctx.request_repaint_after(Duration::from_millis(250))
            }
        }
    }
    /// Home, Search and the library, side by side.
    fn tab_row(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width() / 3.;
        for (i, (glyph, label, route)) in tabs().into_iter().enumerate() {
            let b = sub(a, i as f32 * w, 0., w, a.height());
            let on = match route {
                Route::Home(_) => matches!(self.route, Route::Home(_)),
                Route::Search(_) => matches!(self.route, Route::Search(_)),
                _ => self.route == route,
            };
            let (r, h) = hit(ui, ("tab", i), b, tr(label));
            let lit = if css::spotify() { text_color() } else { accent_color() };
            let color = if on { lit } else { muted_color().lerp(text_color(), h) };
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
