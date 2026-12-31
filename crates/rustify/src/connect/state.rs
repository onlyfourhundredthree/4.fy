use super::*;
use rustify_player::UpcomingSource;

pub(super) fn item(uri: &str) -> bool {
    let Some((kind, id)) = uri.rsplit_once(':') else {
        return false;
    };
    matches!(kind, "spotify:track" | "spotify:episode") && valid_id(id)
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn provided(track: &Track, provider: &str, index: usize) -> ProvidedTrack {
    let mut metadata = HashMap::from([
        ("title".into(), track.title.clone()),
        ("artist_name".into(), track.artist_names.clone()),
        ("duration".into(), track.duration_ms.to_string()),
    ]);
    if let Some(album) = &track.album {
        metadata.insert("album_title".into(), album.name.clone());
    }
    if let Some(url) = track.art.pick(640) {
        if let Some(id) = url.strip_prefix("https://i.scdn.co/image/") {
            metadata.insert("image_url".into(), format!("spotify:image:{id}"));
        }
    }
    let (uri, provider) = if track.narration.is_some() {
        metadata.insert("is_narration".into(), "true".into());
        metadata.insert("lexicon_set_type".into(), "your_dj".into());
        ("spotify:media:0000000000000000000000".into(), "narration")
    } else {
        (track.uri.clone(), provider)
    };
    ProvidedTrack {
        uri,
        uid: format!("{provider}:{index}"),
        metadata,
        provider: provider.into(),
        album_uri: track
            .album
            .as_ref()
            .map(|a| a.uri.clone())
            .unwrap_or_default(),
        artist_uri: track
            .artists
            .first()
            .map(|a| a.uri.clone())
            .unwrap_or_default(),
        ..Default::default()
    }
}

fn context_track(t: &ProvidedTrack) -> ContextTrack {
    ContextTrack {
        uri: t.uri.clone(),
        uid: t.uid.clone(),
        ..Default::default()
    }
}

fn transfer_data(remote: &RemoteState) -> TransferState {
    let mut page = ContextPage::new();
    page.tracks.push(context_track(&remote.track));
    let mut queue = Queue::new();
    for next in &remote.next_tracks {
        if next.provider == "queue" {
            queue.tracks.push(context_track(next));
        } else {
            page.tracks.push(context_track(next));
        }
    }
    TransferState {
        options: remote.options.clone(),
        playback: MessageField::some(Playback {
            timestamp: remote.timestamp,
            position_as_of_timestamp: remote.position_as_of_timestamp as i32,
            playback_speed: 1.,
            is_paused: remote.is_paused,
            current_track: MessageField::some(context_track(&remote.track)),
            ..Default::default()
        }),
        current_session: MessageField::some(Session {
            context: MessageField::some(PlaybackContext {
                uri: remote.context_uri.clone(),
                pages: vec![page],
                ..Default::default()
            }),
            current_uid: remote.track.uid.clone(),
            original_session_id: remote.session_id.clone(),
            ..Default::default()
        }),
        queue: MessageField::some(queue),
        logical_playback_identifier: remote.logical_playback_identifier.clone(),
        ..Default::default()
    }
}

fn active(s: &PlayerState) -> bool {
    (s.is_playing() || s.audio_loading) && controllable(s)
}

pub(super) fn controllable(s: &PlayerState) -> bool {
    s.now_playing.as_ref().is_some_and(|t| {
        item(&t.uri) || (s.context_uri == rustify_core::dj::URI && t.narration.is_some())
    })
}

/// The quality fields reported to Spotify Connect, taken from the stream
/// Fourify is actually playing rather than fixed constants.
fn playback_quality(
    quality: rustify_core::spclient::AudioQuality,
    format: Option<u32>,
    sample_rate: u32,
) -> PlaybackQuality {
    use rustify_core::spclient::AudioQuality;
    // BitrateLevel: unknown 0, low 1, normal 2, high 3, very_high 4,
    // hifi 5, hifi24 6. HiFiStatus: none 0, off 1, on 2.
    let (bitrate_level, hifi_status, bit_depth) = match format {
        Some(22) => (6, 2, 24),
        Some(16) => (5, 2, 16),
        Some(2) => (4, 1, 0),
        Some(1) => (3, 1, 0),
        Some(0) => (2, 1, 0),
        _ => (0, 1, 0),
    };
    let target = match quality {
        AudioQuality::Auto => bitrate_level,
        AudioQuality::Lossless => 5,
        AudioQuality::VeryHigh => 4,
        AudioQuality::High => 3,
        AudioQuality::Normal | AudioQuality::Low => 2,
    };
    let local = format == Some(100);
    PlaybackQuality {
        bitrate_level,
        // best_matching for streams, local_file for a local track.
        strategy: if local { 5 } else { 1 },
        target_bitrate_level: target,
        target_bitrate_available: target != 0 && bitrate_level >= target,
        hifi_status,
        playing_sample_rate_hz: sample_rate as i32,
        playing_bit_depth: bit_depth,
        ..Default::default()
    }
}

/// How long Spotify sees a pause when a private session begins.
const SWITCH_PAUSE: Duration = Duration::from_millis(1500);
/// How long nothing may play before this device gives up its place: between two songs, or after
/// one that failed. Given up at once, the place was free for another device at every song.
const GAP: Duration = Duration::from_millis(1500);
/// How long the player may take to get to a command.
const TAKE_UP: Duration = Duration::from_secs(3);
/// How long the music still counts as moved to a device that has stopped.
const MOVED: Duration = Duration::from_secs(60);

pub(super) struct Publisher {
    pub request: PutStateRequest,
    previous: Arc<PlayerState>,
    sent: Instant,
    dirty: bool,
    /// A command to play came: the player's `playback_generation` before it, and when.
    activating: Option<(u64, Instant)>,
    /// Since when nothing plays, while this device keeps its place.
    gap: Option<Instant>,
    /// The device the music was moved to from this one, and when it was last known to have it.
    moved_to: Option<(String, Instant)>,
    pub yielding: bool,
    revision: i64,
    needs_state_updates: bool,
    /// Whether Spotify keeps what plays to itself.
    pub private: Arc<AtomicBool>,
    switching: Option<Instant>,
    /// Send the song as a new playback.
    restart: bool,
}

impl Publisher {
    pub fn new(id: &str, s: Arc<PlayerState>) -> Self {
        Self {
            request: initial(id, s.volume),
            previous: s,
            sent: Instant::now(),
            dirty: false,
            activating: None,
            gap: None,
            moved_to: None,
            yielding: false,
            revision: 0,
            needs_state_updates: false,
            private: Arc::new(AtomicBool::new(true)),
            switching: None,
            restart: false,
        }
    }

    /// The first message of a connection.
    pub fn registration(&mut self, volume: f32) -> PutStateRequest {
        if !self.request.is_active {
            self.set_private(self.private.load(Ordering::Relaxed));
        }
        let info = &self.request.device.device_info;
        let mut r = initial(&info.device_id, volume);
        let dev = r.device.mut_or_insert_default();
        dev.device_info.mut_or_insert_default().is_private_session = info.is_private_session;
        r
    }

    fn set_private(&mut self, on: bool) {
        let dev = self.request.device.mut_or_insert_default();
        dev.device_info.mut_or_insert_default().is_private_session = on;
    }

    pub fn acknowledge(&mut self, from: String, message: u32) {
        self.request.last_command_sent_by_device_id = from;
        self.request.last_command_message_id = message;
        self.dirty = true;
    }

    /// The player got a command to play, when its `playback_generation` was `before`. Until it
    /// has changed, the player still tells of the song from before the command.
    pub fn activate(&mut self, before: u64) {
        self.yielding = false;
        self.moved_to = None;
        self.activating = Some((before, Instant::now()));
    }

    /// The device that the listener moved the music to from this one, if `cluster` has it there
    /// still, or it had it until a moment ago.
    pub fn moved_to(&self, cluster: Option<&ClusterView>) -> Option<&str> {
        let (id, seen) = self.moved_to.as_ref()?;
        if self.request.is_active || self.activating.is_some() {
            return None;
        }
        let active = cluster.map_or("", |c| c.active_device_id.as_str());
        (active == id || active.is_empty() && seen.elapsed() < MOVED).then_some(id.as_str())
    }

    // Keep ownership across transport failures only. Registration is always
    // passive so we can see if someone else took over while we were offline.
    pub fn registered(&mut self, cluster: &Cluster) -> bool {
        self.request.last_command_sent_by_device_id.clear();
        self.request.last_command_message_id = 0;
        self.revision = i64::MIN;
        self.dirty = self.request.is_active;
        self.observe(cluster)
    }

    pub fn observe(&mut self, cluster: &Cluster) -> bool {
        let active = cluster.active_device_id.as_str();
        let elsewhere = !active.is_empty() && active != self.request.device.device_info.device_id;
        if let Some((_, seen)) = self.moved_to.as_mut().filter(|(id, _)| id == active) {
            *seen = Instant::now();
        }
        if cluster.changed_timestamp_ms <= self.revision {
            return false;
        }
        self.revision = cluster.changed_timestamp_ms;
        if cluster.needs_state_updates && !self.needs_state_updates && self.request.is_active {
            self.dirty = true;
        }
        self.needs_state_updates = cluster.needs_state_updates;
        let yields = self.request.is_active && self.activating.is_none() && !self.yielding && elsewhere;
        // From the device that took the music it may go on to a third one.
        if yields || elsewhere && self.moved_to.is_some() {
            self.moved_to = Some((active.into(), Instant::now()));
        }
        if yields {
            self.yielding = true;
            self.dirty = true;
        }
        yields
    }

    /// Spotify tells Discord nothing about a private session, not even that one has begun. So the
    /// song has to pause first, or it stays in Discord until it ends. The other way round Discord
    /// takes notice of a new playback only, and the song that plays becomes one.
    pub fn update(&mut self, s: Arc<PlayerState>) -> bool {
        let private = self.private.load(Ordering::Relaxed);
        if self.switching.is_some_and(|at| at.elapsed() < SWITCH_PAUSE) {
            return false;
        }
        let paused = self.switching.take().is_some();
        if paused || self.request.device.device_info.is_private_session != private {
            self.dirty = true;
            if private && !paused && self.request.is_active && !self.yielding && s.is_playing() {
                self.switching = Some(Instant::now());
                return self.publish(Arc::new(PlayerState {
                    playing: false,
                    paused: true,
                    ..(*s).clone()
                }));
            }
            self.set_private(private);
            self.restart = !private;
        }
        self.publish(s)
    }

    fn publish(&mut self, s: Arc<PlayerState>) -> bool {
        let old = &self.previous;
        let was_active = self.request.is_active;
        if self.yielding && active(&s) {
            return false;
        }
        if let Some((before, since)) = self.activating {
            // The song from before would show up as paused here, and one that listens along with
            // the listener would take that for the listener's own pause.
            if s.playback_generation == before && since.elapsed() < TAKE_UP {
                return false;
            }
            if !active(&s) && !s.paused && s.error.is_none() {
                return false;
            }
        }
        let is_active = !self.yielding
            && (active(&s) || (s.paused && (was_active || self.activating.is_some()) && controllable(&s)));
        let silent = !s.is_playing() && !s.audio_loading && !s.paused;
        if was_active && !is_active && !self.yielding && silent
            && self.gap.get_or_insert_with(Instant::now).elapsed() < GAP
        {
            return false;
        }
        self.gap = None;
        self.yielding = false;
        self.activating = None;
        if is_active {
            self.moved_to = None;
        }
        let elapsed = self.sent.elapsed().as_millis() as u64;
        let expected = old
            .position_ms
            .saturating_add(if old.is_playing() { old.gets_on(elapsed) } else { 0 });
        let changed_track = old.now_playing.as_ref().map(|t| &t.uri)
            != s.now_playing.as_ref().map(|t| &t.uri)
            || old.finished_serial != s.finished_serial
            || old.context_index != s.context_index;
        let new_playback = std::mem::take(&mut self.restart) || changed_track;
        let changed_queue = !Arc::ptr_eq(&old.upcoming, &s.upcoming);
        let changed = changed_track
            || changed_queue
            || old.context_uri != s.context_uri
            || old.paused != s.paused
            || old.playing != s.playing
            || old.audio_loading != s.audio_loading
            || old.speed != s.speed
            || s.position_ms.abs_diff(expected) > 800
            || (s.is_playing() && elapsed > 30000);
        if !self.dirty
            && was_active == is_active
            && !(is_active && changed)
            && s.volume == old.volume
        {
            return false;
        }
        let r = &mut self.request;
        r.message_id = r.message_id.wrapping_add(1);
        r.client_side_timestamp = timestamp();
        r.put_state_reason = if was_active && !is_active {
            PutStateReason::BECAME_INACTIVE
        } else if old.volume != s.volume && (!is_active || !changed) {
            PutStateReason::VOLUME_CHANGED
        } else {
            PutStateReason::PLAYER_STATE_CHANGED
        }
        .into();
        let dev = r.device.mut_or_insert_default();
        dev.device_info.mut_or_insert_default().volume =
            (s.volume.clamp(0., 1.) * 65535.).round() as u32;
        r.is_active = is_active;
        if is_active {
            let t = s.now_playing.as_ref().unwrap();
            let p = dev.player_state.mut_or_insert_default();
            if !was_active || old.context_uri != s.context_uri {
                p.session_id = Uuid::new_v4().to_string();
            }
            if !was_active || new_playback {
                p.playback_id = Uuid::new_v4().simple().to_string();
                p.logical_playback_identifier = p.playback_id.clone();
                r.started_playing_at = r.client_side_timestamp;
            }
            if !was_active || new_playback {
                r.has_been_playing_for_ms = 0;
            } else if old.is_playing() {
                r.has_been_playing_for_ms = r.has_been_playing_for_ms.saturating_add(elapsed);
            }
            p.timestamp = r.client_side_timestamp as i64;
            p.context_uri = if s.context_uri.starts_with("spotify:")
                && !s.context_uri.starts_with("spotify:local")
            {
                s.context_uri.clone()
            } else {
                t.uri.clone()
            };
            p.context_url = format!("context://{}", p.context_uri);
            let context_uri = p.context_uri.clone();
            p.track = MessageField::some(provided(t, "context", s.context_index));
            if let Some(track) = p.track.as_mut() {
                track
                    .metadata
                    .insert("context_uri".into(), context_uri.clone());
                track
                    .metadata
                    .insert("requested_uri".into(), t.uri.clone());
                track.metadata.insert("track_player".into(), "audio".into());
                track.metadata.insert("media.type".into(), "audio".into());
                track
                    .metadata
                    .insert("playback_speed".into(), format!("{:.6}", s.speed));
                if t.narration.is_some() {
                    track
                        .metadata
                        .insert("duration".into(), s.duration_ms.to_string());
                }
            }
            p.context_metadata.insert("uri".into(), context_uri);
            p.context_metadata
                .insert("play_source".into(), "local_play".into());
            if !s.context_label.is_empty() {
                p.context_metadata
                    .insert("context_description".into(), s.context_label.clone());
            }
            p.play_origin = MessageField::some(PlayOrigin {
                feature_identifier: "partner_api_client".into(),
                referrer_identifier: "app_integration".into(),
                ..Default::default()
            });
            p.playback_quality = MessageField::some(playback_quality(
                rustify_core::spclient::audio_quality(),
                s.stream_format,
                s.sample_rate,
            ));
            p.index = MessageField::some(ContextIndex {
                track: s.context_index as u32,
                ..Default::default()
            });
            p.position_as_of_timestamp = s.position_ms as i64;
            p.position = p.position_as_of_timestamp;
            p.duration = s.duration_ms as i64;
            p.playback_speed = f64::from(s.speed);
            p.is_playing = true;
            p.is_paused = s.paused;
            p.is_buffering = s.audio_loading;
            p.options = MessageField::some(ContextPlayerOptions {
                shuffling_context: s.shuffle,
                repeating_track: s.repeat == RepeatMode::Track,
                repeating_context: s.repeat == RepeatMode::Context,
                ..Default::default()
            });
            if !was_active || changed_queue || changed_track {
                p.queue_revision = Uuid::new_v4().simple().to_string();
                p.next_tracks = s
                    .upcoming
                    .iter()
                    .filter(|n| item(&n.track.uri))
                    .take(20)
                    .map(|n| {
                        let (provider, index) = match n.source {
                            UpcomingSource::UserQueue(i) => ("queue", i),
                            UpcomingSource::Context(i) => ("context", i),
                            UpcomingSource::Autoplay(i) => ("autoplay", i),
                        };
                        provided(&n.track, provider, index)
                    })
                    .collect();
            }
            dev.transfer_data = transfer_data(p).write_to_bytes().unwrap_or_default();
        } else {
            dev.player_state = MessageField::some(RemoteState::new());
            dev.transfer_data.clear();
            r.started_playing_at = 0;
            r.has_been_playing_for_ms = 0;
        }
        self.sent = Instant::now();
        self.previous = s;
        self.dirty = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narration_keeps_connect_active_without_sharing_the_transcript() {
        let mut state = Publisher::new("desk", Arc::new(PlayerState::default()));
        assert!(state.request.device.device_info.is_private_session);
        let mut s = PlayerState {
            context_uri: rustify_core::dj::URI.into(),
            now_playing: Some(Track {
                uri: "rustify:dj:4".into(),
                narration: Some(rustify_core::dj::Clip::from_mp3(
                    vec![],
                    "Private request".into(),
                )),
                ..Default::default()
            }),
            playing: true,
            duration_ms: 4500,
            ..Default::default()
        };
        assert!(state.update(Arc::new(s.clone())));
        assert!(state.request.is_active);
        let track = &state.request.device.player_state.track;
        assert_eq!(track.provider, "narration");
        assert_eq!(track.metadata["duration"], "4500");
        assert!(!track.uri.starts_with("rustify:"));
        assert!(!track
            .metadata
            .values()
            .any(|v| v.contains("Private request")));
        s.playing = false;
        s.paused = true;
        assert!(state.update(Arc::new(s)));
        assert!(state.request.is_active);
    }

    #[test]
    fn a_change_of_the_private_session_is_sent_once() {
        let s = Arc::new(PlayerState::default());
        let mut state = Publisher::new("desk", s.clone());
        assert!(state.registration(0.5).device.device_info.is_private_session);
        assert!(!state.update(s.clone()));
        state.private.store(false, Ordering::Relaxed);
        assert!(state.update(s.clone()));
        assert!(!state.request.device.device_info.is_private_session);
        assert!(!state.update(s.clone()));
        let hello = state.registration(0.5);
        assert!(!hello.device.device_info.is_private_session);
        assert_eq!(hello.device.device_info.device_id, "desk");
        assert_eq!(hello.device.device_info.volume, 32768);
    }

    #[test]
    fn discord_follows_a_switch_in_the_middle_of_a_song() {
        let mut s = PlayerState {
            now_playing: Some(Track {
                uri: "spotify:track:3zOYmiNOuyDL0ClxJcEJ0T".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        s.playing = true;
        assert!(state.update(Arc::new(s.clone())));
        let sent = |state: &Publisher| {
            let dev = &state.request.device;
            (dev.device_info.is_private_session, dev.player_state.is_paused)
        };
        let playback = |state: &Publisher| state.request.device.player_state.playback_id.clone();
        assert_eq!(sent(&state), (true, false));

        let hidden = playback(&state);
        state.private.store(false, Ordering::Relaxed);
        assert!(state.update(Arc::new(s.clone())));
        assert_eq!(sent(&state), (false, false));
        assert_ne!(playback(&state), hidden, "Discord ignores a playback that was private");
        assert!(!state.update(Arc::new(s.clone())));

        let shown = playback(&state);
        for private in [true, false] {
            // The second time the listener changes their mind during the pause.
            state.private.store(true, Ordering::Relaxed);
            assert!(state.update(Arc::new(s.clone())));
            assert_eq!(sent(&state), (false, true), "Discord hears of the pause");
            assert!(!state.update(Arc::new(s.clone())));
            // A new connection does not cut the pause short.
            assert!(!state.registration(0.5).device.device_info.is_private_session);
            state.private.store(private, Ordering::Relaxed);
            state.switching = Instant::now().checked_sub(SWITCH_PAUSE);
            assert!(state.update(Arc::new(s.clone())));
            assert_eq!(sent(&state), (private, false));
            assert_eq!(playback(&state) == shown, private);
            assert!(!state.update(Arc::new(s.clone())));
            state.private.store(false, Ordering::Relaxed);
            state.update(Arc::new(s.clone()));
        }

        // While paused there is nothing to take back, but the song has to show up once it goes on.
        s.playing = false;
        s.paused = true;
        assert!(state.update(Arc::new(s.clone())));
        state.private.store(true, Ordering::Relaxed);
        assert!(state.update(Arc::new(s.clone())));
        assert_eq!(sent(&state), (true, true));
        let hidden = playback(&state);
        state.private.store(false, Ordering::Relaxed);
        assert!(state.update(Arc::new(s.clone())));
        assert_eq!(sent(&state), (false, true));
        assert_ne!(playback(&state), hidden);
        assert!(!state.update(Arc::new(s)));
        assert!(state.request.is_active);
    }

    #[test]
    fn publish_changes_and_yield_to_other_device() {
        let mut s = PlayerState {
            now_playing: Some(Track {
                uri: "spotify:track:3zOYmiNOuyDL0ClxJcEJ0T".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        assert!(!state.update(Arc::new(s.clone())));
        s.playing = true;
        assert!(state.update(Arc::new(s.clone())));
        assert!(state.request.is_active);
        s.position_ms = 80;
        assert!(!state.update(Arc::new(s.clone())));
        s.position_ms = 20000;
        assert!(state.update(Arc::new(s.clone())));
        let mut cluster = Cluster::new();
        cluster.active_device_id = "other".into();
        assert!(!state.observe(&cluster));
        cluster.changed_timestamp_ms = 1;
        assert!(state.observe(&cluster));
        assert!(!state.update(Arc::new(s.clone())));
        s.playing = false;
        s.paused = true;
        assert!(state.update(Arc::new(s.clone())));
        assert!(!state.request.is_active);
        assert!(state.request.device.transfer_data.is_empty());
        assert!(!state.update(Arc::new(s)));
    }

    #[test]
    fn pause_survives_reconnect_but_not_handoff() {
        let mut s = PlayerState {
            now_playing: Some(Track {
                uri: "spotify:track:3zOYmiNOuyDL0ClxJcEJ0T".into(),
                ..Default::default()
            }),
            paused: true,
            position_ms: 12345,
            ..Default::default()
        };
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        let mut cluster = Cluster::new();
        assert!(!state.registered(&cluster));
        assert!(!state.update(Arc::new(s.clone()))); // Cold start
        s.playing = true;
        s.paused = false;
        assert!(state.update(Arc::new(s.clone())));
        let playback_id = state.request.device.player_state.playback_id.clone();
        s.playing = false;
        s.paused = true;
        assert!(state.update(Arc::new(s.clone())));
        assert!(state.request.is_active);
        assert!(!state.registered(&cluster));
        assert!(state.update(Arc::new(s.clone())));
        let p = &state.request.device.player_state;
        assert!(state.request.is_active && p.is_paused && p.is_playing);
        assert_eq!(p.position_as_of_timestamp, 12345);
        assert_eq!(p.playback_id, playback_id);
        assert!(!state.update(Arc::new(s.clone())));
        cluster.changed_timestamp_ms = 1;
        cluster.needs_state_updates = true;
        assert!(!state.observe(&cluster));
        assert!(state.update(Arc::new(s.clone())));
        cluster.changed_timestamp_ms += 1;
        assert!(!state.observe(&cluster));
        assert!(!state.update(Arc::new(s.clone())));
        cluster.active_device_id = "phone".into();
        assert!(state.registered(&cluster));
        assert!(state.update(Arc::new(s.clone())));
        assert!(!state.request.is_active);
        assert!(!state.registered(&Cluster::new()));
        assert!(!state.update(Arc::new(s)));
        assert!(!state.request.is_active);
    }

    fn song(uri: &str) -> PlayerState {
        PlayerState { now_playing: Some(Track { uri: uri.into(), ..Default::default() }), ..Default::default() }
    }
    const FIRST: &str = "spotify:track:3zOYmiNOuyDL0ClxJcEJ0T";
    const SECOND: &str = "spotify:track:4zOYmiNOuyDL0ClxJcEJ0T";

    #[test]
    fn the_music_stays_on_the_device_it_was_moved_to() {
        let seen = |active: &str, at| Cluster { active_device_id: active.into(), changed_timestamp_ms: at, ..Default::default() };
        let view = |active: &str| ClusterView { active_device_id: active.into(), ..Default::default() };
        let mut s = song(FIRST);
        let mut phone = Publisher::new("phone", Arc::new(s.clone()));
        // It never had the music: a song sent to it is for it.
        phone.observe(&seen("pc", 1));
        assert_eq!(phone.moved_to(Some(&view("pc"))), None);
        s.playing = true;
        assert!(phone.update(Arc::new(s.clone())));
        assert_eq!(phone.moved_to(Some(&view("phone"))), None);

        // The listener takes the music to the computer.
        assert!(phone.observe(&seen("pc", 2)));
        s.playing = false;
        s.paused = true;
        assert!(phone.update(Arc::new(s.clone())));
        assert!(!phone.request.is_active);
        assert_eq!(phone.moved_to(Some(&view("pc"))), Some("pc"));
        // It has the music for a moment longer than Connect says, between two songs, say.
        assert_eq!(phone.moved_to(Some(&view(""))), Some("pc"));
        assert_eq!(phone.moved_to(None), Some("pc"));
        assert_eq!(phone.moved_to(Some(&view("tv"))), None, "Connect knows nothing of the way there");
        phone.moved_to.as_mut().unwrap().1 = Instant::now().checked_sub(MOVED).unwrap();
        assert_eq!(phone.moved_to(Some(&view(""))), None);
        assert_eq!(phone.moved_to(Some(&view("pc"))), Some("pc"), "a long song");
        // The same news again tells that it still has it.
        assert!(!phone.observe(&seen("pc", 2)));
        assert_eq!(phone.moved_to(Some(&view(""))), Some("pc"));
        // And on to a third one.
        phone.observe(&seen("", 3));
        phone.observe(&seen("tv", 4));
        assert_eq!(phone.moved_to(Some(&view("tv"))), Some("tv"));

        // Moved back, or played here again by hand, the music is here.
        let mut by_hand = PlayerState { playing: true, paused: false, ..s.clone() };
        assert!(phone.update(Arc::new(by_hand.clone())));
        assert_eq!(phone.moved_to(Some(&view("tv"))), None);
        assert!(phone.observe(&seen("tv", 5)));
        by_hand.playing = false;
        by_hand.paused = true;
        assert!(phone.update(Arc::new(by_hand)));
        assert_eq!(phone.moved_to(Some(&view("tv"))), Some("tv"));
        phone.activate(0);
        assert_eq!(phone.moved_to(Some(&view("tv"))), None);
    }

    #[test]
    fn a_command_does_not_tell_of_the_song_from_before() {
        let mut s = PlayerState { paused: true, playback_generation: 7, ..song(FIRST) };
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        state.acknowledge("phone".into(), 3);
        state.activate(7);
        assert!(!state.update(Arc::new(s.clone())), "still the song that was paused here");
        assert!(!state.request.is_active);
        s = PlayerState { audio_loading: true, playback_generation: 8, ..song(SECOND) };
        assert!(state.update(Arc::new(s.clone())));
        let p = &state.request.device.player_state;
        assert_eq!((p.track.uri.as_str(), p.is_paused), (SECOND, false));
        assert_eq!((state.request.is_active, state.request.last_command_message_id), (true, 3));

        // Moved here paused, the new song shows up as paused.
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        state.activate(8);
        s = PlayerState { paused: true, playback_generation: 9, ..song(FIRST) };
        assert!(state.update(Arc::new(s.clone())));
        assert!(state.request.is_active && state.request.device.player_state.is_paused);

        // A player that does not get to it holds nothing up for long.
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        state.activate(9);
        assert!(!state.update(Arc::new(s.clone())));
        state.activating = Some((9, Instant::now().checked_sub(TAKE_UP).unwrap()));
        assert!(state.update(Arc::new(s)));
    }

    #[test]
    fn the_place_is_kept_between_two_songs() {
        let mut s = PlayerState { playing: true, ..song(FIRST) };
        let mut state = Publisher::new("desk", Arc::new(PlayerState::default()));
        assert!(state.update(Arc::new(s.clone())));
        s.playing = false;
        s.finished_serial = 1;
        assert!(!state.update(Arc::new(s.clone())));
        assert!(state.request.is_active);
        let next = PlayerState { audio_loading: true, finished_serial: 1, ..song(SECOND) };
        assert!(state.update(Arc::new(next)));
        assert!(state.request.is_active && state.gap.is_none());
        assert_eq!(state.request.device.player_state.track.uri, SECOND);

        // After the last song it is given up all the same.
        s.finished_serial = 2;
        assert!(!state.update(Arc::new(s.clone())));
        state.gap = Instant::now().checked_sub(GAP);
        assert!(state.update(Arc::new(s.clone())));
        assert!(!state.request.is_active);
        assert_eq!(state.request.put_state_reason, PutStateReason::BECAME_INACTIVE.into());
        assert!(!state.update(Arc::new(s)));

        // A device that takes the music gets the place at once.
        let mut state = Publisher::new("desk", Arc::new(PlayerState::default()));
        assert!(state.update(Arc::new(PlayerState { playing: true, ..song(FIRST) })));
        assert!(state.observe(&Cluster { active_device_id: "phone".into(), changed_timestamp_ms: 1, ..Default::default() }));
        assert!(state.update(Arc::new(PlayerState { finished_serial: 1, ..song(FIRST) })));
        assert!(!state.request.is_active);
    }

    #[test]
    fn local_files_stay_private() {
        let mut s = PlayerState {
            playing: true,
            ..Default::default()
        };
        let mut state = Publisher::new("desk", Arc::new(s.clone()));
        s.now_playing = Some(Track {
            uri: "spotify:local:private".into(),
            ..Default::default()
        });
        s.volume = 0.1;
        assert!(state.update(Arc::new(s)));
        assert!(!state.request.is_active);
        assert!(!state.request.device.player_state.track.is_some());
        assert!(state.request.device.transfer_data.is_empty());
    }

    #[test]
    fn reports_the_format_that_is_playing() {
        use rustify_core::spclient::AudioQuality;
        let flac24 = playback_quality(AudioQuality::Lossless, Some(22), 96_000);
        assert_eq!(flac24.bitrate_level, 6);
        assert_eq!(flac24.hifi_status, 2);
        assert_eq!(flac24.playing_sample_rate_hz, 96_000);
        assert_eq!(flac24.playing_bit_depth, 24);
        assert_eq!((flac24.target_bitrate_level, flac24.target_bitrate_available), (5, true));

        let vorbis = playback_quality(AudioQuality::High, Some(2), 44_100);
        assert_eq!((vorbis.bitrate_level, vorbis.hifi_status, vorbis.playing_bit_depth), (4, 1, 0));
        assert_eq!(vorbis.playing_sample_rate_hz, 44_100);
        assert!(vorbis.target_bitrate_available);

        // Lossless fell back to 160 kbps: report what plays, not the setting.
        let fallback = playback_quality(AudioQuality::Lossless, Some(1), 44_100);
        assert_eq!(fallback.bitrate_level, 3);
        assert!(!fallback.target_bitrate_available);

        let local = playback_quality(AudioQuality::Auto, Some(100), 48_000);
        assert_eq!((local.bitrate_level, local.strategy), (0, 5));

        let unknown = playback_quality(AudioQuality::Auto, None, 0);
        assert_eq!((unknown.bitrate_level, unknown.playing_sample_rate_hz), (0, 0));
    }

    #[test]
    fn connect_publishes_the_playing_format() {
        let s = PlayerState {
            now_playing: Some(Track {
                uri: "spotify:track:3zOYmiNOuyDL0ClxJcEJ0T".into(),
                ..Default::default()
            }),
            playing: true,
            stream_format: Some(22),
            sample_rate: 96_000,
            ..Default::default()
        };
        let mut state = Publisher::new("desk", Arc::new(PlayerState::default()));
        assert!(state.update(Arc::new(s)));
        let q = state.request.device.player_state.playback_quality.as_ref().unwrap();
        assert_eq!((q.bitrate_level, q.hifi_status, q.playing_bit_depth), (6, 2, 24));
        assert_eq!(q.playing_sample_rate_hz, 96_000);
    }
}
