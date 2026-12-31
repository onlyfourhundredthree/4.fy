//! Platform transport controls: Windows SMTC, Linux MPRIS2 D-Bus, macOS
//! Now Playing / remote commands and the media session of Android.
#[cfg(windows)]
use super::*;
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "android")))]
use super::*;

#[cfg(windows)]
use rust_glass::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use std::sync::atomic::{AtomicI8, Ordering};
#[cfg(windows)]
use std::sync::mpsc;
#[cfg(windows)]
use windows::{
    core::{factory, Result, HSTRING},
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        MediaPlaybackStatus as Status, MediaPlaybackType,
        PlaybackPositionChangeRequestedEventArgs as Seek, SystemMediaTransportControls as Controls,
        SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsButtonPressedEventArgs as Press,
        SystemMediaTransportControlsTimelineProperties as Timeline,
    },
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
    Win32::{Foundation::HWND, System::WinRT::ISystemMediaTransportControlsInterop},
};

#[cfg(target_os = "linux")]
mod linux {
    use rust_glass::winit::window::Window;
    use rustify_player::{Player, PlayerState, RepeatMode};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicI8, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use zbus::blocking::Connection;
    use zbus::interface;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Str, Value};

    const BUS_NAME: &str = "org.mpris.MediaPlayer2.rustify";
    const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
    const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

    struct MprisRoot;

    #[interface(name = "org.mpris.MediaPlayer2")]
    impl MprisRoot {
        fn raise(&self) {
            crate::tray::show();
        }
        #[zbus(property)]
        fn can_quit(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn can_raise(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn has_track_list(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn identity(&self) -> String {
            "Fourify".into()
        }
        #[zbus(property)]
        fn desktop_entry(&self) -> String {
            "rustify".into()
        }
        #[zbus(property)]
        fn supported_uri_schemes(&self) -> Vec<String> {
            Vec::new()
        }
        #[zbus(property)]
        fn supported_mime_types(&self) -> Vec<String> {
            Vec::new()
        }
    }

    struct MprisState {
        status: &'static str,
        track_id: String,
        title: String,
        artists: Vec<String>,
        album: Option<String>,
        art_url: Option<String>,
        duration_ms: u64,
        shuffle: bool,
        loop_status: &'static str,
        volume: f64,
        pending_seek: Option<i64>,
    }

    impl Default for MprisState {
        fn default() -> Self {
            Self {
                status: "Stopped",
                track_id: String::new(),
                title: String::new(),
                artists: Vec::new(),
                album: None,
                art_url: None,
                duration_ms: 0,
                shuffle: false,
                loop_status: "None",
                volume: 0.0,
                pending_seek: None,
            }
        }
    }

    fn text_value(s: &str) -> OwnedValue {
        OwnedValue::from(Str::from(s.to_string()))
    }

    impl MprisState {
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            let mut map = HashMap::new();
            if self.track_id.is_empty() {
                return map;
            }
            if let Ok(path) = OwnedObjectPath::try_from(self.track_id.clone()) {
                map.insert("mpris:trackid".into(), OwnedValue::from(path.into_inner()));
            }
            map.insert(
                "mpris:length".into(),
                OwnedValue::from(self.duration_ms.saturating_mul(1000) as i64),
            );
            map.insert("xesam:title".into(), text_value(&self.title));
            if !self.artists.is_empty() {
                if let Ok(v) = OwnedValue::try_from(Value::from(self.artists.clone())) {
                    map.insert("xesam:artist".into(), v);
                }
            }
            if let Some(album) = &self.album {
                if !album.is_empty() {
                    map.insert("xesam:album".into(), text_value(album));
                }
            }
            if let Some(art_url) = &self.art_url {
                if !art_url.is_empty() {
                    map.insert("mpris:artUrl".into(), text_value(art_url));
                }
            }
            map
        }
    }

    fn track_id(uri: &str) -> String {
        let mut hash = 0xcbf29ce484222325u64;
        for byte in uri.bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        format!("/org/rustify/track/{hash:016x}")
    }

    struct MprisPlayer {
        state: Arc<Mutex<MprisState>>,
        player: Player,
        direction: Arc<AtomicI8>,
    }

    impl MprisPlayer {
        fn with_state<R>(&self, f: impl FnOnce(&MprisState) -> R) -> R {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            f(&guard)
        }
        fn lock_state(&self) -> std::sync::MutexGuard<'_, MprisState> {
            self.state.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    #[interface(name = "org.mpris.MediaPlayer2.Player")]
    impl MprisPlayer {
        #[zbus(property)]
        fn playback_status(&self) -> String {
            self.with_state(|s| s.status.to_string())
        }
        #[zbus(property)]
        fn loop_status(&self) -> String {
            self.with_state(|s| s.loop_status.to_string())
        }
        #[zbus(property)]
        fn set_loop_status(&self, value: String) {
            let (mode, name) = match value.as_str() {
                "Playlist" => (RepeatMode::Context, "Playlist"),
                "Track" => (RepeatMode::Track, "Track"),
                _ => (RepeatMode::Off, "None"),
            };
            self.lock_state().loop_status = name;
            self.player.set_repeat(mode);
        }
        #[zbus(property)]
        fn rate(&self) -> f64 {
            f64::from(self.player.snapshot().speed)
        }
        #[zbus(property)]
        fn shuffle(&self) -> bool {
            self.with_state(|s| s.shuffle)
        }
        #[zbus(property)]
        fn set_shuffle(&self, value: bool) {
            self.lock_state().shuffle = value;
            self.player.set_shuffle(value);
        }
        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            self.with_state(|s| s.metadata())
        }
        #[zbus(property)]
        fn volume(&self) -> f64 {
            self.with_state(|s| s.volume)
        }
        #[zbus(property)]
        fn set_volume(&self, value: f64) {
            if !value.is_finite() {
                return;
            }
            let volume = value.clamp(0.0, 1.0);
            self.lock_state().volume = volume;
            self.player.set_volume(volume as f32);
        }
        #[zbus(property)]
        fn position(&self) -> i64 {
            self.player.snapshot().position_ms.saturating_mul(1000) as i64
        }
        #[zbus(property)]
        fn can_play(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_pause(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_seek(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_go_next(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_go_previous(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn can_control(&self) -> bool {
            true
        }

        fn next(&self) {
            self.direction.store(1, Ordering::Relaxed);
            self.player.next();
        }
        fn previous(&self) {
            self.direction.store(-1, Ordering::Relaxed);
            self.player.previous();
        }
        fn pause(&self) {
            let a = self.player.snapshot();
            if a.is_playing() {
                self.player.toggle_pause();
            }
        }
        fn play(&self) {
            let a = self.player.snapshot();
            if !a.is_playing() && !a.audio_loading && a.now_playing.is_some() {
                self.player.toggle_pause();
            }
        }
        fn play_pause(&self) {
            let a = self.player.snapshot();
            if a.now_playing.is_some() {
                self.player.toggle_pause();
            }
        }
        fn stop(&self) {
            self.player.stop();
        }
        fn seek(&self, offset: i64) {
            let a = self.player.snapshot();
            let current = a.position_ms as i64;
            let maximum = a.duration_ms as i64;
            let target = current
                .saturating_add(offset / 1000)
                .clamp(0, maximum.max(0));
            self.player.seek_ms(target as u64);
            self.lock_state().pending_seek = Some(target.saturating_mul(1000));
        }
        fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
            let duration_ms = {
                let state = self.lock_state();
                if state.track_id != track_id.as_str() {
                    return;
                }
                state.duration_ms
            };
            let maximum = duration_ms.saturating_mul(1000) as i64;
            let target = position.clamp(0, maximum.max(0));
            self.player.seek_ms((target / 1000) as u64);
            self.lock_state().pending_seek = Some(target);
        }
    }

    pub struct Media {
        conn: Connection,
        state: Arc<Mutex<MprisState>>,
        last_uri: Option<String>,
        last_pos_ms: u64,
        last_speed: f32,
        last_at: Instant,
        pub direction: Arc<AtomicI8>,
    }

    impl Media {
        pub fn start(_w: &Window, player: &Player, _remote: crate::connect::Remote) -> Option<Self> {
            Self::attach(player)
        }

        fn attach(player: &Player) -> Option<Self> {
            let direction = Arc::new(AtomicI8::new(0));
            let mut initial = MprisState::default();
            initial.volume = f64::from(player.snapshot().volume.clamp(0.0, 1.0));
            let state = Arc::new(Mutex::new(initial));
            let iface = MprisPlayer {
                state: state.clone(),
                player: player.clone(),
                direction: direction.clone(),
            };
            let conn = zbus::blocking::connection::Builder::session()
                .ok()?
                .name(BUS_NAME)
                .ok()?
                .serve_at(OBJECT_PATH, MprisRoot)
                .ok()?
                .serve_at(OBJECT_PATH, iface)
                .ok()?
                .build()
                .ok()?;
            Some(Self {
                conn,
                state,
                last_uri: None,
                last_pos_ms: 0,
                last_speed: 1.,
                last_at: Instant::now(),
                direction,
            })
        }

        fn notify(&self, props: &[&'static str]) -> Result<(), ()> {
            let iface_ref = self
                .conn
                .object_server()
                .interface::<_, MprisPlayer>(OBJECT_PATH)
                .map_err(|_| ())?;
            let iface = iface_ref.get();
            for name in props {
                let result = match *name {
                    "PlaybackStatus" => {
                        zbus::block_on(iface.playback_status_changed(iface_ref.signal_emitter()))
                    }
                    "Metadata" => {
                        zbus::block_on(iface.metadata_changed(iface_ref.signal_emitter()))
                    }
                    "LoopStatus" => {
                        zbus::block_on(iface.loop_status_changed(iface_ref.signal_emitter()))
                    }
                    "Shuffle" => zbus::block_on(iface.shuffle_changed(iface_ref.signal_emitter())),
                    "Volume" => zbus::block_on(iface.volume_changed(iface_ref.signal_emitter())),
                    "Rate" => zbus::block_on(iface.rate_changed(iface_ref.signal_emitter())),
                    _ => Ok(()),
                };
                result.map_err(|_| ())?;
            }
            Ok(())
        }

        pub fn sync(&mut self, a: &PlayerState) -> Result<(), ()> {
            let now = Instant::now();
            let elapsed_ms = now.duration_since(self.last_at).as_millis() as i64;
            let mut changed: Vec<&'static str> = Vec::new();
            let mut seek_signal: Option<i64> = None;
            let uri = a.now_playing.as_ref().map(|s| s.uri.clone());
            let track_changed = uri != self.last_uri;
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let status = if a.now_playing.is_none() {
                    "Stopped"
                } else if a.is_playing() || a.audio_loading {
                    "Playing"
                } else if a.paused {
                    "Paused"
                } else {
                    "Stopped"
                };
                if state.status != status {
                    state.status = status;
                    changed.push("PlaybackStatus");
                }
                let loop_status = match a.repeat {
                    RepeatMode::Off => "None",
                    RepeatMode::Context => "Playlist",
                    RepeatMode::Track => "Track",
                };
                if state.loop_status != loop_status {
                    state.loop_status = loop_status;
                    changed.push("LoopStatus");
                }
                if state.shuffle != a.shuffle {
                    state.shuffle = a.shuffle;
                    changed.push("Shuffle");
                }
                let volume = f64::from(a.volume.clamp(0.0, 1.0));
                if (state.volume - volume).abs() > 1e-6 {
                    state.volume = volume;
                    changed.push("Volume");
                }
                if track_changed {
                    state.track_id = uri.as_deref().map(track_id).unwrap_or_default();
                    if let Some(song) = &a.now_playing {
                        state.title = song.title.clone();
                        state.artists = if !song.artists.is_empty() {
                            song.artists.iter().map(|x| x.name.clone()).collect()
                        } else if !song.artist_names.is_empty() {
                            vec![song.artist_names.clone()]
                        } else {
                            Vec::new()
                        };
                        state.album = song.album.as_ref().map(|x| x.name.clone());
                        state.art_url = song.art.pick(640).filter(|u| !u.is_empty());
                        state.duration_ms = song.duration_ms;
                    } else {
                        state.title.clear();
                        state.artists.clear();
                        state.album = None;
                        state.art_url = None;
                        state.duration_ms = 0;
                    }
                    changed.push("Metadata");
                } else if let Some(song) = &a.now_playing {
                    let art_url = song.art.pick(640).filter(|u| !u.is_empty());
                    if state.duration_ms != song.duration_ms || state.art_url != art_url {
                        state.duration_ms = song.duration_ms;
                        state.art_url = art_url;
                        changed.push("Metadata");
                    }
                }
                if let Some(pos) = state.pending_seek.take() {
                    seek_signal = Some(pos);
                }
            }
            if seek_signal.is_none() && !track_changed {
                let actual = a.position_ms as i64 - self.last_pos_ms as i64;
                let expected = if a.is_playing() { a.gets_on(elapsed_ms as u64) as i64 } else { 0 };
                if (actual - expected).abs() > 1500 {
                    seek_signal = Some(a.position_ms.saturating_mul(1000) as i64);
                }
            }
            if self.last_speed != a.speed {
                self.last_speed = a.speed;
                changed.push("Rate");
            }
            self.last_uri = uri;
            self.last_pos_ms = a.position_ms;
            self.last_at = now;
            if !changed.is_empty() {
                self.notify(&changed)?;
            }
            if let Some(pos) = seek_signal {
                self.conn
                    .emit_signal(None::<&str>, OBJECT_PATH, PLAYER_IFACE, "Seeked", &(pos,))
                    .map_err(|_| ())?;
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn metadata_has_mpris_fields() {
            let state = MprisState {
                track_id: track_id("spotify:track:abc"),
                title: "Title".into(),
                artists: vec!["A".into(), "B".into()],
                album: Some("Album".into()),
                art_url: Some("https://i.scdn.co/image/abc".into()),
                duration_ms: 61_000,
                ..Default::default()
            };
            let m = state.metadata();
            assert!(m.contains_key("mpris:trackid"));
            assert!(m.contains_key("xesam:title"));
            assert!(m.contains_key("xesam:artist"));
            assert!(m.contains_key("xesam:album"));
            assert_eq!(
                String::try_from(m["mpris:artUrl"].try_clone().unwrap()).unwrap(),
                "https://i.scdn.co/image/abc"
            );
            assert!(m.contains_key("mpris:length"));

            let without_art = MprisState {
                art_url: None,
                ..state
            };
            assert!(!without_art.metadata().contains_key("mpris:artUrl"));
        }

        #[test]
        fn track_ids_are_object_paths_and_unique() {
            let a = track_id("spotify:track:abc");
            let b = track_id("spotify:track:def");
            assert!(a.starts_with("/org/rustify/track/"));
            assert_ne!(a, b);
            assert!(OwnedObjectPath::try_from(a).is_ok());
        }

        #[test]
        #[ignore = "requires a D-Bus session bus and a dummy token"]
        fn live_mpris_service() {
            use rustify_core::catalog::{AlbumRef, ArtistRef, ImageSource, Track};
            let data = std::env::temp_dir().join(format!("rustify-mpris-{}", std::process::id()));
            std::env::set_var("XDG_DATA_HOME", &data);
            std::env::set_var("SPOTIFY_ACCESS_TOKEN", "test-token");
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let session = rt
                .block_on(rustify_core::AuthSession::from_default())
                .expect("test session");
            let player = Player::spawn(session);
            let mut media = Media::attach(&player).expect("session bus");
            let mut state = PlayerState::default();
            let mut song = Track::default();
            song.uri = "spotify:track:rustifytest".into();
            song.title = "Test Title".into();
            song.artist_names = "Test Artist".into();
            song.artists = vec![ArtistRef {
                uri: "spotify:artist:1".into(),
                name: "Test Artist".into(),
            }];
            song.album = Some(AlbumRef {
                uri: "spotify:album:1".into(),
                name: "Test Album".into(),
            });
            song.art.sources.push(ImageSource {
                url: "https://i.scdn.co/image/testcover".into(),
                width: Some(640),
                height: Some(640),
            });
            song.duration_ms = 123_000;
            state.now_playing = Some(song);
            state.playing = true;
            state.duration_ms = 123_000;
            state.position_ms = 5_000;
            state.repeat = RepeatMode::Context;
            state.shuffle = true;
            media.sync(&state).unwrap();

            let conn = Connection::session().unwrap();
            let reply = conn
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "GetNameOwner",
                    &(BUS_NAME,),
                )
                .unwrap();
            let owner: String = reply.body().deserialize().unwrap();
            assert!(owner.starts_with(':'));

            let reply = conn
                .call_method(
                    Some(BUS_NAME),
                    OBJECT_PATH,
                    Some("org.freedesktop.DBus.Properties"),
                    "GetAll",
                    &(PLAYER_IFACE,),
                )
                .unwrap();
            let props: HashMap<String, OwnedValue> = reply.body().deserialize().unwrap();
            let text = |v: &OwnedValue| String::try_from(v.try_clone().unwrap()).unwrap();
            assert_eq!(text(&props["PlaybackStatus"]), "Playing");
            assert!(bool::try_from(&props["Shuffle"]).unwrap());
            assert_eq!(text(&props["LoopStatus"]), "Playlist");
            let metadata: HashMap<String, OwnedValue> =
                HashMap::try_from(props["Metadata"].try_clone().unwrap()).unwrap();
            assert_eq!(text(&metadata["xesam:title"]), "Test Title");
            assert_eq!(
                text(&metadata["mpris:artUrl"]),
                "https://i.scdn.co/image/testcover"
            );
            assert_eq!(
                i64::try_from(&metadata["mpris:length"]).unwrap(),
                123_000_000
            );
            assert!(metadata.contains_key("mpris:trackid"));

            let reply = conn
                .call_method(
                    Some(BUS_NAME),
                    OBJECT_PATH,
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.mpris.MediaPlayer2", "Identity"),
                )
                .unwrap();
            let identity: OwnedValue = reply.body().deserialize().unwrap();
            assert_eq!(String::try_from(identity).unwrap(), "Fourify");

            conn.call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some(PLAYER_IFACE),
                "PlayPause",
                &(),
            )
            .unwrap();
            state.playing = false;
            state.paused = true;
            media.sync(&state).unwrap();
            let reply = conn
                .call_method(
                    Some(BUS_NAME),
                    OBJECT_PATH,
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &(PLAYER_IFACE, "PlaybackStatus"),
                )
                .unwrap();
            let status: OwnedValue = reply.body().deserialize().unwrap();
            assert_eq!(String::try_from(status).unwrap(), "Paused");

            conn.call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(PLAYER_IFACE, "Volume", Value::from(0.25_f64)),
            )
            .unwrap();
            let reply = conn
                .call_method(
                    Some(BUS_NAME),
                    OBJECT_PATH,
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &(PLAYER_IFACE, "Volume"),
                )
                .unwrap();
            let volume: OwnedValue = reply.body().deserialize().unwrap();
            let volume = f64::try_from(volume).unwrap();
            assert!((volume - 0.25).abs() < 1e-6);
            assert!((player.snapshot().volume - 0.25).abs() < 1e-4);

            let _ = std::fs::remove_dir_all(&data);
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::Media;

#[cfg(target_os = "macos")]
mod macos {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::AnyThread;
    use objc2_app_kit::NSImage;
    use objc2_foundation::{NSData, NSDictionary, NSNumber, NSSize, NSString};
    use objc2_media_player::{
        MPChangePlaybackPositionCommandEvent, MPMediaItemArtwork, MPMediaItemPropertyAlbumTitle,
        MPMediaItemPropertyArtist, MPMediaItemPropertyArtwork, MPMediaItemPropertyPlaybackDuration,
        MPMediaItemPropertyTitle, MPNowPlayingInfoCenter,
        MPNowPlayingInfoPropertyElapsedPlaybackTime, MPNowPlayingInfoPropertyPlaybackRate,
        MPNowPlayingPlaybackState, MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandEvent,
        MPRemoteCommandHandlerStatus,
    };
    use rust_glass::winit::window::Window;
    use rustify_player::{Player, PlayerState};
    use std::io::Read;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicI8, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    type Event = NonNull<MPRemoteCommandEvent>;
    type Status = MPRemoteCommandHandlerStatus;

    const MAX_ART_BYTES: usize = 8 * 1024 * 1024;
    const SEEK_DRIFT_MS: i64 = 1500;

    struct CommandTarget {
        command: Retained<MPRemoteCommand>,
        target: Retained<AnyObject>,
    }

    #[derive(Clone, Debug, Default, PartialEq)]
    struct PublishedState {
        uri: Option<String>,
        title: String,
        artist: String,
        album: String,
        duration_ms: u64,
        status: u8,
        pos_ms: u64,
        speed: f32,
        at: Option<Instant>,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct TrackSnapshot<'a> {
        uri: &'a str,
        title: &'a str,
        artist: &'a str,
        album: &'a str,
        duration_ms: u64,
        status: u8,
        position_ms: u64,
        speed: f32,
    }

    fn playback_status(a: &PlayerState) -> u8 {
        if a.is_playing() && !a.audio_loading {
            1
        } else if a.paused || a.audio_loading {
            2
        } else {
            0
        }
    }

    fn should_push_update(
        prev: &PublishedState,
        next: &TrackSnapshot<'_>,
        now: Instant,
        artwork_changed: bool,
    ) -> bool {
        let metadata_changed = prev.uri.as_deref() != Some(next.uri)
            || prev.title != next.title
            || prev.artist != next.artist
            || prev.album != next.album
            || prev.duration_ms != next.duration_ms;
        if metadata_changed || prev.status != next.status || prev.speed != next.speed || artwork_changed {
            return true;
        }
        let elapsed_ms = prev
            .at
            .map_or(0, |t| (now.saturating_duration_since(t).as_millis() as f32 * prev.speed) as i64);
        let expected_delta = if prev.status == 1 { elapsed_ms } else { 0 };
        let actual_delta = next.position_ms as i64 - prev.pos_ms as i64;
        (actual_delta - expected_delta).abs() > SEEK_DRIFT_MS
    }

    fn normalize_art_url(raw: &str) -> Option<String> {
        let raw = raw.trim();
        if let Some(id) = raw.strip_prefix("spotify:image:") {
            if !id.is_empty() {
                return Some(format!("https://i.scdn.co/image/{id}"));
            }
            return None;
        }
        if raw.starts_with("https://") || raw.starts_with("http://") {
            return Some(raw.to_string());
        }
        if raw.len() >= 32 && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(format!("https://i.scdn.co/image/{raw}"));
        }
        None
    }

    fn spawn_art_worker() -> (Option<mpsc::Sender<String>>, mpsc::Receiver<(String, Vec<u8>)>) {
        let (req_tx, req_rx) = mpsc::channel::<String>();
        let (res_tx, res_rx) = mpsc::channel::<(String, Vec<u8>)>();
        let spawned = std::thread::Builder::new()
            .name("macos-now-playing-art".into())
            .spawn(move || {
                let Ok(client) = reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(10))
                    .build()
                else {
                    return;
                };
                while let Ok(mut url) = req_rx.recv() {
                    // Rapid skips only need the latest track's artwork.
                    while let Ok(newer) = req_rx.try_recv() {
                        url = newer;
                    }
                    let Ok(resp) = client.get(&url).send() else {
                        continue;
                    };
                    if !resp.status().is_success() {
                        continue;
                    }
                    if resp
                        .content_length()
                        .is_some_and(|len| len > MAX_ART_BYTES as u64)
                    {
                        continue;
                    }
                    let mut bytes = Vec::new();
                    if resp
                        .take((MAX_ART_BYTES + 1) as u64)
                        .read_to_end(&mut bytes)
                        .is_err()
                    {
                        continue;
                    }
                    if bytes.is_empty() || bytes.len() > MAX_ART_BYTES {
                        continue;
                    }
                    if res_tx.send((url, bytes)).is_err() {
                        break;
                    }
                }
            });
        (spawned.ok().map(|_| req_tx), res_rx)
    }

    fn build_artwork(bytes: &[u8]) -> Option<Retained<MPMediaItemArtwork>> {
        let data = NSData::with_bytes(bytes);
        let image = NSImage::initWithData(NSImage::alloc(), &data)?;
        let size = image.size();
        if size.width <= 0.0 || size.height <= 0.0 {
            return None;
        }
        let block: RcBlock<dyn Fn(NSSize) -> NonNull<NSImage>> =
            RcBlock::new(move |_requested: NSSize| NonNull::from(&*image));
        Some(unsafe {
            MPMediaItemArtwork::initWithBoundsSize_requestHandler(
                MPMediaItemArtwork::alloc(),
                size,
                &block,
            )
        })
    }

    pub struct Media {
        center: Retained<MPNowPlayingInfoCenter>,
        targets: Vec<CommandTarget>,
        published: PublishedState,
        art_tx: Option<mpsc::Sender<String>>,
        art_rx: mpsc::Receiver<(String, Vec<u8>)>,
        art_requested: Option<String>,
        art_ready_url: Option<String>,
        artwork: Option<Retained<MPMediaItemArtwork>>,
        pub direction: Arc<AtomicI8>,
    }

    impl Drop for Media {
        fn drop(&mut self) {
            for t in &self.targets {
                unsafe {
                    t.command.removeTarget(Some(&t.target));
                    t.command.setEnabled(false);
                }
            }
            unsafe {
                self.center.setNowPlayingInfo(None);
                self.center
                    .setPlaybackState(MPNowPlayingPlaybackState::Stopped);
            }
        }
    }

    impl Media {
        fn attach<F>(&mut self, command: Retained<MPRemoteCommand>, handler: F)
        where
            F: Fn(Event) -> Status + 'static,
        {
            let block: RcBlock<dyn Fn(Event) -> Status> = RcBlock::new(handler);
            unsafe {
                let target = command.addTargetWithHandler(&block);
                command.setEnabled(true);
                self.targets.push(CommandTarget { command, target });
            }
        }

        fn clear(&mut self) {
            if self.published.status != 0 {
                unsafe {
                    self.center.setNowPlayingInfo(None);
                    self.center
                        .setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                }
                self.published = PublishedState::default();
            }
            self.art_requested = None;
            self.art_ready_url = None;
            self.artwork = None;
        }

        pub fn start(_w: &Window, player: &Player, _remote: crate::connect::Remote) -> Option<Self> {
            let center = unsafe { MPRemoteCommandCenter::sharedCommandCenter() };
            let info = unsafe { MPNowPlayingInfoCenter::defaultCenter() };
            let (art_tx, art_rx) = spawn_art_worker();
            let mut media = Self {
                center: info,
                targets: Vec::new(),
                published: PublishedState::default(),
                art_tx,
                art_rx,
                art_requested: None,
                art_ready_url: None,
                artwork: None,
                direction: Arc::new(AtomicI8::new(0)),
            };

            let p = player.clone();
            media.attach(unsafe { center.playCommand() }, move |_| {
                let a = p.snapshot();
                if !a.is_playing() && !a.audio_loading && a.now_playing.is_some() {
                    p.toggle_pause();
                }
                Status::Success
            });

            let p = player.clone();
            media.attach(unsafe { center.pauseCommand() }, move |_| {
                let a = p.snapshot();
                if a.is_playing() {
                    p.toggle_pause();
                }
                Status::Success
            });

            let p = player.clone();
            media.attach(unsafe { center.togglePlayPauseCommand() }, move |_| {
                let a = p.snapshot();
                if a.now_playing.is_some() {
                    p.toggle_pause();
                }
                Status::Success
            });

            let p = player.clone();
            let dir = media.direction.clone();
            media.attach(unsafe { center.nextTrackCommand() }, move |_| {
                dir.store(1, Ordering::Relaxed);
                p.next();
                Status::Success
            });

            let p = player.clone();
            let dir = media.direction.clone();
            media.attach(unsafe { center.previousTrackCommand() }, move |_| {
                dir.store(-1, Ordering::Relaxed);
                p.previous();
                Status::Success
            });

            let p = player.clone();
            media.attach(
                unsafe { center.changePlaybackPositionCommand().into_super() },
                move |event| {
                    let event = unsafe { event.as_ref() };
                    let Some(event) = event.downcast_ref::<MPChangePlaybackPositionCommandEvent>()
                    else {
                        return Status::CommandFailed;
                    };
                    let duration = p.snapshot().duration_ms;
                    let target = (unsafe { event.positionTime() }.max(0.0) * 1000.0).round();
                    p.seek_ms(target.min(duration as f64) as u64);
                    Status::Success
                },
            );

            Some(media)
        }

        pub fn sync(&mut self, a: &PlayerState) -> Result<(), ()> {
            let Some(song) = &a.now_playing else {
                self.clear();
                return Ok(());
            };
            let status = playback_status(a);
            if status == 0 {
                self.clear();
                return Ok(());
            }

            let mut artwork_changed = false;
            let art_url = song.art.pick(640).and_then(|raw| normalize_art_url(&raw));
            if self.art_requested != art_url {
                self.art_requested = art_url.clone();
                if self.art_ready_url != art_url {
                    // Going back to the last song has to load its cover again.
                    self.art_ready_url = None;
                    artwork_changed = self.artwork.take().is_some();
                    if let (Some(url), Some(tx)) = (art_url, &self.art_tx) {
                        let _ = tx.send(url);
                    }
                }
            }
            let mut latest_art = None;
            while let Ok(item) = self.art_rx.try_recv() {
                latest_art = Some(item);
            }
            if let Some((url, bytes)) = latest_art {
                if self.art_requested.as_deref() == Some(url.as_str()) {
                    if let Some(artwork) = build_artwork(&bytes) {
                        self.art_ready_url = Some(url);
                        self.artwork = Some(artwork);
                        artwork_changed = true;
                    }
                }
            }

            let album = song
                .album
                .as_ref()
                .map(|x| x.name.as_str())
                .unwrap_or("");
            let next = TrackSnapshot {
                uri: &song.uri,
                title: &song.title,
                artist: &song.artist_names,
                album,
                duration_ms: a.duration_ms.max(song.duration_ms),
                status,
                position_ms: a.position_ms,
                speed: a.speed,
            };
            let now = Instant::now();
            if should_push_update(&self.published, &next, now, artwork_changed) {
                let playing = status == 1;
                let title = NSString::from_str(next.title);
                let artist = NSString::from_str(next.artist);
                let duration = NSNumber::numberWithDouble(next.duration_ms as f64 / 1000.0);
                let elapsed = NSNumber::numberWithDouble(
                    next.position_ms.min(next.duration_ms) as f64 / 1000.0,
                );
                let rate = NSNumber::numberWithDouble(if playing { f64::from(next.speed) } else { 0.0 });
                let mut keys: Vec<&NSString> = unsafe {
                    vec![
                        &*MPMediaItemPropertyTitle,
                        &*MPMediaItemPropertyArtist,
                        &*MPMediaItemPropertyPlaybackDuration,
                        &*MPNowPlayingInfoPropertyElapsedPlaybackTime,
                        &*MPNowPlayingInfoPropertyPlaybackRate,
                    ]
                };
                let mut values: Vec<Retained<AnyObject>> = vec![
                    title.into(),
                    artist.into(),
                    duration.into(),
                    elapsed.into(),
                    rate.into(),
                ];
                if !next.album.is_empty() {
                    keys.push(unsafe { &*MPMediaItemPropertyAlbumTitle });
                    values.push(NSString::from_str(next.album).into());
                }
                if let Some(artwork) = &self.artwork {
                    keys.push(unsafe { &*MPMediaItemPropertyArtwork });
                    values.push(artwork.clone().into());
                }
                let info: Retained<NSDictionary<NSString, AnyObject>> =
                    NSDictionary::from_retained_objects(&keys, &values);
                unsafe {
                    self.center.setNowPlayingInfo(Some(&info));
                    self.center.setPlaybackState(if playing {
                        MPNowPlayingPlaybackState::Playing
                    } else {
                        MPNowPlayingPlaybackState::Paused
                    });
                }
                self.published = PublishedState {
                    uri: Some(next.uri.to_string()),
                    title: next.title.to_string(),
                    artist: next.artist.to_string(),
                    album: next.album.to_string(),
                    duration_ms: next.duration_ms,
                    status,
                    pos_ms: next.position_ms,
                    speed: next.speed,
                    at: Some(now),
                };
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn sample_state(at: Instant) -> PublishedState {
            PublishedState {
                uri: Some("spotify:track:abc".into()),
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                duration_ms: 180_000,
                status: 1,
                pos_ms: 10_000,
                speed: 1.,
                at: Some(at),
            }
        }

        fn sample_next<'a>(status: u8, position_ms: u64) -> TrackSnapshot<'a> {
            TrackSnapshot {
                uri: "spotify:track:abc",
                title: "Song",
                artist: "Artist",
                album: "Album",
                duration_ms: 180_000,
                status,
                position_ms,
                speed: 1.,
            }
        }

        #[test]
        fn normal_playback_does_not_spam_updates() {
            let t0 = Instant::now();
            let prev = sample_state(t0);
            let t1 = t0 + Duration::from_secs(1);
            assert!(!should_push_update(&prev, &sample_next(1, 11_000), t1, false));
            let t2 = t0 + Duration::from_secs(45);
            assert!(!should_push_update(&prev, &sample_next(1, 55_200), t2, false));
            // Half as fast again, and then only that.
            assert!(should_push_update(&prev, &TrackSnapshot { speed: 1.5, ..sample_next(1, 11_000) }, t1, false));
            let fast = PublishedState { speed: 1.5, ..sample_state(t0) };
            assert!(!should_push_update(&fast, &TrackSnapshot { speed: 1.5, ..sample_next(1, 77_500) }, t2, false));
        }

        #[test]
        fn seek_or_drift_triggers_update() {
            let t0 = Instant::now();
            let prev = sample_state(t0);
            let t1 = t0 + Duration::from_secs(1);
            assert!(should_push_update(&prev, &sample_next(1, 30_000), t1, false));
            let paused = PublishedState {
                status: 2,
                ..sample_state(t0)
            };
            assert!(!should_push_update(&paused, &sample_next(2, 10_000), t1, false));
            assert!(should_push_update(&paused, &sample_next(2, 12_000), t1, false));
        }

        #[test]
        fn metadata_change_on_same_uri_triggers_update() {
            let t0 = Instant::now();
            let prev = sample_state(t0);
            let next = TrackSnapshot {
                title: "Updated Song",
                ..sample_next(1, 10_500)
            };
            assert!(should_push_update(
                &prev,
                &next,
                t0 + Duration::from_millis(500),
                false
            ));
        }

        #[test]
        fn artwork_arrival_triggers_update() {
            let t0 = Instant::now();
            let prev = sample_state(t0);
            assert!(should_push_update(
                &prev,
                &sample_next(1, 10_500),
                t0 + Duration::from_millis(500),
                true
            ));
        }

        #[test]
        fn buffering_uses_paused_rate_until_playing() {
            let mut state = PlayerState {
                now_playing: Some(rustify_core::catalog::Track {
                    uri: "spotify:track:abc".into(),
                    ..Default::default()
                }),
                playing: true,
                audio_loading: true,
                ..PlayerState::default()
            };
            assert_eq!(playback_status(&state), 2);
            state.audio_loading = false;
            assert_eq!(playback_status(&state), 1);
            state.playing = false;
            state.paused = true;
            assert_eq!(playback_status(&state), 2);
            state.paused = false;
            assert_eq!(playback_status(&state), 0);
        }

        #[test]
        fn normalize_art_url_handles_spotify_uris_and_https() {
            assert_eq!(
                normalize_art_url("spotify:image:ab67616d0000b273"),
                Some("https://i.scdn.co/image/ab67616d0000b273".into())
            );
            assert_eq!(
                normalize_art_url("https://i.scdn.co/image/test"),
                Some("https://i.scdn.co/image/test".into())
            );
            assert_eq!(
                normalize_art_url("0123456789abcdef0123456789abcdef"),
                Some("https://i.scdn.co/image/0123456789abcdef0123456789abcdef".into())
            );
            assert_eq!(normalize_art_url("spotify:image:"), None);
            assert_eq!(normalize_art_url("not-a-url"), None);
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::Media;

/// What the notification of Android shows, to tell when it has to change. Plain, so that its
/// tests run on any computer.
#[cfg(any(target_os = "android", test))]
mod shown {
    use rustify_player::PlayerState;
    use std::time::Instant;

    /// How far the time of a song may be from where the notification has it moving on to.
    const DRIFT_MS: i64 = 1500;

    /// Whether the song plays or waits, paused or loading. None when nothing is to be shown.
    pub fn playing(a: &PlayerState) -> Option<bool> {
        if a.is_playing() && !a.audio_loading {
            Some(true)
        } else if a.now_playing.is_some() && (a.paused || a.audio_loading) {
            Some(false)
        } else {
            None
        }
    }

    /// The song as the player has it now.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Song<'a> {
        pub uri: &'a str,
        pub title: &'a str,
        pub artist: &'a str,
        pub album: &'a str,
        pub duration_ms: u64,
        pub playing: bool,
        pub position_ms: u64,
        /// How fast it goes on from there. 1 is the song as it was made.
        pub speed: f32,
    }

    /// The song as the notification has shown it since `at`.
    pub struct Shown {
        uri: String,
        title: String,
        artist: String,
        album: String,
        duration_ms: u64,
        playing: bool,
        position_ms: u64,
        speed: f32,
        at: Instant,
    }

    impl Shown {
        pub fn new(s: &Song, at: Instant) -> Self {
            Self {
                uri: s.uri.into(),
                title: s.title.into(),
                artist: s.artist.into(),
                album: s.album.into(),
                duration_ms: s.duration_ms,
                playing: s.playing,
                position_ms: s.position_ms,
                speed: s.speed,
                at,
            }
        }

        /// Whether the notification has to show `s` at `now`: another song, a pause or a play,
        /// another speed, or a time that playing on does not explain, after a seek.
        pub fn stale(&self, s: &Song, now: Instant) -> bool {
            let then = (self.uri.as_str(), self.title.as_str(), self.artist.as_str(), self.album.as_str());
            if then != (s.uri, s.title, s.artist, s.album)
                || (self.duration_ms, self.playing, self.speed) != (s.duration_ms, s.playing, s.speed)
            {
                return true;
            }
            let moved = if self.playing { (now.saturating_duration_since(self.at).as_millis() as f32 * self.speed) as i64 } else { 0 };
            (s.position_ms as i64 - self.position_ms as i64 - moved).abs() > DRIFT_MS
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::Duration;

        fn song(playing: bool, position_ms: u64) -> Song<'static> {
            Song {
                uri: "spotify:track:a",
                title: "Song",
                artist: "Artist",
                album: "Album",
                duration_ms: 180_000,
                playing,
                position_ms,
                speed: 1.,
            }
        }

        #[test]
        fn a_song_that_plays_on_is_not_shown_again() {
            let t = Instant::now();
            let shown = Shown::new(&song(true, 10_000), t);
            assert!(!shown.stale(&song(true, 11_000), t + Duration::from_secs(1)));
            assert!(!shown.stale(&song(true, 55_200), t + Duration::from_secs(45)));
            let paused = Shown::new(&song(false, 10_000), t);
            assert!(!paused.stale(&song(false, 10_000), t + Duration::from_secs(30)));
        }

        #[test]
        fn a_seek_a_pause_or_another_song_is_shown() {
            let t = Instant::now();
            let later = t + Duration::from_secs(1);
            let shown = Shown::new(&song(true, 10_000), t);
            assert!(shown.stale(&song(true, 30_000), later));
            assert!(shown.stale(&song(false, 11_000), later));
            assert!(shown.stale(&Song { title: "Another", ..song(true, 11_000) }, later));
            assert!(shown.stale(&Song { duration_ms: 200_000, ..song(true, 11_000) }, later));
            let paused = Shown::new(&song(false, 10_000), t);
            assert!(paused.stale(&song(false, 12_000), later));
        }

        #[test]
        fn a_slowed_song_is_shown_once_and_then_goes_on_slowly() {
            let t = Instant::now();
            let slow = |position_ms| Song { speed: 0.8, ..song(true, position_ms) };
            assert!(Shown::new(&song(true, 10_000), t).stale(&slow(10_000), t));
            let shown = Shown::new(&slow(10_000), t);
            assert!(!shown.stale(&slow(26_000), t + Duration::from_secs(20)));
            assert!(shown.stale(&slow(30_000), t + Duration::from_secs(20)));
        }

        #[test]
        fn a_song_is_shown_while_it_plays_waits_or_loads() {
            let mut a = PlayerState {
                now_playing: Some(Default::default()),
                playing: true,
                audio_loading: true,
                ..PlayerState::default()
            };
            assert_eq!(playing(&a), Some(false));
            a.audio_loading = false;
            assert_eq!(playing(&a), Some(true));
            a.paused = true;
            assert_eq!(playing(&a), Some(false));
            a.paused = false;
            a.playing = false;
            assert_eq!(playing(&a), None);
            a.now_playing = None;
            a.paused = true;
            assert_eq!(playing(&a), None);
        }
    }
}

/// Android: the song that plays goes to the service of
/// android/app/src/main/java/app/fourify/player/PlaybackService.java, which shows it in a
/// notification, on the lock screen and to headsets and cars, and keeps the app playing behind
/// other apps. Their buttons come back through
/// [`android::Java_app_fourify_player_PlaybackService_command`].
#[cfg(target_os = "android")]
mod android {
    use super::shown::{playing, Shown, Song};
    use crate::connect::Remote;
    use rust_glass::android::jni::{self, objects::{JClass, JObject, JValue}, JNIEnv};
    use rust_glass::winit::window::Window;
    use rustify_player::{Player, PlayerState};
    use std::io::Read;
    use std::sync::atomic::{AtomicI8, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};

    // What a button asks, numbered as in PlaybackService.java.
    const PLAY: i32 = 1;
    const PAUSE: i32 = 2;
    const NEXT: i32 = 3;
    const PREVIOUS: i32 = 4;
    const SEEK: i32 = 5;
    /// Android gives back the sound it took for a call, say, and the song plays on.
    const RESUME: i32 = 6;

    const SERVICE: &str = "app.fourify.player.PlaybackService";
    const MAX_ART_BYTES: usize = 8 * 1024 * 1024;

    /// The player that the buttons are for, while there is a [`Media`].
    static TARGET: Mutex<Option<(Player, Arc<AtomicI8>, Remote)>> = Mutex::new(None);

    /// A button of the notification, the lock screen, a headset or a car. Java calls it on its
    /// main thread, where it must not wait: the player only gets a message.
    #[no_mangle]
    pub extern "system" fn Java_app_fourify_player_PlaybackService_command(
        _env: *mut std::ffi::c_void,
        _class: *mut std::ffi::c_void,
        what: i32,
        arg: i64,
    ) {
        // A panic is not to go on into Java.
        let _ = std::panic::catch_unwind(|| command(what, arg));
    }

    fn command(what: i32, arg: i64) {
        let Some((p, direction, remote)) = TARGET.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            return;
        };
        let a = p.snapshot();
        match what {
            // The listener has moved the music to another device meanwhile, where it stays.
            RESUME if remote.other().is_some() => {}
            PLAY | RESUME if !a.is_playing() && !a.audio_loading && a.now_playing.is_some() => p.toggle_pause(),
            PAUSE if a.is_playing() => p.toggle_pause(),
            NEXT => {
                direction.store(1, Ordering::Relaxed);
                p.next()
            }
            PREVIOUS => {
                direction.store(-1, Ordering::Relaxed);
                p.previous()
            }
            SEEK => {
                let end = a.duration_ms.max(a.now_playing.as_ref().map_or(0, |s| s.duration_ms));
                p.seek_ms((arg.max(0) as u64).min(end))
            }
            _ => {}
        }
    }

    pub struct Media {
        shown: Option<Shown>,
        art_tx: Option<mpsc::Sender<String>>,
        art_rx: mpsc::Receiver<(String, Vec<u8>)>,
        /// The cover of the song, and whether Java has it.
        art: Option<(String, bool)>,
        pub direction: Arc<AtomicI8>,
    }

    impl Drop for Media {
        fn drop(&mut self) {
            let _ = self.hide();
            let mut target = TARGET.lock().unwrap_or_else(|e| e.into_inner());
            if target.as_ref().is_some_and(|(_, d, _)| Arc::ptr_eq(d, &self.direction)) {
                *target = None
            }
        }
    }

    impl Media {
        pub fn start(_w: &Window, player: &Player, remote: Remote) -> Option<Self> {
            let direction = Arc::new(AtomicI8::new(0));
            *TARGET.lock().unwrap_or_else(|e| e.into_inner()) = Some((player.clone(), direction.clone(), remote));
            let (art_tx, art_rx) = art_worker();
            Some(Self { shown: None, art_tx, art_rx, art: None, direction })
        }

        pub fn sync(&mut self, a: &PlayerState) -> Result<(), ()> {
            let (Some(song), Some(playing)) = (&a.now_playing, playing(a)) else {
                return self.hide();
            };
            // The song that Fourify opens with, paused, gets no notification until it plays.
            if self.shown.is_none() && !playing {
                return Ok(());
            }
            // None keeps the cover that Java has, and an empty one takes it away.
            let mut cover = None;
            let url = song.art.pick(640).and_then(|raw| crate::session::remote_image_url(&raw));
            if self.art.as_ref().map(|(u, _)| u) != url.as_ref() {
                if self.art.take().is_some_and(|(_, sent)| sent) {
                    cover = Some(Vec::new())
                }
                if let Some(url) = url {
                    if let Some(tx) = &self.art_tx {
                        let _ = tx.send(url.clone());
                    }
                    self.art = Some((url, false))
                }
            }
            while let Ok((url, bytes)) = self.art_rx.try_recv() {
                if let Some((wanted, sent)) = &mut self.art {
                    if *wanted == url {
                        *sent = true;
                        cover = Some(bytes)
                    }
                }
            }
            let next = Song {
                uri: &song.uri,
                title: &song.title,
                artist: &song.artist_names,
                album: song.album.as_ref().map_or("", |x| x.name.as_str()),
                duration_ms: a.duration_ms.max(song.duration_ms),
                playing,
                position_ms: a.position_ms,
                speed: a.speed,
            };
            let now = Instant::now();
            if cover.is_none() && self.shown.as_ref().is_some_and(|s| !s.stale(&next, now)) {
                return Ok(());
            }
            // Kept also when Java fails, so that it is not called again every frame.
            self.shown = Some(Shown::new(&next, now));
            show(&next, cover.as_deref()).ok_or(())
        }

        fn hide(&mut self) -> Result<(), ()> {
            self.art = None;
            if self.shown.take().is_none() {
                return Ok(());
            }
            service(|env, _, class| env.call_static_method(class, "hide", "()V", &[]).map(drop)).ok_or(())
        }
    }

    /// Runs `f` with the application and the class of the service.
    fn service(f: impl for<'a> FnOnce(&mut JNIEnv<'a>, &JObject, &JClass<'a>) -> jni::errors::Result<()>) -> Option<()> {
        rust_glass::android::with_context(|env, app| {
            let loader = env.call_method(app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
            let name = env.new_string(SERVICE)?;
            let class = env
                .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
                .l()?;
            f(env, app, &JClass::from(class))
        })
    }

    fn show(s: &Song, cover: Option<&[u8]>) -> Option<()> {
        service(|env, app, class| {
            let title = env.new_string(s.title)?;
            let artist = env.new_string(s.artist)?;
            let album = env.new_string(s.album)?;
            let bytes = match cover {
                Some(b) => Some(env.byte_array_from_slice(b)?),
                None => None,
            };
            let none = JObject::null();
            let picture: &JObject = bytes.as_deref().unwrap_or(&none);
            let position = if s.duration_ms > 0 { s.position_ms.min(s.duration_ms) } else { s.position_ms };
            env.call_static_method(
                class,
                "show",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JJFZ[B)V",
                &[
                    JValue::Object(app),
                    JValue::Object(&title),
                    JValue::Object(&artist),
                    JValue::Object(&album),
                    JValue::Long(s.duration_ms as i64),
                    JValue::Long(position as i64),
                    JValue::Float(s.speed),
                    JValue::Bool(s.playing.into()),
                    JValue::Object(picture),
                ],
            )
            .map(drop)
        })
    }

    /// Fetches covers on a thread of its own, the last one asked for.
    fn art_worker() -> (Option<mpsc::Sender<String>>, mpsc::Receiver<(String, Vec<u8>)>) {
        let (req_tx, req_rx) = mpsc::channel::<String>();
        let (res_tx, res_rx) = mpsc::channel::<(String, Vec<u8>)>();
        let spawned = std::thread::Builder::new().name("android-media-cover".into()).spawn(move || {
            let Ok(client) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(10)).build() else {
                return;
            };
            while let Ok(mut url) = req_rx.recv() {
                // Songs skipped quickly need only the cover of the last one.
                while let Ok(newer) = req_rx.try_recv() {
                    url = newer;
                }
                let Ok(resp) = client.get(&url).send() else { continue };
                if !resp.status().is_success() || resp.content_length().is_some_and(|len| len > MAX_ART_BYTES as u64) {
                    continue;
                }
                let mut bytes = Vec::new();
                if resp.take(MAX_ART_BYTES as u64 + 1).read_to_end(&mut bytes).is_err()
                    || bytes.is_empty()
                    || bytes.len() > MAX_ART_BYTES
                {
                    continue;
                }
                if res_tx.send((url, bytes)).is_err() {
                    break;
                }
            }
        });
        (spawned.ok().map(|_| req_tx), res_rx)
    }
}

#[cfg(target_os = "android")]
pub use android::Media;

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "android")))]
pub struct Media {
    pub direction: Arc<std::sync::atomic::AtomicI8>,
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "android")))]
impl Media {
    pub fn start(_w: &Window, _player: &Player, _remote: connect::Remote) -> Option<Self> {
        None
    }
    pub fn sync(&mut self, _a: &PlayerState) -> Result<(), ()> {
        Ok(())
    }
}

#[cfg(windows)]
fn local_cover_bytes(url: &str) -> Option<Vec<u8>> {
    use std::path::Component;
    let raw = url.strip_prefix("rustify-cover:")?;
    let path = std::path::PathBuf::from(raw);
    let covers = rustify_core::user_data::data_dir().join("covers");
    if !path.is_absolute()
        || !path.starts_with(&covers)
        || path.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_file() || meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    std::fs::read(&path).ok()
}

#[cfg(windows)]
fn fetch_art_bytes(client: &reqwest::blocking::Client, url: &str) -> Option<Vec<u8>> {
    if let Some(bytes) = local_cover_bytes(url) {
        return Some(bytes);
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let resp = client
        .get(url)
        .header("User-Agent", "Spotify/1.3.14.3042")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    Some(bytes.to_vec())
}

#[cfg(windows)]
fn thumbnail_from_bytes(bytes: &[u8]) -> Result<RandomAccessStreamReference> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.FlushAsync()?.join()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    RandomAccessStreamReference::CreateFromStream(&stream)
}

#[cfg(windows)]
pub struct Media {
    controls: Controls,
    keys: i64,
    seek: Option<i64>,
    last: Option<(String, Status)>,
    at: u64,
    art_req: mpsc::Sender<(String, String)>,
    art_res: mpsc::Receiver<(String, String, Option<Vec<u8>>)>,
    art_requested: Option<String>,
    art_applied: Option<String>,
    art_cache: Option<(String, Vec<u8>)>,
    pub direction: Arc<AtomicI8>,
}
#[cfg(windows)]
impl Drop for Media {
    fn drop(&mut self) {
        let _ = self.controls.RemoveButtonPressed(self.keys);
        if let Some(token) = self.seek {
            let _ = self.controls.RemovePlaybackPositionChangeRequested(token);
        }
        let _ = self.controls.SetIsEnabled(false);
        if let Ok(d) = self.controls.DisplayUpdater() {
            let _ = d.ClearAll();
            let _ = d.Update();
        }
    }
}
#[cfg(windows)]
impl Media {
    pub fn start(w: &Window, player: &Player, remote: connect::Remote) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = w.window_handle().ok()?.as_raw() else {
            return None;
        };
        Self::attach(HWND(handle.hwnd.get() as _), player, remote).ok()
    }
    fn attach(hwnd: HWND, player: &Player, remote: connect::Remote) -> Result<Self> {
        let api = factory::<Controls, ISystemMediaTransportControlsInterop>()?;
        // The winit host owns this HWND for the entire media session.
        let controls: Controls = unsafe { api.GetForWindow(hwnd)? };
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        let p = player.clone();
        let direction = Arc::new(AtomicI8::new(0));
        let dir = direction.clone();
        let away = remote.clone();
        let keys = controls.ButtonPressed(&TypedEventHandler::<Controls, Press>::new(
            move |_, args| {
                if let Some(event) = args.as_ref() {
                    let a = p.snapshot();
                    if let Some((id, playing)) = elsewhere(&away, &a) {
                        if let Some(endpoint) = remote_command(event.Button()?, playing) {
                            match endpoint {
                                "skip_next" => dir.store(1, Ordering::Relaxed),
                                "skip_prev" => dir.store(-1, Ordering::Relaxed),
                                _ => (),
                            }
                            away.send(&id, serde_json::json!({ "endpoint": endpoint }))
                        }
                    } else if let Some(cmd) = command(event.Button()?, a.is_playing()) {
                        match cmd {
                            PlayerCommand::Next => dir.store(1, Ordering::Relaxed),
                            PlayerCommand::Previous => dir.store(-1, Ordering::Relaxed),
                            _ => (),
                        }
                        p.send(cmd)
                    }
                }
                Ok(())
            },
        ))?;
        let p = player.clone();
        let seek = controls
            .PlaybackPositionChangeRequested(&TypedEventHandler::<Controls, Seek>::new(
                move |_, args| {
                    if let Some(e) = args.as_ref() {
                        let to = e.RequestedPlaybackPosition()?.Duration.max(0) as u64 / 10000;
                        let a = p.snapshot();
                        if let Some((id, _)) = elsewhere(&remote, &a) {
                            remote.send(&id, serde_json::json!({ "endpoint": "seek_to", "value": to, "position": to }))
                        } else {
                            p.seek_ms(to.min(a.duration_ms))
                        }
                    }
                    Ok(())
                },
            ))
            .ok();
        let (art_req, req_rx) = mpsc::channel::<(String, String)>();
        let (res_tx, art_res) = mpsc::channel::<(String, String, Option<Vec<u8>>)>();
        std::thread::Builder::new()
            .name("smtc-art".into())
            .spawn(move || {
                let client = reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(10))
                    .build()
                    .unwrap_or_else(|_| reqwest::blocking::Client::new());
                while let Ok(mut job) = req_rx.recv() {
                    // Coalesce rapid skips so we only fetch the latest track's cover.
                    while let Ok(newer) = req_rx.try_recv() {
                        job = newer;
                    }
                    let (uri, url) = job;
                    let bytes = fetch_art_bytes(&client, &url);
                    if res_tx.send((uri, url, bytes)).is_err() {
                        break;
                    }
                }
            })
            .ok();
        Ok(Self {
            controls,
            keys,
            seek,
            last: None,
            at: 0,
            art_req,
            art_res,
            art_requested: None,
            art_applied: None,
            art_cache: None,
            direction,
        })
    }
    pub fn sync(&mut self, a: &PlayerState) -> Result<()> {
        let Some(song) = &a.now_playing else {
            if self.last.take().is_some() {
                self.art_requested = None;
                self.art_applied = None;
                while self.art_res.try_recv().is_ok() {}
                self.controls.SetPlaybackStatus(Status::Stopped)?;
                self.controls.SetIsEnabled(false)?
            }
            return Ok(());
        };
        let status = if a.is_playing() {
            Status::Playing
        } else {
            Status::Paused
        };
        let art_url = song.art.pick(640).filter(|u| !u.is_empty());
        let changed = self.last.as_ref().is_none_or(|(u, _)| u != &song.uri);
        if changed {
            let d = self.controls.DisplayUpdater()?;
            d.ClearAll()?;
            d.SetType(MediaPlaybackType::Music)?;
            let m = d.MusicProperties()?;
            m.SetTitle(&HSTRING::from(&song.title))?;
            m.SetArtist(&HSTRING::from(&song.artist_names))?;
            if let Some(album) = &song.album {
                m.SetAlbumTitle(&HSTRING::from(&album.name))?
            }
            self.art_requested = None;
            self.art_applied = None;
            if let Some(url) = &art_url {
                if let Some((cached_url, cached_bytes)) = &self.art_cache {
                    if cached_url == url {
                        if let Ok(thumb) = thumbnail_from_bytes(cached_bytes) {
                            let _ = d.SetThumbnail(&thumb);
                            self.art_applied = Some(url.clone());
                            self.art_requested = Some(url.clone());
                        }
                    }
                }
                if self.art_requested.is_none() {
                    let _ = self.art_req.send((song.uri.clone(), url.clone()));
                    self.art_requested = Some(url.clone());
                }
            }
            d.Update()?;
            self.controls.SetIsEnabled(true)?;
        } else if let Some(url) = &art_url {
            if self.art_requested.as_deref() != Some(url.as_str()) {
                let mut applied_from_cache = false;
                if let Some((cached_url, cached_bytes)) = &self.art_cache {
                    if cached_url == url {
                        if let Ok(thumb) = thumbnail_from_bytes(cached_bytes) {
                            let d = self.controls.DisplayUpdater()?;
                            let _ = d.SetThumbnail(&thumb);
                            d.Update()?;
                            self.art_applied = Some(url.clone());
                            applied_from_cache = true;
                        }
                    }
                }
                if !applied_from_cache {
                    let _ = self.art_req.send((song.uri.clone(), url.clone()));
                }
                self.art_requested = Some(url.clone());
            }
        }
        while let Ok((uri, url, bytes)) = self.art_res.try_recv() {
            if let Some(bytes) = bytes {
                self.art_cache = Some((url.clone(), bytes.clone()));
                if uri == song.uri && self.art_applied.as_deref() != Some(url.as_str()) {
                    if let Ok(thumb) = thumbnail_from_bytes(&bytes) {
                        let d = self.controls.DisplayUpdater()?;
                        d.SetThumbnail(&thumb)?;
                        d.Update()?;
                        self.art_applied = Some(url);
                    }
                }
            }
        }
        if changed || self.last.as_ref().is_none_or(|(_, s)| *s != status) {
            self.controls.SetPlaybackStatus(status)?;
            self.last = Some((song.uri.clone(), status))
        } else if self.at.abs_diff(a.position_ms) < 1000 {
            return Ok(());
        }
        self.at = a.position_ms;
        let t = Timeline::new()?;
        let span = |n: u64| TimeSpan {
            Duration: n as i64 * 10000,
        };
        t.SetStartTime(span(0))?;
        t.SetMinSeekTime(span(0))?;
        t.SetEndTime(span(a.duration_ms))?;
        t.SetMaxSeekTime(span(a.duration_ms))?;
        t.SetPosition(span(a.position_ms.min(a.duration_ms)))?;
        self.controls.UpdateTimelineProperties(&t)
    }
}
#[cfg(windows)]
fn command(button: Button, running: bool) -> Option<PlayerCommand> {
    Some(match button {
        Button::Play if !running => PlayerCommand::TogglePause,
        Button::Pause if running => PlayerCommand::TogglePause,
        Button::Next => PlayerCommand::Next,
        Button::Previous => PlayerCommand::Previous,
        Button::Stop => PlayerCommand::Stop,
        _ => return None,
    })
}
/// The device that the media keys are for when it is not this one, and whether it plays: the one
/// that has the music, as for the buttons in the window. Without it a key for the next song took
/// the music away from there.
#[cfg(windows)]
fn elsewhere(remote: &connect::Remote, local: &PlayerState) -> Option<(String, bool)> {
    if local.is_playing() || local.audio_loading {
        return None;
    }
    remote.other()
}
/// What a media key asks of another device, in the words of Connect. The key for play and pause
/// comes as `Play` while the window is hidden, since Windows then knows of the song here only.
#[cfg(windows)]
fn remote_command(button: Button, playing: bool) -> Option<&'static str> {
    Some(match button {
        Button::Play if !playing => "resume",
        Button::Play | Button::Pause | Button::Stop if playing => "pause",
        Button::Next => "skip_next",
        Button::Previous => "skip_prev",
        _ => return None,
    })
}
#[cfg(windows)]
#[test]
fn media_keys_steer_the_device_that_plays() {
    let asks = |button, playing| remote_command(button, playing);
    assert_eq!((asks(Button::Play, false), asks(Button::Play, true)), (Some("resume"), Some("pause")));
    // A pause never starts anything.
    assert_eq!((asks(Button::Pause, true), asks(Button::Pause, false)), (Some("pause"), None));
    assert_eq!((asks(Button::Stop, true), asks(Button::Stop, false)), (Some("pause"), None));
    assert_eq!((asks(Button::Next, true), asks(Button::Previous, false)), (Some("skip_next"), Some("skip_prev")));
}
#[cfg(windows)]
#[test]
fn transport_commands_are_idempotent() {
    use PlayerCommand::*;
    assert!(command(Button::Play, true).is_none());
    assert!(command(Button::Pause, false).is_none());
    assert!(matches!(command(Button::Pause, true), Some(TogglePause)));
    assert!(matches!(command(Button::Play, false), Some(TogglePause)));
    assert!(matches!(command(Button::Next, true), Some(Next)));
    assert!(matches!(command(Button::Previous, true), Some(Previous)));
    assert!(matches!(command(Button::Stop, true), Some(Stop)));
}

#[cfg(windows)]
#[test]
fn smtc_thumbnail_stream_is_readable_multiple_times() {
    use windows::Storage::Streams::DataReader;
    let payload = b"\x89PNG\r\n\x1a\nfake-cover-bytes";
    let thumb = thumbnail_from_bytes(payload).expect("create thumbnail");
    for _ in 0..2 {
        let stream = thumb.OpenReadAsync().unwrap().join().unwrap();
        let size = stream.Size().unwrap() as u32;
        assert_eq!(size as usize, payload.len());
        let reader = DataReader::CreateDataReader(&stream).unwrap();
        reader.LoadAsync(size).unwrap().join().unwrap();
        let mut buf = vec![0u8; size as usize];
        reader.ReadBytes(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), payload);
    }
}
