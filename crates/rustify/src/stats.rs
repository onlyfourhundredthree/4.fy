//! What was heard on this computer, for the summaries of a day, a week, a month and a year, like
//! the yearly one of Spotify. They also have what Spotify never hears of: the songs of YouTube
//! Music and the files of this computer.
//!
//! A song counts once it was heard for 30 seconds, or for half of a shorter one, as Spotify counts
//! it. Each play is a line in the file of its month in `stats/`. Nothing of it leaves this
//! computer but encrypted, for the other devices of the account (see [`crate::sync`]).
use super::*;
use rust_glass::context::Sense;
use serde::{Deserialize, Serialize};
use std::fs;
use std::hash::Hash;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub(crate) const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
/// The longest time between two looks at the player that counts as heard. More is a computer
/// that slept, or a Fourify that was stuck.
const STEP: u64 = 5_000;
const MONTHS: [&str; 12] = [
    "January|month",
    "February|month",
    "March|month",
    "April|month",
    "May|month",
    "June|month",
    "July|month",
    "August|month",
    "September|month",
    "October|month",
    "November|month",
    "December|month",
];
pub(crate) const WEEKDAYS: [&str; 7] = ["Mon|weekday", "Tue|weekday", "Wed|weekday", "Thu|weekday", "Fri|weekday", "Sat|weekday", "Sun|weekday"];

/// How a play ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ending {
    /// The song was heard to its end.
    Done,
    /// Another song took its place before that.
    Skip,
    /// It stopped there: Fourify closed, or the song began again.
    Stop,
    /// Not known, as of the plays kept before this was, and of what Spotify told of later.
    #[default]
    #[serde(other)]
    Unknown,
}
impl Ending {
    fn unknown(&self) -> bool {
        *self == Ending::Unknown
    }
}
fn zero(n: &u64) -> bool {
    *n == 0
}
fn no(b: &bool) -> bool {
    !b
}

/// One song heard. What was not kept from the start may be missing from a line, and a Fourify
/// that knows less of a play than one that syncs with it leaves the rest out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Play {
    /// When it began to sound, in milliseconds since 1970 (UTC).
    pub at: u64,
    /// How long it was heard, in milliseconds.
    pub ms: u64,
    /// Minutes east of UTC on this computer then, which decide the day it belongs to.
    #[serde(default)]
    pub tz: i32,
    pub uri: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<ArtistRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumRef>,
    /// The address of a cover.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub art: String,
    /// The phone, speaker or other computer it played on, by its name, or `Spotify` when Spotify
    /// told of it later. None for this computer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// The device of the stats sync this play came from, by its id there (see [`crate::sync`]).
    /// None for what was heard here, or told of here by Connect or Spotify.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub via: String,
    /// How long the song is, in milliseconds. 0 when that is not known.
    #[serde(default, skip_serializing_if = "zero")]
    pub length: u64,
    /// The list, the album or the artist it played from, by its address, and its name then. None
    /// for a song played alone, and for one of the queue.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from_name: String,
    /// What put it on when that was not the listener or the list: [`QUEUE`] or [`AUTOPLAY`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "no")]
    pub shuffle: bool,
    /// Heard together with others, in a Jam.
    #[serde(default, skip_serializing_if = "no")]
    pub jam: bool,
    #[serde(default, skip_serializing_if = "Ending::unknown")]
    pub ending: Ending,
}
/// The [`Play::source`] of a song of the queue, and of one that played on after the list.
pub(crate) const QUEUE: &str = "queue";
pub(crate) const AUTOPLAY: &str = "autoplay";

/// The songs that many albums of an artist each have one of their own of, by the same name.
const SHARED_NAMES: [&str; 7] = ["intro", "outro", "interlude", "skit", "prelude", "intermission", "epilogue"];
/// How a song is told apart: by its name and its first artist, as it may have an address on each
/// album it is on, and one more on YouTube Music.
pub(crate) fn name_key(title: &str, artist: &str) -> String {
    format!("{}\u{1f}{}", title.trim().to_lowercase(), artist.trim().to_lowercase())
}

impl Play {
    /// The song it is of, the same for each address of the song. A song that cannot be told by
    /// its name is told by its address.
    pub(crate) fn song(&self) -> String {
        let artist = self.artists.first().map_or("", |a| a.name.trim());
        let title = self.title.trim();
        let own = title.is_empty() || artist.is_empty() || self.uri.starts_with("spotify:episode:");
        if own || SHARED_NAMES.iter().any(|n| title.eq_ignore_ascii_case(n)) { self.uri.clone() } else { name_key(title, artist) }
    }
    fn has_album(&self) -> bool {
        self.album.as_ref().is_some_and(|a| !a.name.is_empty())
    }
    /// Whether Spotify can tell something of its song that is not kept with it.
    fn lacks(&self) -> bool {
        self.uri.starts_with("spotify:track:") && (!self.has_album() || self.length == 0)
    }
    /// Adds what is `known` of its song and is not kept with it. Returns whether there was any.
    fn fill(&mut self, known: &Known) -> bool {
        let mut filled = false;
        if !self.has_album() && known.album.is_some() {
            self.album.clone_from(&known.album);
            filled = true
        }
        if self.length == 0 && known.length > 0 {
            self.length = known.length;
            filled = true
        }
        if self.art.is_empty() && !known.art.is_empty() {
            self.art.clone_from(&known.art);
            filled = true
        }
        filled
    }
    /// When it began, on the clock of this computer.
    pub(crate) fn local(&self) -> i64 {
        self.at as i64 + i64::from(self.tz) * 60_000
    }
    /// The day on the calendar of this computer, counted from 1970-01-01.
    pub fn day(&self) -> i64 {
        self.local().div_euclid(DAY)
    }
    /// When it stopped, on the clock of this computer.
    pub(crate) fn end(&self) -> i64 {
        self.local() + self.ms as i64
    }
}

/// Whether `heard` milliseconds of a song `length` long count as a play, as they do for Spotify.
pub fn counts(heard: u64, length: u64) -> bool {
    heard >= 30_000 || length > 0 && heard >= 1_000 && heard.saturating_mul(2) >= length
}

/// Whether two plays kept in two ways are the same one: of the same song, and at the same time.
/// Two turns of a song on repeat are not.
pub(crate) fn same_play(a: &Play, b: &Play) -> bool {
    let (a0, a1, b0, b1) = (a.at as i64, (a.at + a.ms) as i64, b.at as i64, (b.at + b.ms) as i64);
    // Their clocks may be a little apart, but less than half of the song.
    let near = (a.ms.min(b.ms) as i64 / 2).min(60_000);
    let overlap = a1.min(b1) - a0.max(b0);
    // The time first, which most plays are told apart by without a word of their names.
    ((a0 - b0).abs() <= near || (a1 - b1).abs() <= near || overlap * 2 >= a.ms.min(b.ms) as i64) && same_song(a, b)
}
/// Whether two plays are of the same song, which may have two addresses on Spotify.
fn same_song(a: &Play, b: &Play) -> bool {
    let first = |p: &Play| p.artists.first().map(|a| a.name.to_lowercase());
    a.uri == b.uri || !a.title.is_empty() && a.title.to_lowercase() == b.title.to_lowercase() && first(a) == first(b)
}
/// [`same_play`] for a play of another device of the sync: when one of the two is what Spotify
/// told of later, whose time is only about right, as [`heard_then`] tells.
pub(crate) fn same_synced(a: &Play, b: &Play) -> bool {
    same_play(a, b) || a.device == "Spotify" && heard_then(a, b) || b.device == "Spotify" && heard_then(b, a)
}

/// What Spotify tells of the songs heard last on any device of the listener.
pub const RECENT: &str = "https://api.spotify.com/v1/me/player/recently-played?limit=50";
/// Spotify does not tell Fourify of them: its sign-in is older than the ask for them.
static RECENT_DENIED: AtomicBool = AtomicBool::new(false);
pub fn set_recent_denied(denied: bool) {
    RECENT_DENIED.store(denied, Ordering::Relaxed)
}

/// Where the ask of Spotify to allow them is, without signing out.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Grant {
    #[default]
    Idle,
    Asking,
    Waiting { code: String, url: String, end: Instant },
    Failed(&'static str),
    Done,
}
/// The newest ask. Replies of those before it are late.
pub static GRANT: AtomicU64 = AtomicU64::new(0);
/// Ends the ask that it holds when it is dropped, with the page or the account.
pub struct Asking(pub tokio::task::AbortHandle);
impl Drop for Asking {
    fn drop(&mut self) {
        self.0.abort()
    }
}

/// `ms` since 1970 of a time the way Spotify writes it, as `2026-12-29T10:15:30.123Z`.
fn parse_time(s: &str) -> Option<u64> {
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|n| n.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.strip_suffix('Z')?;
    let (hms, part) = time.split_once('.').unwrap_or((time, ""));
    let mut t = hms.split(':').map(|n| n.parse::<i64>().ok());
    let (h, min, sec) = (t.next()??, t.next()??, t.next()??);
    let ms = format!("{part:0<3}").get(..3)?.parse::<i64>().ok()?;
    u64::try_from((model::days_from_civil(y, m, day) * 86_400 + h * 3600 + min * 60 + sec) * 1000 + ms).ok()
}

/// The songs Spotify tells were heard last, as plays from the oldest, of those that ended after
/// `after`. Spotify tells when each ended: it began its length before that, or when the one
/// before it ended.
fn recent_plays(v: &serde_json::Value, after: u64, tz: i32) -> Vec<Play> {
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let mut items: Vec<(u64, &serde_json::Value)> = v["items"].as_array().into_iter().flatten().filter_map(|i| Some((parse_time(i["played_at"].as_str()?)?, i))).collect();
    items.sort_by_key(|(end, _)| *end);
    let mut before = 0;
    let mut out = Vec::new();
    for (end, i) in items {
        let t = &i["track"];
        let length = t["duration_ms"].as_u64().unwrap_or(0);
        let at = end.saturating_sub(length).max(before).min(end);
        before = end;
        let uri = text(&t["uri"]);
        if end <= after || uri.is_empty() || at == end {
            continue;
        }
        let artists = t["artists"].as_array().into_iter().flatten().map(|a| ArtistRef { uri: text(&a["uri"]), name: text(&a["name"]) }).collect();
        let album = Some(AlbumRef { uri: text(&t["album"]["uri"]), name: text(&t["album"]["name"]) }).filter(|a| !a.name.is_empty());
        let images = t["album"]["images"].as_array().into_iter().flatten();
        let sources = images.map(|i| ImageSource { url: text(&i["url"]), width: i["width"].as_u64().map(|w| w as u32), height: i["height"].as_u64().map(|h| h as u32) });
        let art = web_cover(&ImageSet { sources: sources.filter(|s| !s.url.is_empty()).collect() });
        let from = clip(i["context"]["uri"].as_str().unwrap_or_default(), 300);
        out.push(Play { at, ms: end - at, tz, uri, title: text(&t["name"]), artists, album, art, device: "Spotify".into(), length, from, ..Default::default() });
    }
    out
}

/// Whether a song Spotify told was heard last is `kept` already. That time may be when it began
/// as well as when it ended: it is the same song, heard within its length of that time.
fn heard_then(told: &Play, kept: &Play) -> bool {
    let (len, end) = (told.length.max(told.ms) as i64, (told.at + told.ms) as i64);
    let (k0, k1) = (kept.at as i64, (kept.at + kept.ms) as i64);
    k0 < end + len + 60_000 && k1 > end - 2 * len - 60_000 && same_song(told, kept)
}

/// Keeps the songs Spotify tells were heard last that are not kept yet: those of the other
/// devices of the listener while Fourify was closed. Returns how many.
pub fn keep_recent(dir: &Path, v: &serde_json::Value) -> std::io::Result<usize> {
    let file = dir.join("recent.json");
    let after = fs::read(&file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["after"].as_u64()).unwrap_or(0);
    let plays = recent_plays(v, after, utc_offset());
    let Some(last) = plays.iter().map(|p| p.at + p.ms).max() else { return Ok(0) };
    let n = history::record_new(dir, &plays, heard_then)?;
    fs::write(&file, serde_json::to_vec(&serde_json::json!({ "after": last }))?)?;
    Ok(n)
}

/// There once the plays of songs on repeat kept as one play, before each turn was a play of its
/// own, were split into their turns.
const SPLIT: &str = "split-v1.done";
/// Plays shorter than this are not looked at for turns.
const LONG: u64 = 240_000;
/// The most songs whose length is asked of Spotify.
const LONG_SONGS: usize = 600;

fn month_files(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().filter_map(|e| Some(e.ok()?.path()));
    let mut files: Vec<PathBuf> = entries.filter(|p| history::is_month_file(p)).collect();
    files.sort();
    files
}

/// The songs of Spotify that were heard for long enough at once to have been on repeat, the
/// longest first. None once their plays were split.
pub fn long_songs(dir: &Path) -> Option<Vec<String>> {
    if dir.join(SPLIT).exists() {
        return None;
    }
    let mut longest: HashMap<String, u64> = HashMap::new();
    for f in month_files(dir) {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        for p in text.lines().filter_map(|l| serde_json::from_str::<Play>(l).ok()) {
            if p.uri.starts_with("spotify:track:") && p.ms > LONG {
                let ms = longest.entry(p.uri).or_default();
                *ms = (*ms).max(p.ms)
            }
        }
    }
    let mut songs: Vec<(String, u64)> = longest.into_iter().collect();
    songs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    songs.truncate(LONG_SONGS);
    Some(songs.into_iter().map(|(uri, _)| uri).collect())
}

/// The turns of a play of a song `length` long that went on for more than one and a half of
/// them, a play each, and what was left after the last one when it counts. None for a play of
/// one turn.
fn turns(p: &Play, length: u64) -> Option<Vec<Play>> {
    if length < 30_000 || p.ms * 2 <= length * 3 {
        return None;
    }
    let (n, left) = (p.ms / length, p.ms % length);
    let mut out: Vec<Play> = (0..n).map(|k| Play { at: p.at + k * length, ms: length, length, ..p.clone() }).collect();
    if counts(left, length) {
        out.push(Play { at: p.at + n * length, ms: left, length, ..p.clone() })
    } else if let Some(last) = out.last_mut() {
        last.ms += left
    }
    Some(out)
}

/// Splits the plays of songs on repeat that were kept as one play into their turns, by the
/// `lengths` of the songs that Spotify told. A month file is kept as it was next to itself, as
/// `.bak`, before it first changes. Returns how many plays were split.
pub fn split_long_plays(dir: &Path, lengths: &HashMap<String, u64>) -> std::io::Result<usize> {
    history::rewrite(dir, || {
        if dir.join(SPLIT).exists() {
            return Ok(0);
        }
        fs::create_dir_all(dir)?;
        // The lines of each month file, and whether they changed.
        let mut months: std::collections::BTreeMap<PathBuf, (Vec<String>, bool)> = std::collections::BTreeMap::new();
        for f in month_files(dir) {
            let lines = fs::read_to_string(&f)?.lines().map(String::from).collect();
            months.insert(f, (lines, false));
        }
        let mut split = 0;
        for f in months.keys().cloned().collect::<Vec<_>>() {
            let lines = months.get_mut(&f).map(|m| std::mem::take(&mut m.0)).unwrap_or_default();
            let (mut kept, mut changed) = (Vec::with_capacity(lines.len()), false);
            for line in lines {
                let parts = serde_json::from_str::<Play>(&line).ok().and_then(|p| turns(&p, *lengths.get(&p.uri)?));
                let Some(parts) = parts else {
                    kept.push(line);
                    continue;
                };
                (split, changed) = (split + 1, true);
                for t in parts {
                    // A turn after midnight at the end of the month is of the month after.
                    let (y, m, _) = model::civil_from_days(t.day());
                    let to = month_file(dir, y, m);
                    let line = serde_json::to_string(&t)?;
                    if to == f {
                        kept.push(line)
                    } else {
                        let other = months.entry(to).or_default();
                        other.0.push(line);
                        other.1 = true
                    }
                }
            }
            if let Some(m) = months.get_mut(&f) {
                m.0 = kept;
                m.1 |= changed
            }
        }
        for (f, (lines, changed)) in &months {
            if *changed {
                replace(f, lines, Some("jsonl.bak"))?
            }
        }
        fs::write(dir.join(SPLIT), b"")?;
        Ok(split)
    })
}
/// Writes the `lines` of a month file anew, whole or not at all. As it was before, it is kept next
/// to itself with the ending `bak`, unless one with that ending is there already.
fn replace(f: &Path, lines: &[String], bak: Option<&str>) -> std::io::Result<()> {
    if let Some(bak) = bak.map(|b| f.with_extension(b)).filter(|b| f.exists() && !b.exists()) {
        fs::copy(f, &bak)?;
    }
    let part = f.with_extension("jsonl.part");
    fs::write(&part, lines.iter().map(|l| format!("{l}\n")).collect::<String>())?;
    fs::rename(&part, f)
}

/// What Spotify tells of a song that a play of it may lack: the songs of the list of an artist
/// come without the names of their albums.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    album: Option<AlbumRef>,
    art: String,
    length: u64,
}
impl Known {
    /// Nothing for a song that Spotify could not tell of.
    pub fn of(t: &Track) -> Option<Self> {
        let known = Self { album: t.album.clone().filter(|a| !a.name.is_empty()), art: web_cover(&t.art), length: t.duration_ms };
        (known.album.is_some() || known.length > 0).then_some(known)
    }
    /// Adds what `other` knows and this does not.
    pub fn add(&mut self, other: Self) {
        if self.album.is_none() {
            self.album = other.album
        }
        if self.art.is_empty() {
            self.art = other.art
        }
        if self.length == 0 {
            self.length = other.length
        }
    }
}

/// There once the plays of all months were looked at for what they lack. After that, only those of
/// the last two are, which a Fourify of before on another device may still add to.
const FILLED: &str = "fill-v1.done";

/// The plays kept without the album or the length of their song.
#[derive(Debug, Default)]
pub struct Lacking {
    /// Their songs, by what other plays of them tell.
    pub known: HashMap<String, Known>,
    /// The songs that no play tells all of, those heard most often first.
    pub ask: Vec<String>,
    /// There are more songs than Spotify is asked for at once.
    pub more: bool,
}

fn months_to_fill(dir: &Path) -> Vec<PathBuf> {
    let mut files = month_files(dir);
    if dir.join(FILLED).exists() {
        files.drain(..files.len().saturating_sub(2));
    }
    files
}
/// The plays that lack something. None when there are none.
pub fn lacking(dir: &Path) -> Option<Lacking> {
    let mut known: HashMap<String, Known> = HashMap::new();
    let mut wanted: HashMap<String, u32> = HashMap::new();
    for f in months_to_fill(dir) {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        for p in text.lines().filter_map(|l| serde_json::from_str::<Play>(l).ok()).filter(|p| p.uri.starts_with("spotify:track:")) {
            if p.lacks() {
                *wanted.entry(p.uri.clone()).or_default() += 1
            }
            let told = Known { album: p.album.filter(|a| !a.name.is_empty()), art: p.art, length: p.length };
            known.entry(p.uri).or_default().add(told)
        }
    }
    if wanted.is_empty() {
        return None;
    }
    known.retain(|uri, _| wanted.contains_key(uri));
    let mut ask: Vec<(String, u32)> = wanted.into_iter().filter(|(uri, _)| known.get(uri).is_none_or(|k| k.album.is_none() || k.length == 0)).collect();
    ask.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let more = ask.len() > LONG_SONGS;
    ask.truncate(LONG_SONGS);
    Some(Lacking { known, ask: ask.into_iter().map(|(uri, _)| uri).collect(), more })
}

/// Adds what is `known` of their songs to the plays that lack it, and leaves all else as it is.
/// `all` tells that no song is left to ask of, after which the older months are not looked at
/// again. The first time, a month file is kept as it was as `.fill.bak`. Returns how many plays
/// were filled.
pub fn fill(dir: &Path, known: &HashMap<String, Known>, all: bool) -> std::io::Result<usize> {
    history::rewrite(dir, || {
        let first = !dir.join(FILLED).exists();
        let mut filled = 0;
        for f in months_to_fill(dir) {
            let mut changed = false;
            let fill = |line: &str| {
                let mut p = serde_json::from_str::<Play>(line).ok().filter(Play::lacks)?;
                p.fill(known.get(&p.uri)?).then(|| serde_json::to_string(&p).ok()).flatten()
            };
            let mut lines = Vec::new();
            for line in fs::read_to_string(&f)?.lines() {
                match fill(line) {
                    Some(line) => {
                        lines.push(line);
                        (filled, changed) = (filled + 1, true)
                    }
                    None => lines.push(line.to_owned()),
                }
            }
            if changed {
                replace(&f, &lines, first.then_some("jsonl.fill.bak"))?
            }
        }
        if all {
            fs::write(dir.join(FILLED), b"")?
        }
        Ok(filled)
    })
}

/// The first `most` letters of `s`.
fn clip(s: &str, most: usize) -> String {
    s.chars().take(most).collect()
}

/// How long a song without an album is heard before Spotify is asked for it, so that it is not for
/// one that is skipped at once.
const ASK: u64 = 5_000;
/// A song left this near to its end was heard to it: the player is looked at every second, and
/// what another device plays is told of a little late.
const NEAR: u64 = 10_000;
/// The shortest time heard that a song skipped is kept for.
const GLANCE: u64 = 1_000;

struct Current {
    play: Play,
    generation: u64,
    /// Grows when a song ends, and when one on repeat begins again in place.
    finished: u64,
    length: u64,
    /// Where in the song it was at the last look.
    position: u64,
    last: Instant,
    playing: bool,
    /// Spotify was asked for the album.
    asked: bool,
}
impl Current {
    fn heard(&mut self, now: Instant) {
        if self.playing {
            let step = now.saturating_duration_since(self.last).as_millis() as u64;
            self.play.ms += step.min(STEP)
        }
        self.last = now
    }
    /// The play as it is kept.
    fn told(&self) -> Play {
        Play { length: if self.length > 0 { self.length } else { self.play.length }, ..self.play.clone() }
    }
    /// How it ended, by what the player does after it.
    fn ending(&self, s: &PlayerState) -> Ending {
        let near = self.length > 0 && self.position + NEAR.min(self.length / 5) >= self.length;
        if near || s.finished_serial != self.finished {
            Ending::Done
        } else if s.now_playing.as_ref().is_some_and(|t| t.uri != self.play.uri) {
            Ending::Skip
        } else {
            Ending::Stop
        }
    }
}

/// Follows the player from look to look, and tells when a play is over.
pub struct Tracker {
    current: Option<Current>,
    /// The device a play that begins is heard on, when it is not this computer.
    device: String,
    /// Others hear it too, in a Jam.
    jam: bool,
    /// The song that was just skipped before it counted.
    skipped: Option<Play>,
}
impl Tracker {
    pub const fn new() -> Self {
        Self { current: None, device: String::new(), jam: false, skipped: None }
    }
    /// What the player does at `now`, which is `wall` on the clock. Returns the play that has just
    /// ended, when it counts.
    pub fn observe(&mut self, s: &PlayerState, now: Instant, wall: u64, tz: impl FnOnce() -> i32) -> Option<Play> {
        // The words of the DJ are no song.
        let track = s.now_playing.as_ref().filter(|t| t.narration.is_none() && !t.uri.is_empty());
        let playing = s.is_playing() && !s.audio_loading;
        if let Some(c) = &mut self.current {
            c.heard(now);
            // A song on repeat is a play each time it begins again.
            if track.is_some_and(|t| t.uri == c.play.uri) && s.playback_generation == c.generation && s.finished_serial == c.finished {
                // It begins when it is first heard, not when it was put on paused.
                if playing && c.play.ms == 0 {
                    c.play.at = wall
                }
                c.playing = playing;
                c.length = c.length.max(s.duration_ms);
                if playing {
                    c.position = s.position_ms;
                    c.play.jam |= self.jam
                }
                return None;
            }
        }
        let ended = self.current.take().and_then(|c| {
            let p = Play { ending: c.ending(s), ..c.told() };
            if counts(p.ms, p.length) {
                return Some(p);
            }
            if p.ending == Ending::Skip && p.ms >= GLANCE {
                self.skipped = Some(p)
            }
            None
        });
        if let Some(t) = track {
            let (from, from_name, source) = origin(s, t);
            self.current = Some(Current {
                play: Play {
                    at: wall,
                    ms: 0,
                    tz: tz(),
                    uri: t.uri.clone(),
                    title: t.title.clone(),
                    artists: t.artists.clone(),
                    album: t.album.clone(),
                    art: web_cover(&t.art),
                    device: self.device.clone(),
                    from,
                    from_name,
                    source,
                    shuffle: s.shuffle,
                    jam: self.jam,
                    ..Default::default()
                },
                generation: s.playback_generation,
                finished: s.finished_serial,
                length: s.duration_ms.max(t.duration_ms),
                position: s.position_ms,
                last: now,
                playing,
                asked: false,
            })
        }
        ended
    }
    /// The play that goes on, when Fourify closes.
    pub fn finish(&mut self, now: Instant) -> Option<Play> {
        let mut c = self.current.take()?;
        c.heard(now);
        let still = PlayerState { finished_serial: c.finished, ..Default::default() };
        let p = Play { ending: c.ending(&still), ..c.told() };
        counts(p.ms, p.length).then_some(p)
    }
    /// The play that goes on, once it counts.
    pub fn going(&self) -> Option<Play> {
        let c = self.current.as_ref()?;
        counts(c.play.ms, c.length).then(|| c.told())
    }
    /// The song that the last look saw skipped, when it was not heard for long enough to count.
    pub fn skipped(&mut self) -> Option<Play> {
        self.skipped.take()
    }
    /// The song that goes on without its album, once, for Spotify to be asked for it.
    fn wants(&mut self) -> Option<String> {
        let c = self.current.as_mut().filter(|c| !c.asked && c.play.ms >= ASK)?;
        if c.play.has_album() || !c.play.uri.starts_with("spotify:track:") {
            return None;
        }
        c.asked = true;
        Some(c.play.uri.clone())
    }
    /// What is `known` of the song `uri`, for the play of it that goes on.
    fn tell(&mut self, uri: &str, known: &Known) {
        if let Some(c) = self.current.as_mut().filter(|c| c.play.uri == uri) {
            c.play.fill(known);
        }
    }
}

/// The list the song `t` plays from, by its address and its name, and what put it on when that
/// was not the list.
fn origin(s: &PlayerState, t: &Track) -> (String, String, String) {
    let source = match s.source {
        // The list behind the queue has nothing to do with it.
        SongSource::Queue => return (String::new(), String::new(), QUEUE.into()),
        SongSource::Autoplay => AUTOPLAY,
        SongSource::Context => "",
    };
    // A song played alone is its own list.
    if s.context_uri.is_empty() && s.context_label == t.title || s.context_uri == t.uri {
        return (String::new(), String::new(), source.into());
    }
    (clip(&s.context_uri, 300), clip(&s.context_label, 200), source.into())
}

/// How often the play that goes on is kept aside, for a Fourify that does not get to close: one
/// that broke, or a computer that was shut down. At most this much of it is lost.
const SAVE: Duration = Duration::from_secs(30);

fn going_file(dir: &Path) -> PathBuf {
    dir.join("current.json")
}
/// Keeps `p` aside in place of the play kept before, whole or not at all.
fn save_going(dir: &Path, p: &Play) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let part = dir.join("current.json.part");
    fs::write(&part, serde_json::to_vec(p)?)?;
    fs::rename(&part, going_file(dir))
}
fn forget_going(dir: &Path) {
    let _ = fs::remove_file(going_file(dir));
}
/// Keeps the play that went on when Fourify last stopped without closing, unless it was kept.
fn recover(dir: &Path) {
    let file = going_file(dir);
    let Ok(bytes) = fs::read(&file) else { return };
    if let Some(p) = serde_json::from_slice::<Play>(&bytes).ok().filter(|p| p.ms > 0 && !p.uri.is_empty()) {
        let _ = history::record_new(dir, &[p], same_play);
    }
    let _ = fs::remove_file(file);
}

/// What is kept aside of the play that goes on, and when.
#[derive(Default)]
struct Aside {
    kept: Option<(String, u64, u64)>,
    at: Option<Instant>,
}
impl Aside {
    /// Keeps `going` aside when it has just come to count, or every [`SAVE`] while it is heard,
    /// and puts away what was kept when nothing goes on that counts.
    fn update(&mut self, dir: &Path, going: Option<&Play>, now: Instant) {
        match going {
            Some(p) => {
                let same = self.kept.as_ref().is_some_and(|(uri, at, _)| *uri == p.uri && *at == p.at);
                let grew = self.kept.as_ref().is_some_and(|(_, _, ms)| *ms != p.ms);
                let due = self.at.is_none_or(|at| now.saturating_duration_since(at) >= SAVE);
                if (!same || grew && due) && save_going(dir, p).is_ok() {
                    self.kept = Some((p.uri.clone(), p.at, p.ms));
                    self.at = Some(now)
                }
            }
            None if self.kept.is_some() => {
                forget_going(dir);
                self.kept = None
            }
            None => {}
        }
    }
}

/// A cover on the web. The pictures of files of this computer have no address to keep.
fn web_cover(art: &ImageSet) -> String {
    art.pick(128).filter(|u| u.starts_with("https://") && u.len() <= 400).unwrap_or_default()
}
pub(crate) fn cover(url: &str) -> ImageSet {
    let sources = if url.is_empty() { Vec::new() } else { vec![ImageSource { url: url.into(), width: None, height: None }] };
    ImageSet { sources }
}

static NOW: Mutex<Tracker> = Mutex::new(Tracker::new());
/// What plays on a phone, a speaker or another computer, as Connect tells it.
static ELSEWHERE: Mutex<Tracker> = Mutex::new(Tracker::new());
/// The play that goes on here, and the one on another device, once they count. One that has ended
/// stays until it is kept.
static LIVE: Mutex<[Option<Play>; 2]> = Mutex::new([None, None]);
/// The one [`watch`] that looks at the player.
static WATCHER: AtomicU64 = AtomicU64::new(0);

/// Others hear what plays here, or this computer plays along with them.
static JAM: AtomicBool = AtomicBool::new(false);
pub fn set_jam(on: bool) {
    JAM.store(on, Ordering::Relaxed)
}

fn playing_now() -> std::sync::MutexGuard<'static, [Option<Play>; 2]> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}
/// The plays that go on and count already, but are not kept in `h` before they end.
pub fn live(h: &history::History) -> Vec<Play> {
    let mut live: Vec<Play> = playing_now().iter().flatten().cloned().collect();
    live.retain(|p| !h.plays.has(p));
    live
}
/// When the plays that go on began, and how long they were heard, in steps.
pub type Live = [(u64, u64); 2];
/// Changes with what [`live`] gives of the days before `to`, every `step` milliseconds heard.
/// Zeros when nothing goes on.
pub fn live_key(step: u64, to: i64) -> Live {
    let now = playing_now();
    [0, 1].map(|n| now[n].as_ref().filter(|p| p.day() < to).map_or((0, 0), |p| (p.at, 1 + p.ms / step)))
}
/// Whether a song is heard now, here or on another device.
fn sounding() -> bool {
    let heard = |t: &Tracker| t.current.as_ref().is_some_and(|c| c.playing);
    heard(&tracker()) || heard(&elsewhere())
}

/// What Spotify told of the song `uri`, which [`watch`] asked for.
pub fn tell(uri: &str, known: &Known) {
    tracker().tell(uri, known);
    elsewhere().tell(uri, known)
}

fn tracker() -> std::sync::MutexGuard<'static, Tracker> {
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}
fn elsewhere() -> std::sync::MutexGuard<'static, Tracker> {
    ELSEWHERE.lock().unwrap_or_else(|e| e.into_inner())
}

/// What another device of the listener plays, as the player of this computer would tell it, and
/// the name of that device: nothing while this computer plays, or nothing plays. None while
/// Connect has not told, which leaves a play going on as it is.
fn heard_elsewhere(c: &connect::ConnectState, wall: u64) -> Option<(PlayerState, String)> {
    let cluster = c.cluster.as_ref().filter(|_| c.enabled && c.connected)?;
    let mut s = PlayerState::default();
    if !cluster.active_is_remote(&c.local_id) {
        return Some((s, String::new()));
    }
    let p = &cluster.player;
    let t = &p.track;
    let song = ["spotify:track:", "spotify:episode:"].iter().any(|k| t.uri.starts_with(k));
    // A song of no name yet is not known, and an ad is no song.
    let named = ["title", "name", "track_name"].iter().any(|k| t.metadata.get(*k).is_some_and(|v| !v.is_empty()));
    if song && named {
        let length = p.duration_ms.max(0) as u64;
        let track = session::remote_track_fallback(t, length);
        // A device gone without a word stays playing in what Connect knows: not for long past the
        // end of its song.
        let at = p.position_ms + (wall as i64 - p.timestamp_ms).max(0);
        let gone = length > 0 && at >= length as i64 + 30_000;
        s.position_ms = p.position_at(wall);
        s.playing = p.is_active_playing() && !p.is_buffering && !gone;
        s.duration_ms = track.duration_ms.max(length);
        // Each time a song begins, on repeat too, it has a new playback.
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&p.playback_id, &mut h);
        s.playback_generation = std::hash::Hasher::finish(&h);
        s.now_playing = Some(track);
        s.context_uri.clone_from(&p.context_uri);
        let name = ["context_description", "context_title"].iter().find_map(|k| p.context_metadata.get(*k).filter(|n| !n.is_empty()));
        s.context_label = name.cloned().unwrap_or_default();
        s.shuffle = p.shuffle;
        s.source = match t.provider.as_str() {
            "queue" => SongSource::Queue,
            "autoplay" => SongSource::Autoplay,
            _ => SongSource::Context,
        }
    }
    let device = cluster.active().map(|d| d.name.clone()).unwrap_or_default();
    Some((s, device))
}
pub(crate) fn folder() -> PathBuf {
    // Tests neither read nor add to what this computer heard.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("fourify-test-stats-{}", std::process::id()));
    }
    user_data::data_dir().join("stats")
}

/// Looks at the player every second while Fourify runs, whether its window is open or not. The
/// player of a new sign-in takes the place of the one before.
///
/// On a thread of its own: a task that blocks the runtime the app shares would stop the count,
/// as it once stopped Connect.
///
/// With `connect`, what the other devices of the listener play while Fourify runs is counted too:
/// a phone, a speaker or another computer. A song that plays without its album goes to `ask`, and
/// what Spotify says of it comes back by [`tell`].
pub fn watch(player: Player, connect: Option<tokio::sync::watch::Receiver<connect::ConnectState>>, ask: tokio::sync::mpsc::UnboundedSender<String>) {
    static RECOVERED: AtomicBool = AtomicBool::new(false);
    let me = WATCHER.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = std::thread::Builder::new().name("Stats".into()).spawn(move || {
        let dir = folder();
        // Once: the play that goes on is kept aside again by this one.
        if !RECOVERED.swap(true, Ordering::Relaxed) {
            recover(&dir)
        }
        let mut aside = Aside::default();
        while WATCHER.load(Ordering::Relaxed) == me {
            std::thread::sleep(Duration::from_secs(1));
            let s = player.snapshot();
            let (now, wall) = (Instant::now(), session::now_ms());
            let (ended, skipped, going, wanted) = {
                let mut t = tracker();
                t.jam = JAM.load(Ordering::Relaxed);
                let ended = t.observe(&s, now, wall, utc_offset);
                (ended, t.skipped(), t.going(), t.wants())
            };
            if let Some(uri) = wanted {
                let _ = ask.send(uri);
            }
            if let Some(p) = skipped {
                let _ = keep_skip(&dir, &p);
            }
            if let Some(p) = ended {
                crate::lastfm::played(&p);
                history::record(&dir, &p);
                crate::sync::soon()
            }
            aside.update(&dir, going.as_ref(), now);
            playing_now()[0] = going;
            crate::lastfm::heard(&s);
            // Another device tells Last.fm of its own songs.
            let other = connect.as_ref().and_then(|c| heard_elsewhere(&c.borrow(), wall));
            if let Some((s, device)) = other {
                let (ended, skipped, going, wanted) = {
                    let mut t = elsewhere();
                    t.device = device;
                    let ended = t.observe(&s, now, wall, utc_offset);
                    (ended, t.skipped(), t.going(), t.wants())
                };
                if let Some(uri) = wanted {
                    let _ = ask.send(uri);
                }
                if let Some(p) = skipped {
                    let _ = keep_skip(&dir, &p);
                }
                if let Some(p) = ended {
                    history::record(&dir, &p);
                    crate::sync::soon()
                }
                playing_now()[1] = going
            }
        }
    });
}

/// Keeps the song that plays when Fourify closes, once it counts.
pub fn close() {
    let ended = tracker().finish(Instant::now());
    if let Some(p) = ended {
        crate::lastfm::played(&p);
        history::record_last(&folder(), &p)
    }
    forget_going(&folder());
    let ended = elsewhere().finish(Instant::now());
    if let Some(p) = ended {
        history::record_last(&folder(), &p)
    }
}

fn month_file(dir: &Path, y: i64, m: i64) -> PathBuf {
    dir.join(format!("{y:04}-{m:02}.jsonl"))
}
fn skip_file(dir: &Path, y: i64, m: i64) -> PathBuf {
    dir.join(format!("skips-{y:04}-{m:02}.jsonl"))
}

fn append(dir: &Path, file: &Path, p: &Play) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut line = serde_json::to_vec(p)?;
    line.push(b'\n');
    // In one write, so that no other line gets into the middle of it.
    fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(&line)
}
/// Adds a play to the file of its month.
pub fn keep(dir: &Path, p: &Play) -> std::io::Result<()> {
    let (y, m, _) = model::civil_from_days(p.day());
    append(dir, &month_file(dir, y, m), p)
}
/// Adds a song that was skipped before it counted to the skips of its month. They are no plays:
/// they are in a file of their own that no sum is made of, and stay on this device.
fn keep_skip(dir: &Path, p: &Play) -> std::io::Result<()> {
    let (y, m, _) = model::civil_from_days(p.day());
    append(dir, &skip_file(dir, y, m), p)
}

/// The plays of the days from `from` up to `to`. A line that is broken is left out.
pub fn plays(dir: &Path, from: i64, to: i64) -> Vec<Play> {
    lines(dir, from, to, month_file)
}
/// How many songs were skipped on this device in those days before they counted.
fn skips(dir: &Path, from: i64, to: i64) -> u32 {
    lines(dir, from, to, skip_file).iter().filter(|p| p.device.is_empty()).count() as u32
}
fn lines(dir: &Path, from: i64, to: i64, file: fn(&Path, i64, i64) -> PathBuf) -> Vec<Play> {
    let mut out = Vec::new();
    if from >= to {
        return out;
    }
    let (mut y, mut m, _) = model::civil_from_days(from);
    let (last_y, last_m, _) = model::civil_from_days(to - 1);
    while (y, m) <= (last_y, last_m) {
        if let Ok(text) = fs::read_to_string(file(dir, y, m)) {
            let lines = text.lines().filter_map(|l| serde_json::from_str::<Play>(l).ok());
            out.extend(lines.filter(|p| (from..to).contains(&p.day())))
        }
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    out
}

/// Minutes east of UTC on this computer now.
#[cfg(windows)]
pub fn utc_offset() -> i32 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    // Steps of 100 nanoseconds since 1601.
    let ticks = session::now_ms() * 10_000 + 116_444_736_000_000_000;
    let utc = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut local = FILETIME::default();
    if unsafe { FileTimeToLocalFileTime(&utc, &mut local) }.is_err() {
        return 0;
    }
    let local = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    ((local as i64 - ticks as i64) / 600_000_000) as i32
}
/// Minutes east of UTC on this computer now.
#[cfg(unix)]
pub fn utc_offset() -> i32 {
    // `struct tm` of glibc, musl and macOS, which end with the offset and the name of the zone.
    #[repr(C)]
    #[allow(dead_code)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
        gmtoff: std::ffi::c_long,
        zone: *const std::ffi::c_char,
    }
    unsafe extern "C" {
        fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let now = (session::now_ms() / 1000) as i64;
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    if unsafe { localtime_r(&now, tm.as_mut_ptr()) }.is_null() {
        return 0;
    }
    (unsafe { tm.assume_init() }.gmtoff / 60) as i32
}
#[cfg(not(any(windows, unix)))]
pub fn utc_offset() -> i32 {
    0
}

/// Now on the clock of this computer, in milliseconds since 1970.
pub(crate) fn now_local() -> i64 {
    session::now_ms() as i64 + i64::from(utc_offset()) * 60_000
}
/// Today on the calendar of this computer, counted from 1970-01-01.
pub fn today() -> i64 {
    now_local().div_euclid(DAY)
}

/// How long a summary looks back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Span {
    #[default]
    Day,
    Week,
    Month,
    Year,
}
impl Span {
    #[cfg(test)]
    pub const ALL: [Span; 4] = [Span::Day, Span::Week, Span::Month, Span::Year];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Span::Day => "Day",
            Span::Week => "Week",
            Span::Month => "Month",
            Span::Year => "Year",
        }
    }
    /// How often the summary of a span still going on is worked out again, for the span before
    /// to be compared up to the same point of it.
    fn step(self) -> i64 {
        match self {
            Span::Day => 5 * 60_000,
            Span::Week => 30 * 60_000,
            Span::Month => 2 * HOUR,
            Span::Year => DAY,
        }
    }
    /// The days of the span that is `back` spans before the one of `today`: the first one, and the
    /// one after the last.
    pub fn days(self, today: i64, back: i64) -> (i64, i64) {
        match self {
            Span::Day => (today - back, today - back + 1),
            Span::Week => {
                // 1970-01-01 was a Thursday, and a week begins on Monday.
                let monday = today - (today + 3).rem_euclid(7) - 7 * back;
                (monday, monday + 7)
            }
            Span::Month => {
                let (y, m, _) = model::civil_from_days(today);
                let n = y * 12 + m - 1 - back;
                let (y, m) = (n.div_euclid(12), n.rem_euclid(12) + 1);
                (model::days_from_civil(y, m, 1), model::days_from_civil(y + m / 12, m % 12 + 1, 1))
            }
            Span::Year => {
                let y = model::civil_from_days(today).0 - back;
                (model::days_from_civil(y, 1, 1), model::days_from_civil(y + 1, 1, 1))
            }
        }
    }
}

/// What the Stats page looks back over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Span(Span),
    /// All that was ever heard.
    All,
    /// Days the listener chose.
    Days,
}
impl Default for Reach {
    fn default() -> Self {
        Self::Span(Span::default())
    }
}
impl From<Span> for Reach {
    fn from(span: Span) -> Self {
        Self::Span(span)
    }
}
impl Reach {
    const ALL: [Reach; 6] = [Reach::Span(Span::Day), Reach::Span(Span::Week), Reach::Span(Span::Month), Reach::Span(Span::Year), Reach::All, Reach::Days];
    fn label(self) -> &'static str {
        match self {
            Reach::Span(span) => span.label(),
            Reach::All => "All",
            Reach::Days => "Custom",
        }
    }
}

/// How long a bar of the chart is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grain {
    #[default]
    Hour,
    Day,
    Week,
    Month,
    Year,
}
impl Grain {
    /// That of the days from `from` up to `to`, so that the chart has a few dozen bars at most.
    pub fn of(reach: Reach, from: i64, to: i64) -> Self {
        match reach {
            Reach::Span(Span::Day) => Grain::Hour,
            Reach::Span(Span::Week | Span::Month) => Grain::Day,
            Reach::Span(Span::Year) => Grain::Month,
            Reach::All | Reach::Days => match to - from {
                ..=1 => Grain::Hour,
                2..=31 => Grain::Day,
                32..=190 => Grain::Week,
                191..=1_100 => Grain::Month,
                _ => Grain::Year,
            },
        }
    }
    /// The first day of the bar after the one `day` is in.
    pub fn next(self, day: i64) -> i64 {
        match self {
            Grain::Hour | Grain::Day => day + 1,
            Grain::Week => Span::Week.days(day, 0).1,
            Grain::Month => Span::Month.days(day, 0).1,
            Grain::Year => Span::Year.days(day, 0).1,
        }
    }
}

/// A song or an artist of a top list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ranked {
    pub uri: String,
    pub name: String,
    /// The artists of a song.
    pub detail: String,
    pub art: String,
    pub plays: u32,
    pub ms: u64,
}

/// What was heard in a span.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub reach: Reach,
    pub grain: Grain,
    /// Its days: the first one, and the one after the last.
    pub from: i64,
    pub to: i64,
    pub ms: u64,
    pub plays: u32,
    /// How many songs, artists and albums, each once.
    pub songs: usize,
    pub artists: usize,
    pub albums: usize,
    pub top_songs: Vec<Ranked>,
    pub top_artists: Vec<Ranked>,
    pub top_albums: Vec<Ranked>,
    /// The time heard in each hour, day, week, month or year of it, as its `grain` tells.
    pub bars: Vec<u64>,
    /// The time heard in the span before, to compare.
    pub before: u64,
    /// The plays of a day, in the order they began, for what was heard in each of its hours.
    pub heard: Vec<Play>,
}

/// Whether the address `new` of a song is one to open it by rather than `old`, heard before it: the
/// newest one, but one of Spotify before one of YouTube Music, which a phone cannot play.
pub(crate) fn better(new: &str, old: &str) -> bool {
    new.starts_with("spotify:") || !old.starts_with("spotify:")
}

/// The summary of the `plays` of a span alone.
#[cfg(test)]
pub fn summarize(span: Span, from: i64, to: i64, plays: &[Play], before: u64) -> Summary {
    Summary { before, ..ledger::of(plays).summary(span, (from, from, to), None, &[]) }
}

/// What was heard of a day in its `hour`, in the order it began, and how long in that hour.
fn heard_in(s: &Summary, hour: usize) -> Vec<(&Play, u64)> {
    let start = s.from * DAY + hour as i64 * HOUR;
    let end = start + HOUR;
    let overlap = |p: &Play| p.end().min(end) - p.local().max(start);
    s.heard.iter().filter_map(|p| Some((p, u64::try_from(overlap(p)).ok().filter(|&ms| ms > 0)?))).collect()
}

/// What the Stats page looks back over, as the listener chose it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub reach: Reach,
    /// How many spans before the one of today.
    pub back: i64,
    /// The days of [`Reach::Days`]: the first one, and the one after the last.
    pub chosen: (i64, i64),
}
impl Choice {
    pub fn of(span: Span, back: i64) -> Self {
        Self { reach: span.into(), back, ..Self::default() }
    }
    /// The first of the days before, to compare with, the first of its own, and the one after the
    /// last. The day something was first heard on is `first`.
    pub fn days(self, today: i64, first: i64) -> (i64, i64, i64) {
        match self.reach {
            Reach::Span(span) => {
                let (from, to) = span.days(today, self.back);
                (span.days(today, self.back + 1).0, from, to)
            }
            // There is nothing before it.
            Reach::All => (first.min(today), first.min(today), today + 1),
            Reach::Days => {
                let (from, to) = self.chosen;
                (from - (to - from), from, to)
            }
        }
    }
    /// Whether today is one of its days.
    pub fn going(self, today: i64) -> bool {
        match self.reach {
            Reach::Span(_) => self.back == 0,
            Reach::All => true,
            Reach::Days => self.chosen.1 > today,
        }
    }
    /// As many days right before it.
    fn earlier(self) -> Self {
        let (from, to) = self.chosen;
        // 1970 is early enough.
        let n = (to - from).min(from).max(0);
        Self { back: (self.back + 1).min(5_000), chosen: (from - n, to - n), ..self }
    }
    /// As many days right after it, up to today.
    fn later(self, today: i64) -> Self {
        let (from, to) = self.chosen;
        let n = (to - from).min(today + 1 - to).max(0);
        Self { back: (self.back - 1).max(0), chosen: (from + n, to + n), ..self }
    }
    fn step(self) -> i64 {
        match self.reach {
            Reach::Span(span) => span.step(),
            Reach::All => DAY,
            Reach::Days => 2 * HOUR,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    choice: Choice,
    today: i64,
    /// The sums it is worked out from.
    version: u64,
    /// The step of time a span still going on is at.
    step: i64,
    /// What plays now, which counts in that span at once.
    live: Live,
}
impl Key {
    fn same(&self, other: &Self) -> bool {
        self.choice == other.choice
    }
}

/// How much more of the song that plays has to be heard for a summary or a list to be worked out
/// again, and for the habits, which read more.
const TICK: u64 = 5_000;
const SLOW_TICK: u64 = 60_000;

/// The choices of the page, and what it shows of them, which is worked out away from the window.
#[derive(Default)]
pub struct Board {
    pub tab: insights::Tab,
    pub choice: Choice,
    /// The calendar the days are chosen on, while it is open.
    pub picker: Option<insights::Picker>,
    /// The hour pressed on the chart of a day, and that day.
    pub hour: Option<(i64, usize)>,
    /// The order of a full list, what is searched in it, and what was found.
    pub order: insights::Order,
    pub query: String,
    pub found: Option<insights::Found>,
    /// The page begins at its top again in the next frame.
    pub top: bool,
    summary: history::Worked<Key, Summary>,
    lists: history::Worked<Key, ledger::Lists>,
    habits: history::Worked<Key, ledger::Habits>,
    /// The calendar, and what the listener had of artists, songs and albums, from all that was
    /// heard.
    pub index: history::Cache,
    /// Asking Spotify to tell of the plays of the other devices.
    pub grant: Grant,
    pub asking: Option<Asking>,
}
impl Board {
    fn key(&self, tick: u64) -> Key {
        let now = now_local();
        let today = now.div_euclid(DAY);
        let step = if self.choice.going(today) { now.div_euclid(self.choice.step()) } else { 0 };
        let live = live_key(tick, self.choice.days(today, today).2);
        Key { choice: self.choice, today, version: history::version(), step, live }
    }
    /// The summary of the choice, and whether a newer one is on its way. The old one stays on
    /// screen until then.
    pub fn summary(&mut self, ctx: &mut Context) -> (Option<Arc<Summary>>, bool) {
        let key = self.key(TICK);
        self.summary.get(ctx, key, Key::same, move |h| {
            let live = live(h);
            let days = key.choice.days(key.today, h.first_day(&live).unwrap_or(key.today));
            h.plays.summary(key.choice.reach, days, key.choice.going(key.today).then(now_local), &live)
        })
    }
    /// Everything heard in the days of the choice, like [`Self::summary`].
    pub fn lists(&mut self, ctx: &mut Context) -> (Option<Arc<ledger::Lists>>, bool) {
        let key = Key { step: 0, ..self.key(TICK) };
        self.lists.get(ctx, key, Key::same, move |h| {
            let live = live(h);
            h.plays.lists(key.choice.days(key.today, h.first_day(&live).unwrap_or(key.today)), &live)
        })
    }
    /// How the listener listened in the days of the choice, like [`Self::summary`].
    pub fn habits(&mut self, ctx: &mut Context) -> (Option<Arc<ledger::Habits>>, bool) {
        let key = Key { step: 0, ..self.key(SLOW_TICK) };
        self.habits.get(ctx, key, Key::same, move |h| {
            let live = live(h);
            let (_, from, to) = key.choice.days(key.today, h.first_day(&live).unwrap_or(key.today));
            // Days still to come are no days without music.
            let to = to.min(key.today + 1);
            let mut habits = h.plays.habits(from, to, &live);
            // Songs skipped before they counted are no plays, but they were skipped.
            let early = skips(&folder(), from, to);
            habits.skipped = (habits.skipped.0 + early, habits.skipped.1 + early);
            habits
        })
    }
}
/// A day as the app writes dates.
pub(crate) fn date(day: i64, year: bool) -> String {
    let (y, m, d) = model::civil_from_days(day);
    pages::day(&format!("{y:04}-{m:02}-{d:02}"), year)
}
pub(crate) fn month(m: i64) -> &'static str {
    tr(MONTHS[(m - 1).clamp(0, 11) as usize])
}
pub(crate) fn short_month(m: i64) -> String {
    month(m).chars().take(3).collect()
}
pub(crate) fn period(span: Span, back: i64, from: i64, to: i64) -> String {
    match (span, back) {
        (Span::Day, 0) => tr("Today").into(),
        (Span::Day, 1) => tr("Yesterday").into(),
        (Span::Day, _) => date(from, true),
        (Span::Week, 0) => tr("This week").into(),
        (Span::Week, 1) => tr("Last week").into(),
        (Span::Week, _) => format!("{} – {}", date(from, false), date(to - 1, true)),
        (Span::Month, _) => {
            let (y, m, _) = model::civil_from_days(from);
            format!("{} {y}", month(m))
        }
        (Span::Year, _) => model::civil_from_days(from).0.to_string(),
    }
}
pub(crate) fn percent(n: u64) -> String {
    if i18n::current() == i18n::Language::Turkish {
        format!("%{n}")
    } else {
        format!("{n}%")
    }
}
/// The day a bar of the chart begins on.
fn bar_day(s: &Summary, i: usize) -> i64 {
    ledger::edges(s.grain, s.from, s.to).get(i).map_or(s.to, |t| t.div_euclid(DAY))
}
/// The span a bar of the chart opens, and how many spans before the one of `today` it is: a day, a
/// week, a month or a year. A bar of a day is an hour, and opens none.
fn bar_span(s: &Summary, i: usize, today: i64) -> Option<(Span, i64)> {
    let day = bar_day(s, i);
    let months = |day: i64| {
        let (y, m, _) = model::civil_from_days(day);
        y * 12 + m
    };
    let (span, back) = match s.grain {
        Grain::Hour => return None,
        Grain::Day => (Span::Day, today - day),
        Grain::Week => (Span::Week, (Span::Week.days(today, 0).0 - Span::Week.days(day, 0).0) / 7),
        Grain::Month => (Span::Month, months(today) - months(day)),
        Grain::Year => (Span::Year, model::civil_from_days(today).0 - model::civil_from_days(day).0),
    };
    Some((span, back.max(0)))
}
fn weekday(day: i64) -> &'static str {
    // 1970-01-01 was a Thursday.
    tr(WEEKDAYS[(day + 3).rem_euclid(7) as usize])
}
/// What a bar of the chart stands for, under it. Of many bars only some have a label.
fn bar_label(s: &Summary, i: usize) -> Option<String> {
    let n = s.bars.len();
    let day = bar_day(s, i);
    let (y, m, d) = model::civil_from_days(day);
    let some = |most: usize| i % n.div_ceil(most).max(1) == 0;
    // "Dec 21", which is short enough for a phone.
    let short = || if i18n::current() == i18n::Language::English { format!("{} {d}", short_month(m)) } else { date(day, false) };
    match s.grain {
        Grain::Hour => (i % 6 == 0).then(|| format!("{i:02}")),
        Grain::Day if s.reach == Span::Month.into() => ([0, 4, 9, 14, 19, 24].contains(&i) || i + 1 == n).then(|| (i + 1).to_string()),
        Grain::Day if n <= 7 => Some(weekday(day).into()),
        Grain::Day | Grain::Week => some(6).then(short),
        Grain::Month if s.reach == Span::Year.into() => Some(short_month(m)),
        // The year where it begins.
        Grain::Month => some(12).then(|| if m == 1 { y.to_string() } else { short_month(m) }),
        Grain::Year => some(12).then(|| y.to_string()),
    }
}
/// What a bar of the chart stands for, in its tooltip.
fn bar_name(s: &Summary, i: usize) -> String {
    let day = bar_day(s, i);
    let (y, m, _) = model::civil_from_days(day);
    match s.grain {
        Grain::Hour => format!("{i:02}:00"),
        Grain::Day if s.reach == Span::Month.into() => date(day, false),
        Grain::Day => format!("{} {}", weekday(day), date(day, false)),
        Grain::Week => day_range(day, s.grain.next(day).min(s.to)),
        Grain::Month if s.reach == Span::Year.into() => month(m).into(),
        Grain::Month => format!("{} {y}", month(m)),
        Grain::Year => y.to_string(),
    }
}
/// "December 1 – December 30, 2026", the days from `from` up to `to`.
pub(crate) fn day_range(from: i64, to: i64) -> String {
    let last = (to - 1).max(from);
    if last == from {
        return date(from, true);
    }
    let years = model::civil_from_days(from).0 != model::civil_from_days(last).0;
    format!("{} – {}", date(from, years), date(last, true))
}
/// The name of the days a summary is of, which are `back` spans before those of today.
pub(crate) fn title(reach: Reach, back: i64, from: i64, to: i64) -> String {
    match reach {
        Reach::Span(span) => period(span, back, from, to),
        Reach::All => tr("All time").into(),
        Reach::Days => day_range(from, to),
    }
}
impl Desk {
    /// What was heard on this computer in a day, a week, a month or a year, in days chosen, or
    /// ever: at a glance, everything of it, or how it was heard.
    pub fn stats_page(&mut self, ui: &mut Ui) {
        ui.spacing = 0.;
        page_title(ui, tr("Stats"));
        ui.space(14.);
        self.stats_tabs(ui);
        ui.space(24.);
        let today = today();
        let tab = self.v.stats.tab;
        if tab == insights::Tab::Community {
            self.stats_community(ui);
            return ui.space(12.);
        }
        if tab == insights::Tab::Overview {
            // The year day by day. A day pressed there is the day shown below.
            let calendar = self.v.stats.index.calendar(ui.ctx);
            let choice = self.v.stats.choice;
            let chosen = (choice.reach == Span::Day.into()).then(|| today - choice.back);
            if let Some(day) = history::calendar(ui, calendar.as_deref(), chosen) {
                self.v.stats.choice = Choice { chosen: choice.chosen, ..Choice::of(Span::Day, (today - day).max(0)) }
            }
            ui.space(10.);
            history::streak_line(ui, calendar.as_deref());
            ui.space(26.);
        }
        self.stats_reach(ui, today);
        ui.space(18.);
        match tab {
            insights::Tab::Overview => self.stats_overview(ui, today),
            insights::Tab::Habits => self.stats_habits(ui),
            tab => self.stats_list(ui, tab),
        }
        ui.space(12.)
    }
    /// The days, the weeks, the months, the years, all of it, or days to choose.
    fn stats_reach(&mut self, ui: &mut Ui, today: i64) {
        let labels = Reach::ALL.map(|r| tr(r.label()));
        let was = self.v.stats.choice;
        let mut n = Reach::ALL.iter().position(|r| *r == was.reach).unwrap_or(0);
        let w = ui.available_width().min(560.);
        let control = Segmented::new(&mut n, &labels).width(w);
        // Equal parts are too narrow for the long names on a phone.
        if !ui.add(if w < 440. { control.fit() } else { control }).changed() {
            return;
        }
        let reach = Reach::ALL[n.min(Reach::ALL.len() - 1)];
        // The days chosen before are still chosen. Before that it is the last month or so.
        let chosen = if was.chosen.1 > was.chosen.0 { was.chosen } else { (today - 29, today + 1) };
        self.v.stats.choice = Choice { reach, back: 0, chosen };
        self.v.stats.picker = (reach == Reach::Days).then(|| insights::Picker::at(chosen.1 - 1))
    }
    /// Looks again soon when something is on its way, and while a song plays, which counts in what
    /// is shown while it does and may come to count.
    pub(crate) fn stats_soon(&self, ui: &mut Ui, busy: bool) {
        if busy {
            ui.ctx.request_repaint_after(Duration::from_millis(60))
        } else if self.v.stats.choice.going(today()) && sounding() {
            ui.ctx.request_repaint_after(Duration::from_secs(1))
        }
    }
    /// The summary of the span.
    fn stats_overview(&mut self, ui: &mut Ui, today: i64) {
        let (summary, busy) = self.v.stats.summary(ui.ctx);
        self.stats_period(ui, summary.as_deref());
        self.stats_soon(ui, busy);
        let Some(s) = summary else { return stats_wait(ui) };
        if s.plays == 0 {
            stats_empty(ui)
        } else {
            ui.space(18.);
            stats_tiles(ui, &s);
            ui.space(30.);
            section_title(ui, tr("When you listened"));
            ui.space(10.);
            // An hour pressed shows what was heard in it; pressed again, it is put away. A day, a
            // week, a month or a year pressed is the one shown.
            let mut picked = self.v.stats.hour.filter(|&(day, _)| s.grain == Grain::Hour && day == s.from).map(|(_, h)| h);
            if let Some(i) = stats_chart(ui, &s, picked) {
                match bar_span(&s, i, today) {
                    Some((span, back)) => {
                        self.v.stats.choice = Choice { chosen: self.v.stats.choice.chosen, ..Choice::of(span, back) };
                        self.v.stats.hour = None
                    }
                    None => {
                        picked = (picked != Some(i)).then_some(i);
                        self.v.stats.hour = picked.map(|h| (s.from, h))
                    }
                }
            }
            if let Some(hour) = picked {
                self.stats_hour(ui, &s, hour)
            }
            self.stats_top(ui, insights::Tab::Songs, tr("Top songs"), &s.top_songs, s.songs);
            self.stats_top(ui, insights::Tab::Artists, tr("Top artists"), &s.top_artists, s.artists);
            self.stats_top(ui, insights::Tab::Albums, tr("Top albums"), &s.top_albums, s.albums);
        }
        self.compare_section(ui);
        ui.space(30.);
        para(ui, tr("Fourify counts what you play from Spotify, YouTube Music and your files once a song has played for 30 seconds, and what your other devices play on Spotify. Your devices on this account share these stats, encrypted."));
        if RECENT_DENIED.load(Ordering::Relaxed) || self.v.stats.grant != Grant::Idle {
            ui.space(10.);
            para(ui, tr("To count what your other devices play while Fourify is closed, Spotify has to allow it once."));
            ui.space(10.);
            self.stats_grant(ui)
        }
    }    /// The ask of Spotify to allow the plays of other devices, without signing out.
    fn stats_grant(&mut self, ui: &mut Ui) {
        let cancel = |board: &mut Board| {
            GRANT.fetch_add(1, Ordering::Relaxed);
            board.asking = None;
            board.grant = Grant::Idle
        };
        match self.v.stats.grant.clone() {
            Grant::Asking => {
                para(ui, tr("Asking Spotify for a code…"));
                ui.space(8.);
                if action(ui, tr("Cancel"), Icon::Close, false) {
                    cancel(&mut self.v.stats)
                }
            }
            Grant::Waiting { code, url, end } => {
                let secs = end.saturating_duration_since(Instant::now()).as_secs();
                let time = format!("{}:{:02}", secs / 60, secs % 60);
                para(ui, &tf("Approve on the Spotify page that opened. Code: {code}  ·  {time}", &[("code", &code), ("time", &time)]));
                ui.space(8.);
                ui.horizontal(|ui| {
                    if action(ui, tr("Open in browser"), Icon::Link, true) && url.starts_with("https://") {
                        ui.ctx.host_commands.push(rust_glass::context::HostCommand::OpenUrl(url.clone()))
                    }
                    if action(ui, tr("Cancel"), Icon::Close, false) {
                        cancel(&mut self.v.stats)
                    }
                });
                ui.ctx.request_repaint_after(Duration::from_millis(500))
            }
            grant => {
                if let Grant::Failed(why) = grant {
                    para(ui, why);
                    ui.space(8.);
                }
                if action(ui, tr("Allow on Spotify"), Icon::Check, true) {
                    self.v.stats.grant = Grant::Asking;
                    self.v.stats.asking = Some(self.jobs.grant())
                }
            }
        }
    }
    /// The days on show, the way to those before them and back, and to share `shown` of them.
    pub(crate) fn stats_period(&mut self, ui: &mut Ui, shown: Option<&Summary>) {
        let a = row(ui, 36.);
        let today = today();
        let choice = self.v.stats.choice;
        let (_, from, to) = choice.days(today, today);
        // Nothing is before or after all that was heard.
        let left = if choice.reach == Reach::All { 0. } else { 80. };
        if left > 0. {
            if icon(ui, "stats-earlier", sub(a, 0., 2., 32., 32.), Icon::ChevronLeft, tr("Earlier"), false) {
                self.v.stats.choice = choice.earlier()
            }
            // Nothing is heard in what is still to come.
            let last = choice.going(today);
            let opacity = ui.opacity;
            if last {
                ui.opacity *= 0.35
            }
            let later = icon(ui, "stats-later", sub(a, 36., 2., 32., 32.), Icon::ChevronRight, tr("Later"), false);
            ui.opacity = opacity;
            if later && !last {
                self.v.stats.choice = choice.later(today)
            }
        }
        let mut right = a.width();
        // A card of what was heard, for days with something in them.
        if let Some(s) = shown.filter(|s| s.plays > 0) {
            right -= 32.;
            if icon(ui, "stats-share", sub(a, right, 2., 32., 32.), Icon::Share, tr("Share"), false) {
                self.share_stats(ui.ctx, s)
            }
            right -= 8.
        }
        if choice.reach == Reach::Days {
            right -= 32.;
            let open = self.v.stats.picker.is_some();
            if icon(ui, "stats-pick", sub(a, right, 2., 32., 32.), Icon::Calendar, tr("Choose days"), open) {
                self.v.stats.picker = (!open).then(|| insights::Picker::at(to - 1))
            }
            right -= 8.
        }
        text(ui, sub(a, left, 0., (right - left).max(0.), 36.), &title(choice.reach, choice.back, from, to), 18., Weight::Bold, WHITE);
        if choice.reach == Reach::Days {
            self.stats_days(ui, today)
        }
    }    /// What was heard in an hour of the day, pressed on its chart: each song when it began, and
    /// how long it played in that hour.
    fn stats_hour(&mut self, ui: &mut Ui, s: &Summary, hour: usize) {
        let heard = heard_in(s, hour);
        if heard.is_empty() {
            return;
        }
        ui.space(24.);
        let a = row(ui, 32.);
        let title = format!("{hour:02}:00 – {:02}:00", (hour + 1) % 24);
        mark_heading(ui, a, &title);
        text(ui, sub(a, 0., 0., a.width() - 44., 32.), &title, section_size(), Weight::Bold, WHITE);
        if icon(ui, "stats-hour-close", sub(a, a.width() - 32., 0., 32., 32.), Icon::Close, tr("Close"), false) {
            self.v.stats.hour = None
        }
        ui.space(8.);
        for (n, (p, ms)) in heard.into_iter().enumerate() {
            let a = row(ui, 58.);
            let w = a.width();
            if let Some(route) = Route::link(&p.uri) {
                let (hit, h) = hit_line(ui, ("stats-hour", hour, n), a, &p.title);
                ui.painter().fill(a, 10., Color::white(0.07 * h));
                if hit.clicked() {
                    self.go(route)
                }
            }
            let began = p.local().rem_euclid(DAY);
            let clock = format!("{:02}:{:02}", began / HOUR, began % HOUR / 60_000);
            center(ui, sub(a, 0., 0., 48., 58.), &clock, 13.5, Weight::Medium, MUTED);
            self.cover(ui, sub(a, 54., 7., 44., 44.), &cover(&p.art), false, Icon::Music);
            let artists = p.artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ");
            let time = format_duration_long(ms);
            // A narrow page has the time under the name.
            let narrow = w < 440.;
            let words = if narrow { w - 116. } else { w - 110. - 110. };
            let detail = match (narrow, artists.is_empty()) {
                (true, true) => time.clone(),
                (true, false) => format!("{artists} · {time}"),
                (false, _) => artists,
            };
            if detail.is_empty() {
                text(ui, sub(a, 110., 0., words, 58.), &p.title, 15., Weight::Semibold, WHITE)
            } else {
                text(ui, sub(a, 110., 9., words, 22.), &p.title, 15., Weight::Semibold, WHITE);
                text(ui, sub(a, 110., 30., words, 20.), &detail, 13., Weight::Regular, MUTED)
            }
            if !narrow {
                right(ui, sub(a, w - 110., 0., 98., 58.), &time, 13., Weight::Regular, MUTED)
            }
        }
    }
    /// A top list of the songs, the artists or the albums, with the way to `tab`, which has all
    /// `count` of them.
    fn stats_top(&mut self, ui: &mut Ui, tab: insights::Tab, title: &str, list: &[Ranked], count: usize) {
        if list.is_empty() {
            return;
        }
        ui.space(30.);
        let a = row(ui, 32.);
        mark_heading(ui, a, title);
        let mut room = a.width();
        if count > list.len() {
            let label = tr("Show all");
            let w = ui.ctx.measure(label, 13., Weight::Semibold).x.ceil() + 12.;
            room -= w + 8.;
            let b = sub(a, a.width() - w, 2., w, 28.);
            let (r, h) = hit(ui, ("stats-all", tab), b, label);
            center(ui, b, label, 13., Weight::Semibold, MUTED.lerp(WHITE, h));
            if r.clicked() {
                self.v.stats.tab = tab;
                self.v.stats.top = true
            }
        }
        text(ui, sub(a, 0., 0., room, 32.), title, section_size(), Weight::Bold, WHITE);
        ui.space(8.);
        for (n, r) in list.iter().enumerate() {
            let a = row(ui, ROW);
            self.stats_row(ui, ("stats-top", tab, n), a, r, RowLook { place: n as u32 + 1, round: tab == insights::Tab::Artists, ..Default::default() })
        }
    }
    /// A line of a list: its place, its cover, and how often and how long it was heard. Pressed, it
    /// opens its page.
    pub(crate) fn stats_row(&mut self, ui: &mut Ui, key: impl Hash, a: Rect, r: &Ranked, look: RowLook) {
        let w = a.width();
        if let Some(route) = Route::link(&r.uri) {
            let (hit, h) = hit_line(ui, key, a, &r.name);
            ui.painter().fill(a, 10., Color::white(0.07 * h));
            if hit.clicked() {
                self.go(route)
            }
        }
        // Long lists have places with many digits.
        let size = if look.place < 1_000 { 15. } else { 12. };
        let y = if look.moved.is_some() { 10. } else { 18. };
        center(ui, sub(a, -2., y, 38., 22.), &look.place.to_string(), size, Weight::Bold, MUTED);
        if let Some(moved) = look.moved {
            insights::moved(ui, sub(a, -2., 32., 38., 14.), moved)
        }
        let fallback = if look.round { Icon::User } else { Icon::Music };
        let art = look.art.unwrap_or_else(|| cover(&r.art));
        self.cover(ui, sub(a, 42., 7., 44., 44.), &art, look.round, fallback);
        let plays = i18n::tn("{count} play", "{count} plays", u64::from(r.plays));
        let time = format_duration_long(r.ms);
        let (main, other) = if look.by_time { (time, plays) } else { (plays, time) };
        // A narrow page has the plays, or the time of a list by the time, under the name.
        let narrow = w < 440.;
        let words = if narrow { w - 104. } else { w - 98. - 150. };
        let detail = match (narrow, r.detail.is_empty()) {
            (true, true) => main.clone(),
            (true, false) => format!("{} · {main}", r.detail),
            (false, _) => r.detail.clone(),
        };
        if detail.is_empty() {
            text(ui, sub(a, 98., 0., words, ROW), &r.name, 15., Weight::Semibold, WHITE)
        } else {
            text(ui, sub(a, 98., 9., words, 22.), &r.name, 15., Weight::Semibold, WHITE);
            text(ui, sub(a, 98., 30., words, 20.), &detail, 13., Weight::Regular, MUTED)
        }
        if !narrow {
            right(ui, sub(a, w - 150., 9., 138., 22.), &main, 14., Weight::Medium, WHITE);
            right(ui, sub(a, w - 150., 30., 138., 20.), &other, 13., Weight::Regular, MUTED)
        }
    }
}

/// The height of a line of a list.
pub(crate) const ROW: f32 = 58.;
/// How a line of a list is shown.
#[derive(Default)]
pub(crate) struct RowLook {
    pub place: u32,
    pub moved: Option<insights::Moved>,
    /// A round cover, of an artist.
    pub round: bool,
    /// The time comes before the plays.
    pub by_time: bool,
    /// A cover that is not the one of the plays.
    pub art: Option<ImageSet>,
}
/// While the first summary, list or habits are worked out.
pub(crate) fn stats_wait(ui: &mut Ui) {
    ui.space(60.);
    let a = row(ui, 40.);
    spinner(ui, a.center(), 1.)
}
/// Nothing was heard in the days on show.
pub(crate) fn stats_empty(ui: &mut Ui) {
    ui.space(24.);
    state(ui, Icon::Chart, tr("Nothing heard yet"), tr("Songs you listen to for at least 30 seconds show up here."), None);
}
/// A number and what it is of, 92 points high, `x` points from its edges.
pub(crate) fn tile(ui: &mut Ui, b: Rect, x: f32, value: &str, label: &str) {
    surface(ui, b, 16., 0.);
    text(ui, sub(b, x, 14., b.width() - 2. * x, 40.), value, 28., Weight::Bold, WHITE);
    text(ui, sub(b, x, 56., b.width() - 2. * x, 20.), label, 13.5, Weight::Medium, MUTED)
}
/// The time, the plays, the songs and the artists of the span.
fn stats_tiles(ui: &mut Ui, s: &Summary) {
    let tiles = [
        (format_count(s.ms / 60_000), tr("Minutes listened")),
        (format_count(u64::from(s.plays)), tr("Plays")),
        (format_count(s.songs as u64), tr("Songs")),
        (format_count(s.artists as u64), tr("Artists")),
    ];
    let cols = if ui.available_width() < 560. { 2 } else { 4 };
    for (n, b) in cells(ui, tiles.len(), cols, vec2(12., 12.), 92.) {
        let (value, label) = &tiles[n];
        tile(ui, b, 18., value, label)
    }
    let change = if s.before > 0 { (s.ms as f64 / s.before as f64 - 1.) * 100. } else { 0. };
    let n = change.abs().round() as u64;
    if n > 0 {
        let pattern = if change > 0. { "{percent} more than the period before" } else { "{percent} less than the period before" };
        ui.space(12.);
        let a = row(ui, 20.);
        text(ui, a, &tf(pattern, &[("percent", &percent(n))]), 14., Weight::Regular, MUTED)
    }
}

/// The time heard in each part of the span, as bars. A bar with something heard in it can be
/// pressed, and the hour `picked` stands out. Returns the one pressed.
fn stats_chart(ui: &mut Ui, s: &Summary, picked: Option<usize>) -> Option<usize> {
    const HIGH: f32 = 170.;
    let a = row(ui, HIGH);
    let n = s.bars.len().max(1);
    let gap = if n > 16 { 3. } else { 6. };
    let w = ((a.width() - gap * (n - 1) as f32) / n as f32).max(2.);
    let most = s.bars.iter().copied().max().unwrap_or(0).max(1);
    let base = a.bottom() - 24.;
    let room = HIGH - 24. - 8.;
    let mut pressed = None;
    for (i, &ms) in s.bars.iter().enumerate() {
        let x = a.left() + i as f32 * (w + gap);
        let h = if ms == 0 { 3. } else { (ms as f32 / most as f32 * room).max(6.) };
        let bar = rect(x, base - h, w, h);
        let column = rect(x, a.top(), w + gap, base - a.top());
        let tip = format!("{} · {}", bar_name(s, i), format_duration_long(ms));
        let (r, t) = if ms > 0 {
            hit(ui, ("stats-bar", i), column, &tip)
        } else {
            let id = ui.make_id(("stats-bar", i));
            let r = ui.interact(id, column, Sense::Hover);
            let t = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
            (r, t)
        };
        if r.clicked() && ms > 0 {
            pressed = Some(i)
        }
        let lit = match picked {
            Some(p) if p == i => 1.,
            Some(_) => 0.3 + 0.4 * t,
            None => 0.6 + 0.4 * t,
        };
        let color = if ms == 0 { Color::white(0.1) } else { accent_color().fade(lit) };
        ui.painter().fill(bar, (w * 0.5).min(6.), color);
        if r.hovered {
            tooltip(ui.ctx, r.id, bar, &tip)
        }
        if let Some(label) = bar_label(s, i) {
            // A label of the first or the last bar stays on the page.
            let wide = ui.ctx.measure(&label, 11.5, Weight::Medium).x.ceil() + 2.;
            let left = (x + (w - wide) * 0.5).clamp(a.left() - 4., (a.right() + 4. - wide).max(a.left() - 4.));
            center(ui, rect(left, base + 6., wide, 16.), &label, 11.5, Weight::Medium, MUTED)
        }
    }
    pressed
}

#[cfg(all(test, feature = "lab"))]
mod frames {
    use super::*;
    use rust_glass::headless::Headless;

    struct Demo(Desk, ImageId, Summary, Option<usize>);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.1, 0x8056fa);
            let s = self.2.clone();
            let picked = self.3;
            region(ctx, "page", rect(24., 16., ctx.screen.width() - 48., ctx.screen.height() - 32.), |ui| {
                ui.spacing = 0.;
                section_title(ui, tr("When you listened"));
                ui.space(10.);
                stats_chart(ui, &s, picked);
                if let Some(hour) = picked {
                    self.0.stats_hour(ui, &s, hour)
                }
            });
        }
    }

    /// The chart of a day with an hour pressed, and what was heard in it, wide and narrow.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn hour_frames() {
        assert!(crate::lab::fixture::active());
        std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
        let out = PathBuf::from(std::env::var_os("LAB_OUT").unwrap());
        let today = model::days_from_civil(2026, 12, 27);
        let song = |n: u32, title: &str, artist: &str, h: i64, m: i64, ms: u64| Play {
            at: (today * DAY + h * HOUR + m * 60_000 - 180 * 60_000) as u64,
            ms,
            tz: 180,
            uri: format!("spotify:track:t{n}"),
            title: title.into(),
            artists: vec![ArtistRef { uri: format!("spotify:artist:a{n}"), name: artist.into() }],
            ..Default::default()
        };
        let plays = vec![
            song(1, "Midnight City", "Night Band", 0, 12, 240_000),
            song(2, "A song with a title much too long to fit in one line of this page at all", "Ada, Bo", 0, 52, 600_000),
            song(3, "Slow Lights", "Cy", 1, 4, 200_000),
            song(4, "Ocean Hours", "Dee", 1, 45, 208 * 60_000),
            song(5, "Paper Roads", "Eli", 5, 20, 180_000),
        ];
        let s = summarize(Span::Day, today, today + 1, &plays, 0);
        for (tag, w, lang) in [("wide-en", 900u32, Language::English), ("narrow-tr", 420, Language::Turkish)] {
            let h = 760u32;
            let mut host = Headless::new(w, h, 1.).unwrap();
            host.ctx.theme.dark = true;
            Look::of(Skin::Glass, &Default::default()).apply(&mut host.ctx);
            let desk = Desk::new(AuthSession::from_default().await.unwrap());
            i18n::set(lang);
            let g = glow(&mut host.ctx);
            let mut app = Demo(desk, g, s.clone(), Some(1));
            for _ in 0..20 {
                host.step(&mut app, 1. / 60., &[]);
            }
            let frame = image::RgbaImage::from_raw(w, h, host.pixels()).unwrap();
            frame.save(out.join(format!("hour-{tag}.png"))).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(uri: &str, length: u64, generation: u64, playing: bool) -> PlayerState {
        PlayerState {
            now_playing: Some(Track {
                uri: uri.into(),
                title: format!("Title of {uri}"),
                artists: vec![ArtistRef { uri: "spotify:artist:a".into(), name: "Ada".into() }],
                duration_ms: length,
                ..Default::default()
            }),
            playing,
            duration_ms: length,
            playback_generation: generation,
            ..Default::default()
        }
    }
    /// Looks at `s` every second for `seconds`, and gives back what ended.
    fn listen(t: &mut Tracker, s: &PlayerState, start: Instant, from: u64, seconds: u64) -> Vec<Play> {
        (from..from + seconds)
            .filter_map(|n| t.observe(s, start + Duration::from_secs(n), 1_000_000 + n * 1000, || 180))
            .collect()
    }

    #[test]
    fn a_song_counts_after_30_seconds_or_half_of_it() {
        assert!(counts(30_000, 200_000) && !counts(29_999, 200_000));
        assert!(counts(10_000, 20_000) && !counts(9_000, 20_000));
        assert!(!counts(500, 800), "a blip is no play");
        assert!(!counts(20_000, 0), "a song of no length needs its 30 seconds");
    }

    #[test]
    fn plays_end_when_the_next_song_begins() {
        let start = Instant::now();
        let mut t = Tracker::new();
        let a = song("spotify:track:a", 200_000, 1, true);
        assert!(listen(&mut t, &a, start, 0, 41).is_empty());
        // Skipped after 10 seconds: no play. A plays until the second b is seen.
        let b = song("spotify:track:b", 200_000, 2, true);
        let ended = listen(&mut t, &b, start, 41, 10);
        assert_eq!(ended.len(), 1);
        assert_eq!((ended[0].uri.as_str(), ended[0].ms, ended[0].tz, ended[0].at), ("spotify:track:a", 41_000, 180, 1_000_000));
        assert_eq!(ended[0].artists[0].name, "Ada");
        assert_eq!((ended[0].length, ended[0].ending), (200_000, Ending::Skip));
        assert_eq!(t.skipped(), None, "a counted");
        let c = song("spotify:track:c", 200_000, 3, true);
        assert!(listen(&mut t, &c, start, 51, 1).is_empty(), "b was skipped");
        let b = t.skipped().expect("b was skipped");
        assert_eq!((b.uri.as_str(), b.ms, b.length, b.ending), ("spotify:track:b", 10_000, 200_000, Ending::Skip));
        assert_eq!(t.skipped(), None, "once");
        // The same song again is another play.
        let again = song("spotify:track:c", 200_000, 4, true);
        assert_eq!(listen(&mut t, &c, start, 52, 35).len(), 0);
        assert_eq!(listen(&mut t, &again, start, 87, 1).len(), 1);
    }

    #[test]
    fn a_song_on_repeat_is_a_play_each_time() {
        let start = Instant::now();
        let mut t = Tracker::new();
        let mut on = song("spotify:track:loop", 60_000, 1, true);
        assert!(listen(&mut t, &on, start, 0, 60).is_empty());
        // Repeat-one begins it again in place: the same song and generation, a song more ended.
        on.finished_serial += 1;
        let first = listen(&mut t, &on, start, 60, 60);
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].ms, first[0].at), (60_000, 1_000_000));
        on.finished_serial += 1;
        let second = listen(&mut t, &on, start, 120, 1);
        assert_eq!(second.len(), 1);
        assert_eq!((second[0].ms, second[0].at), (60_000, 1_000_000 + 60_000), "it began when it began again");
    }

    /// How a play of a song of 200 seconds ended that was heard for 100 seconds up to `position`,
    /// when `next` is what the player does then.
    fn ended_as(position: u64, next: PlayerState) -> Ending {
        let start = Instant::now();
        let mut t = Tracker::new();
        let a = PlayerState { position_ms: position, ..song("spotify:track:a", 200_000, 1, true) };
        listen(&mut t, &a, start, 0, 100);
        t.observe(&next, start + Duration::from_secs(100), 0, || 0).expect("a play").ending
    }

    #[test]
    fn a_play_knows_how_it_ended() {
        let next = || song("spotify:track:b", 200_000, 2, true);
        assert_eq!(ended_as(120_000, next()), Ending::Skip);
        assert_eq!(ended_as(192_000, next()), Ending::Done, "the last seconds of it are its end");
        // The player tells of an end by itself, as when one song is mixed into the next early.
        assert_eq!(ended_as(150_000, PlayerState { finished_serial: 1, ..next() }), Ending::Done);
        assert_eq!(ended_as(120_000, PlayerState::default()), Ending::Stop, "nothing plays");
        assert_eq!(ended_as(120_000, song("spotify:track:a", 200_000, 2, true)), Ending::Stop, "from its start again");
        // The words of the DJ in its place.
        let mut dj = next();
        dj.now_playing.as_mut().unwrap().narration = Some(rustify_core::dj::Clip::from_mp3(Vec::new(), "Up next".into()));
        assert_eq!(ended_as(120_000, dj), Ending::Skip);
        // The last fifth of a short one, not ten seconds of it.
        let start = Instant::now();
        let mut t = Tracker::new();
        listen(&mut t, &PlayerState { position_ms: 12_000, ..song("spotify:track:s", 20_000, 1, true) }, start, 0, 12);
        assert_eq!(t.observe(&next(), start + Duration::from_secs(12), 0, || 0).unwrap().ending, Ending::Skip);
        // Fourify closes.
        let mut t = Tracker::new();
        listen(&mut t, &PlayerState { position_ms: 50_000, ..song("spotify:track:a", 200_000, 1, true) }, start, 0, 50);
        let p = t.finish(start + Duration::from_secs(50)).unwrap();
        assert_eq!((p.ending, p.length), (Ending::Stop, 200_000));
        assert!(t.skipped().is_none());
        // One that only began is no skip of a song heard.
        let mut t = Tracker::new();
        listen(&mut t, &song("spotify:track:a", 200_000, 1, true), start, 0, 1);
        t.observe(&next(), start + Duration::from_millis(500), 0, || 0);
        assert!(t.skipped().is_none());
    }

    #[test]
    fn a_play_knows_where_it_was_played_from() {
        let from = |s: &PlayerState, jam: bool| {
            let start = Instant::now();
            let mut t = Tracker::new();
            t.jam = jam;
            listen(&mut t, s, start, 0, 60);
            let p = t.going().expect("it counts");
            (p.from, p.from_name, p.source, p.shuffle, p.jam)
        };
        let list = |uri: &str, name: &str| PlayerState { context_uri: uri.into(), context_label: name.into(), ..song("spotify:track:a", 200_000, 1, true) };
        let told = |uri: &str, name: &str, source: &str, shuffle, jam| (uri.to_string(), name.to_string(), source.to_string(), shuffle, jam);
        let mut s = list("spotify:playlist:p", "Road trip");
        assert_eq!(from(&s, false), told("spotify:playlist:p", "Road trip", "", false, false));
        s.shuffle = true;
        assert_eq!(from(&s, true), told("spotify:playlist:p", "Road trip", "", true, true));
        s.source = SongSource::Autoplay;
        assert_eq!(from(&s, false), told("spotify:playlist:p", "Road trip", AUTOPLAY, true, false));
        s.source = SongSource::Queue;
        assert_eq!(from(&s, false), told("", "", QUEUE, true, false), "not from the list behind the queue");
        assert_eq!(from(&list("", "Title of spotify:track:a"), false), told("", "", "", false, false), "a song alone");
        assert_eq!(from(&list("spotify:track:a", "Jam"), true), told("", "", "", false, true));
        assert_eq!(from(&list("", "Search results"), false).1, "Search results");
        // One who joins in the middle of a song hears the rest of it together.
        let start = Instant::now();
        let mut t = Tracker::new();
        let s = list("spotify:playlist:p", "Road trip");
        listen(&mut t, &s, start, 0, 40);
        t.jam = true;
        listen(&mut t, &s, start, 40, 2);
        assert!(t.going().unwrap().jam);
    }

    #[test]
    fn a_song_without_its_album_is_asked_for_once() {
        let start = Instant::now();
        let mut t = Tracker::new();
        let a = song("spotify:track:a", 200_000, 1, true);
        listen(&mut t, &a, start, 0, 5);
        assert_eq!(t.wants(), None, "it may be skipped at once");
        listen(&mut t, &a, start, 5, 2);
        assert_eq!(t.wants().as_deref(), Some("spotify:track:a"));
        assert_eq!(t.wants(), None);
        let album = AlbumRef { uri: "spotify:album:x".into(), name: "X".into() };
        let known = Known::of(&Track { album: Some(album.clone()), duration_ms: 199_000, ..Default::default() }).unwrap();
        t.tell("spotify:track:b", &known);
        listen(&mut t, &a, start, 7, 40);
        assert_eq!(t.going().unwrap().album, None, "told of another song");
        t.tell("spotify:track:a", &known);
        let p = t.finish(start + Duration::from_secs(47)).unwrap();
        assert_eq!((p.album, p.length), (Some(album.clone()), 200_000));
        // With its album, or of YouTube Music, there is nothing to ask.
        for (uri, album) in [("spotify:track:a", Some(album)), ("ytm:dQw4w9WgXcQ", None)] {
            let mut s = song(uri, 200_000, 2, true);
            s.now_playing.as_mut().unwrap().album = album;
            let mut t = Tracker::new();
            listen(&mut t, &s, start, 0, 30);
            assert_eq!(t.wants(), None);
        }
        assert_eq!(Known::of(&Track { title: "Unavailable track".into(), ..Default::default() }), None);
    }

    #[test]
    fn plays_of_other_versions_read() {
        let old = r#"{"at":1000000,"ms":60000,"tz":180,"uri":"spotify:track:a","title":"A","artists":[{"uri":"spotify:artist:a","name":"Ada"}]}"#;
        let p: Play = serde_json::from_str(old).unwrap();
        assert_eq!((p.length, p.ending, p.from.as_str(), p.shuffle, p.jam), (0, Ending::Unknown, "", false, false));
        assert_eq!(serde_json::to_string(&p).unwrap(), old, "and is written as it was");
        // One that tells more, in words not known here.
        let newer = old.replace("\"ms\":60000", r#""ms":60000,"length":200000,"ending":"rewound","mood":"blue""#);
        let p: Play = serde_json::from_str(&newer).unwrap();
        assert_eq!((p.length, p.ending), (200_000, Ending::Unknown));
        let full = Play { ending: Ending::Skip, from: "spotify:playlist:p".into(), from_name: "Road trip".into(), source: AUTOPLAY.into(), shuffle: true, jam: true, ..p };
        let line = serde_json::to_string(&full).unwrap();
        assert!(line.contains(r#""ending":"skip""#));
        assert_eq!(serde_json::from_str::<Play>(&line).unwrap(), full);
    }

    #[test]
    fn songs_skipped_are_kept_apart_from_the_plays() {
        let dir = std::env::temp_dir().join(format!("fourify-stats-{}", uuid::Uuid::new_v4()));
        let day = model::days_from_civil(2026, 12, 30);
        let heard = play("spotify:track:a", &["Ada"], day, 10, 60_000);
        let skipped = Play { ending: Ending::Skip, ..play("spotify:track:b", &["Bo"], day, 11, 9_000) };
        keep(&dir, &heard).unwrap();
        keep_skip(&dir, &skipped).unwrap();
        keep_skip(&dir, &skipped).unwrap();
        assert_eq!(plays(&dir, day - 1, day + 2), [heard.clone()]);
        assert_eq!(history::History::scan(&dir).days.values().map(|d| d.plays).sum::<u32>(), 1);
        assert_eq!(month_files(&dir), [dir.join("2026-12.jsonl")]);
        let kept = fs::read_to_string(dir.join("skips-2026-12.jsonl")).unwrap();
        assert_eq!(kept.lines().map(|l| serde_json::from_str::<Play>(l).unwrap()).collect::<Vec<_>>(), [skipped.clone(), skipped]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plays_get_the_album_and_the_length_they_lack() {
        let dir = std::env::temp_dir().join(format!("fourify-stats-{}", uuid::Uuid::new_v4()));
        let (november, december) = (model::days_from_civil(2026, 11, 30), model::days_from_civil(2026, 12, 2));
        let album = |n: &str| Some(AlbumRef { uri: format!("spotify:album:{n}"), name: n.to_uppercase() });
        assert!(lacking(&dir).is_none(), "nothing was heard");
        // `a` has its album in one play and none in another, `b` in none, and `c` is gone.
        let whole = Play { album: album("x"), length: 200_000, ..play("spotify:track:a", &["Ada"], november, 9, 60_000) };
        let bare = play("spotify:track:a", &["Ada"], november, 10, 60_000);
        let nameless = Play { album: Some(AlbumRef { uri: "spotify:album:y".into(), name: String::new() }), length: 180_000, ..play("spotify:track:b", &["Bo"], december, 11, 60_000) };
        let gone = play("spotify:track:c", &["Cy"], december, 12, 60_000);
        let video = play("ytm:dQw4w9WgXcQ", &["Dee"], december, 13, 60_000);
        for p in [&whole, &bare, &nameless, &nameless, &gone, &video] {
            keep(&dir, p).unwrap()
        }
        let file = dir.join("2026-12.jsonl");
        fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{broken\n").unwrap();
        fs::write(dir.join("2026-12.jsonl.bak"), b"older").unwrap();
        let before = fs::read_to_string(&file).unwrap();
        let l = lacking(&dir).unwrap();
        assert_eq!((l.ask.as_slice(), l.more), (["spotify:track:b".to_string(), "spotify:track:c".to_string()].as_slice(), false), "the plays tell of a");
        let mut known = l.known;
        let b = Known::of(&Track { album: album("y"), duration_ms: 181_000, ..Default::default() }).unwrap();
        known.entry("spotify:track:b".into()).or_default().add(b);
        assert_eq!(fill(&dir, &known, false).unwrap(), 3);
        let heard = plays(&dir, november, december + 1);
        assert_eq!(heard[0], whole);
        assert_eq!(heard[1], Play { album: album("x"), length: 200_000, ..bare });
        assert_eq!(heard[2], Play { album: album("y"), ..nameless.clone() }, "the length it had stays");
        assert_eq!((&heard[4], &heard[5]), (&gone, &video));
        assert!(fs::read_to_string(&file).unwrap().contains("{broken"));
        // As it was before is kept once, apart from what was kept before that.
        assert_eq!(fs::read_to_string(dir.join("2026-12.jsonl.fill.bak")).unwrap(), before);
        assert_eq!(fs::read_to_string(dir.join("2026-12.jsonl.bak")).unwrap(), "older");
        // Nothing more is known: no file is touched.
        let written = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(fill(&dir, &known, true).unwrap(), 0);
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), written);
        // From then on only the last two months are looked at.
        keep(&dir, &play("spotify:track:d", &["Ada"], november - 40, 10, 60_000)).unwrap();
        assert_eq!(lacking(&dir).unwrap().ask, ["spotify:track:c"]);
        keep(&dir, &play("spotify:track:d", &["Ada"], december, 14, 60_000)).unwrap();
        assert_eq!(lacking(&dir).unwrap().ask, ["spotify:track:c", "spotify:track:d"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_song_of_many_addresses_is_one_song() {
        let today = model::days_from_civil(2026, 12, 26);
        let of = |uri: &str, title: &str, artists: &[&str], hour: i64| Play { title: title.into(), ..play(uri, artists, today, hour, 60_000) };
        let plays = [
            of("spotify:track:single", "Halo", &["Ada"], 1),
            of("spotify:track:album", "HALO ", &["ada", "Bo"], 2),
            of("ytm:halo", "Halo", &["Ada"], 3),
            of("spotify:track:cover", "Halo", &["Bo"], 4),
            // Each album has an intro of its own, and a file may have no artist.
            of("spotify:track:i1", "Intro", &["Ada"], 5),
            of("spotify:track:i2", "Intro", &["Ada"], 6),
            of("spotify:local:1", "Track 01", &[], 7),
            of("spotify:local:2", "Track 01", &[], 8),
            // A song that got another name is still one.
            of("spotify:track:n", "Old Name", &["Cy"], 9),
            of("spotify:track:n", "New Name", &["Cy"], 10),
        ];
        let s = summarize(Span::Day, today, today + 1, &plays, 0);
        assert_eq!(s.songs, 7);
        let top = &s.top_songs[0];
        assert_eq!((top.uri.as_str(), top.name.as_str(), top.plays, top.ms), ("spotify:track:album", "Halo", 3, 180_000), "opened on Spotify");
        assert_eq!((s.top_songs[1].name.as_str(), s.top_songs[1].plays), ("New Name", 2));
        let mut h = history::History::default();
        plays.iter().for_each(|p| h.add(p));
        assert_eq!(h.mine("spotify:artist:Ada", 2026, &[]).unwrap().song, Some(("spotify:track:single".into(), "Halo".into(), 2)));
    }

    #[test]
    fn a_pause_and_a_sleep_are_not_heard() {
        let start = Instant::now();
        let mut t = Tracker::new();
        let paused = song("ytm:dQw4w9WgXcQ", 40_000, 1, false);
        listen(&mut t, &paused, start, 0, 100);
        let on = song("ytm:dQw4w9WgXcQ", 40_000, 1, true);
        listen(&mut t, &on, start, 100, 20);
        // The computer slept for an hour while it played.
        assert!(t.observe(&on, start + Duration::from_secs(3_720), 0, || 0).is_none());
        let p = t.finish(start + Duration::from_secs(3_721)).expect("it counts");
        assert_eq!(p.ms, 19_000 + STEP + 1_000);
        assert_eq!(p.at, 1_000_000 + 100_000, "it began when it was heard");
        assert!(t.finish(start).is_none());
    }

    #[test]
    fn the_play_that_goes_on_is_kept_aside_and_found_again() {
        let dir = std::env::temp_dir().join(format!("fourify-stats-{}", uuid::Uuid::new_v4()));
        let start = Instant::now();
        let mut t = Tracker::new();
        let mut aside = Aside::default();
        let a = song("spotify:track:a", 200_000, 1, true);
        let look = |t: &mut Tracker, aside: &mut Aside, s: &PlayerState, n: u64| {
            let now = start + Duration::from_secs(n);
            let ended = t.observe(s, now, 1_000_000 + n * 1000, || 180);
            aside.update(&dir, t.going().as_ref(), now);
            ended
        };
        for n in 0..30 {
            look(&mut t, &mut aside, &a, n);
        }
        assert!(!going_file(&dir).exists(), "not before it counts");
        for n in 30..100 {
            look(&mut t, &mut aside, &a, n);
        }
        let kept: Play = serde_json::from_slice(&fs::read(going_file(&dir)).unwrap()).unwrap();
        assert_eq!((kept.uri.as_str(), kept.at, kept.ms), ("spotify:track:a", 1_000_000, 90_000), "kept every half a minute");
        // Fourify broke here, and the next one keeps what was kept aside, once.
        fs::copy(going_file(&dir), dir.join("again.json")).unwrap();
        recover(&dir);
        assert!(!going_file(&dir).exists());
        fs::rename(dir.join("again.json"), going_file(&dir)).unwrap();
        recover(&dir);
        let day = kept.day();
        assert_eq!(plays(&dir, day - 1, day + 2), [kept]);
        // A play that ends is put away.
        let b = song("spotify:track:b", 200_000, 2, true);
        let (mut t, mut aside) = (Tracker::new(), Aside::default());
        for n in 0..40 {
            look(&mut t, &mut aside, &a, n);
        }
        assert!(going_file(&dir).exists());
        assert!(look(&mut t, &mut aside, &b, 40).is_some());
        assert!(!going_file(&dir).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_another_device_plays_is_heard() {
        let mut cluster = connect::ClusterView { active_device_id: "phone".into(), ..Default::default() };
        cluster.devices.push(connect::DeviceView { id: "phone".into(), name: "Pixel".into(), ..Default::default() });
        let p = &mut cluster.player;
        p.track.uri = "spotify:track:p".into();
        p.track.metadata.insert("title".into(), "Phone Song".into());
        p.track.metadata.insert("artist_name".into(), "Ada".into());
        p.track.artist_uri = "spotify:artist:ada".into();
        (p.duration_ms, p.is_playing, p.playback_id, p.timestamp_ms) = (200_000, true, "one".into(), 1_000_000);
        (p.playback_speed, p.context_uri, p.shuffle) = (1., "spotify:playlist:p".into(), true);
        p.context_metadata.insert("context_description".into(), "Road trip".into());
        let mut c = connect::ConnectState { local_id: "me".into(), enabled: true, connected: true, cluster: Some(cluster), ..Default::default() };
        let start = Instant::now();
        let mut t = Tracker::new();
        let mut look = |c: &connect::ConnectState, n: u64| {
            let wall = 1_000_000 + n * 1000;
            let (s, device) = heard_elsewhere(c, wall)?;
            t.device = device;
            t.observe(&s, start + Duration::from_secs(n), wall, || 180)
        };
        assert!((0..60).all(|n| look(&c, n).is_none()));
        // Connect away for a while: the song goes on as it was.
        c.connected = false;
        assert!((60..70).all(|n| look(&c, n).is_none()));
        c.connected = true;
        // A song begins from its start at the `n`th second.
        let next = |c: &mut connect::ConnectState, uri: &str, id: &str, n: u64| {
            let p = &mut c.cluster.as_mut().unwrap().player;
            (p.track.uri, p.playback_id, p.timestamp_ms) = (uri.into(), id.into(), 1_000_000 + n as i64 * 1000);
        };
        // Again from the start, on repeat.
        next(&mut c, "spotify:track:p", "two", 70);
        let one = look(&c, 70).expect("a play");
        assert_eq!((one.uri.as_str(), one.title.as_str(), one.device.as_str()), ("spotify:track:p", "Phone Song", "Pixel"));
        assert_eq!((one.ms, one.at, one.artists[0].name.as_str()), (59_000 + STEP, 1_000_000, "Ada"));
        assert_eq!((one.from.as_str(), one.from_name.as_str(), one.shuffle, one.length, one.ending), ("spotify:playlist:p", "Road trip", true, 200_000, Ending::Stop));
        // Long past the end of its song with no word from the phone, it is no longer heard.
        assert!((71..400).all(|n| look(&c, n).is_none()));
        next(&mut c, "spotify:ad:x", "three", 400);
        let two = look(&c, 400).expect("a play");
        assert_eq!(two.ms, 230_000, "up to half a minute past its end");
        assert_eq!(two.ending, Ending::Done);
        // This computer plays, and its own player counts that.
        next(&mut c, "spotify:track:q", "four", 401);
        assert!((401..440).all(|n| look(&c, n).is_none()));
        c.cluster.as_mut().unwrap().active_device_id = "me".into();
        assert_eq!(look(&c, 440).map(|p| p.uri), Some("spotify:track:q".into()));
        assert!(heard_elsewhere(&c, 0).unwrap().0.now_playing.is_none());
    }

    #[test]
    fn what_spotify_tells_was_heard_last_is_kept_once() {
        let day = model::days_from_civil(2026, 12, 29);
        let at = |h: i64, m: i64, s: i64| (day * DAY + h * HOUR + m * 60_000 + s * 1000) as u64;
        assert_eq!(parse_time("2026-12-29T10:15:30.123Z"), Some(at(10, 15, 30) + 123));
        assert_eq!(parse_time("2026-12-29T10:15:30Z"), Some(at(10, 15, 30)));
        assert_eq!(parse_time("2026-12-29T10:15:30.5Z"), Some(at(10, 15, 30) + 500));
        assert_eq!(parse_time("yesterday"), None);
        let track = |id: &str, length: u64| {
            serde_json::json!({
                "uri": format!("spotify:track:{id}"),
                "name": id.to_uppercase(),
                "duration_ms": length,
                "artists": [{ "uri": "spotify:artist:ada", "name": "Ada" }],
                "album": { "uri": "spotify:album:x", "name": "X", "images": [
                    { "url": "https://i.scdn.co/image/big", "width": 640, "height": 640 },
                    { "url": "https://i.scdn.co/image/small", "width": 64, "height": 64 }
                ] }
            })
        };
        // The newest first, as Spotify tells them.
        let told = serde_json::json!({ "items": [
            { "played_at": "2026-12-29T10:10:00.000Z", "track": track("c", 240_000), "context": { "type": "playlist", "uri": "spotify:playlist:p" } },
            { "played_at": "2026-12-29T10:06:00.000Z", "track": track("b", 200_000) },
            { "played_at": "2026-12-29T09:00:00.000Z", "track": track("a", 180_000) },
            { "played_at": "broken", "track": track("d", 180_000) }
        ] });
        let plays = recent_plays(&told, 0, 180);
        let heard: Vec<_> = plays.iter().map(|p| (p.uri.as_str(), p.at, p.ms)).collect();
        assert_eq!(
            heard,
            [("spotify:track:a", at(8, 57, 0), 180_000), ("spotify:track:b", at(10, 2, 40), 200_000), ("spotify:track:c", at(10, 6, 0), 240_000)],
            "each began its length before it ended, or when the one before ended"
        );
        assert_eq!((plays[0].title.as_str(), plays[0].artists[0].name.as_str(), plays[0].device.as_str(), plays[0].tz), ("A", "Ada", "Spotify", 180));
        assert_eq!(plays[0].album.as_ref().map(|a| a.name.as_str()), Some("X"));
        assert_eq!((plays[0].from.as_str(), plays[2].from.as_str(), plays[2].length), ("", "spotify:playlist:p", 240_000));
        assert!(plays[0].art.starts_with("https://i.scdn.co/image/"));
        assert_eq!(recent_plays(&told, at(10, 6, 0), 180).len(), 1, "only those after the last asked for");
        // B played on this computer, and was kept then, by a clock a little apart.
        let dir = std::env::temp_dir().join(format!("fourify-stats-{}", uuid::Uuid::new_v4()));
        let here = Play { at: at(10, 2, 45), ms: 195_000, tz: 180, uri: "spotify:track:b".into(), title: "B".into(), ..Default::default() };
        keep(&dir, &here).unwrap();
        assert_eq!(keep_recent(&dir, &told).unwrap(), 2);
        assert_eq!(keep_recent(&dir, &told).unwrap(), 0, "Spotify tells them again");
        fs::remove_file(dir.join("recent.json")).unwrap();
        assert_eq!(keep_recent(&dir, &told).unwrap(), 0, "they are kept");
        // Spotify's time may be when a song began.
        let began = Play { at: at(10, 10, 0), ms: 240_000, uri: "spotify:track:c".into(), ..Default::default() };
        assert!(heard_then(&plays[2], &began));
        let earlier = Play { at: at(9, 40, 0), ms: 240_000, uri: "spotify:track:c".into(), ..Default::default() };
        assert!(!heard_then(&plays[2], &earlier));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_plays_of_a_song_on_repeat_are_split_into_turns() {
        const MINUTE: u64 = 60_000;
        let day = model::days_from_civil(2026, 11, 30);
        // Three turns and 40 seconds of a song of four minutes, from 23:50 on the last of November.
        let mut long = play("spotify:track:loop", &["Ada"], day, 23, 12 * MINUTE + 40_000);
        long.at += 50 * MINUTE;
        let parts: Vec<_> = turns(&long, 4 * MINUTE).unwrap().iter().map(|p| (p.at - long.at, p.ms)).collect();
        assert_eq!(parts, [(0, 4 * MINUTE), (4 * MINUTE, 4 * MINUTE), (8 * MINUTE, 4 * MINUTE), (12 * MINUTE, 40_000)]);
        let little = Play { ms: 8 * MINUTE + 20_000, ..long.clone() };
        assert_eq!(turns(&little, 4 * MINUTE).unwrap().iter().map(|p| p.ms).collect::<Vec<_>>(), [4 * MINUTE, 4 * MINUTE + 20_000], "20 seconds left go with the last");
        assert!(turns(&long, 9 * MINUTE).is_none(), "a turn and a little more");
        assert!(turns(&long, 0).is_none());
        let dir = std::env::temp_dir().join(format!("fourify-stats-{}", uuid::Uuid::new_v4()));
        let once = play("spotify:track:once", &["Bo"], day, 10, 5 * MINUTE);
        keep(&dir, &long).unwrap();
        keep(&dir, &once).unwrap();
        let november = dir.join("2026-11.jsonl");
        fs::OpenOptions::new().append(true).open(&november).unwrap().write_all(b"{broken\n").unwrap();
        assert_eq!(long_songs(&dir), Some(vec!["spotify:track:loop".to_string(), "spotify:track:once".to_string()]));
        let lengths = HashMap::from([("spotify:track:loop".to_string(), 4 * MINUTE), ("spotify:track:once".to_string(), 5 * MINUTE)]);
        assert_eq!(split_long_plays(&dir, &lengths).unwrap(), 1);
        assert!(long_songs(&dir).is_none() && split_long_plays(&dir, &lengths).unwrap() == 0, "once");
        // The turn after midnight is of December.
        let mut heard: Vec<_> = plays(&dir, day, day + 1).into_iter().map(|p| (p.uri, p.ms)).collect();
        heard.sort();
        let turn = ("spotify:track:loop".to_string(), 4 * MINUTE);
        assert_eq!(heard, [turn.clone(), turn.clone(), turn, ("spotify:track:once".to_string(), 5 * MINUTE)]);
        assert_eq!(plays(&dir, day + 1, day + 2).iter().map(|p| p.ms).collect::<Vec<_>>(), [40_000]);
        // What was there before is kept aside, and a broken line stays.
        let before = fs::read_to_string(dir.join("2026-11.jsonl.bak")).unwrap();
        assert!(before.contains(&format!("\"ms\":{}", long.ms)) && before.contains("{broken"));
        assert!(fs::read_to_string(&november).unwrap().contains("{broken"));
        assert!(!dir.join("2026-12.jsonl.bak").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_play_kept_twice_is_the_same_play() {
        let at = |at: u64, ms: u64| Play { at, ms, uri: "spotify:track:a".into(), title: "Song".into(), artists: vec![ArtistRef { uri: String::new(), name: "Ada".into() }], ..Default::default() };
        let one = at(1_000_000, 200_000);
        assert!(same_play(&one, &one));
        assert!(same_play(&one, &at(1_020_000, 180_000)), "clocks a little apart");
        assert!(same_play(&at(1_000_000, 60_000), &at(940_000, 200_000)), "heard within the other");
        assert!(!same_play(&at(1_000_000, 60_000), &at(1_060_000, 60_000)), "the next turn on repeat");
        let mut elsewhere = at(1_010_000, 200_000);
        elsewhere.uri = "spotify:track:relinked".into();
        elsewhere.title = "SONG".into();
        assert!(same_play(&one, &elsewhere), "the same song under another address");
        elsewhere.artists[0].name = "Bo".into();
        assert!(!same_play(&one, &elsewhere));
    }

    #[test]
    fn the_words_of_the_dj_are_no_song() {
        let start = Instant::now();
        let mut t = Tracker::new();
        let mut dj = song("spotify:track:dj", 60_000, 1, true);
        if let Some(track) = &mut dj.now_playing {
            track.narration = Some(rustify_core::dj::Clip::from_mp3(Vec::new(), "Up next".into()))
        }
        listen(&mut t, &dj, start, 0, 60);
        assert!(t.finish(start + Duration::from_secs(60)).is_none());
    }

    #[test]
    fn spans_begin_on_the_first_day() {
        let day = |y, m, d| model::days_from_civil(y, m, d);
        // Saturday, 26 December 2026.
        let today = day(2026, 12, 26);
        assert_eq!(Span::Day.days(today, 0), (today, today + 1));
        assert_eq!(Span::Day.days(today, 2), (today - 2, today - 1));
        assert_eq!(Span::Week.days(today, 0), (day(2026, 12, 21), day(2026, 12, 28)));
        assert_eq!(Span::Week.days(day(2026, 12, 21), 1), (day(2026, 12, 14), day(2026, 12, 21)));
        assert_eq!(Span::Month.days(today, 0), (day(2026, 12, 1), day(2027, 1, 1)));
        assert_eq!(Span::Month.days(today, 12), (day(2025, 12, 1), day(2026, 1, 1)));
        assert_eq!(Span::Month.days(day(2027, 3, 31), 1), (day(2027, 2, 1), day(2027, 3, 1)));
        assert_eq!(Span::Year.days(today, 1), (day(2025, 1, 1), day(2026, 1, 1)));
    }

    fn play(uri: &str, artists: &[&str], day: i64, hour: i64, ms: u64) -> Play {
        Play {
            at: (day * DAY + hour * HOUR) as u64 - 180 * 60_000,
            ms,
            tz: 180,
            uri: uri.into(),
            title: uri.into(),
            artists: artists.iter().map(|a| ArtistRef { uri: format!("spotify:artist:{a}"), name: (*a).into() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_summary_ranks_songs_and_artists() {
        let today = model::days_from_civil(2026, 12, 26);
        let plays = [
            play("a", &["Ada"], today, 0, 60_000),
            play("b", &["Ada", "Bo"], today, 23, 120_000),
            play("a", &["Ada"], today, 23, 60_000),
            play("c", &["Cy"], today, 9, 600_000),
        ];
        let s = summarize(Span::Day, today, today + 1, &plays, 420_000);
        assert_eq!((s.ms, s.plays, s.songs, s.artists, s.before), (840_000, 4, 3, 3, 420_000));
        assert_eq!(s.bars.len(), 24);
        assert_eq!((s.bars[0], s.bars[9], s.bars[23]), (60_000, 600_000, 180_000), "by the hour of this computer");
        let songs: Vec<_> = s.top_songs.iter().map(|r| (r.uri.as_str(), r.plays)).collect();
        assert_eq!(songs, [("a", 2), ("c", 1), ("b", 1)]);
        assert_eq!(s.top_songs[2].detail, "Ada, Bo");
        let artists: Vec<_> = s.top_artists.iter().map(|r| (r.name.as_str(), r.plays)).collect();
        assert_eq!(artists, [("Ada", 3), ("Cy", 1), ("Bo", 1)]);
        let week = summarize(Span::Week, today - 5, today + 2, &plays, 0);
        assert_eq!(week.bars.len(), 7);
        assert_eq!(week.bars[5], 840_000);
        let year = summarize(Span::Year, model::days_from_civil(2026, 1, 1), model::days_from_civil(2027, 1, 1), &plays, 0);
        assert_eq!(year.bars[11], 840_000);
    }

    #[test]
    fn a_span_going_on_is_compared_up_to_the_same_point() {
        const MINUTE: u64 = 60_000;
        let today = model::days_from_civil(2027, 3, 31);
        let yesterday = today - 1;
        let mut noon = play("b", &["Bo"], yesterday, 11, 20 * MINUTE);
        noon.at += 50 * MINUTE;
        let plays = [play("a", &["Ada"], yesterday, 8, 10 * MINUTE), noon, play("c", &["Cy"], yesterday, 15, 30 * MINUTE)];
        // At noon today: yesterday's morning, and the ten minutes of 11:50 before noon.
        let now = today * DAY + 12 * HOUR;
        let heard_before = |span: Span, plays: &[Play], was: i64, from: i64, now: Option<i64>| ledger::of(plays).summary(span, (was, from, span.days(today, 0).1), now, &[]).before;
        assert_eq!(heard_before(Span::Day, &plays, yesterday, today, Some(now)), 20 * MINUTE);
        assert_eq!(heard_before(Span::Day, &plays, yesterday, today, None), 60 * MINUTE, "a day gone by is whole");
        assert_eq!(heard_before(Span::Day, &plays, yesterday, today, Some(today * DAY)), 0, "at midnight nothing is yet");
        // On the 31st of March all of February goes with March, which has more days.
        let (from, _) = Span::Month.days(today, 0);
        let (was, _) = Span::Month.days(today, 1);
        let february = [play("a", &["Ada"], model::days_from_civil(2027, 2, 28), 23, 30 * MINUTE)];
        assert_eq!(heard_before(Span::Month, &february, was, from, Some(now)), 30 * MINUTE);
        // On the 15th, February up to its 15th.
        let ides = model::days_from_civil(2027, 3, 15) * DAY + 12 * HOUR;
        let early = [play("a", &["Ada"], model::days_from_civil(2027, 2, 14), 9, 10 * MINUTE), february[0].clone()];
        assert_eq!(heard_before(Span::Month, &early, was, from, Some(ides)), 10 * MINUTE);
    }

    #[test]
    fn a_long_play_is_heard_in_each_hour_it_went_on_in() {
        const MINUTE: u64 = 60_000;
        let today = model::days_from_civil(2026, 12, 27);
        // A song on repeat from 01:45 for three and a half hours, and one at 23:30 into tomorrow.
        let mut long = play("spotify:track:loop", &["Ada"], today, 1, 208 * MINUTE);
        long.at += 45 * MINUTE;
        let mut late = play("spotify:track:late", &["Bo"], today, 23, 60 * MINUTE);
        late.at += 30 * MINUTE;
        let plays = [long.clone(), late.clone()];
        let s = summarize(Span::Day, today, today + 1, &plays, 0);
        assert_eq!(s.ms, 268 * MINUTE, "the time listened is all of it");
        assert_eq!(&s.bars[1..6], [15 * MINUTE, 60 * MINUTE, 60 * MINUTE, 60 * MINUTE, 13 * MINUTE]);
        assert_eq!(s.bars[23], 30 * MINUTE, "tomorrow is not in the chart of today");
        assert!(s.bars.iter().all(|&ms| ms <= HOUR as u64));
        let at = |hour| heard_in(&s, hour).into_iter().map(|(p, ms)| (p.uri.as_str(), ms / MINUTE)).collect::<Vec<_>>();
        assert_eq!(at(1), [("spotify:track:loop", 15)]);
        assert_eq!(at(3), [("spotify:track:loop", 60)]);
        assert_eq!(at(23), [("spotify:track:late", 30)]);
        assert!(at(6).is_empty() && at(0).is_empty());
        // The days of a week and the months of a year are split the same way.
        let week = summarize(Span::Week, today - 6, today + 1, &plays, 0);
        assert_eq!(week.bars[6], 268 * MINUTE - 30 * MINUTE);
        assert!(week.heard.is_empty(), "only a day keeps its plays");
        let mut new_year = play("spotify:track:late", &["Bo"], model::days_from_civil(2026, 1, 31), 23, 60 * MINUTE);
        new_year.at += 30 * MINUTE;
        let year = summarize(Span::Year, model::days_from_civil(2026, 1, 1), model::days_from_civil(2027, 1, 1), &[new_year], 0);
        assert_eq!(&year.bars[..3], [30 * MINUTE, 30 * MINUTE, 0]);
    }

    #[test]
    fn a_play_past_midnight_is_on_the_chart_of_the_day_after() {
        const MINUTE: u64 = 60_000;
        let today = model::days_from_civil(2026, 12, 28);
        // From 23:30 yesterday for an hour and a quarter, and one that ended before midnight.
        let mut late = play("spotify:track:late", &["Bo"], today - 1, 23, 75 * MINUTE);
        late.at += 30 * MINUTE;
        let early = play("spotify:track:early", &["Cy"], today - 1, 22, 20 * MINUTE);
        let now = play("spotify:track:now", &["Ada"], today, 9, 4 * MINUTE);
        let s = ledger::of(&[now, early, late.clone()]).summary(Span::Day, (today - 1, today, today + 1), None, &[]);
        assert_eq!((s.bars[0], s.bars[9]), (45 * MINUTE, 4 * MINUTE));
        assert_eq!((s.ms, s.plays, s.songs), (4 * MINUTE, 1, 1), "the play belongs to the day it began");
        assert_eq!(s.top_songs.len(), 1);
        let at0: Vec<_> = heard_in(&s, 0).into_iter().map(|(p, ms)| (p.uri.as_str(), ms / MINUTE)).collect();
        assert_eq!(at0, [("spotify:track:late", 45)]);
        assert_eq!(s.heard.first().map(|p| p.uri.as_str()), Some("spotify:track:late"), "in the order they began");
        // The first day of a week has what went on into it from the week before.
        let monday = Span::Week.days(today, 0).0;
        let mut sunday = play("spotify:track:late", &["Bo"], monday - 1, 23, 90 * MINUTE);
        sunday.at += 30 * MINUTE;
        let week = ledger::of(&[sunday]).summary(Span::Week, (monday - 7, monday, monday + 7), None, &[]);
        assert_eq!((week.bars[0], week.ms, week.plays), (60 * MINUTE, 0, 0));
    }

    #[test]
    fn a_summary_ranks_albums() {
        let today = model::days_from_civil(2026, 12, 26);
        let on = |uri: &str, album: Option<(&str, &str)>, ms| {
            let mut p = play(uri, &["Ada"], today, 10, ms);
            p.album = album.map(|(uri, name)| AlbumRef { uri: uri.into(), name: name.into() });
            p
        };
        let plays = [
            on("a", Some(("spotify:album:x", "First")), 60_000),
            on("b", Some(("spotify:album:x", "First")), 60_000),
            on("c", Some(("spotify:album:y", "Second")), 300_000),
            on("d", Some(("", "Tape")), 60_000),
            on("e", Some(("", "tape")), 60_000),
            on("f", None, 60_000),
            on("g", Some(("spotify:album:z", "")), 60_000),
        ];
        let s = summarize(Span::Day, today, today + 1, &plays, 0);
        let albums: Vec<_> = s.top_albums.iter().map(|r| (r.name.as_str(), r.plays, r.detail.as_str())).collect();
        assert_eq!(albums, [("First", 2, "Ada"), ("tape", 2, "Ada"), ("Second", 1, "Ada")]);
        assert_eq!(s.top_albums[0].uri, "spotify:album:x");
    }

    #[test]
    fn a_bar_opens_its_day_or_month() {
        let day = |y, m, d| model::days_from_civil(y, m, d);
        let today = day(2026, 12, 29);
        let (from, to) = Span::Week.days(today, 0);
        let week = summarize(Span::Week, from, to, &[], 0);
        assert_eq!(bar_span(&week, 1, today), Some((Span::Day, 0)), "Tuesday is today");
        assert_eq!(bar_span(&week, 0, today), Some((Span::Day, 1)));
        let (from, to) = Span::Month.days(today, 1);
        let november = summarize(Span::Month, from, to, &[], 0);
        assert_eq!(bar_span(&november, 29, today), Some((Span::Day, 29)), "30 November");
        let (from, to) = Span::Year.days(today, 1);
        let last_year = summarize(Span::Year, from, to, &[], 0);
        assert_eq!(bar_span(&last_year, 11, today), Some((Span::Month, 12)), "December 2025");
        let this_year = summarize(Span::Year, Span::Year.days(today, 0).0, Span::Year.days(today, 0).1, &[], 0);
        assert_eq!(bar_span(&this_year, 0, today), Some((Span::Month, 11)));
        assert_eq!(Span::Month.days(today, 11).0, day(2026, 1, 1));
        let s = summarize(Span::Day, today, today + 1, &[], 0);
        assert_eq!(bar_span(&s, 5, today), None, "an hour opens none");
    }

    #[test]
    fn what_goes_on_is_told_apart_from_what_is_kept() {
        let today = model::days_from_civil(2026, 12, 30);
        let mut h = history::History::default();
        assert_eq!(live_key(TICK, i64::MAX), Live::default());
        let p = play("spotify:track:now", &["Ada"], today, 9, 31_000);
        playing_now()[1] = Some(p.clone());
        let key = |ms| {
            playing_now()[1] = Some(Play { ms, ..p.clone() });
            live_key(TICK, today + 1)
        };
        assert_eq!(key(31_000), key(34_999), "not worked out again for each second");
        assert!(key(31_000) != key(35_000) && key(31_000) != Live::default());
        assert_eq!(live_key(TICK, today), Live::default(), "the days before today do not change");
        assert_eq!(live(&h).len(), 1);
        // From when it is kept to when the next song is seen it is in both.
        h.add(&Play { ms: 200_000, ..p });
        assert!(live(&h).is_empty());
        playing_now()[1] = None;
    }

    #[test]
    fn plays_are_kept_by_the_month_of_this_computer() {
        let dir = std::env::temp_dir().join(format!("fourify-stats-{}", uuid::Uuid::new_v4()));
        // Half past midnight on 1 January in Istanbul is still December in UTC.
        let new_year = model::days_from_civil(2027, 1, 1);
        let first = Play { at: (new_year * DAY + 30 * 60_000 - 180 * 60_000) as u64, ms: 40_000, tz: 180, uri: "spotify:track:x".into(), ..Default::default() };
        let before = play("spotify:track:y", &["Ada"], new_year - 1, 12, 50_000);
        keep(&dir, &first).unwrap();
        keep(&dir, &before).unwrap();
        assert!(dir.join("2027-01.jsonl").exists() && dir.join("2026-12.jsonl").exists());
        std::fs::OpenOptions::new().append(true).open(dir.join("2027-01.jsonl")).unwrap().write_all(b"{broken\n").unwrap();
        assert_eq!(plays(&dir, new_year, new_year + 1), [first.clone()]);
        assert_eq!(plays(&dir, new_year - 1, new_year + 1), [before.clone(), first]);
        assert_eq!(plays(&dir, new_year - 1, new_year), [before]);
        assert!(plays(&dir, new_year + 1, new_year + 1).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_offset_of_this_computer_is_a_real_one() {
        let offset = utc_offset();
        assert!((-14 * 60..=14 * 60).contains(&offset) && offset % 15 == 0, "{offset}");
        let utc = (session::now_ms() as i64).div_euclid(DAY);
        assert!((utc - 1..=utc + 1).contains(&today()));
    }

    #[test]
    fn the_names_of_a_span() {
        if i18n::current() != i18n::Language::English {
            return;
        }
        let today = model::days_from_civil(2026, 12, 26);
        let (from, to) = Span::Month.days(today, 0);
        assert_eq!(period(Span::Month, 0, from, to), "December 2026");
        assert_eq!(period(Span::Year, 1, model::days_from_civil(2025, 1, 1), 0), "2025");
        assert_eq!(period(Span::Day, 0, today, today + 1), "Today");
        let s = summarize(Span::Week, today - 5, today + 2, &[], 0);
        assert_eq!((bar_label(&s, 0).as_deref(), bar_name(&s, 0).as_str()), (Some("Mon"), "Mon December 21"));
        assert_eq!(percent(12), "12%");
    }

    #[test]
    fn a_choice_moves_by_its_own_length() {
        let today = model::days_from_civil(2026, 12, 30);
        let first = today - 400;
        assert_eq!(Choice::of(Span::Day, 2).days(today, first), (today - 3, today - 2, today - 1));
        let all = Choice { reach: Reach::All, ..Default::default() };
        assert_eq!(all.days(today, first), (first, first, today + 1));
        assert!(all.going(today) && Choice::of(Span::Year, 0).going(today) && !Choice::of(Span::Year, 1).going(today));
        let ten = Choice { reach: Reach::Days, back: 0, chosen: (today - 13, today - 3) };
        assert_eq!(ten.days(today, first), (today - 23, today - 13, today - 3));
        assert!(!ten.going(today));
        assert_eq!(ten.earlier().chosen, (today - 23, today - 13));
        // Up to today, and no further.
        let last = ten.later(today);
        assert_eq!(last.chosen, (today - 9, today + 1));
        assert!(last.going(today) && last.later(today) == last);
        assert_eq!(Choice::of(Span::Week, 3).earlier().back, 4);
        assert_eq!(Choice::of(Span::Week, 0).later(today).back, 0);
    }

    #[test]
    fn a_bar_opens_the_days_it_stands_for() {
        let today = model::days_from_civil(2026, 12, 30);
        let of = |from: i64| ledger::of(&[]).summary(Reach::Days, (from, from, today + 1), None, &[]);
        // Days of a fortnight, weeks of a quarter, months of a year and a half, and years.
        assert_eq!(bar_span(&of(today - 13), 0, today), Some((Span::Day, 13)));
        assert_eq!(bar_span(&of(today - 90), 0, today), Some((Span::Week, 13)));
        assert_eq!(bar_span(&of(today - 90), 13, today), Some((Span::Week, 0)));
        assert_eq!(bar_span(&of(today - 540), 1, today), Some((Span::Month, 16)));
        assert_eq!(bar_span(&of(today - 2_000), 0, today), Some((Span::Year, 5)));
        assert_eq!(bar_span(&of(today), 3, today), None);
        if i18n::current() != i18n::Language::English {
            return;
        }
        let label = |s: &Summary| (0..s.bars.len()).map(|i| bar_label(s, i).unwrap_or_default()).collect::<Vec<_>>();
        assert_eq!(label(&of(today - 2)), ["Mon", "Tue", "Wed"]);
        assert_eq!(label(&of(today - 13))[..4], ["Dec 17", "", "", "Dec 20"]);
        assert_eq!(bar_name(&of(today - 2), 0), "Mon December 28");
        assert_eq!(bar_name(&of(today - 90), 0), "October 1 – October 4, 2026");
        assert_eq!(label(&of(model::days_from_civil(2025, 11, 9)))[..6], ["Nov", "", "2026", "", "Mar", ""]);
        assert_eq!(bar_name(&of(model::days_from_civil(2025, 11, 9)), 2), "January 2026");
        assert_eq!(label(&of(model::days_from_civil(2022, 5, 1))), ["2022", "2023", "2024", "2025", "2026"]);
        assert_eq!(title(Reach::All, 0, 0, 9), "All time");
        assert_eq!(title(Reach::Days, 0, model::days_from_civil(2025, 12, 31), today + 1), "December 31, 2025 – December 30, 2026");
        assert_eq!(title(Reach::Days, 0, today, today + 1), "December 30, 2026");
        assert_eq!(title(Span::Week.into(), 1, 0, 0), "Last week");
    }

    #[test]
    fn songs_skipped_early_are_counted_here_only() {
        let dir = std::env::temp_dir().join(format!("fourify-test-skips-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let day = model::days_from_civil(2026, 12, 31);
        for (n, at, device) in [(1, day, ""), (2, day + 1, ""), (3, day, "Pixel"), (4, day - 40, "")] {
            keep_skip(&dir, &Play { device: device.into(), ..play(&format!("spotify:track:{n}"), &["Ada"], at, 12, 4_000) }).unwrap()
        }
        assert_eq!((skips(&dir, day, day + 1), skips(&dir, day, day + 2), skips(&dir, day - 60, day + 2)), (1, 2, 3));
        let _ = fs::remove_dir_all(&dir);
    }

    /// A year and a half of plays: more at weekends, some days without any, Ada most of all.
    fn listening(today: i64) -> Vec<Play> {
        const TITLES: [&str; 6] = ["Midnight City", "Slow Lights", "Ocean Hours", "Paper Roads", "Northern Glow", "Late Bloom"];
        let mut seed = 11u64;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut out = Vec::new();
        for day in today - 540..=today {
            let weekend = (day + 3).rem_euclid(7) >= 5;
            if next(7) == 0 {
                continue;
            }
            for i in 0..next(if weekend { 40 } else { 16 }) {
                let a = ["Ada", "Ada", "Ada", "Bo", "Bo", "Cy", "Dee", "Eli"][next(8) as usize];
                let k = next(6) as usize;
                let mut p = play(&format!("spotify:track:{a}{k}"), &[a], day, 8 + (i % 15) as i64, 150_000 + next(120_000));
                p.title = TITLES[k].into();
                out.push(p)
            }
        }
        out
    }

    /// Draws the head of the Stats page and the tiles of an artist from made up plays, as PNGs
    /// in `STATS_SHOTS`.
    #[test]
    #[ignore = "needs a GPU and STATS_SHOTS"]
    fn stats_shots() {
        use rust_glass::{headless::Headless, input::Event as E};
        struct Shot {
            calendar: Option<history::Calendar>,
            summary: Summary,
            mine: history::Mine,
            chosen: Option<i64>,
            glow: Option<ImageId>,
        }
        impl App for Shot {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let g = *self.glow.get_or_insert_with(|| glow(ctx));
                background(ctx, g, 0x8056fa);
                let area = ctx.screen.shrink(28.);
                let id = Id::new("stats-shot");
                let layer = ctx.layer(id, Order::Content);
                let mut ui = Ui::new(ctx, layer, id, area);
                ui.spacing = 0.;
                page_title(&mut ui, tr("Stats"));
                ui.space(16.);
                history::calendar(&mut ui, self.calendar.as_ref(), self.chosen);
                ui.space(10.);
                history::streak_line(&mut ui, self.calendar.as_ref());
                ui.space(26.);
                stats_tiles(&mut ui, &self.summary);
                ui.space(30.);
                section_title(&mut ui, tr("When you listened"));
                ui.space(10.);
                stats_chart(&mut ui, &self.summary, None);
                history::together(&mut ui, history::Whose::Artist, "Ada", &self.mine);
            }
        }
        let out = PathBuf::from(std::env::var_os("STATS_SHOTS").expect("STATS_SHOTS"));
        fs::create_dir_all(&out).unwrap();
        let today = model::days_from_civil(2026, 12, 26);
        let plays = listening(today);
        let mut all = history::History::default();
        for p in &plays {
            all.add(p)
        }
        let calendar = history::Calendar::of(&all, today);
        let (from, to) = Span::Week.days(today, 0);
        let week: Vec<Play> = plays.iter().filter(|p| (from..to).contains(&p.day())).cloned().collect();
        let summary = summarize(Span::Week, from, to, &week, week.iter().map(|p| p.ms).sum::<u64>() * 4 / 5);
        let mine = all.mine("spotify:artist:Ada", 2026, &[]).unwrap();
        let chosen = today - 3;
        for (language, w, h, name, ready) in [
            (i18n::Language::English, 1100, 1000, "stats-en", true),
            (i18n::Language::English, 1100, 1000, "stats-loading", false),
            (i18n::Language::English, 560, 1180, "stats-narrow", true),
            (i18n::Language::Turkish, 1100, 1000, "stats-tr", true),
        ] {
            i18n::set(language);
            let mut host = Headless::new(w, h, 1.).unwrap();
            host.ctx.theme.dark = true;
            host.ctx.theme.accent = ACCENT;
            host.ctx.theme.body_size = 15.;
            for font in [
                include_bytes!("../../../assets/fonts/SpotifyMixUI-Regular.ttf").as_slice(),
                include_bytes!("../../../assets/fonts/SpotifyMixUI-Bold.ttf").as_slice(),
                include_bytes!("../../../assets/fonts/SpotifyMixUITitle-Bold.ttf").as_slice(),
            ] {
                host.ctx.text.add_font(font.to_vec());
            }
            host.ctx.text.sans = "Spotify Mix UI".into();
            host.ctx.text.title = "Spotify Mix UI Title".into();
            let mut app = Shot { calendar: ready.then(|| calendar.clone()), summary: summary.clone(), mine: mine.clone(), chosen: Some(chosen), glow: None };
            host.step(&mut app, 0.02, &[E::Focus(true)]);
            host.settle(&mut app, 0.5);
            if ready {
                // The pointer on the day that is chosen, for its tooltip.
                let (weeks, cell) = history::fit(w as f32 - 56.);
                let first = calendar.start + 7 * (history::WEEKS - weeks as i64);
                let (col, row) = ((chosen - first) / 7, (chosen - first) % 7);
                let at = vec2(28. + 30. + col as f32 * (cell + 3.) + cell * 0.5, 28. + 56. + 20. + row as f32 * (cell + 3.) + cell * 0.5);
                host.step(&mut app, 0.02, &[E::PointerMoved(at)]);
                host.settle(&mut app, 1.2);
            }
            image::RgbaImage::from_raw(w, h, host.pixels()).unwrap().save(out.join(format!("{name}.png"))).unwrap();
        }
        i18n::set(i18n::Language::English);
    }
}
