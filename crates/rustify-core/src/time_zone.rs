//! The system's time zone as an IANA name such as `Africa/Cairo`.

use std::sync::OnceLock;

static PLATFORM: OnceLock<fn() -> Option<String>> = OnceLock::new();

/// Supplies the lookup for systems without zone files. Windows keeps its own
/// zone names and only translates them through an API the app has at hand.
pub fn set_platform_lookup(lookup: fn() -> Option<String>) {
    let _ = PLATFORM.set(lookup);
}

/// Read on every call, so a zone change while travelling is noticed.
pub fn local() -> Option<String> {
    let env = std::env::var("TZ").ok().and_then(|tz| zone(&tz));
    env.or_else(|| PLATFORM.get().and_then(|lookup| zone(&lookup()?)))
        .or_else(system)
}

#[cfg(unix)]
fn system() -> Option<String> {
    // Usually a link into the zone database; Debian also has the plain name.
    let link = std::fs::canonicalize("/etc/localtime").ok();
    link.and_then(|path| zone(path.to_str()?))
        .or_else(|| zone(&std::fs::read_to_string("/etc/timezone").ok()?))
}

#[cfg(not(unix))]
fn system() -> Option<String> {
    None
}

/// Takes a zone name or the path of a zone file and returns the name if it
/// looks like one. Rules such as `EST5EDT,M3.2.0` are not names.
fn zone(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches(':');
    let name = match text.split_once("zoneinfo/") {
        Some((_, name)) => name,
        None => text,
    };
    let name = name
        .strip_prefix("posix/")
        .or_else(|| name.strip_prefix("right/"))
        .unwrap_or(name);
    let plain = |c: char| c.is_ascii_alphanumeric() || "_+-/".contains(c);
    let named = name == "UTC" || (name.contains('/') && !name.starts_with('/'));
    (named && name.len() < 64 && name.chars().all(plain)).then(|| name.to_string())
}

/// The days from the first of 1970 to a date.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The year, month and day that is so many days after the first of 1970.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_zone_names_and_files() {
        for (text, name) in [
            ("Africa/Cairo", Some("Africa/Cairo")),
            (
                ":America/Argentina/Buenos_Aires\n",
                Some("America/Argentina/Buenos_Aires"),
            ),
            ("/usr/share/zoneinfo/Etc/GMT+2", Some("Etc/GMT+2")),
            ("/var/db/timezone/zoneinfo/Asia/Tokyo", Some("Asia/Tokyo")),
            (
                "/usr/share/zoneinfo/posix/Europe/Paris",
                Some("Europe/Paris"),
            ),
            ("/usr/share/zoneinfo/UTC", Some("UTC")),
            ("EST5EDT,M3.2.0,M11.1.0", None),
            ("Egypt Standard Time", None),
            ("/etc/localtime", None),
            ("", None),
        ] {
            assert_eq!(zone(text).as_deref(), name, "{text}");
        }
    }
}
