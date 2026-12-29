//! Scrobbling: once an account of Last.fm is connected in Settings, Last.fm hears what begins to
//! play and every song heard long enough (see [`api::scrobbles`]). The API is in
//! `rustify_core::lastfm`.
//!
//! The thread of the stats ([`crate::stats::watch`]) brings what plays and what ended; a task on
//! the runtime sends it. Songs that can't go yet wait in `lastfm-queue.json`, for up to two weeks,
//! and go when Last.fm can be reached again, after a restart too.
use rustify_core::catalog::{AlbumRef, ArtistRef};
use rustify_core::lastfm::{self as api, Account, Error, Scrobble};
use rustify_core::user_data;
use rustify_player::PlayerState;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How the account stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Off,
    /// Asking Last.fm for a token.
    Asking,
    /// Waiting for the listener to allow Fourify on the page at this address.
    Waiting(String),
    /// Connected, as this name.
    On(String),
    /// Connecting did not work.
    Failed,
}

/// What Settings shows.
#[derive(Clone, Debug)]
pub struct Status {
    pub link: Link,
    /// Songs heard that wait to be sent.
    pub waiting: usize,
    /// Last.fm no longer takes the session, as the listener took it back there.
    pub revoked: bool,
}

struct Shared {
    link: Link,
    account: Option<Account>,
    queue: Vec<Scrobble>,
    revoked: bool,
    /// The page to open in the browser, once.
    open: Option<String>,
    /// What plays, as told to Last.fm: its address and the generation of the player.
    playing: Option<(String, u64)>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { link: Link::Off, account: None, queue: Vec::new(), revoked: false, open: None, playing: None });
static RUNTIME: OnceLock<(tokio::runtime::Handle, mpsc::UnboundedSender<Msg>)> = OnceLock::new();
/// Grows with each try to connect, so that a try given up on stops.
static ATTEMPT: AtomicU64 = AtomicU64::new(0);
/// How long a try to connect waits for the listener.
const ALLOW: Duration = Duration::from_secs(600);
/// How often songs that wait are tried again.
const AGAIN: Duration = Duration::from_secs(300);

enum Msg {
    Playing(Scrobble),
    Send,
}

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}
fn dir() -> PathBuf {
    user_data::data_dir()
}
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
fn tell(msg: Msg) {
    if let Some((_, tx)) = RUNTIME.get() {
        let _ = tx.send(msg);
    }
}
fn changed() {
    crate::tray::wake()
}

/// Begins, once, on the runtime of the app. Tests and builds without the keys of Last.fm don't.
pub fn start() {
    if cfg!(test) || !api::available() {
        return;
    }
    let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
    let (tx, rx) = mpsc::unbounded_channel();
    if RUNTIME.set((rt.clone(), tx)).is_err() {
        return;
    }
    {
        let dir = dir();
        let mut s = shared();
        s.account = api::read_account(&dir);
        if let Some(a) = &s.account {
            s.link = Link::On(a.name.clone())
        }
        s.queue = api::read_queue(&dir);
        api::trim(&mut s.queue, now());
    }
    rt.spawn(work(rx));
}

async fn work(mut rx: mpsc::UnboundedReceiver<Msg>) {
    let mut again = tokio::time::interval(AGAIN);
    loop {
        let msg = tokio::select! {
            m = rx.recv() => match m {
                Some(m) => m,
                None => return,
            },
            _ = again.tick() => Msg::Send,
        };
        match msg {
            Msg::Playing(song) => {
                let Some(sk) = key() else { continue };
                if api::now_playing(&sk, &song).await == Err(Error::SignedOut) {
                    signed_out()
                }
            }
            Msg::Send => send().await,
        }
    }
}

fn key() -> Option<String> {
    shared().account.as_ref().map(|a| a.key.clone())
}

/// Sends the songs that wait, as long as Last.fm takes them.
async fn send() {
    loop {
        let (sk, batch) = {
            let s = shared();
            let Some(a) = &s.account else { return };
            if s.queue.is_empty() {
                return;
            }
            (a.key.clone(), s.queue.iter().take(api::BATCH).cloned().collect::<Vec<_>>())
        };
        match api::scrobble(&sk, &batch).await {
            // What Last.fm won't take would stand in the way of all after it.
            Ok(()) | Err(Error::Refused(_)) => {
                {
                    let mut s = shared();
                    s.queue.retain(|q| !batch.contains(q));
                    api::write_queue(&dir(), &s.queue);
                }
                changed()
            }
            Err(Error::SignedOut) => return signed_out(),
            Err(_) => return,
        }
    }
}

/// Last.fm took the session back. The songs that wait stay for an account connected again.
fn signed_out() {
    {
        let mut s = shared();
        s.account = None;
        s.link = Link::Off;
        s.revoked = true;
        s.playing = None;
    }
    api::forget_account(&dir());
    changed()
}

/// Asks Last.fm for a token and opens the page that allows it, then waits for the listener.
pub fn connect() {
    let Some((rt, _)) = RUNTIME.get() else { return };
    let me = ATTEMPT.fetch_add(1, Ordering::Relaxed) + 1;
    let current = move || ATTEMPT.load(Ordering::Relaxed) == me;
    {
        let mut s = shared();
        s.link = Link::Asking;
        s.open = None;
    }
    rt.spawn(async move {
        let failed = || {
            if current() {
                shared().link = Link::Failed;
                changed()
            }
        };
        let Ok(token) = api::token().await else { return failed() };
        let Some(url) = api::allow_url(&token) else { return failed() };
        {
            let mut s = shared();
            if !current() {
                return;
            }
            s.link = Link::Waiting(url.clone());
            s.open = Some(url);
        }
        changed();
        let until = Instant::now() + ALLOW;
        while Instant::now() < until {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if !current() {
                return;
            }
            match api::session(&token).await {
                Ok(account) => {
                    let mut s = shared();
                    if !current() {
                        return;
                    }
                    api::write_account(&dir(), &account);
                    s.link = Link::On(account.name.clone());
                    s.account = Some(account);
                    s.revoked = false;
                    s.open = None;
                    drop(s);
                    changed();
                    return tell(Msg::Send);
                }
                Err(Error::NotYet | Error::Later) => {}
                Err(_) => return failed(),
            }
        }
        failed()
    });
}

/// Opens the page that allows Fourify again, while it waits for it.
pub fn open_again() {
    let mut s = shared();
    if let Link::Waiting(url) = &s.link {
        s.open = Some(url.clone())
    }
}

/// Gives up on connecting.
pub fn cancel() {
    ATTEMPT.fetch_add(1, Ordering::Relaxed);
    let mut s = shared();
    s.link = Link::Off;
    s.open = None;
}

/// Forgets the account, and the songs that wait for it.
pub fn disconnect() {
    ATTEMPT.fetch_add(1, Ordering::Relaxed);
    {
        let mut s = shared();
        s.account = None;
        s.queue.clear();
        s.link = Link::Off;
        s.revoked = false;
        s.playing = None;
        s.open = None;
    }
    if !cfg!(test) {
        let dir = dir();
        api::forget_account(&dir);
        api::write_queue(&dir, &[]);
    }
}

pub fn status() -> Status {
    let s = shared();
    Status { link: s.link.clone(), waiting: s.queue.len(), revoked: s.revoked }
}

/// The page to open in the browser, which the window opens once.
pub fn take_page() -> Option<String> {
    shared().open.take()
}

/// What Last.fm hears of a song. Not episodes of podcasts, nor songs without a name or an artist,
/// which files of this computer may be.
fn song(uri: &str, title: &str, artists: &[ArtistRef], album: Option<&AlbumRef>, at_ms: u64, length_ms: u64) -> Option<Scrobble> {
    if uri.contains(":episode:") {
        return None;
    }
    let artist = artists.first().map(|a| a.name.trim()).filter(|n| !n.is_empty())?;
    let track = title.trim();
    (!track.is_empty()).then(|| Scrobble {
        artist: artist.to_owned(),
        track: track.to_owned(),
        album: album.map(|a| a.name.trim().to_owned()).unwrap_or_default(),
        at: at_ms / 1000,
        length: length_ms / 1000,
    })
}

/// What the player does, every second: a song that begins to play is told to Last.fm.
pub fn heard(state: &PlayerState) {
    if RUNTIME.get().is_none() || !state.is_playing() || state.audio_loading {
        return;
    }
    // The words of the DJ are no song.
    let Some(t) = state.now_playing.as_ref().filter(|t| t.narration.is_none() && !t.uri.is_empty()) else { return };
    let now = (t.uri.clone(), state.playback_generation);
    {
        let mut s = shared();
        if s.account.is_none() || s.playing.as_ref() == Some(&now) {
            return;
        }
        s.playing = Some(now);
    }
    let length = state.duration_ms.max(t.duration_ms);
    if let Some(song) = song(&t.uri, &t.title, &t.artists, t.album.as_ref(), crate::session::now_ms(), length) {
        tell(Msg::Playing(song))
    }
}

/// A song that ended, heard long enough to count for the stats. Kept on disk before it is sent,
/// as Fourify may be closing.
pub fn played(p: &crate::stats::Play) {
    if RUNTIME.get().is_none() || !api::scrobbles(p.ms, p.length) {
        return;
    }
    let Some(song) = song(&p.uri, &p.title, &p.artists, p.album.as_ref(), p.at, p.length) else { return };
    {
        let mut s = shared();
        if s.account.is_none() {
            return;
        }
        s.queue.push(song);
        api::trim(&mut s.queue, now());
        api::write_queue(&dir(), &s.queue);
    }
    changed();
    tell(Msg::Send)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_fm_hears_songs_with_a_name_and_an_artist_but_no_episodes() {
        let artists = [ArtistRef { uri: String::new(), name: " Sezen Aksu ".into() }, ArtistRef { uri: String::new(), name: "Other".into() }];
        let album = AlbumRef { uri: String::new(), name: "Git".into() };
        let s = song("spotify:track:x", "Git ", &artists, Some(&album), 1_700_000_000_999, 241_500).unwrap();
        assert_eq!(s, Scrobble { artist: "Sezen Aksu".into(), track: "Git".into(), album: "Git".into(), at: 1_700_000_000, length: 241 });
        assert_eq!(song("spotify:episode:x", "A talk", &artists, None, 0, 0), None);
        assert_eq!(song("local:file", "Track 01", &[], None, 0, 0), None, "no artist");
        assert_eq!(song("yt:abc", " ", &artists, None, 0, 0), None, "no name");
        assert_eq!(song("yt:abc", "A song", &artists, None, 0, 0).map(|s| s.album), Some(String::new()));
    }

    #[test]
    fn nothing_goes_anywhere_without_a_start() {
        // Tests never begin the task, so what plays is not even looked at.
        let p = crate::stats::Play { uri: "spotify:track:x".into(), title: "T".into(), ms: 300_000, length: 300_000, ..Default::default() };
        played(&p);
        assert_eq!(status().waiting, 0);
        assert_eq!(status().link, Link::Off);
    }
}
