//! The talk with DJ: requests on the right, answers on the left, and the thinking in between.

use super::*;
use rust_glass::{
    accessibility::Role,
    paint::{Lit, Sung},
    text::TextLayout,
    widgets::scroll::ScrollArea,
};
use std::rc::Rc;

/// So many messages are kept.
const MOST: usize = 40;
/// Height of a message of one line, which is also the field it is written in.
pub(super) const LINE: f32 = 36.;
const SIDE: f32 = 14.;
/// Height of the thinking, and of what is left of it above the answer.
const THINKS: f32 = 40.;
const THOUGHT: f32 = 26.;
/// A request is on its way for this long. What answers it waits until it has landed.
const FLIGHT: f64 = 0.42;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Who {
    You,
    Dj,
    /// Something went wrong, or was stopped.
    Note,
}

pub(super) struct Message {
    pub who: Who,
    pub text: String,
    pub at: f64,
    /// How long DJ thought about it, in seconds.
    pub thought: Option<f64>,
    /// Where a request set off, measured from the lower left corner of the panel.
    from: Option<Rect>,
    id: u32,
}

#[derive(Default)]
pub(super) struct Thread {
    pub list: Vec<Message>,
    /// Since when it thinks, and whether the music is there already and only has to start.
    pub thinking: Option<(f64, bool)>,
    next: u32,
    jump: bool,
}

/// Where everything goes, from the top of the talk down.
pub(super) struct Laid {
    slots: Vec<(u32, Rect, Rc<TextLayout>)>,
    thinks: Option<Rect>,
    refill: Option<Rect>,
    pub height: f32,
}

/// Colors of the talk in the two versions.
pub(super) struct Paint {
    pub yours: [Color; 2],
    /// Answers in the Spotify version stand on the panel itself.
    pub answer: Option<Color>,
    pub send: Color,
    pub arrow: Color,
}
impl Paint {
    pub fn now() -> Self {
        if css::spotify() {
            Self { yours: [Color::hex(0x333333); 2], answer: None, send: accent_color(), arrow: Color::BLACK }
        } else {
            Self { yours: [Color::hex(0x3d9dff), Color::hex(0x0a78ff)], answer: Some(Color::white(0.13)), send: Color::BLUE, arrow: Color::WHITE }
        }
    }
}

pub(super) fn duration(seconds: f64) -> String {
    let ds = ((seconds * 10.).round() as u64).max(1);
    let (minutes, whole, tenths) = (ds / 600, ds / 10 % 60, ds % 10);
    let decimal = if i18n::current() == i18n::Language::English { '.' } else { ',' };
    let seconds = format!("{whole}{decimal}{tenths}");
    if minutes > 0 {
        i18n::tf("{m}m {s}s", &[("m", &minutes.to_string()), ("s", &seconds)])
    } else {
        i18n::tf("{s}s", &[("s", &seconds)])
    }
}

impl Thread {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && self.thinking.is_none()
    }
    fn push(&mut self, who: Who, text: &str, at: f64, thought: Option<f64>, from: Option<Rect>) {
        self.next += 1;
        self.list.push(Message { who, text: text.into(), at, thought, from, id: self.next });
        if self.list.len() > MOST {
            self.list.remove(0);
        }
    }
    /// The listener asks for something. `thinks` is whether DJ has to think about it, and then
    /// whether its music is there already.
    pub fn ask(&mut self, now: f64, text: &str, from: Option<Rect>, thinks: Option<bool>) {
        self.push(Who::You, text, now, None, from);
        self.thinking = thinks.map(|ready| (now, ready));
        self.jump = true
    }
    /// The earliest moment for what follows the last request.
    fn after(&self, now: f64) -> f64 {
        match self.list.last() {
            Some(m) if m.who == Who::You => now.max(m.at + FLIGHT),
            _ => now,
        }
    }
    pub fn answer(&mut self, now: f64, text: &str) {
        let thought = self.thinking.take().map(|(since, _)| now - since);
        if thought.is_none() && self.list.last().is_some_and(|m| m.who == Who::Dj && m.text == text) {
            return;
        }
        self.push(Who::Dj, text, self.after(now), thought, None)
    }
    pub fn note(&mut self, now: f64, text: &str) {
        self.thinking = None;
        self.push(Who::Note, text, self.after(now), None, None)
    }

    /// Lays the talk out in a column `w` wide.
    pub fn lay_out(&self, ui: &mut Ui, w: f32, refill: bool) -> Laid {
        let now = ui.ctx.time;
        let (mut y, mut before, mut slots) = (4., None, vec![]);
        for m in &self.list {
            if m.at > now {
                ui.ctx.request_repaint_after(Duration::from_secs_f64((m.at - now).max(0.001)));
                break;
            }
            let bare = m.who == Who::Dj && Paint::now().answer.is_none();
            let style = match m.who {
                Who::Note => TextStyle::new(13.).weight(Weight::Medium).align(TextAlign::Center).wrap(w - 24.),
                Who::You => TextStyle::new(15.).wrap(w * 0.8 - 2. * SIDE),
                Who::Dj if bare => TextStyle::new(15.).weight(Weight::Medium).wrap(w - 8.),
                Who::Dj => TextStyle::new(15.).wrap(w * 0.86 - 2. * SIDE),
            };
            let l = ui.layout_text(&m.text, &style);
            if let Some(before) = before {
                y += if before == m.who { 6. } else { 12. }
            }
            before = Some(m.who);
            if m.thought.is_some() {
                y += THOUGHT
            }
            let (wide, tall) = (l.size.x.ceil() + 2. * SIDE, (l.size.y + 17.).max(LINE).round());
            let a = match m.who {
                Who::You => rect(w - wide, y, wide, tall),
                Who::Dj if bare => rect(2., y, w - 4., l.size.y.ceil() + 4.),
                Who::Dj => rect(0., y, wide, tall),
                Who::Note => rect(12., y, w - 24., l.size.y.ceil() + 6.),
            };
            y += a.height();
            slots.push((m.id, a, l))
        }
        let mut line = |on: bool, h: f32| {
            on.then(|| {
                y += if before.is_some() { 8. } else { 0. };
                let a = rect(0., y, w, h);
                y += h;
                a
            })
        };
        let thinks = line(self.thinking.is_some(), THINKS);
        let refill = line(refill && self.thinking.is_none(), 28.);
        Laid { slots, thinks, refill, height: (y + 6.).ceil() }
    }

    /// Draws the talk at the end of `view`. `tall` is how much of it there is by now, and `corner`
    /// the place requests are measured from.
    pub fn draw(&mut self, ui: &mut Ui, view: Rect, laid: &Laid, tall: f32, corner: Vec2) {
        let (now, still) = (ui.ctx.time, ui.ctx.theme.reduce_motion);
        let paint = Paint::now();
        let content = view.height().max(tall);
        let jump = std::mem::take(&mut self.jump);
        let mut flying = vec![];
        ui.in_rect("thread", view, |ui| {
            ui.spacing = 0.;
            ScrollArea::new().id("said").height(view.height()).fade(18., 14.).follow_bottom(content, jump).show(ui, |ui| {
                let a = ui.allocate(vec2(view.width(), content));
                let ppp = ui.ctx.pixels_per_point;
                let origin = vec2(a.left(), ((a.bottom() - tall) * ppp).round() / ppp);
                for (id, slot, l) in &laid.slots {
                    let Some(m) = self.list.iter().find(|m| m.id == *id) else { continue };
                    let a = slot.translate(origin);
                    let age = if still { f32::MAX } else { (now - m.at) as f32 };
                    if let Some(n) = ui.access(ui.make_id(("said", id)), Role::Label, a) {
                        n.label(&m.text);
                    }
                    match (m.who, m.from) {
                        (Who::You, Some(from)) if age < 1.5 => flying.push((*id, a, from.translate(corner), l.clone())),
                        (Who::You, _) => yours(ui, &paint, a, l, smoothstep(0., 0.25, age)),
                        (Who::Dj, _) => {
                            if let Some(took) = m.thought {
                                let k = if still { 1. } else { smoothstep(0., 0.45, age) };
                                thought(ui, rect(a.left(), a.top() - THOUGHT, view.width(), THOUGHT), took, age, k)
                            }
                            answer(ui, &paint, a, l, m.text.len(), age)
                        }
                        (Who::Note, _) => {
                            let opacity = ui.opacity;
                            ui.opacity *= smoothstep(0., 0.3, age);
                            ui.painter().text(vec2(a.left(), a.top() + 3.), l, muted_color());
                            ui.opacity = opacity
                        }
                    }
                }
                if let (Some(row), Some((since, ready))) = (laid.thinks, self.thinking) {
                    let age = (now - since) as f32;
                    let first = if ready { tr("Starting your set") } else { tr("Thinking…") };
                    let row = row.translate(origin);
                    thinks(ui, row, [first, if ready { first } else { tr("DJ is choosing music") }], 30., age, FLIGHT as f32)
                }
                if let Some(row) = laid.refill {
                    let label = tr("Loading more music from DJ…");
                    let time = (now % 3600.) as f32;
                    thinks(ui, row.translate(origin), [label; 2], 20., time, 0.)
                }
            })
        });
        // Above the field and the ideas they come from, and past the edges of the talk.
        for (id, to, from, l) in flying {
            let key = ui.make_id(("fly", id));
            if ui.ctx.get::<Spring>(key) == Spring::default() {
                ui.ctx.set(key, Spring::new(still as u8 as f32))
            }
            let s = ui.ctx.animate(key, 1., Tuning::new(0.5, 0.78));
            fly(ui, &paint, from, to, &l, s)
        }
    }
}

fn yours(ui: &mut Ui, paint: &Paint, a: Rect, l: &Rc<TextLayout>, shown: f32) {
    let opacity = ui.opacity;
    ui.opacity *= shown;
    let mut p = ui.painter();
    p.gradient(a, LINE * 0.5, paint.yours[0], paint.yours[1], vec2(0., 1.));
    p.text_centered(a, l, Color::WHITE, 1.);
    ui.opacity = opacity
}

/// A request on its way from where it was written to its place in the talk. It is lifted off the
/// panel and laid down again, and takes on its color on the first part of the way.
fn fly(ui: &mut Ui, paint: &Paint, from: Rect, to: Rect, l: &Rc<TextLayout>, s: f32) {
    let go = s.clamp(0., 1.);
    // Up first and to the side a little later, which makes the way a curve.
    let mid = vec2(lerp(from.center().x, to.center().x, smoothstep(0.02, 1., go)), lerp(from.center().y, to.center().y, s));
    let size = from.size().lerp(to.size(), smoothstep(0., 0.7, go));
    let lift = (go * std::f32::consts::PI).sin().max(0.);
    let k = 1. + 0.045 * lift;
    let a = Rect::from_center_size(mid, size * k);
    let one_line = to.height() <= LINE + 0.5;
    let color = |c: Color| Color::hex(0x35383f).fade(smoothstep(0., 0.05, go)).lerp(c, smoothstep(0.04, 0.32, go));
    let mut p = ui.painter();
    if lift > 0.01 {
        p.shadow(a.translate(vec2(0., 7. * lift)), LINE * 0.5, 4. + 9. * lift, Color::black(0.34 * lift))
    }
    p.gradient(a, LINE * 0.5, color(paint.yours[0]), color(paint.yours[1]), vec2(0., 1.));
    // One line goes on where it stood in the field. More of them are only laid out on the way.
    let words = if one_line { 1. } else { smoothstep(0.2, 0.7, go) };
    let clip = ui.clip;
    ui.clip = clip.intersect(a);
    ui.painter().text_centered(a, l, Color::WHITE.fade(words), k);
    ui.clip = clip
}

/// An answer. Its words come in one after another, as they are said.
fn answer(ui: &mut Ui, paint: &Paint, a: Rect, l: &Rc<TextLayout>, len: usize, age: f32) {
    let shown = smoothstep(0., 0.28, age);
    if let Some(c) = paint.answer {
        ui.painter().fill(a.translate(vec2(0., 7. * (1. - shown))), LINE * 0.5, c.fade(shown))
    }
    let at = if paint.answer.is_some() { a.min + vec2(SIDE, ((a.height() - l.size.y) * 0.5).round()) } else { a.min + vec2(0., 2.) };
    let whole = (len as f32 * 0.011).clamp(0.35, 1.5);
    let color = text_color();
    if age > whole + 0.5 {
        return ui.painter().text(at, l, color);
    }
    ui.ctx.request_repaint();
    ui.painter().text_sung(at, l, [color.fade(0.), color], 1., at, |byte| {
        let from = 0.06 + whole * byte as f32 / len.max(1) as f32;
        let k = smoothstep(from, from + 0.32, age);
        Sung { lit: Lit::Part(k), lift: -0.3 * (1. - k), ..Default::default() }
    })
}

/// Words a light passes over from left to right, again and again.
fn shimmer(ui: &mut Ui, left: f32, mid: f32, s: &str, size: f32, time: f32, shown: f32) {
    if shown <= 0.004 {
        return;
    }
    const REACH: f32 = 46.;
    let l = ui.layout_text(s, &TextStyle::new(size).weight(Weight::Semibold));
    let at = vec2(left, (mid - l.size.y * 0.5).round());
    let (still, color) = (ui.ctx.theme.reduce_motion, text_color());
    let x = (time * 0.62).fract() * (l.size.x + 3.4 * REACH) - REACH;
    ui.painter().text_sung(at, &l, [color.fade((if still { 0.85 } else { 0.5 }) * shown), color.fade(shown)], 1., at, |byte| {
        let k = if still { 0. } else { (1. - (l.caret(byte).0 - x).abs() / REACH).max(0.) };
        Sung { lit: Lit::Part(k * k * (3. - 2. * k)), ..Default::default() }
    })
}

/// The ring and what DJ does, first the one and after a while the other. They come in after `wait`.
fn thinks(ui: &mut Ui, row: Rect, says: [&str; 2], size: f32, age: f32, wait: f32) {
    let still = ui.ctx.theme.reduce_motion;
    ui.ctx.request_repaint_after(Duration::from_millis(if still { 200 } else if ui.ctx.quality_in_effect().at_most_low() { 33 } else { 1 }));
    let shown = if still || wait <= 0. { 1. } else { smoothstep(wait * 0.7, wait + 0.25, age) };
    let mid = row.center().y;
    let opacity = ui.opacity;
    ui.opacity *= shown;
    let half = size * 0.5;
    ring::ring(ui, vec2(row.left() + 4. + half, mid), size * lerp(0.5, 1., shown), age, 0.);
    let (left, font) = (row.left() + size + 14., if size < 24. { 13. } else { 15. });
    let k = if says[0] == says[1] { 0. } else { smoothstep(2.4, 2.8, age) };
    shimmer(ui, left, mid - 7. * k, says[0], font, age, 1. - (2. * k).min(1.));
    shimmer(ui, left, mid + 7. * (1. - k), says[1], font, age, (2. * k - 1.).max(0.));
    if let Some(n) = ui.access(ui.make_id(("does", says[0])), Role::Label, row) {
        n.label(says[(k > 0.5) as usize]);
    }
    ui.opacity = opacity
}

/// What is left of the thinking: the ring comes to rest and says how long it took.
fn thought(ui: &mut Ui, row: Rect, took: f64, age: f32, k: f32) {
    let size = lerp(30., 15., k);
    let mid = vec2(row.left() + lerp(19., 9.5, k), row.center().y - 1.);
    let opacity = ui.opacity;
    ui.opacity *= lerp(1., 0.8, k);
    ring::ring(ui, mid, size, took as f32 + age.min(0.45), k);
    ui.opacity = opacity;
    let label = format!("{} {}", tr("Thought for"), duration(took));
    text(ui, rect(row.left() + 23., mid.y - 9., row.width() - 24., 18.), &label, 12.5, Weight::Medium, muted_color().fade(k));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_has_a_nonzero_first_tick_and_rolls_over() {
        assert_eq!(duration(0.), "0.1s");
        assert_eq!(duration(1.27), "1.3s");
        assert_eq!(duration(60.), "1m 0.0s");
        assert_eq!(duration(62.4), "1m 2.4s");
    }

    #[test]
    fn a_request_is_answered_after_it_has_landed() {
        let mut talk = Thread::default();
        assert!(talk.is_empty());
        talk.ask(1., "Morning jazz", None, Some(false));
        assert!(!talk.is_empty() && talk.thinking == Some((1., false)));
        talk.answer(1.1, "Here you go");
        let last = talk.list.last().unwrap();
        assert!(talk.thinking.is_none() && last.who == Who::Dj);
        assert_eq!(last.at, 1. + FLIGHT);
        assert!((last.thought.unwrap() - 0.1).abs() < 1e-6);
        talk.answer(9., "Here you go");
        assert_eq!(talk.list.len(), 2, "the same words are not repeated");
        talk.answer(9., "And now a new one");
        assert_eq!(talk.list.last().unwrap().thought, None, "between songs it does not think");
    }

    #[test]
    fn a_long_talk_forgets_its_beginning() {
        let mut talk = Thread::default();
        for n in 0..100 {
            talk.answer(n as f64, &n.to_string())
        }
        assert_eq!(talk.list.len(), MOST);
        assert_eq!(talk.list.last().unwrap().text, "99");
    }
}
