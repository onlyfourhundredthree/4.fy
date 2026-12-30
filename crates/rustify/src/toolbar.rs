//! The line above the page in the glass version: back and forward, Home next to the search, and
//! the listener. Only the search is on glass, the rest are plain icons.

use super::*;
use rust_glass::{context::Order, widgets::press::PressEffect};

/// Between the parts of the line, and between Home and the search, which belong together.
const APART: f32 = 10.;
const CLOSE: f32 = 6.;
/// Room of one arrow, and height of the search.
const ARROW: f32 = 36.;
const FIELD: f32 = 40.;

/// Where the parts are: the arrows, Home, the field and the picture.
fn parts(a: Rect) -> [Rect; 4] {
    let h = a.height();
    // Next to a side panel in a small window the search needs the room more than they do.
    let gap = if a.width() < 430. { 4. } else { APART };
    let back = sub(a, 0., 0., 2. * ARROW, h);
    let me = sub(a, a.width() - h, 0., h, h);
    let (from, to) = (back.right() + gap, me.left() - gap);
    let field = (to - from - h - CLOSE).clamp(40., 520.);
    let whole = h + CLOSE + field;
    let x = (a.center().x - whole * 0.5).clamp(from, (to - whole).max(from)).round();
    [back, rect(x, a.top(), h, h), rect(x + h + CLOSE, a.top() + (h - FIELD) * 0.5, field, FIELD), me]
}

/// A layer above the page for something without a panel of its own.
fn afloat<R>(ctx: &mut Context, id: &str, a: Rect, shown: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let id = Id::new(id);
    let layer = ctx.layer(id, Order::Bar);
    ctx.interact(id.with("block"), a, Rect::EVERYTHING, layer, Sense::Hover);
    let mut ui = Ui::new(ctx, layer, id, a);
    ui.opacity = shown;
    f(&mut ui)
}

impl Desk {
    pub fn toolbar(&mut self, ctx: &mut Context, a: Rect, shown: f32, lang_alpha: f32) {
        let ppp = ctx.pixels_per_point;
        let [back, home, field, me] = parts(a).map(|r| r.snap(ppp));
        // The strokes of the first arrow stand where the page below begins, not its button.
        let back = back.translate(vec2(-8., 0.));
        self.v.floating[1..4].copy_from_slice(&[back, home.union(field), me]);
        afloat(ctx, "history", back, shown, |ui| self.history_pair(ui, back));
        afloat(ctx, "home", home, shown, |ui| self.home_button(ui, home));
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
    /// Back and forward. One that leads nowhere stays in its place, pale.
    fn history_pair(&mut self, ui: &mut Ui, a: Rect) {
        let mut clicked = None;
        for (n, (label, glyph, on)) in [("Back", Icon::ChevronLeft, !self.v.past.is_empty()), ("Forward", Icon::ChevronRight, !self.v.forward.is_empty())].into_iter().enumerate() {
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
    fn home_button(&mut self, ui: &mut Ui, a: Rect) {
        let b = a.shrink(2.);
        let (r, h) = hit(ui, "Home", b, tr("Home"));
        let gel = PressEffect::update(ui.ctx, &r, 1.);
        let on = matches!(self.route, Route::Home(_));
        let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
        let mut p = ui.painter();
        p.fill(gel.rect, Corner::Capsule, Color::white(0.1 * h));
        p.icon(gel.rect.center(), 22. * gel.scale, Icon::Home, muted_color().lerp(text_color(), h.max(t)));
        drop(p);
        if r.hovered {
            tooltip(ui.ctx, r.id, b, tr("Home"))
        }
        if r.clicked() {
            self.visit(Route::home())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_never_touch_and_the_search_keeps_its_room() {
        for w in 286..1700 {
            let a = rect(20., 10., w as f32, 44.);
            let [back, home, field, me] = parts(a);
            assert!(back.right() < home.left() && home.right() < field.left() && field.right() < me.left(), "{w}");
            assert!(back.left() == a.left() && me.right() == a.right());
            assert!(field.width() >= 100. && field.width() <= 520., "{w}: {field:?}");
            if w > 1000 {
                assert!((home.left() + field.right() - 2. * a.center().x).abs() <= 1.01, "in the middle together");
            }
        }
    }
}
