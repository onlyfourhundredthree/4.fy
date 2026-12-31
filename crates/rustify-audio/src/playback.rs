use crate::eq::{EqRuntime, EqShared, EQ_BANDS};
use crate::level::Level;
use crate::mix::{Blend, Blender, Phrase, Tempo};
#[cfg(target_os = "linux")]
use crate::pulse;
use crate::sound::{Hall, Sound};
use crate::StreamDecoder;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(target_os = "linux")]
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const FADE_SECS: f32 = 0.12;
/// How long a song takes to become as loud as the others where that is found out, or wanted, while
/// it plays already.
const EVEN_SECS: f32 = 0.6;
/// How long the start of a song may wait to be as loud as the rest of it.
const EVEN_WAIT: Duration = Duration::from_millis(300);

/// On Windows cpal starts the output thread at normal priority unless its `realtime` feature is
/// on. Register it with MMCSS so heavy CPU or disk load cannot starve the callback.
#[cfg(target_os = "windows")]
mod mmcss {
    use std::ffi::c_void;

    #[link(name = "avrt")]
    extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut c_void;
        fn AvSetMmThreadPriority(handle: *mut c_void, priority: i32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }

    const PRO_AUDIO: [u16; 10] = [
        b'P' as u16, b'r' as u16, b'o' as u16, b' ' as u16, b'A' as u16,
        b'u' as u16, b'd' as u16, b'i' as u16, b'o' as u16, 0,
    ];
    const AUDIO: [u16; 6] = [b'A' as u16, b'u' as u16, b'd' as u16, b'i' as u16, b'o' as u16, 0];

    fn register(task: &[u16]) -> *mut c_void {
        let mut index = 0u32;
        unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) }
    }

    /// Callback-thread MMCSS registration. "Pro Audio" puts the callback in the
    /// High scheduling category above foreground games; "Audio" is the fallback.
    pub struct Boost {
        handle: *mut c_void,
        attempts: u32,
    }
    // The handle is only touched on the callback thread owning this Boost.
    unsafe impl Send for Boost {}

    impl Boost {
        pub fn new() -> Self {
            Self { handle: std::ptr::null_mut(), attempts: 0 }
        }

        pub fn ensure(&mut self) {
            if !self.handle.is_null() || self.attempts >= 64 {
                return;
            }
            self.attempts += 1;
            let mut handle = register(&PRO_AUDIO);
            if handle.is_null() {
                handle = register(&AUDIO);
            }
            if !handle.is_null() {
                self.handle = handle;
                // AVRT_PRIORITY_CRITICAL keeps the callback above ordinary work.
                unsafe { AvSetMmThreadPriority(handle, 2); }
            }
        }
    }

    /// Decode/resample worker: keep it ahead of ordinary background load. Its
    /// MMCSS registration lasts for the worker thread's lifetime.
    pub fn boost_stream_worker() {
        let handle = register(&AUDIO);
        if handle.is_null() {
            unsafe { SetThreadPriority(GetCurrentThread(), 2); } // THREAD_PRIORITY_HIGHEST
        } else {
            unsafe { AvSetMmThreadPriority(handle, 2); }
        }
    }
}

/// Hides a cut in the sound, as after a seek or when the decoder was late: what was heard last dies
/// away while the rest fades in from silence. A jump between the two would click.
struct Splice {
    last: Vec<f32>,
    rest: Vec<f32>,
    decay: f32,
}
impl Splice {
    fn new(channels: usize, rate: u32) -> Self {
        let silence = vec![0.; channels];
        let decay = (-1. / (0.004 * rate.max(1) as f32)).exp();
        Self { last: silence.clone(), rest: silence, decay }
    }
    fn cut(&mut self) {
        self.rest.copy_from_slice(&self.last)
    }
    /// Cancel only the discontinuity at a live edit, without ducking the music.
    fn join(&mut self, frame: &[f32]) {
        for ((rest, last), x) in self.rest.iter_mut().zip(&self.last).zip(frame) {
            *rest = last - x;
        }
    }
    fn frame(&mut self, frame: &mut [f32]) {
        for ((x, rest), last) in frame.iter_mut().zip(&mut self.rest).zip(&mut self.last) {
            *x += *rest;
            *rest *= self.decay;
            *last = *x
        }
    }
    /// Nothing to play, so only what still dies away.
    fn silence(&mut self, output: &mut [f32]) {
        output.fill(0.);
        output.chunks_exact_mut(self.last.len()).for_each(|frame| self.frame(frame))
    }
}

pub struct Player {
    inner: PlayerInner,
    lost: Arc<AtomicBool>,
}

enum PlayerInner {
    Full(FullInner),
    Stream(StreamInner),
}

struct FullInner {
    stream: Stream,
    out_rate: u32,
    src_frames: u64,
    src_rate: u32,
    position: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    gain: Arc<AtomicU32>,
    eq: Arc<EqShared>,
}

/// Fixed-capacity ring for decoded samples. Reading never shifts the rest of
/// the queue, keeping the audio callback O(chunk) and allocation-free.
struct SampleRing {
    data: Vec<f32>,
    head: usize,
    len: usize,
}
impl SampleRing {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            data: vec![0.; capacity.max(1)],
            head: 0,
            len: 0,
        }
    }
    fn len(&self) -> usize {
        self.len
    }
    fn is_empty(&self) -> bool {
        self.len == 0
    }
    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
    fn push(&mut self, samples: &[f32]) {
        let cap = self.data.len();
        let n = samples.len().min(cap - self.len);
        if n == 0 {
            return;
        }
        let start = (self.head + self.len) % cap;
        let first = (cap - start).min(n);
        self.data[start..start + first].copy_from_slice(&samples[..first]);
        let rest = n - first;
        if rest > 0 {
            self.data[..rest].copy_from_slice(&samples[first..first + rest]);
        }
        self.len += n;
    }
    fn take(&mut self, out: &mut [f32]) -> usize {
        let cap = self.data.len();
        let n = out.len().min(self.len);
        if n == 0 {
            return 0;
        }
        let first = (cap - self.head).min(n);
        out[..first].copy_from_slice(&self.data[self.head..self.head + first]);
        let rest = n - first;
        if rest > 0 {
            out[first..first + rest].copy_from_slice(&self.data[..rest]);
        }
        self.head = (self.head + n) % cap;
        self.len -= n;
        n
    }
}

struct StreamQueue {
    samples: SampleRing,
    eof: bool,
    error: Option<String>,
    generation: u64,
    /// How many frames of the output a second of the song takes. Its rate, unless the song is
    /// slowed or sped up. Every place in a song is counted in these.
    clock: u32,
    tempo: Tempo,
    /// Frames since `tempo` began.
    played: u64,
    /// What the song is multiplied with now. `None` before its first frame.
    even: Option<f32>,
    /// While a seek for a live timing edit is decoding, keep the old audio audible.
    retiming: bool,
    joined: bool,
    /// Dry audio from the start of the overlap. Owned by the outgoing song so
    /// its worker can rebuild it after a drag and release it after handover.
    phrase: Option<Phrase>,
    rebuild: Option<(u64, u64)>,
    stop: bool,
}
impl StreamQueue {
    fn cue(&mut self, tempo: Tempo, live: bool) {
        self.retiming = live;
        self.rebuild = None;
        if !self.retiming {
            self.samples.clear();
        }
        self.tempo = tempo;
        self.played = 0;
        self.eof = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
    }
    /// The decoder has to catch up. At the end of a song there is nothing to wait for.
    fn is_late(&self) -> bool {
        self.samples.is_empty() && !self.eof
    }
    /// Brings `out` to `gain`, which is reached only slowly when it is a new one.
    fn even_out(&mut self, out: &mut [f32], channels: usize, gain: f32, glide: f32) {
        let now = self.even.get_or_insert(gain);
        if *now == 1. && gain == 1. {
            return;
        }
        for frame in out.chunks_exact_mut(channels) {
            *now += (gain - *now) * glide;
            if (gain - *now).abs() < 1e-4 {
                *now = gain
            }
            frame.iter_mut().for_each(|x| *x *= *now)
        }
    }
    /// Enough is there to start a blend.
    fn is_ready(&self) -> bool {
        self.error.is_none()
            && (self.samples.len() >= self.samples.data.len() / 4 || self.eof && !self.samples.is_empty())
    }
}

/// A song on its way to the output. Its decoder thread is the last to let go of it, so the callback
/// never has to free one.
struct Song {
    queue: Mutex<StreamQueue>,
    wake: Condvar,
    duration_ms: u64,
    /// What makes it as loud as other songs, where that can be known.
    level: Option<Arc<Level>>,
}
impl Song {
    /// Two seconds of room.
    fn new(rate: u32, channels: usize, duration_ms: u64) -> Self {
        Self {
            queue: Mutex::new(StreamQueue {
                samples: SampleRing::with_capacity((rate as usize * 2).max(1) * channels),
                eof: false,
                error: None,
                generation: 0,
                clock: rate.max(1),
                tempo: Tempo::normal(0),
                played: 0,
                even: None,
                retiming: false,
                joined: false,
                phrase: None,
                rebuild: None,
                stop: false,
            }),
            wake: Condvar::new(),
            duration_ms,
            level: None,
        }
    }
    /// What the song is to be multiplied with, if all are to be equally loud.
    fn gain(&self, even: bool) -> f32 {
        self.level.as_ref().filter(|_| even).map_or(1., |level| level.gain())
    }
    fn take(&self, q: &mut StreamQueue, out: &mut [f32], channels: usize) -> usize {
        let low = q.samples.data.len() * 3 / 4;
        let before = q.samples.len();
        let count = q.samples.take(out);
        q.played += (count / channels) as u64;
        if before > low && q.samples.len() <= low {
            self.wake.notify_one();
        }
        count
    }
    fn stop(&self) {
        if let Ok(mut q) = self.queue.lock() {
            q.stop = true;
            self.wake.notify_one();
        }
    }
}

/// The song that is mixed in next. Counted in frames of the clock.
struct Next {
    song: Arc<Song>,
    blend: Blend,
    leave: u64,
    length: u64,
    /// Frames of the blend that were played. 0 while it has not begun.
    at: u64,
    /// An audition may start directly on the first blended frame.
    wait_for_input: bool,
    /// Keep both clocks advancing while "No transition" is still a draft.
    bypassed: bool,
}

/// What the callback plays.
struct Mix {
    channels: usize,
    /// That of every song in it, see [`StreamQueue::clock`].
    clock: u32,
    song: Arc<Song>,
    next: Option<Next>,
    /// Counts the times a blend handed over to the incoming song.
    handovers: u64,
    /// Counts the seeks.
    cuts: u64,
    /// Changes to the sounding transition, distinct from a transport seek.
    edits: u64,
    reset_filters: bool,
    /// Every song plays equally loud, and what part of the way there one goes with each frame.
    even: bool,
    glide: f32,
}
impl Mix {
    fn new(song: Arc<Song>, channels: usize) -> Self {
        let clock = song.queue.lock().map_or(1, |q| q.clock);
        Self { channels, clock, song, next: None, handovers: 0, cuts: 0, edits: 0, reset_filters: false, even: false, glide: 1. }
    }
    fn is_mixing(&self) -> bool {
        self.next.as_ref().is_some_and(|next| next.at > 0)
    }
    /// The song a listener would name: the incoming one as soon as it starts playing over the
    /// outgoing one, while the tail of the outgoing one still sounds underneath.
    fn shown(&self) -> &Arc<Song> {
        match &self.next {
            Some(next) if next.at > 0 => &next.song,
            _ => &self.song,
        }
    }
    fn position(&self) -> u64 {
        self.shown().queue.lock().map_or(0, |q| q.tempo.position(q.played) as u64)
    }
    /// A place in microseconds, which mean the same at every speed.
    fn micros(&self, frames: u64) -> u64 {
        frames * 1_000_000 / u64::from(self.clock)
    }
    fn frames(&self, ms: u64) -> u64 {
        ms * u64::from(self.clock) / 1000
    }
    /// The echo of a transition is told in time of the songs, and is made in time of the output.
    fn in_beat(&self, blend: Blend, rate: u32) -> Blend {
        let ms = u64::from(blend.echo_ms) * u64::from(self.clock) / u64::from(rate.max(1));
        Blend { echo_ms: ms as u32, ..blend }
    }
    fn is_over(&self) -> bool {
        !self.is_mixing() && self.song.queue.lock().is_ok_and(|q| q.eof && q.samples.is_empty())
    }
    /// Writes what comes next. Returns less than asked when a decoder is late or the music is over.
    fn fill(&mut self, out: &mut [f32], blender: &mut Blender) -> usize {
        if std::mem::take(&mut self.reset_filters) {
            blender.reset_filters();
        }
        let (channels, glide) = (self.channels, self.glide);
        let mut done = 0;
        while done < out.len() {
            let out = &mut out[done..];
            let mut count = out.len();
            let Ok(mut q) = self.song.queue.lock() else { break };
            if std::mem::take(&mut q.joined) {
                self.edits += 1;
            }
            if let Some(next) = &mut self.next {
                let Ok(mut n) = next.song.queue.lock() else { break };
                if std::mem::take(&mut n.joined) {
                    self.edits += 1;
                }
                let past = q.tempo.position(q.played) - next.leave as f64;
                if next.at == 0 && next.wait_for_input && past >= 0. && !n.is_ready() {
                    break;
                }
                // After a seek to somewhere behind it, the chance is gone.
                if next.at > 0 || (0. ..2.).contains(&past) && n.is_ready() {
                    if next.at == 0 {
                        blender.begin();
                    }
                    let before = next.at;
                    let gains = [&self.song, &next.song].map(|song| song.gain(self.even));
                    for frame in out.chunks_exact_mut(channels).take((next.length - before) as usize) {
                        // One that waits alone would lose the beat of the other.
                        if q.is_late() || n.is_late() {
                            break;
                        }
                        if self.song.take(&mut q, &mut blender.from, channels) == 0 {
                            blender.die_away(true);
                        }
                        if next.song.take(&mut n, &mut blender.to, channels) == 0 {
                            blender.die_away(false);
                        }
                        if let Some(phrase) = &mut q.phrase {
                            phrase.apply(&next.blend, next.at, next.length, &mut blender.from);
                        }
                        q.even_out(&mut blender.from, channels, gains[0], glide);
                        n.even_out(&mut blender.to, channels, gains[1], glide);
                        blender.mix(&next.blend, next.at, next.length, frame);
                        if next.bypassed {
                            frame.copy_from_slice(&blender.to);
                        }
                        next.at += 1;
                    }
                    self.handovers += (before == 0 && next.at > 0) as u64;
                    done += (next.at - before) as usize * channels;
                    if next.at == before {
                        break;
                    }
                    if next.at == next.length {
                        drop((q, n));
                        let song = self.next.take().map(|next| next.song);
                        if let Some(song) = song {
                            std::mem::replace(&mut self.song, song).stop();
                        }
                    }
                    continue;
                }
                if past < 0. {
                    count = q.tempo.frames_until(q.played, next.leave as f64, count / channels) * channels;
                }
            }
            let got = self.song.take(&mut q, &mut out[..count], channels);
            if got == 0 {
                break;
            }
            q.even_out(&mut out[..got], channels, self.song.gain(self.even), glide);
            done += got;
        }
        done
    }
    /// Goes on with the shown song at another place. That ends a blend, and one to come stays.
    fn seek(&mut self, target: u64) -> Result<(), String> {
        self.cuts += 1;
        if let Some(next) = self.next.take_if(|next| next.at > 0) {
            std::mem::replace(&mut self.song, next.song).stop();
        }
        let mut q = self.song.queue.lock().map_err(|_| "audio queue unavailable")?;
        q.cue(Tempo::normal(target), false);
        self.song.wake.notify_one();
        Ok(())
    }
}

struct StreamShared {
    mix: Mutex<Mix>,
    /// Microseconds of the song.
    position_out: AtomicU64,
    handovers: AtomicU64,
    mixing: AtomicBool,
    playing: AtomicBool,
    finished: AtomicBool,
    volume: AtomicU32,
    gain: AtomicU32,
    /// How much of the room is wanted.
    hall: AtomicU32,
    eq: Arc<EqShared>,
}

struct StreamInner {
    stream: Stream,
    shared: Arc<StreamShared>,
    out_rate: u32,
    seen_handovers: AtomicU64,
}

impl Drop for StreamInner {
    fn drop(&mut self) {
        if let Ok(mix) = self.shared.mix.lock() {
            mix.song.stop();
            if let Some(next) = &mix.next {
                next.song.stop();
            }
        }
    }
}

fn run_stream_producer(
    mut reader: StreamDecoder,
    song: Arc<Song>,
    out_rate: u32,
    out_channels: u16,
) {
    #[cfg(all(target_os = "windows", not(test)))]
    mmcss::boost_stream_worker();
    let src_rate = reader.rate as u64;
    let src_ch = reader.channels;
    let dst_ch = out_channels as usize;
    // Two seconds absorb CPU/disk stalls; refill in short slices so the queue
    // lock is never held across a large copy.
    let limit = (out_rate as usize * 2).max(1) * dst_ch;
    let max_chunk = (out_rate as usize / 10).max(1) * dst_ch;
    let mut clock = song.queue.lock().unwrap().clock;
    // Fractions of a source frame are counted this finely, so the speed can change a little at a time.
    let mut one = u64::from(clock) << 16;
    let mut generation = 0;
    let mut tempo = Tempo::normal(0);
    let mut made = 0;
    let mut phase = 0;
    let mut buf = Vec::new();
    let mut chunk = Vec::with_capacity(max_chunk);
    let mut packet = Ok(true);
    let mut staged = None;
    let mut phrase = None;
    let mut rebuilding = false;
    loop {
        let mut q = song.queue.lock().unwrap();
        while !q.stop && generation == q.generation && !q.retiming && (q.samples.len() >= limit || q.eof) {
            q = song.wake.wait(q).unwrap();
        }
        if q.stop {
            break;
        }
        let current = q.generation;
        let wanted = (q.tempo, q.clock);
        let retiming = q.retiming;
        let rebuild = q.rebuild;
        let space = if retiming { max_chunk } else { (limit - q.samples.len()).min(max_chunk) };
        drop(q);
        if current != generation {
            generation = current;
            (tempo, clock) = wanted;
            one = u64::from(clock) << 16;
            made = 0;
            buf.clear();
            phase = 0;
            if retiming {
                staged.get_or_insert_with(|| SampleRing::with_capacity(limit)).clear();
            }
            phrase = rebuild.map(|(_, period)| Phrase::new(clock, dst_ch, period));
            rebuilding = phrase.is_some();
            let from = rebuild.map_or(tempo.from, |(leave, _)| leave);
            packet = reader.seek(from.saturating_mul(src_rate) / u64::from(clock));
        }
        // Carry the last source frame and fractional phase across packet boundaries.
        // Decode and resample outside the callback's queue lock.
        if matches!(packet, Ok(true)) && phase / one + 1 >= (buf.len() / src_ch) as u64 {
            buf.extend_from_slice(reader.samples());
            packet = reader.advance();
        }
        let ready = matches!(packet, Ok(true));
        chunk.clear();
        let frames = buf.len() / src_ch;
        while chunk.len() < space {
            let i = (phase / one) as usize;
            if i >= frames || (ready && i + 1 == frames) {
                break;
            }
            let frac = (phase % one) as f32 / one as f32;
            for c in 0..dst_ch {
                let sc = c % src_ch;
                let a = buf[i * src_ch + sc];
                let b = buf[(i + 1).min(frames - 1) * src_ch + sc];
                chunk.push(a + (b - a) * frac);
            }
            phase += ((src_rate << 16) as f64 * tempo.speed(made)) as u64;
            made += 1;
        }
        let used = (phase / one).min(frames as u64);
        phase -= used * one;
        buf.drain(..used as usize * src_ch);
        if rebuilding {
            if let Some(phrase) = &mut phrase {
                phrase.write(made as usize * dst_ch - chunk.len(), &chunk);
                if made < phrase.frames(dst_ch) && (ready || !buf.is_empty()) {
                    continue;
                }
            }
            // The ring still plays the previous loop. Cue the unlooped lane on
            // its original clock so switching looping off is instantaneous.
            rebuilding = false;
            made = 0;
            buf.clear();
            phase = 0;
            packet = reader.seek(tempo.from.saturating_mul(src_rate) / u64::from(clock));
            continue;
        }
        let mut q = song.queue.lock().unwrap();
        if generation == q.generation {
            if let Some(ring) = staged.as_mut().filter(|_| q.retiming) {
                // Discard the frames that elapsed while seeking. Both lanes
                // stay on the same clock, including across rapid drags.
                let skip = q.played.saturating_sub(made - (chunk.len() / dst_ch) as u64) as usize;
                let skip = skip.min(chunk.len() / dst_ch) * dst_ch;
                ring.push(&chunk[skip..]);
                let keep = made.saturating_sub(q.played) as usize * dst_ch;
                if ring.len() > keep {
                    let discard = ring.len() - keep;
                    ring.head = (ring.head + discard) % ring.data.len();
                    ring.len = keep;
                }
                if ring.len() >= max_chunk || !ready && buf.is_empty() {
                    std::mem::swap(ring, &mut q.samples);
                    if q.rebuild.take().is_some() {
                        std::mem::swap(&mut q.phrase, &mut phrase);
                    }
                    q.retiming = false;
                    q.joined = true;
                }
            } else {
                q.samples.push(&chunk);
            }
            if !ready && buf.is_empty() {
                // Stay asleep at EOF so repeat-one can seek back to the start.
                q.error = packet.as_ref().err().cloned();
                q.eof = true;
            }
        }
        drop(q);
        if !retiming {
            phrase = None;
        }
    }
    drop(reader);
    while Arc::strong_count(&song) > 1 {
        thread::sleep(Duration::from_millis(10));
    }
}

/// Errors after which the callback is never run again. The others (a short
/// underrun, an automatic reroute, no realtime priority) leave the stream alive.
fn ends_stream(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind::*;
    matches!(
        kind,
        DeviceNotAvailable | StreamInvalidated | HostUnavailable
    )
}

fn on_stream_error(lost: &Arc<AtomicBool>) -> impl FnMut(cpal::Error) + Send + 'static {
    let lost = lost.clone();
    move |err| {
        eprintln!("audio stream error: {err}");
        if ends_stream(err.kind()) {
            lost.store(true, Ordering::Relaxed);
        }
    }
}

/// Whether this is a test, or the lab on made-up data. Neither may be heard, or disturb what is playing.
#[cfg(any(test, feature = "lab"))]
fn silent() -> bool {
    cfg!(test) || std::env::var_os("RUSTIFY_FIXTURE").is_some()
}

/// Something that can take the sound.
enum Output {
    #[cfg(any(test, feature = "lab"))]
    Silent,
    #[cfg(target_os = "linux")]
    Server(pulseaudio::Client, Option<String>),
    Device(cpal::Device, cpal::StreamConfig, Option<Follow>),
}

/// Keeps an output playing until it is dropped.
enum Stream {
    #[cfg(any(test, feature = "lab"))]
    Silent { _stream: Arc<()> },
    #[cfg(target_os = "linux")]
    Server(pulse::Stream),
    Device {
        _stream: cpal::Stream,
        _device: cpal::Device,
        /// Set when the device was the default one.
        follow: Option<Follow>,
    },
}

/// Notices when Windows made another output the default than the one a player opened on, as
/// cpal's stand-in for the default did (`default_output`). Then the player is lost and the next
/// one opens on the new default.
struct Follow {
    id: cpal::DeviceId,
    look: Box<dyn Fn() -> Option<cpal::DeviceId> + Send + Sync>,
    next: Mutex<Instant>,
    moved: AtomicBool,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl Follow {
    /// Asking is cheap, but the player asks every 25 ms.
    const EVERY: Duration = Duration::from_secs(1);

    fn new(id: cpal::DeviceId, look: impl Fn() -> Option<cpal::DeviceId> + Send + Sync + 'static) -> Self {
        Self {
            id,
            look: Box::new(look),
            next: Mutex::new(Instant::now() + Self::EVERY),
            moved: AtomicBool::new(false),
        }
    }

    /// No default at all is for the stream itself to tell.
    fn moved(&self) -> bool {
        if self.moved.load(Ordering::Relaxed) {
            return true;
        }
        let Ok(mut next) = self.next.try_lock() else {
            return false;
        };
        let now = Instant::now();
        if now < *next {
            return false;
        }
        *next = now + Self::EVERY;
        let moved = (self.look)().is_some_and(|id| id != self.id);
        self.moved.store(moved, Ordering::Relaxed);
        moved
    }
}

/// The output that is the default now, opened as itself.
///
/// cpal's default output is a stand-in for whichever device is the default. Opening it asks
/// Windows' thread pool (`ActivateAudioInterfaceAsync`), and a stream on it listens for devices
/// that come and go. A monitor's speakers go whenever the screen turns off, and from then on
/// every stand-in failed with RPC_E_CHANGED_MODE for minutes: the song playing went on to its
/// end and the next one did not start. A device itself opens on the calling thread and nothing
/// listens; tried with the screen turned off, it opened every time.
#[cfg(target_os = "windows")]
fn default_output(host: &cpal::Host) -> Option<(cpal::Device, Option<Follow>)> {
    let stand_in = host.default_output_device()?;
    if let Some(id) = stand_in.id().ok() {
        if let Some(device) = host.device_by_id(&id) {
            let look = || cpal::default_host().default_output_device()?.id().ok();
            return Some((device, Some(Follow::new(id, look))));
        }
    }
    Some((stand_in, None))
}

#[cfg(not(target_os = "windows"))]
fn default_output(host: &cpal::Host) -> Option<(cpal::Device, Option<Follow>)> {
    host.default_output_device().map(|device| (device, None))
}

// Only a sound server resamples for us and wants to know what plays.
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
impl Output {
    fn find(id: Option<&str>) -> Result<Self, String> {
        #[cfg(any(test, feature = "lab"))]
        if silent() {
            return Ok(Self::Silent);
        }
        #[cfg(target_os = "linux")]
        if id.is_none_or(|id| id.starts_with(pulse::SCHEME)) {
            if let Some(server) = pulse::connect() {
                let sink = id.and_then(|id| id.strip_prefix(pulse::SCHEME));
                return Ok(Self::Server(server, sink.map(str::to_owned)));
            }
        }
        Self::device(id)
    }

    fn device(id: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        // A chosen device that is unplugged must not leave the player silent.
        let chosen = id
            .and_then(|raw| raw.parse().ok())
            .and_then(|id| host.device_by_id(&id));
        let (device, follow) = match chosen {
            Some(device) => (device, None),
            None => default_output(&host).ok_or("audio output device unavailable")?,
        };
        let mut config = device
            .default_output_config()
            .map_err(|e| format!("default output config: {e}"))?
            .config();
        #[cfg(target_os = "windows")]
        {
            // Shared-mode WASAPI otherwise queues only one device period (~10 ms). Extra
            // slack keeps late callbacks from reaching the speakers while the PC is busy.
            config.buffer_size = cpal::BufferSize::Fixed(((config.sample_rate as u64 * 80 / 1000) as u32).max(1));
        }
        Ok(Self::Device(device, config, follow))
    }

    /// Sample rate and channels to play music of `rate` in.
    fn format(&self, rate: u32) -> (u32, u16) {
        match self {
            #[cfg(any(test, feature = "lab"))]
            Self::Silent => (rate.max(44_100), 2),
            // The equalizer is made for 44.1 kHz and more.
            #[cfg(target_os = "linux")]
            Self::Server(..) => (rate.max(44_100), pulse::CHANNELS),
            Self::Device(_, config, _) => (config.sample_rate, config.channels),
        }
    }

    fn play(
        self,
        rate: u32,
        title: &str,
        lost: Arc<AtomicBool>,
        #[allow(unused_mut)]
        mut fill: impl FnMut(&mut [f32]) + Send + 'static,
    ) -> Result<Stream, String> {
        match self {
            #[cfg(any(test, feature = "lab"))]
            Self::Silent => {
                let stream = Arc::new(());
                let playing = Arc::downgrade(&stream);
                #[cfg(test)]
                let title = title.to_owned();
                thread::spawn(move || {
                    let mut buffer = vec![0.; rate as usize / 100 * 2];
                    let mut next = Instant::now();
                    while playing.strong_count() > 0 {
                        fill(&mut buffer);
                        #[cfg(test)]
                        clicks::TAPES.lock().unwrap().entry(title.clone()).or_default().extend(&buffer);
                        next += Duration::from_millis(10);
                        thread::sleep(next.saturating_duration_since(Instant::now()));
                    }
                });
                Ok(Stream::Silent { _stream: stream })
            }
            #[cfg(target_os = "linux")]
            Self::Server(server, sink) => {
                pulse::play(&server, sink.as_deref(), rate, title, fill).map(Stream::Server)
            }
            Self::Device(device, config, follow) => {
                let fill = Arc::new(Mutex::new(fill));
                let build = |config: cpal::StreamConfig| {
                    let fill = fill.clone();
                    #[cfg(target_os = "windows")]
                    let mut boost = mmcss::Boost::new();
                    device.build_output_stream(
                        config,
                        move |output: &mut [f32], _| {
                            #[cfg(target_os = "windows")]
                            boost.ensure();
                            if let Ok(mut fill) = fill.lock() {
                                fill(output);
                            } else {
                                output.fill(0.);
                            }
                        },
                        on_stream_error(&lost),
                        None,
                    )
                };
                let stream = match build(config) {
                    Ok(stream) => stream,
                    Err(first) => {
                        if config.buffer_size != cpal::BufferSize::Default {
                            let retry = cpal::StreamConfig {
                                buffer_size: cpal::BufferSize::Default,
                                ..config
                            };
                            build(retry).map_err(|e| format!("build output stream: {first}; retry: {e}"))?
                        } else {
                            return Err(format!("build output stream: {first}"));
                        }
                    }
                };
                stream.play().map_err(|e| format!("play stream: {e}"))?;
                Ok(Stream::Device {
                    _stream: stream,
                    _device: device,
                    follow,
                })
            }
        }
    }
}

/// ALSA lists a device once for every way to open it, a dozen times in all. `sysdefault` takes any
/// format and shares the device with other apps. What it leaves out, like HDMI, has `plughw`,
/// which at least takes any format.
#[cfg(target_os = "linux")]
fn one_way_each(list: Vec<(String, String)>) -> Vec<(String, String)> {
    let shared = |id: &str| id.starts_with("alsa:sysdefault:CARD=");
    // Some systems list cards by name and by number. By number is what cpal adds to all of them.
    let direct = |id: &str| {
        id.strip_prefix("alsa:plughw:CARD=")
            .is_some_and(|card| card.starts_with(|c: char| c.is_ascii_digit()))
    };
    let names: HashSet<_> = list
        .iter()
        .filter(|(id, _)| shared(id))
        .map(|(_, name)| name.clone())
        .collect();
    list.into_iter()
        .filter(|(id, name)| shared(id) || direct(id) && !names.contains(name))
        .collect()
}

impl Player {
    /// Stable host ID and user-facing name of each local audio output.
    pub fn outputs() -> Vec<(String, String)> {
        #[cfg(any(test, feature = "lab"))]
        if silent() {
            return ["Headphones", "Speakers"].map(|name| (name.into(), name.into())).to_vec();
        }
        #[cfg(target_os = "linux")]
        if let Some(server) = pulse::connect() {
            return pulse::outputs(&server);
        }
        let host = cpal::default_host();
        let Ok(devices) = host.output_devices() else {
            return Vec::new();
        };
        let list = devices
            .filter_map(|d| {
                Some((
                    d.id().ok()?.to_string(),
                    d.description().ok()?.name().to_owned(),
                ))
            })
            .collect();
        #[cfg(target_os = "linux")]
        let list = one_way_each(list);
        list
    }

    pub fn play(samples: &[f32], sample_rate: u32, channels: u16) -> Result<Self, String> {
        Self::play_on(samples, sample_rate, channels, None)
    }

    pub fn play_on(
        samples: &[f32],
        sample_rate: u32,
        channels: u16,
        id: Option<&str>,
    ) -> Result<Self, String> {
        Self::play_with_eq(
            samples,
            sample_rate,
            channels,
            id,
            Arc::new(EqShared::new()),
        )
    }

    pub fn play_with_eq(
        samples: &[f32],
        sample_rate: u32,
        channels: u16,
        id: Option<&str>,
        eq: Arc<EqShared>,
    ) -> Result<Self, String> {
        Self::play_owned(
            samples.to_vec(),
            sample_rate,
            channels,
            id,
            eq,
            1.,
            "Fourify",
        )
    }

    /// `title` is what mixers call the stream.
    pub fn play_owned(
        source: Vec<f32>,
        sample_rate: u32,
        channels: u16,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
    ) -> Result<Self, String> {
        let output = Output::find(id)?;
        let src_channels = channels.max(1) as usize;
        let src_rate = sample_rate.max(1);
        let (out_rate, out_channels) = output.format(src_rate);
        let src_frames = (source.len() / src_channels) as u64;
        let lost = Arc::new(AtomicBool::new(false));
        let total_out_frames = src_frames as u64 * out_rate as u64 / src_rate as u64;
        let ratio = src_rate as f64 / out_rate as f64;
        let position = Arc::new(AtomicU64::new(0));
        let playing = Arc::new(AtomicBool::new(true));
        let finished = Arc::new(AtomicBool::new(false));
        let volume = Arc::new(AtomicU32::new(initial_volume.clamp(0., 1.5).to_bits()));
        let gain = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let pos = position.clone();
        let plying = playing.clone();
        let fin = finished.clone();
        let vol = volume.clone();
        let gain_state = gain.clone();
        let eq_rt = eq.clone();
        let fade_step = 1.0 / (FADE_SECS * out_rate.max(1) as f32).max(1.0);
        let mut fx = EqRuntime::new(eq_rt, out_rate as f32, out_channels as usize);
        let mut level = initial_volume.clamp(0., 1.5);
        let mut splice = Splice::new(out_channels as usize, out_rate);
        let mut next = 0;
        let stream = output.play(out_rate, title, lost.clone(), move |output: &mut [f32]| {
            fx.begin_buffer();
            let frames = output.len() / out_channels as usize;
            let out_ch = out_channels as usize;
            let playing_now = plying.load(Ordering::Relaxed);
            let mut fade = f32::from_bits(gain_state.load(Ordering::Relaxed));
            let volume = f32::from_bits(vol.load(Ordering::Relaxed));
            if !playing_now && fade <= 0.0001 {
                gain_state.store(0f32.to_bits(), Ordering::Relaxed);
                level = volume;
                splice.silence(output);
                return;
            }
            let target = if playing_now { 1.0 } else { 0.0 };
            let mut frame = pos.load(Ordering::Relaxed);
            if frame != next {
                splice.cut();
                fade = 0.;
            }
            let mut played = frames;
            for i in 0..frames {
                if fade < target {
                    fade = (fade + fade_step).min(target);
                } else if fade > target {
                    fade = (fade - fade_step).max(target);
                }
                if frame >= total_out_frames {
                    fin.store(true, Ordering::Relaxed);
                }
                if frame >= total_out_frames || !playing_now && fade <= 0.0001 {
                    played = i;
                    break;
                }
                let src_pos = frame as f64 * ratio;
                let i0 = src_pos.floor() as u64;
                let frac = (src_pos - i0 as f64) as f32;
                let i1 = (i0 + 1).min(src_frames.saturating_sub(1));
                let base0 = i0 as usize * src_channels;
                let base1 = i1 as usize * src_channels;
                level += (volume - level).clamp(-fade_step, fade_step);
                for c in 0..out_ch {
                    let sc = c % src_channels;
                    let s0 = *source.get(base0 + sc).unwrap_or(&0.0);
                    let s1 = *source.get(base1 + sc).unwrap_or(&s0);
                    output[i * out_ch + c] = s0 + (s1 - s0) * frac;
                }
                let out = &mut output[i * out_ch..(i + 1) * out_ch];
                fx.frame(out, level * fade);
                splice.frame(out);
                frame += 1;
            }
            if played < frames {
                splice.cut();
                splice.silence(&mut output[played * out_ch..]);
            }
            next = frame;
            pos.store(frame, Ordering::Relaxed);
            gain_state.store(fade.to_bits(), Ordering::Relaxed);
        })?;
        Ok(Self {
            inner: PlayerInner::Full(FullInner {
                stream,
                out_rate,
                src_frames,
                src_rate,
                position,
                playing,
                finished,
                volume,
                gain,
                eq,
            }),
            lost,
        })
    }

    /// Decode and resample on a worker, buffering at most 500 ms of output.
    pub fn play_stream(data: Arc<Vec<u8>>, duration_ms: u64) -> Result<Self, String> {
        Self::play_stream_on(data, duration_ms, None)
    }

    pub fn play_stream_on(
        data: Arc<Vec<u8>>,
        duration_ms: u64,
        id: Option<&str>,
    ) -> Result<Self, String> {
        Self::play_stream_with_eq(data, duration_ms, id, Arc::new(EqShared::new()))
    }

    pub fn play_stream_with_eq(
        data: Arc<Vec<u8>>,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
    ) -> Result<Self, String> {
        Self::play_decoder(
            StreamDecoder::audio(data)?,
            duration_ms,
            id,
            eq,
            1.,
            "Fourify",
        )
    }

    /// `title` is what mixers call the stream.
    pub fn play_decoder(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
    ) -> Result<Self, String> {
        Self::play_as(reader, duration_ms, id, eq, initial_volume, title, Sound::default())
    }

    /// The same, slowed or sped up from its first frame on.
    pub fn play_as(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
        sound: Sound,
    ) -> Result<Self, String> {
        Self::open_decoder(reader, duration_ms, id, eq, initial_volume, title, sound, true)
    }

    /// Cue the outgoing track without leaking its first frames before the preview seek.
    pub fn cue_decoder(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
    ) -> Result<Self, String> {
        Self::open_decoder(reader, duration_ms, id, eq, initial_volume, "Fourify Mix", Sound::default(), false)
    }

    #[allow(clippy::too_many_arguments)]
    fn open_decoder(
        reader: StreamDecoder,
        duration_ms: u64,
        id: Option<&str>,
        eq: Arc<EqShared>,
        initial_volume: f32,
        title: &str,
        sound: Sound,
        playing: bool,
    ) -> Result<Self, String> {
        let duration_ms = if duration_ms == 0 {
            reader.duration_ms
        } else {
            duration_ms
        };
        let output = Output::find(id)?;
        let (out_rate, out_channels) = output.format(reader.rate);
        let out_ch = out_channels.max(1) as usize;
        let song = Arc::new(Song { level: reader.level.clone(), ..Song::new(out_rate, out_ch, duration_ms) });
        if let Ok(mut q) = song.queue.lock() {
            q.clock = sound.clock(out_rate);
        }
        let shared = Arc::new(StreamShared {
            mix: Mutex::new(Mix::new(song.clone(), out_ch)),
            position_out: AtomicU64::new(0),
            handovers: AtomicU64::new(0),
            mixing: AtomicBool::new(false),
            playing: AtomicBool::new(playing),
            finished: AtomicBool::new(false),
            volume: AtomicU32::new(initial_volume.clamp(0., 1.5).to_bits()),
            gain: AtomicU32::new(0.0f32.to_bits()),
            hall: AtomicU32::new(sound.clean().hall.to_bits()),
            eq,
        });
        let sh = shared.clone();
        let fade_step = 1.0 / (FADE_SECS * out_rate.max(1) as f32).max(1.0);
        let eq_rt = shared.eq.clone();
        let mut fx = EqRuntime::new(eq_rt, out_rate as f32, out_ch);
        let mut level = initial_volume.clamp(0., 1.5);
        let mut splice = Splice::new(out_ch, out_rate);
        let mut blender = Blender::new(out_rate, out_ch);
        let mut hall = Hall::new(out_rate);
        let mut cuts = 0;
        let mut edits = 0;
        let glide = 1. / (EVEN_SECS * out_rate.max(1) as f32);
        if let Some(level) = song.level.as_ref().filter(|_| shared.eq.is_even()) {
            level.wait(EVEN_WAIT)
        }
        let lost = Arc::new(AtomicBool::new(false));
        let stream = output.play(out_rate, title, lost.clone(), move |output: &mut [f32]| {
            fx.begin_buffer();
            let frames = output.len() / out_ch;
            let playing_now = sh.playing.load(Ordering::Relaxed);
            let mut fade = f32::from_bits(sh.gain.load(Ordering::Relaxed));
            let volume = f32::from_bits(sh.volume.load(Ordering::Relaxed));
            if !playing_now && fade <= 0.0001 {
                sh.gain.store(0f32.to_bits(), Ordering::Relaxed);
                level = volume;
                splice.silence(output);
                return;
            }
            let target = if playing_now { 1.0 } else { 0.0 };
            let wanted = if playing_now {
                frames
            } else {
                frames.min((fade / fade_step).ceil() as usize)
            };
            let Ok(mut mix) = sh.mix.lock() else {
                output.fill(0.);
                return;
            };
            if std::mem::replace(&mut cuts, mix.cuts) != mix.cuts {
                splice.cut();
                fade = 0.;
            }
            (mix.even, mix.glide) = (sh.eq.is_even(), glide);
            let count = mix.fill(&mut output[..wanted * out_ch], &mut blender);
            let mut join = std::mem::replace(&mut edits, mix.edits) != mix.edits;
            // A handover publishes the incoming position and overlap together.
            sh.position_out.store(mix.micros(mix.position()), Ordering::Release);
            sh.mixing.store(mix.is_mixing(), Ordering::Release);
            sh.handovers.store(mix.handovers, Ordering::Release);
            if playing_now && mix.is_over() {
                sh.finished.store(true, Ordering::Relaxed);
            }
            drop(mix);
            let room = f32::from_bits(sh.hall.load(Ordering::Relaxed));
            for frame in output[..count].chunks_exact_mut(out_ch) {
                fade = if playing_now {
                    (fade + fade_step).min(target)
                } else {
                    (fade - fade_step).max(target)
                };
                level += (volume - level).clamp(-fade_step, fade_step);
                hall.frame(frame, room);
                fx.frame(frame, level * fade);
                if std::mem::take(&mut join) {
                    splice.join(frame);
                }
                splice.frame(frame);
            }
            if count < output.len() {
                splice.cut();
                fade = 0.;
                splice.silence(&mut output[count..]);
            }
            sh.gain.store(fade.to_bits(), Ordering::Relaxed);
        })?;
        thread::spawn(move || run_stream_producer(reader, song, out_rate, out_channels));
        Ok(Self {
            inner: PlayerInner::Stream(StreamInner {
                stream,
                shared,
                out_rate,
                seen_handovers: AtomicU64::new(0),
            }),
            lost,
        })
    }

    /// Mixes the start of another song into the end of this one, in the same stream. Replaces a
    /// blend that has not begun. `false` when there is nothing to blend.
    pub fn blend_into(&self, reader: StreamDecoder, duration_ms: u64, blend: Blend) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        // The stream keeps the rate it was opened with, and going far below that of a song without a
        // filter is heard.
        if reader.rate > s.out_rate * 5 / 4 {
            return false;
        }
        let duration_ms = if duration_ms == 0 { reader.duration_ms } else { duration_ms };
        let Ok(mix) = s.shared.mix.lock() else { return false };
        let (song_ms, channels, clock) = (mix.song.duration_ms, mix.channels, mix.clock);
        let Some(blend) = blend.fit(song_ms, duration_ms).map(|b| mix.in_beat(b, s.out_rate)) else { return false };
        drop(mix);
        let frames = |ms: u64| ms * u64::from(clock) / 1000;
        let length = frames(blend.length_ms);
        let song = Arc::new(Song { level: reader.level.clone(), ..Song::new(s.out_rate, channels, duration_ms) });
        if let Ok(mut q) = song.queue.lock() {
            q.clock = clock;
            q.tempo = Tempo::matched(frames(blend.enter_ms), blend.speed, length, clock);
            q.generation = 1;
        }
        // The longest menu choice is sixteen beats. Longer phrases at very
        // slow tempos can be requested later without reserving 35s for every pair.
        let reserve = (u64::from(clock) * 16).max(frames(u64::from(blend.loop_ms)) + 1);
        let phrase = Phrase::new(clock, channels, length.min(reserve));
        let next = Next { song: song.clone(), blend, leave: frames(blend.leave_ms), length, at: 0, wait_for_input: false, bypassed: false };
        let Ok(mut mix) = s.shared.mix.lock() else { return false };
        if mix.is_mixing() {
            return false;
        }
        let Ok(mut q) = mix.song.queue.lock() else { return false };
        let old_phrase = q.phrase.replace(phrase);
        drop(q);
        let old = mix.next.replace(next);
        drop(mix);
        drop(old_phrase);
        if let Some(old) = old {
            old.song.stop();
        }
        let out_rate = s.out_rate;
        thread::spawn(move || run_stream_producer(reader, song, out_rate, channels as u16));
        true
    }

    /// Whether a cued blend can start even when it has no lead-in.
    pub fn blend_ready(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let Ok(mix) = s.shared.mix.lock() else { return false };
        mix.song.queue.lock().is_ok_and(|q| q.is_ready())
            && mix.next.as_ref().is_some_and(|next| next.song.queue.lock().is_ok_and(|q| q.is_ready()))
    }

    /// Change a cued or already audible transition without replacing the stream.
    /// An editor audition skips any remaining lead-in on its first edit; ordinary
    /// playback keeps the outgoing song's clock until the scheduled handover.
    pub fn update_blend(&self, blend: Blend, audition: bool) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let Ok(mut mix) = s.shared.mix.lock() else { return false };
        let Some(next_ms) = mix.next.as_ref().map(|next| next.song.duration_ms) else { return false };
        let Some(blend) = blend.fit(mix.song.duration_ms, next_ms).map(|b| mix.in_beat(b, s.out_rate)) else { return false };
        let rate = mix.clock;
        let Mix { song, next, edits, reset_filters, channels, .. } = &mut *mix;
        let Some(next) = next else { return false };
        let frames = |ms: u64| ms * u64::from(rate) / 1000;
        let length = frames(blend.length_ms);
        let leave = frames(blend.leave_ms);
        let old = next.blend;
        let live = next.at > 0;
        // Keep elapsed beats when possible. A shorter transition may already
        // have passed that beat; in that case preserve the playhead fraction.
        let at = if next.at >= length {
            (next.at * length / next.length).clamp(1, length - 1)
        } else {
            next.at
        };
        let move_a = live && (next.leave != leave || at != next.at);
        next.wait_for_input |= audition;
        let move_b = old.enter_ms != blend.enter_ms || old.speed != blend.speed || at != next.at
            || (blend.speed != 1. && (next.length != length || next.bypassed));
        let period = (u64::from(blend.loop_ms) * u64::from(rate) + 500) / 1000;
        let looping = period > 0 && period < length;
        if move_a || (!live && audition) || looping {
            let Ok(mut q) = song.queue.lock() else { return false };
            let missing = looping && q.rebuild.map_or_else(
                || q.phrase.as_ref().is_none_or(|p| p.frames(*channels) < period),
                |(_, n)| n < period,
            );
            if move_a || (!live && audition) || missing {
                q.cue(Tempo::normal(leave + at), live);
                if live && looping {
                    q.rebuild = Some((leave, period));
                } else if live {
                    q.phrase = None;
                } else if missing {
                    q.phrase = Some(Phrase::new(rate, *channels, period));
                }
                song.wake.notify_one();
            }
        }
        if move_b {
            let Ok(mut n) = next.song.queue.lock() else { return false };
            let enter = frames(blend.enter_ms) + (at as f64 * blend.speed as f64).round() as u64;
            n.cue(Tempo::matched(enter, blend.speed, length - at, rate), live);
            if live {
                // Publish the new offset together with its new origin, even
                // when several edits arrive between two callback buffers.
                s.shared.position_out.store(enter * 1_000_000 / u64::from(rate), Ordering::Release);
            }
            next.song.wake.notify_one();
        }
        *reset_filters |= old.filter != blend.filter || old.eq != blend.eq;
        next.bypassed = false;
        next.blend = blend;
        next.leave = leave;
        next.length = length;
        next.at = at;
        if live || audition {
            *edits += 1;
        }
        true
    }

    /// Hear just B, retaining the outgoing lane until Undo or the end of the overlap.
    pub fn bypass_blend(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let Ok(mut mix) = s.shared.mix.lock() else { return false };
        let Some(next) = mix.next.as_mut().filter(|n| n.at > 0) else { return false };
        if !next.bypassed && next.blend.speed != 1. {
            let Ok(mut q) = next.song.queue.lock() else { return false };
            let position = q.tempo.position(q.played) as u64;
            q.cue(Tempo::normal(position), true);
            next.song.wake.notify_one();
        }
        next.bypassed = true;
        mix.edits += 1;
        true
    }

    /// Drop the outgoing tail after handover. The queue is already on song B.
    pub fn finish_blend(&self) {
        let PlayerInner::Stream(s) = &self.inner else { return };
        let Ok(mut mix) = s.shared.mix.lock() else { return };
        if let Some(next) = mix.next.take_if(|next| next.at > 0) {
            std::mem::replace(&mut mix.song, next.song).stop();
            mix.edits += 1;
            s.shared.mixing.store(false, Ordering::Release);
        }
    }

    /// Forgets the song that was to be mixed in. `false` when it already sounds.
    pub fn drop_next(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return true };
        let Ok(mut mix) = s.shared.mix.lock() else { return true };
        if let Some(next) = mix.next.take_if(|next| next.at == 0) {
            next.song.stop();
            if let Ok(mut q) = mix.song.queue.lock() {
                q.phrase = None;
            }
        }
        mix.next.is_none()
    }

    /// Goes on at another speed or in another room, from where the song is and without a gap. A
    /// song that is being mixed in goes on by itself. One that waits for that is let go, as it was
    /// made ready for the old speed: `true` tells so.
    pub fn set_sound(&self, sound: Sound) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        s.shared.hall.store(sound.clean().hall.to_bits(), Ordering::Relaxed);
        let clock = sound.clock(s.out_rate);
        let Ok(mut mix) = s.shared.mix.lock() else { return false };
        let old = std::mem::replace(&mut mix.clock, clock);
        if old == clock {
            return false;
        }
        let mut waited = false;
        if let Some(next) = mix.next.take() {
            if next.at > 0 {
                std::mem::replace(&mut mix.song, next.song).stop();
                mix.edits += 1;
                s.shared.mixing.store(false, Ordering::Release);
            } else {
                next.song.stop();
                waited = true;
            }
        }
        if let Ok(mut q) = mix.song.queue.lock() {
            q.phrase = None;
            let at = q.tempo.position(q.played) * f64::from(clock) / f64::from(old);
            q.clock = clock;
            q.cue(Tempo::normal(at.round() as u64), true);
            mix.song.wake.notify_one();
        }
        waited
    }

    /// The output is within the overlap, including a temporarily bypassed one.
    pub fn is_mixing(&self) -> bool {
        matches!(&self.inner, PlayerInner::Stream(s) if s.shared.mixing.load(Ordering::Acquire))
    }

    /// Whether the incoming song took over since the last call. From then on everything here is
    /// about that song.
    pub fn take_handover(&self) -> bool {
        let PlayerInner::Stream(s) = &self.inner else { return false };
        let now = s.shared.handovers.load(Ordering::Acquire);
        s.seen_handovers.swap(now, Ordering::Relaxed) != now
    }

    /// What takes the sound, for bug reports.
    pub fn backend(&self) -> &'static str {
        let (PlayerInner::Full(FullInner { stream, .. }) | PlayerInner::Stream(StreamInner { stream, .. })) = &self.inner;
        match stream {
            #[cfg(any(test, feature = "lab"))]
            Stream::Silent { .. } => "silent lab output",
            #[cfg(target_os = "linux")]
            Stream::Server(_) => "PulseAudio protocol",
            Stream::Device { .. } => cpal::default_host().id().name(),
        }
    }

    pub fn set_volume(&self, value: f32) {
        let bits = value.clamp(0.0, 1.5).to_bits();
        match &self.inner {
            PlayerInner::Full(f) => f.volume.store(bits, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.volume.store(bits, Ordering::Relaxed),
        }
    }

    pub fn volume(&self) -> f32 {
        let bits = match &self.inner {
            PlayerInner::Full(f) => f.volume.load(Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.volume.load(Ordering::Relaxed),
        };
        f32::from_bits(bits)
    }

    /// Updates the six-band equalizer; changes are picked up smoothly by the
    /// realtime callback without restarting playback.
    pub fn set_equalizer(&self, enabled: bool, gains: &[f32; EQ_BANDS]) {
        match &self.inner {
            PlayerInner::Full(f) => f.eq.set(enabled, gains),
            PlayerInner::Stream(s) => s.shared.eq.set(enabled, gains),
        }
    }

    pub fn position_ms(&self) -> u64 {
        let (stream, ms) = match &self.inner {
            PlayerInner::Full(f) => (&f.stream, f.position.load(Ordering::Acquire) * 1000 / f.out_rate.max(1) as u64),
            PlayerInner::Stream(s) => (&s.stream, s.shared.position_out.load(Ordering::Acquire) / 1000),
        };
        match stream {
            // What the server still holds was not heard yet, and lyrics would run ahead of it.
            #[cfg(target_os = "linux")]
            Stream::Server(_) => {
                let held = pulse::BUFFER.as_millis() as u64;
                let held = match &self.inner {
                    PlayerInner::Full(_) => held,
                    PlayerInner::Stream(s) => s.shared.mix.lock().map_or(held, |mix| held * u64::from(s.out_rate) / u64::from(mix.clock)),
                };
                ms.saturating_sub(held)
            }
            _ => ms,
        }
    }

    pub fn total_ms(&self) -> u64 {
        match &self.inner {
            PlayerInner::Full(f) => f.src_frames * 1000 / f.src_rate.max(1) as u64,
            PlayerInner::Stream(s) => s.shared.mix.lock().map_or(0, |mix| mix.shown().duration_ms),
        }
    }

    pub fn is_finished(&self) -> bool {
        match &self.inner {
            PlayerInner::Full(f) => f.finished.load(Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.finished.load(Ordering::Relaxed),
        }
    }

    /// The sound server went away, as when PipeWire restarts, the device was unplugged, or
    /// another output became the default. Only a new player will be heard.
    pub fn is_lost(&self) -> bool {
        let stream = match &self.inner {
            PlayerInner::Full(f) => &f.stream,
            PlayerInner::Stream(s) => &s.stream,
        };
        match stream {
            #[cfg(any(test, feature = "lab"))]
            Stream::Silent { .. } => false,
            #[cfg(target_os = "linux")]
            Stream::Server(stream) => stream.is_lost(),
            Stream::Device { follow, .. } => {
                self.lost.load(Ordering::Relaxed) || follow.as_ref().is_some_and(Follow::moved)
            }
        }
    }

    pub fn stream_error(&self) -> Option<String> {
        match &self.inner {
            PlayerInner::Stream(s) => s.shared.mix.lock().ok()?.shown().queue.lock().ok()?.error.clone(),
            PlayerInner::Full(_) => None,
        }
    }

    pub fn toggle_pause(&self) -> bool {
        match &self.inner {
            PlayerInner::Full(f) => {
                let now = !f.playing.load(Ordering::Relaxed);
                f.playing.store(now, Ordering::Relaxed);
                now
            }
            PlayerInner::Stream(s) => {
                let now = !s.shared.playing.load(Ordering::Relaxed);
                s.shared.playing.store(now, Ordering::Relaxed);
                now
            }
        }
    }

    pub fn pause(&self) {
        match &self.inner {
            PlayerInner::Full(f) => f.playing.store(false, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.playing.store(false, Ordering::Relaxed),
        }
    }

    pub fn resume(&self) {
        match &self.inner {
            PlayerInner::Full(f) => f.playing.store(true, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.playing.store(true, Ordering::Relaxed),
        }
    }

    /// Fades the current output to silence without cutting the waveform, then
    /// waits up to `wait` for the audio callback to reach zero gain.
    pub fn fade_out(&self, wait: Duration) {
        match &self.inner {
            PlayerInner::Full(f) => f.playing.store(false, Ordering::Relaxed),
            PlayerInner::Stream(s) => s.shared.playing.store(false, Ordering::Relaxed),
        }
        let start = Instant::now();
        while start.elapsed() < wait {
            let gain = match &self.inner {
                PlayerInner::Full(f) => f32::from_bits(f.gain.load(Ordering::Relaxed)),
                PlayerInner::Stream(s) => f32::from_bits(s.shared.gain.load(Ordering::Relaxed)),
            };
            if gain <= 0.001 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn seek_ms(&self, ms: u64) -> Result<(), String> {
        match &self.inner {
            PlayerInner::Full(f) => {
                let total_out = f.src_frames * f.out_rate as u64 / f.src_rate as u64;
                let frame = (ms * f.out_rate as u64 / 1000).min(total_out);
                f.position.store(frame, Ordering::Relaxed);
                f.finished.store(false, Ordering::Relaxed);
                Ok(())
            }
            PlayerInner::Stream(s) => {
                let mut mix = s.shared.mix.lock().map_err(|_| "audio queue unavailable")?;
                let target = mix.frames(match mix.shown().duration_ms {
                    0 => ms,
                    total => ms.min(total),
                });
                mix.seek(target)?;
                s.shared.mixing.store(false, Ordering::Release);
                s.shared.position_out.store(mix.micros(target), Ordering::Release);
                s.shared.finished.store(false, Ordering::Relaxed);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod clicks {
    use super::*;
    use std::collections::HashMap;
    use std::sync::mpsc;

    pub(super) static TAPES: std::sync::LazyLock<Mutex<HashMap<String, Tape>>> = std::sync::LazyLock::new(Default::default);
    const RATE: u32 = 44_100;
    const TIMEOUT: Duration = Duration::from_secs(10);

    #[derive(Default)]
    pub(super) struct Tape {
        left: Vec<f32>,
        cue: Option<Cue>,
    }

    struct Cue {
        frame: usize,
        reached: mpsc::Sender<usize>,
        resume: mpsc::Receiver<()>,
    }

    impl Tape {
        pub(super) fn extend(&mut self, buffer: &[f32]) {
            self.left.extend(buffer.iter().step_by(2).copied());
            if let Some(cue) = self.cue.take_if(|cue| self.left.len() >= cue.frame) {
                let _ = cue.reached.send(self.left.len());
                let _ = cue.resume.recv_timeout(TIMEOUT);
            }
        }
    }

    /// Run a player command between two output buffers, after `ms` of recorded audio.
    /// The callback holds TAPES until the command returns, so don't read the tape in `command`.
    pub(super) fn after(title: &str, ms: usize, command: impl FnOnce()) -> usize {
        let (reached, recorded) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        {
            let mut tapes = TAPES.lock().unwrap();
            let tape = tapes.entry(title.to_owned()).or_default();
            let frame = tape.left.len() + RATE as usize * ms / 1000;
            tape.cue = Some(Cue { frame, reached, resume: paused });
        }
        let frames = recorded.recv_timeout(TIMEOUT).unwrap_or_else(|e| panic!("{title}: no audio callback: {e}"));
        command();
        resume.send(()).expect("audio callback timed out waiting for the command");
        frames
    }

    pub(super) fn heard(title: &str) -> Vec<f32> {
        TAPES.lock().unwrap()[title].left.clone()
    }

    pub fn wav(rate: u32, channels: u16, samples: impl Iterator<Item = f32>) -> StreamDecoder {
        let samples: Vec<u8> = samples.flat_map(|x| ((x * 32_767.) as i16).to_le_bytes()).collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((samples.len() as u32 + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        wav.extend(channels.to_le_bytes());
        wav.extend([rate, rate * 2 * channels as u32].map(u32::to_le_bytes).concat());
        wav.extend((channels * 2).to_le_bytes());
        wav.extend(b"\x10\0data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        StreamDecoder::open(Box::new(std::io::Cursor::new(wav)), "wav").unwrap()
    }
    fn tone() -> impl Iterator<Item = f32> {
        (0..RATE * 4).map(|n| (n as f32 * std::f32::consts::TAU * 220. / RATE as f32).sin() * 0.9)
    }
    /// What a listener does to a song, while it is loud.
    fn listen(player: Player, title: &str) {
        after(title, 250, || player.seek_ms(2_003).unwrap());
        after(title, 200, || player.set_volume(0.2));
        after(title, 50, || player.set_volume(1.));
        after(title, 200, || player.pause());
        // Into the fade of the pause.
        after(title, 30, || player.seek_ms(1_001).unwrap());
        after(title, 200, || player.set_volume(0.));
        let muted = after(title, 50, || player.resume());
        after(title, 200, || {});
        let heard = heard(title);
        assert!(heard.iter().any(|x| *x > 0.85), "it was loud");
        let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.04, "a jump of {jump}, and the tone itself makes steps of 0.028");
        let rest = heard[muted..].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(rest < 1e-3, "muted while paused, and still {rest} on");
    }

    #[test]
    fn nothing_a_listener_does_to_a_song_clicks() {
        listen(Player::play_decoder(wav(RATE, 1, tone()), 0, None, Default::default(), 1., "song").unwrap(), "song")
    }
    #[test]
    fn nor_to_the_voice_of_the_dj() {
        listen(Player::play_owned(tone().collect(), RATE, 1, None, Default::default(), 1., "voice").unwrap(), "voice")
    }

    #[test]
    fn only_errors_that_end_the_stream_count_as_a_lost_device() {
        for (kind, lost) in [
            (cpal::ErrorKind::DeviceNotAvailable, true),
            (cpal::ErrorKind::StreamInvalidated, true),
            (cpal::ErrorKind::HostUnavailable, true),
            (cpal::ErrorKind::DeviceChanged, false),
            (cpal::ErrorKind::RealtimeDenied, false),
            (cpal::ErrorKind::Xrun, false),
        ] {
            let flag = Arc::new(AtomicBool::new(false));
            on_stream_error(&flag)(cpal::Error::new(kind));
            assert_eq!(flag.load(Ordering::Relaxed), lost, "{kind:?}");
        }
    }

    #[test]
    fn a_player_on_the_default_is_lost_once_another_output_is_the_default() {
        let id = |raw: &str| cpal::DeviceId::new(cpal::default_host().id(), raw);
        let default = Arc::new(Mutex::new(Some(id("headphones"))));
        let asked = Arc::new(AtomicU32::new(0));
        let (now, count) = (default.clone(), asked.clone());
        let follow = Follow::new(id("headphones"), move || {
            count.fetch_add(1, Ordering::Relaxed);
            now.lock().unwrap().clone()
        });
        let due = || *follow.next.lock().unwrap() = Instant::now();
        let set = |raw: Option<&str>| *default.lock().unwrap() = raw.map(id);

        assert!(!follow.moved());
        assert_eq!(asked.load(Ordering::Relaxed), 0, "not asked in the first second");
        due();
        assert!(!follow.moved());
        assert!(!follow.moved());
        assert_eq!(asked.load(Ordering::Relaxed), 1, "then once a second");
        set(None);
        due();
        assert!(!follow.moved(), "no default at all is for the stream to tell");
        set(Some("speakers"));
        due();
        assert!(follow.moved());
        set(Some("headphones"));
        assert!(follow.moved(), "lost stays lost");
        assert_eq!(asked.load(Ordering::Relaxed), 3);
    }

    /// Opens the default output again and again, as songs do, and plays silence on it. Turn the
    /// screen off meanwhile, so that a monitor's speakers go away, and every opening must still
    /// work: `OPEN_FOR_SECS=120 cargo test -p rustify-audio default_output_opens -- --ignored --nocapture`
    #[test]
    #[ignore = "opens the real output"]
    fn the_default_output_opens_again_and_again() {
        let secs = std::env::var("OPEN_FOR_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
        let start = Instant::now();
        let mut times = 0;
        while start.elapsed() < Duration::from_secs(secs) {
            let output = Output::device(None).unwrap_or_else(|e| panic!("after {times} times: {e}"));
            let Output::Device(_, config, follow) = &output else { unreachable!() };
            assert!(follow.is_some() || !cfg!(target_os = "windows"), "on Windows the device itself");
            let rate = config.sample_rate;
            let lost = Arc::new(AtomicBool::new(false));
            let asked = Arc::new(AtomicU64::new(0));
            let count = asked.clone();
            let stream = output
                .play(rate, "Fourify test", lost.clone(), move |out: &mut [f32]| {
                    out.fill(0.);
                    count.fetch_add(1, Ordering::Relaxed);
                })
                .unwrap_or_else(|e| panic!("after {times} times: {e}"));
            thread::sleep(Duration::from_millis(2100));
            let Stream::Device { follow, .. } = &stream else { unreachable!() };
            assert!(asked.load(Ordering::Relaxed) > 0, "the output asks for sound");
            assert!(!lost.load(Ordering::Relaxed), "the stream went on");
            assert!(!follow.as_ref().is_some_and(Follow::moved), "the same output is the default");
            times += 1;
        }
        println!("opened {times} times in {secs} s");
    }
}

#[cfg(test)]
mod blends {
    use super::clicks::{after, heard, wav};
    use super::*;
    use crate::{EqBlend, FilterBlend, VolumeBlend};

    const RATE: u32 = 44_100;

    fn blend(volume: VolumeBlend) -> Blend {
        Blend { leave_ms: 1000, enter_ms: 500, length_ms: 600, speed: 1., volume, eq: EqBlend::None, filter: FilterBlend::None, ..Default::default() }
    }
    fn wait(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "waited in vain: {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn live_edits_change_the_samples_without_a_second_handover() {
        let title = "live mix";
        // A's first beat is quieter than the rest. B gets louder after 2 seconds.
        let song = |at: u32, low, high| wav(RATE, 1, (0..RATE * 5).map(move |i| {
            if i < RATE * at / 1000 { low } else { high }
        }));
        let out = Player::play_decoder(song(700, 0.1, 0.3), 0, None, Default::default(), 1., title).unwrap();
        let mut b = Blend { leave_ms: 500, length_ms: 2400, ..blend(VolumeBlend::Cut) };
        assert!(out.blend_into(song(2000, 0.2, 0.4), 0, b));
        wait("handover", || out.take_handover());
        let edit = |b| {
            let frame = after(title, 80, || {
                let at = out.position_ms();
                assert!(out.update_blend(b, false));
                assert_eq!(out.position_ms(), at);
            });
            after(title, 60, || {});
            let tape = heard(title);
            assert!(!out.take_handover() && out.is_mixing());
            assert!(tape[frame..frame + 2000].windows(2).all(|p| (p[1] - p[0]).abs() < 0.01));
            tape[frame + 2000]
        };
        after(title, 300, || {});
        b.loop_ms = 100;
        assert!((edit(b) - 0.1).abs() < 0.01, "the loop reuses the first beat");
        b.loop_ms = 0;
        assert!((edit(b) - 0.3).abs() < 0.01);
        b.echo_ms = 60;
        b.echo_amount = 0.5;
        assert!((edit(b) - 0.45).abs() < 0.01, "the delay is already warm");
        b.echo_amount = 0.;
        b.volume = VolumeBlend::Overlap;
        assert!((edit(b) - 0.5).abs() < 0.01);
        b.enter_ms = 1800;
        b.speed = 1.05;
        let before = out.position_ms();
        assert!(out.update_blend(b, false));
        wait("retimed song", || out.position_ms() > before + 1200);
        after(title, 100, || {});
        let tape = heard(title);
        assert!((tape.last().unwrap() - 0.7).abs() < 0.03, "last frame: {:?}", tape.last());
        assert!(tape[tape.len() - 4410..].iter().all(|&x| x > 0.45), "no silent gap");
        assert!(out.bypass_blend());
        after(title, 70, || {});
        assert!((heard(title).last().unwrap() - 0.4).abs() < 0.03);
        assert!(out.update_blend(b, false));
        after(title, 70, || {});
        assert!((heard(title).last().unwrap() - 0.7).abs() < 0.03);
        out.finish_blend();
        after(title, 70, || {});
        assert!(!out.take_handover() && !out.is_mixing());
        assert!((heard(title).last().unwrap() - 0.4).abs() < 0.03);
    }

    #[test]
    fn moving_a_loop_keeps_its_phase_and_the_dry_playhead() {
        let title = "live loop";
        let period = RATE / 10;
        let wave = |i: u32| 0.4 + 0.1 * (std::f32::consts::TAU * i as f32 / period as f32).sin();
        let a = wav(RATE, 1, (0..RATE * 7).map(|i| match i.checked_sub(RATE) {
            Some(j) if j < period => wave(j),
            Some(_) => 0.6,
            None => 0.2,
        }));
        let out = Player::play_decoder(a, 0, None, Default::default(), 1., title).unwrap();
        let mut b = Blend { leave_ms: 500, length_ms: 4000, loop_ms: 100, ..blend(VolumeBlend::Cut) };
        assert!(out.blend_into(wav(RATE, 1, (0..RATE * 7).map(|_| 0.)), 0, b));
        wait("handover", || out.take_handover());
        after(title, 350, || {});
        let start = after(title, 10, || {
            for i in 1..=20 {
                b.leave_ms = 500 + i * 25;
                assert!(out.update_blend(b, false));
            }
        });
        let mut elapsed = 0;
        let end = after(title, 220, || elapsed = out.position_ms() - b.enter_ms);
        let tape = heard(title);
        assert!(tape[start..end].iter().all(|x| *x > 0.1));
        let clock = elapsed * u64::from(RATE) / 1000;
        for i in 1..=period {
            let phase = (clock as u32 - i) % period;
            if phase > RATE / 200 {
                let sample = tape[end - i as usize];
                assert!((sample - wave(phase)).abs() < 0.03, "phase {phase}, heard {sample}");
            }
        }
        b.loop_ms = 0;
        assert!(out.update_blend(b, false));
        after(title, 80, || {});
        assert!((heard(title).last().unwrap() - 0.6).abs() < 0.03);
        assert!(out.is_mixing() && !out.take_handover());
    }

    #[test]
    fn the_incoming_song_starts_on_the_right_frame() {
        // Same format, and another rate with other channels.
        for (rate, channels) in [(RATE, 1), (48_000, 2)] {
            let title = format!("impulses {rate}");
            let impulse = |rate: u32, channels: u32, ms: u32| {
                (0..rate * 3 * channels).map(move |n| if n / channels == rate / 1000 * ms { 0.8 } else { 0. })
            };
            // At 44.1 kHz a millisecond is no whole number of frames, so `rate / 1000 * ms` is a bit early.
            let first = wav(RATE, 1, impulse(RATE, 1, 700));
            let player = Player::play_decoder(first, 0, None, Default::default(), 1., &title).unwrap();
            assert!(player.blend_into(wav(rate, channels, impulse(rate, channels as u32, 800)), 0, blend(VolumeBlend::Overlap)));
            wait("the start of the blend", || player.take_handover());
            wait("the end of the blend", || !player.is_mixing());
            let heard = heard(&title);
            let peaks: Vec<usize> = (1..heard.len() - 1)
                .filter(|&n| heard[n] > 0.3 && heard[n] >= heard[n - 1] && heard[n] > heard[n + 1])
                .collect();
            assert_eq!(peaks.len(), 2, "{peaks:?}");
            // 1000 ms - the first impulse, + the second one - 500 ms.
            let second = (rate / 1000 * 800) as f64 * RATE as f64 / rate as f64;
            let expected = 44_100. - (44 * 700) as f64 + second - 22_050.;
            let distance = (peaks[1] - peaks[0]) as f64;
            assert!((distance - expected).abs() <= 1., "{distance} instead of {expected}");
        }
    }

    #[test]
    fn nothing_clicks_during_a_blend() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Then {
            Listen,
            Pause,
            SeekEarly,
            SeekLate,
            EndEarly,
        }
        let play = |volume: VolumeBlend, then: Then| {
            let title = format!("{volume:?} {then:?}");
            let tone = |hz: f32, ms: u32| {
                (0..RATE * ms / 1000).map(move |n| (n as f32 * std::f32::consts::TAU * hz / RATE as f32).sin() * 0.45)
            };
            let first = wav(RATE, 1, tone(220., if then == Then::EndEarly { 1201 } else { 4000 }));
            let second = wav(RATE, 1, tone(330., 3000));
            let player = Player::play_decoder(first, 4000, None, Default::default(), 1., &title).unwrap();
            let blend = Blend { eq: EqBlend::BassSwap, filter: FilterBlend::LowPass, ..blend(volume) };
            assert!(player.blend_into(second, 0, blend));
            wait("the start", || player.is_mixing());
            match then {
                Then::Listen | Then::EndEarly => {}
                Then::Pause => {
                    after(&title, 100, || player.pause());
                    after(&title, 250, || {});
                    let at = player.position_ms();
                    after(&title, 50, || {});
                    assert!(player.is_mixing() && player.position_ms() == at, "both wait");
                    player.resume();
                }
                Then::SeekEarly | Then::SeekLate => {
                    let (delay, target) = if then == Then::SeekEarly { (100, 2010) } else { (400, 1510) };
                    after(&title, delay, || {
                        assert!(player.is_mixing() && player.take_handover(), "{title}");
                        player.seek_ms(target).unwrap();
                        assert!(!player.is_mixing());
                        assert_eq!((player.total_ms(), player.position_ms()), (3000, target));
                    });
                }
            }
            wait("the end", || !player.is_mixing());
            if matches!(then, Then::Listen | Then::Pause | Then::EndEarly) {
                assert!(player.take_handover() && player.total_ms() == 3000);
            }
            after(&title, 250, || {});
            let heard = heard(&title);
            assert!(heard[heard.len() - 2000..].iter().any(|x| *x > 0.4), "{title}: it goes on");
            let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
            assert!(jump < 0.045, "{title}: a jump of {jump}, and both tones together make steps of 0.036");
        };
        // Each case also runs an output thread and two decoders.
        for batch in VolumeBlend::ALL.chunks(2) {
            thread::scope(|scope| {
                for &volume in batch {
                    for then in [Then::Listen, Then::Pause, Then::SeekEarly, Then::SeekLate, Then::EndEarly] {
                        scope.spawn(move || play(volume, then));
                    }
                }
            });
        }
    }

    fn start(reader: StreamDecoder, tempo: Option<Tempo>) -> Arc<Song> {
        let song = Arc::new(Song { level: reader.level.clone(), ..Song::new(RATE, 1, reader.duration_ms) });
        if let Some(tempo) = tempo {
            let mut q = song.queue.lock().unwrap();
            (q.tempo, q.generation) = (tempo, 1);
        }
        let ours = song.clone();
        thread::spawn(move || run_stream_producer(reader, song, RATE, 1));
        wait("the decoder", || ours.queue.lock().unwrap().is_ready());
        ours
    }
    /// Plays without a clock.
    fn play(mix: &mut Mix, blender: &mut Blender, frames: usize) -> Vec<f32> {
        let mut out = vec![0.; frames];
        let mut done = 0;
        let start = Instant::now();
        while done < frames {
            assert!(start.elapsed() < Duration::from_secs(10), "the decoder never came");
            match mix.fill(&mut out[done..], blender) {
                0 => thread::sleep(Duration::from_millis(1)),
                n => done += n,
            }
        }
        out
    }
    fn next(song: Arc<Song>, blend: Blend) -> Next {
        Next { song, blend, leave: 44_100, length: 22_050, at: 0, wait_for_input: false, bypassed: false }
    }

    #[test]
    fn a_song_made_loud_and_one_made_quiet_are_heard_alike() {
        let tone = |amp: f32| wav(RATE, 1, (0..RATE * 4).map(move |i| (i as f32 * 997. * std::f32::consts::TAU / RATE as f32).sin() * amp));
        let song = |amp: f32| {
            let mut reader = tone(amp);
            let level = Level::find(b"", true, move |_| Some(tone(amp)));
            level.wait(Duration::from_secs(10));
            reader.level = Some(level);
            start(reader, Some(Tempo::normal(0)))
        };
        let peak = |x: &[f32]| x.iter().fold(0f32, |a, x| a.max(x.abs()));
        let near = |x: &[f32], wanted: f32, what: &str| assert!((peak(x) - wanted).abs() < 0.02 * wanted, "{what}: {} is not {wanted}", peak(x));
        let mut blender = Blender::new(RATE, 1);
        for (amp, even, heard) in [(0.8, true, 0.2), (0.1, true, 0.2), (0.8, false, 0.8), (0.1, false, 0.1)] {
            let mut mix = Mix::new(song(amp), 1);
            mix.even = even;
            near(&play(&mut mix, &mut blender, 22_050), heard, "from its first frame");
            // Asked for the other way in the middle, it goes there without a step.
            (mix.even, mix.glide) = (!even, 1. / (EVEN_SECS * RATE as f32));
            let turn = play(&mut mix, &mut blender, 100);
            assert!((peak(&turn) / heard - 1.).abs() < 0.03, "{} after {heard}", peak(&turn));
            play(&mut mix, &mut blender, 44_100 * 3);
            near(&play(&mut mix, &mut blender, 4_410), if even { amp } else { 0.2 }, "a while later")
        }
        // Mixed into each other, both sides are as loud as they would be alone.
        let mut mix = Mix::new(song(0.8), 1);
        mix.even = true;
        mix.next = Some(next(song(0.1), blend(VolumeBlend::Overlap)));
        play(&mut mix, &mut blender, 44_100);
        near(&play(&mut mix, &mut blender, 11_025), 0.4, "both");
        assert!(mix.is_mixing());
        play(&mut mix, &mut blender, 11_025);
        near(&play(&mut mix, &mut blender, 4_410), 0.2, "the second alone")
    }
    #[test]
    fn the_position_in_the_song_is_right_at_another_speed_and_the_old_song_is_freed() {
        // The sound itself tells where it is from.
        let count = |rate: u32, secs: u32| (0..rate * secs).map(|n| (n % 30_000) as f32 / 32_767. + 1e-5);
        for rate in [RATE, 48_000] {
            let first = start(wav(RATE, 1, count(RATE, 3)), None);
            let old = Arc::downgrade(&first);
            let mut mix = Mix::new(first, 1);
            let mut blender = Blender::new(RATE, 1);
            let song = start(wav(rate, 1, count(rate, 20)), Some(Tempo::matched(22_050, 1.05, 22_050, RATE)));
            mix.next = Some(next(song, blend(VolumeBlend::Cut)));
            play(&mut mix, &mut blender, 44_100 + 12_000);
            assert!(mix.is_mixing() && mix.handovers == 1);
            assert!(mix.position().abs_diff(22_050 + 12_600) <= 1);
            for _ in 0..1100 {
                let expected = {
                    let q = mix.shown().queue.lock().unwrap();
                    q.tempo.position(q.played) * rate as f64 / RATE as f64 % 30_000.
                };
                let heard = play(&mut mix, &mut blender, 441)[0] as f64 * 32_767.;
                if expected < 29_998. && expected > 1. {
                    assert!((heard - expected).abs() < 1., "at {heard}, not at {expected}");
                }
            }
            assert!(!mix.is_mixing() && mix.next.is_none());
            // Half a second at 1.05 and eight that come down from there: 0.025 + 0.2 seconds ahead.
            let played = 12_000 + 1100 * 441;
            assert!(mix.position().abs_diff(22_050 + played + RATE as u64 * 225 / 1000) <= 1);
            wait("the old song to be freed", || old.strong_count() == 0);
        }
    }

    #[test]
    fn a_seek_drops_one_song_and_a_place_that_was_missed_starts_none() {
        let silence = || wav(RATE, 1, (0..RATE * 4).map(|_| 0.));
        let mut blender = Blender::new(RATE, 1);
        for (played, stays) in [(44_200, 1), (44_100 + 11_100, 1)] {
            let songs = [start(silence(), None), start(silence(), Some(Tempo::normal(0)))];
            let weak = songs.each_ref().map(Arc::downgrade);
            let [first, second] = songs;
            let mut mix = Mix::new(first, 1);
            mix.next = Some(next(second, blend(VolumeBlend::Smooth)));
            play(&mut mix, &mut blender, played);
            assert!(mix.is_mixing());
            mix.seek(60_000).unwrap();
            assert!(mix.next.is_none() && mix.position() == 60_000);
            assert!(std::ptr::eq(weak[stays].as_ptr(), &*mix.song));
            wait("the other song to be freed", || weak[1 - stays].strong_count() == 0);
            mix.song.stop();
        }
        // Behind the place, and with a decoder that brings nothing.
        let mut mix = Mix::new(start(silence(), None), 1);
        mix.next = Some(next(start(silence(), Some(Tempo::normal(0))), blend(VolumeBlend::Smooth)));
        mix.seek(44_110).unwrap();
        play(&mut mix, &mut blender, 30_000);
        assert!(!mix.is_mixing() && mix.position() == 74_110);
        mix.seek(40_000).unwrap();
        mix.next = Some(next(Arc::new(Song::new(RATE, 1, 4000)), blend(VolumeBlend::Smooth)));
        play(&mut mix, &mut blender, 30_000);
        assert!(!mix.is_mixing() && mix.handovers == 0 && mix.position() == 70_000);
    }
}

#[cfg(test)]
mod speeds {
    use super::clicks::{after, heard, wav};
    use super::*;
    use crate::{EqBlend, FilterBlend, VolumeBlend};

    const RATE: u32 = 44_100;
    const SLOW: Sound = Sound { speed: 0.8, hall: 0. };
    const FAST: Sound = Sound { speed: 1.25, hall: 0. };

    fn tone(hz: f32, secs: u32) -> impl Iterator<Item = f32> {
        (0..RATE * secs).map(move |n| (n as f32 * std::f32::consts::TAU * hz / RATE as f32).sin() * 0.45)
    }
    fn play(title: &str, sound: Sound) -> Player {
        Player::play_as(wav(RATE, 1, tone(400., 8)), 0, None, Default::default(), 1., title, sound).unwrap()
    }
    /// How high a tone is, from how often it goes up through zero.
    fn pitch(x: &[f32]) -> f32 {
        let ups: Vec<usize> = (1..x.len()).filter(|&n| x[n - 1] < 0. && x[n] >= 0.).collect();
        (ups.len() - 1) as f32 * RATE as f32 / (ups[ups.len() - 1] - ups[0]) as f32
    }
    fn jump(x: &[f32]) -> f32 {
        x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max)
    }

    #[test]
    fn a_slowed_song_is_lower_and_its_time_goes_by_slower() {
        let title = "slowed from the start";
        let player = play(title, SLOW);
        let mut at = [0; 2];
        after(title, 500, || at[0] = player.position_ms());
        after(title, 1000, || at[1] = player.position_ms());
        assert!((at[1] - at[0]).abs_diff(800) <= 9, "a second of it is {} ms of the song", at[1] - at[0]);
        assert!((pitch(&heard(title)[RATE as usize / 2..]) - 320.).abs() < 2.);
        // A place in the song stays the same place.
        after(title, 50, || {
            player.seek_ms(3_000).unwrap();
            assert_eq!(player.position_ms(), 3_000);
        });
        assert_eq!(player.total_ms(), 8_000);
    }

    #[test]
    fn the_speed_changes_in_the_middle_without_a_gap_a_click_or_a_leap() {
        let title = "speeds";
        let player = play(title, Sound::default());
        for (sound, hz) in [(SLOW, 320.), (FAST, 500.), (Sound::default(), 400.)] {
            let mut at = [0; 2];
            let frame = after(title, 400, || {
                at[0] = player.position_ms();
                // A slider that is dragged sends more than one.
                for part in [0.3, 0.6, 1.] {
                    assert!(!player.set_sound(Sound { speed: 1. + (sound.speed - 1.) * part, hall: 0. }));
                }
            });
            after(title, 400, || at[1] = player.position_ms());
            let expected = (400. * sound.speed) as u64;
            assert!((at[1] - at[0]).abs_diff(expected) <= 25, "{sound:?}: {} ms, not {expected}", at[1] - at[0]);
            let tape = heard(title);
            let new = pitch(&tape[frame + 8_000..frame + 17_000]);
            assert!((new - hz).abs() < 4., "{sound:?} sounds like {new} Hz");
            assert!(tape[frame..].chunks(441).all(|x| x.iter().any(|x| x.abs() > 0.3)), "{sound:?}: no gap");
            assert!(jump(&tape[frame - 1000..]) < 0.05, "{sound:?}: a jump of {}", jump(&tape[frame - 1000..]));
        }
        // Paused, it waits where it is.
        after(title, 50, || player.pause());
        after(title, 250, || {});
        let at = player.position_ms();
        after(title, 60, || assert!(!player.set_sound(SLOW)));
        after(title, 60, || {});
        assert_eq!(player.position_ms(), at);
        player.resume();
        after(title, 400, || {});
        assert!(player.position_ms().abs_diff(at + 320) <= 60, "{} after {at}", player.position_ms());
    }

    #[test]
    fn a_slowed_mix_meets_where_it_was_meant_to_and_a_new_speed_ends_it() {
        let blend = Blend { leave_ms: 1000, enter_ms: 500, length_ms: 600, speed: 1., volume: VolumeBlend::Smooth, eq: EqBlend::None, filter: FilterBlend::None, ..Default::default() };
        let title = "slowed mix";
        let player = play(title, SLOW);
        assert!(player.blend_into(wav(RATE, 1, tone(800., 8)), 0, blend));
        // It was made ready for another speed.
        assert!(player.set_sound(FAST));
        assert!(!player.set_sound(SLOW), "nothing waits any more");
        assert!(player.blend_into(wav(RATE, 1, tone(800., 8)), 0, blend));
        let start = Instant::now();
        while !player.take_handover() {
            assert!(player.position_ms() <= 1010, "at {} without the next song", player.position_ms());
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
        }
        assert!(player.position_ms().abs_diff(515) <= 20, "it begins at {}", player.position_ms());
        assert!(player.is_mixing());
        let mut at = 0;
        let frame = after(title, 200, || {
            assert!(player.is_mixing());
            at = player.position_ms();
            assert!(!player.set_sound(Sound::default()));
            assert!(!player.is_mixing() && !player.take_handover());
        });
        after(title, 400, || {});
        let tape = heard(title);
        assert!((pitch(&tape[frame + 8_000..]) - 800.).abs() < 4., "only the second song");
        assert!(player.position_ms().abs_diff(at + 400) <= 25);
        assert!(jump(&tape) < 0.09, "a jump of {}", jump(&tape));
    }

    #[test]
    fn a_room_is_heard_without_the_equalizer() {
        let title = "room";
        let clicks = (0..RATE * 4).map(|n| if n % RATE == RATE / 2 { 0.9 } else { 0. });
        let player = Player::play_as(wav(RATE, 1, clicks), 0, None, Default::default(), 1., title, Sound { speed: 1., hall: 0.6 }).unwrap();
        after(title, 1300, || assert!(!player.set_sound(Sound::default())));
        after(title, 1200, || {});
        let tape = heard(title);
        let after_click = |n: usize| {
            let at = RATE as usize * n + tape[RATE as usize * n..].iter().position(|x| *x > 0.4).unwrap();
            tape[at + 4_000..at + 9_000].iter().fold(0f32, |m, x| m.max(x.abs()))
        };
        assert!(after_click(0) > 1e-3, "{}", after_click(0));
        assert!(after_click(1) == 0., "{}", after_click(1));
    }
}

#[test]
fn a_cut_in_the_sound_does_not_click() {
    let tone = |n: usize| (n as f32 * std::f32::consts::TAU * 220. / 44_100.).cos();
    let mut splice = Splice::new(1, 44_100);
    let mut heard = Vec::new();
    let mut play = |splice: &mut Splice, x: f32| {
        let mut frame = [x];
        splice.frame(&mut frame);
        heard.push(frame[0])
    };
    (0..801).for_each(|n| play(&mut splice, tone(n)));
    // The decoder is late, and then goes on somewhere else.
    splice.cut();
    (0..400).for_each(|_| play(&mut splice, 0.));
    splice.cut();
    let step = 1. / (FADE_SECS * 44_100.);
    (0..8000).for_each(|n| play(&mut splice, tone(n + 57) * (n as f32 * step).min(1.)));
    let jump = heard.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
    assert!(jump < 0.04, "a jump of {jump}, and the tone itself makes steps of 0.03");
    assert!(heard.iter().all(|x| x.abs() <= 1.), "and nothing gets louder than the music");
    assert_eq!(*heard.last().unwrap(), tone(8056), "after that the music is untouched");
}

#[cfg(test)]
mod ring_tests {
    use super::*;

    #[test]
    fn sample_ring_wraps_without_losing_order() {
        let mut ring = SampleRing::with_capacity(5);
        ring.push(&[1., 2., 3.]);
        let mut out = [0.; 2];
        assert_eq!(ring.take(&mut out), 2);
        assert_eq!(out, [1., 2.]);
        ring.push(&[4., 5., 6., 7.]);
        let mut rest = [0.; 8];
        assert_eq!(ring.take(&mut rest), 5);
        assert_eq!(&rest[..5], &[3., 4., 5., 6., 7.]);
        assert!(ring.is_empty());
        ring.push(&[8., 9., 10., 11., 12., 13.]);
        assert_eq!(ring.len(), 5);
        assert_eq!(ring.take(&mut rest), 5);
        assert_eq!(&rest[..5], &[8., 9., 10., 11., 12.]);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn alsa_devices_are_listed_once() {
        let (mic, screen) = ("fifine Microphone, USB Audio", "HDA ATI HDMI, PL2445H");
        let list = [
            (
                "alsa:null",
                "Discard all samples (playback) or generate zero samples (capture)",
            ),
            ("alsa:default", "Default ALSA Output"),
            ("alsa:plughw:CARD=HDMI,DEV=10", screen),
            ("alsa:sysdefault:CARD=Microphone", mic),
            ("alsa:front:CARD=Microphone,DEV=0", mic),
            ("alsa:surround51:CARD=Microphone,DEV=0", mic),
            ("alsa:hdmi:CARD=HDMI,DEV=4", screen),
            ("alsa:hw:CARD=0,DEV=0", mic),
            ("alsa:plughw:CARD=0,DEV=0", mic),
            // Two screens of the same model.
            ("alsa:plughw:CARD=2,DEV=10", screen),
            ("alsa:plughw:CARD=2,DEV=11", screen),
        ];
        let list = list
            .map(|(id, name)| (id.to_owned(), name.to_owned()))
            .to_vec();
        let ids: Vec<_> = one_way_each(list).into_iter().map(|(id, _)| id).collect();
        assert_eq!(
            ids,
            [
                "alsa:sysdefault:CARD=Microphone",
                "alsa:plughw:CARD=2,DEV=10",
                "alsa:plughw:CARD=2,DEV=11"
            ]
        );
    }
}
