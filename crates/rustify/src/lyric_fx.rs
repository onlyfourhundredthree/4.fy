//! Animations for the lyrics of the big player: a moving background behind the lines, and motion,
//! glow and light on the words themselves. Picked in Settings → Appearance → Lyrics.
use super::*;
use rust_glass::geometry::smoothstep;
use rust_glass::paint::{Lit, Painter, Sung};
use rust_glass::text::TextLayout;
use std::rc::Rc;
use sung::Word;

/// A number in 0..1 that repeats every whole turn.
fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// Deterministic noise in 0..1 for an integer.
fn unit(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xffff) as f32 / 65535.
}

/// The color of the cover with its hue turned `turn` turns, saturated enough to show on a dark
/// background whatever the cover was.
fn tinted(turn: f32, sat: f32, value: f32) -> Color {
    let (h, _, _) = accent_color().to_hsv();
    Color::from_hsv(h + turn, sat, value)
}

/// A soft blob, for glows and particles: a filled capsule blurred by `soft` points.
fn orb(p: &mut Painter, at: Vec2, size: Vec2, soft: f32, color: Color) {
    if color.a <= 0.002 {
        return;
    }
    p.shadow(Rect::from_center_size(at, size), Corner::Capsule, soft, color);
}

/// Where the middle of the cluster that begins at `byte` of `text` lies across `layout`.
fn center_of(text: &str, layout: &TextLayout, byte: usize) -> f32 {
    if byte >= text.len() {
        return layout.size.x;
    }
    let len = text[byte..].chars().next().map_or(1, char::len_utf8);
    layout.span(byte, (byte + len).min(text.len())).map_or(0., |(a, b)| (a + b) * 0.5)
}

/// Where the light of the shimmer is across `area`, and how far its glow reaches on either side.
pub fn shower(area: Rect, time: f32) -> (f32, f32) {
    let span = area.width() * 1.35;
    let x = area.left() - area.width() * 0.175 + fract(time / 2.8) * span;
    (x, area.width() * 0.11)
}

/// How much of the shimmer light lies on the cluster that begins at `byte` of `text`.
pub fn shine_amount(layout: &TextLayout, at_x: f32, text: &str, byte: usize, band: f32, half: f32) -> f32 {
    let x = at_x + center_of(text, layout, byte);
    let d = (x - band).abs();
    (1. - smoothstep(0., half.max(1.), d)).powf(1.6)
}

/// The light of the shimmer, brighter than the words it passes over.
pub fn shine_color() -> Color {
    accent_color().lerp(WHITE, 0.7)
}

/// The glow under the line being sung, spread by `spread` (0.03 tight, 0.085 wide).
pub fn halo_color(fx: LyricFx, time: f32, sing: f32) -> Option<(Color, f32)> {
    match fx {
        LyricFx::Neon => Some((accent_color().lerp(WHITE, 0.35), 0.15 + 0.11 * (0.5 + 0.5 * (time * 2.6).sin()))),
        LyricFx::Aurora => Some((tinted(0.12, 0.55, 1.0), 0.12 + 0.04 * (time * 0.8).sin())),
        LyricFx::Stars => Some((accent_color().lerp(WHITE, 0.45), 0.12)),
        LyricFx::Spotlight => Some((WHITE.lerp(accent_color(), 0.35), 0.10 + 0.04 * (0.5 + 0.5 * (time * 1.3).sin()))),
        LyricFx::Embers => Some((Color::hex(0xff9a4a).lerp(accent_color(), 0.35), 0.11 + 0.05 * (0.5 + 0.5 * (time * 4.1 + sing * 5.).sin()))),
        _ => None,
    }
}

/// Paints the soft glow behind the words of the line being sung. Drawn before the words so that
/// the sharp letters stand in front of it.
#[allow(clippy::too_many_arguments)]
pub fn halo(p: &mut Painter, fx: LyricFx, at: Vec2, layout: &Rc<TextLayout>, scale: f32, origin: Vec2, time: f32, sing: f32) {
    let Some((color, alpha)) = halo_color(fx, time, sing) else { return };
    for (spread, part) in [(0.085, 0.45), (0.03, 0.75)] {
        let about = vec2(at.x + layout.size.x * 0.5, origin.y);
        p.text_scaled(at, layout, color.fade(alpha * part), scale * (1. + spread), about);
    }
}

/// The two colored copies that trail the words of the line being sung, one to each side. `heat`
/// is 1 when the line has just become the one being sung and settles to 0: the copies start wider.
#[allow(clippy::too_many_arguments)]
pub fn echoes(p: &mut Painter, at: Vec2, layout: &Rc<TextLayout>, scale: f32, origin: Vec2, time: f32, heat: f32) {
    let size = layout.font_size;
    let dx = size * 0.05 * (0.55 + 0.9 * heat + 0.22 * (time * 2.1).sin());
    p.text_scaled(at - vec2(dx, 0.), layout, Color::hex(0x35e6ff).fade(0.24), scale, origin - vec2(dx, 0.));
    p.text_scaled(at + vec2(dx, 0.), layout, Color::hex(0xff4fa8).fade(0.20), scale, origin + vec2(dx, 0.));
}

/// One word's look with the shimmer light on the cluster at `byte`.
pub fn shone(base: Sung, amount: f32) -> Sung {
    Sung { lit: Lit::Part(amount.clamp(0., 1.)), ..base }
}

/// How the words of a line move for `fx`. `looks` are the sung looks from [`sung::looks`], changed
/// in place: lifts and growths add up, the light of each cluster is left alone (except Typewriter,
/// which is built apart).
pub fn shape_looks(fx: LyricFx, looks: &mut [(usize, Sung)], words: &[Word], text: &str, layout: &TextLayout, now: u64, time: f32, on: bool, row: usize) {
    match fx {
        LyricFx::Wave => {
            let amp = if on { 1. } else { 0.35 };
            for (byte, s) in looks.iter_mut() {
                let x = center_of(text, layout, *byte);
                let phase = time * 2.9 + x * 0.021 + row as f32 * 0.85;
                s.lift += 0.075 * amp * phase.sin();
                s.grow += 0.014 * amp * (phase + 1.1).sin();
            }
        }
        LyricFx::Bounce => {
            for (byte, s) in looks.iter_mut() {
                let x = center_of(text, layout, *byte);
                if let Some(w) = words.iter().find(|w| w.start <= *byte && *byte < w.end) {
                    if now >= w.from {
                        let t = (now - w.from) as f32;
                        let hop = ((t / 95.).sin() * (-t / 310.).exp()).max(0.);
                        s.lift += 0.18 * hop;
                        s.grow += 0.07 * hop;
                    }
                }
                if on {
                    s.lift += 0.022 * (time * 3.4 + x * 0.016).sin();
                }
            }
        }
        LyricFx::Neon => {
            if on {
                let pulse = 0.5 + 0.5 * (time * 2.4).sin();
                for (_, s) in looks.iter_mut() {
                    s.grow += 0.016 * pulse;
                    s.lift += 0.014 * pulse;
                }
            }
        }
        LyricFx::Aurora => {
            for (byte, s) in looks.iter_mut() {
                let x = center_of(text, layout, *byte);
                s.lift += if on {
                    0.03 * (time * 0.9 + x * 0.012).sin()
                } else {
                    0.012 * (time * 0.7 + x * 0.01 + row as f32).sin()
                };
            }
        }
        LyricFx::Embers => {
            if on {
                for (byte, s) in looks.iter_mut() {
                    let x = center_of(text, layout, *byte);
                    let heat = 0.55 + 0.45 * (time * 1.7 + row as f32).sin();
                    s.lift += 0.022 * heat * (time * 8.5 + x * 0.06).sin();
                }
            }
        }
        LyricFx::Echo => {
            if on {
                let pulse = 0.5 + 0.5 * (time * 1.9).sin();
                for (_, s) in looks.iter_mut() {
                    s.grow += 0.02 * pulse;
                }
            }
        }
        LyricFx::Spotlight => {
            if on {
                for (_, s) in looks.iter_mut() {
                    s.grow += 0.015;
                }
            }
        }
        _ => (),
    }
}

/// The looks of a line being typed in: each word lights up at once when it is sung, with a small
/// pop of its letters, and words not sung yet stay dim.
pub fn typed_looks(words: &[Word], now: u64) -> Vec<(usize, Sung)> {
    words
        .iter()
        .map(|w| {
            let revealed = now >= w.from;
            let since = now.saturating_sub(w.from) as f32;
            let pop = if revealed { (-since / 110.).exp() } else { 0. };
            (
                w.start,
                Sung {
                    lit: Lit::Part(revealed as u8 as f32),
                    lift: 0.035 * pop,
                    grow: 0.05 * pop,
                    center: 0.,
                },
            )
        })
        .collect()
}

/// The caret that follows what has been typed in the Typewriter effect: a blinking bar just after
/// the last word sung on the line.
#[allow(clippy::too_many_arguments)]
pub fn caret(p: &mut Painter, words: &[Word], layout: &TextLayout, at: Vec2, voice: Rect, rtl: bool, now: u64, time: f32, size: f32, color: Color) {
    let end = words.iter().rev().find(|w| now >= w.from);
    let gap = size * 0.11;
    let w = (size * 0.085).max(2.);
    let h = size * 1.0;
    let x = if rtl {
        let local = end.and_then(|w| layout.span(w.start, w.end)).map_or(layout.size.x, |(a, _)| a);
        at.x + local - gap - w
    } else {
        let local = end.and_then(|w| layout.span(w.start, w.end)).map_or(0., |(_, b)| b);
        at.x + local + gap
    };
    let y = voice.center().y - h * 0.5;
    let blink = 0.5 + 0.5 * (time * 6.5).sin();
    let bar = Rect::from_min_size(vec2(x, y), vec2(w, h));
    p.shadow(bar, Corner::Capsule, size * 0.18, color.fade(0.30 * blink));
    p.fill(bar, Corner::Capsule, color.fade(0.55 + 0.4 * blink));
}

/// The neon bar under the line being sung: it fills from the side the line is read from as the
/// line is sung.
#[allow(clippy::too_many_arguments)]
pub fn neon_underline(p: &mut Painter, at: Vec2, layout: &TextLayout, voice: Rect, size: f32, sing: f32, time: f32, rtl: bool) {
    let width = layout.size.x;
    let filled = width * sing.clamp(0., 1.);
    if filled <= 0.5 {
        return;
    }
    let h = (size * 0.075).max(2.);
    let y = voice.bottom() + size * 0.07;
    let x = if rtl { at.x + width - filled } else { at.x };
    let c = accent_color().lerp(WHITE, 0.4);
    let pulse = 0.78 + 0.22 * (time * 2.6).sin();
    let bar = Rect::from_min_size(vec2(x, y), vec2(filled, h));
    p.shadow(bar, Corner::Capsule, size * 0.34, c.fade(0.5 * pulse));
    p.fill(bar, Corner::Capsule, c.fade(0.88 * pulse));
}

/// Paints what lies behind the lines of the full-screen lyrics. `sing` is how far the line being
/// sung is, 0 when nothing is sung. Returns whether it moves by itself, so that frames are asked
/// for while it is in sight.
pub fn backdrop(ui: &mut Ui, area: Rect, fx: LyricFx, time: f64, sing: f32, playing: bool, size: f32) -> bool {
    if area.width() < 4. || area.height() < 4. {
        return false;
    }
    let t = time as f32;
    let c = area.center();
    let glow = accent_color();
    let mut painter = ui.painter();
    let p = &mut painter;
    match fx {
        LyricFx::Classic => return false,
        LyricFx::Neon => {
            let pulse = 0.5 + 0.5 * (t * 2.4).sin();
            let energy = if playing { 0.55 + 0.45 * sing } else { 0.4 };
            orb(p, c, vec2(area.width() * 0.66, area.height() * 0.32), area.height() * 0.2, glow.fade((0.10 + 0.07 * pulse) * energy));
            // Two thin neon rules above and below the lyrics, breathing with the glow.
            let rule = glow.lerp(WHITE, 0.35).fade((0.15 + 0.12 * pulse) * energy);
            for side in [-1., 1.] {
                let y = c.y + side * area.height() * 0.36;
                orb(p, vec2(c.x, y), vec2(area.width() * 0.42, 1.6), 5., rule);
            }
        }
        LyricFx::Aurora => {
            const RIBBONS: usize = 6;
            for i in 0..RIBBONS {
                let k = i as f32;
                let x = c.x + area.width() * 0.36 * (t * (0.16 + 0.03 * k) + k * 1.7 + (t * 0.23 + k).sin() * 0.6).sin();
                let y = area.top() + area.height() * (0.16 + 0.14 * k) + area.height() * 0.05 * (t * 0.5 + k * 1.3).sin();
                let w = area.width() * (0.55 + 0.22 * (k * 1.9).sin().abs());
                let h = area.height() * (0.14 + 0.05 * unit(i as u32 + 3));
                let col = tinted(0.06 * k + 0.035 * (t * 0.17 + k).sin(), 0.62, 0.95);
                let a = 0.13 + 0.04 * (t * 0.6 + k * 1.4).sin();
                orb(p, vec2(x, y), vec2(w, h), h * 0.85, col.fade(a));
            }
        }
        LyricFx::Stars => {
            orb(p, c, vec2(area.width() * 0.72, area.height() * 0.5), area.height() * 0.3, glow.fade(0.07 + 0.025 * (t * 0.5).sin()));
            for i in 0..64u32 {
                let speed = 0.010 + 0.025 * unit(i * 7 + 1);
                let x = area.left() + area.width() * unit(i * 3 + 1) + area.width() * 0.012 * (t * (0.4 + unit(i * 5)) + i as f32).sin();
                let y = area.top() + area.height() * fract(unit(i * 5 + 2) + t * speed);
                let tw = 0.5 + 0.5 * (t * (0.9 + 2.2 * unit(i * 13 + 3)) + i as f32 * 2.3).sin();
                let a = (0.16 + 0.6 * tw * tw) * if i % 4 == 0 { 0.9 } else { 0.7 };
                let s = 1.1 + 2.1 * unit(i * 11 + 5);
                let col = if i % 5 == 0 { glow.lerp(WHITE, 0.4) } else { WHITE };
                if s > 2.5 {
                    orb(p, vec2(x, y), Vec2::splat(s * 2.6), s * 2.2, col.fade(a * 0.35));
                }
                p.fill(Rect::from_center_size(vec2(x, y), Vec2::splat(s)), Corner::Capsule, col.fade(a));
            }
            // A shooting star now and then.
            let shoot = fract(t / 7.3);
            if shoot < 0.12 {
                let u = shoot / 0.12;
                let sx = area.left() + area.width() * (0.15 + 0.6 * u + 0.25 * fract(t / 31.));
                let sy = area.top() + area.height() * (0.12 + 0.22 * u);
                let tail = vec2(-area.width() * 0.05 * (1. - u * 0.5), -area.height() * 0.028 * (1. - u * 0.5));
                let a = (1. - u) * 0.75;
                p.line(vec2(sx, sy), vec2(sx, sy) + tail, 2., WHITE.fade(a));
                orb(p, vec2(sx, sy), Vec2::splat(8.), 5., glow.fade(a * 0.6));
            }
        }
        LyricFx::Wave => {
            let width = area.width();
            for k in 0..2 {
                let base_y = c.y + area.height() * if k == 0 { 0.215 } else { -0.215 };
                let amp = area.height() * (0.028 + 0.022 * sing) * if k == 0 { 1. } else { 0.7 };
                let phase = t * 1.9 + k as f32 * 1.7;
                let col = glow.fade(if k == 0 { 0.20 } else { 0.12 });
                let steps = 44;
                let mut prev: Option<Vec2> = None;
                for i in 0..=steps {
                    let f = i as f32 / steps as f32;
                    let x = area.left() + 10. + (width - 20.) * f;
                    let edge = (f * std::f32::consts::PI).sin().powf(0.6);
                    let y = base_y + amp * edge * ((f * 9.5 + phase).sin() + 0.45 * (f * 17. - phase * 1.4).sin());
                    let at = vec2(x, y);
                    if let Some(previous) = prev {
                        p.line(previous, at, 1.6, col);
                    }
                    prev = Some(at);
                }
            }
        }
        LyricFx::Shimmer => {
            let (band, half) = shower(area, t);
            orb(p, vec2(band, c.y), vec2(half * 1.5, area.height() * 0.26), area.height() * 0.16, glow.lerp(WHITE, 0.3).fade(0.13));
            orb(p, vec2(band, c.y), vec2(half * 0.5, area.height() * 0.20), area.height() * 0.1, WHITE.fade(0.06));
        }
        LyricFx::Bounce => {
            let beat = if playing { 0.5 + 0.5 * (t * 4.4).sin() } else { 0.2 };
            orb(p, vec2(c.x, c.y + size * 2.1), vec2(area.width() * 0.30, size * 0.5), size * 0.9, glow.fade(0.12 + 0.10 * beat));
            // A little equalizer along the bottom, bouncing with the song.
            let bars = 22;
            let bw = (size * 0.11).max(2.5);
            let gap = bw * 1.25;
            let x0 = c.x - bars as f32 * gap * 0.5;
            let base_y = area.bottom() - area.height() * 0.06;
            for i in 0..bars {
                let k = i as f32;
                let raw = 0.35 + 0.65 * (0.5 + 0.5 * ((t * (4.6 + 1.7 * (i % 3) as f32) + k * 0.83).sin() * (t * 1.3 + k * 0.5).sin()));
                let h = size * (0.18 + (if playing { 0.95 } else { 0.25 }) * raw);
                let a = 0.16 + 0.20 * raw * if playing { 1. } else { 0.5 };
                p.fill(Rect::from_min_size(vec2(x0 + k * gap, base_y - h), vec2(bw, h)), Corner::Capsule, glow.lerp(WHITE, 0.25).fade(a));
            }
        }
        LyricFx::Typewriter => {
            let breathe = 0.5 + 0.5 * (t * 1.1).sin();
            orb(p, vec2(c.x, c.y), vec2(area.width() * 0.62, size * 1.9), size * 1.5, glow.fade(0.05 + 0.03 * breathe));
            orb(p, vec2(c.x, c.y + size * 0.82), vec2(area.width() * 0.5, 1.6), 5., glow.lerp(WHITE, 0.3).fade(0.28 + 0.10 * breathe));
        }
        LyricFx::Spotlight => {
            let (w, h) = (area.width(), area.height());
            p.gradient(Rect::from_min_size(area.min, vec2(w, h * 0.22)), 0., Color::black(0.32), Color::black(0.), vec2(0., 1.));
            p.gradient(Rect::from_min_size(vec2(area.left(), area.bottom() - h * 0.22), vec2(w, h * 0.22)), 0., Color::black(0.), Color::black(0.34), vec2(0., 1.));
            p.gradient(Rect::from_min_size(area.min, vec2(w * 0.14, h)), 0., Color::black(0.22), Color::black(0.), vec2(1., 0.));
            p.gradient(Rect::from_min_size(vec2(area.right() - w * 0.14, area.top()), vec2(w * 0.14, h)), 0., Color::black(0.), Color::black(0.22), vec2(1., 0.));
            let breath = 0.5 + 0.5 * (t * 1.3).sin();
            let light = WHITE.lerp(glow, 0.4);
            orb(p, c, vec2(w * 0.62, size * 4.4), size * 3.4, light.fade(0.075 + 0.035 * breath));
            orb(p, c, vec2(w * 0.34, size * 2.2), size * 1.6, light.fade(0.10 + 0.04 * breath));
            orb(p, vec2(c.x, c.y + size * 0.95), vec2(w * 0.42, size * 0.10), size * 0.5, glow.lerp(WHITE, 0.4).fade(0.42 + 0.16 * breath));
        }
        LyricFx::Embers => {
            let warm = Color::hex(0xff8a3c);
            orb(p, vec2(c.x, area.bottom()), vec2(area.width() * 0.85, area.height() * 0.16), area.height() * 0.12, warm.lerp(glow, 0.3).fade(0.12 + 0.04 * (t * 1.8).sin()));
            for i in 0..46u32 {
                let life = fract(unit(i * 3 + 1) + t * (0.055 + 0.075 * unit(i * 7 + 3)));
                let drift = area.width() / 800.;
                let x = area.left() + area.width() * (0.08 + 0.84 * unit(i * 5 + 2)) + (t * 1.2 + i as f32 * 2.3 + life * 6.).sin() * (8. + 26. * life) * drift;
                let y = area.bottom() + 10. - life * (area.height() * 0.95);
                let s = (1.4 + 3.2 * unit(i * 11 + 5)) * (0.55 + 0.6 * life);
                let fade = (life * std::f32::consts::PI).sin();
                let flick = 0.7 + 0.3 * (t * (7. + 5. * unit(i * 13)) + i as f32).sin();
                let col = warm.lerp(Color::hex(0xff4a2a), unit(i * 17 + 1)).lerp(glow, 0.2);
                let a = fade * flick * (0.35 + 0.45 * unit(i * 19 + 7));
                if s > 2.4 {
                    orb(p, vec2(x, y), Vec2::splat(s * 2.8), s * 2.2, col.fade(a * 0.45));
                }
                p.fill(Rect::from_center_size(vec2(x, y), Vec2::splat(s)), Corner::Capsule, col.fade(a));
            }
        }
        LyricFx::Echo => {
            orb(p, c, vec2(area.width() * 0.45, area.height() * 0.3), area.height() * 0.2, glow.fade(0.05 + 0.05 * sing));
            let period = 1.9;
            let max_r = area.height() * 0.52;
            for k in 0..4 {
                let phase = fract(t / period + k as f32 / 4.);
                let r = size * 0.7 + phase * max_r;
                let a = (1. - phase).powf(1.8) * 0.22;
                let start = t * 0.6 + k as f32 * 1.2;
                p.arc(c, r, 1.6, start, std::f32::consts::TAU * 0.86, glow.lerp(WHITE, 0.3).fade(a), glow.fade(0.));
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shimmer_runs_across_the_view() {
        let area = rect(100., 200., 800., 400.);
        let (a, half) = shower(area, 0.);
        let (b, _) = shower(area, 1.4);
        let (c, _) = shower(area, 2.1);
        assert!(a < b && b < c, "moves left to right: {a} {b} {c}");
        assert!(half > 0. && c - a > 700., "crosses the width: {} .. {}", a, c);
        // A point under the band is fully lit, one far from it is not.
        let layout = crate_layout("hello world");
        let start = center_of("hello world", &layout, 0);
        let near = shine_amount(&layout, 0., "hello world", 0, start, 40.);
        let far = shine_amount(&layout, 0., "hello world", 0, start + 400., 40.);
        assert!(near > 0.99, "{near}");
        assert_eq!(far, 0.);
    }

    fn crate_layout(text: &str) -> Rc<TextLayout> {
        // A layout through a headless context.
        let mut host = rust_glass::headless::Headless::new(8, 8, 1.).unwrap();
        let mut out = None;
        struct Demo<'a>(&'a str, &'a mut Option<Rc<TextLayout>>);
        impl App for Demo<'_> {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                region(ctx, "t", ctx.screen, |ui| {
                    let mut l = None;
                    ui.hidden(|ui| l = Some(ui.layout_text(self.0, &TextStyle::new(24.).weight(Weight::Bold))));
                    *self.1 = l;
                });
            }
        }
        let mut demo = Demo(text, &mut out);
        host.settle(&mut demo, 0.02);
        out.unwrap()
    }

    #[test]
    fn typewriter_lights_each_word_when_it_is_sung() {
        let line = lyrics::LyricLine { start_ms: 1000, words: "hello world".into(), ..Default::default() };
        let words = sung::words(&line, 1200);
        assert_eq!(words.len(), 2);
        let at = |now| typed_looks(&words, now).into_iter().map(|(_, s)| s.lit).collect::<Vec<_>>();
        let before = at(900);
        assert!(before.iter().all(|l| matches!(l, Lit::Part(v) if *v == 0.)));
        let first = at(1000);
        assert!(matches!(first[0], Lit::Part(v) if v == 1.) && matches!(first[1], Lit::Part(v) if v == 0.));
        let both = at(2000);
        assert!(both.iter().all(|l| matches!(l, Lit::Part(v) if *v == 1.)));
    }

    /// Every effect paints behind the lines, and each one paints its own picture. A PNG of the
    /// grid can be saved with `RUSTIFY_FX_PREVIEW`.
    #[test]
    fn every_effect_paints_a_backdrop_of_its_own() {
        const SIZE: (u32, u32) = (880, 480);
        const COLS: usize = 4;
        struct Demo;
        impl App for Demo {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let a = ctx.screen;
                ctx.background().fill(a, 0., Color::hex(0x101018));
                let (cw, ch) = (a.width() / COLS as f32, a.height() / 3.);
                for (i, (fx, _)) in LyricFx::ALL.into_iter().enumerate() {
                    let cell = rect(
                        a.left() + (i % COLS) as f32 * cw + 6.,
                        a.top() + (i / COLS) as f32 * ch + 6.,
                        cw - 12.,
                        ch - 12.,
                    );
                    region(ctx, ("fx", i), cell, |ui| {
                        backdrop(ui, cell, fx, 1.35, 0.5, true, 22.);
                    });
                }
            }
        }
        let mut demo = Demo;
        let mut host = rust_glass::headless::Headless::new(SIZE.0, SIZE.1, 1.).unwrap();
        host.settle(&mut demo, 0.05);
        let frame = host.pixels();
        if let Some(path) = std::env::var_os("RUSTIFY_FX_PREVIEW") {
            image::save_buffer(path, &frame, SIZE.0, SIZE.1, image::ColorType::Rgba8).unwrap();
        }
        let (cw, ch) = ((SIZE.0 / COLS as u32) as usize, (SIZE.1 / 3) as usize);
        // How far each cell's pixels are from the plain ground it was filled with.
        let mut marks: Vec<Vec<u8>> = Vec::new();
        for (i, (fx, name)) in LyricFx::ALL.into_iter().enumerate() {
            let (x0, y0) = ((i % COLS) * cw, (i / COLS) * ch);
            let mut changed = 0usize;
            let mut mark = Vec::new();
            for y in (y0 + 14..y0 + ch - 14).step_by(6) {
                for x in (x0 + 14..x0 + cw - 14).step_by(6) {
                    let at = (y * SIZE.0 as usize + x) * 4;
                    let off: i32 = (0..3).map(|c| (frame[at + c] as i32 - [0x10, 0x10, 0x18][c]).abs()).sum();
                    if off > 18 {
                        changed += 1;
                    }
                    mark.push((off > 18) as u8);
                }
            }
            if fx == LyricFx::Classic {
                assert_eq!(changed, 0, "the classic look draws nothing behind the lines");
            } else {
                assert!(changed > 12, "{name} should paint behind the lines, {changed} points changed");
                assert!(!marks.iter().any(|m| *m == mark), "{name} should look like no other");
            }
            marks.push(mark);
        }
    }

    #[test]
    fn the_typewriter_caret_is_one_after_the_last_word() {
        let line = lyrics::LyricLine { start_ms: 1000, words: "hello world".into(), ..Default::default() };
        let words = sung::words(&line, 1200);
        let layout = crate_layout("hello world");
        let first = layout.span(words[0].start, words[0].end).unwrap().1;
        let both = layout.span(words[1].start, words[1].end).unwrap().1;
        assert!(first < both && both <= layout.size.x + 0.5);
    }
}
