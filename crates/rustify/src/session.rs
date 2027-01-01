use super::*;
fn extras_path() -> PathBuf {
    user_data::data_dir().join("interface.json")
}
/// What a settings file held when it was last given to the writer.
fn checksum(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// How long after a change of the Discord settings another one belongs to the same row of them.
const DISCORD_SETTLES: Duration = Duration::from_secs(2);

fn restore_for_account(saved: &str, current: &str) -> bool {
    saved.is_empty() || current.is_empty() || saved.eq_ignore_ascii_case(current)
}

fn same_folder(a: &str, b: &str) -> bool {
    if cfg!(any(windows, target_os = "macos")) { a.eq_ignore_ascii_case(b) } else { a == b }
}

fn history_label(item: &RecentItem) -> Option<(String, String)> {
    (item.kind == EntityKind::Track).then(|| {
        (
            item.title.trim().to_lowercase(),
            item.subtitle.trim().to_lowercase(),
        )
    })
}

fn merge_search_history(
    local: &[RecentItem],
    server: &[RecentItem],
    hidden: &[String],
) -> Vec<RecentItem> {
    let hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut seen_labels = HashSet::new();
    for item in local.iter().chain(server) {
        if item.uri.is_empty()
            || hidden.contains(item.uri.as_str())
            || !seen.insert(item.uri.clone())
        {
            continue;
        }
        if let Some(label) = history_label(item) {
            if !seen_labels.insert(label) {
                continue;
            }
        }
        out.push(item.clone());
    }
    out.truncate(80);
    out
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
/// `ms` since 1970 the way Spotify writes a time.
pub fn iso(ms: u64) -> String {
    let (day, s) = (ms / 86_400_000 + 719_468, ms / 1000 % 86_400);
    // Years that begin in March have their leap day at the end, so months count evenly.
    let (era, day) = (day / 146_097, day % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (d, m) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let y = era * 400 + year + (m < 3) as u64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub(crate) fn remote_image_url(raw: &str) -> Option<String> {
    if let Some(id) = raw.strip_prefix("spotify:image:") {
        return Some(format!("https://i.scdn.co/image/{id}"));
    }
    if raw.starts_with("https://") || raw.starts_with("http://") {
        return Some(raw.into());
    }
    if raw.len() >= 32 && raw.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Some(format!("https://i.scdn.co/image/{raw}"));
    }
    None
}

pub(crate) fn remote_track_fallback(rt: &connect::RemoteTrackView, duration_ms: u64) -> Track {
    let meta = &rt.metadata;
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| meta.get(*k).filter(|v| !v.is_empty()).cloned())
    };
    let title =
        pick(&["title", "name", "track_name"]).unwrap_or_else(|| tr("Loading track…").into());
    let artist_names = pick(&["artist_name", "artist_names", "artist"]).unwrap_or_default();
    let album_title = pick(&["album_title", "album_name"]).unwrap_or_default();
    let album_uri = if rt.album_uri.is_empty() {
        pick(&["album_uri"]).unwrap_or_default()
    } else {
        rt.album_uri.clone()
    };
    let artist_uri = if rt.artist_uri.is_empty() {
        pick(&["artist_uri"]).unwrap_or_default()
    } else {
        rt.artist_uri.clone()
    };
    let album = (!album_uri.is_empty()).then(|| AlbumRef {
        uri: album_uri,
        name: album_title,
    });
    let artists = if !artist_uri.is_empty() && !artist_names.is_empty() {
        vec![ArtistRef {
            uri: artist_uri,
            name: artist_names.clone(),
        }]
    } else {
        Vec::new()
    };
    let mut art = ImageSet::default();
    if let Some(url) = pick(&["image_url", "image_uri", "image"]).and_then(|u| remote_image_url(&u))
    {
        art.sources.push(ImageSource {
            url,
            width: Some(640),
            height: Some(640),
        });
    }
    let duration = pick(&["duration"])
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(duration_ms);
    Track {
        uri: rt.uri.clone(),
        title,
        artists,
        artist_names,
        album,
        duration_ms: duration,
        art,
        playable: true,
        ..Default::default()
    }
}

/// Presses that seek, one soon after the other.
#[derive(Clone, Default)]
struct SeekRun {
    song: String,
    to: u64,
    /// Time of the last press, and of the last request.
    at: f64,
    sent: f64,
    /// The target still has to be sent.
    waits: bool,
}
/// Stops a second before the end, so a key that is held down does not run into the next song.
fn seek_target(from: u64, by: i64, duration: u64) -> u64 {
    from.saturating_add_signed(by).min(duration.saturating_sub(1000))
}
fn connect_toast(message: &str) -> String {
    match message {
        "Connect access denied" => tr("Spotify Connect access denied. Check your account.").into(),
        "Rate limited" => tr("Spotify Connect is rate limited. Try again in a minute.").into(),
        "Refreshing session" => tr("Refreshing Spotify session…").into(),
        "Connect request timed out" | "Connect unavailable" => {
            tr("Couldn't reach Spotify Connect. Check your connection.").into()
        }
        _ => tr("Spotify Connect request failed.").into(),
    }
}

impl Desk {
    pub fn playlist_sort_for(&self, uri: &str, liked: bool) -> PlaylistSortSetting {
        if css::spotify() && self.mixes(uri) {
            return PlaylistSortSetting::new(PlaylistSort::Custom);
        }
        self.extra
            .playlist_sort
            .get(uri)
            .copied()
            .unwrap_or_else(|| {
                if liked {
                    PlaylistSortSetting::new(PlaylistSort::Added)
                } else {
                    PlaylistSortSetting::default()
                }
            })
    }
    pub fn episode_sort_for(&self, uri: &str) -> EpisodeSort {
        self.extra.show_sort.get(uri).copied().unwrap_or_default()
    }
    /// Stores a podcast's episode order and fetches its pages again in that order.
    pub fn set_episode_sort(&mut self, uri: &str, sort: EpisodeSort) {
        self.extra.show_sort.insert(uri.to_string(), sort);
        if let Ok(mut sorts) = self.jobs.show_sort.lock() {
            sorts.insert(uri.to_string(), sort);
        }
        self.save();
        let mine = |r: &Route| matches!(r, Route::Item(u, _) if u == uri);
        self.pages.retain(|r, _| !mine(r));
        self.loading.retain(|r, _| !mine(r));
        self.errors.retain(|r, _| !mine(r));
        let target = Route::Item(uri.to_string(), 0);
        if matches!(&self.route, Route::Item(u, _) if u == uri) {
            self.switch(target)
        } else {
            self.go(target)
        }
    }
    pub fn playlist_order(&self, l: &PlaylistPage) -> Vec<usize> {
        let liked = l.uri == LIKED;
        playlist_sort_order(&l.tracks, self.playlist_sort_for(&l.uri, liked))
    }
    pub fn playlist_tracks_ordered(&self, l: &PlaylistPage) -> Vec<Track> {
        let order = self.playlist_order(l);
        if order.iter().enumerate().all(|(i, &j)| i == j) {
            l.tracks.clone()
        } else {
            order
                .into_iter()
                .filter_map(|i| l.tracks.get(i).cloned())
                .collect()
        }
    }
    pub fn new(s: AuthSession) -> Self {
        let prefs = user_data::load_preferences();
        let mut extra: Extras = match user_data::read_settings(&extras_path()) {
            Some(bytes) => match serde_json::from_slice(&bytes) {
                Ok(extra) => extra,
                Err(_) => {
                    let _ = std::fs::write(extras_path().with_extension("json.bak"), &bytes);
                    Extras {
                        lyric_size: 1,
                        ..Default::default()
                    }
                }
            },
            None => Extras {
                lyric_size: 1,
                ..Default::default()
            },
        };
        let language_first = extra.language.is_none();
        if language_first {
            extra.language = Some(crate::i18n::Language::detect());
        }
        crate::i18n::set(extra.language.unwrap_or_default());
        // The Spotify app may have taken its links back since, when it updated.
        #[cfg(windows)]
        crate::setup::sync_spotify_links(!extra.no_spotify_links);
        if std::mem::take(&mut extra.no_sweep) {
            extra.lyric_mode = LyricMode::Line;
        }
        let discord_migrated = extra.migrate_discord_default();
        let search_history_migrated = !extra.search_history_v2;
        if search_history_migrated {
            extra.local_recent.clear();
            extra.search_history_v2 = true;
        }
        if !extra.quality_split {
            // Before the streaming and download tiers were split, High meant 320 kbps.
            if extra.audio_quality == AudioQuality::High {
                extra.audio_quality = AudioQuality::VeryHigh;
            }
            extra.quality_split = true;
        }
        extra.validate_eq();
        themes::settle(&mut extra);
        css::set_colors(extra.colors);
        css::set_backdrop(extra.theme_background, false);
        rustify_core::spclient::set_audio_quality(extra.audio_quality);
        let cached_access = extra.dj_access;
        let skin = extra.skin.unwrap_or_default();
        let glass = extra.glass;
        let account = s.username().unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        let jobs = Jobs {
            api: ApiClient::from_session(&s),
            user: account.clone(),
            tx,
            limit: Arc::new(tokio::sync::Semaphore::new(6)),
            tracks: Default::default(),
            show_sort: Arc::new(std::sync::Mutex::new(extra.show_sort.clone())),
        };
        let cache = AudioCache::new(
            AudioCache::default_dir().dir(),
            prefs.audio_cache_limit_mb.clamp(64, 16384) * 1024 * 1024,
        );
        let manifest = OfflineManifest::default_path();
        let downloads = match OfflineManifest::try_load(&manifest) {
            Ok(mut downloads) => {
                if downloads.prune_missing(&cache) {
                    let _ = downloads.save_default();
                }
                downloads.cleanup_orphans(&cache);
                downloads
            }
            // Keep the audio, it is reused if the playlist is downloaded again.
            Err(_) => {
                let _ = std::fs::copy(&manifest, manifest.with_extension("json.bak"));
                OfflineManifest::default()
            }
        };
        let player = Player::spawn_with(s.clone(), cache);
        let audio = player.snapshot();
        player.set_volume(prefs.volume);
        player.send(PlayerCommand::SkipDjSpeech(extra.skip_dj_speech));
        player.equalizer().configure(extra.eq_config());
        player.equalizer().set_even(!extra.no_even);
        player.send(PlayerCommand::SetOutput(extra.output.clone()));
        player.set_auto_advance(prefs.auto_advance);
        player.set_blocked_artists(extra.blocked_artists.clone());
        player.set_shuffle(prefs.shuffle);
        player.set_repeat(match prefs.repeat.as_str() {
            "track" => RepeatMode::Track,
            "context" => RepeatMode::Context,
            _ => RepeatMode::Off,
        });
        let device_id = rustify_core::user_data::stable_device_id();
        let new_id = extra.connect_id != device_id;
        if new_id {
            extra.connect_id = device_id;
        }
        let mut d = Self {
            #[cfg(windows)]
            startup: None,
            dj: Default::default(),
            dj_access: if cfg!(test) {
                Some(true)
            } else {
                cached_access
            },
            connect: connect::Receiver::spawn(
                s,
                jobs.clone(),
                player.clone(),
                extra.connect_id.clone(),
                !cfg!(test),
                extra.private_session(),
            ),
            media: None,
            hotkeys: None,
            jam: None,
            jobs,
            rx,
            player,
            audio: audio.clone(),
            local: audio,
            prefs,
            extra,
            downloads,
            download: None,
            presence: None,
            route: Route::home(),
            pages: Pages::new(),
            loading: HashMap::new(),
            errors: HashMap::new(),
            serial: 0,
            likes: HashSet::new(),
            pending: None,
            art: Art::default(),
            mixer: Default::default(),
            themes: Default::default(),
            updater: Default::default(),
            news: updater::News::startup(),
            v: View::default(),
            #[cfg(not(feature = "lab"))]
            look: Look::of(skin, &glass),
            #[cfg(feature = "lab")]
            look: if skin == Skin::Glass { lab::look() } else { Look::of(skin, &glass) },
            #[cfg(feature = "lab")]
            lab: Default::default(),
        };
        d.v.connect = d.connect.snapshot();
        if language_first || discord_migrated || new_id || search_history_migrated {
            d.save();
        }
        if !cfg!(test) {
            stats::watch(d.player.clone(), Some(d.connect.watcher()), d.jobs.song_facts());
            d.jobs.recent_plays();
            d.jobs.mend_plays();
            d.jobs.keep_weeks();
            crate::sync::start(d.jobs.api.clone(), d.jobs.user.clone());
            crate::lastfm::start();
            crate::pulse::start(d.player.clone(), !d.extra.no_counts);
            d.jobs.dj_access();
            // YouTube Music is always on, so its first song, or a Jam's, need not wait for yt-dlp.
            if youtube::PLAYS {
                d.jobs.youtube_ready();
            }
            d.v.fill_presence = d.extra.fill_presence();
            if d.extra.own_presence() {
                d.presence = discord::spawn();
                d.v.own_presence = true;
            }
        }
        for r in [
            Route::home(),
            Route::Profile,
            Route::library(),
            Route::item(LIKED),
        ] {
            d.reload(r)
        }
        if restore_for_account(&d.prefs.last_account, &account)
            && !d.prefs.last_track_uri.is_empty()
        {
            let r = if local_files::is_local_uri(&d.prefs.last_track_uri) {
                Some(Route::Files)
            } else {
                Route::link(&d.prefs.last_context_uri)
                    .or_else(|| Route::link(&d.prefs.last_track_uri))
            };
            if let Some(r) = r {
                d.ensure(&r);
                d.v.restore = Some(r)
            }
        }
        d.open_as_left();
        d.v.history_loading = true;
        d.v.transition = Transition::Reveal;
        d.v.transition_at = -1.;
        d.v.entered = -1.;
        d.jobs.history();
        d.updater.check(false);
        d
    }
    /// Opens what was open when the app was closed. Back leads home from there.
    pub(crate) fn open_as_left(&mut self) {
        let Left { page, pane, queue_tab, library } = self.extra.left.clone();
        if let Some(r) = page.filter(|r| r.comes_back() && *r != self.route) {
            self.v.past.push(self.route.clone());
            self.switch(r)
        }
        self.v.library_open = library;
        // On a phone a panel covers the page, and the app opens on a page.
        if !cfg!(target_os = "android") {
            (self.v.pane, self.v.queue_tab) = (pane, queue_tab.min(1));
            self.pane_opened()
        }
    }
    /// Notes what is open, for the next start.
    fn note_open(&mut self) {
        let page = Left::page_of(&self.route, &self.v.past);
        let (v, left) = (&self.v, &self.extra.left);
        if left.page.as_ref() == page && (left.pane, left.queue_tab, left.library) == (v.pane, v.queue_tab, v.library_open) {
            return;
        }
        self.extra.left = Left { page: page.cloned(), pane: v.pane, queue_tab: v.queue_tab, library: v.library_open };
        self.save()
    }
    pub fn history_items(&self) -> Vec<RecentItem> {
        merge_search_history(
            &self.extra.local_recent,
            &self.v.history_searches,
            &self.extra.hidden_recent,
        )
    }
    pub fn refresh_history(&mut self, now: f64, force: bool) {
        if self.v.history_loading || (!force && now - self.v.history_at < 30.) {
            return;
        }
        self.v.history_loading = true;
        self.v.history_at = now;
        self.jobs.history();
    }
    pub fn remember_history(&mut self, item: RecentItem) {
        if item.uri.is_empty() || local_files::is_local_uri(&item.uri) || youtube::is_track(&item.uri) {
            return;
        }
        self.extra.hidden_recent.retain(|u| u != &item.uri);
        let label = history_label(&item);
        self.extra
            .local_recent
            .retain(|x| x.uri != item.uri && label.as_ref().is_none_or(|l| history_label(x).as_ref() != Some(l)));
        self.extra.local_recent.insert(0, item.clone());
        self.extra.local_recent.truncate(80);
        self.jobs.save_recent_search(item.uri);
        self.save();
    }
    pub fn remove_history_item(&mut self, uri: &str) {
        let label = self
            .v
            .history_searches
            .iter()
            .chain(&self.extra.local_recent)
            .find(|x| x.uri == uri)
            .and_then(history_label);
        let matches = |x: &RecentItem| {
            x.uri == uri
                || label
                    .as_ref()
                    .is_some_and(|l| history_label(x).as_ref() == Some(l))
        };
        let mut removed = Vec::new();
        for x in self
            .v
            .history_searches
            .iter()
            .chain(&self.extra.local_recent)
        {
            if matches(x) && !removed.contains(&x.uri) {
                removed.push(x.uri.clone());
            }
        }
        let before = self.v.history_searches.len() + self.extra.local_recent.len();
        self.v.history_searches.retain(|x| !matches(x));
        self.extra.local_recent.retain(|x| !matches(x));
        let was_search = before != self.v.history_searches.len() + self.extra.local_recent.len();
        for u in &removed {
            if !self.extra.hidden_recent.iter().any(|h| h == u) {
                self.extra.hidden_recent.push(u.clone());
            }
        }
        if removed.is_empty() && !self.extra.hidden_recent.iter().any(|u| u == uri) {
            self.extra.hidden_recent.push(uri.to_string());
        }
        self.save();
        if was_search {
            self.jobs.remove_recent_searches(if removed.is_empty() {
                vec![uri.to_string()]
            } else {
                removed
            });
        }
    }
    pub fn clear_history(&mut self) {
        let mut search_uris: Vec<String> = self
            .v
            .history_searches
            .iter()
            .chain(&self.extra.local_recent)
            .map(|it| it.uri.clone())
            .collect();
        search_uris.sort();
        search_uris.dedup();
        for it in self.history_items() {
            if !self.extra.hidden_recent.iter().any(|u| u == &it.uri) {
                self.extra.hidden_recent.push(it.uri);
            }
        }
        self.extra.hidden_recent.truncate(500);
        self.extra.local_recent.clear();
        self.extra.history.clear();
        self.v.history_searches.clear();
        self.save();
        if !search_uris.is_empty() {
            self.jobs.remove_recent_searches(search_uris);
        }
    }
    pub fn save(&mut self) {
        // Headless playback tests use a muted player and a temporary queue.
        if cfg!(test) {
            return;
        }
        let a = self.player.snapshot();
        let p = &mut self.prefs;
        if self.v.snapshot_ready {
            p.volume = a.volume;
            if a.context_uri != rustify_core::dj::URI {
                p.shuffle = a.shuffle;
                // Not as a Jam keeps it for a while.
                p.auto_advance = self.v.jam_advance.unwrap_or(a.auto_advance);
                p.repeat = format!("{:?}", a.repeat).to_lowercase();
            }
        }
        if let Some(t) = a.now_playing.as_ref().filter(|t| t.narration.is_none()) {
            if !self.jobs.user.is_empty() {
                p.last_account = self.jobs.user.clone();
            }
            p.last_track_uri = t.uri.clone();
            p.last_context_uri = if a.context_uri == rustify_core::dj::URI {
                t.uri.clone()
            } else {
                a.context_uri.clone()
            };
            p.last_context_label = a.context_label.clone();
            p.last_position_ms = if a.position_ms >= a.duration_ms {
                0
            } else {
                a.position_ms
            };
        }
        // While a song plays this runs every few seconds, and mostly only its position changed.
        // What is the same as last time is not written again, unless that write failed.
        let files = [
            (user_data::preferences_path(), serde_json::to_vec_pretty(p)),
            (extras_path(), serde_json::to_vec(&self.extra)),
        ];
        for ((path, bytes), saved) in files.into_iter().zip(&mut self.v.saved) {
            let Ok(bytes) = bytes else { continue };
            let sum = checksum(&bytes);
            if sum != *saved || saving::failed(&path) {
                *saved = sum;
                saving::write(path, bytes)
            }
        }
    }
    /// [`Self::save`], and waits until it is written.
    pub fn save_now(&mut self) {
        self.save();
        saving::flush();
        self.v.unsaved = saving::failed(&user_data::preferences_path());
    }
    pub fn shutdown(&mut self, ctx: &mut Context) {
        // Signing out stops playback but keeps the listening position for the
        // same account, just like closing and reopening the app.
        self.note_open();
        if self.v.logout {
            // The next one to sign in may be somebody else.
            self.extra.left.page = None
        }
        self.save();
        self.connect.close();
        self.quiz_quit();
        self.player.stop();
        // It would go on with the old login and the old proxy, and nobody would save its result.
        if let Some(download) = self.download.take() {
            download.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            ctx.toast(Some(Icon::Info), tr("Download canceled"))
        }
        if let Some(p) = self.presence.take() {
            p.clear()
        }
        self.art.clear(ctx);
        self.drop_share(ctx);
        self.extra.history.clear();
        // After what `save` gave the writer, so the history stays cleared.
        if let Ok(b) = serde_json::to_vec(&self.extra) {
            saving::write(extras_path(), b)
        }
        saving::flush()
    }
    pub fn reload(&mut self, r: Route) {
        if matches!(r, Route::Themes | Route::Theme(_) | Route::Stats | Route::Compare(_) | Route::Quiz) {
            return;
        }
        if r == Route::Settings {
            self.jobs.cache(false);
            if self.extra.output.is_some() && self.v.outputs.is_none() {
                self.jobs.outputs();
            }
            self.reload(Route::Profile);
            let me = self.pages.get(&Route::Profile).and_then(|p| match p.as_ref() {
                Page::Profile(user) => library::own_profile(user),
                _ => None,
            });
            if let Some(me) = me {
                self.reload(me)
            }
            return;
        }
        self.serial += 1;
        self.errors.remove(&r);
        self.loading.insert(r.clone(), self.serial);
        self.jobs.load(r, self.serial)
    }
    pub fn ensure(&mut self, r: &Route) {
        if !r.is_local()
            && !self.pages.contains_key(r)
            && !self.loading.contains_key(r)
            && !self.errors.contains_key(r)
        {
            self.reload(r.clone())
        }
    }
    pub fn go(&mut self, r: Route) {
        if rustify_core::dj::is_uri(r.uri()) {
            if self.dj.open {
                self.dj.open = false;
                self.dj.editing = false;
                self.v.menu = None;
            } else {
                self.open_dj();
            }
            return;
        }
        if r != self.route {
            self.find_forget(r.uri());
            self.v.past.push(self.route.clone());
            self.v.forward.clear();
            self.switch(r)
        } else {
            self.v.expanded = false
        }
    }
    pub fn switch(&mut self, r: Route) {
        // A song quiz that is left by any way stops its song at once.
        if self.route == Route::Quiz && r != Route::Quiz {
            self.quiz_left()
        }
        self.v.menu = None;
        self.v.strip_drag = None;
        self.v.strip_inertia = None;
        self.v.selecting = false;
        self.v.selected_tracks.clear();
        self.v.selection_uri.clear();
        self.v.selection_anchor = None;
        self.v.search_history_open = false;
        self.v.editing = false;
        self.v.expanded = false;
        // The field may be gone from the next page, and only it could clear this.
        self.v.searching = false;
        self.v.search_at = None;
        self.v.query = if let Route::Search(q) = &r {
            q.clone()
        } else {
            String::new()
        };
        let old_route = self.route.clone();
        let old_page = self.pages.get(&old_route).cloned();
        if self.v.edit_when_ready.as_deref() != Some(r.uri()) {
            self.v.edit_when_ready = None;
        }
        let transition = self
            .v
            .next_transition
            .take()
            .unwrap_or(Transition::Reveal);
        if !(matches!(transition, Transition::None)
            && matches!((&old_route, &r), (Route::Home(_), Route::Home(_))))
        {
            self.v.home_prev = None;
        }
        self.v.transition = transition;
        self.v.transition_at = -1.;
        self.v.loading_since = None;
        self.v.loading_out_from = 0.;
        self.v.page_in_at = 0.;
        self.v.hero_current = None;
        self.v.hero_stand = None;
        self.v.rendering_old = false;
        if matches!(
            transition,
            Transition::Slide(_) | Transition::SlideX(_) | Transition::Morph | Transition::Unfold
        ) {
            self.v.prev_route = Some(old_route.clone());
            self.v.prev_page = old_page;
        } else {
            self.v.prev_route = None;
            self.v.prev_page = None;
        }
        if !matches!(transition, Transition::Unfold) {
            self.v.flight = None;
        }
        if !matches!(transition, Transition::Morph) {
            self.v.cover_morph = None;
            self.v.morph_back = None;
        }
        if matches!(transition, Transition::Reveal) {
            self.v.entered = -1.;
        }
        if let Some(index) = sidebar_index(&r) {
            self.v.side_index = index;
        }
        if r == Route::Settings {
            self.jobs.cache(false)
        }
        if matches!(r, Route::Library(_)) {
            self.v.library_plays.remove(&r);
            self.v.found[2] = None
        }
        self.ensure(&r);
        self.route = r;
        if matches!(self.route, Route::Recents(_))
            && self.pages.contains_key(&self.route)
            && !self.loading.contains_key(&self.route)
            && !self.errors.contains_key(&self.route)
        {
            let recents = self.route.clone();
            self.reload(recents);
        }
        // Spotify reorders Home's shelves between loads, so reloading it while the
        // listener is away shifts the feed they come back to. Keep the Home they left.
    }
    /// Switching from the sidebar moves the page vertically in the direction
    /// of the sidebar item (`1.0` from below, `-1.0` from above).
    pub fn navigate_side(&mut self, r: Route, index: usize) {
        if r == self.route {
            self.v.next_transition = None;
            self.go(r);
            return;
        }
        let old = self.v.side_index;
        let dir = if index > old {
            1.
        } else if index < old {
            -1.
        } else {
            1.
        };
        self.v.side_index = index;
        self.v.next_transition = Some(Transition::Slide(dir));
        self.go(r);
    }
    fn reverse_morph_for(&self, target: &Route, old: &Route) -> Option<CoverMorph> {
        let b = self
            .v
            .morph_back
            .as_ref()
            .filter(|b| b.dest == *old && b.origin == *target)?
            .clone();
        let from = self
            .v
            .hero_current
            .as_ref()
            .filter(|(r, _)| *r == *old)
            .map(|(_, r)| *r)
            .or(b.hero)?;
        Some(CoverMorph {
            art: b.art,
            round: [b.round[1], b.round[0]],
            fallback: b.fallback,
            from,
            to: b.card,
            dest_route: target.clone(),
            at: -1.,
            reverse: true,
        })
    }
    fn forward_morph_for(&self, target: &Route, old: &Route) -> Option<CoverMorph> {
        let b = self
            .v
            .morph_back
            .as_ref()
            .filter(|b| b.origin == *old && b.dest == *target)?
            .clone();
        Some(CoverMorph {
            art: b.art,
            round: b.round,
            fallback: b.fallback,
            from: b.card,
            to: Rect::default(),
            dest_route: target.clone(),
            at: -1.,
            reverse: false,
        })
    }
    /// The flight between the page `all` with the cards of a shelf and the page `shelf`.
    fn flight(&self, all: &Route, shelf: &Route, back: bool) -> Option<Flight> {
        let Some(Page::Cards(p)) = self.pages.get(all).map(|p| &**p) else { return None };
        let (_, places) = p.from.as_ref().filter(|(r, _)| r == shelf)?;
        Some(Flight { page: all.clone(), title: p.title.clone(), shelf: places.clone(), back })
    }
    pub fn history_back(&mut self) {
        let Some(r) = self.v.past.pop() else {
            return;
        };
        self.v.forward.push(self.route.clone());
        let old = self.v.side_index;
        let target = sidebar_index(&r);
        if let Some(index) = target {
            self.v.side_index = index;
        }
        let dir = match target {
            Some(index) if index < old => -1.,
            Some(index) if index > old => 1.,
            _ => -1.,
        };
        let same_home = matches!((&self.route, &r), (Route::Home(_), Route::Home(_)));
        let reverse = self
            .reverse_morph_for(&r, &self.route)
            .filter(|_| !same_home);
        let flight = self.flight(&self.route, &r, true);
        self.v.next_transition = Some(if let Some(m) = reverse {
            self.v.cover_morph = Some(m);
            Transition::Morph
        } else if flight.is_some() {
            self.v.flight = flight;
            Transition::Unfold
        } else if same_home {
            Transition::SlideX(-1.)
        } else {
            Transition::Slide(dir)
        });
        self.switch(r);
    }
    pub fn history_forward(&mut self) {
        let Some(r) = self.v.forward.pop() else {
            return;
        };
        self.v.past.push(self.route.clone());
        let old = self.v.side_index;
        let target = sidebar_index(&r);
        if let Some(index) = target {
            self.v.side_index = index;
        }
        let dir = match target {
            Some(index) if index < old => -1.,
            Some(index) if index > old => 1.,
            _ => 1.,
        };
        let same_home = matches!((&self.route, &r), (Route::Home(_), Route::Home(_)));
        let forward = self
            .forward_morph_for(&r, &self.route)
            .filter(|_| !same_home);
        let flight = self.flight(&r, &self.route, false);
        self.v.next_transition = Some(if let Some(m) = forward {
            self.v.cover_morph = Some(m);
            Transition::Morph
        } else if flight.is_some() {
            self.v.flight = flight;
            Transition::Unfold
        } else if same_home {
            Transition::SlideX(1.)
        } else {
            Transition::Slide(dir)
        });
        self.switch(r);
    }
    pub fn open(&mut self, ctx: &mut Context, u: &str) {
        if rustify_core::dj::is_uri(u) {
            self.toggle_dj(ctx);
        } else if let Some(r) = Route::link(u) {
            self.go(r)
        } else if u == LOCAL {
            self.go_local()
        } else {
            ctx.toast(
                Some(Icon::Info),
                tr("This link isn’t available in the catalog"),
            )
        }
    }
    /// Moves a list that starts to play to the front of Recents.
    fn touch_library(&mut self) {
        if self.audio.is_playing() && self.audio.context_uri != self.v.library_last {
            self.v.library_last = self.audio.context_uri.clone();
            self.v.library_played.insert(self.v.library_last.clone(), iso(now_ms()));
            self.mark_played()
        }
    }
    /// Reads the library again now and then, as nothing tells the window what changed on another
    /// device: a Blend made on the phone, a playlist followed in the desktop app. Back in the
    /// window, the stats that the other devices sent meanwhile are asked for too.
    fn freshen_library(&mut self, ctx: &Context) {
        let focused = ctx.input.focused;
        let back = focused && !self.v.had_focus;
        self.v.had_focus = focused;
        if back {
            crate::sync::back()
        }
        let lists: Vec<Route> = self.pages.keys().filter(|r| matches!(r, Route::Library(_))).cloned().collect();
        if lists.is_empty() || lists.iter().any(|r| self.loading.contains_key(r)) {
            return;
        }
        let read = *self.v.library_read.get_or_insert_with(std::time::Instant::now);
        if library_stale(read.elapsed(), back) {
            self.v.library_read = Some(std::time::Instant::now());
            for r in lists {
                self.reload(r)
            }
        }
    }
    /// Spotify may not know yet what has just played, so every load of the library is told again.
    fn mark_played(&mut self) {
        let Some(page) = self.pages.get_mut(&Route::library()).filter(|_| !self.v.library_played.is_empty()) else { return };
        if let Page::Library(l) = Arc::make_mut(page) {
            for i in &mut l.items {
                let at = library::item_route(i).and_then(|r| self.v.library_played.get(r.uri()));
                if let Some(at) = at.filter(|at| **at > i.played_at) {
                    i.played_at = at.clone()
                }
            }
        }
    }
    pub fn library(&self) -> &[LibraryItem] {
        match self.pages.get(&Route::library()).map(AsRef::as_ref) {
            Some(Page::Library(l)) => &l.items,
            _ => &[],
        }
    }
    pub fn saved(&self, u: &str) -> bool {
        if let Some(value) = self.v.membership.get(u) {
            return *value;
        }
        if u.starts_with("spotify:track:") {
            self.likes.contains(u)
        } else {
            self.pages.iter().any(|(r, p)| {
                matches!(r, Route::Library(_))
                    && matches!(p.as_ref(),Page::Library(l) if l.items.iter().any(|i|i.uri==u))
            })
        }
    }
    pub fn artist_blocked(&self, uri: &str) -> bool {
        self.extra.blocked_artists.iter().any(|u| u == uri)
    }
    pub fn track_blocked(&self, track: &Track) -> bool {
        track.artists.iter().any(|a| self.artist_blocked(&a.uri))
    }
    pub fn sleep_status(&self) -> Option<String> {
        match self.v.sleep.as_ref()? {
            SleepTimer::Minutes { until, .. } => {
                let secs = until
                    .saturating_duration_since(Instant::now())
                    .as_secs()
                    .max(1);
                Some(format!("{}:{:02}", secs / 60, secs % 60))
            }
            SleepTimer::EndOfTrack { .. } => Some(tr("End of track").into()),
        }
    }
    pub fn set_sleep_minutes(&mut self, ctx: &mut Context, minutes: u64) {
        let until = Instant::now() + Duration::from_secs(minutes * 60);
        self.v.sleep = Some(SleepTimer::Minutes { until, minutes });
        ctx.toast(
            Some(Icon::Clock),
            &tf(
                "Sleep timer set for {count} minutes",
                &[("count", &minutes.to_string())],
            ),
        );
        ctx.request_repaint();
    }
    pub fn set_sleep_end_of_track(&mut self, ctx: &mut Context) {
        let Some(uri) = self.audio.now_playing.as_ref().map(|t| t.uri.clone()) else {
            ctx.toast(Some(Icon::Info), tr("Nothing is playing."));
            return;
        };
        self.v.sleep = Some(SleepTimer::EndOfTrack { uri });
        ctx.toast(
            Some(Icon::Clock),
            tr("Sleep timer set for the end of this track"),
        );
        ctx.request_repaint();
    }
    pub fn clear_sleep(&mut self, ctx: Option<&mut Context>) {
        self.v.sleep = None;
        if let Some(c) = ctx {
            c.toast(Some(Icon::Clock), tr("Sleep timer turned off"));
            c.request_repaint();
        }
    }
    pub fn remote_target(&self) -> Option<&str> {
        (!self.v.connect_remote.is_empty()).then_some(self.v.connect_remote.as_str())
    }
    pub fn remote_ab_active(&self) -> bool {
        self.v.remote_ab.markers() != rustify_player::AbRepeat::Off
    }

    /// The hidden/minimized app has no frame Context. Use a non-consuming
    /// current Connect snapshot so visible-mode error notifications aren't lost.
    pub fn poll_remote_ab_minimized(&mut self, local: &PlayerState) {
        if !self.remote_ab_active() { return; }
        let state = self.connect.snapshot();
        let device = if !local.is_playing() && !local.audio_loading
            && self.v.connect_pending.is_none()
        {
            state.cluster.as_ref().filter(|c| c.active_is_remote(&self.extra.connect_id))
                .map(|c| c.active_device_id.as_str())
        } else { None };
        if let Some((key, ms)) = self.v.remote_ab.tick(&state, device, now_ms(), Instant::now()) {
            let receipt = self.connect.seek_ab(key, ms);
            self.v.remote_ab.requested(receipt, Instant::now(), ms);
        }
    }

    fn active_remote_id(&self, local: &PlayerState) -> Option<String> {
        if !self.v.connect.enabled || !self.v.connect.connected {
            return None;
        }
        let cluster = self.v.connect.cluster.as_ref()?;
        if !cluster.active_is_remote(&self.extra.connect_id) {
            return None;
        }
        if local.is_playing() || local.audio_loading {
            return None;
        }
        cluster.active().map(|_| cluster.active_device_id.clone())
    }
    fn pause_active(&mut self) {
        if let Some(id) = self.remote_target().map(str::to_owned) {
            self.connect.set_paused(&id, true);
        } else {
            self.player.send(PlayerCommand::SetPaused(true));
        }
    }
    pub fn seek_active(&mut self, ms: u64) {
        if self.jam_steer(jam::Steer::Seek(ms)) {
            return;
        }
        if let Some(id) = self.remote_target().map(str::to_owned) {
            if self.v.remote_ab.markers() != rustify_player::AbRepeat::Off {
                let key = connect::AbKey::current(&self.v.connect, &id);
                if let Some((key, target)) = self.v.remote_ab.seek(key, ms) {
                    let receipt = self.connect.seek_ab(key, target);
                    self.v.remote_ab.requested(receipt, Instant::now(), target);
                }
            } else {
                self.connect.seek(&id, ms);
            }
        } else {
            self.player.seek_ms(ms);
        }
    }
    /// Seeks `by` milliseconds from here, or from the last target while presses follow each other:
    /// the player reports its position late, and another device much later. Runs every frame, with
    /// 0 when nothing was pressed.
    pub fn seek_by(&mut self, ctx: &mut Context, by: i64) {
        let duration = self.audio.duration_ms;
        let Some(song) = self.audio.now_playing.as_ref().map(|t| &t.uri).filter(|_| duration > 0) else { return };
        let id = Id::new("seek-run");
        let mut run: SeekRun = ctx.take(id);
        if run.song != *song || ctx.time - run.at > 2. {
            if by == 0 {
                return;
            }
            run = SeekRun { song: song.clone(), to: self.audio.position_ms, at: ctx.time, sent: f64::NEG_INFINITY, waits: false }
        }
        if by != 0 {
            let played = if self.audio.is_playing() { ((ctx.time - run.at) * 1000.) as u64 } else { 0 };
            run.to = seek_target(run.to + played, by, duration);
            run.at = ctx.time;
            run.waits = true
        }
        // Whatever else was pressed may move the song too.
        let over = by == 0 && (ctx.input.pressed || !ctx.input.keys.is_empty());
        // Another device takes one request after the other, and Spotify limits how many.
        if run.waits && (over || self.remote_target().is_none() || ctx.time - run.sent >= 0.2) {
            self.seek_active(run.to);
            run.sent = ctx.time;
            run.waits = false
        }
        if run.waits {
            ctx.request_repaint_after(Duration::from_millis(200))
        }
        if !over {
            ctx.set(id, run)
        }
    }
    pub fn set_volume_active(&mut self, volume: f32) {
        if let Some(id) = self.remote_target().map(str::to_owned) {
            let locked = self
                .v
                .connect
                .cluster
                .as_ref()
                .and_then(|c| c.active())
                .is_some_and(|d| d.id == id && d.disable_volume);
            if !locked {
                self.connect.set_volume(&id, volume);
            }
        } else {
            self.player.set_volume(volume);
        }
    }
    pub fn toggle_shuffle_active(&mut self) {
        let on = !self.audio.shuffle;
        if let Some(id) = self.remote_target().map(str::to_owned) {
            self.connect.set_shuffle(&id, on);
        } else if on && css::spotify() && self.mixes(&self.audio.context_uri) {
            self.mixer.confirm = Some(mixer::MixAction::Shuffle);
        } else {
            self.player.set_shuffle(on);
        }
    }
    pub fn set_repeat_active(&mut self, mode: RepeatMode) {
        if let Some(id) = self.remote_target().map(str::to_owned) {
            self.connect
                .set_repeat(&id, mode == RepeatMode::Track, mode == RepeatMode::Context);
        } else {
            self.player.set_repeat(mode);
        }
    }
    pub fn cycle_repeat_active(&mut self) {
        let mode = match self.audio.repeat {
            RepeatMode::Off => RepeatMode::Context,
            RepeatMode::Context => RepeatMode::Track,
            RepeatMode::Track => RepeatMode::Off,
        };
        self.set_repeat_active(mode);
    }
    /// Queues a song, at the front of the queue or at its end, and says so.
    pub fn queue_song(&mut self, ctx: &mut Context, t: &Track, next: bool) {
        if self.track_blocked(t) {
            ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
        } else {
            let said = self.queue_track_active(t, next);
            ctx.toast(Some(Icon::Queue), tr(said));
        }
    }
    /// Returns what to tell the listener. In a Jam of someone else the song goes to that queue.
    pub fn queue_track_active(&mut self, track: &Track, next: bool) -> &'static str {
        if let Some(jam) = self.jam_guest() {
            if !jam::shareable(&track.uri) {
                return if connect::PHONE {
                    "Songs from your phone can’t be shared in a Jam"
                } else {
                    "Songs from your computer can’t be shared in a Jam"
                };
            }
            if !jam.may.queue {
                return "The host doesn’t let you add songs";
            }
            jam.ask(track.clone(), next);
            return "Sent to the Jam queue";
        }
        if let Some(id) = self.remote_target().map(str::to_owned) {
            self.connect.queue(&id, &track.uri, next);
        } else if next {
            self.player.play_next(track.clone());
        } else {
            self.player.add_to_queue(track.clone());
        }
        if next { "Playing next" } else { "Added to queue" }
    }
    pub fn connect_transfer(&mut self, ctx: &mut Context, from: &str, to: &str, paused: bool) {
        if !self.v.connect.connected {
            ctx.toast(Some(Icon::Warning), tr("Spotify Connect is offline."));
            return;
        }
        if from.is_empty() || to.is_empty() || from == to {
            return;
        }
        self.v.remote_ab.clear();
        self.v.connect_pending = Some((to.into(), ctx.time));
        self.connect.transfer(from, to, paused);
        ctx.request_repaint();
    }
    fn build_remote_state(
        &self,
        cluster: &connect::ClusterView,
        local: &PlayerState,
        now: u64,
    ) -> PlayerState {
        let remote = &cluster.player;
        let device = cluster.active();
        let cache = &self.v.remote_tracks;
        let track_for = |rt: &connect::RemoteTrackView, duration_ms: u64| {
            cache
                .get(&rt.uri)
                .cloned()
                .unwrap_or_else(|| remote_track_fallback(rt, duration_ms))
        };
        let duration = if remote.duration_ms > 0 {
            remote.duration_ms as u64
        } else {
            track_for(&remote.track, 0).duration_ms
        };
        let mut now_playing = if remote.track.uri.is_empty() {
            None
        } else {
            Some(track_for(&remote.track, duration))
        };
        if let Some(t) = now_playing.as_mut() {
            if t.duration_ms == 0 {
                t.duration_ms = duration;
            }
        }
        let upcoming: Vec<rustify_player::UpcomingItem> = remote
            .next
            .iter()
            .take(64)
            .enumerate()
            .map(|(i, rt)| {
                let track = track_for(rt, 0);
                let source = match rt.provider.as_str() {
                    "queue" => rustify_player::UpcomingSource::UserQueue(i),
                    "autoplay" => rustify_player::UpcomingSource::Autoplay(i),
                    _ => rustify_player::UpcomingSource::Context(i),
                };
                rustify_player::UpcomingItem { source, track }
            })
            .collect();
        let context_label = remote
            .context_metadata
            .get("context_description")
            .or_else(|| remote.context_metadata.get("context_title"))
            .or_else(|| remote.page_metadata.get("context_description"))
            .cloned()
            .or_else(|| {
                match self
                    .pages
                    .get(&Route::item(&remote.context_uri))
                    .map(AsRef::as_ref)
                {
                    Some(Page::List(p)) => Some(item_title(&p.uri, &p.title).to_owned()),
                    Some(Page::Album(a)) => Some(a.title.clone()),
                    Some(Page::Artist(a)) => Some(a.name.clone()),
                    Some(Page::Show(s, _)) => Some(s.show.name.clone()),
                    Some(Page::Track(t)) => Some(t.title.clone()),
                    _ => None,
                }
            })
            .or_else(|| {
                device.map(|d| {
                    if d.is_self {
                        connect::this_device().into()
                    } else {
                        tf("Playing on {device}", &[("device", &d.name)])
                    }
                })
            })
            .unwrap_or_else(|| tr("Connect").into());
        let mut volume = device.map(|d| d.volume()).unwrap_or(local.volume);
        if let Some(rv) = &self.v.connect_volume {
            if Some(rv.target.as_str()) == device.map(|d| d.id.as_str()) {
                volume = rv.value;
            }
        }
        let mut state = PlayerState::default();
        state.now_playing = now_playing;
        state.context_uri = remote.context_uri.clone();
        state.context_label = context_label;
        state.context_len = remote.index_track as usize + 1 + upcoming.len();
        state.context_revision = cluster.changed_timestamp_ms.max(0) as u64;
        state.context_index = remote.index_track as usize;
        state.shuffle = remote.shuffle;
        state.repeat = if remote.repeat_track {
            RepeatMode::Track
        } else if remote.repeat_context {
            RepeatMode::Context
        } else {
            RepeatMode::Off
        };
        state.auto_advance = local.auto_advance;
        state.audio_loading = remote.is_buffering;
        state.playing = remote.is_active_playing() && state.now_playing.is_some();
        state.paused = remote.is_paused;
        state.position_ms = remote.position_at(now);
        state.duration_ms = duration;
        state.ab_repeat_available = connect::AbKey::current(&self.v.connect, &cluster.active_device_id).is_some();
        if state.ab_repeat_available {
            state.ab_repeat = self.v.remote_ab.markers();
        }
        state.volume = volume.clamp(0., 1.);
        state.error_serial = local.error_serial;
        state.format_label.clear();
        state.upcoming = Arc::new(upcoming);
        state
    }
    fn sync_connect(&mut self, ctx: &mut Context) {
        if let Some(snapshot) = self.connect.changed() {
            let error_changed = snapshot.error_seq != self.v.connect.error_seq;
            let error = snapshot.error.clone();
            self.v.connect = snapshot;
            if error_changed {
                if let Some(message) = error {
                    ctx.toast(Some(Icon::Warning), connect_toast(&message));
                }
            }
        }
        let mut send_volume = None;
        if let Some(rv) = self.v.connect_volume.as_mut() {
            if ctx.time - rv.changed_at > 1.2 {
                self.v.connect_volume = None;
            } else if ctx.time - rv.sent_at >= 0.06 {
                rv.sent_at = ctx.time;
                send_volume = Some((rv.target.clone(), rv.value));
            }
        }
        if let Some((target, value)) = send_volume {
            let locked = self
                .v
                .connect
                .cluster
                .as_ref()
                .and_then(|c| c.device(&target))
                .is_some_and(|d| d.disable_volume);
            if !locked {
                self.connect.set_volume(&target, value);
            } else {
                self.v.connect_volume = None;
            }
        }
        if let Some((target, at)) = self.v.connect_pending.clone() {
            let active = self
                .v
                .connect
                .cluster
                .as_ref()
                .map(|c| c.active_device_id.as_str())
                .unwrap_or_default();
            if active == target || ctx.time - at > 8. {
                self.v.connect_pending = None;
            }
        }
        if self.v.connect.enabled && self.v.connect.connected {
            if let Some(cluster) = self.v.connect.cluster.clone() {
                if cluster.active_is_remote(&self.extra.connect_id) {
                    let current = cluster.player.track.uri.as_str();
                    if current.starts_with("spotify:track:")
                        && cluster.player.duration_ms <= 10 * 60 * 1000
                        && self.v.connect_prefetched != current
                    {
                        self.v.connect_prefetched = current.to_string();
                        self.player.prefetch(current);
                    }
                    let uris: Vec<String> = std::iter::once(&cluster.player.track)
                        .chain(cluster.player.next.iter())
                        .take(24)
                        .map(|rt| rt.uri.clone())
                        .filter(|u| {
                            (u.starts_with("spotify:track:") || u.starts_with("spotify:episode:"))
                                && !self.v.remote_tracks.contains_key(u)
                                && !self.v.connect_fetching.contains(u)
                                && !self.v.connect_skipped.contains(u)
                        })
                        .collect();
                    if !uris.is_empty() && ctx.time - self.v.connect_fetch_at >= 0.8 {
                        self.v.connect_fetch_at = ctx.time;
                        for uri in &uris {
                            self.v.connect_fetching.insert(uri.clone());
                        }
                        self.jobs.connect_tracks(uris);
                    }
                }
            }
        }
    }
    pub fn sleep_poll(&mut self, ctx: Option<&mut Context>) {
        let Some(timer) = self.v.sleep.take() else {
            return;
        };
        let mut ended = false;
        match timer {
            SleepTimer::Minutes { until, minutes } => {
                if Instant::now() >= until {
                    if self.audio.is_playing() {
                        self.pause_active();
                    }
                    ended = true;
                } else {
                    self.v.sleep = Some(SleepTimer::Minutes { until, minutes });
                }
            }
            SleepTimer::EndOfTrack { uri } => {
                let now_uri = self.audio.now_playing.as_ref().map(|t| t.uri.clone());
                if now_uri.as_deref() == Some(uri.as_str()) {
                    if self.audio.is_playing()
                        && self.audio.duration_ms > 0
                        && self.audio.position_ms + 900 >= self.audio.duration_ms
                    {
                        self.pause_active();
                        ended = true;
                    } else {
                        self.v.sleep = Some(SleepTimer::EndOfTrack { uri });
                    }
                } else if let Some(new_uri) = now_uri {
                    self.v.sleep = Some(SleepTimer::EndOfTrack { uri: new_uri });
                } else {
                    ended = true;
                }
            }
        }
        if ended {
            if let Some(c) = ctx {
                c.toast(Some(Icon::Moon), tr("Sleep timer ended"));
                c.request_repaint();
            }
        }
    }
    pub fn check_saved(&mut self, u: &str) {
        if self.v.membership.contains_key(u) || self.pending.is_some() {
            return;
        }
        self.v.membership.insert(u.into(), self.saved(u));
        let j = self.jobs.clone();
        let rev = self.v.revision;
        let u = u.to_string();
        tokio::spawn(async move {
            if let Ok(data) = actions::are_in_library(&j.api, std::slice::from_ref(&u)).await {
                if let Some((_, saved)) = data.first() {
                    j.send(Event::Saved(u, rev, *saved))
                }
            }
        });
    }
    pub fn scan(&mut self) {
        if !self.v.scanning {
            self.v.scanning = true;
            let paths = self.prefs.local_folders.iter().chain(&self.prefs.local_files);
            self.jobs.scan(paths.cloned().collect())
        }
    }
    /// Copies the songs of these files and folders into Fourify.
    pub fn import(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.v.importing = true;
        self.jobs.import(paths)
    }
    /// A file or folder dropped on the window. All of one drop are imported together.
    pub fn dropped(&mut self, path: PathBuf) {
        self.v.dropped.push(path)
    }
    fn import_dropped(&mut self) {
        if !self.v.dropped.is_empty() {
            let paths = std::mem::take(&mut self.v.dropped);
            self.import(paths);
            self.go_local()
        }
    }
    fn imported(&mut self, ctx: &mut Context, done: Result<local_files::Imported, ()>) {
        self.v.importing = false;
        self.reload(Route::Files);
        let Ok(done) = done else {
            ctx.toast(Some(Icon::Warning), tr("Couldn’t add the songs"));
            return;
        };
        let new = done.songs.len() - done.known;
        let message = match (new, done.known, done.failed.len()) {
            (0, 0, 0) => tr("There were no songs to add").to_owned(),
            (0, 0, failed) => i18n::tn("Couldn’t copy {count} song", "Couldn’t copy {count} songs", failed as u64),
            (0, known, 0) => i18n::tn("This song is already in Fourify", "These songs are already in Fourify", known as u64),
            (new, _, 0) => i18n::tn("Added {count} song", "Added {count} songs", new as u64),
            (new, _, failed) => tf("Added {count}, couldn’t copy {failed}", &[("count", &new.to_string()), ("failed", &failed.to_string())]),
        };
        let icon = if done.failed.is_empty() { Icon::Check } else { Icon::Warning };
        ctx.toast(Some(icon), &message)
    }
    /// Takes imported songs out of Fourify: their copies, and where they were added to playlists.
    pub fn unimport(&mut self, uris: Vec<String>) {
        self.jobs.unimport(uris)
    }
    fn unimported(&mut self, ctx: &mut Context, uris: Vec<String>, done: Result<usize, ()>) {
        match done {
            Ok(0) => ctx.toast(Some(Icon::Info), tr("This song is in a folder added before. Remove the folder in Local files.")),
            Ok(n) => {
                self.reload(Route::Files);
                let lists: Vec<Route> = self.pages.iter().filter(|(_, p)| matches!(&***p, Page::List(l) if l.tracks.iter().any(|t| uris.contains(&t.uri)))).map(|(r, _)| r.clone()).collect();
                for r in lists {
                    self.reload(r)
                }
                ctx.toast(Some(Icon::Check), &i18n::tn("Removed {count} song from Fourify", "Removed {count} songs from Fourify", n as u64))
            }
            Err(()) => ctx.toast(Some(Icon::Warning), tr("Couldn’t remove the song")),
        }
    }
    /// Saves a change of the Discord settings. The first one counts at once, more of them in a row
    /// only when the listener has decided: Discord passes on five changes in 20 seconds.
    pub fn discord_changed(&mut self) {
        let now = Instant::now();
        let last = self.v.discord_changed.replace(now);
        let more = last.is_some_and(|at| now - at < DISCORD_SETTLES);
        self.v.discord_due = Some(if more { now + DISCORD_SETTLES } else { now });
        self.save();
    }
    fn apply_discord(&mut self) {
        self.v.own_presence = self.extra.own_presence();
        self.v.fill_presence = self.extra.fill_presence();
        // What no longer belongs on the card goes in `sync_discord`. The connection stays, as
        // Discord takes two of them a minute.
        if self.v.own_presence && self.presence.is_none() {
            self.presence = discord::spawn()
        }
        self.connect.set_private(self.extra.private_session());
    }
    pub fn sync_discord(&mut self) {
        if self.v.discord_due.is_some_and(|at| at <= Instant::now()) {
            self.v.discord_due = None;
            self.apply_discord();
        }
        let a = &self.audio;
        // With the Spotify card, Spotify shows its own songs and Fourify the rest: songs of
        // YouTube Music and files of this computer, which Connect does not pass on.
        let shown = a.now_playing.as_ref().filter(|_| {
            a.playing && !a.paused && (self.v.own_presence || self.v.fill_presence && !connect::reported(a))
        });
        // Discord can show an elapsed timer even for a timestamp-free Listening activity.
        let Some(t) = shown else {
            if let Some(p) = self.presence.as_ref().filter(|_| self.v.last_presence.take().is_some()) {
                p.clear()
            }
            return;
        };
        // Discord counts by the clock, on which a slowed song takes longer.
        let gone = a.takes(a.position_ms);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
            - gone as i64;
        let duration = a.takes(if a.duration_ms > 0 { a.duration_ms } else { t.duration_ms });
        if !presence_stale(self.v.last_presence.as_ref(), &t.uri, stamp, duration) {
            return;
        }
        if self.presence.is_none() && !cfg!(test) {
            self.presence = discord::spawn()
        }
        let Some(p) = &self.presence else { return };
        self.v.last_presence = Some((t.uri.clone(), stamp, duration));
        let button = if youtube::is_track(&t.uri) { tr("Play on YouTube Music") } else { tr("Play on Spotify") };
        p.set(discord::DiscordActivity::for_track(t, gone, duration).with_button(button));
    }
    pub fn sync_tray(&mut self) {
        let a = &self.audio;
        let tip = match a.now_playing.as_ref().filter(|_| a.playing || a.paused) {
            Some(t) => {
                let artists = t.artist_names.trim();
                if artists.is_empty() {
                    format!("Fourify — {}", t.title)
                } else {
                    format!("Fourify — {} — {}", t.title, artists)
                }
            }
            None => "Fourify".into(),
        };
        tray::status(&tip, a.is_playing());
    }
    pub fn start(&mut self, label: &str, uri: &str, ts: &[Track], idx: usize) {
        self.start_list(label, uri, ts, idx, true)
    }
    /// Plays `ts` from `idx` on, as the context `uri`. The popular songs of an artist go on with
    /// all their others when `whole` is true; the radio of an artist is no list of their songs.
    fn start_list(&mut self, label: &str, uri: &str, ts: &[Track], idx: usize, whole: bool) {
        if ts.is_empty() {
            return;
        }
        if self.jam_guest().is_some() {
            let tracks = ts[idx.min(ts.len() - 1)..].iter().take(jam::MAX_PLAY).cloned().collect();
            if self.jam_steer(jam::Steer::Play { label: label.into(), uri: uri.into(), tracks }) {
                return;
            }
        }
        let tracks: Vec<Track> = if self.extra.blocked_artists.is_empty() {
            ts.to_vec()
        } else {
            ts.iter()
                .filter(|t| !self.track_blocked(t))
                .cloned()
                .collect()
        };
        self.dj.cancel();
        self.v.radio_seq = self.v.radio_seq.wrapping_add(1);
        self.v.remote_ab.clear();
        self.v.started = true;
        self.v.pending_play = None;
        self.v.restore = None;
        if tracks.is_empty() {
            return;
        }
        // By place, not by song: a list may have the same one twice.
        let start = ts.iter().take(idx).filter(|t| !self.track_blocked(t)).count().min(tracks.len() - 1);
        self.player
            .play_context(label.into(), uri.into(), tracks, start);
        self.v.artist_wait = None;
        // An artist's popular songs go on with all their others.
        if whole && uri.starts_with("spotify:artist:") {
            let popular = ts.iter().map(|t| rustify_core::catalog::song_key(&t.title)).collect();
            match self.v.artist_songs.get(uri).cloned() {
                Some(all) => self.play_on_with(uri, &all, &popular),
                None => {
                    self.v.artist_wait = Some((self.v.radio_seq, popular));
                    self.jobs.artist_songs(uri.into(), self.v.radio_seq)
                }
            }
        }
    }
    /// Plays on after the popular songs of the artist `uri` with all their others.
    fn play_on_with(&self, uri: &str, all: &[Track], popular: &HashSet<String>) {
        let rest: Vec<Track> = all.iter().filter(|t| !popular.contains(&rustify_core::catalog::song_key(&t.title)) && !self.track_blocked(t)).cloned().collect();
        if !rest.is_empty() {
            self.player.send(PlayerCommand::ExtendContext { uri: uri.into(), tracks: rest })
        }
    }
    pub fn single(&mut self, t: &Track) {
        if self.track_blocked(t) {
            return;
        }
        if self.jam_guest().is_some() && self.jam_steer(jam::Steer::Play { label: String::new(), uri: String::new(), tracks: vec![t.clone()] }) {
            return;
        }
        self.dj.cancel();
        self.v.radio_seq = self.v.radio_seq.wrapping_add(1);
        self.v.remote_ab.clear();
        self.v.started = true;
        self.v.pending_play = None;
        self.v.restore = None;
        if youtube::is_track(&t.uri) {
            // The song goes on with its radio, so the queue is named after that.
            let label = tf("Radio: {title}", &[("title", &t.title)]);
            return self.player.play_context(label, String::new(), vec![t.clone()], 0);
        }
        self.player.play_track(t.clone())
    }
    pub fn choose_playlist_cover(&mut self, ctx: &mut Context, uri: &str) {
        if self.can_pick(ctx) {
            self.jobs.pick_cover(uri.into())
        }
    }

    /// Says what is missing when there is no file dialog.
    pub fn can_pick(&self, ctx: &mut Context) -> bool {
        let can = native::can_pick();
        if !can {
            ctx.toast(Some(Icon::Warning), tr("Install zenity or kdialog to choose files."))
        }
        can
    }

    pub fn set_playlist_cover(&mut self, ctx: &mut Context, uri: &str, source: Option<&str>) {
        if !uri.starts_with("spotify:") {
            return;
        }
        let covers = user_data::data_dir().join("covers");
        let remove_old = |old: String, covers: &std::path::Path| {
            use std::path::Component;
            let path = PathBuf::from(old);
            if path.starts_with(covers)
                && path.components().all(|c| !matches!(c, Component::ParentDir))
            {
                let _ = std::fs::remove_file(path);
            }
        };
        if let Some(source) = source {
            use std::hash::{Hash, Hasher};
            use std::io::Cursor;
            use std::time::{SystemTime, UNIX_EPOCH};
            let bytes = match std::fs::read(source) {
                Ok(bytes) if !bytes.is_empty() && bytes.len() <= 8 * 1024 * 1024 => bytes,
                _ => {
                    ctx.toast(Some(Icon::Warning), tr("Couldn't use this image"));
                    return;
                }
            };
            let valid = image::ImageReader::new(Cursor::new(&bytes))
                .with_guessed_format()
                .ok()
                .is_some_and(|mut reader| {
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(4096);
                    limits.max_image_height = Some(4096);
                    limits.max_alloc = Some(64 * 1024 * 1024);
                    reader.limits(limits);
                    reader.decode().is_ok()
                });
            if !valid {
                ctx.toast(Some(Icon::Warning), tr("Couldn't use this image"));
                return;
            }
            if std::fs::create_dir_all(&covers).is_err() {
                ctx.toast(Some(Icon::Warning), tr("Couldn't use this image"));
                return;
            }
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            uri.hash(&mut hasher);
            let path = covers.join(format!("{:016x}-{stamp}.img", hasher.finish()));
            if std::fs::write(&path, &bytes).is_err() {
                ctx.toast(Some(Icon::Warning), tr("Couldn't use this image"));
                return;
            }
            if let Some(old) = self.extra
                .playlist_covers
                .insert(uri.to_owned(), path.to_string_lossy().into_owned())
            {
                remove_old(old, &covers);
            }
        } else if let Some(old) = self.extra.playlist_covers.remove(uri) {
            remove_old(old, &covers);
        }
        let had_library = self.pages.contains_key(&Route::library());
        self.v.found = Default::default();
        self.pages.clear();
        self.loading.clear();
        self.errors.clear();
        if had_library {
            self.reload(Route::library());
        }
        let current = self.route.clone();
        if !current.is_local() {
            self.ensure(&current);
        }
        self.save();
        ctx.request_repaint();
    }

    pub fn play_route(&mut self, ctx: &mut Context, r: Route) {
        // A pressed play button picks from DJ; opening the card only opens the menu.
        if rustify_core::dj::is_uri(r.uri()) {
            if self.dj_access == Some(true) {
                self.open_dj();
                self.dj_pick(ctx);
            } else {
                self.open_dj_checked(ctx);
            }
            return;
        }
        self.dj.cancel();
        if self.audio.is_context_active(r.uri()) && self.audio.error.is_none() {
            self.toggle();
            return;
        }
        self.v.restore = None;
        self.v.pending_play = Some(r.clone());
        if self.errors.contains_key(&r) {
            self.reload(r.clone())
        } else {
            self.ensure(&r)
        }
        self.resolve(ctx)
    }
    pub fn toggle(&mut self) {
        if self.audio.now_playing.is_some() && self.jam_steer(jam::Steer::Pause(self.audio.is_playing())) {
            return;
        }
        if let Some(id) = self.remote_target().map(str::to_owned) {
            let pause = self.audio.is_playing();
            self.connect.set_paused(&id, pause);
            return;
        }
        if self.audio.now_playing.is_some() {
            self.player.toggle_pause()
        } else if let Some(p) = self.pages.get(&Route::item(LIKED)).cloned() {
            if let Page::List(l) = p.as_ref() {
                let ts = self.playlist_tracks_ordered(l);
                self.start(&l.title, &l.uri, &ts, 0)
            } else if let Some((l, u, ts)) = p.playback() {
                self.start(l, u, ts, 0)
            }
        }
    }
    fn resolve(&mut self, ctx: &mut Context) {
        if self.v.restore.is_some() && self.player.snapshot().now_playing.is_some() {
            self.v.restore = None;
        }
        let restore = self.v.restore.is_some() && !self.v.started;
        let Some(r) = self
            .v
            .pending_play
            .clone()
            .or_else(|| self.v.restore.clone())
        else {
            return;
        };
        if self.loading.contains_key(&r) {
            return;
        }
        self.v.pending_play = None;
        self.v.restore = None;
        let p = self.pages.get(&r).cloned();
        let data = match p.as_deref() {
            Some(Page::List(l)) => Some((
                l.title.clone(),
                l.uri.clone(),
                self.playlist_tracks_ordered(l),
            )),
            Some(Page::Episode(e)) => {
                let t = e.as_track();
                Some((t.title.clone(), t.uri.clone(), vec![t]))
            }
            Some(other) => other
                .playback()
                .map(|(l, u, ts)| (l.to_string(), u.to_string(), ts.to_vec())),
            None => None,
        };
        if restore {
            if let Some((_, _, ts)) = data.as_ref() {
                if let Some(idx) = ts.iter().position(|t| t.uri == self.prefs.last_track_uri) {
                    let position_ms = self.prefs.last_position_ms.min(ts[idx].duration_ms);
                    let (label, uri, ts) = data.expect("checked above");
                    self.player.send(PlayerCommand::Restore {
                        label,
                        uri,
                        tracks: ts,
                        index: idx,
                        position_ms,
                        volume: self.prefs.volume,
                    });
                    return;
                }
            }
            if let Some(other) = Route::link(&self.prefs.last_track_uri).filter(|k| *k != r) {
                self.ensure(&other);
                self.v.restore = Some(other)
            }
        } else if let Some((l, u, ts)) = data.filter(|x| !x.2.is_empty()) {
            self.start(&l, &u, &ts, 0)
        } else {
            ctx.toast(
                Some(Icon::Info),
                self.errors
                    .get(&r)
                    .copied()
                    .unwrap_or(tr("No audio available for this item")),
            )
        }
    }
    pub fn tick(&mut self, ctx: &mut Context) {
        self.note_open();
        self.themes_tick(ctx);
        if self.v.loading_since.is_none() && self.loading.contains_key(&self.route) {
            self.v.loading_since = Some(ctx.time);
        }
        self.sync_connect(ctx);
        let local = self.player.snapshot();
        self.local = local.clone();
        self.mix_tick();
        let remote_id = self.active_remote_id(local.as_ref());
        if remote_id.is_some() && self.v.connect_remote.is_empty() && local.ab_repeat != rustify_player::AbRepeat::Off {
            self.player.send(PlayerCommand::SetAbRepeat {
                generation: local.playback_generation,
                action: rustify_player::AbRepeatAction::Clear,
            });
        }
        self.v.connect_remote = remote_id.unwrap_or_default();
        // Poll at most one guarded remote seek; never dispatch during transfer.
        let ab_device = if self.v.connect_pending.is_none() && !self.v.connect_remote.is_empty() {
            Some(self.v.connect_remote.as_str())
        } else { None };
        if let Some((key, ms)) = self.v.remote_ab.tick(&self.v.connect, ab_device, now_ms(), Instant::now()) {
            let receipt = self.connect.seek_ab(key, ms);
            self.v.remote_ab.requested(receipt, Instant::now(), ms);
        }
        let display = if !self.v.connect_remote.is_empty() {
            if let Some(cluster) = self.v.connect.cluster.as_ref() {
                Arc::new(self.build_remote_state(cluster, local.as_ref(), now_ms()))
            } else {
                local.clone()
            }
        } else {
            local.clone()
        };
        self.track_transition(ctx, &display);
        self.audio = display;
        self.quiz_tick(ctx);
        self.touch_library();
        self.freshen_library(ctx);
        // The page of last.fm where the listener allows Fourify.
        if let Some(page) = crate::lastfm::take_page() {
            ctx.host_commands.push(rust_glass::context::HostCommand::OpenUrl(page))
        }
        self.feed_release_watch();
        self.remember_played();
        self.dj_tick(ctx);
        self.sleep_poll(Some(ctx));
        // At most this, and less on a GPU that cannot keep up with it: as far as plain glass.
        ctx.quality = if self.extra.eco {
            Quality::AutoLow
        } else {
            Quality::AutoReduced
        };
        ctx.theme.reduce_motion = self.extra.reduce;
        self.import_dropped();
        for _ in 0..10 {
            let Ok(evt) = self.rx.try_recv() else { break };
            match evt {
                Event::Outputs(list) => self.v.outputs = Some(list),
                Event::Account(plan, market) => {
                    self.v.plan = plan;
                    self.v.market = market;
                    if self.dj_access != Some(true) && !cfg!(test) {
                        self.jobs.dj_access()
                    }
                }
                Event::Checked(report) => self.checked(report),
                Event::DjAccess(value) => {
                    if let Some(allowed) = value {
                        self.set_dj_access(allowed);
                    }
                }
                Event::Saved(u, rev, value) => {
                    if rev == self.v.revision {
                        self.v.membership.insert(u, value);
                    }
                }
                Event::SearchMore(r, group, offset, result) => {
                    let key = (r, group);
                    self.v.search_loading.remove(&key);
                    match result {
                        Ok(more) => {
                            // Skip a reply for a page that was loaded again since.
                            if let Some(page) = self.pages.get_mut(&key.0).filter(|p| {
                                matches!(p.as_ref(), Page::Search(s)
                                    if s.next.get(&group) == Some(&offset))
                            }) {
                                let page = Arc::make_mut(page);
                                if let Page::Search(s) = page {
                                    s.extend(group, more);
                                    if group == SearchGroup::Playlists && !self.extra.playlist_covers.is_empty() {
                                        apply_playlist_covers(page, &self.extra.playlist_covers);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            self.v.search_errors.insert(key, e);
                        }
                    }
                    ctx.request_repaint();
                }
                Event::Page(r, id, result) => {
                    if self.loading.get(&r) != Some(&id) {
                        continue;
                    }
                    self.loading.remove(&r);
                    if r == Route::library() {
                        self.v.library_read = Some(std::time::Instant::now())
                    }
                    match result {
                        Ok(p) => {
                            if r == self.route && self.pages.contains_key(&r) && matches!(r, Route::Home(_)) {
                                self.v.loading_since = None;
                                continue;
                            }
                            if matches!(
                                p.as_ref(),
                                Page::Artist(_)
                                    | Page::Album(_)
                                    | Page::Show(..)
                                    | Page::Episode(_)
                            ) {
                                self.check_saved(r.uri())
                            }
                            if let Page::List(l) = p.as_ref() {
                                if l.owner != "You" && l.uri != LIKED && !weekly::is_week(&l.uri) {
                                    self.check_saved(&l.uri)
                                }
                            }
                            if let Page::Profile(user) = p.as_ref() {
                                self.art.preload_avatar(ctx, &self.jobs, &user.avatar, self.extra.artwork);
                                if self.jobs.user != user.username && !user.username.is_empty() {
                                    self.jobs.user = user.username.clone();
                                    self.reload(Route::library())
                                }
                            }
                            if r.uri() == LIKED {
                                if let Page::List(l) = p.as_ref() {
                                    self.likes = l.tracks.iter().map(|t| t.uri.clone()).collect()
                                }
                            }
                            if self.pages.len() > 48 {
                                self.pages.retain(|k, _| {
                                    *k == self.route
                                        || *k == Route::Profile
                                        || matches!(k, Route::Home(_) | Route::Library(_))
                                        || k.uri() == LIKED
                                        || (matches!(k, Route::Search(_))
                                            && (self.v.past.contains(k)
                                                || self.v.forward.contains(k)))
                                        || Some(k) == self.v.restore.as_ref()
                                        || Some(k) == self.v.pending_play.as_ref()
                                });
                            }
                            if self.v.edit_when_ready.as_deref() == Some(r.uri()) && self.route == r
                            {
                                if let Page::List(l) = p.as_ref() {
                                    if l.owner == "You" {
                                        self.popup(
                                            ctx,
                                            menus::Menu::Edit {
                                                uri: l.uri.clone(),
                                                name: l.title.clone(),
                                                desc: l.description.clone(),
                                                folder: false,
                                            },
                                        );
                                    }
                                }
                                self.v.edit_when_ready = None;
                            }
                            if r == self.route {
                                if !self.pages.contains_key(&r) {
                                    let out = self.v.loading_since.map_or(0., |t| {
                                        let v = ((ctx.time - t) / SPINNER_FADE).clamp(0., 1.) as f32;
                                        1. - (1. - v).powi(3)
                                    });
                                    self.v.entered = ctx.time;
                                    self.v.page_in_at = ctx.time;
                                    self.v.loading_done = Some(ctx.time);
                                    self.v.loading_out_from = out;
                                }
                                self.v.loading_since = None;
                            }
                            let mut p = p;
                            if !self.extra.playlist_covers.is_empty() {
                                apply_playlist_covers(Arc::make_mut(&mut p), &self.extra.playlist_covers);
                            }
                            let facets = if let Page::Home(h) = p.as_ref() {
                                h.chips
                                    .iter()
                                    .filter(|c| !c.id.is_empty())
                                    .map(|c| Route::Home(c.id.clone()))
                                    .collect::<Vec<_>>()
                            } else {
                                Vec::new()
                            };
                            // A search shows folders too, so any of them can change it.
                            let (library, any) = (r == Route::library(), matches!(r, Route::Library(_)));
                            self.pages.insert(r, p);
                            if any {
                                self.v.found = Default::default()
                            }
                            if library {
                                self.mark_played()
                            }
                            for facet in facets {
                                if facet != self.route
                                    && !self.pages.contains_key(&facet)
                                    && !self.loading.contains_key(&facet)
                                    && !self.errors.contains_key(&facet)
                                {
                                    self.reload(facet);
                                }
                            }
                        }
                        Err(e) => {
                            if self.v.edit_when_ready.as_deref() == Some(r.uri()) {
                                self.v.edit_when_ready = None;
                            }
                            if self.pages.contains_key(&r) {
                                ctx.toast(
                                    Some(Icon::Warning),
                                    tr("Couldn’t refresh. Showing the previous result."),
                                )
                            }
                            if r == self.route {
                                let out = self.v.loading_since.map_or(0., |t| {
                                    let v = ((ctx.time - t) / SPINNER_FADE).clamp(0., 1.) as f32;
                                    1. - (1. - v).powi(3)
                                });
                                self.v.loading_since = None;
                                self.v.loading_done = Some(ctx.time);
                                self.v.loading_out_from = out;
                            }
                            if !self.pages.contains_key(&r) {
                                self.errors.insert(r, e);
                            }
                        }
                    }
                }
                Event::Art(u, img, cached) => self.art.insert_with(ctx, u, img, cached),
                Event::History(searches) => {
                    if let Some(s) = searches {
                        self.v.history_searches = s;
                    }
                    self.v.history_loading = false;
                    self.v.history_at = ctx.time;
                }
                Event::Changed(result) => self.finish_change(ctx, result),
                Event::PickedSongs(paths) => self.import(paths.into_iter().map(PathBuf::from).collect()),
                Event::Imported(done) => self.imported(ctx, done),
                Event::Unimported(uris, done) => self.unimported(ctx, uris, done),
                Event::Extras(list, done) => self.extras_changed(ctx, list, done),
                Event::Translated(uri, done) => self.translated(ctx, uri, done),
                Event::Releases(news) => self.new_releases(ctx, news),
                Event::Forgotten(gone) => {
                    for list in [&mut self.prefs.local_folders, &mut self.prefs.local_files] {
                        list.retain(|p| !gone.contains(p))
                    }
                    self.save_now();
                    self.jobs.send(Event::Scanned(!self.v.unsaved))
                }
                Event::Scanned(ok) => {
                    self.v.scanning = false;
                    if std::mem::take(&mut self.v.rescan) {
                        self.scan()
                    } else if ok {
                        self.reload(Route::Files);
                        ctx.toast(Some(Icon::Check), tr("Local files updated"))
                    } else {
                        // The folders that could be read are up to date all the same.
                        self.reload(Route::Files);
                        ctx.toast(
                            Some(Icon::Warning),
                            tr("Scan failed. Check your music folders."),
                        )
                    }
                }
                Event::Cache(b) => {
                    self.v.cache_bytes = b;
                    if b.is_none() {
                        ctx.toast(Some(Icon::Warning), tr("Couldn’t access the audio cache"))
                    }
                }
                Event::ArtistYear(uri, year) => {
                    self.v.artist_years.insert(uri, year);
                }
                Event::Radio(label, context, request, result) => {
                    if request != self.v.radio_seq {
                        continue;
                    }
                    match result {
                    Ok(tracks) => {
                        let tracks: Vec<Track> = tracks
                            .into_iter()
                            .filter(|t| !self.track_blocked(t))
                            .collect();
                        if tracks.is_empty() {
                            ctx.toast(
                                Some(Icon::Warning),
                                tr("No playable tracks for this radio."),
                            );
                        } else {
                            self.start_list(&label, &context, &tracks, 0, false);
                        }
                    }
                    Err(msg) => ctx.toast(Some(Icon::Warning), msg),
                    }
                }
                Event::LibraryFolder(folder, request, result) => {
                    if let Some(menus::Submenu::Pick(pick)) = self.v.submenu.as_mut() {
                        if pick.request == request
                            && pick.folder.as_ref().is_some_and(|f| f.uri == folder)
                        {
                            pick.loading = false;
                            match result {
                                Ok(items) => {
                                    pick.error = None;
                                    pick.items = Some(items);
                                }
                                Err(msg) => {
                                    pick.error = Some(msg);
                                    pick.items = None;
                                    ctx.toast(Some(Icon::Warning), msg);
                                }
                            }
                        }
                    }
                }
                Event::Credits(uri, result) => {
                    if self.v.side_credits.0 == uri {
                        self.v.side_credits.1 = result.as_ref().ok().cloned();
                        ctx.request_repaint()
                    }
                    if let Some(m) = self.v.credits.as_mut().filter(|m| m.track.uri == uri) {
                        match result {
                            Ok(data) => m.data = Some(data),
                            Err(_) => m.error = true,
                        }
                        ctx.request_repaint();
                    }
                }
                Event::ConnectTracks(requested, tracks) => {
                    self.v.connect_fetching.clear();
                    for track in tracks {
                        self.v.remote_tracks.insert(track.uri.clone(), track);
                    }
                    for uri in requested {
                        if !self.v.remote_tracks.contains_key(&uri) {
                            self.v.connect_skipped.insert(uri);
                        }
                    }
                    if self.v.remote_tracks.len() > 400 {
                        self.v.remote_tracks.clear();
                    }
                }
                Event::DownloadProgress(uri, title, done, total) => {
                    self.download_progress(ctx, &uri, &title, done, total);
                }
                Event::DownloadDone(uri, outcome) => {
                    self.download_done(ctx, &uri, outcome);
                }
                Event::ExportProgress(id, title, done, total) => {
                    self.export_progress(ctx, id, &title, done, total);
                }
                Event::ExportDone(id, outcome) => {
                    self.export_done(ctx, id, outcome);
                }
                Event::PickedCover(playlist, path) => {
                    if path.is_some() {
                        self.set_playlist_cover(ctx, &playlist, path.as_deref())
                    }
                }
                Event::PickedDownloadFolder(path) => {
                    self.picked_download_folder(ctx, path);
                }
                Event::ShortLink(link, to) => {
                    // Another link may have been put in since, or the search left.
                    if self.v.short_link.as_ref() == Some(&link) {
                        self.v.short_link = None;
                        if to.as_deref().is_some_and(|to| self.open_invitation(ctx, to)) {
                            ctx.request_repaint();
                            continue;
                        }
                        match to.as_deref().and_then(Route::outside) {
                            Some(r) => {
                                self.dj_close();
                                self.go(r)
                            }
                            None => ctx.toast(Some(Icon::Warning), tr("Fourify can’t open this link")),
                        }
                        ctx.request_repaint();
                    }
                }
                Event::BlendInvite(id, result) => {
                    use crate::menus::Menu;
                    if self.invite_shown(&id) {
                        let joined = result
                            .as_ref()
                            .ok()
                            .filter(|i| i.stage == rustify_core::blend::Stage::Joined)
                            .and_then(|i| i.playlist.clone());
                        if let Some(uri) = joined {
                            // Someone already in it is taken to the Blend, as on Spotify's own pages.
                            self.v.menu = None;
                            ctx.set_focus(None);
                            self.go(Route::item(&uri));
                        } else if let Some(Menu::Invite { invitation, error, .. }) = self.v.menu.as_mut() {
                            match result {
                                Ok(i) => *invitation = Some(i),
                                Err(()) => *error = true,
                            }
                        }
                        ctx.request_repaint();
                    }
                }
                Event::BlendJoined(id, result) => {
                    use crate::menus::Menu;
                    let shown = self.invite_shown(&id);
                    match result {
                        Ok(uri) => {
                            self.v.membership.insert(uri.clone(), true);
                            let lists: Vec<Route> = self.pages.keys().filter(|r| matches!(r, Route::Library(_))).cloned().collect();
                            for r in lists {
                                self.reload(r)
                            }
                            self.v.library_read = Some(Instant::now());
                            if shown {
                                self.v.menu = None;
                                ctx.set_focus(None);
                                self.dj_close();
                                self.go(Route::item(&uri));
                            }
                            ctx.toast(Some(Icon::Check), tr("You joined the Blend"));
                        }
                        Err(()) if shown => {
                            if let Some(Menu::Invite { joining, error, .. }) = self.v.menu.as_mut() {
                                *joining = false;
                                *error = true;
                            }
                        }
                        Err(()) => ctx.toast(Some(Icon::Warning), tr("Couldn’t join this Blend. Try again.")),
                    }
                    ctx.request_repaint();
                }
                Event::BlendMade(result) => {
                    match result {
                        Ok(link) => {
                            ctx.copy_text(link);
                            ctx.toast(Some(Icon::Copy), tr("Blend invite link copied. Send it to a friend."))
                        }
                        Err(()) => ctx.toast(Some(Icon::Warning), tr("Couldn’t make a Blend invite. Try again.")),
                    }
                    ctx.request_repaint();
                }
                Event::Grant(ask, grant) if ask == stats::GRANT.load(std::sync::atomic::Ordering::Relaxed) => {
                    match &grant {
                        // Spotify's page opens by itself, the way a sign-in opens it with a press.
                        stats::Grant::Waiting { url, .. } if url.starts_with("https://") => {
                            ctx.host_commands.push(rust_glass::context::HostCommand::OpenUrl(url.clone()))
                        }
                        stats::Grant::Done => ctx.toast(Some(Icon::Check), tr("Fourify now counts what your other devices play.")),
                        _ => {}
                    }
                    if matches!(grant, stats::Grant::Done | stats::Grant::Failed(_)) {
                        self.v.stats.asking = None
                    }
                    self.v.stats.grant = if grant == stats::Grant::Done { stats::Grant::Idle } else { grant };
                    ctx.request_repaint();
                }
                Event::Grant(..) => {}
                Event::ArtistSongs(uri, request, songs) => {
                    let all = Arc::new(songs);
                    if !all.is_empty() {
                        if self.v.artist_songs.len() >= 20 {
                            self.v.artist_songs.clear()
                        }
                        self.v.artist_songs.insert(uri.clone(), all.clone());
                    }
                    // Only for the play that asked, if nothing else was played since.
                    if self.v.artist_wait.as_ref().is_some_and(|(seq, _)| *seq == request && request == self.v.radio_seq) {
                        if let Some((_, popular)) = self.v.artist_wait.take() {
                            self.play_on_with(&uri, &all, &popular)
                        }
                    }
                }
                Event::ProfileSaved(username, name, result) => {
                    match result {
                        Ok(()) => {
                            for page in self.pages.values_mut() {
                                match Arc::make_mut(page) {
                                    Page::User(u)
                                        if u.is_current_user || u.username == username =>
                                    {
                                        u.display_name = name.clone()
                                    }
                                    Page::Profile(p)
                                        if p.username == username || p.username.is_empty() =>
                                    {
                                        p.display_name = name.clone()
                                    }
                                    _ => {}
                                }
                            }
                            self.v.menu = None;
                            self.v.menu_exit = None;
                            ctx.set_focus(None);
                            ctx.toast(Some(Icon::Check), tr("Profile updated"));
                            ctx.request_repaint();
                        }
                        Err(()) => {
                            if let Some(crate::menus::Menu::ProfileEdit { saving, error, .. }) =
                                self.v.menu.as_mut()
                            {
                                *saving = false;
                                *error = true;
                            }
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
        self.art.trim(ctx);
        self.resolve(ctx);
        if self.local.error_serial != self.v.error_serial {
            self.v.error_serial = self.local.error_serial;
            ctx.toast(
                Some(Icon::Warning),
                trouble::told(self.local.error.as_deref().unwrap_or_default()),
            );
        }
        if self.local.finished_serial != self.v.finished {
            self.v.finished = self.local.finished_serial;
            self.v.seek = None
        }
        self.sync_discord();
        if let Some(at) = self.v.discord_due {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
        self.sync_tray();
        if ctx.time > 0.5 {
            self.v.snapshot_ready = true
        }
        if ctx.time - self.v.saved_at > 6. && self.local.is_playing() {
            self.save();
            self.v.saved_at = ctx.time
        }
        let busy = self.dj.busy()
            || !self.loading.is_empty()
            || !self.v.search_loading.is_empty()
            || self.pending.is_some()
            || !self.art.idle()
            || self.v.pending_play.is_some()
            || self.v.history_loading
            || self.audio.audio_loading;
        let delay = if !ctx.input.keys.is_empty() || ctx.input.released {
            20
        } else if busy {
            35
        } else if self.audio.is_playing() {
            125
        } else {
            420
        };
        ctx.request_repaint_after(Duration::from_millis(delay))
    }
    /// Runs what was pressed in other windows, and takes or frees the keys when the setting changed.
    pub fn pump_hotkeys(&mut self, ctx: &mut Context) {
        if !self.extra.hotkeys {
            self.hotkeys = None;
            self.v.hotkeys_tried = false
        } else if !self.v.hotkeys_tried {
            self.v.hotkeys_tried = true;
            self.hotkeys = hotkeys::Hotkeys::start(ctx.waker())
        }
        while let Some(hotkey) = self.hotkeys.as_ref().and_then(|h| h.next()) {
            use hotkeys::Hotkey::*;
            match hotkey {
                Toggle => self.toggle(),
                Next => self.skip(1),
                Previous => self.skip(-1),
                Louder => self.set_volume_active((self.audio.volume + 0.05).min(1.)),
                Quieter => self.set_volume_active((self.audio.volume - 0.05).max(0.)),
            }
        }
    }
    pub fn windows(&mut self, win: Option<&Window>) {
        let Some(w) = win else { return };
        // On a phone it is the notification that keeps the song playing, so it stays on there.
        if self.extra.no_keys && !cfg!(target_os = "android") {
            self.media = None;
            self.v.media_tried = false
        } else if !self.v.media_tried {
            self.v.media_tried = true;
            self.media = media::Media::start(w, &self.player, self.connect.remote())
        }
        if let Some(m) = &mut self.media {
            // The notification of a phone is for the sound of the phone itself. With the song of
            // another device in it, the phone took the sound away from its other apps, and started
            // to play by itself after a call.
            let shown = if cfg!(target_os = "android") { &self.local } else { &self.audio };
            self.v.media_error = m.sync(shown).is_err()
        }
        if self.v.fullscreen != w.fullscreen().is_some() {
            chrome::native_frame(w, !self.v.fullscreen);
            w.set_fullscreen(self.v.fullscreen.then_some(Fullscreen::Borderless(None)))
        }
    }
}

/// Whether Discord has to hear of the song again: another song, another start (a seek), or another
/// length. A length learnt later, as of a song from the shelves of YouTube Music, or shortened by a
/// mix, gives the card its bar or its right end.
fn presence_stale(last: Option<&(String, i64, u64)>, uri: &str, stamp: i64, duration: u64) -> bool {
    !last.is_some_and(|(u, s, d)| u == uri && (s - stamp).abs() < 1100 && *d == duration)
}

/// How long the library may go unread while the window is in use.
const LIBRARY_FRESH: Duration = Duration::from_secs(10 * 60);
/// Back in the window, the library is read again once it is older than this.
const LIBRARY_BACK: Duration = Duration::from_secs(60);

/// Whether the library is old enough to be read again: ten minutes on, or a minute on when the
/// window has just got the keyboard back, as from the phone where a Blend was made.
fn library_stale(age: Duration, back: bool) -> bool {
    age >= LIBRARY_FRESH || back && age >= LIBRARY_BACK
}

#[cfg(test)]
mod tests {
    use super::{Extras, Left, Pane, Route, Skin};
    use super::{iso, library_stale, merge_search_history, presence_stale, restore_for_account, same_folder, seek_target, RecentItem};
    use std::time::Duration;

    #[test]
    fn the_app_opens_the_way_it_was_left() {
        let list = Route::item("spotify:playlist:road");
        assert_eq!(Left::page_of(&Route::Settings, &[list.clone()]), Some(&Route::Settings));
        let past = [Route::home(), list.clone(), Route::Cards("all".into())];
        assert_eq!(Left::page_of(&Route::Quiz, &past), Some(&list), "a game and the cards of a shelf are gone with the app");
        assert_eq!(Left::page_of(&Route::Quiz, &[]), None);

        for page in [Route::home(), Route::Search("rain".into()), Route::library(), list, Route::Recents(50), Route::Files, Route::Theme("nord".into()), Route::Stats, Route::User("spotify:user:me".into())] {
            let left = Left { page: Some(page), pane: Pane::Lyrics, queue_tab: 1, library: true };
            let all = Extras { left: left.clone(), skin: Some(Skin::Spotify), zoom: 2, ..Default::default() };
            let json = serde_json::to_string(&all).unwrap();
            assert_eq!(serde_json::from_str::<Extras>(&json).unwrap().left, left);
            // A version that knows more may have written it. The other settings stay.
            let later = json.replace("\"pane\":\"Lyrics\"", "\"pane\":\"Hologram\"").replace("\"skin\":\"Spotify\"", "\"skin\":\"Paper\"");
            let read: Extras = serde_json::from_str(&later).unwrap();
            assert_eq!((read.left, read.skin, read.zoom), (Left::default(), None, 2));
        }
        assert_eq!(serde_json::from_str::<Extras>("{}").unwrap().left, Left::default());
    }

    #[test]
    fn a_library_is_read_again_after_ten_minutes_or_back_in_the_window_after_one() {
        let min = |m: u64| Duration::from_secs(m * 60);
        assert!(!library_stale(min(0), false));
        assert!(!library_stale(min(9), false), "still fresh");
        assert!(library_stale(min(10), false), "ten minutes on");
        assert!(!library_stale(Duration::from_secs(30), true), "just read, back in the window");
        assert!(library_stale(min(1), true), "back in the window a minute on");
    }

    #[test]
    fn discord_hears_of_a_length_learnt_later() {
        let last = ("ytm:5cLimFRY88U".to_string(), 1_000_000, 0);
        assert!(presence_stale(None, "ytm:5cLimFRY88U", 1_000_000, 0));
        assert!(!presence_stale(Some(&last), "ytm:5cLimFRY88U", 1_000_900, 0), "the clock of a playing song");
        assert!(presence_stale(Some(&last), "ytm:5cLimFRY88U", 1_000_000, 290_000), "the length came");
        assert!(presence_stale(Some(&last), "ytm:5cLimFRY88U", 1_005_000, 0), "a seek");
        assert!(presence_stale(Some(&last), "ytm:aaaaaaaaaaa", 1_000_000, 0), "another song");
    }

    #[test]
    fn folders_differ_by_case_only_where_the_system_says_so() {
        assert!(same_folder("/home/me/Music", "/home/me/Music"));
        assert_eq!(same_folder("/home/me/Music", "/home/me/music"), cfg!(any(windows, target_os = "macos")));
    }

    #[test]
    fn times_look_like_those_of_spotify() {
        for (ms, text) in [(0, "1970-01-01T00:00:00Z"), (946_684_799_000, "1999-12-31T23:59:59Z"), (1_709_164_800_000, "2024-02-29T00:00:00Z"), (1_797_966_000_000, "2026-12-22T19:00:00Z"), (4_107_542_400_000, "2100-03-01T00:00:00Z")] {
            assert_eq!(iso(ms), text);
        }
    }
    #[test]
    fn seeking_stays_inside_the_song() {
        assert_eq!(seek_target(74_000, 5000, 197_000), 79_000);
        assert_eq!(seek_target(3000, -5000, 197_000), 0);
        assert_eq!(seek_target(194_000, 5000, 197_000), 196_000);
        assert_eq!(seek_target(0, 5000, 400), 0);
    }

    fn recent(uri: &str) -> RecentItem {
        RecentItem {
            uri: uri.into(),
            title: uri.into(),
            ..Default::default()
        }
    }

    #[test]
    fn playback_snapshot_follows_the_same_account() {
        assert!(restore_for_account("listener", "listener"));
        assert!(restore_for_account("Listener", "listener"));
        assert!(restore_for_account("", "listener"));
        assert!(restore_for_account("listener", ""));
        assert!(!restore_for_account("first", "second"));
    }

    #[test]
    fn search_history_keeps_only_local_and_server_searches() {
        let local = vec![recent("spotify:track:clicked"), recent("spotify:album:x")];
        let server = vec![
            recent("spotify:track:clicked"),
            recent("spotify:artist:y"),
            recent("spotify:track:hidden"),
        ];
        let hidden = vec!["spotify:track:hidden".to_string()];
        let items = merge_search_history(&local, &server, &hidden);
        let uris: Vec<_> = items.iter().map(|item| item.uri.as_str()).collect();
        assert_eq!(
            uris,
            vec![
                "spotify:track:clicked",
                "spotify:album:x",
                "spotify:artist:y"
            ]
        );
    }
}
