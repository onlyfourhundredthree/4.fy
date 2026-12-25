//! The line above the page in the glass version: back and forward, Home next to the search, and
//! the listener.

use super::*;
use rust_glass::{
    context::Order,
    geometry::{lerp, smoothstep},
    widgets::press::PressEffect,
};

/// Between the parts of the line, and between Home and the search, which belong together.
const APART: f32 = 10.;
const CLOSE: f32 = 8.;

/// The light on the half that is pointed at. It flows from one half to the other.
#[derive(Clone, Copy, Default)]
struct Light {
    left: Spring,
    right: Spring,
    shown: Spring,
}

/// Where the parts are: the arrows, Home, the field and the picture.
fn parts(a: Rect) -> [Rect; 4] {
    let h = a.height();
    // Next to a side panel in a small window the search needs the room more than they do.
    let (pair, gap) = if a.width() < 430. { (68., 6.) } else { (2. * h, APART) };
    let back = sub(a, 0., 0., pair, h);
    let me = sub(a, a.width() - h, 0., h, h);
    let (from, to) = (back.right() + gap, me.left() - gap);
    let field = (to - from - h - CLOSE).clamp(40., 520.);
    let whole = h + CLOSE + field;
    let x = (a.center().x - whole * 0.5).clamp(from, (to - whole).max(from)).round();
    [back, rect(x, a.top(), h, h), rect(x + h + CLOSE, a.top(), field, h), me]
}

/// A layer above the page for something that brings its own glass.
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
        self.v.floating[1..4].copy_from_slice(&[back, home.union(field), me]);
        afloat(ctx, "history", back, shown, |ui| self.history_pair(ui, back));
        afloat(ctx, "home", home, shown, |ui| self.home_button(ui, home));
        Panel::new("search", field).presence(shown).corner(button_corner(field.height())).padding(4.).show(ctx, |ui| {
            let opacity = ui.opacity;
            ui.opacity = opacity * lang_alpha;
            let w = field.width();
            let hint = if w < 380. { tr("Search or paste a link") } else { tr("Search songs, artists, podcasts or paste a link") };
            self.search_box(ui, w - 8., hint);
            ui.opacity = opacity;
        });
        region(ctx, "me", me, |ui| {
            ui.opacity = shown;
            self.me(ui, me.shrink(3.))
        })
    }
    /// Back and forward: one piece of glass with a line down its middle. It swells on the side that
    /// is pressed.
    fn history_pair(&mut self, ui: &mut Ui, a: Rect) {
        let mid = a.center().x;
        let (mut bar, mut press, mut glow, mut bend) = (a, 0f32, None, 0.);
        let (mut lit, mut clicked) = (None, None);
        let mut arrows = [(Vec2::ZERO, 1., 0., 0.); 2];
        for (i, (label, on)) in [("Back", !self.v.past.is_empty()), ("Forward", !self.v.forward.is_empty())].into_iter().enumerate() {
            let half = if i == 0 { Rect { max: vec2(mid, a.bottom()), ..a } } else { Rect { min: vec2(mid, a.top()), ..a } };
            let ready = ui.ctx.animate_bool(ui.make_id((label, "ready")), on, Tuning::SNAP).clamp(0., 1.);
            // The round end makes the middle of a half seem to be further out than it is.
            let away = if i == 0 { -1. } else { 1. };
            let rest = half.center() - vec2(1.5 * away, 0.);
            if !on {
                arrows[i] = (rest, 1., ready, 0.);
                continue;
            }
            let (r, h) = hit(ui, label, half, tr(label));
            let gel = PressEffect::update(ui.ctx, &r, 1.);
            if gel.amount.abs() > 0.001 || r.held {
                bar = bar.union(gel.rect);
                bend += gel.bend
            }
            press = press.max(gel.amount);
            glow = glow.or(gel.glow);
            if r.held || r.hovered || ui.ctx.shows_focus(r.id) {
                lit = Some((i, r.held))
            }
            if r.hovered {
                tooltip(ui.ctx, r.id, half, tr(label))
            }
            if r.clicked() {
                clicked = Some(i)
            }
            let moved = gel.rect.center() - half.center();
            // It leans to where it leads.
            arrows[i] = (rest + moved + vec2(3.5 * gel.amount * away, 0.), gel.scale, ready, h)
        }
        let id = ui.make_id("light");
        let mut light: Light = ui.ctx.get(id);
        let dt = ui.ctx.dt;
        if let Some((i, _)) = lit {
            // Beyond the round end, so that only the edge in the middle is ever seen.
            let over = a.height();
            let (left, right) = if i == 0 { (a.left() - over, mid) } else { (mid, a.right() + over) };
            if light.shown.value < 0.02 || ui.ctx.theme.reduce_motion {
                (light.left, light.right) = (Spring::new(left), Spring::new(right))
            }
            // The edge in front hurries and the one behind follows, which stretches it on its way.
            let (front, behind) = (Tuning::new(0.24, 0.9), Tuning::new(0.4, 0.86));
            let to_right = right > light.right.value;
            let moving = light.right.step(right, if to_right { front } else { behind }, dt) | light.left.step(left, if to_right { behind } else { front }, dt);
            if moving {
                ui.ctx.request_repaint()
            }
        }
        let strength = lit.map_or(0., |(_, held)| if held { 1. } else { 0.62 });
        if light.shown.step(strength, Tuning::SNAP, dt) {
            ui.ctx.request_repaint()
        }
        ui.ctx.set(id, light);

        let mut glass = Glass::new(bar, button_corner(bar.height()), ui.ctx.theme.thick).presence(ui.opacity);
        ui.ctx.prepare_glass(ui.make_id("glass"), &mut glass, false);
        glass.brightness = 0.02 * press;
        glass.light_bend = bend;
        glass.glow = glow;
        let mut p = ui.painter();
        p.glass(&glass);
        let shown = light.shown.value.clamp(0., 1.);
        if shown > 0.003 {
            let (left, right) = (light.left.value, light.right.value);
            // Straight where it rests against the line, and round like a drop on the way.
            let rest = (right - mid).abs().min((left - mid).abs());
            let round = smoothstep(0., 9., rest) * bar.height() * 0.5;
            let inside = p.add_mask(bar.shrink(1.), button_corner(bar.height()), false, Default::default());
            let drop = Rect { min: vec2(left, bar.top()), max: vec2(right.max(left + 1.), bar.bottom()) };
            p.with_mask(inside, |p| p.gradient(drop, Corner::Circular(round), Color::white(0.21 * shown), Color::white(0.13 * shown), vec2(0., 1.)))
        }
        // The line fades to its ends, like a groove in the glass.
        let (tall, color) = (bar.height() * 0.3, Color::white(0.2));
        let line = |y: f32| rect(mid - 0.5, y, 1., tall);
        p.gradient(line(a.center().y - tall), 0., color.fade(0.), color, vec2(0., 1.));
        p.gradient(line(a.center().y), 0., color, color.fade(0.), vec2(0., 1.));
        for (i, (at, scale, ready, h)) in arrows.into_iter().enumerate() {
            let color = Color::white(0.24).lerp(muted_color().lerp(text_color(), 0.35 + 0.65 * h), ready);
            p.icon(at, 19. * scale, if i == 0 { Icon::ChevronLeft } else { Icon::ChevronRight }, color)
        }
        drop(p);
        match clicked {
            Some(0) => self.history_back(),
            Some(_) => self.history_forward(),
            None => (),
        }
    }
    fn home_button(&mut self, ui: &mut Ui, a: Rect) {
        let (r, h) = hit(ui, "Home", a, tr("Home"));
        let gel = PressEffect::update(ui.ctx, &r, 1.);
        let on = matches!(self.route, Route::Home(_));
        let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
        let mut glass = Glass::new(gel.rect, button_corner(gel.rect.height()), ui.ctx.theme.thick).presence(ui.opacity);
        ui.ctx.prepare_glass(r.id, &mut glass, false);
        gel.apply(&mut glass);
        let mut p = ui.painter();
        p.glass(&glass);
        p.fill(gel.rect.shrink(1.), button_corner(gel.rect.height()), Color::white(0.1 * h * (1. - t)).lerp(accent_color().fade(0.2), t));
        let color = muted_color().lerp(text_color(), h).lerp(accent_color(), t);
        p.icon(gel.rect.center(), lerp(20., 21., t) * gel.scale, Icon::Home, color);
        drop(p);
        if r.hovered {
            tooltip(ui.ctx, r.id, a, tr("Home"))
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
