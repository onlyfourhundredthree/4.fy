//! The panel on the right of the Spotify version: the queue with what was played before, the lyrics,
//! devices, and the song that plays. A line of tabs above them leads from one to the other.
use super::*;
use changes::Change;
use menus::Menu;
use rust_glass::geometry::lerp;
use spotify::{card_color, panel_color};

const WIDTH: f32 = 378.;
const NARROWEST: f32 = 252.;
/// What is left of the panel when it is closed, and that under the pointer.
pub const STRIP: f32 = 36.;
pub const PEEK: f32 = 46.8;
/// How much of the song shows through there.
const PEEK_SHOWN: f32 = 0.16;
/// How long the song takes to its place when the panel opens.
const OPENS: f64 = 0.2;
/// From the edge of the panel to its cards. Scroll bars lie on the edge itself.
const PAD: f32 = 14.4;
/// Rows reach this much further out than their covers.
const ROW_PAD: f32 = 7.2;
/// The line of tabs, and the line below it that some of the views have.
const TABS: f32 = 54.;
const HEAD: f32 = 40.;
/// Every view, by the number its state is kept under.
const PANES: [Pane; 5] = [Pane::Queue, Pane::Connect, Pane::AudioOutput, Pane::Details, Pane::Lyrics];
const ROW: f32 = 57.6;
const COVER: f32 = 43.2;
const GAP: f32 = 14.4;
const TEXT: f32 = 14.4;
const SMALL: f32 = 12.6;
const PLAYED: usize = 50;

/// Contributors by name with all their roles, the most important first.
fn credit_rows(c: &TrackCredits) -> Vec<CreditPerson> {
    let mut out: Vec<CreditPerson> = Vec::new();
    for p in c.groups.iter().flat_map(|g| &g.people) {
        match out.iter_mut().find(|o| o.name == p.name) {
            Some(o) => {
                if !p.role.is_empty() && !o.role.split(" • ").any(|r| r == p.role) {
                    if !o.role.is_empty() {
                        o.role.push_str(" • ")
                    }
                    o.role.push_str(&p.role)
                }
                o.uri = o.uri.take().or_else(|| p.uri.clone())
            }
            None => out.push(p.clone()),
        }
    }
    out.truncate(3);
    out
}
/// How far a title that is `over` wider than its place has moved `t` seconds after the pointer came.
fn slide_at(t: f32, over: f32) -> f32 {
    let (wait, run) = (0.6, over / 40.);
    let t = t % (2. * (wait + run));
    if t < wait + run { ((t - wait) * 40.).clamp(0., over) } else { over - ((t - 2. * wait - run) * 40.).clamp(0., over) }
}
/// One line that runs under a soft edge, and moves while the pointer is on it.
fn sliding_text(ui: &mut Ui, key: &str, a: Rect, s: &str, size: f32) {
    let l = ui.layout_text(s, &TextStyle::new(size).weight(Weight::Bold));
    let y = (a.center().y - l.size.y * 0.5).round();
    let over = l.size.x - a.width();
    if over <= 0.5 {
        ui.painter().text(vec2(a.left(), y), &l, text_color());
        return;
    }
    let id = ui.make_id((key, s));
    let on = !ui.ctx.theme.reduce_motion && ui.ctx.input.pointer.is_some_and(|p| a.contains(p) && ui.clip.contains(p));
    let (since, mut x): (f64, f32) = ui.ctx.try_get(id).unwrap_or((ui.ctx.time, 0.));
    let since = if on { since } else { ui.ctx.time };
    x = if on { slide_at((ui.ctx.time - since) as f32, over + 14.) } else { x * (-14. * ui.ctx.dt).exp() };
    if x < 0.3 && !on {
        x = 0.
    }
    if on || x > 0. {
        ui.ctx.request_repaint()
    }
    ui.ctx.set(id, (since, x));
    let clip = ui.clip;
    ui.clip = clip.intersect(a);
    ui.painter().text(vec2(a.left() - x, y), &l, text_color());
    let edge = |x| rect(x, a.top(), 16., a.height());
    let left = (x / 16.).min(1.);
    let panel = panel_color();
    ui.painter().gradient(edge(a.right() - 16.), 0., panel.fade(0.), panel, vec2(1., 0.));
    ui.painter().gradient(edge(a.left()), 0., panel.fade(left), panel.fade(0.), vec2(1., 0.));
    ui.clip = clip
}
/// Where the menu button of a row is.
pub fn row_menu(b: Rect) -> Rect {
    Rect::from_center_size(vec2(b.right() - 22.8, b.center().y), Vec2::splat(30.))
}
/// Whether the last press on a row meant its menu button.
fn on_menu(ui: &Ui, b: Rect) -> bool {
    ui.ctx.input.pointer.is_some_and(|p| row_menu(b).contains(p))
}

impl Desk {
    /// Draws `views` over one another, the last one on top.
    fn side_views(&mut self, ui: &mut Ui, a: Rect, views: [Option<(u8, f32)>; 2], draw: impl Fn(&mut Self, &mut Ui, u8)) {
        let (layer, id, clip, mask, surface, opacity) = (ui.layer, ui.id, ui.clip, ui.mask, ui.surface, ui.opacity);
        for (n, (view, shown)) in views.into_iter().enumerate().filter_map(|(n, v)| Some((n, v?))) {
            let mut u = Ui::new(ui.ctx, layer, id.with(("side-view", view)), a);
            u.clip = clip.intersect(a);
            u.mask = mask;
            u.surface = surface;
            u.opacity = opacity * shown;
            u.enabled = n == 1;
            u.spacing = 0.;
            draw(self, &mut u, view)
        }
    }
    /// Width of the panel when it is open.
    pub fn side_width(&self) -> f32 {
        if self.extra.side_width > 0. { self.extra.side_width.clamp(NARROWEST, WIDTH) } else { WIDTH }
    }
    /// The closed panel. The song shines through it under the pointer, and a press opens it.
    pub fn side_strip(&mut self, ui: &mut Ui, a: Rect, peek: f32) {
        if peek > 0.005 {
            let b = rect(a.left(), a.top() + TABS, self.side_width(), a.height() - TABS);
            self.side_views(ui, b, [Some((3, PEEK_SHOWN * peek.min(1.))), None], |d, ui, _| d.side_view(ui, Pane::Details))
        }
        let (r, h) = hit(ui, "show", a, tr("Show Now Playing view"));
        ui.painter().icon(a.center(), 16., Icon::ChevronLeft, muted_color().lerp(text_color(), h));
        self.v.side_peek = r.hovered;
        if r.clicked() {
            self.v.side_peek = false;
            self.flip(Pane::Details)
        }
    }
    /// The gap between the page and the panel. It shows a line while it can be dragged.
    pub fn side_edge(&mut self, ctx: &mut Context, side: Rect) {
        let gap = self.look.gap;
        let id = Id::new("side-edge");
        let a = rect(side.left() - gap, side.top(), gap, side.height());
        let layer = ctx.layer(id, Order::Bar);
        let r = ctx.interact(id, a, ctx.screen, layer, Sense::Drag);
        let mut to = ctx.take_access_number(id).map(|w| w as f32);
        if r.pressed {
            self.v.side_pull = side.width()
        } else if r.held && r.delta.x != 0. {
            self.v.side_pull -= r.delta.x;
            to = Some(self.v.side_pull)
        } else if r.focused && ctx.input.take_key(Key::Left) {
            to = Some(side.width() + 20.)
        } else if r.focused && ctx.input.take_key(Key::Right) {
            to = Some(side.width() - 20.)
        }
        if let Some(w) = to {
            self.extra.side_width = w.round().clamp(NARROWEST, WIDTH);
            ctx.request_repaint()
        }
        if r.released || to.is_some() && !r.held {
            self.save()
        }
        if r.hovered || r.held {
            ctx.cursor = rust_glass::context::Cursor::ResizeHorizontal
        }
        let mut ui = Ui::new(ctx, layer, id, a);
        let t = ui.ctx.animate_bool(id.with("hover"), r.hovered || r.held, Tuning::SNAP);
        let line = Rect::from_center_size(a.center(), vec2(1., a.height()));
        ui.painter().fill(line, 0., Color::white(0.49 * t));
        ui.focus_ring(id, line, 4.);
        if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Slider, a) {
            n.label(tr("Panel width")).numeric(side.width().into(), NARROWEST.into(), WIDTH.into(), None);
        }
        ui.focusable(id)
    }
    /// What is open next to the page: the queue, the lyrics, devices, or the song that plays.
    pub fn side_panel(&mut self, ui: &mut Ui) {
        let code = |p: Pane| PANES.iter().position(|x| *x == p).unwrap_or(3) as u8;
        let now = ui.ctx.time;
        if self.v.pane_seen != Some(self.v.pane) {
            self.v.pane_prev = self.v.pane_seen;
            self.v.pane_at = now;
            self.v.pane_seen = Some(self.v.pane)
        }
        let t = if self.extra.reduce { 1. } else { ((now - self.v.pane_at) / OPENS).clamp(0., 1.) as f32 };
        let mut a = ui.available();
        if self.v.pane_prev.is_none() {
            // It comes from where the strip was.
            a = a.translate(vec2((a.width() - PEEK) * (1. - t) * (1. - t), 0.))
        }
        if t >= 1. {
            self.v.pane_prev = None
        } else {
            ui.ctx.request_repaint()
        }
        let t = t * t * (3. - 2. * t);
        let old = self.v.pane_prev.map(|p| (code(p), 1. - t));
        let shown = if old.is_some() { t } else { 1. };
        let views = [old, Some((code(self.v.pane), shown))];
        self.side_tabs(ui, a);
        self.side_views(ui, Rect { min: vec2(a.left(), a.top() + TABS), max: a.max }, views, |d, ui, n| d.side_view(ui, PANES[n as usize]))
    }
    /// The way from one view to the next, to the full screen, and out. A panel without room for the
    /// names has icons instead.
    fn side_tabs(&mut self, ui: &mut Ui, a: Rect) {
        let place = |x: f32| Rect::from_center_size(vec2(a.right() - x, a.top() + TABS * 0.5), Vec2::splat(28.));
        let (glyph, label) = if self.v.fullscreen { (Icon::ArrowsIn, tr("Leave full screen")) } else { (Icon::ArrowsOut, tr("Full screen")) };
        let tabs = [
            (Pane::Queue, Icon::MusicQueue, tr("Queue|tab")),
            (Pane::Lyrics, Icon::Lyrics, tr("Lyrics|tab")),
            (Pane::Connect, Icon::Connect, tr("Devices")),
            (Pane::Details, Icon::TrackDetails, tr("Details|tab")),
        ];
        let words = tabs.map(|t| ui.ctx.measure(t.2, SMALL, Weight::Bold).x);
        let gap = ((a.width() - PAD - 80. - words.iter().sum::<f32>()) / 3.).min(20.);
        let mut x = PAD;
        let mut to = None;
        for (n, (pane, glyph, label)) in tabs.into_iter().enumerate() {
            let on = self.v.pane == pane;
            if gap < 9. {
                if icon(ui, ("side-tab", n), Rect::from_center_size(vec2(a.left() + PAD + 11. + 36. * n as f32, a.top() + TABS * 0.5), Vec2::splat(32.)), glyph, label, on) {
                    to = Some(pane)
                }
                continue;
            }
            let b = sub(a, x, 8., words[n], TABS - 16.);
            let (r, h) = hit(ui, ("side-tab", n), b.expand2(vec2(gap * 0.4, 0.)), label);
            if let Some(node) = ui.ctx.access_edit(r.id) {
                node.role = rust_glass::accessibility::Role::Tab;
                node.toggled(on);
            }
            let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
            text(ui, b.expand2(vec2(1., 0.)).translate(vec2(1., 0.)), label, SMALL, Weight::Bold, muted_color().lerp(text_color(), h.max(t)));
            ui.painter().fill(rect(b.left(), a.top() + 41., words[n], 1.8), 0.9, SPOTIFY_GREEN.fade(t));
            if r.clicked() {
                to = Some(pane)
            }
            x += words[n] + gap
        }
        if let Some(pane) = to.filter(|p| *p != self.v.pane) {
            self.flip(pane)
        }
        if icon(ui, "full-screen", place(56.), glyph, label, false) {
            self.full_screen()
        }
        if icon(ui, "close", place(26.), Icon::Close, tr("Close panel"), false) {
            self.v.pane = Pane::None
        }
    }
    fn side_view(&mut self, ui: &mut Ui, pane: Pane) {
        let a = ui.available();
        let head = sub(a, PAD, 0., a.width() - 2. * PAD, HEAD);
        let body = Rect { min: vec2(a.left(), a.top() + HEAD), max: a.max };
        match pane {
            Pane::Details => {
                self.now_head(ui, a, head);
                ui.in_rect("now", body, |ui| self.now_playing_view(ui))
            }
            Pane::Queue => self.queue_view(ui, head, body),
            Pane::Lyrics => self.lyrics_view(ui, a),
            Pane::AudioOutput => {
                text(ui, head, tr("Audio output"), TEXT, Weight::Bold, WHITE);
                ui.in_rect("body", body.shrink2(vec2(PAD, 0.)), |ui| {
                    ui.spacing = 12.;
                    self.devices(ui)
                });
            }
            _ => {
                ui.in_rect("body", Rect { min: a.min + vec2(PAD, 8.), max: a.max - vec2(PAD, 0.) }, |ui| {
                    ui.spacing = 12.;
                    self.connect_pane(ui)
                });
            }
        }
    }
    /// The lyrics on the color of the cover, as they are in the Spotify app.
    fn lyrics_view(&mut self, ui: &mut Ui, a: Rect) {
        let Some(song) = self.audio.now_playing.clone() else {
            state(ui, Icon::Lyrics, tr("No lyrics yet"), tr("They appear when a song plays"), None);
            return;
        };
        let b = Rect { min: a.min + vec2(8., 0.), max: a.max - vec2(8., 8.) };
        let color = self.cover_color(Some((&song.art, song.color)));
        ui.painter().fill(b, 7.2, color);
        self.verse(ui, b.shrink2(vec2(14., 8.)), &song, self.audio.position_ms, false)
    }

    // ----- queue -----

    fn queue_view(&mut self, ui: &mut Ui, head: Rect, body: Rect) {
        let mut x = 0.;
        for (i, label) in [tr("Up next"), tr("Recently played")].into_iter().enumerate() {
            let w = ui.ctx.measure(label, 12.5, Weight::Semibold).x + 24.;
            if chip(ui, ("queue-tab", i), sub(head, x, 4., w, 28.), label, 12.5, self.v.queue_tab == i as u8) && self.v.queue_tab != i as u8 {
                self.v.queue_tab = i as u8;
                self.v.queue_tab_at = ui.ctx.time
            }
            x += w + 6.
        }
        let t = if self.extra.reduce { 1. } else { ((ui.ctx.time - self.v.queue_tab_at) / 0.16).clamp(0., 1.) as f32 };
        let tab = self.v.queue_tab;
        let old = (t < 1.).then_some((1 - tab, 1. - t));
        if old.is_some() {
            ui.ctx.request_repaint()
        }
        let shown = if old.is_some() { t } else { 1. };
        self.side_views(ui, body, [old, Some((tab, shown))], |d, ui, n| if n == 0 { d.up_next(ui) } else { d.played_view(ui) })
    }
    fn up_next(&mut self, ui: &mut Ui) {
        let w = ui.available_width() - 2. * ROW_PAD;
        ScrollArea::new().id("next").content_width(w).fade(4., 12.).show(ui, |ui| {
            ui.spacing = 0.;
            if let Some(song) = self.audio.now_playing.clone() {
                side_title(ui, tr("Now playing"), 42.);
                let b = row(ui, ROW);
                let (r, h) = hit(ui, "current", b, item_title(&song.uri, &song.title));
                self.side_row(ui, b, &recent_item_from_track(&song), song.explicit, h, true);
                self.v.right_targets.push((b, Menu::track(song.clone(), None)));
                if r.secondary_clicked || r.clicked() && on_menu(ui, b) {
                    self.popup(ui.ctx, Menu::track(song, None))
                } else if r.clicked() {
                    self.toggle()
                }
            }
            if self.audio.upcoming.is_empty() {
                side_title(ui, tr("Nothing up next"), 52.);
                let a = row(ui, 20.);
                text(ui, sub(a, ROW_PAD, 0., a.width() - 2. * ROW_PAD, 20.), phone::queue_words(), SMALL, Weight::Regular, MUTED)
            }
            self.queue_groups(ui);
            ui.space(12.)
        })
    }
    /// What was played on this computer, or by the account as long as that is nothing.
    fn played_view(&mut self, ui: &mut Ui) {
        let mut items = self.extra.played.clone();
        if items.is_empty() {
            let key = Route::Recents(0);
            self.ensure(&key);
            if let Some(Page::Recent(r)) = self.pages.get(&key).map(AsRef::as_ref) {
                items = r.items.iter().filter(|i| i.kind == EntityKind::Track).cloned().collect()
            }
        }
        let w = ui.available_width() - 2. * ROW_PAD;
        ScrollArea::new().id("played").content_width(w).fade(4., 12.).show(ui, |ui| {
            ui.spacing = 0.;
            if items.is_empty() {
                side_title(ui, tr("Nothing played yet"), 42.);
                let a = row(ui, 20.);
                text(ui, sub(a, ROW_PAD, 0., a.width() - 2. * ROW_PAD, 20.), tr("What you play shows up here"), SMALL, Weight::Regular, MUTED)
            }
            for (n, i) in items.iter().enumerate() {
                let b = row(ui, ROW);
                if !b.intersects(&ui.clip) {
                    continue;
                }
                let (r, h) = hit(ui, ("played", n), b, item_title(&i.uri, &i.title));
                let on = self.audio.now_playing.as_ref().is_some_and(|t| t.uri == i.uri);
                self.side_row(ui, b, i, false, h, on);
                let c = Card { uri: i.uri.clone(), kind: i.kind, title: i.title.clone(), subtitle: i.subtitle.clone(), art: i.art.clone(), color: i.color, round: false, track: None };
                let menu = self.card_target(&c);
                self.v.right_targets.push((b, menu.clone()));
                if r.secondary_clicked || r.clicked() && on_menu(ui, b) {
                    self.popup(ui.ctx, menu)
                } else if r.clicked() && on {
                    self.toggle()
                } else if r.clicked() {
                    if rustify_core::dj::is_uri(&i.uri) {
                        self.toggle_dj(ui.ctx);
                    } else {
                        match Route::link(&i.uri) {
                            Some(route) => self.play_route(ui.ctx, route),
                            None => self.open(ui.ctx, &i.uri),
                        }
                    }
                }
            }
            ui.space(12.)
        })
    }
    /// Cover, title and artists of a song. The pointer brings its play and menu buttons. On a phone
    /// the menu button is always there.
    pub fn side_row(&mut self, ui: &mut Ui, b: Rect, i: &RecentItem, explicit: bool, h: f32, on: bool) {
        ui.painter().fill(b, 3.6, Color::white(0.1 * h));
        let art = Rect::from_center_size(vec2(b.left() + ROW_PAD + COVER * 0.5, b.center().y), Vec2::splat(COVER));
        self.cover(ui, art, &i.art, false, Icon::Music);
        if h > 0.01 {
            let glyph = if on && self.audio.is_playing() { Icon::Pause } else { Icon::Play };
            ui.painter().fill(art, 3.6, Color::black(0.5 * h));
            ui.painter().icon(art.center(), 20., glyph, WHITE.fade(h))
        }
        let menu = phone::shown(h);
        if menu > 0.01 {
            ui.painter().icon(row_menu(b).center(), 20., Icon::Ellipsis, muted_color().fade(menu))
        }
        let x = ROW_PAD + 54.5;
        let w = b.width() - x - lerp(8., 42., menu);
        text(ui, sub(b, x, 8.8, w, 20.), item_title(&i.uri, &i.title), TEXT, Weight::Medium, if on { accent_color() } else { WHITE });
        let e = if explicit { explicit_badge(ui, sub(b, x, 30.2, 17., 18.)) } else { 0. };
        text(ui, sub(b, x + e, 30.2, w - e, 18.), &i18n::subtitle(&strip_html(&i.subtitle)), SMALL, Weight::Regular, muted_color().lerp(text_color(), h))
    }
    /// Keeps the song that has just begun for the list of played ones.
    pub fn remember_played(&mut self) {
        let Some(t) = self.audio.now_playing.as_ref().filter(|t| self.audio.is_playing() && t.uri != self.v.played_last) else { return };
        self.v.played_last = t.uri.clone();
        // A song of YouTube Music cannot be played again from its URI alone.
        if t.narration.is_some() || local_files::is_local_uri(&t.uri) || youtube::is_track(&t.uri) || self.extra.played.first().is_some_and(|p| p.uri == t.uri) {
            return;
        }
        self.extra.played.insert(0, RecentItem { added_at: session::iso(session::now_ms()), ..recent_item_from_track(t) });
        self.extra.played.truncate(PLAYED);
        self.save()
    }

    // ----- the song that plays -----

    /// Where the music comes from. The pointer on the panel brings the buttons.
    fn now_head(&mut self, ui: &mut Ui, a: Rect, head: Rect) {
        let h = self.side_hover(ui, a);
        let y = head.center().y;
        let place = |x: f32| Rect::from_center_size(vec2(x, y), Vec2::splat(28.));
        let label = if self.audio.context_label.is_empty() { tr("Now playing").to_string() } else { self.audio.context_label.clone() };
        let w = head.width() - lerp(0., 36., h);
        let link = Route::link(&self.audio.context_uri);
        let size = ui.ctx.measure(&label, TEXT, Weight::Bold).x.min(w);
        let line = sub(head, 0., 0., w, HEAD);
        if link.is_some() {
            let (r, on) = hit(ui, "context", rect(line.left(), y - 11., size, 22.), &label);
            ui.painter().fill(rect(line.left(), y + 8.5, size, 1.), 0., text_color().fade(on));
            if let Some(route) = link.filter(|_| r.clicked()) {
                self.v.expanded = false;
                self.go(route)
            }
        }
        text(ui, line, &label, TEXT, Weight::Bold, WHITE);
        if h < 0.01 {
            return;
        }
        let before = ui.opacity;
        ui.opacity *= h;
        if self.audio.now_playing.is_some() {
            if icon(ui, "song", place(a.right() - 26.), Icon::Ellipsis, tr("Song options"), false) {
                self.song_menu(ui.ctx)
            }
        }
        ui.opacity = before
    }
    /// Whether the pointer is on the panel, eased. On a phone its buttons are always there.
    fn side_hover(&mut self, ui: &mut Ui, a: Rect) -> f32 {
        let on = phone::touch() || ui.enabled && ui.ctx.input.pointer.is_some_and(|p| a.contains(p));
        ui.ctx.animate_bool(Id::new("side-hover"), on, Tuning::SNAP).clamp(0., 1.)
    }
    fn now_playing_view(&mut self, ui: &mut Ui) {
        let Some(song) = self.audio.now_playing.clone() else {
            state(ui, Icon::Music, tr("Nothing playing"), tr("Details appear when a song plays"), None);
            return;
        };
        let lead = song.artists.iter().find(|a| a.uri.starts_with("spotify:artist:")).map(|a| Route::item(&a.uri));
        if let Some(r) = &lead {
            self.ensure(r)
        }
        let catalog = song.uri.starts_with("spotify:track:");
        if catalog && self.v.side_credits.0 != song.uri {
            self.v.side_credits = (song.uri.clone(), None);
            self.jobs.credits(song.uri.clone())
        }
        let hover: f32 = ui.ctx.try_get::<rust_glass::animation::Spring>(Id::new("side-hover")).map_or(0., |s| s.value.clamp(0., 1.));
        let view = ui.available_width();
        ScrollArea::new().id("scroll").content_width(view - 2. * PAD).fade(4., 12.).show(ui, |ui| {
            ui.spacing = 0.;
            let w = ui.available_width();
            let a = row(ui, w);
            self.now_cover(ui, a);
            if hit(ui, "show", a, tr("Expand player")).0.clicked() {
                self.expand_player()
            }
            let a = row(ui, 87.);
            let title = if song.title.is_empty() { tr("Untitled") } else { item_title(&song.uri, &song.title) };
            sliding_text(ui, "title", sub(a, 0., 12., w - lerp(38., 70., if catalog { hover } else { 0. }), 32.), title, 21.6);
            self.artist_line(ui, ui.make_id("by"), sub(a, 0., 43., w - 76., 18.), &song, SMALL);
            let place = |x: f32| Rect::from_center_size(vec2(a.right() - x, a.top() + 38.6), Vec2::splat(30.));
            if catalog && hover > 0.01 {
                let before = ui.opacity;
                ui.opacity *= hover;
                if icon(ui, "share", place(43.6), Icon::Share, tr("Share"), false) {
                    menus::copy(ui.ctx, &song.uri)
                }
                ui.opacity = before
            }
            self.heart(ui, "like", place(11.), &song, 1.);
            let artist = lead.as_ref().and_then(|r| self.pages.get(r).cloned());
            if let Some(Page::Artist(p)) = artist.as_deref() {
                self.artist_card(ui, p);
                ui.space(GAP)
            }
            if !song.artists.is_empty() {
                self.credits_card(ui, &song, artist.as_deref());
                ui.space(GAP)
            }
            if let Some(next) = self.audio.upcoming.first().cloned() {
                self.next_card(ui, &next.track);
                ui.space(GAP)
            }
        })
    }
    /// The title of a card and the link on its right. Returns whether that was pressed.
    fn card_head(&mut self, ui: &mut Ui, a: Rect, title: &str, link: Option<&str>) -> bool {
        ui.painter().fill(a, 7.2, card_color());
        let line = sub(a, PAD, 17.4, a.width() - 2. * PAD, 22.);
        let size = link.map_or(0., |l| ui.ctx.measure(l, SMALL, Weight::Bold).x + 1.);
        text(ui, sub(line, 0., 0., line.width() - size - 8., 22.), title, TEXT, Weight::Bold, WHITE);
        link.is_some_and(|l| link_text_ex(ui, ("more", title), sub(line, line.width() - size, 0., size, 22.), l, SMALL, Weight::Bold, MUTED).0)
    }
    fn artist_card(&mut self, ui: &mut Ui, p: &ArtistPage) {
        let w = ui.available_width();
        let photo = (w * 0.665).round();
        let bio = strip_html(&p.bio);
        let bio = (!bio.is_empty()).then(|| clamp(ui, &bio, SMALL, Weight::Regular, w - 2. * PAD, 3));
        let on = self.saved(&p.uri);
        let button = follow_width(ui, on);
        let listeners = tf("{count} monthly listeners", &[("count", &format_count(p.monthly_listeners))]);
        // In a narrow panel this takes more than one line.
        let listeners = clamp(ui, &listeners, TEXT, Weight::Regular, w - 2. * PAD - button - 10., 3);
        let more = (listeners.size.y - 20.).max(0.);
        // What the listener heard of them on this computer, when anything.
        let heard = self.v.stats.index.mine(ui.ctx, &p.uri).map(|m| history::line(&m));
        let extra = if heard.is_some() { 22. } else { 0. };
        let a = row(ui, photo + 81. + more + extra + bio.as_ref().map_or(0., |l| l.size.y + 20.));
        ui.painter().fill(a, 7.2, card_color());
        let pic = sub(a, 0., 0., w, photo);
        // Only its upper corners are round. The lower ones lie outside of the clip.
        let clip = ui.clip;
        ui.clip = clip.intersect(pic);
        self.cover(ui, sub(a, 0., 0., w, photo + 8.), &p.art, false, Icon::User);
        ui.clip = clip;
        ui.painter().gradient(sub(a, 0., 0., w, 72.), 7.2, Color::black(0.55), Color::black(0.), vec2(0., 1.));
        text(ui, sub(a, PAD, 12., w - 2. * PAD, 22.), tr("About the artist"), TEXT, Weight::Bold, WHITE);
        if hit(ui, "about", pic, tr("About the artist")).0.clicked() {
            self.open_artist_modal(&p.uri, ui.ctx.time)
        }
        let b = sub(a, PAD, photo, w - 2. * PAD, 81.);
        if follow_button(ui, "follow", vec2(b.right(), b.top() + 55.7 + more * 0.5), true, on).1 {
            self.follow(ui.ctx, p, !on)
        }
        let name = ui.ctx.measure(&p.name, TEXT, Weight::Bold).x.min(b.width() - 24.);
        if link_text_ex(ui, "artist", sub(b, 0., 13.4, name + 1., 22.), &p.name, TEXT, Weight::Bold, WHITE).0 {
            self.v.expanded = false;
            self.open(ui.ctx, &p.uri)
        }
        if p.verified {
            verified_badge(ui, vec2(b.left() + name + 12., b.top() + 24.4), 14.)
        }
        ui.painter().text(vec2(b.left(), (b.top() + 55.7 + more * 0.5 - listeners.size.y * 0.5).round()), &listeners, muted_color());
        if let Some(line) = &heard {
            text(ui, sub(b, 0., 73. + more, b.width(), 18.), line, SMALL, Weight::Regular, MUTED)
        }
        if let Some(l) = bio {
            ui.painter().text(vec2(b.left(), b.top() + 82. + more + extra), &l, muted_color())
        }
    }
    fn follow(&mut self, ctx: &mut Context, p: &ArtistPage, on: bool) {
        let item = LibraryItem { name: p.name.clone(), uri: p.uri.clone(), kind: LibraryKind::Artist, art: p.art.clone(), ..Default::default() };
        self.change(ctx, Change::Save(item, on))
    }
    fn credits_card(&mut self, ui: &mut Ui, song: &Track, lead: Option<&Page>) {
        let known = self.v.side_credits.1.as_ref().filter(|_| self.v.side_credits.0 == song.uri);
        let mut people = known.map(credit_rows).unwrap_or_default();
        if people.is_empty() {
            // Until Spotify answers, and where it knows nothing more.
            let role = |n| if n == 0 { tr("Main artist") } else { tr("Featured artist") };
            let artists = song.artists.iter().take(3).enumerate();
            people = artists.map(|(n, a)| CreditPerson { name: a.name.clone(), role: role(n).into(), uri: Some(a.uri.clone()) }).collect()
        }
        // A song of YouTube Music or of a file has no card of its artist above, so what the
        // listener heard of them goes under their names.
        if !song.artists.iter().any(|a| a.uri.starts_with("spotify:artist:")) {
            for p in &mut people {
                if let Some(m) = self.v.stats.index.mine(ui.ctx, &history::key(p.uri.as_deref().unwrap_or_default(), &p.name)) {
                    p.role = format!("{} · {}", p.role, history::brief(&m))
                }
            }
        }
        let a = row(ui, 68. + 54. * people.len() as f32);
        let all = song.uri.starts_with("spotify:track:").then(|| tr("Show all"));
        if self.card_head(ui, a, tr("Credits"), all) {
            self.open_credits(ui.ctx, song.clone())
        }
        for (n, p) in people.iter().enumerate() {
            let b = sub(a, PAD, 61. + 54. * n as f32, a.width() - 2. * PAD, 44.);
            let uri = p.uri.as_deref().filter(|u| u.starts_with("spotify:artist:"));
            let mut w = b.width();
            if let Some(Page::Artist(page)) = lead.filter(|l| matches!(l, Page::Artist(p) if Some(p.uri.as_str()) == uri)) {
                let on = self.saved(&page.uri);
                let (size, pressed) = follow_button(ui, ("credit-follow", n), vec2(b.right(), b.top() + 21.), true, on);
                if pressed {
                    self.follow(ui.ctx, page, !on)
                }
                w -= size + 10.
            }
            let name = sub(b, 0., 0., w, 22.);
            match uri {
                Some(uri) => {
                    let (open, menu) = link_text_ex(ui, ("credit", n), name, &p.name, TEXT, Weight::Medium, WHITE);
                    if open {
                        self.v.expanded = false;
                        self.open(ui.ctx, uri)
                    } else if menu {
                        self.popup(ui.ctx, Menu::artist(ArtistRef { name: p.name.clone(), uri: uri.into() }))
                    }
                }
                None => text(ui, name, &p.name, TEXT, Weight::Medium, WHITE),
            }
            text(ui, sub(b, 0., 22., w, 18.), &p.role, SMALL, Weight::Regular, MUTED)
        }
    }
    fn next_card(&mut self, ui: &mut Ui, t: &Track) {
        let a = row(ui, 122.);
        if self.card_head(ui, a, tr("Next in queue"), Some(tr("Open queue"))) {
            self.v.queue_tab = 0;
            self.v.pane = Pane::Queue
        }
        let b = sub(a, ROW_PAD, 50.5, a.width() - 2. * ROW_PAD, ROW);
        let (r, h) = hit(ui, "next", b, item_title(&t.uri, &t.title));
        self.side_row(ui, b, &recent_item_from_track(t), t.explicit, h, false);
        self.v.right_targets.push((b, Menu::track(t.clone(), None)));
        if r.secondary_clicked || r.clicked() && on_menu(ui, b) {
            self.popup(ui.ctx, Menu::track(t.clone(), None))
        } else if r.clicked() {
            self.play_next_up(ui.ctx, 0)
        }
    }
}
/// The title of a group of rows. The first row begins 16 points under its middle.
pub fn side_title(ui: &mut Ui, s: &str, h: f32) -> Rect {
    let a = row(ui, h);
    let line = sub(a, ROW_PAD, h - 27., a.width() - 2. * ROW_PAD, 22.);
    text(ui, line, s, TEXT, Weight::Bold, WHITE);
    line
}
pub const ROW_HEIGHT: f32 = ROW;
/// Whether a press on the row `b` was on its menu button.
pub fn pressed_menu(ui: &Ui, b: Rect) -> bool {
    on_menu(ui, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contributor_is_listed_once_with_all_roles() {
        let p = |name: &str, role: &str, uri: Option<&str>| CreditPerson { name: name.into(), role: role.into(), uri: uri.map(Into::into) };
        let group = |people| CreditGroup { name: String::new(), people };
        let c = TrackCredits {
            groups: vec![
                group(vec![p("Lowx", "Main Artist", None), p("Ann", "", None)]),
                group(vec![p("Lowx", "Producer", Some("spotify:artist:a")), p("Lowx", "Producer", None), p("Ann", "Composer", None)]),
                group(vec![p("Bo", "Remixer", None), p("Cy", "Engineer", None)]),
            ],
            ..Default::default()
        };
        let rows = credit_rows(&c);
        let rows: Vec<_> = rows.iter().map(|p| (p.name.as_str(), p.role.as_str(), p.uri.as_deref())).collect();
        assert_eq!(rows, [("Lowx", "Main Artist • Producer", Some("spotify:artist:a")), ("Ann", "Composer", None), ("Bo", "Remixer", None)]);
    }
    #[test]
    fn a_long_title_waits_at_both_ends() {
        let over = 80.;
        assert_eq!((slide_at(0., over), slide_at(0.6, over)), (0., 0.));
        assert!((slide_at(1.6, over) - 40.).abs() < 0.01);
        assert_eq!((slide_at(2.6, over), slide_at(3.1, over)), (over, over));
        assert!((slide_at(4.2, over) - 40.).abs() < 0.01);
        assert!(slide_at(5.19, over) < 1.);
    }
}
