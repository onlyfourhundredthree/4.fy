//! The panel the DJ button opens: glass that flows out of the button, or a plain card in the
//! Spotify version.

use super::thread::{Paint, LINE};
use super::*;
use rust_glass::widgets::scroll::{scroll_offset, scroll_to, ScrollArea};

const PAD: f32 = 16.;
const HEAD: f32 = 56.;
const IDEAS: f32 = 34.;
const FIELD: f32 = 44.;
/// The ideas, the field and the space around them.
const TAIL: f32 = 12. + IDEAS + 12. + FIELD + PAD;
/// Height of the greeting, which is there until something is said.
const HELLO: f32 = 148.;
/// Size of the DJ mark in the greeting and at the top.
const MARK: (f32, f32) = (76., 30.);

/// The glass on its way from the button `home` to the panel `target`. It reaches out to its far
/// edge first and lets go of the button last.
fn liquid_panel(home: Rect, target: Rect, above: bool, t: f32) -> (Rect, f32) {
    let spread = smoothstep(0.10, 0.96, t);
    let reach = smoothstep(0., 0.94, t);
    let lift = smoothstep(0.28, 1., t);
    let release = smoothstep(0.78, 1., t);
    let mut body = home.lerp(&target, spread);
    body.min.y = lerp(home.top(), target.top(), if above { reach } else { lift });
    body.max.y = lerp(home.bottom(), target.bottom(), if above { lift } else { reach });
    let diameter = home.width().min(home.height());
    let cap = body.width().min(body.height()) * 0.5;
    let inset = (home.center().x - body.left()).min(body.right() - home.center().x);
    let radius = lerp(inset.max(diameter * 0.5).min(42.), 30., release).min(cap);
    (body, radius)
}

impl Desk {
    /// Whether the DJ mark moves, its time, and how loud DJ speaks.
    fn dj_motion(&self, ctx: &mut Context, id: Id, on: bool) -> (f32, f32) {
        let on = on && !self.extra.reduce;
        let level = if on { self.audio.dj_level } else { 0. };
        let level = ctx.animate(id.with("voice"), level, Tuning::new(0.095, 1.));
        // At rest it would move by less than a pixel, and keep an idle window drawing for that.
        if on {
            ctx.request_repaint_after(Duration::from_millis(if self.extra.eco { 66 } else { 33 }))
        }
        (if on { ctx.time as f32 } else { 0. }, level)
    }
    fn dj_speaks(&self) -> bool {
        self.audio.now_playing.as_ref().is_some_and(|t| t.narration.is_some())
    }
    /// The DJ button. It belongs to the bar it is in, so what opens above that bar covers it too.
    pub fn dj_button(&mut self, ui: &mut Ui, a: Rect) {
        if self.dj_access != Some(true) {
            return;
        }
        let home = a.shrink(2.);
        self.dj.anchor = home;
        let (r, h) = hit(ui, "dj", home, tr("Spotify DJ"));
        let gel = PressEffect::update(ui.ctx, &r, 1.);
        let lit = ui.ctx.animate_bool(r.id.with("lit"), self.dj.open || self.dj_speaks(), Tuning::SMOOTH).clamp(0., 1.);
        let mid = gel.rect.center();
        if css::spotify() {
            let (time, level) = self.dj_motion(ui.ctx, r.id, lit.max(h) > 0.01);
            let size = gel.rect.width() - 2. + 1.5 * h;
            if lit > 0.01 {
                ui.painter().stroke(Rect::from_center_size(mid, Vec2::splat(size + 5.)), Corner::Capsule, 1.6, MINT.fade(0.85 * lit))
            }
            mark::logo(ui, mid, size, time, level);
        } else {
            // A plain ring among the other icons. It takes the color of the song while the DJ speaks.
            let color = muted_color().lerp(text_color(), h).lerp(accent_color(), lit);
            let mut p = ui.painter();
            p.fill(gel.rect, Corner::Capsule, Color::white(0.115 * h + 0.065 * lit));
            p.stroke(Rect::from_center_size(mid, Vec2::splat(16. * gel.scale)), Corner::Capsule, 2.6, color)
        }
        touch_light(&mut ui.painter(), &gel, Corner::Capsule, 0.25);
        if r.hovered && !self.dj.open {
            tooltip(ui.ctx, r.id, home, tr("Spotify DJ"))
        }
        if r.clicked() {
            if self.dj.open {
                self.dj_escape(ui.ctx)
            } else {
                ui.ctx.set_focus(None);
                self.open_dj()
            }
        }
    }
    pub fn dj_panel(&mut self, ctx: &mut Context) {
        if self.dj_access != Some(true) {
            return;
        }
        let id = Id::new("dj-chat");
        let split = id.with("split");
        let fresh = ctx.get::<Spring>(split).value <= 0.001;
        if fresh {
            if !self.dj.open {
                return;
            }
            // A spring that is new jumps to where it is sent.
            ctx.set(split, Spring::new(0.))
        }
        let t = if self.extra.reduce {
            ctx.set(split, Spring::new(self.dj.open as u8 as f32));
            self.dj.open as u8 as f32
        } else {
            let tuning = if self.dj.open { Tuning::new(0.52, 0.86) } else { Tuning::new(0.4, 0.95) };
            ctx.animate_bool(split, self.dj.open, tuning).clamp(0., 1.)
        };
        let (screen, flat) = (ctx.screen, css::spotify());
        let layer = ctx.layer(id, Order::Popover);
        let margin = 14.;
        let bar = self.v.floating[0];
        // A card or a key opens it as well where no button is on the screen.
        let home = if screen.contains(self.dj.anchor.center()) {
            self.dj.anchor
        } else {
            Rect::from_center_size(vec2(screen.center().x, bar.top() + 24.), Vec2::splat(32.))
        };
        // From the player it opens above all of it, so that no other button is covered.
        let gap = if bar.contains(home.center()) { home.top() - bar.top() + 8. } else { 10. };
        let w = if flat { 392f32 } else { 412. }.min((screen.width() - 2. * margin).max(1.));
        let empty = self.dj.thread.is_empty();
        let refill = self.dj.job.as_ref().is_some_and(|job| job.append);
        let laid = self.dj.thread.lay_out(&mut Ui::new(ctx, layer, id, screen), w - 2. * PAD, refill);
        let want = if empty { HELLO } else { laid.height.max(HELLO) };
        for (key, now) in [("tall", want), ("talk", laid.height), ("hello", empty as u8 as f32)] {
            if fresh || self.extra.reduce {
                ctx.set(id.with(key), Spring::new(now))
            }
        }
        // The talk moves up by what comes in below it, and the panel grows with it.
        let grow = Tuning::new(0.42, 0.95);
        let tall = ctx.animate(id.with("tall"), want, grow);
        let talk = ctx.animate(id.with("talk"), laid.height, grow);
        let hello = ctx.animate(id.with("hello"), empty as u8 as f32, Tuning::new(0.46, 0.9)).clamp(0., 1.);

        let least = HEAD + HELLO + TAIL;
        let most = (screen.height() - 171.).clamp(least, 540.);
        let above_room = (home.top() - gap - margin).max(0.);
        let below_room = (screen.bottom() - margin - home.bottom() - gap).max(0.);
        let above = above_room >= least || below_room < least && above_room >= below_room;
        let h = (HEAD + tall + TAIL).min(most).min(if above { above_room } else { below_room }).max(1.);
        let x = (home.center().x - w * 0.5).clamp(margin, (screen.right() - w - margin).max(margin));
        let y = if above { home.top() - gap - h } else { home.bottom() + gap };
        let ppp = ctx.pixels_per_point;
        let whole = move |v: f32| (v * ppp).round() / ppp;
        let y = whole(y.clamp(margin, (screen.bottom() - margin - h).max(margin)));
        let mut target = rect(whole(x), y, w, whole(h));
        let (a, radius) = if flat {
            target = target.translate(vec2(0., whole(if above { 10. } else { -10. } * (1. - t))));
            (target, 12.)
        } else {
            liquid_panel(home, target, above, t)
        };
        if self.dj.open {
            self.dj.bounds = a
        }
        let mut glass = (!flat).then(|| {
            // Denser than other glass: covers lie behind small words here.
            let dense = Material { dark_range: (0.05, 0.19), ..ctx.theme.thick };
            let mut glass = Glass::new(a, radius, dense);
            ctx.prepare_glass(id, &mut glass, false);
            glass.presence = smoothstep(0., 0.2, t);
            glass
        });
        let mut ui = Ui::new(ctx, layer, id, target);
        ui.surface = Surface::Glass { dark: 1. };
        if let Some(glass) = glass.take() {
            ui.painter().glass(&glass)
        } else {
            ui.opacity = t;
            let mut p = ui.painter();
            p.shadow(a.translate(vec2(0., 8.)), radius, 22., Color::black(0.55));
            p.fill(a, radius, Color::hex(0x1f1f1f))
        }
        // Behind the panel nothing is hovered or scrolled. The button stays free in between.
        ui.interact(id.with("block"), a.intersect(target), Sense::Hover);
        let edge = if flat { 0. } else { (1. - smoothstep(0.65, 1., t)) * (a.width().min(a.height()) * 0.14).min(36.) };
        let soft = rust_glass::paint::Feather { left: edge, top: edge, right: edge, bottom: edge };
        ui.mask = ui.painter().add_mask(a, radius, false, soft);
        ui.clip = a;
        if !flat {
            ui.opacity = smoothstep(0.3, 0.86, t)
        }
        if flat {
            let (sky, from) = (sub(target, 0., 0., w, 190f32.min(h)), Color::hex(0x14508f));
            ui.painter().gradient(sky, 0., from.fade(0.62), from.fade(0.), vec2(0., 1.))
        }
        ui.enabled = self.dj.open;

        let speaking = self.dj_speaks();
        let (time, level) = self.dj_motion(ui.ctx, id, true);
        let corner = vec2(target.left(), target.bottom());
        self.dj_head(&mut ui, sub(target, PAD, 0., w - 2. * PAD, HEAD), hello, speaking);
        let view = sub(target, PAD, HEAD, w - 2. * PAD, (h - HEAD - TAIL).max(1.));
        self.dj_ideas(&mut ui, sub(target, PAD, h - TAIL + 12., w - 2. * PAD, IDEAS), speaking, time, corner);
        self.dj_field(&mut ui, sub(target, PAD, h - PAD - FIELD, w - 2. * PAD, FIELD), corner);
        if hello > 0.004 {
            let words = TextStyle::new(17.).weight(Weight::Semibold).align(TextAlign::Center).wrap(view.width() - 40.);
            let l = ui.layout_text(tr("DJ X here. What can I play for you?"), &words);
            let shown = smoothstep(0.45, 1., hello) * smoothstep(0.7, 1., t);
            let at = vec2(view.left() + 20., (view.top() + 96. - 8. * (1. - shown)).round());
            ui.painter().text(at, &l, text_color().fade(shown));
            if let Some(n) = ui.access(ui.make_id("hello"), rust_glass::accessibility::Role::Label, view) {
                n.label(tr("DJ X here. What can I play for you?"));
            }
        }
        self.dj.thread.draw(&mut ui, view, &laid, talk, corner);
        // The mark of the greeting goes to the top when the talk begins, and comes back after it.
        let (big, small) = (vec2(view.center().x, view.top() + 44.), vec2(target.left() + PAD + 15., target.top() + HEAD * 0.5));
        let (mut at, mut size) = (small.lerp(big, hello), lerp(MARK.1, MARK.0.min(view.height() * 0.55), hello));
        if !flat {
            // It comes out of the button together with the glass, and goes back into it.
            let k = smoothstep(0.02, 0.92, t);
            at = vec2(lerp(home.center().x, at.x, k), lerp(home.center().y, at.y, smoothstep(0., 0.86, t)));
            size = lerp(home.width() - 2., size, k);
            // While the glass is smaller than the panel, the mark stays within it.
            let inside = |v: f32, from: f32, to: f32| v.clamp((from + size * 0.5 + 3.).min((from + to) * 0.5), (to - size * 0.5 - 3.).max((from + to) * 0.5));
            at = vec2(inside(at.x, a.left(), a.right()), inside(at.y, a.top(), a.bottom()));
            // In the narrow neck there is no corner to sit in.
            at.x = lerp(a.center().x, at.x, smoothstep(70., 210., a.width()));
            ui.opacity = 1.
        }
        mark::logo(&mut ui, at, size, time, level);
        if !self.dj.open {
            // What fades out takes no presses any more.
            ui.interact(id.with("closing"), a.intersect(target), Sense::Hover);
        }
    }
    /// The name, whether DJ speaks between the songs, and the way out.
    fn dj_head(&mut self, ui: &mut Ui, a: Rect, hello: f32, speaking: bool) {
        let name = ui.ctx.measure(tr("DJ X"), 17., Weight::Bold).x;
        // It makes way for the mark, which passes here on its way.
        let (left, shown) = if hello > 0.5 { (2., smoothstep(0.7, 1., hello)) } else { (40., 1. - smoothstep(0.01, 0.07, hello)) };
        text(ui, rect(a.left() + left, a.top(), name + 4., a.height()), tr("DJ X"), 17., Weight::Bold, WHITE.fade(shown));
        if icon(ui, "fold", sub(a, a.width() - 34., (a.height() - 34.) * 0.5, 34., 34.), Icon::ChevronDown, tr("Collapse DJ"), false) {
            self.dj_escape(ui.ctx)
        }
        let label = tr("Auto-skip voice");
        let scale = 0.82;
        let (wide, tall) = if css::spotify() { (42. * scale, 24. * scale + 4.) } else { (60. * scale, 27. * scale + 4.) };
        let switch = sub(a, a.width() - 46. - wide, (a.height() - tall) * 0.5, wide, tall);
        let room = switch.left() - 10. - (a.left() + 40. + name + 14.);
        let words = ui.ctx.measure(label, 13.5, Weight::Medium).x.ceil().min(room) + 1.;
        let caption = rect(switch.left() - 10. - words, a.top() + 10., words, a.height() - 20.);
        let (r, h) = hit(ui, "auto-label", caption, label);
        let on = ui.ctx.animate_bool(r.id.with("on"), self.extra.skip_dj_speech, Tuning::SNAP);
        text(ui, caption, label, 13.5, Weight::Medium, muted_color().lerp(text_color(), h.max(on)));
        if r.clicked() {
            self.extra.skip_dj_speech = !self.extra.skip_dj_speech
        }
        let tint = if css::spotify() { accent_color() } else { Color::GREEN };
        let toggle = ui.in_rect("auto", switch, |ui| ui.add(Toggle::new(&mut self.extra.skip_dj_speech).tint(tint).scale(scale)));
        ui.ctx.access_label(toggle.id, label);
        if r.clicked() || toggle.changed() {
            if self.extra.skip_dj_speech && speaking {
                self.dj_skip_speech(ui.ctx)
            }
            self.player.send(PlayerCommand::SkipDjSpeech(self.extra.skip_dj_speech));
            self.save()
        }
    }
    /// What can be asked for, in a line that scrolls sideways.
    fn dj_ideas(&mut self, ui: &mut Ui, a: Rect, speaking: bool, time: f32, corner: Vec2) {
        const FONT: f32 = 13.5;
        const GAP: f32 = 8.;
        let skip = speaking && !self.extra.skip_dj_speech;
        let first = if skip { tr("Skip speech") } else { tr(PICK) };
        let mut width = |s: &str, mark: bool| (ui.ctx.measure(s, FONT, Weight::Medium).x + 28. + if mark { 24. } else { 0. }).ceil();
        let widths: Vec<f32> = std::iter::once(width(first, true)).chain(SUGGESTIONS.iter().map(|s| width(tr(s), false))).collect();
        let whole = widths.iter().sum::<f32>() + GAP * SUGGESTIONS.len() as f32;
        let view = Rect { max: a.max - vec2(a.height() + 6., 0.), ..a };
        let end = (whole - view.width()).max(0.);
        let busy = self.dj.waiting();
        let mut chosen = None;
        ui.in_rect("ideas", a, |ui| {
            ui.spacing = GAP;
            // The wheel turns it too, there is nothing else to scroll here.
            let turned = ui.scroll_wheel(ui.make_id("wheel"), a, false, true).y;
            let at = ui.row_in_rect("strip", view, |ui| {
                ui.spacing = 0.;
                let at = scroll_offset(ui, "line").x.min(end);
                if turned != 0. {
                    scroll_to(ui, "line", vec2((at - turned).clamp(0., end), 0.))
                }
                ScrollArea::horizontal().id("line").width(view.width()).height(a.height()).fade_sides(26., 26.).show(ui, |ui| {
                    ui.spacing = GAP;
                    for (n, w) in widths.iter().enumerate() {
                        let b = ui.allocate(vec2(*w, IDEAS));
                        let s = if n == 0 { first } else { tr(SUGGESTIONS[n - 1]) };
                        let (r, h) = hit(ui, ("idea", n), b, s);
                        let gel = PressEffect::update(ui.ctx, &r, !busy as u8 as f32);
                        let quiet = if busy && !(skip && n == 0) { 0.45 } else { 1. };
                        let mut p = ui.painter();
                        p.fill(gel.rect, Corner::Capsule, Color::white((0.12 + 0.07 * h) * lerp(0.7, 1., quiet)));
                        touch_light(&mut p, &gel, Corner::Capsule, 0.2);
                        let l = ui.layout_text(s, &TextStyle::new(FONT).weight(Weight::Medium));
                        let mid = gel.rect.center() + if n == 0 { vec2(12. * gel.scale, 0.) } else { Vec2::ZERO };
                        ui.painter().text_centered(Rect::from_center_size(mid, l.size), &l, text_color().fade(quiet), gel.scale);
                        if n == 0 {
                            let c = vec2(gel.rect.left() + 19. * gel.scale, mid.y);
                            if skip {
                                ui.painter().icon(c, 17. * gel.scale, Icon::Forward, text_color())
                            } else {
                                let opacity = ui.opacity;
                                ui.opacity *= quiet;
                                mark::logo(ui, c, 21. * gel.scale, time, 0.);
                                ui.opacity = opacity
                            }
                        }
                        if r.clicked() {
                            chosen = Some((n, b))
                        }
                    }
                });
                at
            });
            // At the end the same button leads back to the beginning.
            let last = at >= end - 1.;
            let next = sub(a, a.width() - a.height(), 0., a.height(), a.height());
            if end > 1. {
                let sign = if last { Icon::ChevronLeft } else { Icon::ChevronRight };
                if icon(ui, "more-ideas", next, sign, tr("More requests"), false) {
                    let to = if last { 0. } else { (at + view.width() * 0.8).min(end) };
                    ui.row_in_rect("strip", view, |ui| scroll_to(ui, "line", vec2(to, 0.)))
                }
            }
        });
        match chosen {
            Some((0, _)) if skip => self.dj_skip_speech(ui.ctx),
            Some((n, b)) if !busy => {
                self.dj.origin = Some(b.translate(-corner));
                match n {
                    0 => self.dj_pick(ui.ctx),
                    n => self.dj_load(ui.ctx, false, Some(SUGGESTIONS[n - 1].into())),
                }
            }
            _ => (),
        }
    }
    /// The field for a request, with the button that sends it and then stops it.
    fn dj_field(&mut self, ui: &mut Ui, a: Rect, corner: Vec2) {
        let busy = self.dj.waiting();
        let enter = self.dj.open
            && self.dj.editing
            && !busy
            && ui.ctx.input.key(Key::Enter)
            && ui.ctx.input.preedit.is_none();
        let lit = ui.ctx.animate_bool(ui.make_id("writing"), self.dj.editing, Tuning::SMOOTH).clamp(0., 1.);
        let mut p = ui.painter();
        p.fill(a, Corner::Capsule, Color::white(0.09 + 0.04 * lit));
        p.stroke(a.shrink(0.5), Corner::Capsule, 1., Color::white(0.09 + 0.13 * lit));
        let field = sub(a, 3., 0., a.width() - a.height() - 4., a.height());
        let theme = &mut ui.ctx.theme;
        let usual = (theme.control_height, theme.body_size, theme.accent);
        (theme.control_height, theme.body_size, theme.accent) = (a.height(), 15., Paint::now().send);
        let r = ui.in_rect("prompt", field, |ui| {
            ui.add(TextEdit::new(&mut self.dj.draft).hint(tr("Ask DJ for music…")).width(field.width()).plain())
        });
        let theme = &mut ui.ctx.theme;
        (theme.control_height, theme.body_size, theme.accent) = usual;
        self.dj.editing = self.dj.open && r.focused;
        let ready = !busy && !self.dj.draft.trim().is_empty();
        let round = Rect::from_center_size(vec2(a.right() - a.height() * 0.5, a.center().y), Vec2::splat(34.));
        if self.dj_send(ui, round, ready, busy) || enter && ready {
            let text = self.dj.draft.trim().to_owned();
            let wide = ui.ctx.measure(&text, 15., Weight::Regular).x.ceil() + 28.;
            let from = rect(field.left(), a.center().y - LINE * 0.5, wide.min(field.width()), LINE);
            self.dj.origin = Some(from.translate(-corner));
            self.dj_load(ui.ctx, false, Some(text));
            // The next request can be written right away.
            ui.ctx.set_focus(Some(r.id))
        }
    }
    /// The button at the end of the field. The arrow comes up with the first letter, flies off when
    /// it is pressed, and leaves a stop sign in its place until DJ answers. Returns whether to send.
    fn dj_send(&mut self, ui: &mut Ui, a: Rect, ready: bool, busy: bool) -> bool {
        let paint = Paint::now();
        // Once its music is on the way to the player there is nothing left to stop.
        let stops = self.dj.job.as_ref().is_some_and(|j| !j.append);
        let label = if stops {
            tr("Cancel request")
        } else if busy {
            tr("DJ is choosing music")
        } else {
            tr("Send request")
        };
        let (r, h) = hit(ui, "action", a, label);
        let gel = PressEffect::update(ui.ctx, &r, (ready || stops) as u8 as f32);
        let on = ui.ctx.animate_bool(r.id.with("on"), ready, Tuning::new(0.34, 0.66));
        let gone = ui.ctx.animate_bool(r.id.with("sent"), busy, Tuning::new(0.44, 0.86));
        let live = on.max(gone);
        let b = Rect::from_center_size(gel.rect.center(), gel.rect.size() * lerp(0.84, 1., live));
        let (on, go) = (on.clamp(0., 1.), gone.clamp(0., 1.));
        let ground = Color::white(0.13).lerp(paint.send.lerp(Color::WHITE, 0.12 * h), on).lerp(Color::white(0.17 + 0.07 * h), go);
        let k = gel.scale * lerp(0.84, 1., live);
        let mut p = ui.painter();
        if on > 0.01 {
            p.shadow(b.translate(vec2(0., 2.)), Corner::Capsule, 7., paint.send.fade(0.42 * on * (1. - go)))
        }
        p.fill(b, Corner::Capsule, ground);
        touch_light(&mut p, &gel, Corner::Capsule, 0.3);
        let inside = p.add_mask(b, Corner::Capsule, false, Default::default());
        p.with_mask(inside, |p| {
            let way = b.height();
            if go < 0.99 {
                let c = b.center() - vec2(0., way * go);
                p.icon(c, 21. * k, Icon::ArrowUp, Color::white(0.5).lerp(paint.arrow, on));
            }
            if go > 0.01 {
                let c = b.center() + vec2(0., way * (1. - gone));
                p.fill(Rect::from_center_size(c, Vec2::splat(11.5 * k)), 3., Color::white(if stops { 1. } else { 0.6 }));
            }
        });
        if r.hovered && (ready || busy) {
            tooltip(ui.ctx, r.id, a, label)
        }
        if r.clicked() && stops {
            self.dj_stop(ui.ctx.time)
        }
        r.clicked() && ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glass_flows_out_of_the_button_on_both_sides() {
        for size in [18., 30., 54.] {
            for above in [true, false] {
                for x in [14., 220., 466. - size] {
                    let home = rect(x, 450., size, size);
                    let target = rect(14., if above { 116. } else { home.bottom() + 10. }, 452., 324.);
                    assert_eq!(liquid_panel(home, target, above, 0.).0, home);
                    assert_eq!(liquid_panel(home, target, above, 1.), (target, 30.));
                    for step in 1..100 {
                        let t = step as f32 / 100.;
                        let (body, radius) = liquid_panel(home, target, above, t);
                        assert!(body.width().min(body.height()) >= 2. * radius);
                        assert!(body.left() >= 14. && body.right() <= 466.);
                        let gap = if above { home.top() - body.bottom() } else { body.top() - home.bottom() };
                        assert!(gap < 10.5, "it does not run ahead of its place");
                    }
                }
            }
        }
    }
}
