//! Last.fm, which keeps a list of every song one hears ("scrobbles"). Fourify tells it what plays
//! and what was heard, once the listener connects an account.
//!
//! The key of the application and its secret are not in the source: a build gets them from
//! `FOURIFY_LASTFM_KEY` and `FOURIFY_LASTFM_SECRET`, which the release workflow takes from the
//! secrets of the repository. A build without them has no Last.fm.
//!
//! Connecting: Fourify asks for a token, the listener allows it on last.fm in the browser, and the
//! token then gives a session key that holds until the listener takes it back. Only that key and
//! the name of the account are kept, encrypted, in `lastfm.json`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;

const API: &str = "https://ws.audioscrobbler.com/2.0/";
/// Songs in one request, which is all Last.fm takes.
pub const BATCH: usize = 50;
/// Last.fm takes no song heard longer ago than two weeks.
const OLDEST: u64 = 14 * 86_400;
/// Songs kept while Last.fm can't be reached.
const KEEP: usize = 1_000;
const ACCOUNT: &str = "lastfm.json";
const QUEUE: &str = "lastfm-queue.json";

/// The key of the application and its secret, when this build has them.
pub fn keys() -> Option<(&'static str, &'static str)> {
    let key = option_env!("FOURIFY_LASTFM_KEY").unwrap_or_default().trim();
    let secret = option_env!("FOURIFY_LASTFM_SECRET").unwrap_or_default().trim();
    (!key.is_empty() && !secret.is_empty()).then_some((key, secret))
}
/// Whether this build can connect to Last.fm.
pub fn available() -> bool {
    keys().is_some()
}

/// A connected account of Last.fm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    /// The session key, which never runs out.
    pub key: String,
}

/// A song heard, or playing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scrobble {
    pub artist: String,
    pub track: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    /// When it began to play, in seconds since 1970 (UTC).
    pub at: u64,
    /// How long the song is, in seconds, when known.
    #[serde(default)]
    pub length: u64,
}

/// Whether a song `length_ms` long that was heard for `heard_ms` goes to Last.fm, as its rules
/// say: one longer than 30 seconds, heard for half of it or for 4 minutes. Without a length, the 4
/// minutes.
pub fn scrobbles(heard_ms: u64, length_ms: u64) -> bool {
    const FOUR_MINUTES: u64 = 240_000;
    if length_ms == 0 {
        return heard_ms >= FOUR_MINUTES;
    }
    length_ms > 30_000 && heard_ms >= (length_ms / 2).min(FOUR_MINUTES)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The listener has not allowed the token yet.
    NotYet,
    /// The session key was taken back on last.fm.
    SignedOut,
    /// Last.fm or the network is down for now; ask again later.
    Later,
    /// Last.fm won't take it, with what it said.
    Refused(String),
}

/// `api_sig`: the parameters sorted by name, each name with its value, then the secret, in MD5.
fn sign(params: &[(&str, String)], secret: &str) -> String {
    use md5::{Digest, Md5};
    let mut sorted: Vec<_> = params.iter().filter(|(k, _)| !matches!(*k, "format" | "callback")).collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut md5 = Md5::new();
    for (k, v) in sorted {
        md5.update(k.as_bytes());
        md5.update(v.as_bytes());
    }
    md5.update(secret.as_bytes());
    format!("{:x}", md5.finalize())
}

/// What Last.fm's error `code` means here.
fn error(code: i64, message: &str) -> Error {
    match code {
        14 => Error::NotYet,
        9 => Error::SignedOut,
        // Service offline, a passing error, too many requests.
        11 | 16 | 29 => Error::Later,
        _ => Error::Refused(format!("{code}: {message}")),
    }
}

/// The answer, or the error in it.
fn answer(body: &str) -> Result<serde_json::Value, Error> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| Error::Later)?;
    match value.get("error").and_then(|c| c.as_i64()) {
        Some(code) => Err(error(code, value.get("message").and_then(|m| m.as_str()).unwrap_or_default())),
        None => Ok(value),
    }
}

/// Calls `method`, signed, by POST as Last.fm wants for all that writes.
async fn call(method: &str, params: Vec<(&str, String)>) -> Result<serde_json::Value, Error> {
    let (key, secret) = keys().ok_or_else(|| Error::Refused("no key in this build".into()))?;
    call_as(key, secret, method, params).await
}
async fn call_as(key: &str, secret: &str, method: &str, mut params: Vec<(&str, String)>) -> Result<serde_json::Value, Error> {
    params.push(("method", method.into()));
    params.push(("api_key", key.into()));
    let sig = sign(&params, secret);
    params.push(("api_sig", sig));
    params.push(("format", "json".into()));
    let http = crate::proxy::client_builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Fourify/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| Error::Later)?;
    let resp = http.post(API).form(&params).send().await.map_err(|_| Error::Later)?;
    // Errors come with a status of 4xx, but in JSON all the same. Anything else is a Last.fm that
    // is down, or a page of a proxy.
    let body = resp.text().await.map_err(|_| Error::Later)?;
    answer(&body)
}

/// A token for the listener to allow.
pub async fn token() -> Result<String, Error> {
    let v = call("auth.getToken", Vec::new()).await?;
    v.get("token").and_then(|t| t.as_str()).map(str::to_owned).ok_or(Error::Later)
}
/// The page of last.fm where the listener allows `token`.
pub fn allow_url(token: &str) -> Option<String> {
    let (key, _) = keys()?;
    Some(format!("https://www.last.fm/api/auth/?api_key={key}&token={token}"))
}
/// The account, once the listener allowed `token`.
pub async fn session(token: &str) -> Result<Account, Error> {
    let v = call("auth.getSession", vec![("token", token.into())]).await?;
    account(&v).ok_or(Error::Later)
}
fn account(v: &serde_json::Value) -> Option<Account> {
    let s = v.get("session")?;
    let name = s.get("name")?.as_str()?.to_owned();
    let key = s.get("key")?.as_str()?.to_owned();
    (!key.is_empty()).then_some(Account { name, key })
}

/// Tells Last.fm what begins to play.
pub async fn now_playing(sk: &str, s: &Scrobble) -> Result<(), Error> {
    let mut params = vec![("artist", s.artist.clone()), ("track", s.track.clone()), ("sk", sk.to_owned())];
    if !s.album.is_empty() {
        params.push(("album", s.album.clone()))
    }
    if s.length > 0 {
        params.push(("duration", s.length.to_string()))
    }
    call("track.updateNowPlaying", params).await.map(drop)
}

/// Sends up to [`BATCH`] songs heard.
pub async fn scrobble(sk: &str, list: &[Scrobble]) -> Result<(), Error> {
    let names: Vec<_> = (0..list.len().min(BATCH)).map(|i| [format!("artist[{i}]"), format!("track[{i}]"), format!("timestamp[{i}]"), format!("album[{i}]"), format!("duration[{i}]")]).collect();
    let mut params = vec![("sk", sk.to_owned())];
    for (s, [artist, track, at, album, length]) in list.iter().zip(&names) {
        params.push((artist, s.artist.clone()));
        params.push((track, s.track.clone()));
        params.push((at, s.at.to_string()));
        if !s.album.is_empty() {
            params.push((album, s.album.clone()))
        }
        if s.length > 0 {
            params.push((length, s.length.to_string()))
        }
    }
    call("track.scrobble", params).await.map(drop)
}

/// Leaves out what Last.fm would not take any more at `now` (seconds), and the oldest beyond what
/// is kept.
pub fn trim(queue: &mut Vec<Scrobble>, now: u64) {
    queue.retain(|s| s.at + OLDEST > now);
    if queue.len() > KEEP {
        queue.drain(..queue.len() - KEEP);
    }
}

pub fn read_account(dir: &Path) -> Option<Account> {
    crate::login::read_private::<Account>(&dir.join(ACCOUNT)).ok().map(|(a, _)| a)
}
pub fn write_account(dir: &Path, account: &Account) -> bool {
    crate::login::write_private(&dir.join(ACCOUNT), account).is_ok()
}
pub fn read_queue(dir: &Path) -> Vec<Scrobble> {
    fs::read(dir.join(QUEUE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
pub fn write_queue(dir: &Path, queue: &[Scrobble]) {
    let path = dir.join(QUEUE);
    if queue.is_empty() {
        let _ = fs::remove_file(path);
        return;
    }
    let _ = fs::create_dir_all(dir);
    let tmp = path.with_extension("json.tmp");
    if serde_json::to_vec(queue).is_ok_and(|b| fs::write(&tmp, b).is_ok()) {
        let _ = fs::rename(tmp, path);
    }
}
pub fn forget_account(dir: &Path) {
    let _ = fs::remove_file(dir.join(ACCOUNT));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_is_the_sorted_parameters_and_the_secret_in_md5() {
        let params = vec![("method", "auth.getSession".to_owned()), ("token", "t0k".to_owned()), ("api_key", "k3y".to_owned()), ("format", "json".to_owned())];
        // md5("api_keyk3ymethodauth.getSessiontokent0ks3cret"), without format.
        assert_eq!(sign(&params, "s3cret"), "878a7f029233e43fd619aeb10c5ba716");
        // A name with [] sorts as text does.
        let params = vec![("track[0]", "Ç".to_owned()), ("artist[0]", "A".to_owned())];
        assert_eq!(sign(&params, ""), format!("{:x}", <md5::Md5 as md5::Digest>::digest("artist[0]Atrack[0]Ç".as_bytes())));
    }

    #[test]
    fn a_song_goes_to_last_fm_once_half_or_four_minutes_were_heard() {
        assert!(!scrobbles(30_000, 30_000), "30 seconds is too short");
        assert!(scrobbles(16_000, 31_000));
        assert!(!scrobbles(89_999, 180_000));
        assert!(scrobbles(90_000, 180_000));
        assert!(scrobbles(240_000, 1_200_000), "4 minutes of a long one");
        assert!(!scrobbles(239_999, 1_200_000));
        assert!(!scrobbles(200_000, 0) && scrobbles(240_000, 0), "without a length, 4 minutes");
    }

    #[test]
    fn answers_and_errors_are_told_apart() {
        let ok = answer(r#"{"session":{"name":"someone","key":"abc","subscriber":0}}"#).unwrap();
        assert_eq!(account(&ok), Some(Account { name: "someone".into(), key: "abc".into() }));
        assert_eq!(answer(r#"{"error":14,"message":"This token has not been authorized"}"#), Err(Error::NotYet));
        assert_eq!(answer(r#"{"error":9,"message":"Invalid session key"}"#), Err(Error::SignedOut));
        assert_eq!(answer(r#"{"error":29,"message":"Rate limit exceeded"}"#), Err(Error::Later));
        assert_eq!(answer(r#"{"error":6,"message":"Invalid parameters"}"#), Err(Error::Refused("6: Invalid parameters".into())));
        assert_eq!(answer("<html>Bad gateway</html>"), Err(Error::Later));
    }

    #[test]
    fn the_queue_keeps_two_weeks_and_a_thousand_songs() {
        let now = 2_000_000_000;
        let song = |at| Scrobble { artist: "A".into(), track: "T".into(), at, ..Default::default() };
        let mut queue = vec![song(now - OLDEST), song(now - OLDEST + 60)];
        trim(&mut queue, now);
        assert_eq!(queue, [song(now - OLDEST + 60)]);
        let mut queue: Vec<_> = (0..1_005).map(|i| song(now - 10_000 + i)).collect();
        trim(&mut queue, now);
        assert_eq!(queue.len(), KEEP);
        assert_eq!(queue[0].at, now - 10_000 + 5, "the oldest go first");
    }

    /// Asks Last.fm for a token with a made-up key, which it must refuse as such (error 10).
    #[tokio::test]
    #[ignore = "asks Last.fm over the network"]
    async fn last_fm_refuses_a_made_up_key() {
        let made_up = "0123456789abcdef0123456789abcdef";
        let res = call_as(made_up, "secret", "auth.getToken", Vec::new()).await;
        eprintln!("{res:?}");
        assert!(matches!(&res, Err(Error::Refused(m)) if m.starts_with("10:")), "{res:?}");
    }

    #[test]
    fn the_queue_is_kept_on_disk() {
        let dir = std::env::temp_dir().join(format!("fourify-test-lastfm-{}", std::process::id()));
        let queue = vec![Scrobble { artist: "A".into(), track: "T".into(), album: "B".into(), at: 1, length: 200 }];
        write_queue(&dir, &queue);
        assert_eq!(read_queue(&dir), queue);
        write_queue(&dir, &[]);
        assert!(read_queue(&dir).is_empty() && !dir.join(QUEUE).exists());
        let _ = fs::remove_dir_all(dir);
    }
}
