//! Discord Rich Presence (raw IPC over `\\.\pipe\discord-ipc-N` on Windows,
//! Unix domain sockets on Linux/macOS).
//!
//! Every install uses the built-in public application id [`DEFAULT_CLIENT_ID`].
//! Discord shows the name of that application, so the card reads "Listening to Fourify".
//! The CLI accepts `FOURIFY_DISCORD_CLIENT_ID` for development/testing.
//! Optional application logo asset key (e.g. `fourify_logo`) via
//! `FOURIFY_DISCORD_ASSET` or `discord_asset.txt` in the data folder.

use crate::{catalog::Track, user_data::data_dir};
use serde_json::{json, Value};
use std::fs;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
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
    connected: Arc<AtomicBool>,
}

impl DiscordPresence {
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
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
    let (tx, rx) = mpsc::channel::<Option<DiscordActivity>>();
    let client_id = client_id.trim().to_string();
    let connected = Arc::new(AtomicBool::new(false));
    let status = connected.clone();
    thread::spawn(move || run_loop(client_id, asset, rx, status));
    DiscordPresence { tx, connected }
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
const TURN: Duration = Duration::from_secs(70);
/// How long Discord may take to answer an activity. A slower answer is no reason to hang up: that
/// clears the card, and connecting again may take a minute.
const ANSWER: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(5) };
/// Discord shows five activities in 20 seconds. Of a quick row of them, such as songs skipped
/// through or a seek bar dragged about, it gets the last.
const SPACING: Duration = Duration::from_secs(4);

fn connect(client_id: &str, stop: &mut dyn FnMut() -> bool) -> Option<imp::Pipe> {
    handshake(imp::pipes(), client_id, stop)
}

fn handshake(
    pipes: impl Iterator<Item = imp::Pipe>,
    client_id: &str,
    stop: &mut dyn FnMut() -> bool,
) -> Option<imp::Pipe> {
    let hello = json!({ "v": 1, "client_id": client_id }).to_string();
    let mut waiting = Vec::new();
    for mut pipe in pipes {
        if pipe.write_frame(0, hello.as_bytes()).is_err() {
            continue;
        }
        match pipe.read_frame(Duration::from_secs(2)) {
            Ok(Some((1, payload))) if ready(&payload) => return Some(pipe),
            Ok(None) => waiting.push(pipe),
            _ => {}
        }
    }
    let start = Instant::now();
    while !waiting.is_empty() && start.elapsed() < TURN && !stop() {
        let mut i = 0;
        while i < waiting.len() {
            match waiting[i].read_frame(Duration::from_millis(300)) {
                Ok(Some((1, payload))) if ready(&payload) => return Some(waiting.swap_remove(i)),
                Ok(None) => i += 1,
                _ => {
                    waiting.remove(i);
                }
            }
        }
    }
    None
}

fn run_loop(
    client_id: String,
    asset: Option<String>,
    rx: Receiver<Option<DiscordActivity>>,
    status: Arc<AtomicBool>,
) {
    let mut conn: Option<imp::Pipe> = None;
    let mut pending: Option<Option<DiscordActivity>> = None;
    let mut nonce = 1u64;
    let mut last = None;
    let mut sent_at: Option<Instant> = None;
    loop {
        status.store(conn.is_some(), Ordering::Relaxed);
        if conn.is_none() {
            // A disconnected Discord must not leave a retry thread alive after
            // sign-out or publish stale activity when Discord finally starts.
            loop {
                match rx.try_recv() {
                    Ok(activity) => pending = Some(activity),
                    Err(mpsc::TryRecvError::Disconnected) => return,
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            let msg = match pending.take() {
                Some(m) => Some(m),
                None => match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(m) => Some(m),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                },
            };
            if let Some(m) = msg {
                last = m.clone();
                if m.is_none() {
                    continue;
                }
                // What plays can change until Discord answers.
                let mut now = m;
                let mut gone = false;
                conn = connect(&client_id, &mut || {
                    loop {
                        match rx.try_recv() {
                            Ok(activity) => now = activity,
                            Err(e) => {
                                gone = e == mpsc::TryRecvError::Disconnected;
                                return gone;
                            }
                        }
                    }
                });
                if gone {
                    return;
                }
                last = now.clone();
                pending = Some(now);
                if conn.is_none() {
                    thread::sleep(Duration::from_millis(1000));
                }
            }
            continue;
        }
        if let Some(m) = pending.take() {
            sent_at = Some(Instant::now());
            if lost(show(conn.as_mut().unwrap(), m.as_ref(), asset.as_deref(), &mut nonce)) {
                conn = None;
                pending = Some(m);
                thread::sleep(Duration::from_millis(1000));
            }
            continue;
        }
        let pipe = conn.as_mut().unwrap();
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(mut m) => {
                let until = sent_at.map_or_else(Instant::now, |at| at + SPACING);
                loop {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    match rx.recv_timeout(left) {
                        Ok(latest) => m = latest,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            let _ = send_activity(pipe, pid(), None, asset.as_deref(), &mut nonce);
                            return;
                        }
                    }
                }
                while let Ok(latest) = rx.try_recv() {
                    m = latest;
                }
                last = m.clone();
                sent_at = Some(Instant::now());
                if lost(show(pipe, m.as_ref(), asset.as_deref(), &mut nonce)) {
                    conn = None;
                    pending = Some(m);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if pump(pipe).is_err() {
                    conn = None;
                    pending = Some(last.clone());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = send_activity(pipe, pid(), None, asset.as_deref(), &mut nonce);
                return;
            }
        }
    }
}

fn pid() -> u32 {
    std::process::id()
}

#[derive(Debug, PartialEq)]
enum Failure {
    Refused,
    Lost,
}

impl From<()> for Failure {
    fn from(_: ()) -> Self {
        Self::Lost
    }
}

/// Whether to connect again. Discord would refuse the same activity again too.
fn lost(sent: Result<Value, Failure>) -> bool {
    matches!(sent, Err(Failure::Lost))
}

/// Sends the activity, or where Discord refuses it, the same without pictures and links, so that
/// the card still shows what plays rather than what played before.
fn show(
    pipe: &mut imp::Pipe,
    activity: Option<&DiscordActivity>,
    asset: Option<&str>,
    nonce: &mut u64,
) -> Result<Value, Failure> {
    match (send_activity(pipe, pid(), activity, asset, nonce), activity) {
        (Err(Failure::Refused), Some(a)) => send_activity(pipe, pid(), Some(&a.plain()), asset, nonce),
        (sent, _) => sent,
    }
}

/// Answers what Discord sent meanwhile: a ping wants its pong. `Err` when the connection is gone
/// or Discord closes it.
fn pump(pipe: &mut imp::Pipe) -> Result<(), ()> {
    while let Some((op, bytes)) = pipe.read_frame(Duration::ZERO)? {
        match op {
            2 => return Err(()),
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
    let data = serde_json::to_vec(&msg).map_err(|_| Failure::Refused)?;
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
                    return if ok { Ok(v) } else { Err(Failure::Refused) };
                }
            }
            2 => return Err(Failure::Lost),
            3 => pipe.write_frame(4, &bytes)?,
            _ => {}
        }
    }
}

fn ready(payload: &[u8]) -> bool {
    serde_json::from_slice::<Value>(payload).is_ok_and(|v| v["evt"] == "READY")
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
    fn read_frame(&mut self, timeout: Duration) -> Result<Option<(u32, Vec<u8>)>, ()> {
        let mut header = [0u8; 8];
        if !self.fill(&mut header, timeout)? {
            return Ok(None);
        }
        let [op, len] = [0, 4].map(|i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()));
        if len > 1024 * 1024 {
            return Err(());
        }
        let mut payload = vec![0u8; len as usize];
        // The rest of a frame that has begun is on its way.
        if !self.fill(&mut payload, timeout.max(Duration::from_secs(2)))? {
            return Err(());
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
        pub fn write_frame(&mut self, op: u32, payload: &[u8]) -> Result<(), ()> {
            self.write_all(&super::frame(op, payload))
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
        }
        const PIPE_ACCESS_DUPLEX: u32 = 3;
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

    fn open_pipe(index: usize) -> Option<Pipe> {
        let path: Vec<u16> = format!("\\\\.\\pipe\\discord-ipc-{index}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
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

    pub fn pipes() -> impl Iterator<Item = Pipe> {
        (0..10).filter_map(open_pipe)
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
        pub fn write_frame(&mut self, op: u32, payload: &[u8]) -> Result<(), ()> {
            let _ = self.stream.set_write_timeout(Some(Duration::from_secs(2)));
            self.stream.write_all(&super::frame(op, payload)).map_err(|_| ())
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

    fn socket_paths(index: usize) -> Vec<PathBuf> {
        let name = format!("discord-ipc-{index}");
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

    pub fn pipes() -> impl Iterator<Item = Pipe> {
        (0..10)
            .flat_map(socket_paths)
            .filter_map(|path| UnixStream::connect(path).ok())
            .map(|stream| Pipe { stream })
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use std::time::Duration;

    pub struct Pipe;

    impl Pipe {
        pub fn write_frame(&mut self, _op: u32, _payload: &[u8]) -> Result<(), ()> {
            Err(())
        }
        pub fn fill(&mut self, _buf: &mut [u8], _timeout: Duration) -> Result<bool, ()> {
            Err(())
        }
    }

    pub fn pipes() -> impl Iterator<Item = Pipe> {
        std::iter::empty()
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
        assert!(ready(br#"{"evt":"READY"}"#));
        assert!(!ready(br#"{"evt":"ERROR","data":"READY"}"#));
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
        let mut pipe = connect(DEFAULT_CLIENT_ID, &mut || false).expect("Discord READY");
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
        assert!(show(&mut fourify, Some(&activity), None, &mut nonce).is_ok());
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
}
