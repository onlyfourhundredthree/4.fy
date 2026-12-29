//! The Spotify version of the window: a bar with the search on top, panels on black below it, and
//! the player along the bottom. Pages, menus and dialogs are shared with the glass version and look
//! at [`css::spotify`] where they differ.
use super::*;
use menus::Menu;
use pages::Head;
use rust_glass::{geometry::lerp, paint::Feather};
use shell::{PAGE_MIN, RAIL, SLIDE};

const TOP: f32 = 64.;
const BAR: f32 = 80.;
/// From the edge of the page panel to what is on it.
pub const SIDE: f32 = 24.;
const BLACK: Color = Color::hex(0);

/// Color of the panels.
pub fn panel_color() -> Color {
    css::active().panel.unwrap_or(css::PANEL)
}
/// Color of a card on a panel.
pub fn card_color() -> Color {
    css::active().surface_bg.unwrap_or(css::CARD)
}

/// Width of what is on a page whose panel is `w` wide.
pub fn page_column(w: f32) -> f32 {
    (w - 2. * page_margin()).max(120.)
}
/// From the edge of the page panel to what is on the page.
pub fn page_margin() -> f32 {
    if phone::on() { phone::MARGIN } else { SIDE + 24. }
}
/// Size of the cover in a page head that is `w` wide.
pub fn head_cover(w: f32) -> f32 {
    // Content in the Spotify skin matches its desktop sizes at the physical pixels
    // of the layout (the window supplies the larger interface points).
    (115. + 93. * ((w - 444.) / 381.).clamp(0., 1.)).round()
}
/// Where the colored part of a profile ends on a panel that is `w` wide, below its picture.
fn profile_edge(w: f32) -> f32 {
    SIDE + 6. + head_cover(page_column(w)) + 22.
}
/// Draws the seal in front of the kind of a page.
pub type Badge = fn(&mut Ui, Vec2, f32);
pub(crate) fn slab(id: &str, a: Rect) -> Panel {
    let plain = Material { tint: Some(panel_color()), shadow: 0., ..Material::REGULAR };
    Panel::new(id, a).padding(0.).corner(corner()).material(plain)
}
/// How round the panels are. What is on them comes close to their corners.
fn corner() -> f32 {
    css::active().radius.map_or(8., |r| r.min(24.))
}

impl Desk {
    pub fn spotify_layout(&mut self, ctx: &mut Context) {
        let (t, s) = (self.look, ctx.screen);
        let gap = t.gap;
        self.v.library_typing = false;
        let strip = if self.v.fullscreen { 0. } else { chrome::top_inset(34.) };
        let song = self.audio.now_playing.clone();
        let mix_editor = self.mixer.editor.is_some();
        let (mix_t, mix_full) = if mix_editor { self.mix_panel_motion(ctx) } else { (0., 0.) };
        // Lyrics take the place of the page, everything else opens next to it.
        let pane_mode = !mix_editor && !matches!(self.v.pane, Pane::None | Pane::Lyrics);
        let lyrics_mode = !mix_editor && self.v.pane == Pane::Lyrics;
        if pane_mode {
            self.v.last_pane = self.v.pane;
        }
        // The song that plays leaves a strip at the edge of the window when it is closed.
        let strip_mode = song.is_some() && !pane_mode && !mix_editor;
        let peek = ctx.animate_bool(Id::new("side-peek"), strip_mode && self.v.side_peek, Tuning::SMOOTH).max(0.);
        let closed = if strip_mode { lerp(sidebar::STRIP, sidebar::PEEK, peek) } else { 0. };
        // Hovering the closed strip grows it over the page edge; only an opened
        // panel resizes the page and its scroll bar.
        let reserved = if strip_mode { sidebar::STRIP } else { 0. };
        let edge_strip = if song.is_some() { sidebar::STRIP } else { 0. };
        let most = s.width() - 3. * gap - PAGE_MIN - edge_strip;
        // The panel opens in place of the strip.
        let side = if pane_mode { Some(self.side_width() + gap - edge_strip) } else { mix_editor.then_some(t.side + gap) };
        let (edge, room) = self.fit_library(ctx, most, side);
        let slide = |ctx: &mut Context, name: &str, on: bool| ctx.animate_bool(Id::new(name), on, SLIDE).clamp(0., 1.);
        let fold = slide(ctx, "library-fold", self.v.rail);
        let expand = slide(ctx, "expand", self.v.expanded);

        let (top, bottom) = (strip + TOP, s.bottom() - BAR);
        let h = bottom - top;
        let shelf = rect(gap, top, lerp(self.library_width(room), RAIL, fold), h);
        // Without room for a page next to it the side panel lies on top of the page.
        let side_w = self.side_width();
        let covers = s.width() - RAIL - side_w - 4. * gap < PAGE_MIN;
        let side = Rect { min: vec2(s.right() - gap - side_w, lerp(top, strip + gap, expand)), max: vec2(s.right() - gap, lerp(bottom, s.bottom() - gap, expand)) };
        let place = self.mix_place(s, shelf.right(), (top, bottom), mix_t, mix_full);
        let full_page = mix_editor && mix_full >= 0.999;
        let overlay = mix_editor && place.docked.left() - shelf.right() - 2. * gap < 310.;
        let right = if full_page || overlay {
            s.right()
        } else if mix_editor {
            place.docked.left()
        } else if pane_mode && !covers {
            side.left()
        } else {
            s.right() - reserved
        };
        // On whole pixels, or a panel that opens next to the page moves all that is on it by one.
        let main = Rect { min: vec2(shelf.right() + gap, top), max: vec2(right - gap, bottom) }.snap(ctx.pixels_per_point);
        let over = if covers && pane_mode && !mix_editor { side } else { Rect::default() };
        self.v.floating = [Rect { min: vec2(0., bottom), max: s.max }, over, Rect::default(), Rect::default(), if mix_editor { place.now } else { Rect::default() }];

        self.dj.anchor = dj::NOWHERE;
        if expand < 0.999 {
            self.top_bar(ctx, rect(0., strip, s.width(), TOP), 1. - expand);
            if !full_page {
                slab("library", shelf).presence(1. - expand).show(ctx, |ui| {
                    ui.clip = ui.clip.intersect(shelf);
                    if fold > 0.5 { self.spotify_rail(ui) } else { self.spotify_shelf(ui) }
                });
                self.library_edge(ctx, shelf, edge, room);
            }
        }
        if !full_page {
            let search_body = matches!(&self.route, Route::Search(q) if !q.is_empty());
            let body = if css::spotify() && !search_body {
                main
            } else {
                main.shrink2(vec2(if css::spotify() { SIDE + 24. } else { SIDE }, 0.))
            };
            match song.as_ref().filter(|_| lyrics_mode) {
                Some(song) => self.lyrics_page(ctx, main, song, 1. - expand),
                None => self.content(ctx, body, (1. - expand * 2.).max(0.), (SIDE, 32.), (SIDE, 32.), (0., 0.), 1., 0.),
            }
            // After the page, whose scroll position it follows. It lies in the background all the same.
            self.page_panel(ctx, main, 1. - expand);
            self.profile_sticky(ctx, main, 1. - expand);
            self.v.page_targets = self.v.right_targets.len();
        } else {
            self.v.page_targets = 0;
        }
        if mix_editor && mix_t > 0.001 && expand < 0.999 {
            if mix_full < 0.001 && mix_t >= 0.999 {
                self.mix_edge(ctx, &place)
            }
            slab("mix-panel", place.now).presence(mix_t).show(ctx, |ui| {
                ui.clip = ui.clip.intersect(place.now);
                self.mix_panel(ui)
            });
        }
        if expand < 0.999 {
            let bar = self.v.floating[0];
            region(ctx, "player", bar, |ui| {
                ui.opacity = 1. - expand;
                self.spotify_bar(ui, bar)
            });
        }
        if expand > 0.001 {
            let color = self.cover_color(song.as_ref().map(|t| (&t.art, t.color)));
            ctx.background().gradient(s, 0., color.lerp(BLACK, 0.35).fade(expand), color.lerp(BLACK, 0.82).fade(expand), vec2(0., 1.));
            let right = if pane_mode { side.left() } else { s.right() };
            let area = Rect { min: vec2(SIDE, strip + 16.), max: vec2(right - SIDE, s.bottom() - 16.) };
            self.stage(ctx, area, area, expand)
        }
        if pane_mode {
            slab("inspector", side).show(ctx, |ui| self.side_panel(ui));
            if !covers && expand < 0.001 {
                self.side_edge(ctx, side)
            }
        } else {
            self.v.pane_seen = None;
            if strip_mode && expand < 0.5 {
                // It goes on beyond the window, so only its left corners are round.
                let a = Rect { min: vec2(s.right() - closed, top), max: vec2(s.right(), bottom) };
                // The divider and the strip peek travel over the page edge; clip
                // the page visually to its new rounded edge without reflowing it.
                let page_right = s.right() - closed - gap;
                let layer = ctx.layer(Id::new("side-strip-gap"), Order::Content);
                let shade = css::active().bg_top.unwrap_or(BLACK).fade((1. - expand).clamp(0., 1.));
                let mut p = ctx.painter(layer, s);
                let page_area = Rect { min: vec2(main.left(), top), max: vec2(page_right, bottom) };
                let outside = p.add_mask(page_area, corner(), true, Feather::default());
                let x = (page_right - corner()).max(main.left());
                p.with_mask(outside, |p| p.fill(rect(x, top, s.right() - x, bottom - top), 0., shade));
                slab("inspector", Rect { max: a.max + vec2(24., 0.), ..a }).presence(1. - expand).show(ctx, |ui| self.side_strip(ui, a, peek));
            } else {
                self.v.side_peek = false
            }
        }
        self.recent_searches(ctx);
        self.library_menu(ctx);
        self.more_menu(ctx, f32::MAX);
        self.leave_mix(ctx)
    }
    /// The color Spotify picked for a cover, or its average, dark enough for white text.
    pub fn cover_color(&self, art: Option<(&ImageSet, Option<u32>)>) -> Color {
        let hex = art.and_then(|(art, color)| color.or_else(|| self.art.color(art))).unwrap_or(0x535353);
        let (hue, sat, value) = Color::hex(hex).to_hsv();
        Color::from_hsv(hue, sat, value.clamp(0.25, 0.62))
    }
    /// Compact sticky title bar that fades in over the page as a profile scrolls.
    pub(crate) fn profile_sticky(&mut self, ctx: &mut Context, main: Rect, shown: f32) {
        if shown < 0.5 {
            return;
        }
        let name = match self.pages.get(&self.route).map(AsRef::as_ref) {
            Some(Page::User(p)) if !p.display_name.is_empty() => p.display_name.clone(),
            Some(Page::User(p)) if !p.username.is_empty() => p.username.clone(),
            Some(Page::User(_)) => tr("Listener").to_string(),
            _ => return,
        };
        let header = profile_edge(main.width());
        let start = header - 10.;
        let end = header + 70.;
        let scroll = self.v.page_scroll;
        let title_t = ((scroll - start) / (end - start)).clamp(0., 1.);
        // The darkening comes in from the first scroll and is already solid by the
        // halfway point to where the name starts to appear.
        let shade_t = (scroll / (start * 0.5).max(1.)).clamp(0., 1.);
        if title_t <= 0.001 && shade_t <= 0.001 {
            return;
        }
        if title_t < 1. || shade_t < 1. {
            ctx.request_repaint();
        }
        let ease = |x: f32| x * x * (3. - 2. * x);
        let shade = ease(shade_t);
        let title_t = ease(title_t);
        let height = 58.;
        let bar = Rect { min: vec2(main.left(), main.top()), max: vec2(main.right(), main.top() + height) };
        let layer = ctx.layer(Id::new("profile-sticky"), Order::Bar);
        {
            // Square corners over the rounded page top, so no gaps show around it.
            ctx.painter(layer, ctx.screen)
                .fill(bar, 0., Color::hex(0x202020).fade(shown * shade));
        }
        if title_t <= 0.001 {
            return;
        }
        let mut ui = Ui::new(ctx, layer, Id::new("profile-sticky-ui"), bar);
        ui.clip = bar;
        ui.opacity = shown * title_t;
        ui.spacing = 0.;
        let title = Rect {
            min: vec2(main.left() + page_margin(), main.top()),
            max: vec2(main.right() - page_margin(), main.top() + height),
        };
        text(&mut ui, title, &name, 21.5, Weight::Bold, WHITE);
    }
    /// The panel under the page, tinted by the page down to where its songs begin.
    pub(crate) fn page_panel(&mut self, ctx: &mut Context, a: Rect, shown: f32) {
        let page = self.pages.get(&self.route).cloned();
        let art = match page.as_deref() {
            Some(Page::List(p)) => Some(&p.art),
            Some(Page::Album(p)) => Some(&p.art),
            Some(Page::Artist(p)) => Some(&p.art),
            Some(Page::Track(t)) => Some(&t.art),
            Some(Page::Show(p, _)) => Some(&p.show.art),
            Some(Page::Episode(e)) => Some(&e.art),
            Some(Page::User(p)) => Some(&p.image),
            _ => None,
        };
        let home = matches!(self.route, Route::Home(_));
        let panel = panel_color();
        let tall = SIDE * 2. + head_cover(page_column(a.width()));
        let (tint, head) = match (art, page.as_deref()) {
            (Some(_), Some(p)) if p.playback().is_some_and(|p| p.1 == LIKED) => (Color::hex(0x5038a0), tall),
            (Some(art), Some(p)) => (self.cover_color(Some((art, p.color()))), tall),
            _ if home => (self.cover_color(self.audio.now_playing.as_ref().map(|t| (&t.art, t.color))).lerp(panel, 0.45), 0.),
            _ => (panel, 0.),
        };
        let mut channel = |n: u8, v: f32| ctx.animate(Id::new(("page-tint", n)), v, Tuning::SMOOTH);
        let tint = Color::rgb(channel(0, tint.r), channel(1, tint.g), channel(2, tint.b));
        let scrolled = self.v.page_scroll;
        // In the background, which is below the page whichever of the two was drawn first.
        let mut p = ctx.background();
        p.fill(a, corner(), panel.fade(shown));
        let inside = p.add_mask(a, corner(), false, Feather::default());
        p.with_mask(inside, |p| {
            let mut shade = |y: f32, h: f32, from: Color, to: Color| {
                let b = sub(a, 0., y - scrolled, a.width(), h);
                if b.intersects(&a) {
                    p.gradient(b, 0., from.fade(shown), to.fade(shown), vec2(0., 1.))
                }
            };
            let half = tint.lerp(BLACK, 0.5);
            if matches!(page.as_deref(), Some(Page::User(_))) && head > 0. {
                // Spotify's profile header is a grey gradient that ends in a sharp edge,
                // with the dark page colour fading in below it.
                let header = profile_edge(a.width());
                shade(0., header, Color::hex(0x565656), Color::hex(0x2b2b2b));
                shade(header, 230., Color::hex(0x202020), panel);
            } else if head > 0. {
                shade(0., head + 1., tint, half);
                shade(head, 233., half, panel)
            } else {
                shade(0., 332., tint, panel)
            }
        })
    }
    fn top_bar(&mut self, ctx: &mut Context, a: Rect, shown: f32) {
        region(ctx, "top-bar", a, |ui| {
            ui.opacity = shown;
            let w = a.width();
            self.history_buttons(ui, sub(a, 12., 16., 72., 32.));
            let field = (w * 0.36).clamp(220., 474.);
            let x = ((w - field - 56.) * 0.5).max(96.);
            let b = sub(a, x, 8., 48., 48.);
            let (r, h) = hit(ui, "Home", b, tr("Home"));
            let on = matches!(self.route, Route::Home(_));
            ui.painter().fill(b.expand(h), button_corner(b.height()), card_color().lerp(WHITE, 0.05 * h));
            ui.painter().icon(b.center(), 24., Icon::Home, if on { text_color() } else { muted_color().lerp(text_color(), h) });
            if r.clicked() {
                self.visit(Route::home())
            }
            ui.in_rect("find", sub(a, x + 56., 8., field, 48.), |ui| {
                let usual = std::mem::replace(&mut ui.ctx.theme.control_height, 48.);
                self.search_box(ui, field, tr("What do you want to play?"));
                ui.ctx.theme.control_height = usual
            });
            let all = [(Icon::Palette, "Themes", Route::Themes), (Icon::Flash, "Song quiz", Route::Quiz), (Icon::Chart, "Stats", Route::Stats), (Icon::Folder, "Local files", Route::Files), (Icon::Clock, "Recents", Route::Recents(0))];
            let mut places: Vec<_> = all.into_iter().filter(|(_, label, _)| self.place_shown(label)).collect();
            // The quiz comes only where it leaves the search field room.
            if w - 44. - places.len() as f32 * 40. - 42. < x + 56. + field + 8. {
                places.retain(|(_, _, r)| *r != Route::Quiz)
            }
            let mut x = w - 44.;
            self.me(ui, sub(a, x, 16., 32., 32.));
            for (i, label, route) in places {
                x -= 40.;
                let on = self.route == route || route == Route::Themes && matches!(self.route, Route::Theme(_));
                if icon(ui, label, sub(a, x, 14., 36., 36.), i, tr(label), on) {
                    self.visit(route)
                }
            }
            self.dj_button(ui, sub(a, x - 42., 14., 36., 36.))
        })
    }
    fn spotify_shelf(&mut self, ui: &mut Ui) {
        self.v.liked_apart = false;
        let a = ui.available();
        let w = a.width() - 32.;
        let shift = self.spotify_download_header(ui, a);
        let b = sub(a, 16., 14. + shift, w, 36.);
        let title = tr("Your Library");
        let name = ui.ctx.measure(title, 16., Weight::Bold).x + 2.;
        let create_w = ui.ctx.measure(tr("Create"), 14., Weight::Bold).x + 45.;
        // The way to the whole page goes first when there is little room, then the word.
        let end = if w >= name + 24. + 4. + 36. + 40. { 40. } else { 0. };
        let words = w - end >= name + 24. + create_w;
        let size = if words { create_w } else { 36. };
        let most = w - end - size;
        let label = tr("Collapse Your Library");
        let (r, h) = hit(ui, "fold", sub(b, 0., 0., (name + 24.).min(most), 36.), label);
        // Under the pointer the name moves aside, and then the icon that folds the library comes in.
        let near = self.over(ui, a) || ui.ctx.shows_focus(r.id);
        let t = ui.ctx.animate_bool(r.id.with("near"), near, Tuning::new(0.3, 1.));
        let ease = |x: f32| x.clamp(0., 1.) * x.clamp(0., 1.) * (3. - 2. * x.clamp(0., 1.));
        let (aside, shown) = (24. * ease(t * 2.), ease(t * 2. - 1.));
        let c = muted_color().lerp(text_color(), h).fade(shown);
        ui.painter().icon(vec2(b.left() - 8. + 16. * shown, b.center().y), 16., Icon::PanelClose, c);
        text(ui, sub(b, aside, 0., most - aside, 36.), title, 16., Weight::Bold, WHITE);
        if r.hovered {
            tooltip(ui.ctx, r.id, r.rect, label)
        }
        if r.clicked() {
            self.fold_library(true)
        }
        let r = self.create_button(ui, sub(b, w - end - size, 0., size, 36.), words);
        if r.hovered && !words {
            tooltip(ui.ctx, r.id, r.rect, tr("Create playlist or folder"))
        }
        if end > 0. {
            let whole = self.route == Route::library();
            let label = if whole { tr("Back") } else { tr("Expand Your Library") };
            let c = sub(b, w - 36., 0., 36., 36.);
            let (r, h) = hit(ui, "whole-library", c, label);
            let t = ui.ctx.animate_bool(r.id.with("on"), whole, Tuning::SNAP);
            ui.painter().fill(c, button_corner(c.height()), card_color().fade(h));
            ui.painter().icon(c.center(), 16., Icon::Widen, muted_color().lerp(text_color(), h.max(t)));
            if r.hovered {
                tooltip(ui.ctx, r.id, r.rect, label)
            }
            if r.clicked() {
                if whole { self.history_back() } else { self.visit(Route::library()) }
            }
        }
        let y = 72. + shift + self.kinds(ui, sub(a, 16., 64. + shift, w, 28.));
        let c = sub(a, 16., y, w, 36.);
        // The magnifier becomes the cross that ends the search, and the field grows out of it to the
        // order of the list, which keeps its sign alone.
        let on = self.v.library_search;
        let t = ui.ctx.animate_bool(ui.make_id("search-open"), on, Tuning::new(0.36, 1.)).clamp(0., 1.);
        let field = sub(c, 34., 2., lerp(30., w - 66., ease(t)), 32.);
        self.library_field(ui, field, w - 66., t);
        if library::search_cross(ui, sub(c, -4., 2., 32., 32.), t, on) {
            self.search_library(ui.ctx, !on)
        }
        // The order and the look of the list are one button, which says both.
        let sort = tr(LibrarySort::ALL[self.extra.library_sort as usize].1);
        let word = (ui.ctx.measure(sort, 14., Weight::Regular).x + 9.).min(w - 68.);
        let size = 28. + if on { 0. } else { word };
        let named = 1. - ease(t * 2.2);
        let s = sub(c, w - size + 4., 2., size, 32.);
        let (r, h) = hit(ui, "sort", s, tr("Sort and view"));
        let k = h.max(ui.ctx.popup_open(Self::sort_id()) as u8 as f32);
        let color = muted_color().lerp(text_color(), k);
        text(ui, sub(c, w - 24. - word, 2., word + 1., 32.), sort, 14., Weight::Regular, color.fade(named));
        ui.painter().icon(vec2(s.right() - 12., s.center().y), 16., self.extra.library_view.icon(), color);
        self.v.library_sort = s;
        if r.clicked() {
            ui.ctx.toggle_popup(Self::sort_id())
        }
        self.items(ui, Rect { min: vec2(a.left(), a.top() + y + 40.), max: a.max }, false)
    }
    fn spotify_rail(&mut self, ui: &mut Ui) {
        self.v.liked_apart = false;
        let a = ui.available();
        let b = sub(a, a.width() * 0.5 - 20., 12., 40., 40.);
        let (r, h) = hit(ui, "unfold", b, tr("Open library"));
        ui.painter().icon(b.center(), 24., Icon::Books, muted_color().fade(1. - h));
        ui.painter().icon(b.center(), 24., Icon::PanelOpen, text_color().fade(h));
        if r.hovered {
            beside(ui, r.id, b, tr("Open library"))
        }
        if r.clicked() {
            self.fold_library(false)
        }
        let c = sub(a, a.width() * 0.5 - 18., 60., 36., 36.);
        let r = self.create_button(ui, c, false);
        if r.hovered {
            beside(ui, r.id, c, tr("Create playlist or folder"))
        }
        let shift = self.spotify_rail_download(ui, Rect { min: a.min + vec2(0., 104.), max: a.max });
        self.items(ui, Rect { min: vec2(a.left(), a.top() + 104. + shift), max: a.max }, true)
    }
    /// The plus that opens the menu for new playlists. It turns into a cross while that is open.
    fn create_button(&mut self, ui: &mut Ui, a: Rect, words: bool) -> Response {
        let (r, h) = hit(ui, "create", a, if words { tr("Create") } else { tr("Create playlist or folder") });
        let open = matches!(self.v.menu, Some(Menu::Create)) && !self.menu_leaves();
        let t = ui.ctx.animate_bool(r.id.with("open"), open, Tuning::SNAP);
        let b = a.shrink(press(ui, &r));
        ui.painter().fill(b, button_corner(b.height()), card_color().lerp(WHITE, 0.06 * h.max(t)));
        let mid = if words { vec2(b.left() + 19., b.center().y) } else { b.center() };
        let color = if words { text_color() } else { muted_color().lerp(text_color(), h.max(t)) };
        let (sin, cos) = (t * std::f32::consts::FRAC_PI_4).sin_cos();
        for arm in [vec2(cos, sin) * 6.2, vec2(-sin, cos) * 6.2] {
            ui.painter().line(mid - arm, mid + arm, 1.6, color)
        }
        if words {
            text(ui, sub(b, 31., 0., b.width() - 34., b.height()), tr("Create"), 14., Weight::Bold, WHITE)
        }
        if r.clicked() {
            self.popup(ui.ctx, Menu::Create)
        }
        r
    }
    pub(crate) fn lyrics_page(&mut self, ctx: &mut Context, a: Rect, song: &Track, shown: f32) {
        let color = self.cover_color(Some((&song.art, song.color)));
        region(ctx, "lyrics-page", a, |ui| {
            ui.opacity = shown;
            ui.painter().fill(a, corner(), color);
            let pad = if a.width() < 700. { 24. } else { 64. };
            self.verse(ui, a.shrink2(vec2(pad, 16.)), song, self.audio.position_ms, true);
            if icon(ui, "full-lyrics", sub(a, a.width() - 88., 12., 36., 36.), Icon::ArrowsOut, tr("Full screen"), false) {
                self.full_screen()
            }
            if icon(ui, "close-lyrics", sub(a, a.width() - 48., 12., 36., 36.), Icon::Close, tr("Close panel"), false) {
                self.v.pane = Pane::None
            }
        })
    }
    fn spotify_bar(&mut self, ui: &mut Ui, a: Rect) {
        let w = a.width();
        let speaking = self.audio.now_playing.as_ref().is_some_and(|t| t.narration.is_some());
        if speaking {
            self.v.seek = None;
        }
        let side = w * 0.3;
        let art = sub(a, 12., 12., 56., 56.);
        self.now_cover(ui, art);
        let r = hit(ui, "expand", art, tr("Expand player")).0;
        if r.clicked() {
            self.expand_player()
        } else if r.secondary_clicked {
            self.song_menu(ui.ctx)
        }
        let song = self.audio.now_playing.clone();
        let tempo = song.as_ref().filter(|t| t.narration.is_none() && t.uri.starts_with("spotify:track:")).and_then(|t| {
            if let Some(tempo) = self.tempo(&t.uri).cloned() {
                return Some(tempo);
            }
            let audio = self.audio.clone();
            let ahead = audio.upcoming.iter().map(|i| i.track.uri.as_str());
            self.want_tempos(&t.uri, audio.upcoming.len(), ahead.chain([t.uri.as_str()]));
            None
        });
        self.track_line_tempo(ui, sub(a, 80., 20., side - 88., 48.), 14., tempo.as_ref());
        let mid = (w * 0.4).min(722.);
        self.transport(ui, vec2(a.center().x, a.top() + 27.), 0.78);
        if !speaking {
            self.progress(ui, sub(a, (w - mid) * 0.5, 45., mid, 32.));
        }
        // What the other tools leave next to the timeline. The slider gets shorter before it goes.
        let room = (w - 214. - (w + mid) * 0.5 - 8.).min(134.);
        let loud = room >= 90.;
        let mut x = w - 44.;
        self.more_button(ui, sub(a, x, 23., 34., 34.), loud);
        x -= 34.;
        if icon(ui, "full-screen", sub(a, x, 23., 34., 34.), Icon::ArrowsOut, tr("Full screen"), false) {
            self.full_screen()
        }
        x -= 34.;
        self.mini_button(ui, sub(a, x, 23., 34., 34.));
        if loud {
            x -= room;
            self.volume(ui, sub(a, x, 23., room - 6., 34.))
        }
        for (i, label, pane) in [(Icon::Connect, "Devices", Pane::Connect), (Icon::MusicQueue, "Queue", Pane::Queue), (Icon::Lyrics, "Lyrics", Pane::Lyrics)] {
            x -= 34.;
            if icon(ui, label, sub(a, x, 23., 34., 34.), i, tr(label), self.v.pane == pane) {
                self.flip(pane)
            }
        }
    }
    // ----- page heads -----

    /// Cover, kind and name of a page, the name as large as it fits. Returns the `below` points
    /// under the name.
    pub fn poster(&mut self, ui: &mut Ui, (art, round, fallback): (&ImageSet, bool, Icon), kind: &str, title: &str, badge: Option<Badge>, below: f32) -> Rect {
        let z = head_cover(ui.available_width());
        let a = row(ui, z);
        self.hero_cover(ui, sub(a, 0., 0., z, z), art, round, fallback);
        let b = Rect { min: vec2(a.left() + z + 24., a.top()), max: a.max };
        let w = b.width();
        // As large as fits next to the cover, on two lines once one would make it small.
        let room = z - below - 9.;
        let tall = |size: f32, lines: usize| size * 1.2 * lines as f32 <= room;
        let sizes = [(86., 1), (65., 1), (43., 1), (43., 2), (29., 1), (29., 2), (22., 1)];
        let fits = |&(size, lines): &(f32, usize)| {
            let least = ui.ctx.measure(title, size, Weight::Black).x / if lines == 2 { 1.8 } else { 1. };
            least <= w && tall(size, lines)
        };
        let (size, lines) = sizes.into_iter().find(fits).unwrap_or((22., if tall(22., 2) { 2 } else { 1 }));
        let l = clamp(ui, title, size, Weight::Black, w, lines);
        let y = a.bottom() - below - l.size.y;
        mark_heading(ui, rect(b.left(), y, w, l.size.y), title);
        ui.painter().text(vec2(b.left(), y.round()), &l, text_color());
        let mut x = 0.;
        if let Some(badge) = badge {
            badge(ui, vec2(b.left() + 11., y - 2.), 22.);
            x = 29.
        }
        text(ui, rect(b.left() + x, y - 13., w - x, 22.), kind, 12.5, Weight::Medium, WHITE);
        rect(b.left(), a.bottom() - below, w, below)
    }
    pub fn spotify_head(&mut self, ui: &mut Ui, h: &Head, order: Option<&[usize]>) {
        let uri = h.rows.uri;
        let kind = match uri.split(':').nth(1) {
            Some("album") => tr("Album"),
            Some("artist") => tr("Artist"),
            Some("show") => tr("Podcast"),
            Some("track") => tr("Song"),
            _ => tr("Playlist"),
        };
        let w = ui.available_width() - head_cover(ui.available_width()) - 24.;
        let about = (!h.text.is_empty() && kind == tr("Playlist")).then(|| clamp(ui, &h.text, 12.5, Weight::Regular, w, 2));
        let tall = about.as_ref().map_or(0., |l| l.size.y + 6.);
        let icon = if h.liked { Icon::Heart } else { Icon::Music };
        let b = self.poster(ui, (h.art, h.round, icon), kind, h.title, h.verified.then_some(verified_badge as Badge), 32. + tall);
        if let Some(l) = about {
            ui.painter().text(b.min + vec2(0., 4.), &l, muted_color())
        }
        let line = sub(b, 0., b.height() - 26., w, 24.);
        let mut x = 0.;
        let mixed = h.rows.own.filter(|_| self.mixes(uri));
        if mixed.is_some() && w > 210. {
            if let Some(Page::Profile(user)) = self.pages.get(&Route::Profile).cloned().as_deref() {
                let name = if user.display_name.is_empty() { tr("You") } else { &user.display_name };
                self.cover(ui, sub(line, 0., 0., 24., 24.), &user.avatar, true, Icon::User);
                let by = tr("Mixed by");
                let intro = ui.ctx.measure(by, 12.5, Weight::Regular).x + 5.;
                text(ui, sub(line, 28., 0., intro, 24.), by, 12.5, Weight::Regular, MUTED);
                let left = 28. + intro;
                let width = ui.ctx.measure(name, 12.5, Weight::Bold).x.min((w - left) * 0.6);
                if link_text_ex(ui, "mixer", sub(line, left, 0., width + 1., 24.), name, 12.5, Weight::Bold, WHITE).0 {
                    self.go(Route::User(format!("spotify:user:{}", user.username)));
                }
                x = left + width;
            }
        } else if !h.artists.is_empty() {
            let names: Vec<_> = h.artists.iter().map(|a| a.name.as_str()).collect();
            x = ui.ctx.measure(&names.join(", "), 12.5, Weight::Bold).x.min(w * 0.6);
            let t = Track { artists: h.artists.to_vec(), ..Default::default() };
            self.artist_line_in(ui, ui.make_id("by"), sub(line, 0., 0., x + 2., 24.), &t, 12.5, Weight::Bold, WHITE);
        } else if !h.owner.is_empty() {
            x = ui.ctx.measure(h.owner, 12.5, Weight::Bold).x.min(w * 0.6);
            if link_text_ex(ui, "owner", sub(line, 0., 0., x + 1., 24.), h.owner, 12.5, Weight::Bold, WHITE).0 {
                self.go(Route::User(format!("spotify:user:{}", h.owner_id)))
            }
        }
        let more = if x > 0. && !h.facts.is_empty() { " • " } else { "" };
        let facts = if let Some(list) = mixed {
            let secs = list.total_ms.saturating_add(500) / 1000;
            if (1..3600).contains(&secs) {
                let duration = tf("{m} min {s} sec", &[("m", &(secs / 60).to_string()), ("s", &(secs % 60).to_string())]);
                format!("{}, {duration}", h.facts[0])
            } else {
                h.facts.join(", ")
            }
        } else {
            h.facts.join(" • ")
        };
        text(ui, sub(line, x, 0., w - x, 24.), &format!("{more}{facts}"), 12.5, Weight::Regular, WHITE);
        ui.space(SIDE * 2.);
        let a = row(ui, 56.);
        let end = self.actions(ui, a, h, order);
        self.v.head_actions = Rect { min: a.min + vec2(end + 8., 0.), max: a.max };
        ui.space(12.)
    }
}
