//! Short snippets of a song, as a game of guessing songs plays them. A snippet has an output of
//! its own and keeps the main one silent while it sounds. It leaves alone all that tells what
//! plays: the song, the transport, the queue and the context. Media controls, Discord, Connect,
//! its play reports and the listening stats read only those, so none of them learns of a snippet.
use super::*;
use loader::Settled;

/// How long a snippet may take to start, download included.
const LOAD_TIMEOUT: Duration = Duration::from_millis(if cfg!(test) { 1500 } else { 12_000 });
/// How long an output takes to fade in after a resume, and out after a pause.
const FADE_MS: u64 = 120;
/// An output told to pause is silent by then, and can go.
const FADED: Duration = Duration::from_millis(250);
/// How long after its length a snippet that does not come to its end has stalled.
const STALL: Duration = Duration::from_secs(5);

/// Where a snippet begins in its song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AuditionStart {
    Ms(u64),
    /// A part of the length of the song, from 0 to 1, for a song whose length the caller does
    /// not know. It is taken of the length the decoder finds.
    Fraction(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AuditionPhase {
    /// The song is on its way: from the cache, a download or a file of this computer.
    Loading,
    Playing,
    /// It was heard to its end, or stopped, or another took its place.
    Ended,
    /// It cannot be played, or did not load in time. Nothing was heard.
    Failed(String),
}

/// The snippet of [`Player::audition`] with this id. Another call replaces it, with a new id.
#[derive(Clone, Debug, PartialEq)]
pub struct AuditionState {
    pub id: u64,
    pub uri: String,
    pub phase: AuditionPhase,
    /// How much of it was heard so far, by the clock of its output.
    pub heard_ms: u64,
    /// The length of the song as decoded, once it is known.
    pub duration_ms: Option<u64>,
}

struct Snippet {
    track: Track,
    start: AuditionStart,
    for_ms: u64,
    asked: Instant,
    /// The download of a song that was not in the cache.
    load: Option<Arc<Load>>,
    output: Option<AudioOutput>,
    /// Where it begins in the song, once that is known.
    from_ms: u64,
    began: Option<Instant>,
    /// When its output was told to fade out at the end.
    ending: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Auditions {
    current: Option<Snippet>,
    /// Outputs of snippets that fade out, and when they were told to.
    fading: Vec<(AudioOutput, Instant)>,
    /// A snippet paused the main output and has not resumed it yet.
    pub(super) holds_main: bool,
}

impl Engine {
    pub(super) fn start_audition(&mut self, id: u64, track: Track, start: AuditionStart, for_ms: u64) {
        // The main output stays held, so that it is not heard between two snippets.
        self.fade_snippet();
        self.state.audition = Some(AuditionState {
            id,
            uri: track.uri.clone(),
            phase: AuditionPhase::Loading,
            heard_ms: 0,
            duration_ms: None,
        });
        self.audition.current = Some(Snippet {
            track,
            start,
            for_ms,
            asked: Instant::now(),
            load: None,
            output: None,
            from_ms: 0,
            began: None,
            ending: None,
        });
        self.publish();
        self.audition_tick();
    }

    /// Ends the snippet at once, with the fade of its output.
    pub(super) fn stop_audition(&mut self) {
        self.end_audition(AuditionPhase::Ended);
    }

    /// A command that makes the main output sound ends a snippet, as it ends a mix preview.
    /// Pausing the main playback, seeking in it or a prefetch leave the snippet alone.
    pub(super) fn audition_before(&mut self, command: &PlayerCommand) {
        let Some(snippet) = &self.audition.current else {
            return;
        };
        let ends = match command {
            PlayerCommand::SetVolume(v) => {
                if let Some(out) = &snippet.output {
                    out.set_volume(v.clamp(0., 1.5));
                }
                false
            }
            PlayerCommand::PlayContext { .. }
            | PlayerCommand::PlayTrack(_)
            | PlayerCommand::Next
            | PlayerCommand::Previous
            | PlayerCommand::PreviousSong
            | PlayerCommand::PlayUpcoming(_)
            | PlayerCommand::Stop
            | PlayerCommand::PreviewMix { .. } => true,
            PlayerCommand::EditMix { audition, .. } => *audition,
            PlayerCommand::Transfer { paused, .. } | PlayerCommand::SetPaused(paused) => !paused,
            PlayerCommand::TogglePause => !(self.state.playing || self.state.audio_loading),
            _ => false,
        };
        if ends {
            self.stop_audition();
        }
    }

    /// Keeps a snippet going, on the ticks of whichever loop of the engine runs. `true` while
    /// there is one to look after, or an output that still fades.
    pub(super) fn audition_tick(&mut self) -> bool {
        self.audition.fading.retain(|(_, at)| at.elapsed() < FADED);
        if self.audition.current.as_ref().is_some_and(|s| s.output.is_none()) {
            match self.open_snippet() {
                Ok(Some(decoder)) => {
                    if let Err(e) = self.cue_snippet(decoder) {
                        self.end_audition(AuditionPhase::Failed(e));
                    }
                }
                Ok(None) => {
                    if self.audition.current.as_ref().is_some_and(|s| s.asked.elapsed() > LOAD_TIMEOUT) {
                        self.end_audition(AuditionPhase::Failed("the song took too long to load".into()));
                    }
                }
                Err(e) => self.end_audition(AuditionPhase::Failed(e)),
            }
        }
        if self.audition.current.as_ref().is_some_and(|s| s.output.is_some()) {
            self.follow_snippet();
        }
        self.audition.current.is_some() || !self.audition.fading.is_empty()
    }

    /// The decoder of the snippet's song, `None` while the song is on its way. A file of this
    /// computer opens as it is, a song of Spotify or YouTube Music from the cache, or from the
    /// download that fills it once all of it is there, as for the main playback.
    fn open_snippet(&mut self) -> Result<Option<StreamDecoder>, String> {
        let Some(uri) = self.audition.current.as_ref().map(|s| s.track.uri.clone()) else {
            return Ok(None);
        };
        if uri.is_empty() {
            return Err("nothing to play".into());
        }
        if rustify_core::local_files::is_local_uri(&uri) {
            let path = rustify_core::local_files::path_for_uri(&uri)
                .ok_or("local file is not registered")?;
            return StreamDecoder::file(&path).map(Some);
        }
        if let Some((_, decoder)) = self
            .open_cached(&uri)
            .or_else(|| self.open_cached(&known_relink(&uri)?))
        {
            return Ok(Some(decoder));
        }
        let load = match self.audition.current.as_ref().and_then(|s| s.load.clone()) {
            Some(load) => load,
            None => {
                // Joins a prefetch of the same song.
                let load = self.loader.open(&uri, true);
                if let Some(s) = self.audition.current.as_mut() {
                    s.load = Some(load.clone());
                }
                load
            }
        };
        match load.settled() {
            None => Ok(None),
            Some(Settled::Complete(audio)) => StreamDecoder::growing(audio).map(Some),
            // Gone from the cache since, or broken: it is fetched again.
            Some(Settled::Cached) => {
                if let Some(s) = self.audition.current.as_mut() {
                    s.load = None;
                }
                Ok(None)
            }
            Some(Settled::Failed(e)) => Err(e),
        }
    }

    /// Opens the output of the snippet where it begins, and lets it fade in as the main one
    /// fades out.
    fn cue_snippet(&mut self, decoder: StreamDecoder) -> Result<(), String> {
        let output = AudioOutput::cue_decoder(
            decoder, 0, self.output.as_deref(), self.eq.clone(), self.state.volume,
        )?;
        let Some(snippet) = self.audition.current.as_mut() else {
            return Ok(());
        };
        let length = match output.total_ms() {
            0 if snippet.track.duration_ms > 0 => snippet.track.duration_ms,
            0 => youtube::known_duration(&snippet.track.uri).unwrap_or(0),
            ms => ms,
        };
        let from = match snippet.start {
            AuditionStart::Ms(ms) => ms,
            AuditionStart::Fraction(part) => (length as f64 * f64::from(part.clamp(0., 1.))) as u64,
        };
        // All of it fits before the end of the song.
        let from = if length > 0 { from.min(length.saturating_sub(snippet.for_ms)) } else { from };
        output.seek_ms(from)?;
        output.resume();
        snippet.from_ms = from;
        snippet.output = Some(output);
        snippet.began = Some(Instant::now());
        if let Some(main) = &self.player {
            main.pause();
        }
        self.audition.holds_main = true;
        if let Some(s) = &mut self.state.audition {
            s.phase = AuditionPhase::Playing;
            s.duration_ms = (length > 0).then_some(length);
        }
        self.publish();
        Ok(())
    }

    /// Follows the clock of the snippet's output, and ends the snippet once its length was heard.
    fn follow_snippet(&mut self) {
        let Some(snippet) = self.audition.current.as_mut() else {
            return;
        };
        let Some(out) = &snippet.output else {
            return;
        };
        let heard = out.position_ms().saturating_sub(snippet.from_ms).min(snippet.for_ms);
        let end = if let Some(e) = out.stream_error() {
            Some(AuditionPhase::Failed(e))
        } else if out.is_lost() {
            Some(AuditionPhase::Failed("the audio output went away".into()))
        } else if out.is_finished()
            || heard >= snippet.for_ms
            || snippet.ending.is_some_and(|at| at.elapsed() >= FADED)
        {
            Some(AuditionPhase::Ended)
        } else if snippet
            .began
            .is_some_and(|at| at.elapsed() > Duration::from_millis(snippet.for_ms) + STALL)
        {
            Some(AuditionPhase::Failed("the song stopped playing".into()))
        } else {
            None
        };
        // The output fades out over the last part by itself.
        if end.is_none() && snippet.ending.is_none() && heard + FADE_MS >= snippet.for_ms {
            out.pause();
            snippet.ending = Some(Instant::now());
        }
        if let Some(s) = self.state.audition.as_mut().filter(|s| s.heard_ms != heard) {
            s.heard_ms = heard;
            if end.is_none() {
                self.publish();
            }
        }
        if let Some(phase) = end {
            self.end_audition(phase);
        }
    }

    /// The snippet is over: its output fades out, and the main one goes on if the transport
    /// says that it plays. One the game paused stays paused.
    fn end_audition(&mut self, phase: AuditionPhase) {
        self.fade_snippet();
        if std::mem::take(&mut self.audition.holds_main) {
            if let Some(player) = self.player.as_ref().filter(|_| self.state.is_playing()) {
                player.resume();
            }
        }
        if let Some(s) = self
            .state
            .audition
            .as_mut()
            .filter(|s| matches!(s.phase, AuditionPhase::Loading | AuditionPhase::Playing))
        {
            s.phase = phase;
            self.publish();
        }
    }

    /// Lets the output of the snippet fade out, and forgets the snippet.
    fn fade_snippet(&mut self) {
        if let Some(out) = self.audition.current.take().and_then(|s| s.output) {
            out.pause();
            self.audition.fading.push((out, Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blends::{play, songs, title, until};

    fn engine() -> Engine {
        let (_, rx) = mpsc::channel();
        let dir = std::env::temp_dir().join(format!("rustify-audition-{}", std::process::id()));
        let cache = AudioCache::new(dir, 1 << 20);
        let loader = Loader::new(ApiClient::new("test"), cache.clone()).unwrap();
        Engine::new(Default::default(), rx, loader, cache, Arc::new(EqShared::new()))
    }

    /// Ticks the engine as its loops do, until the snippet is as `done` wants it.
    fn tick_until(engine: &mut Engine, done: impl Fn(&AuditionState) -> bool) -> AuditionState {
        let start = Instant::now();
        loop {
            engine.audition_tick();
            let state = engine.state.audition.clone().expect("a snippet");
            if done(&state) {
                return state;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "waited in vain: {state:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn snippet(state: &PlayerState, id: u64) -> Option<AuditionState> {
        state.audition.clone().filter(|a| a.id == id)
    }

    fn is(state: &PlayerState, id: u64, phase: AuditionPhase) -> bool {
        snippet(state, id).is_some_and(|a| a.phase == phase)
    }

    /// Pauses the main playback as the game does, and waits for the fade of the pause.
    fn paused(player: &Player) -> Arc<PlayerState> {
        player.send(PlayerCommand::SetPaused(true));
        until(player, "paused", |s| s.paused);
        std::thread::sleep(Duration::from_millis(300));
        player.snapshot()
    }

    /// What tells what plays, to media controls, Discord, Connect and the stats, is as it was.
    fn untouched(before: &PlayerState) -> impl Fn(&PlayerState) + '_ {
        move |s| {
            assert_eq!(
                s.now_playing.as_ref().map(|t| &t.uri),
                before.now_playing.as_ref().map(|t| &t.uri)
            );
            assert_eq!(
                (s.playing, s.paused, s.audio_loading, s.position_ms, s.duration_ms),
                (before.playing, before.paused, before.audio_loading, before.position_ms, before.duration_ms)
            );
            assert_eq!(
                (s.playback_generation, s.finished_serial, s.context_revision, s.context_index),
                (before.playback_generation, before.finished_serial, before.context_revision, before.context_index)
            );
            assert_eq!((&s.context_uri, s.volume, s.mix_preview), (&before.context_uri, before.volume, None));
            assert!(Arc::ptr_eq(&s.upcoming, &before.upcoming), "the queue changed");
        }
    }

    #[test]
    fn a_snippet_starts_where_it_is_asked_to_and_fits_in_the_song() {
        let songs = songs();
        let mut engine = engine();
        let cases = [
            (AuditionStart::Ms(1000), 1000),
            (AuditionStart::Fraction(0.5), 1500),
            (AuditionStart::Ms(2900), 2400),
            (AuditionStart::Fraction(1.), 2400),
            (AuditionStart::Fraction(f32::NAN), 0),
        ];
        for (id, (start, from)) in (1..).zip(cases) {
            engine.start_audition(id, songs[1].clone(), start, 600);
            let state = tick_until(&mut engine, |s| s.phase == AuditionPhase::Playing && s.heard_ms >= 100);
            assert_eq!((state.id, state.duration_ms), (id, Some(3000)));
            let snippet = engine.audition.current.as_ref().unwrap();
            assert_eq!(snippet.from_ms, from, "{start:?}");
            let at = snippet.output.as_ref().unwrap().position_ms();
            assert!((from + 100..=from + 600).contains(&at), "{start:?} is at {at}");
            assert!(engine.audition.holds_main);
        }
        engine.stop_audition();
        assert!(engine.audition.current.is_none() && !engine.audition.holds_main);
        assert_eq!(engine.state.audition.as_ref().unwrap().phase, AuditionPhase::Ended);
        // The outputs that faded out go once they are silent.
        assert!(engine.audition_tick());
        std::thread::sleep(FADED);
        assert!(!engine.audition_tick());
    }

    #[test]
    fn a_snippet_that_does_not_load_fails_in_time() {
        let mut engine = engine();
        let track = |id: &str| Track { uri: format!("spotify:track:{id}"), playable: true, ..Default::default() };
        let _slow = engine.loader.stalled("spotify:track:slow");
        let start = Instant::now();
        engine.start_audition(1, track("slow"), AuditionStart::Ms(0), 1000);
        let state = tick_until(&mut engine, |s| s.phase != AuditionPhase::Loading);
        assert!(matches!(state.phase, AuditionPhase::Failed(_)), "{state:?}");
        assert!(start.elapsed() >= LOAD_TIMEOUT);
        // A download that breaks off fails it at once, and says why.
        let broken = engine.loader.stalled("spotify:track:broken");
        engine.start_audition(2, track("broken"), AuditionStart::Ms(0), 1000);
        let start = Instant::now();
        engine.loader.cancel(&broken);
        let state = tick_until(&mut engine, |s| s.phase != AuditionPhase::Loading);
        assert_eq!(state.phase, AuditionPhase::Failed("download cancelled".into()));
        assert!(start.elapsed() < LOAD_TIMEOUT);
        assert!(engine.audition.current.is_none() && !engine.audition.holds_main);
        assert!(engine.state.error.is_none() && engine.state.now_playing.is_none());
    }

    #[test]
    fn a_snippet_leaves_what_plays_alone_and_ends_by_itself() {
        let (player, tracks) = play(0);
        let before = paused(&player);
        let same = untouched(&before);
        let id = player.audition(tracks[2].clone(), AuditionStart::Fraction(0.25), 700);
        let playing = until(&player, "the snippet", |s| {
            same(s);
            snippet(s, id).is_some_and(|a| a.phase == AuditionPhase::Playing && a.heard_ms > 0)
        });
        let began = Instant::now();
        let a = snippet(&playing, id).unwrap();
        assert_eq!((a.uri.as_str(), a.duration_ms), (tracks[2].uri.as_str(), Some(3000)));
        let ended = until(&player, "its end", |s| {
            same(s);
            assert!(snippet(s, id).is_some_and(|a| !matches!(a.phase, AuditionPhase::Failed(_))));
            is(s, id, AuditionPhase::Ended)
        });
        let took = began.elapsed();
        let heard = snippet(&ended, id).unwrap().heard_ms;
        assert!((500..=700).contains(&heard), "heard {heard} ms");
        assert!(took >= Duration::from_millis(300) && took < Duration::from_millis(2000), "{took:?}");
        // Nothing resumes the main playback afterwards.
        std::thread::sleep(Duration::from_millis(300));
        let after = player.snapshot();
        same(&after);
        assert_eq!(snippet(&after, id).unwrap(), snippet(&ended, id).unwrap());
    }

    #[test]
    fn a_snippet_can_be_replaced_stopped_or_taken_over_by_play() {
        let (player, tracks) = play(0);
        let before = paused(&player);
        let same = untouched(&before);
        let first = player.audition(tracks[1].clone(), AuditionStart::Ms(0), 2500);
        until(&player, "the first snippet", |s| {
            same(s);
            snippet(s, first).is_some_and(|a| a.phase == AuditionPhase::Playing && a.heard_ms > 200)
        });
        let second = player.audition(tracks[3].clone(), AuditionStart::Ms(500), 2500);
        assert!(second > first);
        let replaced = until(&player, "the second snippet", |s| {
            same(s);
            let a = s.audition.as_ref().unwrap();
            assert!(a.id == first || a.id == second, "{a:?}");
            a.id == second && a.phase == AuditionPhase::Playing && a.heard_ms > 200
        });
        assert_eq!(snippet(&replaced, second).unwrap().uri, tracks[3].uri);
        let stopping = Instant::now();
        player.stop_audition();
        let stopped = until(&player, "the stop", |s| {
            same(s);
            assert_eq!(s.audition.as_ref().unwrap().id, second);
            is(s, second, AuditionPhase::Ended)
        });
        assert!(stopping.elapsed() < Duration::from_millis(500));
        assert!(snippet(&stopped, second).unwrap().heard_ms < 2000);
        std::thread::sleep(Duration::from_millis(300));
        same(&player.snapshot());
        assert_eq!(snippet(&player.snapshot(), second), snippet(&stopped, second));

        // Play on the main playback ends a snippet, and the main song goes on where it was.
        let third = player.audition(tracks[1].clone(), AuditionStart::Ms(0), 2500);
        until(&player, "the third snippet", |s| is(s, third, AuditionPhase::Playing));
        player.send(PlayerCommand::SetPaused(false));
        let resumed = until(&player, "the main song", |s| s.is_playing() && is(s, third, AuditionPhase::Ended));
        assert_eq!(title(&resumed), "a");
        assert_eq!(resumed.playback_generation, before.playback_generation);
        until(&player, "the main song going on", |s| s.position_ms > before.position_ms);
    }

    #[test]
    fn a_snippet_that_cannot_be_played_fails_and_leaves_what_plays_alone() {
        let (player, tracks) = play(0);
        let before = paused(&player);
        let same = untouched(&before);
        let mut gone = tracks[3].clone();
        gone.uri.push('x');
        let asked = Instant::now();
        let id = player.audition(gone, AuditionStart::Ms(0), 1000);
        let failed = until(&player, "the failure", |s| {
            same(s);
            snippet(s, id).is_some_and(|a| matches!(a.phase, AuditionPhase::Failed(_)))
        });
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert_eq!(snippet(&failed, id).unwrap().heard_ms, 0);
        // The next one plays.
        let next = player.audition(tracks[1].clone(), AuditionStart::Ms(0), 300);
        until(&player, "the next snippet", |s| {
            same(s);
            is(s, next, AuditionPhase::Ended)
        });
    }

    #[test]
    fn the_main_song_is_silent_under_a_snippet() {
        let (player, tracks) = play(0);
        let start = until(&player, "a moment of the main song", |s| s.position_ms >= 200);
        let id = player.audition(tracks[1].clone(), AuditionStart::Ms(1000), 600);
        let playing = until(&player, "the snippet", |s| is(s, id, AuditionPhase::Playing));
        let ended = until(&player, "its end", |s| {
            assert!(s.is_playing() && title(s) == "a");
            assert_eq!(s.playback_generation, start.playback_generation);
            is(s, id, AuditionPhase::Ended)
        });
        // The main output was paused under it: its clock moved by its fade, not by the snippet.
        let resumed = until(&player, "the main song again", |s| s.position_ms > ended.position_ms);
        assert!(
            resumed.position_ms < playing.position_ms + 450,
            "from {} to {} under a snippet of 600 ms",
            playing.position_ms,
            resumed.position_ms
        );
        assert!(resumed.is_playing() && title(&resumed) == "a");
    }
}
