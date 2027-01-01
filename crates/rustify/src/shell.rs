//! The window: the library on the left, the page next to it below the search, the inspector on
//! the right, and the player under all of them.
use super::*;
use rust_glass::geometry::lerp;

/// Width of the library when it is folded to covers.
pub const RAIL: f32 = 70.;
/// The narrowest library with names. How wide it gets is up to the page.
const SHELF_MIN: f32 = 280.;
/// The page next to the library keeps this, however far the edge between them is dragged.
pub const PAGE_MIN: f32 = 420.;
/// Between a panel and the page next to it, on top of the margin.
const GUTTER: f32 = 12.;
/// Narrower windows fold the library by themselves, and with the inspector open already these.
const NARROW: f32 = 940.;
const NARROW_WITH_PANE: f32 = 1100.;
/// Height of the line on top of the window, and of what is in it.
pub const HEAD: f32 = 52.;
pub const TOOLBAR: f32 = 44.;
pub const SLIDE: Tuning = Tuning::new(0.28, 1.);
const ZOOM_NEEDS_ROOM: &str = "Make the window larger to zoom in further.";

/// Width of the library when its edge is dragged to `w`, with `room` for it. `None` folds it: there
/// is nothing between covers and names, so it goes to the closest.
fn shelf_at(w: f32, room: f32) -> Option<f32> {
    (w > (RAIL + SHELF_MIN) * 0.5).then(|| w.clamp(SHELF_MIN, room.max(SHELF_MIN)))
}

impl Desk {
    /// Closes the topmost thing, one per press. Returns whether there was one.
    fn escape(&mut self, ctx: &mut Context) -> bool {
        if self.updater.visible() {
            let now = ctx.time;
            self.updater.dismiss(now);
            ctx.set_focus(None)
        } else if self.v.share.is_some() {
            let now = ctx.time;
            self.close_share(now);
            ctx.set_focus(None)
        } else if self.v.credits.is_some() {
            if let Some(m) = self.v.credits.as_mut() {
                if m.closing.is_none() {
                    m.closing = Some(ctx.time);
                }
            }
            ctx.set_focus(None)
        } else if self.v.artist_modal.is_some() {
            if self.v.artist_modal.as_ref().is_some_and(|m| m.closing_at.is_none()) {
                let now = ctx.time;
                self.close_artist_modal(now);
            }
            ctx.set_focus(None)
        } else if self.dj.open {
            self.dj_escape(ctx);
        } else if ctx.close_popups() {
        } else if self.v.search_history_open {
            self.v.search_history_open = false;
            ctx.set_focus(None)
        } else if self.v.library_typing {
            self.search_library(ctx, false)
        } else if self.find_open(ctx.frame, true) {
            self.find_close(ctx)
        } else if !self.v.searching && !self.v.editing && self.picking_lyrics(ctx.frame) {
            self.v.lyric_pick = None
        } else if self.v.searching || !self.v.query.is_empty() && !self.v.expanded && (matches!(self.route, Route::Search(_)) || !phone::is_phone(ctx.screen)) {
            // A phone shows the field only on the search, which keeps it for its tab.
            self.leave_search(ctx)
        } else if self.v.editing {
            ctx.set_focus(None)
        } else if self.ab_available() && self.audio.ab_repeat != rustify_player::AbRepeat::Off {
            self.ab_action(rustify_player::AbRepeatAction::Clear);
        } else if self.v.fullscreen {
            self.v.fullscreen = false
        } else if self.v.pane != Pane::None {
            self.v.pane = Pane::None
        } else if self.v.expanded {
            self.v.expanded = false
        } else if self.v.library_search {
            self.search_library(ctx, false)
        } else if self.find_open(ctx.frame, false) {
            self.find_close(ctx)
        } else {
            self.v.editing = false;
            return false;
        }
        // Escape never leaves the song quiz: a press meant for something else lost the game.
        self.v.editing = false;
        true
    }
    /// Clears the search, and leaves its results for the page it began on.
    fn leave_search(&mut self, ctx: &mut Context) {
        self.v.query.clear();
        self.v.search_at = None;
        self.v.searching = false;
        ctx.set_focus(None);
        if matches!(self.route, Route::Search(_)) && !self.v.past.is_empty() {
            self.history_back()
        }
    }
    /// `back` says that the Escape of this frame is the Back of a phone.
    fn keys(&mut self, ctx: &mut Context, back: bool) {
        if !ctx.input.keys.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        // A window that became too small shows less than the chosen zoom, so a step can change nothing.
        let (at, before): (f64, f32) = ctx.get(Id::new("zoomed"));
        if ctx.time > at && before > 0. {
            ctx.set(Id::new("zoomed"), (0f64, 0f32));
            if before == ctx.pixels_per_point {
                ctx.toast(Some(Icon::Info), tr(ZOOM_NEEDS_ROOM))
            }
        }
        if self.editing_mix() || self.mixer.confirm.is_some() {
            self.mix_keys(ctx);
            return;
        }
        if ctx.input.take_key(Key::Escape) {
            // With nothing left to close it goes back, but never from under a dialog of its own.
            if !self.escape(ctx) && back && self.v.cleanup.is_none() {
                ctx.close_popups();
                self.history_back()
            }
            return;
        }
        if self.updater.visible()
            || self.dj.editing
            || self.v.artist_modal.is_some()
            || self.v.credits.is_some()
            || self.v.share.is_some()
        {
            return;
        }
        // The two buttons on the side of a mouse.
        if !self.v.editing && ctx.input.take_back() {
            ctx.close_popups();
            self.history_back()
        }
        if !self.v.editing && ctx.input.take_forward() {
            ctx.close_popups();
            self.history_forward()
        }
        if self.route == Route::Quiz && !self.v.editing && !self.v.searching && !self.v.library_typing {
            self.quiz_keys(ctx)
        }
        self.shortcuts(ctx)
    }
    /// Makes the interface a step larger or smaller, or with 0 as large as usual.
    pub fn rescale(&mut self, ctx: &mut Context, by: i8) {
        let now = self.extra.zoom.clamp(-ZOOM_STEPS, ZOOM_STEPS);
        let next = if by == 0 { 0 } else { (now + by).clamp(-ZOOM_STEPS, ZOOM_STEPS) };
        let room = ctx.screen.size() * (zoom(now) / zoom(next));
        // A tiled window can be smaller than the smallest one. The usual size and less still fit it.
        if by > 0 && next > 0 && (room.x < MIN_SIZE.0 || room.y < MIN_SIZE.1) {
            ctx.toast(Some(Icon::Info), tr(ZOOM_NEEDS_ROOM));
        } else if next != now {
            ctx.set(Id::new("zoomed"), (ctx.time, if next > 0 { ctx.pixels_per_point } else { 0. }));
            self.extra.zoom = next;
            self.save();
            ctx.request_repaint()
        }
    }
    /// Starts a frame: shortcuts and the release notes. Returns whether the notes are up.
    fn begin(&mut self, ctx: &mut Context) -> bool {
        self.v.right_targets.clear();
        // On a phone Back first closes what is open, the way Escape does, in menus and dialogs too.
        let back = phone::is_phone(ctx.screen) && ctx.input.take_back();
        if back {
            ctx.input.keys.push((Key::Escape, Default::default()))
        }
        let show_news = self.news.as_ref().is_some_and(|news| {
            news.visible()
                || (matches!(self.route, Route::Home(_))
                    && self.pages.contains_key(&self.route)
                    && !self.v.expanded
                    && !self.v.editing
                    && !self.dj.open
                    && self.v.menu.is_none()
                    && !self.updater.visible()
                    && !ctx.any_active())
        });
        if show_news {
            ctx.set_focus(None);
        } else if let Some(action) = self.v.recording {
            self.record_shortcut(ctx, action)
        } else if self.v.menu.is_none() || self.menu_leaves() {
            self.keys(ctx, back);
        }
        self.v.editing = false;
        show_news
    }
    /// Blurred artwork behind everything.
    fn backdrop(&mut self, ctx: &mut Context, g: ImageId) {
        // While a page loads there is no telling what it looks like, so all stays as it was.
        if self.pages.contains_key(&self.route) && self.v.wall_route.as_ref() != Some(&self.route) {
            self.v.wall_route = Some(self.route.clone())
        }
        let p = self.v.wall_route.as_ref().and_then(|r| self.pages.get(r)).cloned();
        let color = self
            .audio
            .now_playing
            .as_ref()
            .and_then(|t| t.color.or_else(|| self.art.color(&t.art)));
        let hint = p.as_deref().and_then(Page::color);
        let wall = self
            .audio
            .now_playing
            .as_ref()
            .map(|t| &t.art)
            .filter(|a| !a.sources.is_empty())
            .or_else(|| match p.as_deref() {
                Some(Page::Home(h)) => h
                    .sections
                    .iter()
                    .flat_map(|s| &s.cards)
                    .find(|c| !c.art.sources.is_empty())
                    .map(|c| &c.art),
                Some(Page::Artist(a)) => Some(&a.art),
                Some(Page::Album(a)) => Some(&a.art),
                Some(Page::List(a)) => Some(&a.art),
                Some(Page::User(p)) => Some(&p.image),
                _ => None,
            })
            // Without a picture there is nothing to wait for, so the last one must not stay.
            .filter(|a| !a.sources.is_empty());
        self.art.wallpaper(
            ctx,
            wall.filter(|_| !self.extra.plain),
            g,
            hint.or(color).unwrap_or(CALM),
            color.or(hint).unwrap_or(CALM),
            self.look.light,
        );
    }
    /// The look of the version, and what the listener's own style changes about it. The first part
    /// takes back what a style no longer says, so the two belong together.
    pub fn apply_look(&mut self, ctx: &mut Context) {
        let skin = self.extra.skin.unwrap_or_default();
        css::set_skin(skin);
        let from = Some((skin, self.extra.glass, css::active().sizes()));
        if self.v.look_from != from {
            // The first one is there already.
            if self.v.look_from.is_some() {
                self.look = Look::of(skin, &self.extra.glass)
            }
            self.v.look_from = from
        }
        self.look.apply(ctx);
        css::apply_to_context(ctx, css::cover());
        self.extra.glass.apply(ctx)
    }
    pub fn shell(&mut self, ctx: &mut Context, g: ImageId) {
        #[cfg(feature = "lab")]
        self.lab_keys(ctx);
        let show_news = self.begin(ctx);
        self.apply_look(ctx);
        let phone = phone::begin(ctx.screen);
        // The search and the profile are in the line on top, so toasts come below it.
        ctx.toast_top = if phone { phone::TOAST_TOP } else { HEAD + 6. };
        if css::spotify() {
            let all = ctx.screen;
            ctx.background().fill(all, 0., css::active().bg_top.unwrap_or(Color::BLACK));
            if phone { self.phone_layout(ctx) } else { self.spotify_layout(ctx) }
        } else if phone {
            self.backdrop(ctx, g);
            self.phone_glow(ctx, g);
            self.phone_layout(ctx)
        } else {
            self.backdrop(ctx, g);
            if css::island() { self.island_layout(ctx, g) } else { self.layout(ctx) }
        }
        self.overlays(ctx, show_news);
        #[cfg(feature = "lab")]
        self.tuner(ctx);
    }
    fn layout(&mut self, ctx: &mut Context) {
        let (t, s) = (self.look, ctx.screen);
        let gap = t.gap;
        self.v.library_typing = false;
        let line = chrome::line(ctx, HEAD, self.v.fullscreen);
        let side_open = self.v.pane != Pane::None;
        if side_open {
            self.v.last_pane = self.v.pane;
        }
        let editing = self.editing_mix();
        let (mix_t, mix_full) = if editing { self.mix_panel_motion(ctx) } else { (0., 0.) };
        // Expanded, the editor has the window for itself and the player.
        let alone = mix_full >= 0.999;
        let most = s.width() - 3. * gap - 2. * GUTTER - PAGE_MIN;
        let (edge, room) = self.fit_library(ctx, most, (side_open || editing).then_some(t.side + gap));
        let slide = |ctx: &mut Context, name: &str, on: bool| ctx.animate_bool(Id::new(name), on, SLIDE).clamp(0., 1.);
        let fold = slide(ctx, "library-fold", self.v.rail);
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

        // The big player has no line, only the window controls are above it.
        let high = if self.v.fullscreen { gap } else { chrome::top_inset(42.) };
        let top = lerp(line.bottom(), high, expand);
        // The player lies under everything, so its buttons stay where they are when a panel opens.
        let small = s.width() - 2. * gap < playback::SMALL_BAR;
        let bar_h = if small { 104. } else { 84. };
        let bar = rect(gap, s.bottom() - gap - bar_h, s.width() - 2. * gap, bar_h);
        // The big player has controls of its own, and leaves that room to the panels.
        let h = lerp(bar.top(), s.bottom(), expand) - gap - top;
        let w = lerp(self.library_width(room), RAIL, fold);
        let shelf = rect(gap - (w + gap) * away, top, w, h);
        let inspector = rect(s.right() - (t.side + gap) * pane, top, t.side, h);
        let mix = self.mix_place(s, shelf.right(), (top, top + h), mix_t, mix_full);
        // In a small window it lies over the page, which would have no room left next to it.
        let free = if editing { mix.docked.left().min(inspector.left()) } else { inspector.left() };
        let right = if free - shelf.right() - 2. * gap < 310. { inspector.left() } else { free };
        let area = Rect { min: vec2(shelf.right() + gap, s.top()), max: vec2(right - gap, s.bottom()) };
        let page = area.shrink2(vec2(GUTTER, 0.));

        if away < 0.999 && !alone {
            Panel::new("library", shelf).padding(0.).corner(t.radius).presence(1. - mix_full).show(ctx, |ui| {
                ui.clip = ui.clip.intersect(shelf);
                let opacity = ui.opacity;
                ui.opacity = opacity * lang_alpha;
                if fold > 0.5 { self.rail(ui) } else { self.shelf(ui) }
                ui.opacity = opacity;
            });
        }
        self.library_edge(ctx, shelf, edge.filter(|_| mix_full < 0.001), room);
        let bare = (1. - expand * 2.).max(0.);
        let chrome = bare * (1. - mix_full);
        self.v.floating = Default::default();
        if bare > 0.001 {
            self.v.floating[0] = bar
        }
        if editing {
            self.v.floating[4] = mix.now
        }
        if chrome > 0.001 {
            self.toolbar(ctx, line.shrink2(vec2(0., (HEAD - TOOLBAR) * 0.5)), chrome, lang_alpha)
        }
        if !alone {
            // The page ends below that line and dissolves there, so nothing runs into the search.
            let body = Rect { min: vec2(page.left(), line.bottom()), max: page.max };
            let insets = (16., bar_h + gap + 20.);
            self.content(ctx, body, chrome, insets, insets, (28., 72.), lang_alpha, lang_slide);
        }
        self.v.page_targets = self.v.right_targets.len();
        self.dj.anchor = dj::NOWHERE;
        if expand < 0.999 {
            // Denser than other glass: bright covers scroll right below the times.
            let dense = Material { dark_range: phone::DOCK, ..ctx.theme.thick };
            Panel::new("player", bar).padding(0.).corner(t.radius).material(dense).presence(1. - expand).show(ctx, |ui| {
                let opacity = ui.opacity;
                ui.opacity = opacity * lang_alpha;
                self.player_bar(ui, bar, small);
                ui.opacity = opacity;
            });
        }
        if expand > 0.001 {
            let area = |left: f32, right: f32| Rect { min: vec2(left, high), max: vec2(right, s.bottom() - gap) };
            // The same once the library and the panel have come to rest.
            let left = if self.v.fullscreen { 0. } else { gap + if self.v.rail { RAIL } else { self.library_width(room) } };
            let right = s.right() - if side_open { t.side + gap } else { 0. };
            self.stage(ctx, area(page.left(), page.right()), area(left + gap + GUTTER, right - gap - GUTTER), expand)
        }
        if editing && mix_t > 0.001 && expand < 0.999 {
            if mix_full < 0.001 && mix_t >= 0.999 {
                self.mix_edge(ctx, &mix)
            }
            // Over the page it has to be easier to read than glass is.
            let dense = Material { dark_range: (0.1, 0.2), ..ctx.theme.thick };
            Panel::new("mix-panel", mix.now).padding(0.).corner(t.radius).material(dense).presence(1. - expand).show(ctx, |ui| {
                ui.clip = ui.clip.intersect(mix.now);
                self.mix_panel(ui)
            });
        }
        if pane > 0.001 {
            Panel::new("inspector", inspector).padding(16.).corner(t.radius).show(ctx, |ui| {
                let opacity = ui.opacity;
                ui.opacity = opacity * lang_alpha;
                self.inspector(ui);
                ui.opacity = opacity;
            });
        }
        self.recent_searches(ctx);
        self.library_menu(ctx);
        self.places_menu(ctx);
        self.more_menu(ctx, if expand > 0.5 { f32::MAX } else { bar.width() });
        self.leave_mix(ctx)
    }
    /// Folds the library where the window has no room for it. `most` is what it may take while no
    /// side panel is open, and `side` what an open one takes away from that. Returns its edge,
    /// unless that is stuck, and the room there is for it.
    pub fn fit_library(&mut self, ctx: &mut Context, most: f32, side: Option<f32>) -> (Option<Response>, f32) {
        let (room, side_open) = (most - side.unwrap_or(0.), side.is_some());
        // Zoom leaves the smallest window a hair short of its size.
        let fits = room > SHELF_MIN - 0.5;
        self.v.library_stuck = most <= SHELF_MIN - 0.5;
        // What is opened by hand in a narrow window folds again with the next wide one.
        self.v.library_narrow = ctx.screen.width() < if side_open { NARROW_WITH_PANE } else { NARROW };
        self.v.library_open &= self.v.library_narrow;
        let edge = (fits && !self.v.fullscreen).then(|| self.pull_library(ctx, room));
        self.v.rail = !fits || if self.v.library_narrow { !self.v.library_open } else { self.extra.compact };
        (edge, room)
    }
    /// Width of the library when it is open.
    pub fn library_width(&self, room: f32) -> f32 {
        let w = if self.extra.library_width > 0. { self.extra.library_width } else { self.look.side };
        w.clamp(SHELF_MIN, room.max(SHELF_MIN))
    }
    /// Resizes the library while its edge is held, or with the arrow keys. A press without a drag
    /// folds it to covers and opens it again. The Spotify version has a button for the first.
    fn pull_library(&mut self, ctx: &mut Context, room: f32) -> Response {
        let id = Id::new("library-edge");
        let layer = ctx.layer(id, Order::Bar);
        let r = ctx.interact(id, self.v.library_edge, Rect::EVERYTHING, layer, Sense::Drag);
        let (folded, open) = (self.v.rail, self.library_width(room));
        let now = if folded { RAIL } else { open };
        // Opening it is not a wish for the width it happens to have in this window.
        let (mut fold, mut unfold, edge_folds) = (false, false, !css::spotify());
        let mut to = ctx.take_access_number(id).map(|w| w as f32);
        if r.pressed {
            self.v.library_pull = now;
            self.v.library_grabbed = now
        } else if r.held && r.delta.x != 0. {
            self.v.library_pull += r.delta.x;
            to = Some(self.v.library_pull)
        } else if r.released && folded {
            unfold = (self.v.library_pull - RAIL).abs() < 4.
        } else if r.released && (self.v.library_pull - self.v.library_grabbed).abs() < 2. {
            fold = edge_folds
        }
        if r.focused && folded && (ctx.input.take_key(Key::Right) || ctx.input.take_key(Key::Enter)) {
            unfold = true
        } else if r.focused && edge_folds && ctx.input.take_key(Key::Enter) {
            fold = true
        } else if r.focused && !folded {
            if ctx.input.take_key(Key::Right) {
                to = Some(now + 20.)
            } else if ctx.input.take_key(Key::Left) {
                // A step below the narrowest is as far as the covers.
                to = Some(if now > SHELF_MIN { (now - 20.).max(SHELF_MIN) } else { RAIL })
            }
        }
        if let Some(w) = to {
            let w = shelf_at(w.round(), room);
            self.fold_library(w.is_none());
            self.extra.library_width = w.unwrap_or(self.extra.library_width)
        } else if fold || unfold {
            self.fold_library(fold)
        }
        if r.released || to.is_some() && !r.held {
            self.save()
        }
        if r.hovered || r.held {
            ctx.cursor = rust_glass::context::Cursor::ResizeHorizontal
        }
        r
    }
    /// The gap between the library and the page. It shows a line while it can be dragged.
    pub fn library_edge(&mut self, ctx: &mut Context, shelf: Rect, r: Option<Response>, room: f32) {
        let gap = self.look.gap;
        let a = rect(shelf.right() - 4., shelf.top(), gap + 4., shelf.height());
        self.v.library_edge = if r.is_some() { a } else { Rect::default() };
        let Some(r) = r else { return };
        let layer = ctx.layer(r.id, Order::Bar);
        let mut ui = Ui::new(ctx, layer, r.id, a);
        let t = ui.ctx.animate_bool(r.id.with("hover"), r.hovered || r.held, Tuning::SNAP);
        // In glass a short grip is always there: nothing else folds and opens the library.
        let (rest, faint) = if css::spotify() { (1., 0.) } else { (t, 0.16) };
        let tall = a.height() - 2. * self.look.radius;
        let line = Rect::from_center_size(vec2(shelf.right() + gap * 0.5, a.center().y), vec2(3., lerp(44f32.min(tall), tall, rest)));
        ui.painter().fill(line, Corner::Capsule, Color::white(lerp(faint, 0.32, t)));
        ui.focus_ring(r.id, line, 5.);
        if let Some(p) = r.pointer.filter(|_| r.hovered && !r.held && (self.v.rail || !css::spotify())) {
            let label = if self.v.rail { tr("Open library") } else { tr("Show covers only") };
            beside(&mut ui, r.id, Rect::from_center_size(vec2(line.right(), p.y), Vec2::ZERO), label)
        }
        if let Some(n) = ui.access(r.id, rust_glass::accessibility::Role::Slider, a) {
            n.label(tr("Library width")).numeric(shelf.width().into(), RAIL.into(), room.into(), None);
        }
        ui.focusable(r.id)
    }
    /// Menus, dialogs and the DJ, above whatever the layout has drawn.
    fn overlays(&mut self, ctx: &mut Context, show_news: bool) {
        self.dj_panel(ctx);
        self.menu(ctx);
        self.credits_modal(ctx);
        self.cleanup_modal(ctx);
        self.artist_modal(ctx);
        // The lines picked on the lyrics of the song that plays become a card.
        if let Some((uri, lines)) = self.v.lyric_card.take() {
            if let Some(song) = self.audio.now_playing.clone().filter(|t| t.uri == uri) {
                self.lyrics_card(ctx, &song, lines)
            }
        }
        self.share_modal(ctx);
        self.mix_dialog(ctx);
        if show_news {
            if self.news.as_mut().is_some_and(|news| news.show(ctx)) {
                self.news = None;
                ctx.request_repaint();
            }
        } else {
            self.updater.show(ctx, self.extra.reduce);
        }
        self.dj_dismiss(ctx);
        // What closes with a press next to it does so on the line on top too, instead of moving the window.
        let menu = self.v.menu.as_ref().is_some_and(|m| !m.dialog()) && !self.menu_leaves();
        if menu || self.v.search_history_open || self.dj.open || ctx.any_popup_open() {
            chrome::hold(ctx);
            // Also a popup that is not drawn any more, or the window would never move again.
            if ctx.input.pressed && !ctx.any_active() && ctx.input.pointer.is_some_and(|p| p.y < HEAD) {
                ctx.close_popups();
            }
        }
    }
    /// The page of the current route with its transitions. `insets` keep room for bars that
    /// float over `body`, `fade` dissolves the edges.
    pub fn content(
        &mut self,
        ctx: &mut Context,
        body: Rect,
        chrome: f32,
        insets: (f32, f32),
        old_insets: (f32, f32),
        fade: (f32, f32),
        lang_alpha: f32,
        lang_slide: f32,
    ) {
        // Everything on the page moves by whole pixels, or each part of it would round its own way
        // and tremble against the others.
        let ppp = ctx.pixels_per_point;
        let whole = |v: f32| (v * ppp).round() / ppp;
        let body = body.snap(ppp);
        #[cfg(feature = "lab")]
        ctx.set(Id::new("page-area"), body);
        let p = self.pages.get(&self.route).cloned();
        if let Some(m) = self.v.cover_morph.clone() {
            let ready = p.is_some();
            let x = if m.at >= 0. {
                ((ctx.time - m.at).max(0.) / MORPH_DURATION).clamp(0., 1.) as f32
            } else {
                0.
            };
            let fade = if ready {
                if self.v.page_in_at > 0. {
                    ((ctx.time - self.v.page_in_at) / MORPH_DURATION).clamp(0., 1.) as f32
                } else {
                    x
                }
            } else {
                0.
            };
            if m.at >= 0. && x >= 1. && ready && fade >= 1. {
                self.v.cover_morph = None;
            }
        }
        let transition = self.v.transition;
        let reveal = matches!(transition, Transition::Reveal);
        if reveal && self.v.entered < 0. {
            self.v.entered = ctx.time;
        }
        let t = if ctx.theme.reduce_motion || !reveal {
            0.
        } else {
            (1. - ((ctx.time - self.v.entered) as f32 / PAGE_FADE as f32).clamp(0., 1.)).powi(3)
        };
        let slide = match transition {
            Transition::Slide(_) | Transition::SlideX(_) | Transition::Morph | Transition::Unfold
                if !ctx.theme.reduce_motion =>
            {
                if self.v.transition_at < 0. {
                    self.v.transition_at = ctx.time;
                }
                let morph = matches!(transition, Transition::Morph);
                let sign = match transition {
                    Transition::Slide(s) | Transition::SlideX(s) => s,
                    _ => 0.,
                };
                let long = match transition {
                    Transition::Morph => MORPH_DURATION as f32,
                    Transition::Unfold => UNFOLD as f32,
                    _ => 0.24,
                };
                let x = ((ctx.time - self.v.transition_at).max(0.) as f32 / long).clamp(0., 1.);
                let ease_out = |v: f32| {
                    let v = v.clamp(0., 1.);
                    1. - (1. - v).powi(3)
                };
                let smooth = |v: f32| {
                    let v = v.clamp(0., 1.);
                    v * v * (3. - 2. * v)
                };
                let (out, inn) = if morph {
                    (smooth(x / 0.72), ease_out(x))
                } else if transition == Transition::Unfold {
                    (smooth(x / 0.4), x)
                } else {
                    (ease_out(x / 0.26), ease_out((x - 0.20) / 0.80))
                };
                if x < 1. {
                    ctx.request_repaint();
                }
                Some((
                    if morph { 0. } else { sign },
                    out,
                    inn,
                    !morph && matches!(transition, Transition::SlideX(_)),
                ))
            }
            _ => None,
        };
        let (mut new_dx, mut new_dy, old_dx, old_dy, mut slide_a, mut old_a) = match slide {
            Some((sign, out, inn, true)) => (
                sign * 16. * (1. - inn),
                0.,
                -sign * 8. * out,
                0.,
                inn,
                1. - out,
            ),
            Some((sign, out, inn, false)) => (
                0.,
                sign * 12. * (1. - inn),
                0.,
                -sign * 8. * out,
                inn,
                1. - out,
            ),
            None => (0., 0., 0., 0., 1., 0.),
        };
        // A page that opens from a card comes in from the side, under the flying cover.
        if matches!(transition, Transition::Morph) && slide.is_some() {
            new_dx = 19. * (1. - slide_a);
            new_dy = 0.;
        }
        // The page with all covers of a shelf draws them on their way, so it stays in sight.
        if slide.is_none_or(|s| s.2 >= 1.) {
            self.v.flight = None
        }
        let landing = self.v.flight.as_ref().is_some_and(|f| f.back);
        if let (Some(_), Some((_, out, ..))) = (&self.v.flight, slide) {
            (slide_a, old_a) = if landing { (out, 1.) } else { (1., 1. - out) }
        }
        let page_in = if matches!(transition, Transition::Morph) && self.v.page_in_at > 0. {
            let v = ((ctx.time - self.v.page_in_at) / MORPH_DURATION).clamp(0., 1.) as f32;
            if v < 1. {
                ctx.request_repaint();
            }
            1. - (1. - v).powi(3)
        } else {
            1.
        };
        if t > 0. {
            ctx.request_repaint()
        }
        if chrome <= 0.001 {
            return;
        }
        let hero = Self::hero_slot(body, insets.0);
        let hero = Rect::from_min_size(hero.snap(ppp).min, hero.size());
        let (old_by, new_by) = (vec2(whole(old_dx), whole(old_dy)), vec2(whole(new_dx), whole(new_dy + lang_slide)));
        let mut page_scroll = 0.;
        // Between the library and the page a cover flies over the glass, not under it.
        let over = self.v.cover_morph.as_ref().is_some_and(|m| [m.from, m.to].iter().any(|r| r.width() > 1. && r.left() < body.left() - GUTTER));
        region(ctx, "content", body, |ui| {
            let clip = if !css::spotify() {
                body.expand(42.)
            } else if matches!(&self.route, Route::Search(q) if !q.is_empty()) {
                // Only the results of a search leave a margin on the page.
                body.expand2(vec2(spotify::SIDE, 0.))
            } else {
                body
            };
            ui.clip = clip;
            if slide.is_some_and(|s| s.2 >= 1.) {
                self.v.prev_page = None;
                self.v.prev_route = None;
            }
            let old = (body.translate(old_by), ((1. - t) * chrome * old_a).clamp(0., 1.));
            if slide.is_some() && !landing {
                self.old_page(ui, old, old_insets, fade)
            }
            ui.opacity = (1. - t) * chrome * slide_a * page_in * lang_alpha;
            let route = self.route.clone();
            page_scroll = self.page_view(
                ui,
                &route,
                p.as_deref(),
                body.translate(new_by),
                insets,
                fade,
            );
            self.v.page_scroll = page_scroll;
            if landing {
                self.old_page(ui, old, old_insets, fade)
            }
            ui.opacity = 1.;
            if !over {
                self.draw_cover_morph(ui, Some(body), hero, p.is_some(), page_scroll, new_by)
            }
        });
        if over {
            let id = Id::new("flying-cover");
            let (layer, all) = (ctx.layer(id, Order::Window), ctx.screen);
            self.draw_cover_morph(&mut Ui::new(ctx, layer, id, all), None, hero, p.is_some(), page_scroll, new_by)
        }
        let spinner_alpha = if let Some(done) = self.v.loading_done {
            let v = ((ctx.time - done) / SPINNER_FADE).clamp(0., 1.) as f32;
            if v >= 1. {
                self.v.loading_done = None;
                self.v.loading_out_from = 0.;
                0.
            } else {
                ctx.request_repaint();
                self.v.loading_out_from * (1. - v * v * (3. - 2. * v))
            }
        } else if p.is_none() {
            if let Some(since) = self.v.loading_since {
                let v = ((ctx.time - since) / SPINNER_FADE).clamp(0., 1.) as f32;
                if v < 1. {
                    ctx.request_repaint();
                }
                1. - (1. - v).powi(3)
            } else {
                0.
            }
        } else {
            0.
        };
        if spinner_alpha > 0.002 && !ctx.theme.reduce_motion {
            region(ctx, "loading", body, |ui| {
                spinner(ui, body.center(), spinner_alpha)
            });
        }
    }
    /// The page that is left, while it goes.
    fn old_page(&mut self, ui: &mut Ui, (body, opacity): (Rect, f32), insets: (f32, f32), fade: (f32, f32)) {
        let Some(route) = self.v.prev_route.clone().filter(|_| opacity > 0.001) else { return };
        let page = self.v.prev_page.clone();
        if page.is_none() && !route.is_local() {
            return;
        }
        // Covers on their way keep their colors, and what is switched off pales.
        let flies = self.v.flight.as_ref().is_some_and(|f| f.back);
        ui.add_enabled(flies, |ui| {
            ui.opacity = opacity;
            self.v.rendering_old = true;
            self.page_view(ui, &route, page.as_deref(), body, insets, fade);
            self.v.rendering_old = false;
        });
    }
    /// The search field: debounced, opens pasted links, Enter keeps the query.
    pub fn search_box(&mut self, ui: &mut Ui, w: f32, hint: &str) {
        let submit = ui.ctx.input.key(Key::Enter) && !self.dj.editing && self.v.menu.is_none();
        // The icon and the margins of the field take 50 points.
        let short = fitted(ui, hint, &TextStyle::new(ui.ctx.theme.body_size), w - 50.);
        let hint = short.as_ref().map_or(hint, |t| t.as_str());
        let mut edit = TextEdit::new(&mut self.v.query).search().hint(hint).width(w);
        if !css::spotify() {
            // The glass it lies on is the field.
            edit = edit.plain()
        }
        let r = ui.add(edit);
        ui.ctx.access_label(r.id, tr("Search"));
        (self.v.search_rect, self.v.search_id) = (r.rect, Some(r.id));
        if std::mem::take(&mut self.v.focus_search) {
            ui.ctx.set_focus(Some(r.id));
            ui.ctx.request_repaint()
        }
        // Enter takes the focus from the field, so look at the frame before as well.
        let had = std::mem::replace(&mut self.v.searching, r.focused);
        self.v.editing |= r.focused;
        if r.focused && !had {
            // The keys can bring one here while the DJ is open, which would lie above the results.
            self.dj_close()
        }
        if r.focused && !had && self.v.query.trim().is_empty() {
            self.v.search_history_open = true;
            self.refresh_history(ui.ctx.time, false)
        }
        if r.changed {
            self.v.search_history_open = false;
            self.v.search_at = Some(ui.ctx.time + 0.31)
        }
        // Tab has taken it to the recent searches, where Enter opens one.
        let submit = submit && (r.focused || had && ui.ctx.key_focus().is_none());
        if !submit && self.v.search_at.is_none_or(|at| ui.ctx.time < at) {
            return;
        }
        self.v.search_at = None;
        self.v.search_history_open = false;
        let q = self.v.query.trim().to_owned();
        if let Some(route) = Route::link(&q) {
            ui.ctx.set_focus(None);
            self.go(route)
        } else if self.open_invitation(ui.ctx, &q) {
            // A link to join a Blend asks first, in a dialog.
        } else if rustify_core::short_link::is_short(&q) {
            // The phone app shares these. Where they lead comes in a moment.
            if self.v.short_link.as_deref() != Some(q.as_str()) {
                ui.ctx.set_focus(None);
                self.v.short_link = Some(q.clone());
                self.jobs.short_link(q.clone())
            }
        } else if matches!(self.route, Route::Search(_)) {
            // Typing on refines the page in place, so Back leaves the search in one step.
            self.route = Route::Search(q.clone());
            self.v.transition = Transition::Reveal;
            self.v.transition_at = -1.;
            self.v.entered = -1.;
            let r = self.route.clone();
            self.ensure(&r)
        } else if !q.is_empty() {
            self.go(Route::Search(q.clone()))
        }
        if submit {
            self.extra.remember(&q);
            ui.ctx.set_focus(None)
        }
    }
    /// What was opened from the search before, below its field while that is empty.
    pub fn recent_searches(&mut self, ctx: &mut Context) {
        const LINE: f32 = 52.;
        let t = ctx.animate_bool(Id::new("recent-searches"), self.v.search_history_open, Tuning::SNAP);
        if t <= 0.001 && !self.v.search_history_open {
            return;
        }
        let field = self.v.search_rect;
        let items = self.history_items();
        // A narrow phone has less room than it would like.
        let w = field.width().clamp(380., 560.).min(ctx.screen.width() - 2. * self.look.gap);
        let top = field.bottom() + 12.;
        let tall = 32. + items.len().max(1) as f32 * LINE + 44. + 24.;
        let x = (field.left() - 12.).clamp(self.look.gap, (ctx.screen.right() - w - self.look.gap).max(self.look.gap));
        let panel = rect(x, top, w, tall.min(ctx.screen.bottom() - top - self.look.gap));
        let open = self.v.search_history_open;
        let mark = ctx.focus_mark();
        let mut rows: Vec<Id> = Vec::new();
        let loading = self.v.history_loading;
        let (mut gone, mut clear, mut browse) = (None, false, false);
        let mut opened: Option<(RecentItem, Rect)> = None;
        Panel::new("recent-searches", panel).presence(t).order(Order::Window).padding(12.).corner(self.look.radius).show(ctx, |ui| {
            ui.opacity *= t;
            ui.enabled = open;
            ui.spacing = 0.;
            let a = row(ui, 32.);
            text(ui, sub(a, 8., 0., a.width() - 16., 28.), tr("Recent searches"), 14., Weight::Semibold, MUTED);
            if items.is_empty() {
                let a = row(ui, LINE);
                text(ui, sub(a, 8., 0., a.width() - 16., 32.), if loading { tr("Loading…") } else { tr("What you open from the search shows up here") }, 14., Weight::Regular, MUTED)
            } else {
                let h = ui.available_height() - 44.;
                ScrollArea::new().id("recent").height(h).fade(4., 14.).show_rows(ui, LINE, items.len(), |ui, range| {
                    for i in range {
                        let item = &items[i];
                        let b = row(ui, LINE);
                        let title = item_title(&item.uri, &item.title);
                        let (r, _) = hit(ui, ("recent", &item.uri), b, title);
                        rows.push(r.id);
                        let forget = ui.make_id(("forget", &item.uri));
                        let inside = ui.ctx.input.pointer.is_some_and(|p| b.contains(p) && ui.clip.contains(p))
                            || ui.ctx.shows_focus(r.id)
                            || ui.ctx.shows_focus(forget);
                        let h = ui.ctx.animate_bool(r.id.with("inside"), inside, Tuning::SNAP);
                        ui.painter().fill(b, 12., Color::white(0.08 * h));
                        let person = item.uri.starts_with("spotify:user:");
                        let round = item.kind == EntityKind::Artist || person || item.uri.starts_with("spotify:author:");
                        let art = sub(b, 6., 6., 40., 40.);
                        self.cover(ui, art, &item.art, round, if person { Icon::User } else { Icon::Music });
                        text(ui, sub(b, 58., 6., b.width() - 104., 22.), title, 14.5, Weight::Semibold, WHITE);
                        text(ui, sub(b, 58., 28., b.width() - 104., 18.), &i18n::subtitle(&item.subtitle), 12.5, Weight::Regular, MUTED);
                        let old = ui.opacity;
                        ui.opacity *= phone::shown(h);
                        if icon(ui, ("forget", &item.uri), sub(b, b.width() - 42., 9., 34., 34.), Icon::Close, tr("Remove from recent searches"), false) {
                            gone = Some(item.uri.clone())
                        } else if r.clicked() {
                            opened = Some((item.clone(), art))
                        }
                        ui.opacity = old;
                    }
                })
            }
            let a = sub(ui.available(), 0., 8., ui.available_width(), 32.);
            let w = button_width(ui, tr("Browse categories"), 13., 28., 142.);
            let clear_w = button_width(ui, tr("Clear"), 13., 28., 64.);
            browse = chip(ui, "browse", sub(a, 6., 0., w, 32.), tr("Browse categories"), 13., false);
            clear = !items.is_empty() && chip(ui, "clear", sub(a, w + 14., 0., clear_w, 32.), tr("Clear"), 13., false)
        });
        if let Some(id) = self.v.search_id.filter(|_| open) {
            // Tab and the arrows go on from the field to what it has opened.
            let inside = ctx.focus_after(mark, id);
            let i = &ctx.input;
            let outside = i.pressed && i.pointer.is_some_and(|p| !panel.contains(p) && !field.contains(p));
            let left = !self.v.searching && !inside && !i.down && !i.pressed && !i.released;
            if outside || left || !i.focused || self.v.fullscreen {
                self.v.search_history_open = false;
                ctx.request_repaint()
            }
            let step = ctx.input.take_key(Key::Down) as i32 - ctx.input.take_key(Key::Up) as i32;
            // The field comes before the first one.
            let at = rows.iter().position(|r| ctx.shows_focus(*r)).map(|i| i as i32);
            let next = at.or(self.v.searching.then_some(-1)).map(|at| at + step).filter(|_| step != 0);
            match next {
                Some(-1) => ctx.focus_with_keys(id),
                Some(n) => {
                    if let Some(row) = usize::try_from(n).ok().and_then(|n| rows.get(n)) {
                        ctx.focus_with_keys(*row)
                    }
                }
                None => {}
            }
            // The button that was pressed goes away.
            if inside && (gone.is_some() || clear) {
                ctx.focus_with_keys(id)
            }
        }
        if let Some(uri) = gone {
            self.remove_history_item(&uri)
        }
        if clear {
            self.clear_history()
        }
        if browse {
            ctx.set_focus(None);
            self.go(Route::Search(String::new()))
        }
        if let Some((item, from)) = opened {
            ctx.set_focus(None);
            match Route::link(&item.uri) {
                Some(route) => {
                    let round = item.kind == EntityKind::Artist;
                    if !self.morph_open_overlay(route.clone(), item.art, round, Icon::Music, from) {
                        self.go(route)
                    }
                }
                None => self.go(Route::Search(item.title)),
            }
        }
    }
    pub fn history_buttons(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width() * 0.5;
        for (i, ic, label, on) in [(0., Icon::ChevronLeft, "Back", !self.v.past.is_empty()), (1., Icon::ChevronRight, "Forward", !self.v.forward.is_empty())] {
            let b = sub(a, i * w, 0., w, a.height());
            if !on {
                ui.painter().icon(b.center(), 19., ic, Color::white(0.26))
            } else if icon(ui, label, b, ic, tr(label), false) {
                if i == 0. { self.history_back() } else { self.history_forward() }
            }
        }
    }
    /// The listener's picture, which opens the settings.
    pub fn me(&mut self, ui: &mut Ui, a: Rect) {
        let (r, h) = hit(ui, "me", a, tr("Profile and settings"));
        let art = match self.pages.get(&Route::Profile).map(AsRef::as_ref) {
            Some(Page::Profile(p)) => p.avatar.clone(),
            _ => ImageSet::default(),
        };
        self.cover(ui, a, &art, true, Icon::User);
        let on = self.route == Route::Settings;
        ui.painter().stroke(a.expand(2.), Corner::Capsule, 1.5, Color::white(h * 0.8).lerp(accent_color(), on as u8 as f32));
        if r.hovered {
            tooltip(ui.ctx, r.id, a, tr("Profile and settings"))
        }
        if r.clicked() {
            if self.route != Route::Settings {
                self.v.next_transition = Some(Transition::SlideX(1.0));
            }
            self.go(Route::Settings)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_library_stops_at_its_limits_and_folds_below_them() {
        assert_eq!(shelf_at(350., 900.), Some(350.));
        assert_eq!(shelf_at(2000., 900.), Some(900.), "never up to the right side of the window");
        assert_eq!(shelf_at(2000., 279.9), Some(SHELF_MIN), "the smallest window has room for the narrowest one");
        assert_eq!(shelf_at(200., 900.), Some(SHELF_MIN));
        assert_eq!(shelf_at(150., 900.), None);
        assert_eq!(shelf_at(-40., 900.), None);
    }
}
