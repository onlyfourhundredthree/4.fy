//! YouTube Music, without an account.
//!
//! - What is on it (search, home, albums, playlists) comes from the web API of music.youtube.com,
//!   see [`innertube`].
//! - Where the audio of a track is comes from yt-dlp on the desktop, see [`ytdlp`]. Fourify does
//!   not ship it: it is downloaded from its GitHub releases the first time a track is played.
//!   On Android, which has no Python for yt-dlp, YouTube is asked directly, see [`native`].
//! - The audio itself is an HLS playlist of AAC segments, see [`hls`]. They are joined into one
//!   ADTS stream, which the player decodes like any other download and keeps in the audio cache.
//!
//! Tracks are `ytm:<video id>`. Albums, playlists and artists are `ytm:album:<id>`,
//! `ytm:playlist:<id>` and `ytm:artist:<id>`.

pub mod hls;
pub mod innertube;
pub mod native;
pub mod ytdlp;

use crate::cache::AudioCache;
use crate::catalog::Track;
use crate::client::ApiClient;
use crate::error::SpotifyError;
use rustify_audio::GrowingAudio;
use std::sync::{Arc, Mutex};

pub const PREFIX: &str = "ytm:";
/// The chip of the home page that shows YouTube Music instead of Spotify.
pub const HOME: &str = "ytm";

/// Whether its songs play here. They play on every platform: Android has no Python for yt-dlp,
/// so there the audio address is asked of YouTube directly, see [`native`].
pub const PLAYS: bool = true;

/// The format of YouTube audio in the player and the audio cache: AAC in ADTS frames.
pub const FORMAT: u32 = 102;

/// The video id of a track, which has 11 letters, digits, `-` or `_`.
pub fn video_id(uri: &str) -> Option<&str> {
    let id = uri.strip_prefix(PREFIX)?;
    valid_video_id(id).then_some(id)
}

pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `uri` is a YouTube Music track.
pub fn is_track(uri: &str) -> bool {
    video_id(uri).is_some()
}

/// Whether `uri` belongs to YouTube Music: a track, an album, a playlist or an artist.
pub fn is_uri(uri: &str) -> bool {
    uri.starts_with(PREFIX)
}

pub fn track_uri(video_id: &str) -> String {
    format!("{PREFIX}{video_id}")
}

/// The length of a track once its audio was looked up, for rows that did not say it.
pub fn known_duration(uri: &str) -> Option<u64> {
    ytdlp::duration_ms(video_id(uri)?)
}

/// Tracks of the pages shown before, for what needs their names and length later (lyrics).
static KNOWN: Mutex<Vec<Track>> = Mutex::new(Vec::new());
const MAX_KNOWN: usize = 2000;

/// Keeps the tracks that say who made them and how long they are.
pub fn remember(tracks: &[Track]) {
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    for t in tracks.iter().filter(|t| is_track(&t.uri) && t.duration_ms > 0 && !t.artist_names.is_empty()) {
        known.retain(|k| k.uri != t.uri);
        known.push(t.clone());
    }
    let over = known.len().saturating_sub(MAX_KNOWN);
    known.drain(..over);
}

pub fn known_track(uri: &str) -> Option<Track> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().find(|t| t.uri == uri).cloned()
}

/// What a container URI is, and its id on YouTube Music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Album,
    Playlist,
    Artist,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Album => "album",
            Kind::Playlist => "playlist",
            Kind::Artist => "artist",
        }
    }

    pub fn uri(self, browse_id: &str) -> String {
        format!("{PREFIX}{}:{browse_id}", self.word())
    }
}

/// The kind and browse id of `ytm:album:…`, `ytm:playlist:…` or `ytm:artist:…`.
pub fn container(uri: &str) -> Option<(Kind, &str)> {
    let rest = uri.strip_prefix(PREFIX)?;
    let (word, id) = rest.split_once(':')?;
    let kind = [Kind::Album, Kind::Playlist, Kind::Artist].into_iter().find(|k| k.word() == word)?;
    let fits = !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    fits.then_some((kind, id))
}

/// The page of a track, an album or a playlist on music.youtube.com.
pub fn web_link(uri: &str) -> Option<String> {
    if let Some(id) = video_id(uri) {
        return Some(format!("https://music.youtube.com/watch?v={id}"));
    }
    Some(match container(uri)? {
        (Kind::Playlist, id) => format!("https://music.youtube.com/playlist?list={}", id.strip_prefix("VL").unwrap_or(id)),
        (Kind::Album | Kind::Artist, id) => format!("https://music.youtube.com/browse/{id}"),
    })
}

/// A link to music.youtube.com or youtube.com as a URI: a track, an album or a playlist.
pub fn from_link(link: &str) -> Option<String> {
    let rest = link.trim().strip_prefix("https://").or_else(|| link.trim().strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.strip_prefix("www.").unwrap_or(host);
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let query = query.split('#').next().unwrap_or("");
    let param = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).filter(|v| !v.is_empty());
    let uri = match (host, path.trim_end_matches('/')) {
        ("youtu.be", id) => track_uri(id),
        ("music.youtube.com" | "youtube.com" | "m.youtube.com", "watch") => track_uri(param("v")?),
        ("music.youtube.com" | "youtube.com", "playlist") => Kind::Playlist.uri(&format!("VL{}", param("list")?)),
        ("music.youtube.com", browse) => {
            let id = browse.strip_prefix("browse/")?;
            match id {
                _ if id.starts_with("MPREb") => Kind::Album.uri(id),
                _ if id.starts_with("VL") => Kind::Playlist.uri(id),
                _ => return None,
            }
        }
        _ => return None,
    };
    (is_track(&uri) || container(&uri).is_some()).then_some(uri)
}

/// Ends the readers of a download that is dropped halfway.
struct FailOnDrop(Arc<GrowingAudio>);

impl Drop for FailOnDrop {
    fn drop(&mut self) {
        self.0.fail("download cancelled");
    }
}

fn other(message: impl Into<String>) -> SpotifyError {
    SpotifyError::Io(std::io::Error::other(message.into()))
}

/// The address of a stream has run out, or YouTube wants a new one.
fn refused(e: &SpotifyError) -> bool {
    matches!(e, SpotifyError::Status { status: 403 | 410, .. })
}

/// Downloads the audio of a track into the cache under `uri`, and hands it to `ready` as soon as
/// it starts, so playback begins with the first segment.
pub async fn stream_audio<R: FnOnce(u32, Arc<GrowingAudio>)>(
    api: &ApiClient,
    uri: &str,
    cache: Option<&AudioCache>,
    ready: R,
) -> Result<(), SpotifyError> {
    let id = video_id(uri).ok_or_else(|| other("not a YouTube Music track"))?;
    let (mut source, mut segments) = playlist(api, id).await?;
    let entry = cache.and_then(|c| c.begin(uri, FORMAT).ok());
    let audio = match entry.as_ref().and_then(|e| e.file().ok()) {
        Some(file) => GrowingAudio::in_file(file),
        None => GrowingAudio::in_memory(),
    };
    let guard = FailOnDrop(audio.clone());
    ready(FORMAT, audio.clone());
    let mut renewed = false;
    let mut next = 0;
    let mut started = false;
    while next < segments.len() {
        match hls::segment(api, &segments[next], &source.headers).await {
            Ok(bytes) => {
                let body = hls::strip_id3(&bytes);
                if !started && !body.is_empty() {
                    if !hls::is_adts(body) {
                        let e = other("YouTube sent audio in a format Fourify cannot play");
                        audio.fail(e.to_string());
                        return Err(e);
                    }
                    started = true;
                }
                audio.push(body)?;
                next += 1;
            }
            // Addresses stay valid for hours, but YouTube can take one back earlier.
            Err(e) if refused(&e) && !renewed => {
                renewed = true;
                ytdlp::forget(id);
                let fresh = match playlist(api, id).await {
                    Ok(fresh) => fresh,
                    Err(e) => {
                        audio.fail(e.to_string());
                        return Err(e);
                    }
                };
                if fresh.1.len() != segments.len() {
                    let e = other("YouTube changed the stream while it was playing");
                    audio.fail(e.to_string());
                    return Err(e);
                }
                (source, segments) = fresh;
            }
            Err(e) => {
                audio.fail(e.to_string());
                return Err(e);
            }
        }
    }
    if !started {
        let e = other("YouTube sent no audio");
        audio.fail(e.to_string());
        return Err(e);
    }
    audio.finish();
    drop(guard);
    if let Some(entry) = entry {
        let _ = entry.commit();
    }
    Ok(())
}

/// The stream of a track and its segments. An address that no longer works is asked for again.
async fn playlist(api: &ApiClient, id: &str) -> Result<(ytdlp::Source, Vec<String>), SpotifyError> {
    let source = ytdlp::resolve(id).await?;
    match hls::segments(api, &source.url, &source.headers).await {
        Ok(segments) => Ok((source, segments)),
        Err(e) if refused(&e) => {
            ytdlp::forget(id);
            let source = ytdlp::resolve(id).await?;
            let segments = hls::segments(api, &source.url, &source.headers).await?;
            Ok((source, segments))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Searches, opens the home page and an album, and plays the first song found, all for real.
    /// It downloads yt-dlp into the data folder, so run it with `LOCALAPPDATA` (or `HOME`)
    /// pointing somewhere else: `cargo test -p rustify-core youtube -- --ignored`.
    #[tokio::test]
    #[ignore = "needs the network, downloads yt-dlp"]
    async fn music_comes_from_youtube() {
        let found = innertube::search("Sezen Aksu Gidiyorum").await.unwrap();
        let first = found.first().expect("search results");
        eprintln!("{} - {} ({} ms) {:?}", first.artist_names, first.title, first.duration_ms, first.album);
        let home = innertube::home().await.unwrap();
        for section in &home.sections {
            eprintln!("shelf {:?}: {} cards", section.title, section.cards.len());
        }
        if let Some(album) = &first.album {
            let page = innertube::album(&album.uri).await.unwrap();
            eprintln!("album {:?} {} {}: {} tracks", page.title, page.artist_names, page.year, page.tracks.len());
            assert!(!page.tracks.is_empty());
        }
        let list = home.sections.iter().flat_map(|s| &s.cards).find(|c| c.uri.starts_with("ytm:playlist:"));
        if let Some(list) = list {
            let page = innertube::playlist(&list.uri).await.unwrap();
            eprintln!("playlist {:?}: {} tracks, {} ms", page.title, page.tracks.len(), page.total_ms);
            assert!(!page.tracks.is_empty());
        }
        // A track no page showed comes from the player queue of the site.
        let unseen = innertube::track("ytm:dQw4w9WgXcQ").await.unwrap();
        eprintln!("unseen: {} - {} ({} ms)", unseen.artist_names, unseen.title, unseen.duration_ms);
        assert!(!unseen.title.is_empty() && unseen.duration_ms > 0);
        let words = crate::lyrics::load_youtube_lyrics(&ApiClient::new("unused"), &first.uri).await.unwrap();
        eprintln!("lyrics: {} lines, {}", words.lines.len(), words.sync_type);
        assert!(!words.lines.is_empty());

        let started = std::time::Instant::now();
        let mut got = None;
        stream_audio(&ApiClient::new("unused"), &first.uri, None, |format, audio| got = Some((format, audio))).await.unwrap();
        let (format, audio) = got.unwrap();
        assert!(format == FORMAT && audio.is_complete());
        let data = audio.to_vec().unwrap();
        eprintln!("{} bytes in {:?}", data.len(), started.elapsed());
        let decoded = rustify_audio::decode_file_bytes(data, "aac").unwrap();
        let seconds = decoded.samples.len() as f64 / decoded.channels as f64 / decoded.sample_rate as f64;
        let known = known_duration(&first.uri).unwrap() as f64 / 1000.;
        eprintln!("{seconds:.1} s of audio at {} Hz, YouTube says {known:.1} s", decoded.sample_rate);
        assert!((seconds - known).abs() < 3., "{seconds} vs {known}");
    }

    /// A song that is only a video someone uploaded: found by its whole title, and by its link.
    /// `cargo test -p rustify-core uploaded -- --ignored`
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn a_song_someone_uploaded_is_found() {
        // Before the search, which would leave the track known.
        let uri = from_link("https://music.youtube.com/watch?v=bLmX-J31Tn8").unwrap();
        let t = innertube::track(&uri).await.unwrap();
        eprintln!("link: {} - {} ({} ms)", t.artist_names, t.title, t.duration_ms);
        assert!(!t.title.is_empty() && t.duration_ms > 0);
        let found = innertube::search("yarın olmaz bugün, yarım olmaz bütün").await.unwrap();
        eprintln!("{} found, first {} - {}", found.len(), found[0].artist_names, found[0].title);
        assert_eq!(found[0].uri, uri);
    }

    #[test]
    fn uris() {
        assert_eq!(video_id("ytm:5cLimFRY88U"), Some("5cLimFRY88U"));
        assert_eq!(track_uri("5cLimFRY88U"), "ytm:5cLimFRY88U");
        for bad in ["ytm:5cLimFRY88", "ytm:5cLimFRY88U1", "ytm:5cLim/RY88U", "spotify:track:5cLimFRY88U", "ytm:album:MPREb_4fHYz"] {
            assert!(!is_track(bad), "{bad}");
        }
        assert!(is_uri("ytm:album:MPREb_4fHYzPoio74") && !is_uri("spotify:album:x"));
        assert_eq!(container("ytm:album:MPREb_4fHYzPoio74"), Some((Kind::Album, "MPREb_4fHYzPoio74")));
        assert_eq!(container(&Kind::Playlist.uri("VLRDTMAK5uy")), Some((Kind::Playlist, "VLRDTMAK5uy")));
        assert_eq!(container("ytm:artist:UC1"), Some((Kind::Artist, "UC1")));
        for bad in ["ytm:5cLimFRY88U", "ytm:album:", "ytm:album:a/b", "ytm:song:x", "spotify:album:x"] {
            assert_eq!(container(bad), None, "{bad}");
        }
    }

    #[test]
    fn links_to_the_site() {
        for (link, uri) in [
            ("https://music.youtube.com/watch?v=5cLimFRY88U&list=RDAMVM5cLimFRY88U", "ytm:5cLimFRY88U"),
            ("https://www.youtube.com/watch?v=5cLimFRY88U", "ytm:5cLimFRY88U"),
            ("https://youtu.be/5cLimFRY88U", "ytm:5cLimFRY88U"),
            ("https://music.youtube.com/playlist?list=RDTMAK5uy_lr0LWzGrq6FU9GIxWvFHTRPQD2LHMqlFA", "ytm:playlist:VLRDTMAK5uy_lr0LWzGrq6FU9GIxWvFHTRPQD2LHMqlFA"),
            ("https://music.youtube.com/browse/MPREb_4fHYzPoio74", "ytm:album:MPREb_4fHYzPoio74"),
        ] {
            assert_eq!(from_link(link).as_deref(), Some(uri), "{link}");
        }
        for bad in ["https://music.youtube.com/watch?v=short", "https://music.youtube.com/browse/UC123", "https://open.spotify.com/track/x", "ytm:5cLimFRY88U", "https://music.youtube.com/watch?v=5cLim%2FRY88"] {
            assert_eq!(from_link(bad), None, "{bad}");
        }
        assert_eq!(web_link("ytm:5cLimFRY88U").as_deref(), Some("https://music.youtube.com/watch?v=5cLimFRY88U"));
        assert_eq!(web_link("ytm:playlist:VLRDTMAK5uy").as_deref(), Some("https://music.youtube.com/playlist?list=RDTMAK5uy"));
        assert_eq!(web_link("ytm:album:MPREb_1").as_deref(), Some("https://music.youtube.com/browse/MPREb_1"));
        assert_eq!(web_link("spotify:track:x"), None);
    }
}
