//! New releases of the artists one follows. Spotify's What's New feed stays empty for clients
//! like this one, so the latest release of each artist is looked up (`discography.latest` of the
//! artist overview) and compared with the one noted the last time.

use crate::error::SpotifyError;
use crate::Pathfinder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How often the artists are looked through.
pub const EVERY_MS: u64 = 12 * 60 * 60 * 1000;
/// A release newer than the one noted is news only when it came out this recently. Otherwise an
/// older one took its place, after the newest was taken down say.
pub const RECENT_DAYS: i64 = 14;

/// The latest release of an artist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub uri: String,
    pub name: String,
    /// ALBUM, SINGLE, EP or COMPILATION.
    pub kind: String,
    /// The day it came out, as far as it is known: "2026-12-10".
    pub date: String,
}

/// The latest release in an answer of the artist overview.
pub fn parse_latest(v: &Value) -> Option<Release> {
    let l = v.pointer("/data/artistUnion/discography/latest")?;
    let uri = l.get("uri")?.as_str()?.to_string();
    let name = l.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    let kind = l.get("type").and_then(Value::as_str).unwrap_or("ALBUM").to_string();
    let d = l.get("date")?;
    let year = d.get("year")?.as_u64()?;
    let (month, day) = match d.get("precision").and_then(Value::as_str) {
        Some("YEAR") => (1, 1),
        Some("MONTH") => (d.get("month").and_then(Value::as_u64).unwrap_or(1), 1),
        _ => (d.get("month").and_then(Value::as_u64).unwrap_or(1), d.get("day").and_then(Value::as_u64).unwrap_or(1)),
    };
    Some(Release { uri, name, kind, date: format!("{year:04}-{month:02}-{day:02}") })
}

/// The latest release of `artist`, a `spotify:artist:` URI.
pub async fn latest(pf: &Pathfinder, artist: &str) -> Result<Option<Release>, SpotifyError> {
    Ok(parse_latest(&pf.artist_overview(artist).await?))
}

/// Days since 1970-01-01 of a date like "2026-12-10".
pub fn day_number(date: &str) -> Option<i64> {
    let mut parts = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// What the latest release of each artist was when they were last looked through, and when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    pub checked_ms: u64,
    /// Artist URI to the URI of their latest release.
    pub latest: BTreeMap<String, String>,
}

impl Watch {
    /// Whether it is time to look again.
    pub fn due(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.checked_ms) >= EVERY_MS || self.checked_ms > now_ms
    }

    /// Notes what was found and hands back what is news: another latest release of an artist
    /// that was looked at before, out no longer ago than [`RECENT_DAYS`] before `today`. The
    /// first look at an artist only notes it, or following someone would bring all their past.
    pub fn news<T: Clone>(&mut self, found: &[(String, T, Release)], today: i64) -> Vec<(T, Release)> {
        let mut out = Vec::new();
        for (artist, who, release) in found {
            let before = self.latest.insert(artist.clone(), release.uri.clone());
            let recent = day_number(&release.date).is_some_and(|d| d <= today + 1 && today - d <= RECENT_DAYS);
            if before.is_some_and(|b| b != release.uri) && recent {
                out.push((who.clone(), release.clone()))
            }
        }
        out
    }
}

pub fn path() -> PathBuf {
    crate::user_data::data_dir().join("releases.json")
}

pub fn load() -> Watch {
    load_from(&path())
}

fn load_from(path: &Path) -> Watch {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(watch: &Watch) -> Result<(), SpotifyError> {
    save_to(&path(), watch)
}

fn save_to(path: &Path, watch: &Watch) -> Result<(), SpotifyError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.part");
    std::fs::write(&tmp, serde_json::to_vec_pretty(watch)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(uri: &str, date: &str) -> Release {
        Release { uri: uri.into(), name: "N".into(), kind: "SINGLE".into(), date: date.into() }
    }

    #[test]
    fn the_latest_release_is_read_with_its_day() {
        let v = json!({"data": {"artistUnion": {"discography": {"latest": {
            "uri": "spotify:album:x", "name": "Song", "type": "SINGLE",
            "date": {"year": 2026, "month": 12, "day": 10, "precision": "DAY"}
        }}}}});
        assert_eq!(parse_latest(&v), Some(Release { uri: "spotify:album:x".into(), name: "Song".into(), kind: "SINGLE".into(), date: "2026-12-10".into() }));
        let v = json!({"data": {"artistUnion": {"discography": {"latest": {
            "uri": "spotify:album:y", "name": "Old", "type": "ALBUM", "date": {"year": 1999, "month": 7, "precision": "YEAR"}
        }}}}});
        assert_eq!(parse_latest(&v).unwrap().date, "1999-01-01");
        assert_eq!(parse_latest(&json!({"data": {"artistUnion": {"discography": {"latest": null}}}})), None);
    }

    #[test]
    fn days_are_counted_from_1970() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2000-03-01"), Some(11_017));
        assert_eq!(day_number("2026-12-27").zip(day_number("2026-12-10")).map(|(a, b)| a - b), Some(17));
        assert_eq!(day_number("2024-03-01").zip(day_number("2024-02-28")).map(|(a, b)| a - b), Some(2), "a leap year");
        assert_eq!(day_number("2026-13-01"), None);
        assert_eq!(day_number("soon"), None);
    }

    #[test]
    fn only_a_new_latest_release_of_a_known_artist_is_news() {
        let today = day_number("2026-12-27").unwrap();
        let mut w = Watch::default();
        let first = [("a".to_string(), "A", release("spotify:album:1", "2026-12-26"))];
        assert!(w.news(&first, today).is_empty(), "the first look only notes");
        assert!(w.news(&first, today).is_empty(), "the same release again");
        let new = [("a".to_string(), "A", release("spotify:album:2", "2026-12-27"))];
        assert_eq!(w.news(&new, today), [("A", release("spotify:album:2", "2026-12-27"))]);
        // An old one in its place, after the newest was taken down.
        let older = [("a".to_string(), "A", release("spotify:album:0", "2019-05-01"))];
        assert!(w.news(&older, today).is_empty());
        assert_eq!(w.latest["a"], "spotify:album:0");
    }

    #[test]
    fn the_watch_is_kept_and_knows_when_to_look_again() {
        let path = std::env::temp_dir().join(format!("fourify-releases-{}.json", std::process::id()));
        let mut w = Watch { checked_ms: 1_000, ..Default::default() };
        w.latest.insert("spotify:artist:a".into(), "spotify:album:1".into());
        save_to(&path, &w).unwrap();
        assert_eq!(load_from(&path), w);
        assert!(!w.due(1_000 + EVERY_MS - 1));
        assert!(w.due(1_000 + EVERY_MS));
        assert!(w.due(10), "a clock that went back");
        let _ = std::fs::remove_file(&path);
        assert_eq!(load_from(&path), Watch::default());
    }
}
