//! The line on top of the window in the glass version, between the name and the window controls: back
//! and forward, Home next to the search, the places and the listener. Only the search is on glass, the
//! rest are plain icons.

use super::*;
use rust_glass::{context::Order, widgets::press::PressEffect};

/// Between the parts of the line.
const APART: f32 = 10.;
/// Room of one arrow and of one place.
const ARROW: f32 = 36.;
const PLACE: f32 = 40.;
/// The search is at least this wide before all places get a button of their own.
const SEARCH: f32 = 200.;
/// Below this width only the arrow back is left.
const NARROW: f32 = 320.;

/// What the versions have different in that line.
pub struct Sizes {
    /// Between Home and the search, which belong together.
    pub close: f32,
    /// Height of the search, and how wide it gets.
    pub field: (f32, f32),
    /// Room left of the places for something that is none.
    pub beside: f32,
}
const GLASS: Sizes = Sizes { close: 6., field: (40., 520.), beside: 0. };

/// Where the parts are in the line `a`: the arrows, Home, the field, the places and the picture. Home
/// and the field stand around `mid` where there is room for it. Of `places` as many as the number says
/// have a button, and the others share one more.
pub fn parts(a: Rect, mid: f32, places: usize, k: &Sizes) -> ([Rect; 5], usize) {
    let (w, h) = (a.width(), a.height());
    // In a small window the search needs the room more than they do.
    let gap = if w < 430. { 4. } else { APART };
    let back = sub(a, 0., 0., if w < NARROW { ARROW } else { 2. * ARROW }, h);
    let me = sub(a, w - h, 0., h, h);
    let free = me.left() - back.right() - 2. * gap - h - k.close - k.beside;
    let fit = ((free - SEARCH) / PLACE).max(0.) as usize;
    let (own, all) = if places <= fit { (places, places) } else { (fit.saturating_sub(1), fit.max(1)) };
    let above = rect(me.left() - all as f32 * PLACE, a.top(), all as f32 * PLACE, h);
    let (from, to) = (back.right() + gap, above.left() - k.beside - gap);
    let (high, most) = k.field;
    let field = (to - from - h - k.close).clamp(40., most);
    let whole = h + k.close + field;
    let x = (mid - whole * 0.5).clamp(from, (to - whole).max(from)).round();
    ([back, rect(x, a.top(), h, h), rect(x + h + k.close, a.top() + (h - high) * 0.5, field, high), above, me], own)
}
/// The place with this number of those above the page.
pub fn slot(above: Rect, n: usize) -> Rect {
    Rect::from_center_size(sub(above, n as f32 * PLACE, 0., PLACE, above.height()).center(), Vec2::splat(ARROW))
}

/// A layer above the page for something without a panel of its own.
pub fn afloat<R>(ctx: &mut Context, id: &str, a: Rect, shown: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let id = Id::new(id);
    let layer = ctx.layer(id, Order::Bar);
    ctx.interact(id.with("block"), a, Rect::EVERYTHING, layer, Sense::Hover);
    let mut ui = Ui::new(ctx, layer, id, a);
    ui.opacity = shown;
    f(&mut ui)
}

/// An icon without a surface, for Home and the places. The open one is white.
pub fn plain_icon(ui: &mut Ui, label: &'static str, a: Rect, glyph: Icon, on: bool) -> bool {
    let (r, h) = hit(ui, label, a, tr(label));
    let gel = PressEffect::update(ui.ctx, &r, 1.);
    let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
    let mut p = ui.painter();
    p.fill(gel.rect, Corner::Capsule, Color::white(0.1 * h));
    p.icon(gel.rect.center(), 21. * gel.scale, glyph, muted_color().lerp(text_color(), h.max(t)));
    drop(p);
    if r.hovered && !phone::on() {
        tooltip(ui.ctx, r.id, a, tr(label))
    }
    r.clicked()
}

impl Desk {
    /// The places above the page, from the left. Those taken out of there are left out.
    pub fn places_above(&self) -> Vec<(Icon, &'static str, Route)> {
        let all = library::places();
        ["Recents", "Local files", "Stats", "Song quiz", "Themes"].iter().filter(|p| self.place_shown(p)).filter_map(|p| all.iter().find(|(_, label, _)| label == p).cloned()).collect()
    }
    pub fn place_open(&self, route: &Route) -> bool {
        sidebar_index(&self.route) == sidebar_index(route)
    }
    pub fn more_places_id() -> Id {
        Id::new("more-places")
    }
    pub fn toolbar(&mut self, ctx: &mut Context, a: Rect, shown: f32, lang_alpha: f32) {
        let ppp = ctx.pixels_per_point;
        let places = self.places_above();
        let (all, own) = parts(a, ctx.screen.center().x, places.len(), &GLASS);
        let [back, home, field, above, me] = all.map(|r| r.snap(ppp));
        self.v.floating[1..4].copy_from_slice(&[back, home.union(field), above.union(me)]);
        afloat(ctx, "history", back, shown, |ui| self.history_pair(ui, back));
        afloat(ctx, "home", home, shown, |ui| {
            if plain_icon(ui, "Home", home.shrink(2.), Icon::Home, matches!(self.route, Route::Home(_))) {
                self.visit(Route::home())
            }
        });
        afloat(ctx, "places", above, shown, |ui| {
            let rest = places.len() > own;
            for (n, (glyph, label, route)) in places.into_iter().take(own).enumerate() {
                if plain_icon(ui, label, slot(above, n), glyph, self.place_open(&route)) {
                    self.visit(route)
                }
            }
            if rest {
                let b = slot(above, own);
                self.v.more_places = Some((b, own));
                if plain_icon(ui, "More pages", b, Icon::Ellipsis, ui.ctx.popup_open(Self::more_places_id())) {
                    ui.ctx.toggle_popup(Self::more_places_id())
                }
            }
        });
        Panel::new("search", field).presence(shown).corner(button_corner(field.height())).padding(0.).show(ctx, |ui| {
            let opacity = ui.opacity;
            ui.opacity = opacity * lang_alpha;
            let w = field.width();
            let hint = if w < 380. { tr("Search or paste a link") } else { tr("Search songs, artists, podcasts or paste a link") };
            let usual = std::mem::replace(&mut ui.ctx.theme.control_height, field.height());
            self.search_box(ui, w, hint);
            ui.ctx.theme.control_height = usual;
            ui.opacity = opacity;
        });
        region(ctx, "me", me, |ui| {
            ui.opacity = shown;
            self.me(ui, me.shrink(4.))
        })
    }
    /// The places that the line above the page has no room for.
    pub fn places_menu(&mut self, ctx: &mut Context) {
        let id = Self::more_places_id();
        let Some((anchor, own)) = self.v.more_places.take() else {
            if ctx.popup_open(id) {
                ctx.set_popup(id, false)
            }
            return;
        };
        let mut to = None;
        rust_glass::widgets::popup::popup(ctx, id, anchor, 208., |ui| {
            let all = if css::island() { self.island_places() } else { self.places_above() };
            for (glyph, label, route) in all.into_iter().skip(own) {
                if ui.add(MenuItem::new(tr(label)).icon(glyph).checked(self.place_open(&route))).clicked() {
                    to = Some(route)
                }
            }
        });
        if let Some(route) = to {
            ctx.set_popup(id, false);
            self.visit(route)
        }
    }
    /// Back and forward. One that leads nowhere stays in its place, pale.
    pub fn history_pair(&mut self, ui: &mut Ui, a: Rect) {
        let mut clicked = None;
        for (n, (label, glyph, on)) in [("Back", Icon::ChevronLeft, !self.v.past.is_empty()), ("Forward", Icon::ChevronRight, !self.v.forward.is_empty())].into_iter().take((a.width() / ARROW).round() as usize).enumerate() {
            let b = Rect::from_center_size(sub(a, n as f32 * ARROW, 0., ARROW, a.height()).center(), Vec2::splat(ARROW));
            let ready = ui.ctx.animate_bool(ui.make_id((label, "ready")), on, Tuning::SNAP).clamp(0., 1.);
            let pale = Color::white(0.24);
            if !on {
                ui.painter().icon(b.center(), 21., glyph, pale.lerp(text_color(), ready));
                continue;
            }
            let (r, h) = hit(ui, label, b, tr(label));
            let gel = PressEffect::update(ui.ctx, &r, 1.);
            // It leans to where it leads.
            let lean = vec2(3. * gel.amount * if n == 0 { -1. } else { 1. }, 0.);
            let mut p = ui.painter();
            p.fill(gel.rect, Corner::Capsule, Color::white(0.1 * h));
            p.icon(gel.rect.center() + lean, 21. * gel.scale, glyph, pale.lerp(text_color(), ready));
            drop(p);
            if r.hovered {
                tooltip(ui.ctx, r.id, b, tr(label))
            }
            if r.clicked() {
                clicked = Some(n)
            }
        }
        match clicked {
            Some(0) => self.history_back(),
            Some(_) => self.history_forward(),
            None => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_never_touch_and_the_search_keeps_its_room() {
        let flat = Sizes { close: 8., field: (48., 474.), beside: 42. };
        for (w, places) in (286..1700).flat_map(|w| (0..6).map(move |n| (w, n))) {
            for (k, high) in [(&GLASS, 44.), (&flat, 48.)] {
                if k.beside > 0. && w < 430 {
                    continue;
                }
                // The name on the left and the controls on the right are not equally wide.
                let (a, mid) = (rect(100., 4., w as f32, high), (w as f32 + 210.) * 0.5);
                let ([back, home, field, above, me], own) = parts(a, mid, places, k);
                assert!(back.right() < home.left() && home.right() < field.left() && field.right() < above.left() - k.beside && above.right() == me.left(), "{w} {places}");
                assert!(back.left() == a.left() && me.right() == a.right());
                assert!(field.width() >= 100. && field.width() <= k.field.1, "{w} {places}: {field:?}");
                // All have a button, or those left over share one.
                let buttons = own + usize::from(own < places);
                assert!(own <= places && above.width() == buttons as f32 * PLACE, "{w} {places}: {own}");
                assert!(own == 0 || field.width() >= SEARCH, "{w} {places}: {field:?}");
                // The smallest window is 760 wide, of which the mark and the controls take their part.
                if w >= 598 {
                    assert!(own + if k.beside > 0. { 2 } else { 0 } >= places, "the smallest window has room for {own} of {places}")
                }
                if w > 1180 {
                    assert!((home.left() + field.right() - 2. * mid).abs() <= 1.01, "in the middle of the window together");
                }
            }
        }
    }
}
