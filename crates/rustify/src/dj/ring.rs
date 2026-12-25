//! What DJ shows while it thinks: a ring that tumbles through space, with where it just was still
//! glowing behind it.

use super::*;
use std::f32::consts::{PI, TAU};

const SKY: Color = Color::hex(0x49cfff);
const DEEP: Color = Color::hex(0x2f7bff);
/// How many earlier places the trail has, and the time between two of them.
const TRAIL: (usize, f32) = (13, 0.04);
/// Tilt and turn it comes to rest with.
const REST: (f32, f32) = (0.95, 0.6);

/// Tilt and turn of the ring. The two speeds wander, so it hardly moves the same way twice.
fn pose(time: f32) -> (f32, f32) {
    let tilt = 2.2 * time + 0.75 * (0.91 * time).sin() + 0.6;
    let turn = 0.86 * time + 0.95 * (0.53 * time).sin();
    (tilt, turn)
}

/// The pose on its way to rest. The ring looks the same from behind, so it takes the short way.
fn settled(time: f32, rest: f32) -> (f32, f32) {
    let (tilt, turn) = pose(time);
    let near = |v: f32, to: f32, round: f32| to + ((v - to) / round).round() * round;
    (lerp(tilt, near(tilt, REST.0, PI), rest), lerp(turn, near(turn, REST.1, TAU), rest))
}

/// A point of the ring at `angle`: where it is seen, and how near it is, from -1 to 1.
fn point((tilt, turn): (f32, f32), angle: f32) -> (Vec2, f32) {
    let ((st, ct), (sp, cp), (sa, ca)) = (tilt.sin_cos(), turn.sin_cos(), angle.sin_cos());
    let near = -st * ca;
    // A little perspective tells the near side from the far one.
    let seen = vec2(ct * cp * ca - sp * sa, ct * sp * ca + cp * sa) * (4.2 / (4.2 - near));
    (seen, near)
}

/// Draws the ring `size` points wide. `rest` takes it from tumbling to standing still.
pub(super) fn ring(ui: &mut Ui, c: Vec2, size: f32, time: f32, rest: f32) {
    let still = ui.ctx.theme.reduce_motion;
    let (time, rest) = if still { (0., 1.) } else { (time, rest.clamp(0., 1.)) };
    let radius = size * 0.41;
    let width = (size * 0.085).max(1.5);
    let steps = (radius * TAU * ui.ctx.pixels_per_point / 1.6).clamp(36., 96.) as usize;
    let (count, apart) = TRAIL;
    // Strokes overlap at every joint. This is what one of them needs for the sum to be even.
    let over = 1. + width / (radius * TAU / steps as f32);
    let mut p = ui.painter();
    if rest < 1. {
        let halo = Rect::from_center_size(c, Vec2::splat(size * 0.62));
        p.shadow(halo, Corner::Capsule, size * 0.3, SKY.fade(0.17 * (1. - rest)));
    }
    let mut draw = |pose: (f32, f32), time: f32, k: f32| {
        // `k` is 0 for the ring itself and grows to 1 at the end of its trail.
        let alpha = if k > 0. { 1. - (1. - 0.42 * (1. - k).powf(1.35) * (1. - rest)).powf(1. / over) } else { 1. };
        if alpha <= 0.002 {
            return;
        }
        // It also floats around its place a little, so that the trail shows from every side.
        let c = c + vec2((1.7 * time).sin(), (2.3 * time).cos()) * (0.05 * size * (1. - rest));
        let mut last = point(pose, 0.).0;
        for n in 1..=steps {
            let angle = n as f32 * TAU / steps as f32;
            let (next, near) = point(pose, angle);
            let light = 0.5 + 0.5 * (angle + 1.7 * time).sin();
            let color = MINT.lerp(SKY, light).lerp(DEEP, 0.5 * k);
            // The far side lies in the shade.
            let color = color.lerp(DEEP, 0.42 * (0.5 - 0.5 * near)).lerp(Color::WHITE, 0.3 * light * near.max(0.) * (1. - k));
            p.line(c + last * radius, c + next * radius, width * (1. + 0.26 * near) * (1. - 0.3 * k), color.fade(alpha));
            last = next;
        }
    };
    if rest < 1. {
        for n in (1..=count).rev() {
            let past = time - n as f32 * apart;
            draw(settled(past, rest), past, n as f32 / (count + 1) as f32);
        }
    }
    draw(settled(time, rest), time, 0.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_tumbles_smoothly_and_never_the_same_way() {
        let facing = |time: f32| {
            let (tilt, turn) = pose(time);
            [tilt.sin() * turn.cos(), tilt.sin() * turn.sin(), tilt.cos()]
        };
        let apart = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
        let steps: Vec<f32> = (0..1800).map(|n| apart(facing(n as f32 / 60.), facing((n + 1) as f32 / 60.))).collect();
        assert!(steps.iter().all(|s| (0.008..0.07).contains(s)), "neither stops nor jumps");
        let round = |from: f32| (0..60).map(|n| apart(facing(from + n as f32 / 20.), facing(n as f32 / 20.))).fold(0f32, f32::max);
        assert!((2..9).all(|n| round(n as f32 * 3.3) > 0.4));
    }

    #[test]
    fn it_stays_in_its_place_and_comes_to_rest() {
        for n in 0..600 {
            let time = n as f32 / 20.;
            for k in 0..24 {
                let (at, near) = point(pose(time), k as f32 * TAU / 24.);
                assert!(at.length() <= 1.32 && near.abs() <= 1.);
            }
            let (tilt, turn) = settled(time, 1.);
            let (at, _) = point((tilt, turn), 0.8);
            let (rest, _) = point(REST, 0.8);
            let (behind, _) = point(REST, 0.8 + PI);
            let mirrored = point((REST.0 + PI, REST.1), 0.8).0;
            assert!([rest, behind, mirrored].iter().any(|p| (at - *p).length() < 0.02), "{time}: {at:?}");
            let (from, _) = (pose(time), ());
            assert!((from.0 - tilt).abs() <= PI * 0.5 + 0.01 && (from.1 - turn).abs() <= PI + 0.01, "the short way");
        }
    }
}
