//! The weeks of Discover Weekly. Spotify puts new songs into that playlist every Monday, and those
//! of the week before are gone. Fourify keeps each week it sees on this computer, and shows it as
//! a list of its own.

use crate::catalog::{ImageSet, PlaylistPage, Track};
use crate::time_zone::{civil_from_days, days_from_civil};
use crate::user_data::data_dir;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const LIST: &str = "spotify:playlist:";
/// How the address of a kept week begins. The id of the playlist and the day of the week follow.
const WEEK: &str = "fourify:weekly:";
/// What Spotify calls the kind of the playlist.
const FORMAT: &str = "discover-weekly";
/// How the id of everyone's own Discover Weekly begins.
const IDS: &str = "37i9dQZEVXc";
const NAMES: [&str; 2] = ["Discover Weekly", "Haftalık Keşif"];

/// The file of a week.
#[derive(Serialize, Deserialize)]
struct Week {
    title: String,
    #[serde(default)]
    art: ImageSet,
    #[serde(default)]
    color: Option<u32>,
    tracks: Vec<Track>,
}

fn folder() -> PathBuf {
    data_dir().join("weekly")
}

/// Today, in days since 1970.
fn today() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (now.as_secs() / 86_400) as i64
}

/// The days of a week from Monday, which is 0. The first day of 1970 was a Thursday.
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

fn monday(day: i64) -> i64 {
    day - weekday(day)
}

/// A day as `2026-12-28`.
fn written(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The day that `2026-12-28`, or a time of that day, stands for.
fn read_day(s: &str) -> Option<i64> {
    let part = |from: usize, to: usize| s.get(from..to).filter(|p| p.bytes().all(|b| b.is_ascii_digit()))?.parse::<i64>().ok();
    let (y, m, d) = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    let lines = s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-';
    (lines && (1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d))
}

/// The id in the address of a playlist. Nothing but letters and digits, as it names a folder.
fn id(list: &str) -> Option<&str> {
    list.strip_prefix(LIST).filter(|id| plain(id))
}

fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The address of the week that began on `day` of the playlist `list`.
pub fn uri(list: &str, day: &str) -> String {
    format!("{WEEK}{}:{day}", list.strip_prefix(LIST).unwrap_or(list))
}

/// The id of the playlist and the day in the address of a kept week.
fn parts(uri: &str) -> Option<(&str, &str)> {
    let (id, day) = uri.strip_prefix(WEEK)?.split_once(':')?;
    (plain(id) && day.len() == 10 && read_day(day).is_some()).then_some((id, day))
}

/// Whether this is the address of a kept week.
pub fn is_week(uri: &str) -> bool {
    parts(uri).is_some()
}

/// The day a kept week began on, like `2026-12-28`.
pub fn day(uri: &str) -> Option<&str> {
    parts(uri).map(|(_, day)| day)
}

/// The playlist a kept week is of, which has the songs of this week.
pub fn list(uri: &str) -> Option<String> {
    parts(uri).map(|(id, _)| format!("{LIST}{id}"))
}

/// Whether a playlist looks like Discover Weekly from the outside. Others can have its name, so
/// what [`is_weekly`] says of its page counts.
pub fn may_be(uri: &str, title: &str) -> bool {
    id(uri).is_some_and(|id| id.starts_with(IDS) || NAMES.contains(&title))
}

/// Whether this is Discover Weekly, and not a playlist someone made of it.
pub fn is_weekly(page: &PlaylistPage) -> bool {
    page.owner_id.eq_ignore_ascii_case("spotify") && id(&page.uri).is_some() && (page.format == FORMAT || may_be(&page.uri, &page.title))
}

/// Keeps the songs of this week if the page is Discover Weekly, and tells it of the earlier weeks.
pub fn keep(page: &mut PlaylistPage) {
    keep_at(&folder(), page, today())
}

fn keep_at(dir: &Path, page: &mut PlaylistPage, today: i64) {
    if !is_weekly(page) {
        return;
    }
    let Some(id) = id(&page.uri) else { return };
    let dir = dir.join(id);
    let now = save(&dir, page, today);
    let mut weeks = days(&dir);
    weeks.retain(|d| Some(d) != now.as_ref());
    page.weeks = weeks;
}

/// Writes the week into the folder of its playlist, unless it is there. Returns its day.
fn save(dir: &Path, page: &PlaylistPage, today: i64) -> Option<String> {
    let mut songs: Vec<Track> = page.tracks.iter().filter(|t| !t.uri.is_empty() && !t.title.is_empty()).cloned().collect();
    if songs.is_empty() {
        return None;
    }
    let has = |week: &Week, t: &Track| week.tracks.iter().any(|w| w.uri == t.uri);
    if let Some(last) = days(dir).into_iter().next() {
        if read(dir, &last).is_some_and(|week| songs.iter().all(|t| has(&week, t))) {
            return Some(last);
        }
    }
    let day = written(began(&songs, today));
    // Other songs for the same week: those before them stay.
    if let Some(before) = read(dir, &day) {
        let new: Vec<Track> = songs.into_iter().filter(|t| !has(&before, t)).collect();
        songs = before.tracks.into_iter().chain(new).collect();
    }
    let week = Week { title: page.title.clone(), art: page.art.clone(), color: page.color, tracks: songs };
    let file = file(dir, &day);
    let new = file.with_extension("new");
    fs::create_dir_all(dir).ok()?;
    fs::write(&new, serde_json::to_vec(&week).ok()?).ok()?;
    fs::rename(&new, &file).ok()?;
    Some(day)
}

/// The day the songs came into the playlist, or this Monday where Spotify does not tell.
fn began(songs: &[Track], today: i64) -> i64 {
    /// Before Spotify there are only days that stand for none, like the first of 1970.
    const SPOTIFY: i64 = 14_000;
    match songs.iter().filter_map(|t| read_day(&t.added_at)).max().filter(|d| *d > SPOTIFY) {
        // The times are those of Greenwich, where it can still be Sunday when the week begins.
        Some(d) if weekday(d) == 6 => d + 1,
        Some(d) => d,
        None => monday(today),
    }
}

fn file(dir: &Path, day: &str) -> PathBuf {
    dir.join(format!("{day}.json"))
}

fn read(dir: &Path, day: &str) -> Option<Week> {
    serde_json::from_slice(&fs::read(file(dir, day)).ok()?).ok()
}

/// The days of the weeks in the folder of a playlist, the newest first.
fn days(dir: &Path) -> Vec<String> {
    let mut days: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(str::to_owned))
        .filter(|d| d.len() == 10 && read_day(d).is_some())
        .collect();
    days.sort_unstable_by(|a, b| b.cmp(a));
    days
}

/// The page of a kept week.
pub fn load(uri: &str) -> Option<PlaylistPage> {
    load_at(&folder(), uri, today())
}

fn load_at(dir: &Path, uri: &str, today: i64) -> Option<PlaylistPage> {
    let (id, day) = parts(uri)?;
    let dir = dir.join(id);
    let week = read(&dir, day)?;
    let mut weeks = days(&dir);
    // The playlist itself still has the songs of this week.
    let this = written(monday(today));
    weeks.retain(|d| d == day || *d < this);
    Some(PlaylistPage {
        uri: uri.into(),
        title: week.title,
        owner: "Spotify".into(),
        owner_id: "spotify".into(),
        art: week.art,
        color: week.color,
        total_tracks: week.tracks.len() as u64,
        total_ms: week.tracks.iter().map(|t| t.duration_ms).sum(),
        tracks: week.tracks,
        weeks,
        ..Default::default()
    })
}

/// The playlists with a kept week whose songs of this week are not kept yet. Nothing while no week
/// is kept at all.
pub fn behind() -> Option<Vec<String>> {
    behind_at(&folder(), today())
}

fn behind_at(dir: &Path, today: i64) -> Option<Vec<String>> {
    let this = written(monday(today));
    let lists: HashSet<String> = fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.file_name().to_str().filter(|id| plain(id)).map(str::to_owned)).collect();
    let newest: Vec<(String, String)> = lists.into_iter().filter_map(|id| Some((days(&dir.join(&id)).into_iter().next()?, id))).collect();
    (!newest.is_empty()).then(|| newest.into_iter().filter(|(day, _)| *day < this).map(|(_, id)| format!("{LIST}{id}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINE: &str = "spotify:playlist:37i9dQZEVXcAbCdEf012345";

    fn song(n: u32, added_at: &str) -> Track {
        Track { uri: format!("spotify:track:{n}"), title: format!("Song {n}"), duration_ms: 1_000, added_at: added_at.into(), ..Default::default() }
    }
    fn weekly(songs: std::ops::Range<u32>, added_at: &str) -> PlaylistPage {
        PlaylistPage { uri: MINE.into(), title: "Discover Weekly".into(), owner: "Spotify".into(), owner_id: "spotify".into(), format: FORMAT.into(), tracks: songs.map(|n| song(n, added_at)).collect(), ..Default::default() }
    }
    /// An empty folder for a test, gone when it ends.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fourify-weekly-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn on(day: &str) -> i64 {
        read_day(day).unwrap()
    }

    #[test]
    fn weeks_begin_on_monday() {
        assert_eq!(written(monday(on("2026-12-31"))), "2026-12-28");
        assert_eq!(written(monday(on("2026-12-28"))), "2026-12-28");
        assert_eq!(written(monday(on("2027-01-03"))), "2026-12-28");
        assert_eq!(read_day("2026-12-28T00:00:00Z"), read_day("2026-12-28"));
        for wrong in ["", "2026", "2026-13-01", "2026/12/28", "2026-12-00", "ab26-12-28", "2026-12-2ş"] {
            assert_eq!(read_day(wrong), None, "{wrong}");
        }
        // Greenwich can be a day behind, and Spotify can tell no day at all.
        assert_eq!(written(began(&[song(1, "2026-12-27T21:00:00Z")], 0)), "2026-12-28");
        assert_eq!(written(began(&[song(1, "1970-01-01T00:00:00Z")], on("2026-12-31"))), "2026-12-28");
        assert_eq!(written(began(&[song(1, "")], on("2026-12-31"))), "2026-12-28");
    }

    #[test]
    fn the_songs_of_the_week_before_stay() {
        let dir = Dir::new("stay");
        let mut first = weekly(0..30, "2026-12-21T00:00:00Z");
        keep_at(&dir.0, &mut first, on("2026-12-23"));
        assert!(first.weeks.is_empty(), "the week that is there now is no earlier one");
        // The same songs on the next days, or some of them, are no new week.
        let mut again = weekly(0..12, "2026-12-21T00:00:00Z");
        keep_at(&dir.0, &mut again, on("2026-12-28"));
        assert!(again.weeks.is_empty());

        let mut second = weekly(30..60, "2026-12-28T00:00:00Z");
        keep_at(&dir.0, &mut second, on("2026-12-28"));
        assert_eq!(second.weeks, ["2026-12-21"]);

        let old = uri(MINE, &second.weeks[0]);
        let page = load_at(&dir.0, &old, on("2026-12-28")).expect("the week before");
        assert_eq!((page.tracks.len(), page.total_tracks, page.total_ms), (30, 30, 30_000));
        assert_eq!(page.tracks[29].uri, "spotify:track:29");
        assert_eq!((page.uri.as_str(), page.title.as_str(), page.owner.as_str()), (old.as_str(), "Discover Weekly", "Spotify"));
        assert_eq!(page.weeks, ["2026-12-21"], "this week is in the playlist itself");
        // A week later both are earlier ones, also while nobody opened the playlist.
        assert_eq!(load_at(&dir.0, &old, on("2027-01-05")).unwrap().weeks, ["2026-12-28", "2026-12-21"]);
        assert!(load_at(&dir.0, &uri(MINE, "2026-12-14"), on("2026-12-28")).is_none());
    }

    #[test]
    fn a_second_mix_of_a_week_takes_no_song_away() {
        let dir = Dir::new("mix");
        keep_at(&dir.0, &mut weekly(0..30, ""), on("2026-12-29"));
        let mut other = weekly(20..50, "");
        keep_at(&dir.0, &mut other, on("2026-12-30"));
        assert!(other.weeks.is_empty());
        let page = load_at(&dir.0, &uri(MINE, "2026-12-28"), on("2026-12-30")).unwrap();
        let songs: Vec<String> = page.tracks.into_iter().map(|t| t.uri).collect();
        assert_eq!(songs, (0..50).map(|n| format!("spotify:track:{n}")).collect::<Vec<_>>());
    }

    #[test]
    fn only_discover_weekly_is_kept() {
        let dir = Dir::new("only");
        let page = |change: &dyn Fn(&mut PlaylistPage)| {
            let mut p = weekly(0..3, "");
            change(&mut p);
            p
        };
        assert!(is_weekly(&page(&|_| ())));
        assert!(is_weekly(&page(&|p| p.uri = "spotify:playlist:0new".into())), "by its kind alone");
        assert!(is_weekly(&page(&|p| (p.format, p.title) = (String::new(), "Mixtape".into()))), "by its id alone");
        assert!(is_weekly(&page(&|p| (p.format, p.uri, p.title, p.owner_id) = (String::new(), "spotify:playlist:0new".into(), "Haftalık Keşif".into(), "Spotify".into()))), "by its name alone");
        assert!(!is_weekly(&page(&|p| p.owner_id = "ada".into())), "someone's own copy");
        assert!(!is_weekly(&page(&|p| (p.format, p.uri) = ("release-radar".into(), "spotify:album:37i9dQZEVXc1".into()))));
        let mut radar = page(&|p| (p.format, p.uri, p.title) = ("release-radar".into(), "spotify:playlist:37i9dQZEVXbAb".into(), "Release Radar".into()));
        keep_at(&dir.0, &mut radar, on("2026-12-30"));
        keep_at(&dir.0, &mut page(&|p| p.tracks.clear()), on("2026-12-30"));
        assert!(!dir.0.exists(), "nothing was written");
    }

    #[test]
    fn lists_that_missed_the_monday_are_told() {
        let dir = Dir::new("behind");
        assert_eq!(behind_at(&dir.0, on("2026-12-30")), None);
        keep_at(&dir.0, &mut weekly(0..30, "2026-12-21T00:00:00Z"), on("2026-12-22"));
        assert_eq!(behind_at(&dir.0, on("2026-12-27")), Some(vec![]));
        assert_eq!(behind_at(&dir.0, on("2026-12-28")), Some(vec![MINE.to_string()]));
        keep_at(&dir.0, &mut weekly(30..60, "2026-12-28T00:00:00Z"), on("2026-12-28"));
        assert_eq!(behind_at(&dir.0, on("2026-12-28")), Some(vec![]));
    }

    #[test]
    fn an_address_leads_only_to_kept_weeks() {
        let week = uri(MINE, "2026-12-21");
        assert_eq!(week, "fourify:weekly:37i9dQZEVXcAbCdEf012345:2026-12-21");
        assert!(is_week(&week));
        assert_eq!((day(&week), list(&week).as_deref()), (Some("2026-12-21"), Some(MINE)));
        for wrong in [MINE, "fourify:weekly:", "fourify:weekly:abc", "fourify:weekly:..:2026-12-21", "fourify:weekly:a/b:2026-12-21", "fourify:weekly:abc:2026-12-21/../x", "fourify:weekly:abc:..\\..\\x.y"] {
            assert!(!is_week(wrong), "{wrong}");
            assert!(list(wrong).is_none() && day(wrong).is_none());
        }
    }
}
