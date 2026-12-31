//! How loud a song is as a listener hears it, so that one after another can play equally loud.
//!
//! Measured the way ITU-R BS.1770 tells, but only in pieces from all over the song: that is as good
//! as all of it to the ear, and is done before the song begins.

use crate::eq::{Biquad, State};
use crate::StreamDecoder;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

/// What every song is brought to, in LUFS. The same as Spotify's own apps.
const TARGET: f32 = -14.;
/// What a song is multiplied with until it is known how loud it is. Most are made too loud.
const USUAL: f32 = 0.56;
/// How long a piece is and how often one is taken, in seconds. The pieces of a long recording are
/// further apart.
const PIECE: u64 = 3;
const EVERY: u64 = 15;
const PIECES: u64 = 20;

/// The two filters that make a meter hear like an ear.
struct Ear {
    filters: [Biquad; 2],
    states: [[State; 2]; 2],
}
impl Ear {
    fn new(rate: u32) -> Self {
        let turn = |hz: f64, q: f64| {
            let k = (std::f64::consts::PI * hz / f64::from(rate)).tan();
            (k, k / q, 1. + k / q + k * k)
        };
        // The head in front of the ears lifts the highs.
        let (k, kq, a0) = turn(1_681.974_450_955_533, 0.707_175_236_955_419_6);
        let high = 10f64.powf(3.999_843_853_973_347 / 20.);
        let mid = high.powf(0.499_666_774_154_541_6);
        let head = Biquad::new(
            [(high + mid * kq + k * k) / a0, 2. * (k * k - high) / a0, (high - mid * kq + k * k) / a0],
            [2. * (k * k - 1.) / a0, (1. - kq + k * k) / a0],
        );
        // The lowest tones are hardly heard.
        let (k, kq, a0) = turn(38.135_470_876_024_44, 0.500_327_037_323_877_3);
        let lows = Biquad::new([1., -2., 1.], [2. * (k * k - 1.) / a0, (1. - kq + k * k) / a0]);
        Self { filters: [head, lows], states: Default::default() }
    }
    fn hear(&mut self, side: usize, x: f32) -> f64 {
        let [head, lows] = &mut self.states[side];
        lows.run(self.filters[1], head.run(self.filters[0], f64::from(x)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Loudness {
    lufs: f32,
    /// The highest sample.
    peak: f32,
}
impl Loudness {
    /// Of the parts of 0.4 seconds, by their power. Silence does not count, and neither do parts
    /// far below the rest.
    fn of_parts(parts: &[f64], peak: f32) -> Option<Self> {
        let mean = |least: f64| {
            let (sum, n) = parts.iter().filter(|p| **p > least).fold((0., 0u32), |(sum, n), p| (sum + p, n + 1));
            (n > 0).then(|| sum / f64::from(n))
        };
        // -70 LUFS, and 10 below the mean.
        let mean = mean(mean(10f64.powf((-70. + 0.691) / 10.))? * 0.1)?;
        Some(Self { lufs: (10. * mean.log10() - 0.691) as f32, peak })
    }
    fn measure(mut song: StreamDecoder, wanted: impl Fn() -> bool) -> Option<Self> {
        let (rate, channels) = (song.rate, song.channels);
        let every = (song.duration_ms / 1000 / PIECES).max(EVERY) * u64::from(rate);
        // A tenth of a second. Four of them are one part, and the next part begins one later.
        let step = rate as usize / 10;
        let (mut parts, mut peak) = (Vec::new(), 0f32);
        for piece in 0..PIECES {
            if !wanted() {
                return None;
            }
            if piece > 0 && !song.seek(piece * every).ok()? {
                break;
            }
            let mut ear = Ear::new(rate);
            let (mut steps, mut sum, mut n) = (Vec::with_capacity(PIECE as usize * 10), 0., 0);
            'piece: loop {
                for frame in song.samples().chunks_exact(channels) {
                    // What has one channel plays on both sides, and of more only two are played.
                    for side in 0..2 {
                        let x = frame[side % channels];
                        peak = peak.max(x.abs());
                        let y = ear.hear(side, x);
                        sum += y * y
                    }
                    n += 1;
                    if n == step {
                        steps.push(sum / step as f64);
                        (sum, n) = (0., 0);
                        if steps.len() == PIECE as usize * 10 {
                            break 'piece;
                        }
                    }
                }
                if !song.advance().ok()? {
                    break;
                }
            }
            parts.extend(steps.windows(4).map(|w| w.iter().sum::<f64>() / 4.))
        }
        Self::of_parts(&parts, peak)
    }
    /// A quiet song is lifted only as far as its peaks leave room.
    fn gain(self) -> f32 {
        let gain = 10f32.powf((TARGET - self.lufs) / 20.);
        gain.min((1. / self.peak).max(1.))
    }
}

/// What Spotify wrote about a song into the first page of its file. It is there before the rest of
/// the song is, but not measured the same way, so it stands only until [`Loudness`] is known.
fn told(head: &[u8]) -> Option<f32> {
    if !head.starts_with(b"OggS") || head.get(28..35).is_none_or(|h| h == b"\x01vorbis") {
        return None;
    }
    let number = |at: usize| Some(f32::from_le_bytes(head.get(at..at + 4)?.try_into().ok()?));
    let (db, peak) = (number(144)?, number(148)?);
    ((-30. ..=20.).contains(&db) && (0.01..=8.).contains(&peak)).then(|| 10f32.powf(db / 20.).min((1. / peak).max(1.)))
}

/// What one song is multiplied with to be as loud as the others.
pub(crate) struct Level {
    gain: AtomicU32,
    known: Mutex<bool>,
    changed: Condvar,
    /// The whole song is there, so it takes no time to find out.
    soon: bool,
}
impl Level {
    /// Finds out next to the caller. `head` is how the file begins, and `open` gives a reader of the
    /// whole song, or nothing once nobody wants to know any more.
    pub(crate) fn find(head: &[u8], soon: bool, open: impl FnOnce(&dyn Fn() -> bool) -> Option<StreamDecoder> + Send + 'static) -> Arc<Self> {
        let level = Arc::new(Self {
            gain: AtomicU32::new(told(head).unwrap_or(USUAL).to_bits()),
            known: Mutex::new(false),
            changed: Condvar::new(),
            soon,
        });
        let ours = Arc::downgrade(&level);
        // Without a thread the guess stays.
        let _ = thread::Builder::new().name("loudness".into()).spawn(move || {
            let wanted = || ours.strong_count() > 0;
            let loudness = open(&wanted).and_then(|song| Loudness::measure(song, wanted));
            let Some(level) = ours.upgrade() else { return };
            if let Some(loudness) = loudness {
                level.gain.store(loudness.gain().to_bits(), Ordering::Relaxed)
            }
            *level.known.lock().unwrap_or_else(|e| e.into_inner()) = true;
            level.changed.notify_all()
        });
        level
    }
    pub(crate) fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }
    /// Waits a moment for a song that can be known by then, so that it begins as loud as it goes on.
    pub(crate) fn wait(&self, most: Duration) {
        if self.soon {
            let known = self.known.lock().unwrap_or_else(|e| e.into_inner());
            drop(self.changed.wait_timeout_while(known, most, |known| !*known))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::clicks::wav;

    const RATE: u32 = 48_000;

    /// A tone as high as the one that meters are set with.
    fn tone(secs: u32, amp: impl Fn(u32) -> f32) -> Vec<f32> {
        (0..RATE * secs).flat_map(|i| [(i as f32 * 997. * std::f32::consts::TAU / RATE as f32).sin() * amp(i / RATE); 2]).collect()
    }
    fn heard(rate: u32, channels: u16, samples: Vec<f32>) -> Loudness {
        Loudness::measure(wav(rate, channels, samples.into_iter()), || true).unwrap()
    }
    fn near(a: f32, b: f32, by: f32) {
        assert!((a - b).abs() < by, "{a} is not {b}")
    }

    #[test]
    fn a_tone_is_as_loud_as_the_standard_says() {
        // The same on both sides is as many LUFS as its peak is dB.
        let twenty = heard(RATE, 2, tone(20, |_| 0.1));
        near(twenty.lufs, -20., 0.1);
        near(twenty.peak, 0.1, 0.001);
        // One channel is heard on both sides.
        near(heard(RATE, 1, tone(20, |_| 0.1).into_iter().step_by(2).collect()).lufs, -20., 0.1);
        near(heard(44_100, 2, tone(20, |_| 0.1)).lufs, -20., 0.3);
        // A rumble is hardly heard at all.
        let rumble = (0..RATE * 20).flat_map(|i| [(i as f32 * 25. * std::f32::consts::TAU / RATE as f32).sin() * 0.1; 2]).collect();
        assert!(heard(RATE, 2, rumble).lufs < -28.);
    }

    #[test]
    fn pieces_tell_about_the_whole_song() {
        // Loud and quiet by turns, with an end that hardly sounds and does not count.
        let song = |at: u32| if at >= 200 { 0.001 } else if at / 25 % 2 == 0 { 0.2 } else { 0.1 };
        let whole = 10. * ((0.04f32 + 0.01) * 0.5).log10();
        near(heard(RATE, 2, tone(240, song)).lufs, whole, 0.6);
        // Shorter than one piece, and nothing at all.
        near(heard(RATE, 2, tone(1, |_| 0.1)).lufs, -20., 0.1);
        assert_eq!(Loudness::measure(wav(RATE, 2, std::iter::repeat_n(0., 96_000)), || true), None);
    }

    /// What arrives while it plays is guessed first, and known once all of it is there.
    #[test]
    fn a_download_is_measured_when_it_is_over() {
        let audio = crate::GrowingAudio::in_memory();
        let song = include_bytes!("../testdata/sweep.flac");
        let (first, second) = song.split_at(song.len() * 4 / 5);
        audio.push(first).unwrap();
        let stream = StreamDecoder::growing(audio.clone()).unwrap();
        let level = stream.level.clone().unwrap();
        level.wait(Duration::from_secs(10));
        assert_eq!(level.gain(), USUAL);
        audio.push(second).unwrap();
        audio.finish();
        let known = level.known.lock().unwrap();
        drop(level.changed.wait_timeout_while(known, Duration::from_secs(10), |known| !*known).unwrap());
        // As one that was there from the start.
        let whole = StreamDecoder::growing(audio).unwrap().level.unwrap();
        whole.wait(Duration::from_secs(10));
        assert!(level.gain() != USUAL && level.gain() == whole.gain(), "{} {}", level.gain(), whole.gain())
    }

    #[test]
    fn nobody_measures_a_song_that_was_let_go() {
        let audio = crate::GrowingAudio::in_memory();
        audio.push(include_bytes!("../testdata/sweep.flac")).unwrap();
        let stream = StreamDecoder::growing(audio.clone()).unwrap();
        drop(stream);
        let start = std::time::Instant::now();
        while Arc::strong_count(&audio) > 1 {
            assert!(start.elapsed() < Duration::from_secs(10), "the download is still held");
            thread::sleep(Duration::from_millis(20))
        }
    }

    #[test]
    #[ignore = "tells how long it takes: cargo test --release level -- --ignored --nocapture"]
    fn how_long_it_takes() {
        for song in [&include_bytes!("../testdata/sweep.ogg")[..], include_bytes!("../testdata/sweep.flac")] {
            let start = std::time::Instant::now();
            let (mut secs, mut n) = (0, 0);
            while secs < 45_000 {
                let reader = StreamDecoder::audio(Arc::new(song.to_vec())).unwrap();
                secs += reader.duration_ms.min(PIECE * 1000);
                Loudness::measure(reader, || true);
                n += 1
            }
            println!("TIME {n} pieces, {:?} for 45 seconds of sound", start.elapsed())
        }
    }

    #[test]
    fn loud_songs_come_down_and_quiet_ones_up_to_their_peaks() {
        let gain = |lufs, peak| Loudness { lufs, peak }.gain();
        near(gain(-8., 1.), 0.501, 0.001);
        near(gain(-14., 1.), 1., 0.001);
        near(gain(-20., 0.25), 1.995, 0.001);
        near(gain(-20., 0.8), 1.25, 0.001);
        // One that is over the top already is not made louder, nor quieter than the others.
        near(gain(-20., 1.3), 1., 0.001);
        near(gain(-8., 1.3), 0.501, 0.001);
    }

    #[test]
    fn a_file_tells_only_what_makes_sense() {
        let head = |db: f32, peak: f32| {
            let mut head = b"OggS\0\x06".to_vec();
            head.resize(144, 0);
            head.extend(db.to_le_bytes());
            head.extend(peak.to_le_bytes());
            head
        };
        near(told(&head(-6., 1.)).unwrap(), 0.501, 0.001);
        near(told(&head(6., 0.8)).unwrap(), 1.25, 0.001);
        for (db, peak) in [(f32::NAN, 1.), (-300., 1.), (40., 1.), (0., 0.), (0., f32::INFINITY)] {
            assert_eq!(told(&head(db, peak)), None, "{db} {peak}")
        }
        assert_eq!(told(&head(-6., 1.)[..150]), None);
        assert_eq!(told(b"fLaC"), None);
        assert_eq!(told(include_bytes!("../testdata/sweep.ogg")), None)
    }
}
