//! How a song is played: slower or faster than it was made, with the pitch going along as on a
//! turntable, and in what room.

/// How far from normal a song can be played.
pub const SPEEDS: std::ops::RangeInclusive<f32> = 0.5..=1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sound {
    /// 1 is the song as it was made.
    pub speed: f32,
    /// How much of the room is heard, from 0 to 1.
    pub hall: f32,
}
impl Default for Sound {
    fn default() -> Self {
        Self { speed: 1., hall: 0. }
    }
}
impl Sound {
    /// Settings can come from a file, where anything may stand.
    pub fn clean(self) -> Self {
        let speed = if self.speed.is_finite() { self.speed.clamp(*SPEEDS.start(), *SPEEDS.end()) } else { 1. };
        let hall = if self.hall.is_finite() { self.hall.clamp(0., 1.) } else { 0. };
        Self { speed, hall }
    }
    /// How many frames of an output of `rate` one second of the song takes.
    pub(crate) fn clock(self, rate: u32) -> u32 {
        ((f64::from(rate) / f64::from(self.clean().speed)).round() as u32).max(1)
    }
}

/// How often the echoes come back, in frames at 44.1 kHz. No two have a common divisor worth
/// hearing, or the room would ring like a pipe.
const ECHOES: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const BLURS: [usize; 4] = [556, 441, 341, 225];
/// The right wall is this much further away, which makes the room wide.
const WIDER: usize = 23;
/// What is left of an echo when it comes back, and how much duller it is.
const KEEP: f32 = 0.86;
const DULL: f32 = 0.3;
/// The room is as loud as the song at a `hall` of 1.
const LOUD: f32 = 0.21;
/// Bass in the room turns to mud.
const BASS_HZ: f32 = 150.;

/// A ring of samples read as far back as it is long.
struct Line {
    data: Vec<f32>,
    at: usize,
}
impl Line {
    fn new(frames: usize, rate: f32) -> Self {
        Self { data: vec![0.; ((frames as f32 * rate / 44_100.) as usize).max(1)], at: 0 }
    }
    fn oldest(&self) -> f32 {
        self.data[self.at]
    }
    fn put(&mut self, x: f32) {
        // What has died away must not go on as numbers too small for the processor to be quick with.
        self.data[self.at] = if x.abs() < 1e-15 { 0. } else { x };
        self.at = if self.at + 1 == self.data.len() { 0 } else { self.at + 1 };
    }
}

struct Wall {
    echoes: [(Line, f32); 8],
    blurs: [Line; 4],
}
impl Wall {
    fn new(rate: f32, wider: usize) -> Self {
        Self {
            echoes: ECHOES.map(|n| (Line::new(n + wider, rate), 0.)),
            blurs: BLURS.map(|n| Line::new(n + wider, rate)),
        }
    }
    fn hear(&mut self, x: f32) -> f32 {
        let mut sum = 0.;
        for (line, dull) in &mut self.echoes {
            let back = line.oldest();
            *dull = back + (*dull - back) * DULL;
            line.put(x + *dull * KEEP);
            sum += back
        }
        for line in &mut self.blurs {
            let back = line.oldest();
            let into = sum + back * 0.5;
            line.put(into);
            sum = back - into * 0.5
        }
        sum
    }
    fn clear(&mut self) {
        for (line, dull) in &mut self.echoes {
            line.data.fill(0.);
            *dull = 0.
        }
        self.blurs.iter_mut().for_each(|line| line.data.fill(0.))
    }
}

/// The room a song plays in. Has nothing to do with the effects of the equalizer, which are only
/// heard while that is on.
pub(crate) struct Hall {
    walls: [Wall; 2],
    amount: f32,
    step: f32,
    bass: f32,
    cut: f32,
}
impl Hall {
    pub(crate) fn new(rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        Self {
            walls: [Wall::new(rate, 0), Wall::new(rate, WIDER)],
            amount: 0.,
            // All of it in a quarter of a second.
            step: 4. / rate,
            bass: 0.,
            cut: 1. - (-std::f32::consts::TAU * BASS_HZ / rate).exp(),
        }
    }
    /// Adds the room to one frame of the song, going over to `amount` of it little by little.
    pub(crate) fn frame(&mut self, frame: &mut [f32], amount: f32) {
        if self.amount == 0. && amount == 0. {
            return;
        }
        self.amount += (amount - self.amount).clamp(-self.step, self.step);
        if self.amount == 0. {
            self.bass = 0.;
            self.walls.iter_mut().for_each(Wall::clear);
            return;
        }
        let dry = (frame[0] + frame[frame.len().min(2) - 1]) * 0.5;
        self.bass += (dry - self.bass) * self.cut;
        let into = (dry - self.bass) * LOUD;
        let [left, right] = &mut self.walls;
        let heard = [left.hear(into), right.hear(into)];
        // The two together are as loud as the song alone was.
        let level = (1. + self.amount * self.amount).sqrt().recip();
        for (c, x) in frame.iter_mut().enumerate() {
            *x = (*x + heard[c % 2] * self.amount) * level
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn noise(n: usize) -> impl Iterator<Item = f32> {
        let mut seed = 1u32;
        (0..n).map(move |_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed as i32 as f32 / i32::MAX as f32 * 0.5
        })
    }
    fn level(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn a_song_without_a_room_is_left_alone() {
        let mut hall = Hall::new(RATE);
        for x in noise(5000) {
            let mut frame = [x, -x];
            hall.frame(&mut frame, 0.);
            assert_eq!(frame, [x, -x]);
        }
    }

    #[test]
    fn the_room_dies_away_after_the_song_and_is_no_louder_than_it() {
        let mut hall = Hall::new(RATE);
        let secs = RATE as usize;
        let song: Vec<f32> = noise(secs * 3).chain(std::iter::repeat_n(0., secs * 12)).collect();
        let heard: Vec<[f32; 2]> = song.iter().map(|&x| {
            let mut frame = [x, x];
            hall.frame(&mut frame, 1.);
            frame
        }).collect();
        let left: Vec<f32> = heard.iter().map(|f| f[0]).collect();
        let (dry, wet) = (level(&song[secs * 2..secs * 3]), level(&left[secs * 2..secs * 3]));
        assert!((wet / dry - 1.).abs() < 0.2, "{wet} for {dry}");
        let tail = level(&left[secs * 3 + 2000..secs * 3 + 6000]);
        assert!(tail > dry * 0.15, "it goes on after the song: {tail} for {dry}");
        assert!(level(&left[secs * 6..secs * 6 + 4000]) < dry * 0.01, "and not for long");
        assert!(left[secs * 14..].iter().all(|x| *x == 0.), "to silence in the end");
        let apart = heard[secs * 3 + 2000..secs * 3 + 6000].iter().map(|f| f[0] - f[1]).collect::<Vec<_>>();
        assert!(level(&apart) > tail * 0.5, "the two sides are not the same");
    }

    #[test]
    fn a_room_comes_and_goes_without_a_click() {
        let mut hall = Hall::new(RATE);
        let tone = |n: usize| (n as f32 * std::f32::consts::TAU * 220. / RATE as f32).sin() * 0.5;
        let heard: Vec<f32> = (0..RATE as usize * 2).map(|n| {
            let mut frame = [tone(n)];
            hall.frame(&mut frame, if (10_000..50_000).contains(&n) { 0.8 } else { 0. });
            frame[0]
        }).collect();
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.04, "a jump of {jump}, and the tone itself makes steps of 0.016");
        assert_eq!(*heard.last().unwrap(), tone(RATE as usize * 2 - 1), "after that the song is untouched");
    }

    #[test]
    fn nonsense_in_the_settings_plays_as_it_can() {
        assert_eq!(Sound { speed: f32::NAN, hall: f32::INFINITY }.clean(), Sound::default());
        assert_eq!(Sound { speed: 9., hall: -1. }.clean(), Sound { speed: 1.5, hall: 0. });
        assert_eq!(Sound { speed: 0.5, hall: 0. }.clock(RATE), 88_200);
        assert_eq!(Sound::default().clock(RATE), RATE);
    }
}
