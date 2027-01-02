//! Network and blocking work live outside the render loop. Each signed-in
//! session owns a separate channel, so a late reply cannot reach a new account.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum DownloadOutcome {
    Done(Box<OfflinePlaylist>),
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct ExportSummary {
    pub saved: usize,
    pub failed: usize,
    pub last: String,
}

pub enum ExportOutcome {
    Done(ExportSummary),
    Cancelled,
    Failed(String),
}

pub enum Event {
    Outputs(Vec<(String, String)>),
    Account(String, String),
    Saved(String, u64, bool),
    Page(Route, u64, Result<Arc<Page>, &'static str>),
    /// `Err(true)` if the server does not have the picture. The bool is true
    /// when the bytes came from a local/disk cache and should show without a fade.
    Art(String, Result<Cover, bool>, bool),
    SearchMore(Route, SearchGroup, u64, Result<SearchData, &'static str>),
    History(Option<Vec<RecentItem>>),
    Changed(Result<Option<String>, &'static str>),
    /// Songs chosen in the file dialog, to be imported.
    PickedSongs(Vec<String>),
    /// What an import did, or that the list of songs could not be saved.
    Imported(Result<local_files::Imported, ()>),
    /// These imported songs were taken out, so many of them.
    Unimported(Vec<String>, Result<usize, ()>),
    /// The songs added through Fourify to this playlist changed, and what to say of it.
    Extras(String, Result<&'static str, ()>),
    /// The lyrics of this song in the language of the app, or why they could not be translated.
    Translated(String, verse::Translated),
    /// New releases of artists one follows, with the name of the artist, that the system could not
    /// tell of.
    Releases(Vec<(String, releases::Release)>),
    Scanned(bool),
    /// The songs of these folders and files are off the list.
    Forgotten(Vec<String>),
    Cache(Option<u64>),
    ArtistYear(String, Option<u32>),
    DjAccess(Option<bool>),
    /// Which servers can be reached.
    Checked(rustify_core::reach::Report),
    Radio(String, String, u64, Result<Vec<Track>, &'static str>),
    LibraryFolder(String, u64, Result<Vec<LibraryItem>, &'static str>),
    Credits(String, Result<TrackCredits, &'static str>),
    ConnectTracks(Vec<String>, Vec<Track>),
    DownloadProgress(String, String, usize, usize),
    DownloadDone(String, DownloadOutcome),
    ExportProgress(u64, String, usize, usize),
    ExportDone(u64, ExportOutcome),
    ProfileSaved(String, String, Result<(), ()>),
    PickedDownloadFolder(Option<String>),
    PickedCover(String, Option<String>),
    /// Where a short link of Spotify (`spotify.link/…`) leads, on open.spotify.com.
    ShortLink(String, Option<String>),
    /// What Spotify says of the invitation to a Blend with this id.
    BlendInvite(String, Result<rustify_core::blend::Invitation, ()>),
    /// The playlist of the Blend that this invitation was joined to.
    BlendJoined(String, Result<String, ()>),
    /// The link of a new invitation to a Blend of one's own.
    BlendMade(Result<String, ()>),
    /// All the songs of this artist, for the play of this `radio_seq`. Empty when they did not
    /// come.
    ArtistSongs(String, u64, Vec<Track>),
    /// Where the ask of Spotify with this number to tell of the plays of other devices is.
    Grant(u64, stats::Grant),
}
#[derive(Clone)]
pub struct Jobs {
    pub api: ApiClient,
    pub user: String,
    pub tx: mpsc::Sender<Event>,
    pub limit: Arc<tokio::sync::Semaphore>,
    pub tracks: Arc<std::sync::Mutex<HashMap<String, Track>>>,
    pub show_sort: Arc<std::sync::Mutex<HashMap<String, EpisodeSort>>>,
}
impl Jobs {
    pub fn send(&self, event: Event) {
        let _ = self.tx.send(event);
    }
    /// Asks spotify.link where the short link `link` leads.
    pub fn short_link(&self, link: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let to = rustify_core::short_link::resolve(&link).await;
            j.send(Event::ShortLink(link, to));
        });
    }
    /// Asks Spotify what the invitation to a Blend `id` is.
    pub fn blend_view(&self, id: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let asked = rustify_core::blend::view(&j.api, &id);
            let res = match tokio::time::timeout(Duration::from_secs(20), asked).await {
                Ok(Ok(invitation)) => Ok(invitation),
                _ => Err(()),
            };
            j.send(Event::BlendInvite(id, res));
        });
    }
    /// Joins the Blend of the invitation `id`, and keeps its playlist in the library.
    pub fn blend_join(&self, id: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let res = match tokio::time::timeout(Duration::from_secs(30), rustify_core::blend::join(&j.api, &id)).await {
                Ok(Ok(uri)) => Ok(uri),
                _ => Err(()),
            };
            if let Ok(uri) = &res {
                let uris = std::slice::from_ref(uri);
                // Spotify may have put the Blend in the library already. If not, it goes at the top.
                let kept = actions::are_in_library(&j.api, uris).await.ok().and_then(|v| v.first().map(|(_, saved)| *saved));
                if kept == Some(false) {
                    let _ = actions::add_to_rootlist(&j.api, &j.user, uris, actions::RootlistPosition::Top).await;
                }
            }
            j.send(Event::BlendJoined(id, res));
        });
    }
    /// Makes an invitation to a new Blend.
    pub fn blend_invite(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            let res = match tokio::time::timeout(Duration::from_secs(20), rustify_core::blend::invite(&j.api)).await {
                Ok(Ok(link)) => Ok(link),
                _ => Err(()),
            };
            j.send(Event::BlendMade(res));
        });
    }
    /// Reads all the songs of the artist `uri`, for the play of this `request`.
    pub fn artist_songs(&self, uri: String, request: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let asked = rustify_core::catalog::load_artist_songs(&j.api, &uri);
            let songs = match tokio::time::timeout(Duration::from_secs(90), asked).await {
                Ok(Ok(songs)) => songs,
                _ => Vec::new(),
            };
            j.send(Event::ArtistSongs(uri, request, songs));
        });
    }
    /// Asks Spotify every half an hour while Fourify runs, the first time a little after it
    /// starts, what was heard last on the other devices of the listener, for the stats. The ask
    /// of a new sign-in takes the place of the one before.
    pub fn recent_plays(&self) {
        static ASKER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let me = ASKER.fetch_add(1, Ordering::Relaxed) + 1;
        let j = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            while ASKER.load(Ordering::Relaxed) == me {
                match tokio::time::timeout(Duration::from_secs(30), j.api.get_json(stats::RECENT)).await {
                    Ok(Ok(v)) => {
                        stats::set_recent_denied(false);
                        // The files are read and written away from the runtime.
                        let _ = tokio::task::spawn_blocking(move || stats::keep_recent(&stats::folder(), &v)).await;
                    }
                    // A sign-in from before Fourify asked for them.
                    Ok(Err(SpotifyError::Status { status: 401 | 403, .. })) => stats::set_recent_denied(true),
                    _ => {}
                }
                tokio::time::sleep(Duration::from_secs(30 * 60)).await;
            }
        });
    }
    /// Looks every three hours while Fourify runs, the first time a little after it starts, for
    /// the new songs of Discover Weekly, so that each week is kept also when nobody opens it. The
    /// look of a new sign-in takes the place of the one before.
    pub fn keep_weeks(&self) {
        static KEEPER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            return;
        }
        let me = KEEPER.fetch_add(1, Ordering::Relaxed) + 1;
        let j = self.clone();
        tokio::spawn(async move {
            const PATIENCE: Duration = Duration::from_secs(40);
            tokio::time::sleep(Duration::from_secs(120)).await;
            // Looked for once: who has no Discover Weekly is not asked for it all day.
            let mut looked = false;
            while KEEPER.load(Ordering::Relaxed) == me {
                let lists = match weekly::behind() {
                    Some(lists) => lists,
                    None if looked => Vec::new(),
                    None => match tokio::time::timeout(PATIENCE, j.find_weekly()).await {
                        Ok(Ok(found)) => {
                            looked = true;
                            found.into_iter().collect()
                        }
                        // Out of reach for now.
                        _ => Vec::new(),
                    },
                };
                for list in lists {
                    // Loading the page keeps its songs.
                    let _ = tokio::time::timeout(PATIENCE, j.fetch_online(&Route::item(&list))).await;
                }
                tokio::time::sleep(Duration::from_secs(3 * 60 * 60)).await;
            }
        });
    }
    /// The listener's Discover Weekly, from Home or else from a search.
    async fn find_weekly(&self) -> Result<Option<String>, SpotifyError> {
        let pf = Pathfinder::new(self.api.clone());
        let weekly = |cards: &[Card]| cards.iter().find(|c| weekly::may_be(&c.uri, &c.title)).map(|c| c.uri.clone());
        let home = load_home(&pf, "").await?;
        if let Some(uri) = home.sections.iter().find_map(|s| weekly(&s.cards)) {
            return Ok(Some(uri));
        }
        Ok(weekly(&load_search(&pf, "Discover Weekly").await?.playlists))
    }
    /// Asks Spotify, without signing out, to tell Fourify of what the other devices play: a new
    /// sign-in of the same account, whose tokens take the place of those before. Ends when what
    /// it gives back is dropped.
    pub fn grant(&self) -> stats::Asking {
        use stats::Grant;
        let me = stats::GRANT.fetch_add(1, Ordering::Relaxed) + 1;
        let j = self.clone();
        let task = tokio::spawn(async move {
            let shown = |c: crate::Code| j.send(Event::Grant(me, Grant::Waiting { code: c.code, url: c.url, end: c.end }));
            let grant = match crate::approval(shown).await {
                Ok(s) => j.take_grant(s).await,
                Err(why) => Grant::Failed(why),
            };
            j.send(Event::Grant(me, grant));
        });
        stats::Asking(task.abort_handle())
    }
    /// The new sign-in `s` in place of the one before, if it is of the same account and Spotify
    /// allowed it to tell of the plays of other devices.
    async fn take_grant(&self, s: login::StoredSession) -> stats::Grant {
        use stats::Grant;
        if let Some(why) = grant_refused(&s, &self.user) {
            return Grant::Failed(tr(why));
        }
        let denied = tr("Spotify didn’t give the permission. Try again.");
        // Saved first, so that a refresh of the new tokens is kept on disk as well.
        if login::save_stored_session(&s).is_err() {
            return Grant::Failed(tr("Can’t save the session. Check disk permissions."));
        }
        // A sign-in of the desktop app keeps its own tokens. Spotify tells whether they do.
        self.api.adopt(&s).await;
        match tokio::time::timeout(Duration::from_secs(30), self.api.get_json(stats::RECENT)).await {
            Ok(Err(SpotifyError::Status { status: 401 | 403, .. })) => return Grant::Failed(denied),
            Ok(Ok(v)) => {
                let _ = tokio::task::spawn_blocking(move || stats::keep_recent(&stats::folder(), &v)).await;
            }
            // Out of reach for now. The ask every half an hour tells.
            _ => {}
        }
        stats::set_recent_denied(false);
        Grant::Done
    }
    /// A minute after Fourify starts, mends the plays kept by a Fourify of before, by what Spotify
    /// tells of their songs.
    pub fn mend_plays(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            j.split_long_plays().await;
            j.fill_plays().await;
        });
    }
    /// Once: splits the plays of songs on repeat that were kept as one play, before each turn was
    /// a play, by the lengths of the songs.
    async fn split_long_plays(&self) {
        let dir = stats::folder();
        let look = dir.clone();
        let Ok(Some(songs)) = tokio::task::spawn_blocking(move || stats::long_songs(&look)).await else { return };
        let tracks = rustify_core::catalog::load_tracks(&self.api, &songs).await;
        let lengths: HashMap<String, u64> =
            songs.iter().zip(tracks).filter(|(_, t)| t.playable && t.duration_ms > 0).map(|(uri, t)| (uri.clone(), t.duration_ms)).collect();
        // Spotify told of none: again at the next start.
        if lengths.is_empty() && !songs.is_empty() {
            return;
        }
        let _ = tokio::task::spawn_blocking(move || stats::split_long_plays(&dir, &lengths)).await;
    }
    /// Adds the album and the length of their song to the plays kept without them.
    async fn fill_plays(&self) {
        let dir = stats::folder();
        let look = dir.clone();
        let Ok(Some(l)) = tokio::task::spawn_blocking(move || stats::lacking(&look)).await else { return };
        let tracks = if l.ask.is_empty() { Vec::new() } else { rustify_core::catalog::load_tracks(&self.api, &l.ask).await };
        let told: Vec<(String, stats::Known)> = l.ask.iter().zip(&tracks).filter_map(|(uri, t)| Some((uri.clone(), stats::Known::of(t)?))).collect();
        // Spotify told of none: again at the next start.
        if told.is_empty() && !l.ask.is_empty() {
            return;
        }
        // Some songs are gone from Spotify. Many untold are an ask that broke off, and are asked
        // for again at the next start.
        let all = !l.more && told.len() * 10 >= l.ask.len() * 9;
        let mut known = l.known;
        for (uri, k) in told {
            known.entry(uri).or_default().add(k)
        }
        let _ = tokio::task::spawn_blocking(move || stats::fill(&dir, &known, all)).await;
    }
    /// Where the stats ask for the album of a song that plays without it. Ends with the
    /// [`stats::watch`] that asks.
    pub fn song_facts(&self) -> tokio::sync::mpsc::UnboundedSender<String> {
        /// The songs kept in mind, for one on repeat.
        const MOST: usize = 500;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let j = self.clone();
        tokio::spawn(async move {
            let mut known: HashMap<String, stats::Known> = HashMap::new();
            while let Some(uri) = rx.recv().await {
                if !known.contains_key(&uri) {
                    let asked = rustify_core::catalog::load_tracks(&j.api, std::slice::from_ref(&uri));
                    let Ok(tracks) = tokio::time::timeout(Duration::from_secs(20), asked).await else { continue };
                    let Some(k) = tracks.first().and_then(stats::Known::of) else { continue };
                    if known.len() >= MOST {
                        known.clear()
                    }
                    known.insert(uri.clone(), k);
                }
                if let Some(k) = known.get(&uri) {
                    stats::tell(&uri, k)
                }
            }
        });
        tx
    }
    /// Changes the display name of the signed-in listener.
    pub fn set_profile_name(&self, username: String, name: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let sp = SpClient::new(j.api.clone());
            let res = sp.edit_profile_name(&username, &name).await.map_err(|_| ());
            j.send(Event::ProfileSaved(username, name, res));
        });
    }
    pub fn episode_sort(&self, uri: &str) -> EpisodeSort {
        self.show_sort
            .lock()
            .ok()
            .and_then(|sorts| sorts.get(uri).copied())
            .unwrap_or_default()
    }
    pub fn dj_access(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            let available = rustify_core::dj::available(&j.api).await;
            j.send(Event::DjAccess(available))
        });
    }
    pub fn artist_year(&self, uri: String, total: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let year = rustify_core::catalog::load_artist_first_year(&pf, &uri, total).await;
            j.send(Event::ArtistYear(uri, year));
        });
    }
    pub fn load(&self, r: Route, id: u64) {
        let j = self.clone();
        if r == Route::Profile {
            let profile = self.clone();
            tokio::spawn(async move {
                if let Ok((plan, market)) = actions::account_summary(&profile.api).await {
                    profile.send(Event::Account(plan, market))
                }
            });
        }
        tokio::spawn(async move {
            let data = tokio::time::timeout(Duration::from_secs(40), j.fetch(&r))
                .await
                .map_err(|_| tr("Request timed out. Try again."))
                .and_then(|x| x.map(Arc::new).map_err(|e| trouble::told(&e.to_string())));
            j.send(Event::Page(r, id, data));
        });
    }
    pub fn search_more(&self, r: Route, query: String, group: SearchGroup, offset: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let data = tokio::time::timeout(
                Duration::from_secs(40),
                load_search_page(&pf, &query, group, offset),
            )
            .await
            .map_err(|_| tr("Request timed out. Try again."))
            .and_then(|x| x.map_err(|e| trouble::told(&e.to_string())));
            j.send(Event::SearchMore(r, group, offset, data));
        });
    }
    pub(crate) async fn fetch(&self, r: &Route) -> Result<Page, SpotifyError> {
        #[cfg(feature = "lab")]
        if let Some(page) = lab::fixture::page(r).await {
            return page.map(|mut page| {
                if let Page::Show(show, tracks) = &mut page {
                    if show.show.is_podcast && self.episode_sort(&show.show.uri) == EpisodeSort::Newest {
                        show.episodes.reverse();
                        tracks.reverse();
                    }
                }
                page
            });
        }
        let page = self.fetch_saved(r).await;
        // The songs added through Fourify come after those of Spotify, online and offline.
        page.map(|mut page| {
            if let Page::List(l) = &mut page {
                playlist_extras::merge(l)
            }
            page
        })
    }

    async fn fetch_saved(&self, r: &Route) -> Result<Page, SpotifyError> {
        match self.fetch_online(r).await {
            Ok(page) => Ok(page),
            Err(e) => {
                let offline = OfflineManifest::load_default();
                match r {
                    Route::Item(u, _) => offline
                        .get(u)
                        .map(|p| match p.kind {
                            OfflineKind::Album => Page::Album(p.to_album()),
                            OfflineKind::Playlist => Page::List(p.to_page()),
                        })
                        .ok_or(e),
                    Route::Library(f) if f.is_empty() && !offline.is_empty() => {
                        Ok(Page::Library(offline.library()))
                    }
                    _ => Err(e),
                }
            }
        }
    }

    async fn fetch_online(&self, r: &Route) -> Result<Page, SpotifyError> {
        let api = &self.api;
        let pf = Pathfinder::new(api.clone());
        let sp = SpClient::new(api.clone());
        let user = (!self.user.is_empty()).then_some(self.user.as_str());
        Ok(match r {
            Route::Home(f) if f == youtube::HOME => Page::Home(youtube::innertube::home().await?),
            Route::Home(f) => Page::Home(load_home(&pf, f).await?),
            Route::Search(q) if q.is_empty() => Page::Browse(load_browse(&pf).await?),
            Route::Search(q) => {
                // A song has no page: its link finds that song, rather than the words of the link.
                if let Some(uri) = youtube::from_link(q).filter(|u| youtube::PLAYS && youtube::is_track(u)) {
                    let song = youtube::innertube::track(&uri).await?;
                    return Ok(Page::Search(SearchData { query: q.clone(), youtube: vec![song], ..Default::default() }));
                }
                // YouTube answers or not within its own time, so a slow site does not hold up
                // the results of Spotify.
                let songs = async {
                    if !youtube::PLAYS {
                        return Vec::new();
                    }
                    let songs = tokio::time::timeout(Duration::from_secs(12), youtube::innertube::search(q)).await;
                    songs.ok().and_then(Result::ok).unwrap_or_default()
                };
                let (spotify, songs) = tokio::join!(load_search(&pf, q), songs);
                let mut data = match spotify {
                    Ok(data) => data,
                    Err(_) if !songs.is_empty() => SearchData { query: q.clone(), ..Default::default() },
                    Err(e) => return Err(e),
                };
                data.youtube = songs;
                Page::Search(data)
            }
            Route::Item(u, _) if youtube::is_uri(u) => match youtube::container(u) {
                Some((youtube::Kind::Album, _)) => Page::Album(youtube::innertube::album(u).await?),
                Some((youtube::Kind::Playlist, _)) => Page::List(youtube::innertube::playlist(u).await?),
                _ => {
                    return Err(SpotifyError::Status { status: 404, body: format!("Fourify cannot show {u} yet") });
                }
            },
            Route::Item(u, _) if weekly::is_week(u) => match weekly::load(u) {
                Some(week) => Page::List(week),
                None => return Err(SpotifyError::Status { status: 404, body: format!("{u} is not kept here") }),
            },
            Route::Lyrics(u) if youtube::is_track(u) => Page::Lyrics(lyrics::load_youtube_lyrics(api, u).await?),
            Route::Library(f) => Page::Library(if f.is_empty() {
                load_library_v3(&pf, user).await?
            } else {
                load_library_folder(&pf, user, Some(f)).await?
            }),
            Route::Item(u, offset) => match u.split(':').nth(1) {
                Some("album") => Page::Album(load_album(&pf, u).await?),
                Some("artist") => Page::Artist(load_artist(&pf, u).await?),
                Some("show") => {
                    let p = match self.episode_sort(u) {
                        EpisodeSort::Oldest => podcast::load_show_oldest(&pf, u, *offset, 40).await?,
                        EpisodeSort::Newest => podcast::load_show(&pf, u, *offset, 40).await?,
                    };
                    let tracks = p.episodes.iter().map(|e| e.as_track()).collect();
                    Page::Show(p, tracks)
                }
                Some("episode") => Page::Episode(podcast::load_episode(&pf, u).await?),
                Some("track") => Page::Track(load_track(&pf, u).await?),
                Some("collection") if u == LIKED => {
                    Page::List(load_liked_songs_for(&sp, api, user).await?)
                }
                _ => {
                    let mut list = load_playlist_for(&sp, api, u, user).await?;
                    weekly::keep(&mut list);
                    Page::List(list)
                }
            },
            Route::User(u) => {
                let (profile, follow) = tokio::join!(
                    load_user_profile(&sp, u),
                    actions::is_following_users(api, std::slice::from_ref(u))
                );
                let mut profile = profile?;
                if let Ok(f) = follow {
                    if let Some((_, on)) = f.first() {
                        profile.is_following = *on;
                    }
                }
                if profile.is_current_user {
                    if let Ok(top) = load_user_top_artists(&pf, 10).await {
                        profile.top_artists = top;
                    }
                }
                Page::User(profile)
            }
            Route::Recents(n) => Page::Recent(load_recents(&pf, *n, 50).await?),
            Route::Profile | Route::Settings => Page::Profile(actions::load_profile(api).await?),
            Route::Files => Page::Files(
                tokio::task::spawn_blocking(local_files::all_tracks)
                    .await
                    .unwrap_or_default(),
            ),
            Route::Lyrics(u) => Page::Lyrics(lyrics::load_lyrics(api, u).await?),
            Route::Cards(_) | Route::Themes | Route::Theme(_) | Route::Stats | Route::Compare(_) | Route::Quiz => {
                return Err(SpotifyError::Status {
                    status: 200,
                    body: "card pages are local".into(),
                });
            }
        })
    }
    /// The file of a picture, as [`Self::image`] gets it: from this computer, from the cache of
    /// covers, or from the web, which keeps it in the cache.
    pub async fn picture(&self, url: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = local_cover_bytes(url).or_else(|| cover_cache::load(url)) {
            return Some(bytes);
        }
        let data = tokio::time::timeout(Duration::from_secs(14), self.api.get_public_bytes(url, &[("User-Agent", "Spotify/1.3.14.3042")])).await;
        let data = data.ok().and_then(Result::ok)?;
        cover_cache::store(url, &data);
        Some(data)
    }
    /// `full` keeps up to 1280 pixels instead of [`COVER_PX`].
    pub fn image(&self, url: String, avatar: bool, full: bool) {
        let j = self.clone();
        tokio::spawn(async move {
            // The profile photo has its own slot, even while Home is fetching covers.
            let _slot = if avatar {
                None
            } else {
                let Ok(slot) = j.limit.acquire().await else {
                    return;
                };
                Some(slot)
            };
            let (data, gone, cached) = if let Some(bytes) = local_cover_bytes(&url) {
                (Some(bytes), false, true)
            } else if let Some(bytes) = cover_cache::load(&url) {
                (Some(bytes), false, true)
            } else {
                let data = tokio::time::timeout(
                    Duration::from_secs(14),
                    j.api
                        .get_public_bytes(&url, &[("User-Agent", "Spotify/1.3.14.3042")]),
                )
                .await;
                let gone = matches!(&data, Ok(Err(SpotifyError::Status { status: 404, .. })));
                let data = data.ok().and_then(Result::ok);
                if let Some(bytes) = &data {
                    cover_cache::store(&url, bytes);
                }
                #[cfg(feature = "lab")]
                let data = data.or_else(|| lab::fixture::image(&url));
                (data, gone, false)
            };
            let img = tokio::task::spawn_blocking(move || {
                let data = data?;
                let img = image::load_from_memory(&data).ok()?;
                drop(data);
                // The big player at a scale of 2. Larger originals only cost memory.
                Some(prepare_cover(img, if full { 1280 } else { COVER_PX }))
            })
            .await
            .ok()
            .flatten();
            if img.is_none() && cached {
                cover_cache::forget(&url)
            }
            j.send(Event::Art(url, img.ok_or(gone), cached));
        });
    }
    pub fn tempos(&self, uris: Vec<String>, tx: mpsc::Sender<mixer::Loaded>) {
        let sp = SpClient::new(self.api.clone());
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let _ = tx.send(mixer::Loaded::Tempos(Some(lab::fixture::tempos(&uris))));
                return;
            }
            // What has arrived stays, also when a later request of a long list fails.
            for batch in uris.chunks(rustify_core::mix::TEMPO_BATCH) {
                let tempos = sp.tempos(batch).await.ok();
                let failed = tempos.is_none();
                let _ = tx.send(mixer::Loaded::Tempos(tempos));
                if failed {
                    break;
                }
            }
        });
    }
    pub fn grid(&self, uri: String, tx: mpsc::Sender<mixer::Loaded>) {
        let sp = SpClient::new(self.api.clone());
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let grid = lab::fixture::grid(&uri);
                let _ = tx.send(mixer::Loaded::Grid(uri, Some(grid)));
                return;
            }
            let grid = sp.grid(&uri).await.ok();
            let _ = tx.send(mixer::Loaded::Grid(uri, grid));
        });
    }
    pub fn outputs(&self) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::Outputs(Player::outputs())));
    }
    pub fn scan(&self, dirs: Vec<String>) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            let paths: Vec<_> = dirs.into_iter().map(PathBuf::from).collect();
            let done = local_files::scan_and_register(&paths);
            j.send(Event::Scanned(done.is_ok_and(|(_, missed)| missed.is_none())));
        });
    }
    pub fn pick_songs(&self) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::PickedSongs(native::pick_songs())));
    }
    /// Copies the songs of these files and folders into Fourify.
    pub fn import(&self, paths: Vec<PathBuf>) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::Imported(local_files::import(&paths).map_err(|_| ()))));
    }
    /// Takes imported songs out of Fourify and out of the playlists they were added to.
    pub fn unimport(&self, uris: Vec<String>) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            let done = local_files::remove_imported(&uris).map_err(|_| ());
            if done.is_ok() {
                let _ = playlist_extras::forget(&uris);
            }
            j.send(Event::Unimported(uris, done))
        });
    }
    /// Translates the lines of the lyrics of `uri` into `lang`.
    pub fn translate(&self, uri: String, lines: Vec<String>, lang: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let state = match tokio::time::timeout(Duration::from_secs(30), translation::translate(&j.api, &uri, &lines, &lang)).await {
                Ok(Ok(t)) => verse::Translated::Ready(Arc::new(t)),
                Ok(Err(e)) if translation::is_busy(&e) => verse::Translated::Busy,
                _ => verse::Translated::Failed,
            };
            j.send(Event::Translated(uri, state))
        });
    }
    pub fn pick_download_folder(&self) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::PickedDownloadFolder(native::pick_folder())));
    }
    pub fn pick_cover(&self, playlist: String) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || j.send(Event::PickedCover(playlist, native::pick_image())));
    }
    pub fn export_tracks(
        &self,
        id: u64,
        tracks: Vec<Track>,
        folder: String,
        cancel: Arc<AtomicBool>,
        quality: AudioQuality,
    ) {
        let j = self.clone();
        tokio::spawn(async move {
            let result = export_tracks_job(&j, id, tracks, &folder, &cancel, quality).await;
            j.send(Event::ExportDone(id, result));
        });
    }
    pub fn cache(&self, clear: bool) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            let cache = AudioCache::default_dir();
            let res = (|| -> std::io::Result<u64> {
                let mut bytes = 0;
                if cache.dir().is_dir() {
                    for entry in std::fs::read_dir(cache.dir())? {
                        let entry = entry?;
                        let p = entry.path();
                        if !entry.file_type()?.is_file()
                            || p.extension().and_then(|x| x.to_str()) != Some("ogg")
                            || !p.with_extension("fmt").is_file()
                        {
                            continue;
                        }
                        if clear {
                            std::fs::remove_file(&p)?;
                            std::fs::remove_file(p.with_extension("fmt"))?
                        } else {
                            bytes += entry.metadata()?.len()
                        }
                    }
                }
                if clear {
                    cover_cache::clear()?;
                } else if let Ok(cover_bytes) = cover_cache::bytes() {
                    bytes = bytes.saturating_add(cover_bytes);
                }
                Ok(bytes)
            })();
            j.send(Event::Cache(res.ok()))
        });
    }
    pub fn history(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let searches = tokio::time::timeout(Duration::from_secs(40), load_recent_searches(&pf))
                .await
                .ok()
                .and_then(Result::ok);
            j.send(Event::History(searches));
        });
    }
    pub fn remove_recent_searches(&self, uris: Vec<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let _ = remove_recent_searches(&pf, &uris).await;
        });
    }
    pub fn save_recent_search(&self, uri: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let _ = save_recent_searches(&pf, &[uri]).await;
        });
    }
    pub fn radio(&self, label: String, context: String, seed: String, request: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let sp = SpClient::new(j.api.clone());
            let pf = Pathfinder::new(j.api.clone());
            let mut seed = seed;
            if seed.is_empty() && context.starts_with("spotify:artist:") {
                if let Ok(artist) = load_artist(&pf, &context).await {
                    seed = artist
                        .top_tracks
                        .first()
                        .map(|t| t.uri.clone())
                        .unwrap_or_default();
                }
            }
            if seed.is_empty() {
                seed = context.clone();
            }
            let result = load_autoplay(&sp, &j.api, &context, &seed)
                .await
                .map_err(|_| tr("Couldn't start radio. Try again."));
            j.send(Event::Radio(label, context, request, result));
        });
    }
    pub fn library_folder(&self, folder: String, request: u64) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let user = (!j.user.is_empty()).then_some(j.user.as_str());
            let result = tokio::time::timeout(
                Duration::from_secs(40),
                load_library_folder(&pf, user, Some(&folder)),
            )
            .await
            .map_err(|_| tr("Request timed out. Try again."))
            .and_then(|x| {
                x.map(|library| library.items)
                    .map_err(|_| tr("Couldn't load this folder."))
            });
            j.send(Event::LibraryFolder(folder, request, result));
        });
    }
    /// Gets yt-dlp ready before the first song of YouTube Music, so that the song does not wait
    /// for the download. Settings shows how it went. On Android YouTube is asked directly, so
    /// there is nothing to get ready.
    pub fn youtube_ready(&self) {
        #[cfg(not(target_os = "android"))]
        tokio::spawn(async {
            let _ = youtube::ytdlp::ensure().await;
        });
    }
    pub fn credits(&self, uri: String) {
        let j = self.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(j.api.clone());
            let result = tokio::time::timeout(
                Duration::from_secs(40),
                load_track_credits(&pf, &uri),
            )
            .await
            .map_err(|_| tr("Request timed out. Try again."))
            .and_then(|x| x.map_err(|_| tr("Couldn't load credits.")));
            j.send(Event::Credits(uri, result));
        });
    }
    pub fn connect_tracks(&self, uris: Vec<String>) {
        let j = self.clone();
        tokio::spawn(async move {
            let mut out = Vec::new();
            let tracks: Vec<String> = uris
                .iter()
                .filter(|u| u.starts_with("spotify:track:"))
                .cloned()
                .collect();
            if !tracks.is_empty() {
                out.extend(
                    load_tracks(&j.api, &tracks)
                        .await
                        .into_iter()
                        .filter(|t| t.playable && t.title != "Unavailable track"),
                );
            }
            let pf = Pathfinder::new(j.api.clone());
            for uri in uris.iter().filter(|u| u.starts_with("spotify:episode:")) {
                if let Ok(ep) = podcast::load_episode(&pf, uri).await {
                    out.push(ep.as_track());
                }
            }
            if let Ok(mut cache) = j.tracks.lock() {
                for track in &out {
                    cache.insert(track.uri.clone(), track.clone());
                }
            }
            j.send(Event::ConnectTracks(uris, out));
        });
    }
    pub fn download_playlist(
        &self,
        uri: String,
        snapshot: Option<OfflinePlaylist>,
        cancel: Arc<AtomicBool>,
        quality: AudioQuality,
    ) {
        let j = self.clone();
        tokio::spawn(async move {
            let cache = AudioCache::default_dir();
            let result = download_playlist_job(&j, &uri, snapshot, &cache, &cancel, quality).await;
            if matches!(result, DownloadOutcome::Cancelled | DownloadOutcome::Failed(_)) {
                OfflineManifest::cleanup_unsaved(&OfflineManifest::default_path(), &cache);
            }
            j.send(Event::DownloadDone(uri, result));
        });
    }
}

async fn wait_or_cancel<F: std::future::Future>(
    fut: F,
    cancel: &AtomicBool,
) -> Option<F::Output> {
    tokio::pin!(fut);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        tokio::select! {
            out = &mut fut => return Some(out),
            _ = tokio::time::sleep(Duration::from_millis(120)) => {}
        }
    }
}

async fn download_playlist_job(
    j: &Jobs,
    uri: &str,
    snapshot: Option<OfflinePlaylist>,
    cache: &AudioCache,
    cancel: &AtomicBool,
    quality: AudioQuality,
) -> DownloadOutcome {
    let playlist = match snapshot {
        Some(p) => p,
        None => {
            let sp = SpClient::new(j.api.clone()).with_quality(quality);
            let viewer = (!j.user.is_empty()).then_some(j.user.as_str());
            let loaded = wait_or_cancel(
                async {
                    if uri.starts_with("spotify:album:") {
                        let pf = Pathfinder::new(j.api.clone());
                        load_album(&pf, uri).await.map(|a| OfflinePlaylist::from_album(&a))
                    } else if uri == LIKED {
                        load_liked_songs_for(&sp, &j.api, viewer).await.map(|p| OfflinePlaylist::from(&p))
                    } else {
                        load_playlist_for(&sp, &j.api, uri, viewer).await.map(|p| OfflinePlaylist::from(&p))
                    }
                },
                cancel,
            )
            .await;
            match loaded {
                None => return DownloadOutcome::Cancelled,
                Some(Ok(page)) => page,
                Some(Err(e)) => return DownloadOutcome::Failed(download_error(&e)),
            }
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }
    let uris = playlist.download_uris();
    if uris.is_empty() {
        return DownloadOutcome::Failed(tr("No playable tracks to download.").into());
    }
    let total = uris.len();
    j.send(Event::DownloadProgress(
        playlist.uri.clone(),
        playlist.title.clone(),
        0,
        total,
    ));
    let sp = SpClient::new(j.api.clone()).with_quality(quality);
    for (idx, track_uri) in uris.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return DownloadOutcome::Cancelled;
        }
        if !cache.is_pinned(track_uri) {
            let result = wait_or_cancel(download_track(&sp, cache, track_uri), cancel).await;
            match result {
                None => return DownloadOutcome::Cancelled,
                Some(Err(e)) => {
                    if cancel.load(Ordering::Relaxed) {
                        return DownloadOutcome::Cancelled;
                    }
                    return DownloadOutcome::Failed(download_error(&e));
                }
                Some(Ok(())) => {}
            }
        }
        j.send(Event::DownloadProgress(
            playlist.uri.clone(),
            playlist.title.clone(),
            idx + 1,
            total,
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }
    DownloadOutcome::Done(Box::new(playlist))
}

async fn export_tracks_job(
    j: &Jobs,
    id: u64,
    tracks: Vec<Track>,
    folder: &str,
    cancel: &AtomicBool,
    quality: AudioQuality,
) -> ExportOutcome {
    let dir = PathBuf::from(folder);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return ExportOutcome::Failed(tf(
            "Couldn't create the download folder: {error}",
            &[("error", &e.to_string())],
        ));
    }
    let sp = SpClient::new(j.api.clone()).with_quality(quality);
    let cache = AudioCache::default_dir();
    let total = tracks.len();
    let mut saved = 0usize;
    let mut failed = 0usize;
    let mut last_error = None;
    let mut last_saved = String::new();
    let first = tracks.first().map_or_else(String::new, |t| t.title.clone());
    j.send(Event::ExportProgress(id, first, 0, total));
    for (idx, track) in tracks.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return ExportOutcome::Cancelled;
        }
        let title = track.title.clone();
        if idx > 0 {
            j.send(Event::ExportProgress(id, title.clone(), idx, total));
        }
        match wait_or_cancel(export_track(&sp, &cache, &track, &dir), cancel).await {
            None => return ExportOutcome::Cancelled,
            Some(Ok(_)) => {
                saved += 1;
                last_saved = title.clone();
            }
            Some(Err(e)) => {
                failed += 1;
                if last_error.is_none() {
                    last_error = Some(export_error(&e));
                }
            }
        }
        j.send(Event::ExportProgress(id, title, idx + 1, total));
    }
    if saved == 0 && failed > 0 {
        ExportOutcome::Failed(last_error.unwrap_or_else(|| {
            tr("Couldn't download this track. Check your connection and try again.").into()
        }))
    } else {
        ExportOutcome::Done(ExportSummary {
            saved,
            failed,
            last: last_saved,
        })
    }
}

async fn export_track(
    sp: &SpClient,
    cache: &AudioCache,
    track: &Track,
    dir: &std::path::Path,
) -> Result<PathBuf, SpotifyError> {
    if !track.playable
        || track.uri.is_empty()
        || !track.uri.starts_with("spotify:")
        || rustify_core::local_files::is_local_uri(&track.uri)
    {
        return Err(SpotifyError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "track is not downloadable",
        )));
    }
    let resolved = sp
        .resolved_track_uri(&track.uri)
        .await
        .unwrap_or_else(|| track.uri.clone());
    let cached = cache
        .get(&track.uri)
        .or_else(|| (resolved != track.uri).then(|| cache.get(&resolved)).flatten());
    let (format, data) = match cached {
        Some(v) => v,
        None => sp.fetch_decrypted_ogg(&resolved).await?,
    };
    let data = rustify_core::downloads::playable_ogg(&data);
    let path = rustify_core::downloads::export_file_path(dir, track, format);
    let ext = rustify_core::downloads::audio_extension(format);
    let tmp = path.with_extension(format!("{ext}.part"));
    std::fs::write(&tmp, data)?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    // Android puts it in `offline::PHONE_FOLDER`, where other apps find it, and the copy here goes.
    #[cfg(target_os = "android")]
    {
        let file = path.clone();
        let saved = tokio::task::spawn_blocking(move || {
            let saved = crate::android::save_song(&file);
            let _ = std::fs::remove_file(&file);
            saved
        })
        .await
        .unwrap_or(false);
        if !saved {
            return Err(SpotifyError::Io(std::io::Error::other(PHONE_SAVE)));
        }
    }
    Ok(path)
}

/// What a song that Android didn't save says.
#[cfg(target_os = "android")]
const PHONE_SAVE: &str = "Android couldn’t save the song in Music";

fn export_error(e: &SpotifyError) -> String {
    let s = e.to_string();
    #[cfg(target_os = "android")]
    if s.contains(PHONE_SAVE) {
        return tr(PHONE_SAVE).into();
    }
    if s.contains("http status 429") || s.contains("rate-limited") {
        tr("Spotify rate limit reached. Wait a minute and try again.").into()
    } else if s.contains("http status 403") {
        tr("Some tracks can't be downloaded on your account.").into()
    } else {
        trouble::told(&s).into()
    }
}

async fn download_track(
    sp: &SpClient,
    cache: &AudioCache,
    track_uri: &str,
) -> Result<(), SpotifyError> {
    let resolved = sp
        .resolved_track_uri(track_uri)
        .await
        .unwrap_or_else(|| track_uri.to_string());
    if let Some((format, data)) = cache.get(track_uri) {
        return cache.put_pinned(track_uri, format, rustify_core::downloads::playable_ogg(&data));
    }
    if resolved != track_uri {
        if let Some((format, data)) = cache.get(&resolved) {
            return cache.put_pinned(track_uri, format, rustify_core::downloads::playable_ogg(&data));
        }
    }
    let (format, data) = sp.fetch_decrypted_ogg(&resolved).await?;
    cache.put_pinned(track_uri, format, rustify_core::downloads::playable_ogg(&data))
}

fn download_error(e: &SpotifyError) -> String {
    let s = e.to_string();
    if s.contains("http status 429") || s.contains("rate-limited") {
        tr("Spotify rate limit reached. Wait a minute and try again.").into()
    } else if s.contains("http status 403") {
        tr("Some tracks can’t be downloaded on your account.").into()
    } else {
        trouble::told(&s).into()
    }
}

/// The cover of a file of this computer, which Fourify keeps in its own folder.
fn local_cover_bytes(url: &str) -> Option<Vec<u8>> {
    use std::path::Component;
    let raw = url.strip_prefix("rustify-cover:")?;
    let path = PathBuf::from(raw);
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

/// A decoded cover made ready for the GPU: no larger than `most` pixels, with its color, the blurred
/// backdrop and the smaller levels of both. All the UI thread does with it is copy it.
fn prepare_cover(img: image::DynamicImage, most: u32) -> Cover {
    let small = resized(&img, 80, 80, fast_image_resize::FilterType::Bilinear);
    // From the small one: summing the pixels of a large picture of 16 bits overflows.
    let avg = small.thumbnail_exact(1, 1).to_rgb8().get_pixel(0, 0).0;
    // So soft that no shape of the cover is left behind the text, only where its colors are.
    let mut backdrop = small.blur(6.5).to_rgba8().into_raw();
    // Lift dark covers and preserve the original hue under the contrast scrim.
    for px in backdrop.chunks_exact_mut(4) {
        let l = (px[0] as f32 + px[1] as f32 + px[2] as f32) / 3.;
        for c in &mut px[..3] {
            *c = (l * 1.12 + (*c as f32 - l) * 1.55).clamp(0., 255.) as u8
        }
    }
    let img = if img.width().max(img.height()) > most {
        let (w, h) = fitted(img.width(), img.height(), most);
        resized(&img, w, h, fast_image_resize::FilterType::Lanczos3)
    } else {
        img
    };
    let (w, h) = (img.width(), img.height());
    let rgba = img.into_rgba8().into_raw();
    Cover {
        mips: rust_glass::mip_levels(&rgba, w, h),
        backdrop_mips: rust_glass::mip_levels(&backdrop, 80, 80),
        w,
        h,
        rgba,
        avg: u32::from_be_bytes([0, avg[0], avg[1], avg[2]]),
        backdrop,
    }
}

/// The size that fits `w` by `h` in a square of `most`, as `DynamicImage::resize` makes it.
pub(crate) fn fitted(w: u32, h: u32, most: u32) -> (u32, u32) {
    let ratio = (most as f64 / w as f64).min(most as f64 / h as f64);
    let side = |n: u32| ((n as f64 * ratio).round() as u32).max(1);
    (side(w), side(h))
}

/// `img` at `w` by `h` pixels. fast_image_resize does it with the vector units of the processor,
/// ten times as fast as `image` for a 640 pixel cover; the formats it does not take go to `image`.
pub(crate) fn resized(img: &image::DynamicImage, w: u32, h: u32, filter: fast_image_resize::FilterType) -> image::DynamicImage {
    use fast_image_resize::{IntoImageView, PixelType, ResizeAlg, ResizeOptions, Resizer, images::Image};
    use image::DynamicImage as D;
    let fast = img.pixel_type().filter(|t| matches!(t, PixelType::U8 | PixelType::U8x2 | PixelType::U8x3 | PixelType::U8x4)).and_then(|kind| {
        let mut out = Image::new(w, h, kind);
        Resizer::new().resize(img, &mut out, &ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter))).ok()?;
        let raw = out.into_vec();
        match kind {
            PixelType::U8 => image::GrayImage::from_raw(w, h, raw).map(D::ImageLuma8),
            PixelType::U8x2 => image::GrayAlphaImage::from_raw(w, h, raw).map(D::ImageLumaA8),
            PixelType::U8x3 => image::RgbImage::from_raw(w, h, raw).map(D::ImageRgb8),
            _ => image::RgbaImage::from_raw(w, h, raw).map(D::ImageRgba8),
        }
    });
    fast.unwrap_or_else(|| {
        let filter = match filter {
            fast_image_resize::FilterType::Lanczos3 => image::imageops::FilterType::Lanczos3,
            _ => image::imageops::FilterType::Triangle,
        };
        img.resize_exact(w, h, filter)
    })
}

/// Why the new sign-in `s` may not take the place of that of `user`, in English: its account is
/// not known, is another, or Spotify did not allow it the plays of other devices.
fn grant_refused(s: &login::StoredSession, user: &str) -> Option<&'static str> {
    let Some(name) = s.username.as_deref() else {
        return Some("Couldn't verify this code. Check your connection.");
    };
    if user.is_empty() || !name.eq_ignore_ascii_case(user) {
        return Some("That is another Spotify account. Approve with the one signed in here.");
    }
    // Spotify may leave out what it allowed. Then the ask of the plays tells.
    let allowed = |scope: &str| scope.split_whitespace().any(|s| s == "user-read-recently-played");
    s.scope.as_deref().is_some_and(|scope| !allowed(scope)).then_some("Spotify didn’t give the permission. Try again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_sign_in_of_the_same_account_with_the_plays_takes_the_place_of_the_old() {
        let sign_in = |name: Option<&str>, scope: Option<&str>| login::StoredSession {
            username: name.map(Into::into),
            scope: scope.map(Into::into),
            ..Default::default()
        };
        let full = Some(login::DEFAULT_SCOPES);
        assert_eq!(grant_refused(&sign_in(Some("Mira"), full), "mira"), None);
        assert_eq!(grant_refused(&sign_in(Some("mira"), None), "mira"), None);
        let other = Some("That is another Spotify account. Approve with the one signed in here.");
        assert_eq!(grant_refused(&sign_in(Some("someone"), full), "mira"), other);
        assert_eq!(grant_refused(&sign_in(Some("mira"), full), ""), other);
        assert_eq!(grant_refused(&sign_in(None, full), "mira"), Some("Couldn't verify this code. Check your connection."));
        let without = sign_in(Some("mira"), Some("streaming user-read-private user-read-recently-playedx"));
        assert_eq!(grant_refused(&without, "mira"), Some("Spotify didn’t give the permission. Try again."));
    }

    #[test]
    fn a_cover_comes_ready_for_the_gpu() {
        let colors = |w: u32, h: u32| image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 160]));
        let cover = prepare_cover(image::DynamicImage::ImageRgb8(colors(640, 640)), COVER_PX);
        assert_eq!((cover.w, cover.h, cover.rgba.len()), (512, 512, 512 * 512 * 4));
        assert_eq!(cover.mips, rust_glass::mip_levels(&cover.rgba, 512, 512), "the levels the UI thread would make");
        assert_eq!(cover.mips.len(), 9);
        assert_eq!((cover.backdrop.len(), cover.backdrop_mips.len()), (80 * 80 * 4, 6));
        let [_, r, g, b] = cover.avg.to_be_bytes();
        assert!(r.abs_diff(127) < 4 && g.abs_diff(127) < 4 && b == 160, "{r} {g} {b}");
        // Wide pictures keep their aspect; the gradient survives Lanczos.
        let wide = prepare_cover(image::DynamicImage::ImageRgb8(colors(1000, 500)), COVER_PX);
        assert_eq!((wide.w, wide.h), (512, 256));
        let at = |x: usize| wide.rgba[(128 * 512 + x) * 4];
        assert!(at(10) < at(250) && at(250) < at(500));
        // Smaller ones stay as they are, grey ones and those with alpha too.
        let small = prepare_cover(image::DynamicImage::ImageLuma8(image::GrayImage::new(64, 64)), COVER_PX);
        assert_eq!((small.w, small.h, small.mips.len()), (64, 64, 6));
        let clear = prepare_cover(image::DynamicImage::ImageRgba8(image::RgbaImage::new(700, 300)), COVER_PX);
        assert_eq!((clear.w, clear.h), (512, 219));
        let deep = prepare_cover(image::DynamicImage::ImageRgb16(image::ImageBuffer::new(900, 900)), COVER_PX);
        assert_eq!((deep.w, deep.h), (512, 512));
    }

    #[test]
    fn covers_are_fitted_as_image_fits_them() {
        for (w, h) in [(640, 640), (1000, 500), (700, 300), (333, 1000), (513, 512), (1280, 800)] {
            let want = image::DynamicImage::new_rgb8(w, h).resize(512, 512, image::imageops::FilterType::Nearest);
            assert_eq!(fitted(w, h, 512), (want.width(), want.height()), "{w}x{h}");
        }
    }

    /// Spotify sends covers of some playlists as WebP.
    #[test]
    fn covers_come_in_three_formats() {
        let webp = [
            82, 73, 70, 70, 34, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 32, 22, 0, 0, 0, 48, 1, 0, 157, 1, 42, 1, 0, 1, 0, 14, 192, 254, 37, 164, 0, 3, 112,
            0, 0, 0, 0,
        ];
        assert!(image::load_from_memory(&webp).is_ok());
        for format in [image::ImageFormat::Jpeg, image::ImageFormat::Png] {
            assert!(format.reading_enabled(), "{format:?}");
        }
    }
}
