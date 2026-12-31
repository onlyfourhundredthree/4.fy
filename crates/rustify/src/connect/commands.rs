use super::*;
use state::{item, valid_id};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn from_gid(bytes: &[u8]) -> Option<String> {
    let mut id = u128::from_be_bytes(bytes.try_into().ok()?);
    let mut digits = [0u8; 22];
    for digit in digits.iter_mut().rev() {
        *digit =
            b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"[(id % 62) as usize];
        id /= 62;
    }
    Some(format!(
        "spotify:track:{}",
        std::str::from_utf8(&digits).ok()?
    ))
}

fn route(uri: &str) -> Option<Route> {
    if uri == LIKED || (uri.starts_with("spotify:user:") && uri.ends_with(":collection")) {
        return Some(Route::item(LIKED));
    }
    let (kind, id) = uri.rsplit_once(':')?;
    (valid_id(id)
        && (item(uri)
            || matches!(
                kind,
                "spotify:album" | "spotify:artist" | "spotify:playlist" | "spotify:show"
            )))
    .then(|| Route::item(uri))
}

/// How many songs after the one that plays are asked for one by one.
const NEXT: usize = 20;

#[derive(Default)]
struct Selection {
    context: String,
    uri: String,
    uid: String,
    index: Option<usize>,
    position: u64,
    paused: bool,
    options: Value,
    queue: Vec<String>,
    /// The songs that the other device had next in its list.
    next: Vec<String>,
}

impl Selection {
    fn play(c: &Value) -> Self {
        let opts = &c["options"];
        let skip = &opts["skip_to"];
        let index = skip["track_index"].as_u64().map(|n| n as usize);
        let mut uri = text(&skip["track_uri"]);
        let uid = text(&skip["track_uid"]);
        let context = text(&c["context"]["uri"]);
        if uri.is_empty() && route(context).is_none() {
            let tracks = &c["context"]["pages"][0]["tracks"];
            let target = tracks
                .as_array()
                .and_then(|ts| ts.iter().find(|t| !uid.is_empty() && t["uid"] == uid))
                .unwrap_or(&tracks[index.unwrap_or_default()]);
            uri = text(&target["uri"]);
        }
        Self {
            context: context.into(),
            uri: uri.into(),
            uid: uid.into(),
            index,
            position: opts["seek_to"].as_u64().unwrap_or_default(),
            paused: opts["initially_paused"].as_bool().unwrap_or(false),
            options: opts["player_options_override"].clone(),
            ..Default::default()
        }
    }

    fn transfer(c: &Value, now: u64) -> Option<Self> {
        let data = TransferState::parse_from_bytes(&payload(&c["data"])?).ok()?;
        let p = data.playback.as_ref()?;
        let t = &p.current_track;
        let mut uri = t.uri.clone();
        if uri.is_empty() {
            uri = from_gid(&t.gid)?;
        }
        if !item(&uri) {
            return None;
        }
        let paused = match text(&c["options"]["restore_paused"])
            .to_ascii_lowercase()
            .as_str()
        {
            "pause" => true,
            "resume" => false,
            _ => p.is_paused,
        };
        let elapsed = now.saturating_sub(p.timestamp.max(0) as u64);
        let mut position = p.position_as_of_timestamp.max(0) as u64;
        let speed = if p.playback_speed > 0. { p.playback_speed } else { 1. };
        if !p.is_paused
            && elapsed < 300_000
            && !text(&c["options"]["restore_position"]).eq_ignore_ascii_case("last_known")
        {
            position = position.saturating_add((elapsed as f64 * speed) as u64);
        }
        let opts = &data.options;
        // The first page has the song itself too, and what comes after it is next.
        let page = data.current_session.context.pages.first().map_or(&[][..], |p| &p.tracks[..]);
        let after = page.iter().position(|t| t.uri == uri).map_or(0, |i| i + 1);
        let next = page[after..].iter().filter(|t| item(&t.uri)).take(NEXT).map(|t| t.uri.clone()).collect();
        Some(Self {
            context: data.current_session.context.uri.clone(),
            uri,
            uid: t.uid.clone(),
            position,
            paused,
            options: json!({"shuffling_context":opts.shuffling_context,
                "repeating_track":opts.repeating_track, "repeating_context":opts.repeating_context}),
            queue: data
                .queue
                .tracks
                .iter()
                .filter(|t| t.uri.starts_with("spotify:track:") && item(&t.uri))
                .take(20)
                .map(|t| t.uri.clone())
                .collect(),
            next,
            ..Default::default()
        })
    }

    /// What plays after the song, each once, as `cluster` or the command itself tells it.
    fn upcoming(&self, cluster: Option<&ClusterView>) -> Vec<String> {
        // What Connect knew last may be of another song by now.
        let told = cluster.filter(|c| c.player.track.uri == self.uri);
        let told = told.into_iter().flat_map(|c| c.player.next.iter().map(|t| &t.uri));
        let mut seen = std::collections::HashSet::from([&self.uri]);
        told.chain(&self.queue).chain(&self.next).filter(|u| item(u) && seen.insert(u)).cloned().collect()
    }

    /// Asks Spotify for the songs `uris` that nobody asked for yet, as the window does ahead for
    /// what plays on another device, while it is open.
    async fn know(jobs: &Jobs, uris: &[String]) {
        let unknown: Vec<String> = match jobs.tracks.lock() {
            Ok(known) => uris.iter().filter(|u| u.starts_with("spotify:track:") && !known.contains_key(*u)).cloned().collect(),
            Err(_) => return,
        };
        if unknown.is_empty() {
            return;
        }
        let found = load_tracks(&jobs.api, &unknown).await;
        if let Ok(mut known) = jobs.tracks.lock() {
            for (uri, track) in unknown.into_iter().zip(found) {
                if track.playable && track.title != "Unavailable track" {
                    known.insert(uri, track);
                }
            }
        }
    }

    /// Plays on after the song with the ones the other device had `next`, and then with the rest
    /// of the list. The song itself does not wait for them.
    async fn go_on(self, jobs: Jobs, player: Player, context: String, next: Vec<String>) {
        let send = |tracks: Vec<Track>| {
            if !tracks.is_empty() {
                player.send(PlayerCommand::ExtendContext { uri: context.clone(), tracks })
            }
        };
        let next = &next[..next.len().min(NEXT)];
        Self::know(&jobs, next).await;
        send(jobs.tracks.lock().map_or(Vec::new(), |known| next.iter().filter_map(|u| known.get(u).cloned()).collect()));
        let Some(r) = route(&self.context).filter(|_| self.context != rustify_core::dj::URI) else { return };
        if let Ok(page) = jobs.fetch(&r).await {
            send(self.rest(&page, next))
        }
    }

    /// The songs of the whole list `page` that are still to come. The ones before the song too,
    /// where the list starts over or plays in any order.
    fn rest(&self, page: &Page, next: &[String]) -> Vec<Track> {
        let Some((_, _, tracks)) = page.playback() else { return Vec::new() };
        let place = |uri: &String| tracks.iter().position(|t| t.uri == *uri);
        let here = match self.select(page) {
            Some(PlayerCommand::Transfer { index, .. }) => Some(index),
            // A song from the queue is not in the list, but the ones after it are.
            _ => next.iter().find_map(place),
        };
        let Some(here) = here else { return Vec::new() };
        let around = ["shuffling_context", "repeating_context"].iter().any(|o| self.options[*o] == true);
        let before = if around { &tracks[..here] } else { &[] };
        [&tracks[here + 1..], before].concat()
    }

    fn cached_transfer(&self, jobs: &Jobs, cluster: Option<&ClusterView>) -> Option<PlayerCommand> {
        let cache = jobs.tracks.lock().ok()?;
        let current = cache.get(&self.uri).cloned()?;
        let mut tracks = vec![current.clone()];
        // Up to the first song that is not known yet: the ones after it come later, in order.
        tracks.extend(self.upcoming(cluster).iter().map_while(|u| cache.get(u).cloned()));
        let label = cluster
            .and_then(|c| {
                ["context_description", "context_title"]
                    .into_iter()
                    .find_map(|k| {
                        c.player
                            .context_metadata
                            .get(k)
                            .or_else(|| c.player.page_metadata.get(k))
                            .filter(|s| !s.is_empty())
                    })
                    .cloned()
            })
            .unwrap_or_else(|| {
                if self.context == self.uri {
                    current.title.clone()
                } else {
                    "Connect".into()
                }
            });
        let context = if self.context.starts_with("spotify:")
            && !self.context.starts_with("spotify:local")
        {
            self.context.clone()
        } else {
            self.uri.clone()
        };
        let position = if current.duration_ms > 0 {
            self.position.min(current.duration_ms.saturating_sub(1))
        } else {
            self.position
        };
        Some(PlayerCommand::Transfer {
            label,
            uri: context,
            tracks,
            index: 0,
            position_ms: position,
            paused: self.paused,
        })
    }

    fn select(&self, page: &Page) -> Option<PlayerCommand> {
        let ep;
        let (label, context, tracks) = if let Page::Episode(e) = page {
            ep = e.as_track();
            (
                ep.title.as_str(),
                ep.uri.as_str(),
                std::slice::from_ref(&ep),
            )
        } else {
            page.playback()?
        };
        let asked = !self.uri.is_empty() || !self.uid.is_empty() || self.index.is_some();
        let uid_index = match page {
            Page::List(p) if !self.uid.is_empty() => p.uids.iter().position(|u| u == &self.uid),
            _ => None,
        };
        let requested = uid_index.or(self.index).unwrap_or_default();
        let index =
            if !asked {
                // A whole album or playlist starts with the first song that can be played.
                tracks.iter().position(|t| item(&t.uri) && t.playable)?
            } else if !self.uri.is_empty() && tracks.get(requested).is_none_or(|t| t.uri != self.uri) {
                tracks.iter().position(|t| t.uri == self.uri)?
            } else {
                requested
            };
        let track = tracks.get(index)?;
        if !item(&track.uri) || !track.playable {
            return None;
        }
        Some(PlayerCommand::Transfer {
            label: label.into(),
            uri: context.into(),
            tracks: tracks.to_vec(),
            index,
            position_ms: self.position.min(track.duration_ms.saturating_sub(1)),
            paused: self.paused,
        })
    }

    async fn resolve(&self, jobs: &Jobs) -> Option<PlayerCommand> {
        if let Some(r) = route(&self.context) {
            if let Ok(page) = jobs.fetch(&r).await {
                if let Some(cmd) = self.select(&page) {
                    return Some(cmd);
                }
            }
        }
        if self.context == self.uri || !item(&self.uri) {
            return None;
        }
        self.select(&jobs.fetch(&Route::item(&self.uri)).await.ok()?)
    }
}

/// Whether `c` plays songs by themselves through the web API of Spotify, as Discord does for the
/// one who listens along with a friend: every song of the friend comes this way.
pub(super) fn from_an_app(c: &Value) -> bool {
    let kind = text(&c["context"]["uri"]).split(':').nth(1).unwrap_or_default();
    c["endpoint"] == "play" && kind.replace('-', "") == "webapi"
}

/// What a command asks for, without telling what is played: for the log.
pub(super) fn shape(c: &Value) -> String {
    let word = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(24).collect::<String>();
    let keys = |v: &Value| v.as_object().map_or(String::new(), |o| o.keys().map(|k| word(k)).collect::<Vec<_>>().join("+"));
    let kind = |v: &Value| word(text(v).split(':').nth(1).unwrap_or("none"));
    let context = &c["context"];
    format!(
        "{} context={} pages={} tracks={} skip={} track={} options={}",
        word(text(&c["endpoint"])),
        kind(&context["uri"]),
        context["pages"].as_array().map_or(0, Vec::len),
        context["pages"][0]["tracks"].as_array().map_or(0, Vec::len),
        keys(&c["options"]["skip_to"]),
        kind(&c["options"]["skip_to"]["track_uri"]),
        keys(&c["options"]),
    )
}

fn options(c: &Value, player: &Player) -> bool {
    let shuffle = c["shuffling_context"].as_bool();
    let context = c["repeating_context"].as_bool();
    let track = c["repeating_track"].as_bool();
    if let Some(on) = shuffle {
        player.set_shuffle(on);
    }
    if track.is_some() || context.is_some() {
        player.set_repeat(if track == Some(true) {
            RepeatMode::Track
        } else if context == Some(true) {
            RepeatMode::Context
        } else {
            RepeatMode::Off
        });
    }
    shuffle.is_some() || context.is_some() || track.is_some()
}

pub(super) async fn apply(
    c: &Value,
    jobs: &Jobs,
    player: &Player,
    cluster: Option<&ClusterView>,
) -> Option<()> {
    let s = player.snapshot();
    let endpoint = text(&c["endpoint"]);
    if !matches!(endpoint, "play" | "transfer") && !state::controllable(&s) {
        return None;
    }
    match endpoint {
        "transfer" | "play" => {
            let sel = if endpoint == "transfer" {
                Selection::transfer(c, timestamp())?
            } else {
                Selection::play(c)
            };
            // The sound of the song loads while Spotify is still asked for its name.
            if !sel.paused && item(&sel.uri) {
                player.prefetch(&sel.uri);
            }
            if endpoint == "transfer" {
                Selection::know(jobs, std::slice::from_ref(&sel.uri)).await;
                if let Some(cmd) = sel.cached_transfer(jobs, cluster) {
                    options(&sel.options, player);
                    let (next, context) = (sel.upcoming(cluster), match &cmd {
                        PlayerCommand::Transfer { uri, .. } => uri.clone(),
                        _ => String::new(),
                    });
                    player.send(cmd);
                    tokio::spawn(sel.go_on(jobs.clone(), player.clone(), context, next));
                    return Some(());
                }
            }
            let cmd = sel.resolve(jobs).await?;
            let queued = if sel.queue.is_empty() {
                vec![]
            } else {
                load_tracks(&jobs.api, &sel.queue).await
            };
            options(&sel.options, player);
            player.send(cmd);
            for track in queued.into_iter().filter(Track::is_playable) {
                player.add_to_queue(track);
            }
        }
        "pause" | "resume" => player.send(PlayerCommand::SetPaused(endpoint == "pause")),
        "seek_to" => player.seek_ms(
            c["value"]
                .as_u64()
                .or_else(|| c["position"].as_u64())?
                .min(s.duration_ms),
        ),
        "skip_next" | "skip_to_next_track" => {
            let target = text(&c["track"]["uri"]);
            if target.is_empty()
                && s.now_playing
                    .as_ref()
                    .is_some_and(|t| t.narration.is_some())
            {
                player.play_upcoming(
                    s.upcoming
                        .iter()
                        .position(|u| u.track.narration.is_none())?,
                );
            } else if target.is_empty() {
                player.next();
            } else {
                let i = s.upcoming.iter().position(|n| n.track.uri == target)?;
                player.play_upcoming(i);
            }
        }
        "skip_prev" | "skip_to_prev_track" => player.previous(),
        "set_shuffling_context" => player.set_shuffle(c["value"].as_bool()?),
        "set_repeating_track" | "set_repeating_context" => {
            let mode = if endpoint == "set_repeating_track" {
                RepeatMode::Track
            } else {
                RepeatMode::Context
            };
            if c["value"].as_bool()? {
                player.set_repeat(mode);
            } else if s.repeat == mode {
                player.set_repeat(RepeatMode::Off);
            }
        }
        "set_options" => {
            options(c, player).then_some(())?;
        }
        "add_to_queue" | "play_as_next_in_queue" => {
            let uri = text(&c["track"]["uri"]);
            if !item(uri) {
                return None;
            }
            let t = match jobs.fetch(&Route::item(uri)).await.ok()? {
                Page::Track(t) => t,
                Page::Episode(e) => e.as_track(),
                _ => return None,
            };
            if endpoint == "play_as_next_in_queue" {
                player.play_next(t);
            } else {
                player.add_to_queue(t);
            }
        }
        _ => return None,
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const URI: &str = "spotify:track:3zOYmiNOuyDL0ClxJcEJ0T";

    #[test]
    fn select_duplicate_by_uid() {
        let track = Track {
            uri: URI.into(),
            playable: true,
            duration_ms: 90000,
            ..Default::default()
        };
        let page = Page::List(PlaylistPage {
            tracks: vec![track.clone(), track],
            uids: vec!["a".into(), "b".into()],
            ..Default::default()
        });
        let sel = Selection::play(
            &json!({"options":{"skip_to":{"track_uri":URI,"track_uid":"b"},"seek_to":4120}}),
        );
        assert!(matches!(
            sel.select(&page),
            Some(PlayerCommand::Transfer {
                index: 1,
                position_ms: 4120,
                paused: false,
                ..
            })
        ));
    }

    #[test]
    fn a_whole_album_starts_with_a_song_that_plays() {
        let track = |playable| Track { uri: URI.into(), playable, duration_ms: 90000, ..Default::default() };
        let page = Page::List(PlaylistPage { tracks: vec![track(false), track(true)], ..Default::default() });
        let album = "spotify:album:3zOYmiNOuyDL0ClxJcEJ0T";
        let index = |c: Value| match Selection::play(&c).select(&page) {
            Some(PlayerCommand::Transfer { index, .. }) => Some(index),
            _ => None,
        };
        assert_eq!(index(json!({"context":{"uri":album}})), Some(1));
        assert_eq!(index(json!({"context":{"uri":album},"options":{"skip_to":{"track_index":0}}})), None, "this one was asked for");
    }

    #[test]
    fn the_log_does_not_tell_what_is_played() {
        let c = json!({"endpoint":"play","context":{"uri":"spotify:album:secret","pages":[{"tracks":[{"uri":URI}]}]},"options":{"skip_to":{"track_uri":URI}}});
        assert_eq!(shape(&c), "play context=album pages=1 tracks=1 skip=track_uri track=track options=skip_to");
        assert_eq!(shape(&json!({})), " context=none pages=0 tracks=0 skip= track=none options=");
    }

    /// The address of a song with this number.
    fn uri(n: usize) -> String {
        format!("spotify:track:{n:022}")
    }

    #[test]
    fn songs_from_an_outside_app_are_told_apart() {
        let play = |context: &str| json!({"endpoint":"play","context":{"uri":context,"pages":[{"tracks":[{"uri":URI}]}]}});
        assert!(from_an_app(&play("spotify:web-api:1234")) && from_an_app(&play("spotify:webapi")));
        // Another Spotify that plays a list here, or moves the music here, means this device.
        for context in ["spotify:playlist:3zOYmiNOuyDL0ClxJcEJ0T", URI, ""] {
            assert!(!from_an_app(&play(context)), "{context}");
        }
        for endpoint in ["transfer", "pause", "resume", "add_to_queue"] {
            assert!(!from_an_app(&json!({"endpoint":endpoint,"context":{"uri":"spotify:web-api:1234"}})), "{endpoint}");
        }
    }

    #[test]
    fn a_transfer_tells_what_comes_next() {
        let mut data = TransferState::new();
        data.playback.mut_or_insert_default().current_track.mut_or_insert_default().uri = uri(2);
        let track = |uri: String| ContextTrack { uri, ..Default::default() };
        data.queue.mut_or_insert_default().tracks = vec![track(uri(9))];
        data.current_session.mut_or_insert_default().context.mut_or_insert_default().pages =
            vec![ContextPage { tracks: vec![track(uri(1)), track(uri(2)), track(uri(3)), track("spotify:local:x".into()), track(uri(4))], ..Default::default() }];
        let c = json!({"data":STANDARD.encode(data.write_to_bytes().unwrap())});
        let sel = Selection::transfer(&c, 1).unwrap();
        assert_eq!(sel.next, [uri(3), uri(4)]);
        assert_eq!(sel.upcoming(None), [uri(9), uri(3), uri(4)]);

        // What Connect tells comes first, if it is of this song.
        let next = |n| connect_track(uri(n));
        let mut cluster = ClusterView::default();
        cluster.player.track = next(2);
        cluster.player.next = vec![next(9), next(5), next(2), next(3)];
        assert_eq!(sel.upcoming(Some(&cluster)), [uri(9), uri(5), uri(3), uri(4)]);
        cluster.player.track = next(1);
        assert_eq!(sel.upcoming(Some(&cluster)), [uri(9), uri(3), uri(4)]);
    }
    fn connect_track(uri: String) -> RemoteTrackView {
        RemoteTrackView { uri, ..Default::default() }
    }

    #[test]
    fn the_rest_of_the_list_follows_a_moved_song() {
        let tracks = (0..6).map(|n| Track { uri: uri(n), playable: true, duration_ms: 90000, ..Default::default() }).collect();
        let page = Page::List(PlaylistPage { tracks, ..Default::default() });
        let rest = |song: usize, options: Value, next: &[String]| {
            let sel = Selection { uri: uri(song), options, ..Default::default() };
            sel.rest(&page, next).into_iter().map(|t| t.uri).collect::<Vec<_>>()
        };
        assert_eq!(rest(3, json!({}), &[]), [uri(4), uri(5)]);
        assert_eq!(rest(5, json!({"repeating_context":false}), &[]), [""; 0]);
        // Starting over, or in any order, the songs from before come too.
        for option in ["repeating_context", "shuffling_context"] {
            assert_eq!(rest(3, json!({option:true}), &[]), [uri(4), uri(5), uri(0), uri(1), uri(2)]);
        }
        // A song from the queue: the list goes on where the other device was in it.
        assert_eq!(rest(8, json!({}), &[uri(9), uri(4)]), [uri(5)]);
        assert_eq!(rest(8, json!({}), &[uri(9)]), [""; 0]);
    }

    #[test]
    fn restore_position_and_pause() {
        let mut data = TransferState::new();
        let p = data.playback.mut_or_insert_default();
        p.current_track.mut_or_insert_default().uri = URI.into();
        p.position_as_of_timestamp = 345;
        p.timestamp = 11000;
        let mut c = json!({"data":STANDARD.encode(data.write_to_bytes().unwrap()),"options":{"restore_paused":"pause"}});
        let sel = Selection::transfer(&c, 12000).unwrap();
        assert!(sel.paused);
        assert_eq!(sel.position, 1345);
        c["options"]["restore_position"] = json!("last_known");
        assert_eq!(Selection::transfer(&c, 12000).unwrap().position, 345);
    }

    #[test]
    fn reject_local_and_malformed_targets() {
        for uri in [
            "spotify:local:Artist:Album:title",
            "https://example.com",
            "spotify:playlist:../../secret",
        ] {
            assert!(route(uri).is_none());
            assert!(!item(uri));
        }
        assert!(Selection::transfer(&json!({"data":"bad!"}), 1).is_none());
        assert_eq!(
            from_gid(&1u128.to_be_bytes()).unwrap(),
            "spotify:track:0000000000000000000001"
        );
    }
}
