//! Discord Rich Presence (raw IPC over `\\.\pipe\discord-ipc-N` on Windows,
//! Unix domain sockets on Linux/macOS).
//!
//! Every install uses the built-in public application id [`DEFAULT_CLIENT_ID`].
//! Discord shows the name of that application, so the card reads "Listening to Fourify".
//! The CLI accepts `FOURIFY_DISCORD_CLIENT_ID` for development/testing.
//! Optional application logo asset key (e.g. `fourify_logo`) via
//! `FOURIFY_DISCORD_ASSET` or `discord_asset.txt` in the data folder.
//!
//! Discord can have several accounts signed in, each with a pipe of its own, and the card shows
//! on every one: a connection per account. `discord.log` in the data folder notes what happens
//! to them, without what plays.

use crate::{catalog::Track, user_data::data_dir};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default)]
pub struct DiscordActivity {
    pub details: String,
    pub state: String,
    pub start_timestamp: Option<u64>,
    pub end_timestamp: Option<u64>,
    cover: Option<String>,
    link: Option<String>,
    /// The album, which Discord shows over the cover, like the Spotify card.
    album: Option<String>,
    /// The words on a button that opens the track on Spotify or YouTube Music. Discord shows it
    /// to others only.
    button: Option<String>,
}

impl DiscordActivity {
    pub fn now(details: impl Into<String>, state: impl Into<String>) -> Self {
        Self {
            details: details.into(),
            state: state.into(),
            start_timestamp: Some(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            ),
            ..Self::default()
        }
    }

    /// Builds an activity for a track/position; the timer is adjusted by the
    /// current playback position so Discord shows the right elapsed time.
    pub fn for_track(track: &Track, position_ms: u64, duration_ms: u64) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let start = now.saturating_sub(position_ms / 1000);
        let end_timestamp = (duration_ms > position_ms)
            .then(|| start.saturating_add(duration_ms / 1000));
        let link = public_link(&track.uri);
        let cover = link
            .as_ref()
            .and_then(|_| track.art.pick(512))
            .filter(|url| public_cover(url));
        Self {
            details: track.title.clone(),
            state: track.artist_names.trim().to_owned(),
            start_timestamp: Some(start),
            end_timestamp,
            album: track
                .album
                .as_ref()
                .map(|a| a.name.trim().to_owned())
                .filter(|name| !name.is_empty()),
            cover,
            link,
            button: None,
        }
    }

    /// Adds a button with these words that opens the track on Spotify or YouTube Music, when it
    /// has a public link.
    pub fn with_button(mut self, label: &str) -> Self {
        self.button = button_label(label);
        self
    }

    /// The same without the cover, the links and the album: what Discord takes of any activity.
    fn plain(&self) -> Self {
        Self { cover: None, link: None, album: None, button: None, ..self.clone() }
    }
}

/// Discord takes a button label of 1 to 32 units of UTF-16.
fn button_label(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut len = 0;
    for ch in s.trim().chars() {
        len += ch.len_utf16();
        if len > 32 {
            break;
        }
        out.push(ch);
    }
    let out = out.trim_end();
    (!out.is_empty()).then(|| out.to_owned())
}

// Never turn local paths, private playlist URIs or DJ requests into public links.
fn public_link(uri: &str) -> Option<String> {
    if let Some(id) = crate::youtube::video_id(uri) {
        return Some(format!("https://music.youtube.com/watch?v={id}"));
    }
    let (kind, id) = uri.strip_prefix("spotify:")?.split_once(':')?;
    if matches!(kind, "track" | "episode")
        && id.len() == 22
        && id.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        Some(format!("https://open.spotify.com/{kind}/{id}"))
    } else {
        None
    }
}

/// Covers Discord may fetch to show: Spotify's, and those of YouTube Music on Google's image
/// servers. Discord takes an image link of at most 256 letters.
fn public_cover(url: &str) -> bool {
    if let Some(id) = url.strip_prefix("https://i.scdn.co/image/") {
        return !id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric());
    }
    let Some((host, path)) = url.strip_prefix("https://").and_then(|rest| rest.split_once('/')) else {
        return false;
    };
    let google = host.ends_with(".googleusercontent.com") || host == "i.ytimg.com";
    google
        && url.len() <= 256
        && host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
        && !path.is_empty()
        && path.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_=./".contains(&c))
}

#[derive(Clone)]
pub struct DiscordPresence {
    tx: Sender<Option<DiscordActivity>>,
    shared: Arc<Shared>,
}

impl DiscordPresence {
    /// Whether some Discord account shows the activity.
    pub fn connected(&self) -> bool {
        self.accounts() > 0
    }

    /// How many Discord accounts show the activity: those with a connection made.
    pub fn accounts(&self) -> usize {
        self.shared.shown().len()
    }

    pub fn set(&self, activity: DiscordActivity) {
        let _ = self.tx.send(Some(activity));
    }

    pub fn clear(&self) {
        let _ = self.tx.send(None);
    }
}

/// Public application registered for Fourify's desktop Rich Presence.
pub const DEFAULT_CLIENT_ID: &str = "1586052877439340626";
const FOURIFY_LOGO: &str =
    "https://raw.githubusercontent.com/onlyfourhundredthree/4.fy/main/assets/fourify_logo_256.png";

pub fn configured_client_id() -> Option<String> {
    if let Ok(id) = std::env::var("FOURIFY_DISCORD_CLIENT_ID") {
        let id = id.trim();
        if valid_client_id(id) {
            return Some(id.to_string());
        }
    }
    Some(DEFAULT_CLIENT_ID.to_string())
}

pub fn configured_asset() -> Option<String> {
    if let Ok(asset) = std::env::var("FOURIFY_DISCORD_ASSET") {
        let trimmed = asset.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let path = data_dir().join("discord_asset.txt");
    let raw = fs::read_to_string(path).ok()?;
    let asset = raw.trim();
    (!asset.is_empty()).then(|| asset.to_string())
}

pub fn valid_client_id(id: &str) -> bool {
    let id = id.trim();
    (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

/// Starts desktop Rich Presence using the registered Fourify application.
pub fn spawn() -> Option<DiscordPresence> {
    Some(spawn_with_client_id(DEFAULT_CLIENT_ID, configured_asset()))
}

/// Performs only the IPC handshake (for diagnostics / CLI tests).
pub fn test_handshake(client_id: &str) -> bool {
    connect(client_id.trim(), &mut || false).is_some()
}

/// Starts Rich Presence with an explicit client id (used by tests/CLI).
pub fn spawn_with_client_id(client_id: &str, asset: Option<String>) -> DiscordPresence {
    spawn_at(DISCORD_PIPES, client_id, asset)
}

/// Starts Rich Presence on the pipes named `base` and a number. Tests have pipes of their own.
fn spawn_at(base: &str, client_id: &str, asset: Option<String>) -> DiscordPresence {
    let (tx, rx) = mpsc::channel::<Option<DiscordActivity>>();
    let shared = Arc::new(Shared {
        base: base.to_owned(),
        client_id: client_id.trim().to_owned(),
        asset,
        shown: Mutex::default(),
    });
    let dispatcher = shared.clone();
    thread::spawn(move || dispatch(dispatcher, rx));
    DiscordPresence { tx, shared }
}

/// What the connections of one presence share.
struct Shared {
    base: String,
    client_id: String,
    asset: Option<String>,
    /// The accounts that show the activity, by user id, with the pipe of each. Only the user id
    /// tells accounts apart: Discord numbers their pipes anew when it starts them again.
    shown: Mutex<Vec<(String, usize)>>,
}

impl Shared {
    fn shown(&self) -> MutexGuard<'_, Vec<(String, usize)>> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the account for pipe `index`, or gives the pipe that shows it already.
    fn claim(self: &Arc<Self>, user: &str, index: usize) -> Result<Claim, usize> {
        let mut shown = self.shown();
        if let Some(&(_, other)) = shown.iter().find(|(u, _)| u == user) {
            return Err(other);
        }
        shown.push((user.to_owned(), index));
        Ok(Claim { shared: self.clone(), index })
    }
}

/// An account that pipe `index` shows, until this is dropped.
struct Claim {
    shared: Arc<Shared>,
    index: usize,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.shared.shown().retain(|&(_, index)| index != self.index);
    }
}

/// Discord refuses an activity with a text shorter than 2 or longer than 128 units of UTF-16.
fn text_field(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut len = 0;
    for ch in s.trim().chars() {
        len += ch.len_utf16();
        if len > 128 {
            break;
        }
        out.push(ch);
    }
    if out.encode_utf16().count() == 1 {
        out.push('\u{3164}'); // Blank, and not trimmed like a space.
    }
    (!out.is_empty()).then_some(out)
}

fn activity_json(activity: &DiscordActivity, asset: Option<&str>) -> Value {
    let mut obj = serde_json::Map::new();
    if let Some(details) = text_field(&activity.details) {
        obj.insert("details".into(), json!(details));
    }
    obj.insert("type".into(), json!(2)); // Listening
    if let Some(state) = text_field(&activity.state) {
        obj.insert("state".into(), json!(state));
    }
    if let Some(start) = activity.start_timestamp {
        let mut times = json!({ "start": start });
        if let Some(end) = activity.end_timestamp.filter(|&end| end > start) {
            times["end"] = json!(end);
        }
        obj.insert("timestamps".into(), times);
    }
    let logo = asset.filter(|s| !s.is_empty()).unwrap_or(FOURIFY_LOGO);
    let mut assets = if let Some(cover) = &activity.cover {
        json!({ "large_image": cover })
    } else {
        json!({ "large_image": logo })
    };
    if let Some(album) = activity.album.as_deref().and_then(text_field) {
        assets["large_text"] = json!(album);
    }
    if let Some(url) = &activity.link {
        obj.insert("details_url".into(), json!(url));
        if activity.cover.is_some() {
            assets["large_url"] = json!(url);
        }
        // Like "Play on Spotify" on the Spotify card. Fourify has no GitHub button.
        if let Some(label) = &activity.button {
            obj.insert("buttons".into(), json!([{ "label": label, "url": url }]));
        }
    }
    obj.insert("assets".into(), assets);
    Value::Object(obj)
}

fn set_activity_json(
    pid: u32,
    activity: Option<&DiscordActivity>,
    asset: Option<&str>,
    nonce: u64,
) -> Value {
    let act = match activity {
        Some(a) => activity_json(a, asset),
        None => Value::Null,
    };
    json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": pid, "activity": act },
        "nonce": format!("fourify-{nonce}")
    })
}

/// Discord lets an application connect twice a minute, and the next one waits for its turn. Who
/// hangs up before that has to wait again.
const TURN: Duration = if cfg!(test) { Duration::from_secs(5) } else { Duration::from_secs(70) };
/// A wait for its turn longer than this goes into the log.
const LONG_WAIT: Duration = Duration::from_secs(3);
/// How long Discord may take to answer an activity. A slower answer is no reason to hang up: that
/// clears the card, and connecting again may take a minute.
const ANSWER: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(5) };
/// Discord shows five activities in 20 seconds. Of a quick row of them, such as songs skipped
/// through or a seek bar dragged about, it gets the last.
const SPACING: Duration = if cfg!(test) { Duration::from_millis(200) } else { Duration::from_secs(4) };
/// How often an idle connection answers Discord's pings, and finds out that it was closed.
const PUMP: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(5) };
/// How often to look for pipes without a connection while there is something to show: an account
/// signed in, a connection lost, or Discord starting its pipes anew under other numbers.
const LOOK: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(3) };
/// Discord's pipes are named this and a number below [`PIPES`].
const DISCORD_PIPES: &str = "discord-ipc-";
const PIPES: usize = 10;

/// The first Discord pipe that lets this application in, with its READY.
fn connect(client_id: &str, stop: &mut dyn FnMut() -> bool) -> Option<(imp::Pipe, Value)> {
    handshake(imp::pipes(DISCORD_PIPES), client_id, stop)
}

/// Says hello on every pipe and gives the first that answers READY, with that READY. Waits for a
/// pipe whose turn has not come, until `stop`.
fn handshake(
    pipes: impl Iterator<Item = imp::Pipe>,
    client_id: &str,
    stop: &mut dyn FnMut() -> bool,
) -> Option<(imp::Pipe, Value)> {
    let hello = json!({ "v": 1, "client_id": client_id }).to_string();
    let mut waiting = Vec::new();
    for mut pipe in pipes {
        if pipe.write_frame(0, hello.as_bytes()).is_err() {
            continue;
        }
        match pipe.read_frame(Duration::from_secs(2)) {
            Ok(Some((1, payload))) => {
                if let Some(ready) = ready(&payload) {
                    return Some((pipe, ready));
                }
            }
            Ok(None) => waiting.push(pipe),
            _ => {}
        }
    }
    let start = Instant::now();
    while !waiting.is_empty() && start.elapsed() < TURN && !stop() {
        let mut i = 0;
        while i < waiting.len() {
            let answer = waiting[i].read_frame(Duration::from_millis(300));
            if let Ok(None) = answer {
                i += 1;
                continue;
            }
            let pipe = waiting.remove(i);
            if let Ok(Some((1, payload))) = answer {
                if let Some(ready) = ready(&payload) {
                    return Some((pipe, ready));
                }
            }
        }
    }
    None
}

/// The connection of one pipe, as the dispatcher has it.
struct Worker {
    index: usize,
    tx: Sender<Option<DiscordActivity>>,
    thread: JoinHandle<()>,
}

/// Passes what plays on to a connection per pipe, and while there is something to show, starts
/// one for every pipe that has none. Every account that Discord has signed in has a pipe.
fn dispatch(shared: Arc<Shared>, rx: Receiver<Option<DiscordActivity>>) {
    let mut latest: Option<DiscordActivity> = None;
    let mut workers: Vec<Worker> = Vec::new();
    // The pipes there were at the last look, and those there ever were, as bits by number.
    let (mut listed, mut ever) = (0u16, 0u16);
    let mut look = Instant::now();
    loop {
        // Nothing to show needs no new connection.
        let msg = match latest {
            Some(_) => rx.recv_timeout(look.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(m) => {
                if latest.is_none() {
                    look = Instant::now();
                }
                workers.retain(|w| w.tx.send(m.clone()).is_ok());
                latest = m;
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Each connection clears the card and ends once its sender goes with `workers`.
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if latest.is_none() || Instant::now() < look {
            continue;
        }
        look = Instant::now() + LOOK;
        let now = imp::present(&shared.base);
        for index in (0..PIPES).filter(|&i| (now ^ listed) & 1 << i != 0) {
            let name = format!("{}{index}", shared.base);
            if now & 1 << index == 0 {
                log(&format!("{name} is gone"));
            } else if ever & 1 << index != 0 {
                log(&format!("{name} is back"));
            } else {
                log(&format!("{name} is there"));
            }
        }
        (listed, ever) = (now, ever | now);
        workers.retain(|w| !w.thread.is_finished());
        for index in (0..PIPES).filter(|&i| now & 1 << i != 0) {
            if workers.iter().any(|w| w.index == index) {
                continue;
            }
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(latest.clone());
            let shared = shared.clone();
            let thread = thread::spawn(move || work(shared, index, rx));
            workers.push(Worker { index, tx, thread });
        }
    }
}

/// Shows what plays on the account of pipe `index`, until the connection ends. Two pipes of one
/// account would show it twice, so a pipe of an account that another one shows stays idle. Ends
/// when nothing connects: the dispatcher starts another one while the pipe is there.
fn work(shared: Arc<Shared>, index: usize, rx: Receiver<Option<DiscordActivity>>) {
    let name = format!("{}{index}", shared.base);
    let Ok(mut latest) = rx.recv() else { return };
    let started = Instant::now();
    // What plays can change until Discord answers.
    let found = handshake(imp::open(&shared.base, index).into_iter(), &shared.client_id, &mut || loop {
        match rx.try_recv() {
            Ok(m) => latest = m,
            Err(e) => return e == TryRecvError::Disconnected,
        }
    });
    let Some((mut pipe, ready)) = found else { return };
    let user = user_id(&ready).unwrap_or_else(|| name.clone());
    let account = account_no(&user);
    let _claim = match shared.claim(&user, index) {
        Ok(claim) => claim,
        Err(other) => {
            drop(pipe);
            log(&format!(
                "{name}: account {account} shows on {}{other} already, closed without sending",
                shared.base
            ));
            // Connecting again would find the same account, until the other pipe lets it go.
            while shared.shown().iter().any(|(u, _)| *u == user) && there(&shared.base, index) {
                if let Err(RecvTimeoutError::Disconnected) = rx.recv_timeout(LOOK) {
                    break;
                }
            }
            return;
        }
    };
    let waited = started.elapsed();
    let turn = if waited > LONG_WAIT {
        format!(", after waiting {} s for its turn", waited.as_secs())
    } else {
        String::new()
    };
    log(&format!("{name}: connected, account {account}{turn}"));
    let who = format!("{name}, account {account}");
    if let Err(lost) = serve(&mut pipe, &rx, latest, shared.asset.as_deref(), &who) {
        let why = match lost {
            Lost::Closed(close) => format!("Discord closed it ({close})"),
            _ if !there(&shared.base, index) => "the pipe is gone".to_owned(),
            Lost::Write => "write failed".to_owned(),
            Lost::Read => "read failed or the pipe broke".to_owned(),
        };
        log(&format!("{who}: lost, {why}"));
    }
}

/// Whether pipe `index` is there, looked up without connecting to it.
fn there(base: &str, index: usize) -> bool {
    imp::present(base) & 1 << index != 0
}

/// Sends what plays over a connection made, `first` at once, and answers Discord meanwhile. `Err`
/// and why when the connection ends, `Ok` when the presence is dropped and the card cleared.
fn serve(
    pipe: &mut imp::Pipe,
    rx: &Receiver<Option<DiscordActivity>>,
    first: Option<DiscordActivity>,
    asset: Option<&str>,
    who: &str,
) -> Result<(), Lost> {
    let mut nonce = 1u64;
    let mut sent_at = Instant::now();
    show(pipe, first.as_ref(), asset, &mut nonce, who)?;
    'serve: loop {
        let mut m = match rx.recv_timeout(PUMP) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                pump(pipe)?;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let until = sent_at + SPACING;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left) {
                Ok(latest) => m = latest,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => break 'serve,
            }
        }
        while let Ok(latest) = rx.try_recv() {
            m = latest;
        }
        sent_at = Instant::now();
        show(pipe, m.as_ref(), asset, &mut nonce, who)?;
    }
    let _ = send_activity(pipe, pid(), None, asset, &mut nonce);
    Ok(())
}

fn pid() -> u32 {
    std::process::id()
}

/// Why a connection ended.
#[derive(Debug, PartialEq)]
enum Lost {
    Write,
    Read,
    /// Discord closed it, with the code and message of its close.
    Closed(String),
}

#[derive(Debug, PartialEq)]
enum Failure {
    /// Discord refused the activity, with its code and message.
    Refused(String),
    Lost(Lost),
}

impl From<Lost> for Failure {
    fn from(lost: Lost) -> Self {
        Self::Lost(lost)
    }
}

/// Sends the activity, or where Discord refuses it, the same without pictures and links, so that
/// the card still shows what plays rather than what played before. `Err` when the connection is
/// lost. A refusal keeps it: Discord would refuse the same activity again too.
fn show(
    pipe: &mut imp::Pipe,
    activity: Option<&DiscordActivity>,
    asset: Option<&str>,
    nonce: &mut u64,
    who: &str,
) -> Result<(), Lost> {
    let why = match send_activity(pipe, pid(), activity, asset, nonce) {
        Ok(_) => return Ok(()),
        Err(Failure::Lost(lost)) => return Err(lost),
        Err(Failure::Refused(why)) => why,
    };
    let Some(activity) = activity else {
        log(&format!("{who}: Discord refused to clear the activity ({why})"));
        return Ok(());
    };
    let plain = send_activity(pipe, pid(), Some(&activity.plain()), asset, nonce);
    let then = match &plain {
        Ok(Value::Null) => "the plain one got no answer in time".to_owned(),
        Ok(_) => "the plain one was accepted".to_owned(),
        Err(Failure::Refused(again)) => format!("the plain one was refused too ({again})"),
        Err(Failure::Lost(_)) => "the connection ended on the plain one".to_owned(),
    };
    log(&format!("{who}: Discord refused the activity ({why}), {then}"));
    match plain {
        Err(Failure::Lost(lost)) => Err(lost),
        _ => Ok(()),
    }
}

/// Answers what Discord sent meanwhile: a ping wants its pong. `Err` when the connection is gone
/// or Discord closes it.
fn pump(pipe: &mut imp::Pipe) -> Result<(), Lost> {
    while let Some((op, bytes)) = pipe.read_frame(Duration::ZERO)? {
        match op {
            2 => return Err(Lost::Closed(closing(&bytes))),
            3 => pipe.write_frame(4, &bytes)?,
            _ => {}
        }
    }
    Ok(())
}

/// `Null` when Discord did not answer in time. It most likely shows the activity anyway, and its
/// late answer is passed over like any other with another nonce.
fn send_activity(
    pipe: &mut imp::Pipe,
    pid: u32,
    activity: Option<&DiscordActivity>,
    asset: Option<&str>,
    nonce: &mut u64,
) -> Result<Value, Failure> {
    let msg = set_activity_json(pid, activity, asset, *nonce);
    *nonce = nonce.wrapping_add(1);
    let data = serde_json::to_vec(&msg).map_err(|_| Failure::Refused("not JSON".into()))?;
    pipe.write_frame(1, &data)?;
    // A successful pipe write does not mean Discord accepted the activity.
    let until = Instant::now() + ANSWER;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let Some((op, bytes)) = pipe.read_frame(left)? else {
            return Ok(Value::Null);
        };
        match op {
            1 => {
                let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
                    continue;
                };
                if let Some(ok) = accepted(&v, &msg) {
                    return if ok { Ok(v) } else { Err(Failure::Refused(refusal(&v, &msg))) };
                }
            }
            2 => return Err(Lost::Closed(closing(&bytes)).into()),
            3 => pipe.write_frame(4, &bytes)?,
            _ => {}
        }
    }
}

/// The READY that lets a connection in, or `None` for any other message.
fn ready(payload: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(payload).ok().filter(|v| v["evt"] == "READY")
}

/// The user id of the account that a READY is for.
fn user_id(ready: &Value) -> Option<String> {
    ready["data"]["user"]["id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

/// The number of an account in the log, so that the log has no user id: 1 for the first one this
/// run saw, 2 for the next.
fn account_no(user: &str) -> usize {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    let at = seen.iter().position(|u| u == user).unwrap_or_else(|| {
        seen.push(user.to_owned());
        seen.len() - 1
    });
    at + 1
}

/// Discord's code and message of a refusal, for the log. The message may quote what it refused,
/// and the log keeps no song titles or artists, so every text that was sent is left out.
fn refusal(reply: &Value, request: &Value) -> String {
    let error = &reply["data"];
    let mut message = error["message"].as_str().unwrap_or_default().to_owned();
    redact(&mut message, &request["args"]["activity"]);
    format!("{}: {}", error["code"], one_line(&message))
}

fn redact(text: &mut String, sent: &Value) {
    match sent {
        Value::String(s) if !s.is_empty() => *text = text.replace(s.as_str(), "…"),
        Value::Array(items) => items.iter().for_each(|v| redact(text, v)),
        Value::Object(fields) => fields.values().for_each(|v| redact(text, v)),
        _ => {}
    }
}

/// The code and message with which Discord closed a connection, for the log.
fn closing(payload: &[u8]) -> String {
    let close: Value = serde_json::from_slice(payload).unwrap_or_default();
    format!("code {}: {}", close["code"], one_line(close["message"].as_str().unwrap_or_default()))
}

/// A text from Discord for a line of the log, of a sane length.
fn one_line(text: &str) -> String {
    text.chars().take(300).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// When `discord.log` is moved to `discord.log.1` and begun anew.
const LOG_LIMIT: u64 = 256 * 1024;

/// Notes in `discord.log` in the data folder which pipe and account connected, why a connection
/// ended and what Discord refused. Never what plays, nor a user id or name.
fn log(line: &str) {
    // Tests leave the data folder alone.
    if !cfg!(test) {
        append(&data_dir().join("discord.log"), line, SystemTime::now());
    }
}

/// Adds a line with the time to the log at `path`, after moving a full one to `path.1`. The log is
/// no reason to fail, so its errors are passed over.
fn append(path: &Path, line: &str, now: SystemTime) {
    use std::io::Write;
    // Connections of several accounts write at once.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if fs::metadata(path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        let _ = fs::rename(path, old);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(format!("{} {line}\n", utc(now)).as_bytes());
    }
}

/// The time in UTC, as `2026-12-26 15:08:03`.
fn utc(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // The date of a day, after Howard Hinnant's `civil_from_days`: eras of 400 years, each year
    // from March on so that a leap day comes last.
    let days = secs / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let m = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let t = secs % 86_400;
    format!("{year:04}-{month:02}-{date:02} {:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

fn accepted(reply: &Value, request: &Value) -> Option<bool> {
    if reply["nonce"] != request["nonce"] {
        return None;
    }
    Some(reply["cmd"] == "SET_ACTIVITY" && reply["evt"] != "ERROR")
}

fn frame(op: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = op.to_le_bytes().to_vec();
    frame.extend((payload.len() as u32).to_le_bytes());
    frame.extend(payload);
    frame
}

impl imp::Pipe {
    /// The next frame, or `None` when none came in time.
    fn read_frame(&mut self, timeout: Duration) -> Result<Option<(u32, Vec<u8>)>, Lost> {
        let mut header = [0u8; 8];
        if !self.fill(&mut header, timeout).map_err(|()| Lost::Read)? {
            return Ok(None);
        }
        let [op, len] = [0, 4].map(|i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()));
        if len > 1024 * 1024 {
            return Err(Lost::Read);
        }
        let mut payload = vec![0u8; len as usize];
        // The rest of a frame that has begun is on its way.
        if !self.fill(&mut payload, timeout.max(Duration::from_secs(2))).map_err(|()| Lost::Read)? {
            return Err(Lost::Read);
        }
        Ok(Some((op, payload)))
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::time::Duration;

    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sa: *mut c_void,
            disposition: u32,
            flags: u32,
            template: Handle,
        ) -> Handle;
        fn WriteFile(
            handle: Handle,
            buf: *const u8,
            len: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn ReadFile(
            handle: Handle,
            buf: *mut u8,
            len: u32,
            read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn PeekNamedPipe(
            handle: Handle,
            buf: *mut c_void,
            len: u32,
            read: *mut u32,
            avail: *mut u32,
            left: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    // Fake Discord servers for tests.
    #[cfg(test)]
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            name: *const u16,
            open: u32,
            mode: u32,
            instances: u32,
            out: u32,
            inn: u32,
            timeout: u32,
            sa: *mut c_void,
        ) -> Handle;
        fn ConnectNamedPipe(handle: Handle, overlapped: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    #[cfg(test)]
    const PIPE_ACCESS_DUPLEX: u32 = 3;

    pub struct Pipe {
        handle: Handle,
    }

    unsafe impl Send for Pipe {}

    impl Drop for Pipe {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }

    impl Pipe {
        pub fn write_frame(&mut self, op: u32, payload: &[u8]) -> Result<(), super::Lost> {
            self.write_all(&super::frame(op, payload)).map_err(|()| super::Lost::Write)
        }

        fn write_all(&mut self, mut data: &[u8]) -> Result<(), ()> {
            while !data.is_empty() {
                let mut written = 0u32;
                let ok = unsafe {
                    WriteFile(
                        self.handle,
                        data.as_ptr(),
                        data.len() as u32,
                        &mut written,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 || written == 0 {
                    return Err(());
                }
                data = &data[written as usize..];
            }
            Ok(())
        }

        /// Fills `buf`. `false` when nothing came in time.
        pub fn fill(&mut self, buf: &mut [u8], timeout: Duration) -> Result<bool, ()> {
            let start = std::time::Instant::now();
            let mut got = 0usize;
            while got < buf.len() {
                let mut avail = 0u32;
                let peeked = unsafe {
                    PeekNamedPipe(
                        self.handle,
                        ptr::null_mut(),
                        0,
                        ptr::null_mut(),
                        &mut avail,
                        ptr::null_mut(),
                    )
                };
                if peeked == 0 {
                    return Err(());
                }
                if avail > 0 {
                    let mut read = 0u32;
                    let want = ((buf.len() - got) as u32).min(avail);
                    let ok = unsafe {
                        ReadFile(
                            self.handle,
                            buf[got..].as_mut_ptr(),
                            want,
                            &mut read,
                            ptr::null_mut(),
                        )
                    };
                    if ok == 0 || read == 0 {
                        return Err(());
                    }
                    got += read as usize;
                    continue;
                }
                if start.elapsed() > timeout {
                    return if got == 0 { Ok(false) } else { Err(()) };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(true)
        }
    }

    /// Both ends of a pipe, the first one as Fourify has it.
    #[cfg(test)]
    pub fn pair() -> (Pipe, Pipe) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name: Vec<u16> = format!("\\\\.\\pipe\\fourify-test-{}-{n}", std::process::id())
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let server = unsafe {
            CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX, 0, 1, 65536, 65536, 0, ptr::null_mut())
        };
        assert!(server != INVALID_HANDLE_VALUE);
        let client = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null_mut(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        assert!(client != INVALID_HANDLE_VALUE);
        // The client is there already.
        unsafe { ConnectNamedPipe(server, ptr::null_mut()) };
        (Pipe { handle: client }, Pipe { handle: server })
    }

    /// A new instance of pipe `index`, as Discord makes one for every connection, once a client
    /// has come to it.
    #[cfg(test)]
    pub fn listen(base: &str, index: usize) -> Option<Pipe> {
        const PIPE_UNLIMITED_INSTANCES: u32 = 255;
        const ERROR_PIPE_CONNECTED: u32 = 535;
        let path = path(base, index);
        let handle = unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                0,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let pipe = Pipe { handle };
        // A client that came before the wait is there already.
        let came = unsafe { ConnectNamedPipe(handle, ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        came.then_some(pipe)
    }

    fn path(base: &str, index: usize) -> Vec<u16> {
        format!(r"\\.\pipe\{base}{index}").encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn open(base: &str, index: usize) -> Option<Pipe> {
        let path = path(base, index);
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null_mut(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            None
        } else {
            Some(Pipe { handle })
        }
    }

    pub fn pipes(base: &str) -> impl Iterator<Item = Pipe> + '_ {
        (0..super::PIPES).filter_map(move |i| open(base, i))
    }

    /// The pipes there are, as bits by number. A listing of the pipes, unlike opening one, leaves
    /// it free for whoever connects.
    pub fn present(base: &str) -> u16 {
        let Ok(pipes) = std::fs::read_dir(r"\\.\pipe\") else {
            return 0;
        };
        pipes
            .flatten()
            .filter_map(|pipe| number(base, pipe.file_name().to_str()?))
            .fold(0, |found, i| found | 1 << i)
    }

    /// The number of the pipe of this name, like 1 of `discord-ipc-1`.
    pub fn number(base: &str, name: &str) -> Option<usize> {
        match name.strip_prefix(base)?.as_bytes() {
            [digit @ b'0'..=b'9'] => Some(usize::from(digit - b'0')),
            _ => None,
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::time::Duration;

    pub struct Pipe {
        pub stream: UnixStream,
    }

    impl Pipe {
        pub fn write_frame(&mut self, op: u32, payload: &[u8]) -> Result<(), super::Lost> {
            let _ = self.stream.set_write_timeout(Some(Duration::from_secs(2)));
            self.stream.write_all(&super::frame(op, payload)).map_err(|_| super::Lost::Write)
        }

        /// Fills `buf`. `false` when nothing came in time.
        pub fn fill(&mut self, buf: &mut [u8], timeout: Duration) -> Result<bool, ()> {
            let _ = self
                .stream
                .set_read_timeout(Some(timeout.max(Duration::from_millis(10))));
            let mut got = 0;
            while got < buf.len() {
                match self.stream.read(&mut buf[got..]) {
                    Ok(0) => return Err(()),
                    Ok(n) => got += n,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e)
                        if got == 0
                            && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                    {
                        return Ok(false)
                    }
                    Err(_) => return Err(()),
                }
            }
            Ok(true)
        }
    }

    /// Both ends of a pipe, the first one as Fourify has it.
    #[cfg(test)]
    pub fn pair() -> (Pipe, Pipe) {
        let (fourify, discord) = UnixStream::pair().unwrap();
        (Pipe { stream: fourify }, Pipe { stream: discord })
    }

    fn socket_paths(base: &str, index: usize) -> Vec<PathBuf> {
        let name = format!("{base}{index}");
        let mut dirs: Vec<PathBuf> = Vec::new();
        for key in ["XDG_RUNTIME_DIR", "TMPDIR"] {
            if let Some(dir) = std::env::var_os(key).filter(|v| !v.is_empty()) {
                dirs.push(PathBuf::from(&dir));
                dirs.push(
                    PathBuf::from(&dir)
                        .join("app")
                        .join("com.discordapp.Discord"),
                );
                dirs.push(PathBuf::from(&dir).join("snap.discord"));
            }
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            let support = PathBuf::from(home)
                .join("Library")
                .join("Application Support");
            for app in ["discord", "discordcanary", "discordptb"] {
                dirs.push(support.join(app));
            }
        }
        dirs.push(PathBuf::from("/tmp"));
        dirs.sort();
        dirs.dedup();
        dirs.into_iter().map(|d| d.join(&name)).collect()
    }

    pub fn open(base: &str, index: usize) -> Option<Pipe> {
        socket_paths(base, index)
            .into_iter()
            .find_map(|path| UnixStream::connect(path).ok())
            .map(|stream| Pipe { stream })
    }

    pub fn pipes(base: &str) -> impl Iterator<Item = Pipe> + '_ {
        (0..super::PIPES).filter_map(move |i| open(base, i))
    }

    /// The sockets there are, as bits by number, looked up without connecting.
    pub fn present(base: &str) -> u16 {
        (0..super::PIPES)
            .filter(|&i| socket_paths(base, i).iter().any(|path| path.exists()))
            .fold(0, |found, i| found | 1 << i)
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use std::time::Duration;

    pub struct Pipe;

    impl Pipe {
        pub fn write_frame(&mut self, _op: u32, _payload: &[u8]) -> Result<(), super::Lost> {
            Err(super::Lost::Write)
        }
        pub fn fill(&mut self, _buf: &mut [u8], _timeout: Duration) -> Result<bool, ()> {
            Err(())
        }
    }

    pub fn open(_base: &str, _index: usize) -> Option<Pipe> {
        None
    }

    pub fn pipes(_base: &str) -> impl Iterator<Item = Pipe> {
        std::iter::empty()
    }

    pub fn present(_base: &str) -> u16 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_client_id() {
        assert!(valid_client_id("302050872383242240"));
        assert!(valid_client_id("123456789012345678"));
        assert!(!valid_client_id("12345"));
        assert!(!valid_client_id("PASTE_DISCORD_APP_CLIENT_ID"));
        assert!(!valid_client_id("30205087238324224a"));
        assert!(!valid_client_id(""));
    }

    #[test]
    fn built_in_application_id_is_valid() {
        assert_eq!(DEFAULT_CLIENT_ID, "1586052877439340626");
        assert!(valid_client_id(DEFAULT_CLIENT_ID));
    }

    #[test]
    fn activity_payload_shape() {
        let act = DiscordActivity {
            details: "Song".into(),
            state: "Artist".into(),
            start_timestamp: Some(123),
            ..Default::default()
        };
        let v = activity_json(&act, Some("logo"));
        assert_eq!(v["type"], 2);
        assert_eq!(v["details"], "Song");
        assert_eq!(v["state"], "Artist");
        assert_eq!(v["timestamps"]["start"], 123);
        assert_eq!(v["assets"]["large_image"], "logo");
        let payload = set_activity_json(42, Some(&act), None, 7);
        assert_eq!(payload["cmd"], "SET_ACTIVITY");
        assert_eq!(payload["args"]["pid"], 42);
        assert_eq!(payload["nonce"], "fourify-7");
        assert_eq!(
            accepted(&json!({"cmd":"SET_ACTIVITY","nonce":"fourify-7"}), &payload),
            Some(true)
        );
        assert_eq!(
            accepted(
                &json!({"cmd":"SET_ACTIVITY","evt":"ERROR","nonce":"fourify-7"}),
                &payload
            ),
            Some(false)
        );
        assert_eq!(accepted(&json!({"nonce":"other"}), &payload), None);
        let clear = set_activity_json(42, None, None, 8);
        assert!(clear["args"]["activity"].is_null());
    }

    #[test]
    fn listening_activity() {
        let track = Track {
            uri: "spotify:track:0123456789abcdefghijkL".into(),
            title: "Test track".into(),
            artist_names: "Artist".into(),
            art: crate::catalog::ImageSet {
                sources: vec![crate::catalog::ImageSource {
                    url: "https://i.scdn.co/image/abc123".into(),
                    ..Default::default()
                }],
            },
            album: Some(crate::catalog::AlbumRef {
                uri: "spotify:album:0123456789abcdefghijkL".into(),
                name: "Test album".into(),
            }),
            ..Default::default()
        };
        let activity = DiscordActivity::for_track(&track, 25_000, 180_000);
        let json = activity_json(&activity, None);
        assert_eq!(
            json["assets"]["large_image"],
            "https://i.scdn.co/image/abc123"
        );
        assert!(json["assets"].get("small_image").is_none());
        assert_eq!(json["assets"]["large_text"], "Test album");
        assert!(json.get("buttons").is_none());
        assert_eq!(
            json["details_url"],
            "https://open.spotify.com/track/0123456789abcdefghijkL"
        );
        assert_eq!(json["assets"]["large_url"], json["details_url"]);
        let with_button = activity_json(&activity.clone().with_button(" Spotify'da çal "), None);
        assert_eq!(
            with_button["buttons"],
            json!([{ "label": "Spotify'da çal", "url": json["details_url"] }])
        );
        assert_eq!(button_label(&"x".repeat(40)).unwrap().len(), 32);
        assert_eq!(button_label(&"ç".repeat(40)).unwrap().chars().count(), 32);
        assert_eq!(button_label("   "), None);
        assert_eq!(
            activity_json(&activity.clone().with_button(""), None).get("buttons"),
            None
        );
        assert_eq!(
            activity.end_timestamp.unwrap() - activity.start_timestamp.unwrap(),
            180
        );
        let long_tail = DiscordActivity::for_track(&track, 25_000, 180_900);
        assert_eq!(long_tail.end_timestamp.unwrap() - long_tail.start_timestamp.unwrap(), 180);
        assert_eq!(json["state"], "Artist");
        let local = Track {
            uri: "spotify:local:private".into(),
            ..track
        };
        // No public link, no button.
        let local = activity_json(&DiscordActivity::for_track(&local, 0, 0).with_button("Play"), None);
        assert!(local.get("buttons").is_none());
        assert!(local.get("details_url").is_none());
        assert!(local["assets"].get("large_url").is_none());
        assert_eq!(local["assets"]["large_image"], FOURIFY_LOGO);
        assert!(public_link("spotify:episode:0123456789abcdefghijkL").is_some());
        assert!(public_link("spotify:track:0123456789abcdefghijkL?token").is_none());
        assert!(public_link("ytm:album:MPREb_1").is_none());
        assert!(public_link("ytm:dQw4w9WgXc").is_none());
        assert!(ready(br#"{"evt":"READY"}"#).is_some());
        assert!(ready(br#"{"evt":"ERROR","data":"READY"}"#).is_none());
        let answer = ready(br#"{"cmd":"DISPATCH","evt":"READY","data":{"v":1,"user":{"id":"42","username":"x"}}}"#);
        assert_eq!(user_id(&answer.unwrap()).as_deref(), Some("42"));
        assert_eq!(user_id(&json!({ "evt": "READY", "data": {} })), None);
    }

    #[test]
    fn a_song_of_youtube_music_has_its_cover_and_link() {
        let cover = "https://lh3.googleusercontent.com/abc-_9=w544-h544-l90-rj";
        let track = Track {
            uri: "ytm:dQw4w9WgXcQ".into(),
            title: "Song".into(),
            artist_names: "Artist".into(),
            art: crate::catalog::ImageSet {
                sources: vec![crate::catalog::ImageSource { url: cover.into(), ..Default::default() }],
            },
            ..Default::default()
        };
        let json = activity_json(&DiscordActivity::for_track(&track, 0, 200_000).with_button("Play on YouTube Music"), None);
        assert_eq!(json["assets"]["large_image"], cover);
        assert_eq!(json["details_url"], "https://music.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(json["assets"]["large_url"], json["details_url"]);
        assert_eq!(json["buttons"], json!([{ "label": "Play on YouTube Music", "url": json["details_url"] }]));
        assert!(public_cover("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg"));
        for url in [
            "https://lh3.googleusercontent.com/",
            "https://lh3.googleusercontent.com/a b",
            "https://lh3.googleusercontent.com/a?x=1",
            "https://evil.com/lh3.googleusercontent.com/a",
            "https://googleusercontent.com.evil.com/a",
            "http://lh3.googleusercontent.com/a",
            "https://music.youtube.com/image/mixart?r=x",
        ] {
            assert!(!public_cover(url), "{url}");
        }
        assert!(!public_cover(&format!("https://lh3.googleusercontent.com/{}", "a".repeat(250))));
        // Without a cover Discord shows Fourify's logo, and the link stays.
        let bare = activity_json(&DiscordActivity::for_track(&Track { art: Default::default(), ..track }, 0, 0), None);
        assert_eq!(bare["assets"]["large_image"], FOURIFY_LOGO);
        assert!(bare["assets"].get("large_url").is_none());
        assert_eq!(bare["details_url"], "https://music.youtube.com/watch?v=dQw4w9WgXcQ");
    }

    #[test]
    #[ignore = "briefly sets and clears a diagnostic activity in Discord desktop"]
    fn live_discord_application() {
        let (mut pipe, _) = connect(DEFAULT_CLIENT_ID, &mut || false).expect("Discord READY");
        let mut nonce = 1;
        let mut activity = DiscordActivity::now("Fourify", "Rich Presence");
        activity.end_timestamp = activity.start_timestamp.map(|s| s + 60);
        activity.link = Some("https://open.spotify.com/".into());
        activity = activity.with_button("Play on Spotify");
        let reply = send_activity(&mut pipe, pid(), Some(&activity), None, &mut nonce);
        let cleared = send_activity(&mut pipe, pid(), None, None, &mut nonce);
        let data = &reply.expect("SET_ACTIVITY rejected")["data"];
        assert!(cleared.is_ok(), "clear rejected");
        assert_eq!(data["application_id"], DEFAULT_CLIENT_ID);
        assert_eq!(data["type"], 2);
        assert!(data["assets"]["large_image"].is_string());
        let start = data["timestamps"]["start"].as_u64().unwrap();
        let end = data["timestamps"]["end"].as_u64().unwrap();
        assert!(matches!(end - start, 60 | 60_000));
        assert_eq!(data["buttons"].as_array().map(Vec::len), Some(1), "{data}");
    }

    #[test]
    fn texts_keep_to_what_discord_takes() {
        assert_eq!(text_field(&"я".repeat(200)).unwrap().chars().count(), 128);
        assert_eq!(text_field(&"🎵".repeat(100)).unwrap().chars().count(), 64);
        assert_eq!(text_field("X").unwrap().encode_utf16().count(), 2);
        assert_eq!(text_field("🎵").as_deref(), Some("🎵"));
        assert_eq!(text_field(" "), None);
        let json = activity_json(&DiscordActivity::now("", "X"), None);
        assert!(json.get("details").is_none());
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn a_slow_or_busy_discord_keeps_the_connection() {
        let (mut fourify, mut discord) = imp::pair();
        let read = |pipe: &mut imp::Pipe| pipe.read_frame(Duration::from_secs(5)).unwrap().unwrap();
        let discord = thread::spawn(move || {
            // Too busy to answer in time: the answer comes after the next activity.
            let first: Value = serde_json::from_slice(&read(&mut discord).1).unwrap();
            let second: Value = serde_json::from_slice(&read(&mut discord).1).unwrap();
            let answer = |request: &Value, evt: Option<&str>| {
                json!({ "cmd": "SET_ACTIVITY", "evt": evt, "nonce": request["nonce"], "data": {} }).to_string()
            };
            discord.write_frame(1, answer(&first, None).as_bytes()).unwrap();
            discord.write_frame(3, b"ping").unwrap();
            assert_eq!(read(&mut discord), (4, b"ping".to_vec()));
            discord.write_frame(1, answer(&second, None).as_bytes()).unwrap();
            // A refused activity goes again without pictures and links.
            let full: Value = serde_json::from_slice(&read(&mut discord).1).unwrap();
            assert!(full["args"]["activity"]["assets"]["large_image"].as_str().unwrap().starts_with("https://i.scdn.co/"));
            discord.write_frame(1, answer(&full, Some("ERROR")).as_bytes()).unwrap();
            let plain: Value = serde_json::from_slice(&read(&mut discord).1).unwrap();
            assert_eq!(plain["args"]["activity"]["details"], "Song");
            assert_eq!(plain["args"]["activity"]["assets"]["large_image"], FOURIFY_LOGO);
            assert!(plain["args"]["activity"].get("buttons").is_none());
            discord.write_frame(1, answer(&plain, None).as_bytes()).unwrap();
            // While nothing plays, a ping, then a close.
            discord.write_frame(3, b"idle").unwrap();
            assert_eq!(read(&mut discord), (4, b"idle".to_vec()));
            discord.write_frame(2, br#"{"code":1000,"message":"bye"}"#).unwrap();
            discord
        });
        let mut nonce = 1;
        let started = Instant::now();
        assert_eq!(send_activity(&mut fourify, 1, None, None, &mut nonce), Ok(Value::Null), "no answer is no loss");
        assert!(started.elapsed() >= ANSWER);
        assert_eq!(send_activity(&mut fourify, 1, None, None, &mut nonce).unwrap()["nonce"], "fourify-2");
        let track = Track {
            uri: "spotify:track:0123456789abcdefghijkL".into(),
            title: "Song".into(),
            artist_names: "Artist".into(),
            art: crate::catalog::ImageSet {
                sources: vec![crate::catalog::ImageSource { url: "https://i.scdn.co/image/abc123".into(), ..Default::default() }],
            },
            ..Default::default()
        };
        let activity = DiscordActivity::for_track(&track, 0, 180_000).with_button("Play on Spotify");
        assert!(show(&mut fourify, Some(&activity), None, &mut nonce, "test").is_ok());
        let until = Instant::now() + Duration::from_secs(5);
        while pump(&mut fourify).is_ok() {
            assert!(Instant::now() < until, "Discord closed the connection");
            thread::sleep(Duration::from_millis(10));
        }
        drop(discord.join().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_connection_waits_for_its_turn() {
        use std::os::unix::net::UnixStream;
        let pipe = |answer: Option<(u64, &'static str)>| {
            let (stream, discord) = UnixStream::pair().unwrap();
            let mut discord = imp::Pipe { stream: discord };
            thread::spawn(move || {
                discord.read_frame(Duration::from_secs(5)).unwrap().unwrap();
                if let Some((after, evt)) = answer {
                    thread::sleep(Duration::from_millis(after));
                    let _ = discord.write_frame(1, json!({ "evt": evt }).to_string().as_bytes());
                    let _ = discord.read_frame(Duration::from_secs(5));
                }
            });
            imp::Pipe { stream }
        };
        let start = Instant::now();
        let mut stop = || false;
        // One hangs up, one refuses, one answers when others would have given up.
        let pipes = [pipe(None), pipe(Some((0, "ERROR"))), pipe(Some((2600, "READY")))];
        assert!(handshake(pipes.into_iter(), "1", &mut stop).is_some());
        assert!(start.elapsed() >= Duration::from_millis(2600));
        // Nobody is left to wait for.
        assert!(handshake([pipe(None)].into_iter(), "1", &mut stop).is_none());
        assert!(handshake([pipe(Some((9000, "READY")))].into_iter(), "1", &mut || true).is_none());
        assert!(start.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn the_log_has_the_time_and_moves_a_full_one_aside() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(utc(at(0)), "1970-01-01 00:00:00");
        assert_eq!(utc(at(951_868_800)), "2000-03-01 00:00:00");
        assert_eq!(utc(at(1_709_251_199)), "2024-02-29 23:59:59");
        assert_eq!(utc(at(1_798_297_683)), "2026-12-26 15:08:03");
        let dir = std::env::temp_dir().join(format!("fourify-discord-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("discord.log");
        append(&path, "discord-ipc-1: connected, account 1", at(1_798_297_683));
        append(&path, "discord-ipc-1 is gone", at(1_798_297_684));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "2026-12-26 15:08:03 discord-ipc-1: connected, account 1\n2026-12-26 15:08:04 discord-ipc-1 is gone\n"
        );
        // The second time, the older one goes.
        for full in [b'x', b'y'] {
            let old = vec![full; LOG_LIMIT as usize + 1];
            fs::write(&path, &old).unwrap();
            append(&path, "discord-ipc-0 is back", at(0));
            assert_eq!(fs::read_to_string(&path).unwrap(), "1970-01-01 00:00:00 discord-ipc-0 is back\n");
            assert!(fs::read(dir.join("discord.log.1")).unwrap() == old);
        }
        // Without its folder there is no log, and no fuss.
        append(&dir.join("missing").join("discord.log"), "nothing", at(0));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_log_has_no_activity_texts_nor_user_ids() {
        assert_eq!(closing(br#"{"code":1000,"message":"bye"}"#), "code 1000: bye");
        assert_eq!(closing(b"not JSON"), "code null: ");
        let activity = DiscordActivity::now("Secret Song", "Some Artist");
        let request = set_activity_json(1, Some(&activity), None, 1);
        let message = "\"details\" with value \"Secret Song\" fails\nfor Some Artist";
        let reply = json!({ "evt": "ERROR", "data": { "code": 4000, "message": message } });
        assert_eq!(refusal(&reply, &request), "4000: \"details\" with value \"…\" fails for …");
        let user = format!("fourify-test-{}", std::process::id());
        let number = account_no(&user);
        assert_eq!(account_no(&user), number);
        assert_ne!(account_no(&format!("{user}-other")), number);
    }

    /// Accounts that a fake Discord has signed in, each on a Windows pipe of this test's own.
    #[cfg(windows)]
    mod accounts {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        /// Names of pipes that only one test has.
        fn pipes() -> String {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            format!("fourify-fake-{}-{}-ipc-", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
        }

        #[derive(Debug, PartialEq)]
        enum Seen {
            Activity(Value),
            HungUp,
        }

        /// One account of Discord: a pipe with an instance for every connection, which says READY
        /// with the user id and takes every activity.
        struct Account {
            base: String,
            index: usize,
            stop: Arc<AtomicBool>,
            close: Arc<AtomicBool>,
            hellos: Arc<AtomicUsize>,
            seen: Receiver<Seen>,
            listener: Option<JoinHandle<()>>,
        }

        impl Account {
            fn sign_in(base: &str, index: usize, user: &str) -> Self {
                let (tx, seen) = mpsc::channel();
                let stop = Arc::new(AtomicBool::new(false));
                let close = Arc::new(AtomicBool::new(false));
                let hellos = Arc::new(AtomicUsize::new(0));
                let (name, user, until, closing, count) =
                    (base.to_owned(), user.to_owned(), stop.clone(), close.clone(), hellos.clone());
                let listener = thread::spawn(move || {
                    while !until.load(Ordering::Relaxed) {
                        let Some(conn) = imp::listen(&name, index) else {
                            thread::sleep(Duration::from_millis(10));
                            continue;
                        };
                        if until.load(Ordering::Relaxed) {
                            break;
                        }
                        let (user, closing, count, tx) = (user.clone(), closing.clone(), count.clone(), tx.clone());
                        thread::spawn(move || answer(conn, &user, &closing, &count, &tx));
                    }
                });
                Self { base: base.to_owned(), index, stop, close, hellos, seen, listener: Some(listener) }
            }

            /// Signs the account out: Discord closes its connections, and its pipe goes.
            fn sign_out(&mut self) {
                self.close.store(true, Ordering::Relaxed);
                self.stop.store(true, Ordering::Relaxed);
                if let Some(listener) = self.listener.take() {
                    // It waits for a client to come.
                    while !listener.is_finished() {
                        drop(imp::open(&self.base, self.index));
                        thread::sleep(Duration::from_millis(10));
                    }
                }
            }

            fn hellos(&self) -> usize {
                self.hellos.load(Ordering::Relaxed)
            }

            fn next(&self) -> Option<Seen> {
                self.seen.recv_timeout(Duration::from_secs(5)).ok()
            }

            /// The next activity that Fourify sends, past connections that end.
            fn next_activity(&self) -> Option<Value> {
                loop {
                    if let Seen::Activity(activity) = self.next()? {
                        return Some(activity);
                    }
                }
            }

            /// How many activities came since the last look.
            fn activities(&self) -> usize {
                self.seen.try_iter().filter(|seen| matches!(seen, Seen::Activity(_))).count()
            }
        }

        impl Drop for Account {
            fn drop(&mut self) {
                self.sign_out();
            }
        }

        /// Discord's side of one connection.
        fn answer(mut conn: imp::Pipe, user: &str, close: &AtomicBool, hellos: &AtomicUsize, seen: &Sender<Seen>) {
            while !close.load(Ordering::Relaxed) {
                match conn.read_frame(Duration::from_millis(20)) {
                    Ok(None) => {}
                    Ok(Some((0, _))) => {
                        hellos.fetch_add(1, Ordering::Relaxed);
                        let ready = json!({
                            "cmd": "DISPATCH",
                            "evt": "READY",
                            "data": { "v": 1, "user": { "id": user, "username": "fake" } }
                        });
                        let _ = conn.write_frame(1, ready.to_string().as_bytes());
                    }
                    Ok(Some((1, payload))) => {
                        let request: Value = serde_json::from_slice(&payload).unwrap();
                        let _ = seen.send(Seen::Activity(request["args"]["activity"].clone()));
                        let reply = json!({ "cmd": "SET_ACTIVITY", "nonce": request["nonce"], "data": {} });
                        let _ = conn.write_frame(1, reply.to_string().as_bytes());
                    }
                    Ok(Some(_)) => {}
                    Err(_) => {
                        let _ = seen.send(Seen::HungUp);
                        return;
                    }
                }
            }
            let _ = conn.write_frame(2, br#"{"code":1000,"message":"signed out"}"#);
            // Fourify hangs up on that.
            while let Ok(Some(_)) = conn.read_frame(Duration::from_secs(5)) {}
            let _ = seen.send(Seen::HungUp);
        }

        fn wait_for(what: impl Fn() -> bool) {
            let until = Instant::now() + Duration::from_secs(5);
            while !what() {
                assert!(Instant::now() < until, "timed out");
                thread::sleep(Duration::from_millis(10));
            }
        }

        #[test]
        fn a_look_at_the_pipes_leaves_them_free() {
            let base = pipes();
            let name = base.clone();
            let server = thread::spawn(move || imp::listen(&name, 6).map(|mut pipe| pipe.read_frame(Duration::from_secs(5))));
            wait_for(|| imp::present(&base) == 1 << 6);
            for _ in 0..5 {
                assert_eq!(imp::present(&base), 1 << 6);
            }
            // Had a look connected to it, the one instance there is would be taken.
            let mut client = imp::open(&base, 6).expect("a free pipe");
            client.write_frame(0, b"hello").unwrap();
            assert_eq!(server.join().unwrap(), Some(Ok(Some((0, b"hello".to_vec())))));
            assert_eq!(imp::number(DISCORD_PIPES, "discord-ipc-7"), Some(7));
            for name in ["discord-ipc-10", "discord-ipc-", "discord-ipc-x", "my-discord-ipc-1", r"Local\discord-ipc-1"] {
                assert_eq!(imp::number(DISCORD_PIPES, name), None, "{name}");
            }
        }

        #[test]
        fn every_account_shows_the_card() {
            let base = pipes();
            let accounts = [Account::sign_in(&base, 1, "111"), Account::sign_in(&base, 2, "222")];
            let presence = spawn_at(&base, DEFAULT_CLIENT_ID, None);
            presence.set(DiscordActivity::now("Song", "Artist"));
            for account in &accounts {
                assert_eq!(account.next_activity().unwrap()["details"], "Song");
            }
            wait_for(|| presence.accounts() == 2);
            assert!(presence.connected());
        }

        #[test]
        fn an_account_signed_in_again_gets_what_plays() {
            let base = pipes();
            let mut first = Account::sign_in(&base, 0, "111");
            let second = Account::sign_in(&base, 1, "222");
            let presence = spawn_at(&base, DEFAULT_CLIENT_ID, None);
            presence.set(DiscordActivity::now("First", "Artist"));
            for account in [&first, &second] {
                assert_eq!(account.next_activity().unwrap()["details"], "First");
            }
            wait_for(|| presence.accounts() == 2);
            // Discord closes the connection of the first account, and its pipe goes.
            first.sign_out();
            wait_for(|| presence.accounts() == 1);
            presence.set(DiscordActivity::now("Second", "Artist"));
            assert_eq!(second.next_activity().unwrap()["details"], "Second");
            // Back on its pipe, it gets what plays without a new song.
            let again = Account::sign_in(&base, 0, "111");
            assert_eq!(again.next_activity().unwrap()["details"], "Second");
            wait_for(|| presence.accounts() == 2);
            assert_eq!(second.activities(), 0);
        }

        #[test]
        fn one_account_on_two_pipes_shows_once() {
            let base = pipes();
            let mut accounts = [Account::sign_in(&base, 4, "333"), Account::sign_in(&base, 7, "333")];
            let hellos = |accounts: &[Account; 2]| accounts.iter().map(Account::hellos).sum::<usize>();
            let presence = spawn_at(&base, DEFAULT_CLIENT_ID, None);
            presence.set(DiscordActivity::now("Song", "Artist"));
            wait_for(|| presence.accounts() == 1 && hellos(&accounts) == 2);
            // Time for many looks, and the other pipe does not connect again.
            thread::sleep(LOOK * 10);
            assert_eq!(hellos(&accounts), 2);
            assert_eq!(presence.accounts(), 1);
            let shown = accounts.each_ref().map(Account::activities);
            assert!(matches!(shown, [1, 0] | [0, 1]), "{shown:?}");
            // When the pipe that shows it goes, the other one takes over.
            let [a, b] = &mut accounts;
            let (gone, other) = if shown[0] == 1 { (a, b) } else { (b, a) };
            gone.sign_out();
            assert_eq!(other.next_activity().unwrap()["details"], "Song");
            wait_for(|| presence.accounts() == 1);
        }

        #[test]
        fn clear_and_the_end_reach_every_account() {
            let base = pipes();
            let accounts = [Account::sign_in(&base, 0, "111"), Account::sign_in(&base, 1, "222")];
            let presence = spawn_at(&base, DEFAULT_CLIENT_ID, None);
            presence.set(DiscordActivity::now("Song", "Artist"));
            for account in &accounts {
                assert_eq!(account.next_activity().unwrap()["details"], "Song");
            }
            presence.clear();
            for account in &accounts {
                assert_eq!(account.next_activity(), Some(Value::Null));
            }
            // The connections stay, as Discord takes two of them a minute.
            assert_eq!(presence.accounts(), 2);
            presence.set(DiscordActivity::now("Again", "Artist"));
            for account in &accounts {
                assert_eq!(account.next_activity().unwrap()["details"], "Again");
            }
            // A presence dropped clears the card and hangs up everywhere.
            drop(presence);
            for account in &accounts {
                assert_eq!(account.next(), Some(Seen::Activity(Value::Null)));
                assert_eq!(account.next(), Some(Seen::HungUp));
            }
        }
    }
}
