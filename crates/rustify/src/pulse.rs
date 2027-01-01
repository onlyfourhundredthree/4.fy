//! Anonymous counts: how many people use Fourify, and which artists they listen to now.
//!
//! While it is open, Fourify tells its site (`site/api/pulse.js`) every few minutes that it is
//! here: on what kind of device, and the artist of the song that plays here, if one does. Never the
//! song, and nothing of the account. A random number of its own, kept in the file `pulse`, lets the
//! site count it once; it is made here and is part of nothing else. Everyone sees the counts on the
//! Stats page ([`crate::community`]).
//!
//! It can be turned off in Settings. Then the site is told once to forget the number, and the
//! file goes too.
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine as _;
use rustify_player::{Player, PlayerState};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const SERVER: &str = "https://jam.4cord.com/api/pulse";
/// The first message comes this long after the start, when the music has begun.
const FIRST: Duration = Duration::from_secs(30);
/// Between two messages, unless the site asks for another time.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// After one that did not arrive.
const AGAIN: Duration = Duration::from_secs(15 * 60);
/// With nothing to tell, as it is turned off.
const IDLE: Duration = Duration::from_secs(60 * 60);
/// The longest name of an artist that the site takes, as JavaScript counts.
const NAME: usize = 100;

struct State {
    on: bool,
    /// The window is not there: on a phone, another app is in front.
    away: bool,
    /// A message goes now.
    kick: bool,
    /// When the last one went, in milliseconds since 1970.
    last: u64,
}
static STATE: Mutex<State> = Mutex::new(State { on: false, away: false, kick: false, last: 0 });
static WOKEN: Condvar = Condvar::new();
/// The one thread that tells the site. That of a new sign-in takes the place of the one before.
static RUN: AtomicU64 = AtomicU64::new(0);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
fn file() -> PathBuf {
    rustify_core::user_data::data_dir().join("pulse")
}

/// The number of this Fourify, if it has one.
fn number(file: &Path) -> Option<String> {
    let id = fs::read_to_string(file).ok()?;
    (id.len() == 22 && B64URL.decode(&id).is_ok()).then_some(id)
}
/// The number, made if there is none. None when it cannot be kept: each start would count anew.
fn number_or_new(file: &Path) -> Option<String> {
    number(file).or_else(|| {
        let id = B64URL.encode(crate::sync::random::<16>());
        fs::create_dir_all(file.parent()?).ok()?;
        fs::write(file, &id).ok()?;
        Some(id)
    })
}

/// The name and the page of the artist of the song that plays here. Not for the files of the
/// listener, whose names are their own, nor for podcasts and the words of the DJ.
fn artist(s: &PlayerState) -> Option<(String, String)> {
    let t = s.now_playing.as_ref().filter(|t| s.is_playing() && t.narration.is_none())?;
    if !["spotify:track:", "ytm:"].iter().any(|k| t.uri.starts_with(k)) {
        return None;
    }
    let by = t.artists.first()?;
    let mut name: String = by.name.trim().chars().filter(|c| !c.is_control()).collect();
    while name.encode_utf16().count() > NAME {
        name.pop();
    }
    let link = if crate::community::artist_link(&by.uri) { by.uri.clone() } else { String::new() };
    (!name.is_empty()).then_some((name, link))
}

/// Tells the site what there is to tell, and returns when to do so again. `site` gives its answer,
/// or None when there was none or it refused.
fn tell(site: &dyn Fn(Value) -> Option<Value>, file: &Path, on: bool, artist: Option<(String, String)>) -> Duration {
    if !on {
        let Some(id) = number(file) else { return IDLE };
        if site(json!({ "op": "gone", "id": id })).is_none() {
            return AGAIN;
        }
        let _ = fs::remove_file(file);
        return IDLE;
    }
    let Some(id) = number_or_new(file) else { return IDLE };
    let mut body = json!({ "op": "here", "id": id, "kind": crate::sync::kind() });
    if let Some((name, link)) = artist {
        body["artist"] = name.into();
        if !link.is_empty() {
            body["link"] = link.into()
        }
    }
    match site(body) {
        Some(v) => v["every"].as_u64().map_or(EVERY, |s| Duration::from_secs(s.clamp(60, 24 * 3600))),
        None => AGAIN,
    }
}
fn send(http: &reqwest::blocking::Client, url: &str, body: Value) -> Option<Value> {
    http.post(url).json(&body).send().ok().filter(|r| r.status().is_success())?.json().ok()
}

/// Waits until `until`, or until something is to be told sooner. False when another sign-in took
/// the place of this one.
fn wait(me: u64, until: Instant) -> bool {
    let mut s = state();
    loop {
        if RUN.load(Ordering::Relaxed) != me {
            return false;
        }
        let now = Instant::now();
        if s.kick || now >= until {
            s.kick = false;
            return true;
        }
        s = WOKEN.wait_timeout(s, until - now).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// Tells the site on a thread of its own while Fourify runs, if this is `on`.
pub fn start(player: Player, on: bool) {
    // Only the Fourifys that people use count, not one being worked on.
    if cfg!(any(test, debug_assertions)) {
        return;
    }
    state().on = on;
    let me = RUN.fetch_add(1, Ordering::Relaxed) + 1;
    WOKEN.notify_all();
    let _ = std::thread::Builder::new().name("Pulse".into()).spawn(move || {
        let Ok(http) = crate::updater::http_client(20) else { return };
        let mut until = Instant::now() + FIRST;
        while wait(me, until) {
            let now = player.snapshot();
            let (on, away) = {
                let s = state();
                (s.on, s.away)
            };
            // Android keeps an app around long after it was last used.
            if on && away && cfg!(target_os = "android") && !now.is_playing() {
                until = Instant::now() + EVERY;
                continue;
            }
            let next = tell(&|body| send(&http, SERVER, body), &file(), on, artist(&now));
            state().last = crate::session::now_ms();
            until = Instant::now() + next
        }
    });
}
/// Turned on or off in Settings: the site hears of it at once.
pub fn set(on: bool) {
    let mut s = state();
    s.on = on;
    s.kick = true;
    WOKEN.notify_all()
}
/// The window is there again, or no longer. Back after a while, Fourify tells that it is here.
pub fn front(there: bool) {
    let mut s = state();
    s.away = !there;
    if there && back(s.last, crate::session::now_ms()) {
        s.kick = true;
        WOKEN.notify_all()
    }
}
/// Before the first message there is nothing to hurry: that one comes by itself.
fn back(last: u64, now: u64) -> bool {
    last > 0 && now.saturating_sub(last) >= EVERY.as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::{ArtistRef, Track};
    use std::cell::RefCell;

    fn temp(name: &str) -> PathBuf {
        let f = std::env::temp_dir().join(format!("fourify-test-pulse-{name}-{}", std::process::id()));
        let _ = fs::remove_file(&f);
        f
    }
    fn plays(uri: &str, artist: &str, link: &str) -> PlayerState {
        let artists = vec![ArtistRef { uri: link.into(), name: artist.into() }, ArtistRef { uri: String::new(), name: "Guest".into() }];
        PlayerState { playing: true, now_playing: Some(Track { uri: uri.into(), title: "Song".into(), artists, ..Default::default() }), ..Default::default() }
    }
    const ADA: &str = "spotify:artist:0TnOYISbd1XYRBk9myaseg";
    fn ada() -> Option<(String, String)> {
        Some(("Ada".into(), ADA.into()))
    }

    #[test]
    fn the_site_hears_the_artist_of_what_plays_and_nothing_else_of_it() {
        assert_eq!(artist(&plays("spotify:track:1", " Ada ", ADA)), ada());
        assert_eq!(artist(&plays("ytm:dQw4w9WgXcQ", "Ada", "ytm:artist:UC1")), Some(("Ada".into(), String::new())));
        for uri in ["spotify:local:Ada:Album:Song:1", "spotify:episode:1", ""] {
            assert_eq!(artist(&plays(uri, "Ada", ADA)), None, "{uri}");
        }
        assert_eq!(artist(&PlayerState { paused: true, ..plays("spotify:track:1", "Ada", ADA) }), None);
        assert_eq!(artist(&PlayerState::default()), None);
        assert_eq!(artist(&plays("spotify:track:1", " \n ", ADA)), None);
        // As long as the site takes it, in the units of JavaScript.
        assert_eq!(artist(&plays("spotify:track:1", &"😀".repeat(80), "")), Some(("😀".repeat(50), String::new())));

        let f = temp("here");
        let said = RefCell::new(Vec::new());
        let site = |v: Value| {
            said.borrow_mut().push(v);
            Some(json!({ "every": 900 }))
        };
        assert_eq!(tell(&site, &f, true, ada()), Duration::from_secs(900), "when the site asks for it");
        tell(&site, &f, true, Some(("Ada".into(), String::new())));
        tell(&site, &f, true, None);
        let id = number(&f).unwrap();
        let kind = crate::sync::kind();
        let here = [
            json!({ "op": "here", "id": id, "kind": kind, "artist": "Ada", "link": ADA }),
            json!({ "op": "here", "id": id, "kind": kind, "artist": "Ada" }),
            json!({ "op": "here", "id": id, "kind": kind }),
        ];
        assert_eq!(said.into_inner(), here, "always with the same number");
        let _ = fs::remove_file(f);
    }

    #[test]
    fn the_time_between_two_messages_stays_sensible() {
        let f = temp("every");
        let after = |v: Option<Value>| tell(&|_| v.clone(), &f, true, None);
        assert_eq!(after(Some(json!({ "every": 1 }))), Duration::from_secs(60));
        assert_eq!(after(Some(json!({ "every": u64::MAX }))), Duration::from_secs(24 * 3600));
        assert_eq!(after(Some(json!({}))), EVERY);
        assert_eq!(after(None), AGAIN);
        let _ = fs::remove_file(f);
    }

    #[test]
    fn turned_off_the_site_forgets_it_and_hears_no_more() {
        let f = temp("gone");
        let calls = RefCell::new(Vec::new());
        let answers = RefCell::new(vec![Some(json!({})), None, Some(json!({}))]);
        let site = |v: Value| {
            calls.borrow_mut().push(v);
            answers.borrow_mut().pop().unwrap()
        };
        // Never turned on: there is nothing to forget.
        assert_eq!(tell(&site, &f, false, ada()), IDLE);
        assert!(calls.borrow().is_empty() && !f.exists());
        tell(&site, &f, true, None);
        let id = number(&f).unwrap();
        assert_eq!(tell(&site, &f, false, ada()), AGAIN, "the site could not be reached");
        assert_eq!(number(&f).as_ref(), Some(&id), "so it is told again");
        assert_eq!(tell(&site, &f, false, None), IDLE);
        assert!(!f.exists());
        tell(&site, &f, false, None);
        let gone = json!({ "op": "gone", "id": id });
        assert_eq!(calls.into_inner()[1..], [gone.clone(), gone]);
        // On again, it is a new one.
        assert_ne!(number_or_new(&f).unwrap(), id);
        let _ = fs::remove_file(f);
    }

    #[test]
    fn a_number_that_is_none_is_made_anew() {
        let f = temp("number");
        for bad in ["", "short", "AAAAAAAAAAAAAAAAAAAAA!", "AAAAAAAAAAAAAAAAAAAAAAAA"] {
            fs::write(&f, bad).unwrap();
            assert_eq!(number(&f), None, "{bad}");
            let id = number_or_new(&f).unwrap();
            assert!(id.len() == 22 && number_or_new(&f).as_ref() == Some(&id));
        }
        let _ = fs::remove_file(f);
    }

    #[test]
    fn back_in_front_it_tells_at_once_only_after_a_while() {
        let every = EVERY.as_millis() as u64;
        assert!(!back(0, 1_798_000_000_000), "the first comes by itself");
        assert!(!back(1000, 1000 + every - 1) && back(1000, 1000 + every));
        assert!(!back(5000, 1000), "a clock that went back");
    }

    /// Against the site served on this computer: `node scripts/pulse-server.test.js --serve 8789`,
    /// then `FOURIFY_PULSE_TEST_URL=http://127.0.0.1:8789/api/pulse cargo test -p rustify --lib
    /// pulse::tests::through_the_site -- --ignored`.
    #[test]
    #[ignore]
    fn through_the_site() {
        let url = std::env::var("FOURIFY_PULSE_TEST_URL").expect("FOURIFY_PULSE_TEST_URL");
        assert!(url.starts_with("http://127.0.0.1:"), "only a site of this computer");
        let http = crate::updater::http_client(20).unwrap();
        let f = temp("site");
        let look = || http.get(&url).send().unwrap().json::<crate::community::Crowd>().unwrap();
        let before = look();
        let name = "Şebnem \"Ferah\" 😀";
        assert_eq!(tell(&|b| send(&http, &url, b), &f, true, Some((name.into(), ADA.into()))), EVERY);
        let now = look();
        assert_eq!((now.open, now.playing, now.month), (before.open + 1, before.playing + 1, before.month + 1));
        assert!(now.artists.iter().any(|a| a.name == name && a.link == ADA && a.count == 1), "{:?}", now.artists);
        assert_eq!(tell(&|b| send(&http, &url, b), &f, false, None), IDLE);
        assert_eq!(look(), before);
        assert_eq!(send(&http, &url, json!({ "op": "here" })), None, "refused");
    }
}
