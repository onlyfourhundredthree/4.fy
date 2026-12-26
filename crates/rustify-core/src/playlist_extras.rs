//! Songs that Spotify cannot hold, of this computer or of YouTube Music, added to a playlist in
//! Fourify. They are kept here, and shown after the songs of the playlist on this computer only:
//! Spotify hears nothing of them.

use crate::catalog::{PlaylistPage, Track};
use crate::error::SpotifyError;
use crate::local_files::{self, LocalFile};
use crate::user_data::data_dir;
use crate::youtube;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// How the row of an added song begins, in place of the row id Spotify gives its own.
pub const UID: &str = "fourify:extra:";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Extra {
    pub id: String,
    /// ISO time it was added.
    pub added_at: String,
    /// The song as it was when it was added. A song of this computer is shown as it is now.
    pub track: Track,
}

/// The added songs of each playlist, by its uri.
pub type Lists = BTreeMap<String, Vec<Extra>>;

pub fn path() -> PathBuf {
    data_dir().join("playlist_extras.json")
}

/// Whether a song goes into a playlist through Fourify, rather than through Spotify.
pub fn can_hold(track_uri: &str) -> bool {
    local_files::is_local_uri(track_uri) || youtube::is_track(track_uri)
}

/// Whether the playlist can have songs added here: one of Spotify's.
pub fn applies(list_uri: &str) -> bool {
    list_uri.starts_with("spotify:playlist:")
}

/// Whether the row id is one of an added song.
pub fn is_extra(uid: &str) -> bool {
    uid.starts_with(UID)
}

pub fn load() -> Lists {
    load_from(&path())
}

pub fn load_from(path: &Path) -> Lists {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Reads the lists, changes them and saves them, with another Fourify waiting meanwhile. Lists that
/// cannot be read are an error, as saving would lose them; damaged ones are copied first.
fn change_at<T>(path: &Path, change: impl FnOnce(&mut Lists) -> T) -> Result<T, SpotifyError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock = fs::File::create(path.with_extension("lock"))?;
    let _ = lock.lock();
    let mut lists: Lists = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).or_else(|_| fs::write(path.with_extension("json.bak"), &bytes).map(|_| Lists::new()))?,
        Err(e) if e.kind() == ErrorKind::NotFound => Lists::new(),
        Err(e) => return Err(e.into()),
    };
    let done = change(&mut lists);
    lists.retain(|_, songs| !songs.is_empty());
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&lists)?)?;
    fs::rename(&tmp, path)?;
    Ok(done)
}

fn new_id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:x}{:04x}", now.as_micros(), COUNT.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

/// Adds a song at the end of the playlist's added songs. `added_at` is an ISO time.
pub fn add(list: &str, track: &Track, added_at: &str) -> Result<Extra, SpotifyError> {
    add_at(&path(), list, track, added_at)
}

fn add_at(path: &Path, list: &str, track: &Track, added_at: &str) -> Result<Extra, SpotifyError> {
    let extra = Extra {
        id: new_id(),
        added_at: added_at.to_owned(),
        track: Track { added_at: String::new(), narration: None, ..track.clone() },
    };
    change_at(path, |lists| lists.entry(list.to_owned()).or_default().push(extra.clone()))?;
    Ok(extra)
}

/// Takes the added song with row id `uid` from the playlist. `false` when it was not there.
pub fn remove(list: &str, uid: &str) -> Result<bool, SpotifyError> {
    remove_at(&path(), list, uid)
}

fn remove_at(path: &Path, list: &str, uid: &str) -> Result<bool, SpotifyError> {
    let Some(id) = uid.strip_prefix(UID) else { return Ok(false) };
    change_at(path, |lists| {
        let Some(songs) = lists.get_mut(list) else { return false };
        let before = songs.len();
        songs.retain(|e| e.id != id);
        songs.len() != before
    })
}

/// Takes songs out of every playlist, as when they are no longer on this computer.
pub fn forget(track_uris: &[String]) -> Result<(), SpotifyError> {
    change_at(&path(), |lists| lists.values_mut().for_each(|songs| songs.retain(|e| !track_uris.contains(&e.track.uri))))
}

/// Puts the added songs after those of the playlist, from the saved lists.
pub fn merge(page: &mut PlaylistPage) {
    if applies(&page.uri) {
        let lists = load();
        let local = if lists.get(&page.uri).is_some_and(|s| s.iter().any(|e| local_files::is_local_uri(&e.track.uri))) {
            local_files::load_registry()
        } else {
            Vec::new()
        };
        merge_with(page, &lists, &local)
    }
}

/// Puts the added songs of `lists` after those of the playlist. What was put there before is taken
/// away first, so the page may come here again. A song of this computer is shown as `local` has it,
/// and one that is no longer there cannot be played.
pub fn merge_with(page: &mut PlaylistPage, lists: &Lists, local: &[LocalFile]) {
    if !applies(&page.uri) {
        return;
    }
    // Rows without ids, from loads that do not give them, still line up with their songs.
    page.uids.resize(page.tracks.len(), String::new());
    let (mut tracks, mut uids) = (Vec::with_capacity(page.tracks.len()), Vec::with_capacity(page.tracks.len()));
    for (t, uid) in std::mem::take(&mut page.tracks).into_iter().zip(std::mem::take(&mut page.uids)) {
        // Spotify's playlists hold neither, so such a song came from here.
        if is_extra(&uid) || can_hold(&t.uri) {
            page.total_tracks = page.total_tracks.saturating_sub(1);
            page.total_ms = page.total_ms.saturating_sub(t.duration_ms);
            continue;
        }
        tracks.push(t);
        uids.push(uid);
    }
    for e in lists.get(&page.uri).into_iter().flatten() {
        let mut t = if local_files::is_local_uri(&e.track.uri) {
            local.iter().find(|f| f.uri == e.track.uri).map_or_else(|| Track { playable: false, ..e.track.clone() }, LocalFile::as_track)
        } else {
            e.track.clone()
        };
        t.added_at = e.added_at.clone();
        page.total_tracks += 1;
        page.total_ms += t.duration_ms;
        tracks.push(t);
        uids.push(format!("{UID}{}", e.id));
    }
    page.tracks = tracks;
    page.uids = uids;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(uri: &str, ms: u64) -> Track {
        Track { uri: uri.into(), title: uri.into(), duration_ms: ms, playable: true, ..Default::default() }
    }

    #[test]
    fn added_songs_come_after_the_playlist_and_only_once() {
        let dir = std::env::temp_dir().join(format!("rustify-extras-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("playlist_extras.json");
        let list = "spotify:playlist:abc";
        let yt = add_at(&path, list, &song("ytm:dQw4w9WgXcQ", 1_000), "2026-12-27T10:00:00Z").unwrap();
        let mine = add_at(&path, list, &song("spotify:local:Me:Album:Mine:2000", 2_000), "2026-12-27T11:00:00Z").unwrap();
        add_at(&path, "spotify:playlist:other", &song("ytm:aaaaaaaaaaa", 5), "").unwrap();
        assert_ne!(yt.id, mine.id);

        let mut page = PlaylistPage {
            uri: list.into(),
            tracks: vec![song("spotify:track:1", 100), song("spotify:track:2", 200)],
            uids: vec!["u1".into(), "u2".into()],
            total_tracks: 2,
            total_ms: 300,
            ..Default::default()
        };
        let lists = load_from(&path);
        let file = LocalFile {
            uri: "spotify:local:Me:Album:Mine:2000".into(),
            path: "C:/music/Mine.mp3".into(),
            title: "Mine, retagged".into(),
            artist: "Me".into(),
            album: "Album".into(),
            duration_ms: 2_000,
            playable: true,
            disk: None,
        };
        merge_with(&mut page, &lists, std::slice::from_ref(&file));
        let uris: Vec<_> = page.tracks.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(uris, ["spotify:track:1", "spotify:track:2", "ytm:dQw4w9WgXcQ", "spotify:local:Me:Album:Mine:2000"]);
        assert_eq!(page.uids[2], format!("{UID}{}", yt.id));
        assert_eq!((page.total_tracks, page.total_ms), (4, 3_300));
        assert_eq!(page.tracks[3].title, "Mine, retagged", "as it is now");
        assert_eq!(page.tracks[3].added_at, "2026-12-27T11:00:00Z");

        // Again, as after a song of Spotify was added in the meantime: nothing comes twice.
        page.tracks.push(song("spotify:track:3", 300));
        page.uids.push(String::new());
        page.total_tracks += 1;
        page.total_ms += 300;
        merge_with(&mut page, &lists, &[]);
        let uris: Vec<_> = page.tracks.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(uris, ["spotify:track:1", "spotify:track:2", "spotify:track:3", "ytm:dQw4w9WgXcQ", "spotify:local:Me:Album:Mine:2000"]);
        assert_eq!((page.total_tracks, page.total_ms, page.uids.len()), (5, 3_600, 5));
        assert!(!page.tracks[4].playable, "no longer on this computer");

        // A page without row ids, as an offline copy is, still lines up.
        let mut offline = PlaylistPage { uri: list.into(), tracks: vec![song("spotify:track:1", 100)], ..Default::default() };
        merge_with(&mut offline, &lists, &[]);
        assert_eq!((offline.tracks.len(), offline.uids.len(), offline.uids[0].as_str()), (3, 3, ""));

        // Albums and lists of YouTube Music are left as they are.
        let mut youtube = PlaylistPage { uri: "ytm:playlist:PL1".into(), tracks: vec![song("ytm:dQw4w9WgXcQ", 1)], ..Default::default() };
        merge_with(&mut youtube, &lists, &[]);
        assert_eq!(youtube.tracks.len(), 1);

        assert!(remove_at(&path, list, &format!("{UID}{}", yt.id)).unwrap());
        assert!(!remove_at(&path, list, &format!("{UID}{}", yt.id)).unwrap(), "gone already");
        assert!(!remove_at(&path, list, "u1").unwrap(), "a row of Spotify is not one of these");
        let lists = load_from(&path);
        assert_eq!(lists[list].len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn songs_that_spotify_has_go_through_spotify() {
        assert!(can_hold("spotify:local:a:b:c:1") && can_hold("ytm:dQw4w9WgXcQ"));
        assert!(!can_hold("spotify:track:4uLU6hMCjMI75M1A2tKUQC") && !can_hold("spotify:episode:x"));
        assert!(applies("spotify:playlist:abc") && !applies("spotify:collection:tracks") && !applies("ytm:playlist:PL1"));
    }

    #[test]
    fn damaged_lists_are_kept_aside() {
        let dir = std::env::temp_dir().join(format!("rustify-extras-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("playlist_extras.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "{").unwrap();
        add_at(&path, "spotify:playlist:abc", &song("ytm:dQw4w9WgXcQ", 1), "").unwrap();
        assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), b"{");
        assert_eq!(load_from(&path)["spotify:playlist:abc"].len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
