//! Jam: Fourify apps listen together. The one who starts it shares what plays on this computer,
//! the others play the same song at the same place, each from their own account or from YouTube
//! Music. There is no server of ours in between: iroh connects the apps directly, and through the
//! public relays of n0 where it cannot.
//!
//! Each guest opens one stream to the host, and both write one JSON message per line on it.
use iroh::{
    endpoint::{presets, ConnectionError, Connection, Incoming, RecvStream, SendStream, VarInt},
    Endpoint, EndpointId,
};
use crate::compare::Taste;
use crate::quiz::{Clue, Mode};
use rust_glass::context::Waker;
use rustify_core::catalog::{ImageSet, Track};
use rustify_player::{Player, PlayerState};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::{mpsc as std_mpsc, Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    sync::{broadcast, mpsc, OwnedSemaphorePermit, Semaphore},
};

const ALPN: &[u8] = b"fourify/jam/1";
pub const MAX_GUESTS: usize = 8;
/// What an invite looks like as a link that Windows opens Fourify with.
const LINK: &str = "fourify://jam/";
/// The page that opens such a link. Chat apps show only web addresses as links, so this is the
/// link Fourify copies. The code after `#` never reaches the server. See `site/`.
const PAGE: &str = "https://jam.4cord.com/#";
/// What an invite may come in, the longest first: a link to the page as it is copied, with the
/// code as its path, and without `https://` as some chat apps show it.
const WRAPS: [&str; 7] = [
    PAGE,
    "http://jam.4cord.com/#",
    "https://jam.4cord.com/",
    "http://jam.4cord.com/",
    LINK,
    "jam.4cord.com/#",
    "jam.4cord.com/",
];
/// Longer lines end the connection.
const MAX_LINE: usize = 64 * 1024;
const NAME_LEN: usize = 40;
/// How a connection is closed.
const BYE: u32 = 0;
const ENDED: u32 = 1;
const FULL: u32 = 8;
/// How often the host looks at its player, and tells the guests when nothing changed.
const TICK: Duration = Duration::from_millis(250);
const SYNC_EVERY: Duration = Duration::from_secs(1);
/// A position that moved this much more than the time did was a seek.
const JUMP_MS: u64 = 1500;
/// How far a guest may be from the host before it seeks.
const DRIFT_MS: u64 = 300;
/// Time after a seek or a new song before the position is looked at again.
const COOLDOWN: Duration = Duration::from_secs(3);
/// A song that has not started by then cannot be played here.
const LOAD_WAIT: Duration = Duration::from_secs(15);
/// Close to the start or the end of a song, a different one here is the song ending, not a choice.
const EDGE_MS: u64 = 5000;
/// The most a seek is pushed ahead to make up for the time it takes.
const MAX_LEAD_MS: i64 = 1500;
/// The most songs a guest who controls the music sends to be played.
pub const MAX_PLAY: usize = 20;
/// How often a guest may change the song, and pause or seek.
const PLAY_EVERY: Duration = Duration::from_millis(500);
const TURN_EVERY: Duration = Duration::from_millis(100);

// ---------------------------------------------------------------- invites

/// The invite code of a Jam: its key in base32, 52 letters and digits.
pub fn code(id: EndpointId) -> String {
    data_encoding::BASE32_NOPAD.encode(id.as_bytes()).to_ascii_lowercase()
}

/// The link of an invite to share: the page that opens Fourify at it.
pub fn link(code: &str) -> String {
    format!("{PAGE}{code}")
}

/// Reads an invite code, with or without a link around it. Spaces and line breaks from a
/// message it was copied out of do not matter.
pub fn parse_invite(s: &str) -> Option<EndpointId> {
    let s = s.trim();
    let wrap = WRAPS.iter().find(|w| s.get(..w.len()).is_some_and(|head| head.eq_ignore_ascii_case(w)));
    let s = wrap.map_or(s, |w| &s[w.len()..]);
    let s: String = s.chars().filter(|c| !c.is_whitespace() && *c != '/').collect::<String>().to_ascii_lowercase();
    if s.len() != 52 && s.len() != 64 {
        return None;
    }
    s.parse().ok()
}

// ---------------------------------------------------------------- messages

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Msg {
    // A guest to the host.
    Hello {
        name: String,
        /// The guest can play a song quiz with the host. Guests before it say nothing of it.
        #[serde(default)]
        quiz: bool,
        /// And its other questions than the names of the songs.
        #[serde(default)]
        modes: bool,
    },
    Ping { id: u64, t0_us: u64 },
    QueueAdd { track: Track, next: bool },
    // A guest to the host, which plays it for everyone when it lets that guest.
    Play { label: String, uri: String, tracks: Vec<Track> },
    Skip { step: i8 },
    SetPaused { paused: bool },
    Seek { position_ms: u64 },
    // The host to its guests.
    Welcome { host: String },
    Now(Now),
    Pong { id: u64, t0_us: u64, t1_us: u64 },
    Members { names: Vec<String> },
    /// What the host lets this guest do. A host before it lets them queue songs, and no more.
    Allowed(May),
    /// What someone heard, to compare (see [`crate::compare`]): a guest's to the host, which
    /// names who it is of and sends it on to the others. Only for those who press for it.
    Taste {
        /// The host is 0, a guest the number the host gave them.
        #[serde(default)]
        who: u64,
        #[serde(default)]
        name: String,
        taste: Box<Taste>,
    },
    /// The host to its guests: the one of `who` is gone, as they left.
    TasteGone { who: u64 },
    /// The song quiz, in both ways. Its messages carry their own type, which a version before
    /// them does not know, so it skips them.
    #[serde(untagged)]
    Quiz(QuizMsg),
}

/// Where the short play of a round begins in its song.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Cue {
    Ms(u64),
    /// A part of the length, for a song whose length is not known.
    Fraction(f32),
}

/// One of the four names of a round.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Choice {
    pub title: String,
    pub artists: String,
}

/// How a player of a song quiz stands.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Score {
    /// The host is 0, a guest the number the host gave them.
    pub id: u64,
    pub name: String,
    pub total: u32,
    /// What this round brought, once its answer is out. Nothing before.
    pub points: u32,
    /// They answered this round, or their time ran out.
    pub answered: bool,
    /// They left the game, or the Jam.
    pub out: bool,
}

/// The song quiz of a Jam. The host sends the first seven to the guests who can play, a guest
/// the last two to the host. Every one names its game, and nothing tells the right one of the
/// four before [`QuizMsg::QuizReveal`]: the song of a round goes with no name.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuizMsg {
    QuizStart {
        game: u64,
        rounds: u32,
        /// Where the songs come from, as the host's page names it.
        source: String,
        /// Who this guest is in the scores.
        you: u64,
        scores: Vec<Score>,
        /// What the rounds ask. A host before the other questions asks the names of the songs,
        /// and one after them asks the rest only of guests who said they know them.
        #[serde(default)]
        mode: Mode,
    },
    /// Fetch the song of round `n` ahead of it.
    QuizPrepare { game: u64, n: u32, song: Track },
    QuizRound {
        game: u64,
        n: u32,
        song: Track,
        start: Cue,
        for_ms: u64,
        choices: Vec<Choice>,
        /// When everyone starts the song, by the clock of the host in milliseconds since 1970.
        /// A guest hears it by its own.
        at: u64,
        /// What the round shows beside the clock: the song where its name is no secret, a line
        /// of its lyrics. Never the answer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clue: Option<Clue>,
    },
    /// Who has answered so far. The points of this round are not in it.
    QuizAnswered { game: u64, n: u32, scores: Vec<Score> },
    /// The right one of the four, the song, and the scores with the points of the round.
    QuizReveal { game: u64, n: u32, answer: u8, scores: Vec<Score>, song: Track },
    QuizEnd { game: u64, scores: Vec<Score> },
    /// The host stopped the game, or left it.
    QuizStop { game: u64 },
    /// An answer: one of the four, or none when the time ran out, `ms` after the song sounded on
    /// the guest, or after the round began where it could not play.
    QuizGuess { game: u64, n: u32, choice: Option<u8>, ms: u64 },
    /// The guest left the page of the game.
    QuizLeave { game: u64 },
}

impl QuizMsg {
    /// Whether the host says it, rather than a guest.
    pub fn from_host(&self) -> bool {
        !matches!(self, Self::QuizGuess { .. } | Self::QuizLeave { .. })
    }

    /// What may come from the other side: songs that can be shared, names and words cut short,
    /// no more players than a Jam has, and four choices. Nothing when it cannot be used.
    fn cleaned(self) -> Option<Self> {
        let scores = |s: Vec<Score>| -> Vec<Score> {
            s.into_iter().take(MAX_GUESTS + 1).map(|s| Score { name: clean_name(&s.name), ..s }).collect()
        };
        let choice = |c: Choice| Choice { title: short(&c.title, 300), artists: short(&c.artists, 300) };
        let clue = |c: Clue| Clue { title: short(&c.title, 300), artists: short(&c.artists, 300), line: short(&c.line, 300), sung: c.sung };
        Some(match self {
            Self::QuizStart { game, rounds, source, you, scores: s, mode } => {
                Self::QuizStart { game, rounds: rounds.clamp(1, 50), source: short(&source, 200), you, scores: scores(s), mode }
            }
            Self::QuizPrepare { game, n, song } => Self::QuizPrepare { game, n, song: clean(song)? },
            Self::QuizRound { game, n, song, start, for_ms, choices, at, clue: c } => {
                if choices.len() != 4 {
                    return None;
                }
                let start = match start {
                    Cue::Fraction(f) if f.is_finite() => Cue::Fraction(f.clamp(0., 1.)),
                    Cue::Fraction(_) => Cue::Fraction(0.5),
                    ms => ms,
                };
                let choices = choices.into_iter().map(choice).collect();
                Self::QuizRound { game, n, song: clean(song)?, start, for_ms: for_ms.clamp(1_000, 30_000), choices, at, clue: c.map(clue) }
            }
            Self::QuizAnswered { game, n, scores: s } => Self::QuizAnswered { game, n, scores: scores(s) },
            Self::QuizReveal { game, n, answer, scores: s, song } if answer < 4 => Self::QuizReveal { game, n, answer, scores: scores(s), song: clean(song)? },
            Self::QuizReveal { .. } => return None,
            Self::QuizEnd { game, scores: s } => Self::QuizEnd { game, scores: scores(s) },
            Self::QuizGuess { choice: Some(c), .. } if c >= 4 => return None,
            m @ (Self::QuizStop { .. } | Self::QuizGuess { .. } | Self::QuizLeave { .. }) => m,
        })
    }
}

/// A song quiz message as it comes from the host (`from_host`) or a guest: the messages of the
/// other side only, cleaned. The host's clock in a round becomes this one: `offset_ms` is the
/// host's minus this one.
fn quiz_in(msg: QuizMsg, from_host: bool, offset_ms: f64) -> Option<QuizMsg> {
    if msg.from_host() != from_host {
        return None;
    }
    match msg.cleaned()? {
        QuizMsg::QuizRound { game, n, song, start, for_ms, choices, at, clue } => {
            let at = (at as f64 - offset_ms).max(0.) as u64;
            Some(QuizMsg::QuizRound { game, n, song, start, for_ms, choices, at, clue })
        }
        m => Some(m),
    }
}

/// A song quiz message as it crosses the Jam: one line out, read back on the other side as
/// [`quiz_in`] reads it.
#[cfg(test)]
pub(crate) fn quiz_through(msg: &QuizMsg, from_host: bool, offset_ms: f64) -> Option<QuizMsg> {
    match serde_json::from_str::<Msg>(&line(&Msg::Quiz(msg.clone()))).ok()? {
        Msg::Quiz(m) => quiz_in(m, from_host, offset_ms),
        _ => None,
    }
}

/// What the host lets a guest do.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(default)]
pub struct May {
    /// Add songs to the queue of the host.
    pub queue: bool,
    /// Play songs, skip, pause and seek, for everyone.
    pub control: bool,
}

impl Default for May {
    fn default() -> Self {
        Self { queue: true, control: false }
    }
}

/// What a guest does to the music, for everyone.
#[derive(Clone, Debug)]
pub enum Steer {
    /// The first of `tracks` now, then the rest, out of the list `uri` named `label`. A song alone
    /// has no list.
    Play { label: String, uri: String, tracks: Vec<Track> },
    Skip(i8),
    Pause(bool),
    Seek(u64),
}

impl Steer {
    /// The line a guest sends: only songs everyone can play, and no longer than a line may be.
    fn line(self) -> Option<Arc<str>> {
        let (label, uri, tracks) = match self {
            Steer::Play { label, uri, tracks } => (label, uri, tracks),
            Steer::Skip(0) => return None,
            Steer::Skip(step) => return Some(line(&Msg::Skip { step: step.signum() })),
            Steer::Pause(paused) => return Some(line(&Msg::SetPaused { paused })),
            Steer::Seek(position_ms) => return Some(line(&Msg::Seek { position_ms })),
        };
        let mut tracks = playable(tracks)?;
        let (label, uri) = (short(&label, 200), clean_uri(&uri));
        loop {
            let l = line(&Msg::Play { label: label.clone(), uri: uri.clone(), tracks: tracks.clone() });
            if l.len() <= MAX_LINE {
                return Some(l);
            }
            if tracks.len() == 1 {
                return None;
            }
            tracks.truncate(tracks.len() / 2);
        }
    }
}

/// The songs that can be played of those asked for, when the first one can.
fn playable(tracks: Vec<Track>) -> Option<Vec<Track>> {
    let mut asked = tracks.into_iter().take(MAX_PLAY);
    let first = clean(asked.next()?)?;
    Some(std::iter::once(first).chain(asked.filter_map(clean)).collect())
}

/// What a guest asks the host for, as far as the host lets them.
#[derive(Debug)]
enum Wish {
    Queue(Track, bool),
    Steer(Steer),
}

fn wish(msg: Msg, may: May) -> Option<Wish> {
    match msg {
        Msg::QueueAdd { track, next } if may.queue => Some(Wish::Queue(clean(track)?, next)),
        Msg::Play { label, uri, tracks } if may.control => {
            Some(Wish::Steer(Steer::Play { label: short(&label, 200), uri: clean_uri(&uri), tracks: playable(tracks)? }))
        }
        Msg::Skip { step } if may.control && step != 0 => Some(Wish::Steer(Steer::Skip(step.signum()))),
        Msg::SetPaused { paused } if may.control => Some(Wish::Steer(Steer::Pause(paused))),
        Msg::Seek { position_ms } if may.control => Some(Wish::Steer(Steer::Seek(position_ms))),
        _ => None,
    }
}

/// Someone in the Jam. Only the host knows their number, what they may do and whether their
/// Fourify can play a song quiz.
#[derive(Clone, Debug)]
pub struct Member {
    pub no: u64,
    pub name: String,
    pub may: May,
    pub quiz: bool,
    /// The other questions of the quiz too.
    pub modes: bool,
}

/// What plays at the host.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
struct Now {
    /// Only what others can play too.
    track: Option<Track>,
    /// Something plays that cannot be shared: a file of the host's computer.
    elsewhere: bool,
    position_ms: u64,
    /// The clock of the host when `position_ms` was read, in milliseconds since 1970.
    sent_at_ms: u64,
    playing: bool,
    paused: bool,
    loading: bool,
    generation: u64,
}

impl Now {
    fn of(s: &PlayerState, wall_ms: u64) -> Self {
        let track = s.now_playing.clone().filter(|t| shareable(&t.uri)).and_then(clean);
        Self {
            elsewhere: track.is_none() && s.now_playing.is_some(),
            track,
            position_ms: s.position_ms,
            sent_at_ms: wall_ms,
            playing: s.playing,
            paused: s.paused,
            loading: s.audio_loading,
            generation: s.playback_generation,
        }
    }
    fn uri(&self) -> Option<&str> {
        self.track.as_ref().map(|t| t.uri.as_str())
    }
    fn advancing(&self) -> bool {
        self.playing && !self.paused && !self.loading && self.track.is_some()
    }
}

/// Whether the guests have to hear about it now rather than within a second.
fn differs(before: &Now, now: &Now, elapsed_ms: u64) -> bool {
    let expected = if before.advancing() { before.position_ms + elapsed_ms } else { before.position_ms };
    before.uri() != now.uri()
        || before.elsewhere != now.elsewhere
        || before.playing != now.playing
        || before.paused != now.paused
        || before.loading != now.loading
        || before.generation != now.generation
        || expected.abs_diff(now.position_ms) > JUMP_MS
}

fn line(msg: &Msg) -> Arc<str> {
    let mut s = serde_json::to_string(msg).unwrap_or_default();
    s.push('\n');
    s.into()
}

fn wall_us() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

fn wall_ms() -> u64 {
    wall_us() / 1000
}

// ---------------------------------------------------------------- what may cross

/// Songs everyone can play: of Spotify, or of YouTube Music.
pub fn shareable(uri: &str) -> bool {
    let id = |id: &str| !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ["spotify:track:", "spotify:episode:", "ytm:"].iter().any(|head| uri.strip_prefix(head).is_some_and(id))
}

fn short(s: &str, most: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(most).collect()
}

/// A link inside the app, or nothing.
fn clean_uri(uri: &str) -> String {
    let fine = uri.len() <= 120 && uri.contains(':') && uri.bytes().all(|b| b.is_ascii_alphanumeric() || b":_-.".contains(&b));
    if fine { uri.into() } else { String::new() }
}

/// Covers come from Spotify and YouTube only, so that a song cannot make the app load an address
/// of someone else.
fn art_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.contains(['@', ':']) {
        return false;
    }
    ["scdn.co", "spotifycdn.com", "googleusercontent.com", "ytimg.com", "ggpht.com"]
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|sub| sub.ends_with('.')))
}

/// What a song from the other side may carry.
fn clean(mut t: Track) -> Option<Track> {
    if !shareable(&t.uri) {
        return None;
    }
    t.title = short(&t.title, 300);
    t.artist_names = short(&t.artist_names, 300);
    t.artists.truncate(20);
    for a in &mut t.artists {
        a.name = short(&a.name, 200);
        a.uri = clean_uri(&a.uri);
    }
    if let Some(album) = &mut t.album {
        album.name = short(&album.name, 300);
        album.uri = clean_uri(&album.uri);
    }
    t.art = ImageSet { sources: t.art.sources.into_iter().filter(|s| s.url.len() <= 500 && art_host(&s.url)).take(8).collect() };
    t.added_at.clear();
    t.playcount = None;
    t.narration = None;
    t.playable = true;
    Some(t)
}

pub fn clean_name(s: &str) -> String {
    let name = short(s, NAME_LEN);
    let name = name.trim();
    if name.is_empty() { "Fourify".into() } else { name.into() }
}

// ---------------------------------------------------------------- the two clocks

/// How the host's clock stands to this one, from the replies to pings: the reply that came back
/// fastest says it best.
#[derive(Default)]
struct Clock {
    /// Round trip and offset in milliseconds, the last few.
    window: VecDeque<(f64, f64)>,
}

impl Clock {
    fn add(&mut self, rtt_ms: f64, offset_ms: f64) {
        self.window.push_back((rtt_ms, offset_ms));
        if self.window.len() > 8 {
            self.window.pop_front();
        }
    }
    fn reset(&mut self) {
        self.window.clear()
    }
    /// Enough replies to place the host's position.
    fn ready(&self) -> bool {
        self.window.len() >= 3
    }
    /// The host's clock minus this one.
    fn offset(&self) -> f64 {
        self.window.iter().min_by(|a, b| a.0.total_cmp(&b.0)).map_or(0., |s| s.1)
    }
}

/// The offset of a ping sent at `t0`, answered at `t1` by the other clock and back at `t3`.
fn offset_ms(t0_us: u64, t1_us: u64, t3_us: u64) -> f64 {
    (t1_us as f64 - (t0_us as f64 + t3_us as f64) / 2.) / 1000.
}

/// What the host plays, as it stands here.
#[derive(Clone, Debug)]
pub struct Shared {
    pub track: Option<Track>,
    pub elsewhere: bool,
    /// Where the host is at `at`.
    pub position_ms: u64,
    pub at: Instant,
    pub paused: bool,
    pub loading: bool,
    /// The song moves on at the host.
    pub advancing: bool,
}

impl Shared {
    fn of(now: Now, offset_ms: f64, wall_ms: f64, at: Instant) -> Self {
        let advancing = now.advancing();
        let mut position_ms = now.position_ms;
        if advancing {
            position_ms += (wall_ms + offset_ms - now.sent_at_ms as f64).clamp(0., 60_000.) as u64;
        }
        Self { elsewhere: now.elsewhere, track: now.track, position_ms, at, paused: now.paused, loading: now.loading, advancing }
    }
    /// Where the host is at `now`.
    pub fn position(&self, now: Instant) -> u64 {
        let mut p = self.position_ms;
        if self.advancing {
            p += now.saturating_duration_since(self.at).as_millis() as u64;
        }
        match self.track.as_ref().map(|t| t.duration_ms) {
            Some(d) if d > 0 => p.min(d),
            _ => p,
        }
    }
}

// ---------------------------------------------------------------- following the host

/// The player of a guest, as far as following goes.
#[derive(Clone, Debug, Default)]
pub struct Local {
    pub uri: Option<String>,
    /// What it plays from. A song the Jam started is its own context, so another song in it is one
    /// the player went on to by itself, and one the listener chose comes with another context.
    pub context: String,
    pub playing: bool,
    pub paused: bool,
    pub loading: bool,
    pub position_ms: u64,
    pub error_serial: u64,
}

impl Local {
    pub fn of(s: &PlayerState) -> Self {
        Self {
            uri: s.now_playing.as_ref().map(|t| t.uri.clone()),
            context: s.context_uri.clone(),
            playing: s.is_playing(),
            paused: s.paused,
            loading: s.audio_loading,
            position_ms: s.position_ms,
            error_serial: s.error_serial,
        }
    }
    fn stopped(&self) -> bool {
        !self.playing && !self.paused && !self.loading
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Load { track: Track, position_ms: u64, paused: bool },
    Seek(u64),
    Pause(bool),
}

impl PartialEq for Action {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Load { track: a, position_ms: p, paused: x }, Self::Load { track: b, position_ms: q, paused: y }) => a.uri == b.uri && p == q && x == y,
            (Self::Seek(a), Self::Seek(b)) => a == b,
            (Self::Pause(a), Self::Pause(b)) => a == b,
            _ => false,
        }
    }
}

/// Why a guest does not hear what the host plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// Nothing has come from the host yet.
    Waiting,
    Silent,
    /// A file of the host's computer.
    Elsewhere,
    Failed,
    /// The listener went their own way.
    Alone,
}

struct Asked {
    uri: String,
    at: Instant,
    errors: u64,
    /// The player had it.
    seen: bool,
}

/// Keeps the player of a guest at the song and the place of the host. The guest may still pause
/// here; playing something else stops the following until they ask for it again.
#[derive(Default)]
pub struct Follower {
    asked: Option<Asked>,
    failed: Option<String>,
    /// Whether the host was paused the last time this went by it.
    paused: Option<bool>,
    last_fix: Option<Instant>,
    /// A seek was made and the next look learns from where it landed.
    after_seek: bool,
    /// The song was started paused, as the host stood still. It plays once the host does.
    held: bool,
    /// How far ahead seeks go, learnt from where they land.
    lead_ms: i64,
    pub alone: bool,
}

impl Follower {
    /// Follows the host again after the listener went their own way.
    pub fn rejoin(&mut self) {
        *self = Self { lead_ms: self.lead_ms, ..Self::default() }
    }

    /// The listener seeked here as they asked the host to: the place of the host is not looked at
    /// until it has heard.
    pub fn hold(&mut self, now: Instant) {
        self.last_fix = Some(now);
        self.after_seek = false;
    }

    pub fn note(&self, host: Option<&Shared>) -> Option<Note> {
        let Some(host) = host else { return Some(Note::Waiting) };
        let Some(track) = &host.track else {
            return Some(if host.elsewhere { Note::Elsewhere } else { Note::Silent });
        };
        if self.alone {
            Some(Note::Alone)
        } else if self.failed.as_deref() == Some(track.uri.as_str()) {
            Some(Note::Failed)
        } else {
            None
        }
    }

    pub fn step(&mut self, host: &Shared, local: &Local, now: Instant) -> Option<Action> {
        let track = host.track.as_ref()?;
        if self.alone || !shareable(&track.uri) || self.failed.as_deref() == Some(track.uri.as_str()) {
            return None;
        }
        let target = host.position(now);
        let here = local.uri.as_deref() == Some(track.uri.as_str());
        let remaining = if track.duration_ms > 0 { track.duration_ms.saturating_sub(target) } else { u64::MAX };
        let Some(a) = self.asked.as_mut().filter(|a| a.uri == track.uri) else {
            return self.load(track, host, local, target, now);
        };
        if here {
            a.seen = true;
        } else if local.error_serial != a.errors {
            self.failed = Some(track.uri.clone());
            return None;
        } else if !a.seen {
            if now.saturating_duration_since(a.at) > LOAD_WAIT {
                self.failed = Some(track.uri.clone());
            }
            return None;
        } else if remaining < EDGE_MS {
            // It ended here a moment before it ends there.
            return None;
        } else if target < EDGE_MS || local.uri.is_none() || local.context == a.uri {
            // The host plays it again, or the player here went on to another song by itself.
            return self.load(track, host, local, target, now);
        } else {
            self.alone = true;
            return None;
        }
        // The same song here and there.
        if local.playing {
            self.held = false;
        }
        let turned = self.paused.replace(host.paused).is_some_and(|was| was != host.paused);
        if turned && local.paused != host.paused {
            self.held = false;
            self.last_fix = Some(now);
            return Some(Action::Pause(host.paused));
        }
        if self.held && host.advancing && local.paused {
            // The host stood still without a pause, and now plays.
            self.held = false;
            self.last_fix = Some(now);
            return Some(Action::Pause(false));
        }
        if self.last_fix.is_some_and(|t| now.saturating_duration_since(t) < COOLDOWN) {
            return None;
        }
        if host.advancing && local.stopped() && remaining > EDGE_MS {
            // It ended here, and the host started it again.
            return self.load(track, host, local, target, now);
        }
        if !host.advancing || !local.playing || local.loading {
            self.after_seek = false;
            return None;
        }
        let drift = local.position_ms as i64 - target as i64;
        if std::mem::take(&mut self.after_seek) && drift.abs() < 2 * MAX_LEAD_MS {
            self.lead_ms = (self.lead_ms - drift).clamp(0, MAX_LEAD_MS);
        }
        if drift.unsigned_abs() > DRIFT_MS {
            self.last_fix = Some(now);
            self.after_seek = true;
            let to = (target as i64 + self.lead_ms).max(0) as u64;
            return Some(Action::Seek(match track.duration_ms {
                0 => to,
                d => to.min(d.saturating_sub(1)),
            }));
        }
        None
    }

    fn load(&mut self, track: &Track, host: &Shared, local: &Local, target: u64, now: Instant) -> Option<Action> {
        self.asked = Some(Asked { uri: track.uri.clone(), at: now, errors: local.error_serial, seen: false });
        self.paused = Some(host.paused);
        self.last_fix = Some(now);
        self.after_seek = false;
        // Waits where the host stands still, and starts with it while its song loads.
        let paused = !(host.advancing || host.loading);
        self.held = paused;
        Some(Action::Load { track: track.clone(), position_ms: target, paused })
    }
}

// ---------------------------------------------------------------- the handle

#[derive(Debug)]
pub enum Event {
    /// Others can join with this code.
    Hosting { code: String },
    /// In the Jam of this host.
    Joined { host: String },
    /// The guests.
    Members(Vec<Member>),
    Arrived(String),
    Left(String),
    Host(Shared),
    /// A guest asks for a song.
    Asked { name: String, track: Track, next: bool },
    /// A guest who may do so changes the music.
    Steer { name: String, steer: Steer },
    /// What the host lets this guest do now.
    Allowed(May),
    /// The song quiz: from guest `from` to the host, or from the host (0) to a guest, cleaned
    /// and with the times of a guest's clock.
    Quiz { from: u64, msg: QuizMsg },
    /// What `who` heard, to compare, cleaned; nothing once they left.
    Taste { who: u64, name: String, taste: Option<Arc<Taste>> },
    Ended(End),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// No connection to the relays, so no one could reach this Jam.
    Offline,
    /// The host could not be reached with that code.
    Unreachable,
    Full,
    HostEnded,
    Lost,
}

enum Cmd {
    Ask(Track, bool),
    Steer(Steer),
    /// The host lets a guest do this.
    Allow(u64, May),
    /// The song quiz: from the host to one guest or to all who can play, from a guest to the host.
    Quiz(Option<u64>, QuizMsg),
    /// What was heard here, for the others to compare.
    Taste(Box<Taste>),
    Stop,
}

/// Sends to the window, and wakes it.
#[derive(Clone)]
struct Out {
    tx: std_mpsc::Sender<Event>,
    waker: Option<Waker>,
}

impl Out {
    fn send(&self, e: Event) {
        if self.tx.send(e).is_ok() {
            if let Some(w) = &self.waker {
                w.wake()
            }
        }
    }
}

/// A Jam this app takes part in. Dropping it ends it, or leaves it.
pub struct Jam {
    host_role: bool,
    /// The invite code, once others can join.
    pub code: Option<String>,
    /// The name of the host, once in.
    pub host: Option<String>,
    pub members: Vec<Member>,
    /// What the host lets this guest do.
    pub may: May,
    /// What the host plays, as last heard.
    pub shared: Option<Shared>,
    pub follower: Follower,
    /// What the others shared of what they heard, to compare: who, their name, and theirs.
    pub tastes: Vec<(u64, String, Arc<Taste>)>,
    /// This one shared its own.
    pub shared_taste: bool,
    cmds: mpsc::UnboundedSender<Cmd>,
    events: std_mpsc::Receiver<Event>,
}

impl Jam {
    fn new(host_role: bool, waker: Option<Waker>) -> (Self, mpsc::UnboundedReceiver<Cmd>, Out) {
        let (cmds, cmd_rx) = mpsc::unbounded_channel();
        let (tx, events) = std_mpsc::channel();
        let jam = Self {
            host_role,
            code: None,
            host: None,
            members: Vec::new(),
            may: May::default(),
            shared: None,
            follower: Follower::default(),
            tastes: Vec::new(),
            shared_taste: false,
            cmds,
            events,
        };
        (jam, cmd_rx, Out { tx, waker })
    }

    /// Starts a Jam that shares what `player` plays.
    pub fn start(player: Player, name: &str, waker: Option<Waker>) -> Self {
        Self::start_with(move || player.snapshot(), name, waker)
    }

    fn start_with(playing: impl Fn() -> Arc<PlayerState> + Send + 'static, name: &str, waker: Option<Waker>) -> Self {
        let (jam, cmds, out) = Self::new(true, waker);
        tokio::spawn(host(playing, clean_name(name), cmds, out));
        jam
    }

    /// Joins the Jam of an invite code. Nothing when it is not one.
    pub fn join(invite: &str, name: &str, waker: Option<Waker>) -> Option<Self> {
        let id = parse_invite(invite)?;
        let (jam, cmds, out) = Self::new(false, waker);
        tokio::spawn(guest(id, clean_name(name), cmds, out));
        Some(jam)
    }

    pub fn is_host(&self) -> bool {
        self.host_role
    }

    pub fn next(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Asks the host to queue a song.
    pub fn ask(&self, track: Track, next: bool) {
        let _ = self.cmds.send(Cmd::Ask(track, next));
    }

    /// Asks the host to change the music for everyone.
    pub fn steer(&self, steer: Steer) {
        let _ = self.cmds.send(Cmd::Steer(steer));
    }

    /// The host lets guest `no` do this from now on.
    pub fn allow(&mut self, no: u64, may: May) {
        if let Some(m) = self.members.iter_mut().find(|m| m.no == no) {
            m.may = may
        }
        let _ = self.cmds.send(Cmd::Allow(no, may));
    }

    /// Says this of the song quiz: the host to guest `to`, or to every guest who can play; a guest
    /// to the host.
    pub fn quiz(&self, to: Option<u64>, msg: QuizMsg) {
        if msg.from_host() == self.host_role {
            let _ = self.cmds.send(Cmd::Quiz(to, msg));
        }
    }

    /// Shares what was heard here with the others, to compare: the host with every guest, a
    /// guest through the host. It is cut to fit on a line.
    pub fn share_taste(&mut self, taste: Taste) {
        self.shared_taste = true;
        let _ = self.cmds.send(Cmd::Taste(Box::new(crate::compare::fit(taste, TASTE_LINE))));
    }

    /// Takes in what someone shared, or that they left with theirs.
    pub fn take_taste(&mut self, who: u64, name: String, taste: Option<Arc<Taste>>) {
        self.tastes.retain(|(w, ..)| *w != who);
        if let Some(t) = taste {
            self.tastes.push((who, name, t))
        }
    }
}

/// The longest that what someone heard may be on a line, with room for who it is of.
const TASTE_LINE: usize = MAX_LINE - 1024;

/// What someone heard, as it comes from the other side: cleaned, and no longer than a line.
fn taste_in(taste: Taste) -> Option<Taste> {
    taste.cleaned().filter(|t| serde_json::to_vec(t).is_ok_and(|b| b.len() <= TASTE_LINE))
}

impl Drop for Jam {
    fn drop(&mut self) {
        let _ = self.cmds.send(Cmd::Stop);
    }
}

// ---------------------------------------------------------------- the wire

/// Reads one message per line until the stream ends, a line is too long, or no one listens.
async fn read_msgs(recv: RecvStream, tx: mpsc::UnboundedSender<Msg>) {
    let mut r = BufReader::new(recv);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut r).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) if buf.last() != Some(&b'\n') => break,
            // A message of a later version is skipped.
            Ok(_) => {
                if let Ok(m) = serde_json::from_slice::<Msg>(&buf) {
                    if tx.send(m).is_err() {
                        break;
                    }
                }
            }
        }
    }
}

/// Writes what is said to this one first, then what is said to all.
async fn write_lines(mut send: SendStream, mut direct: mpsc::UnboundedReceiver<Arc<str>>, mut all: Option<broadcast::Receiver<Arc<str>>>) {
    loop {
        let l = tokio::select! {
            biased;
            d = direct.recv() => match d {
                Some(l) => l,
                None => break,
            },
            b = async { all.as_mut().expect("checked").recv().await }, if all.is_some() => match b {
                Ok(l) => l,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
        };
        if send.write_all(l.as_bytes()).await.is_err() {
            break;
        }
    }
    let _ = send.finish();
}

fn selected_path(conn: &Connection) -> Option<String> {
    conn.paths().iter().find(|p| p.is_selected()).map(|p| p.remote_addr().to_string())
}

// ---------------------------------------------------------------- the host

struct Guest {
    no: u64,
    name: String,
    conn: Connection,
    may: May,
    /// Their Fourify can play a song quiz, and its other questions.
    quiz: bool,
    modes: bool,
    /// What is said to this guest alone.
    direct: mpsc::UnboundedSender<Arc<str>>,
}

struct Room {
    name: String,
    guests: Mutex<Vec<Guest>>,
    next_no: Mutex<u64>,
    all: broadcast::Sender<Arc<str>>,
    /// The last `Now`, for those who come in.
    last: Mutex<Option<Arc<str>>>,
    /// What each shared of what they heard, as the line that tells it, for those who come in.
    tastes: Mutex<Vec<(u64, Arc<str>)>>,
}

impl Room {
    fn names(&self) -> Vec<String> {
        self.guests.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|g| g.name.clone()).collect()
    }
    fn members(&self) -> Vec<Member> {
        let guests = self.guests.lock().unwrap_or_else(|e| e.into_inner());
        guests.iter().map(|g| Member { no: g.no, name: g.name.clone(), may: g.may, quiz: g.quiz, modes: g.modes }).collect()
    }
    /// Says this of the song quiz to guest `to`, or to every guest who can play. The others would
    /// skip it.
    fn quiz(&self, to: Option<u64>, msg: QuizMsg) {
        let l = line(&Msg::Quiz(msg));
        // A line that long would end the connection.
        if l.len() > MAX_LINE {
            return;
        }
        for g in self.guests.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if g.quiz && to.is_none_or(|no| no == g.no) {
                let _ = g.direct.send(l.clone());
            }
        }
    }
    /// What guest `no` may do. Nothing once they are gone.
    fn may(&self, no: u64) -> May {
        let guests = self.guests.lock().unwrap_or_else(|e| e.into_inner());
        guests.iter().find(|g| g.no == no).map_or(May { queue: false, control: false }, |g| g.may)
    }
    /// Lets guest `no` do this, and tells them.
    fn allow(&self, no: u64, may: May) {
        let mut guests = self.guests.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(g) = guests.iter_mut().find(|g| g.no == no) {
            g.may = may;
            let _ = g.direct.send(line(&Msg::Allowed(may)));
        }
    }
    /// A place in the room, unless it is full.
    fn enter(&self, name: &str, (quiz, modes): (bool, bool), conn: &Connection, direct: &mpsc::UnboundedSender<Arc<str>>) -> Option<u64> {
        let mut guests = self.guests.lock().unwrap_or_else(|e| e.into_inner());
        if guests.len() >= MAX_GUESTS {
            return None;
        }
        let mut next = self.next_no.lock().unwrap_or_else(|e| e.into_inner());
        *next += 1;
        guests.push(Guest { no: *next, name: name.into(), conn: conn.clone(), may: May::default(), quiz, modes: quiz && modes, direct: direct.clone() });
        Some(*next)
    }
    fn leave(&self, no: u64) {
        self.guests.lock().unwrap_or_else(|e| e.into_inner()).retain(|g| g.no != no)
    }
    fn tell_members(&self) {
        let _ = self.all.send(line(&Msg::Members { names: self.names() }));
    }
    fn share(&self, now: &Now) {
        let l = line(&Msg::Now(now.clone()));
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(l.clone());
        let _ = self.all.send(l);
    }
    fn close_all(&self) {
        for g in self.guests.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            g.conn.close(VarInt::from_u32(ENDED), b"ended");
        }
    }
    /// Keeps what `who` heard, named `name`, and tells every other guest. Whether it fit on a line.
    fn share_taste(&self, who: u64, name: &str, taste: Box<Taste>) -> bool {
        let l = line(&Msg::Taste { who, name: name.into(), taste });
        if l.len() > MAX_LINE {
            return false;
        }
        {
            let mut tastes = self.tastes.lock().unwrap_or_else(|e| e.into_inner());
            tastes.retain(|(w, _)| *w != who);
            tastes.push((who, l.clone()));
        }
        for g in self.guests.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|g| g.no != who) {
            let _ = g.direct.send(l.clone());
        }
        true
    }
    /// What `who` shared goes with them. Whether they had.
    fn forget_taste(&self, who: u64) -> bool {
        let mut tastes = self.tastes.lock().unwrap_or_else(|e| e.into_inner());
        let had = tastes.len();
        tastes.retain(|(w, _)| *w != who);
        let gone = tastes.len() < had;
        drop(tastes);
        if gone {
            let _ = self.all.send(line(&Msg::TasteGone { who }));
        }
        gone
    }
    /// What the others shared, for a guest who comes in.
    fn tastes_for(&self, who: u64) -> Vec<Arc<str>> {
        self.tastes.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|(w, _)| *w != who).map(|(_, l)| l.clone()).collect()
    }
}

async fn host(playing: impl Fn() -> Arc<PlayerState>, name: String, mut cmds: mpsc::UnboundedReceiver<Cmd>, out: Out) {
    let Ok(ep) = Endpoint::builder(presets::N0).alpns(vec![ALPN.to_vec()]).bind().await else {
        return out.send(Event::Ended(End::Offline));
    };
    // The code is found through the relay, so it is no use before there is one.
    let online = tokio::select! {
        r = tokio::time::timeout(Duration::from_secs(15), ep.online()) => r.is_ok(),
        _ = stopped(&mut cmds) => {
            ep.close().await;
            return;
        }
    };
    if !online {
        let _ = tokio::time::timeout(Duration::from_secs(3), ep.close()).await;
        return out.send(Event::Ended(End::Offline));
    }
    out.send(Event::Hosting { code: code(ep.id()) });
    let room = Arc::new(Room {
        name,
        guests: Mutex::new(Vec::new()),
        next_no: Mutex::new(0),
        all: broadcast::channel(64).0,
        last: Mutex::new(None),
        tastes: Mutex::new(Vec::new()),
    });
    // Connections still saying who they are.
    let greeting = Arc::new(Semaphore::new(16));
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last: Option<(Now, Instant)> = None;
    let lost = loop {
        tokio::select! {
            inc = ep.accept() => {
                let Some(inc) = inc else { break true };
                match greeting.clone().try_acquire_owned() {
                    Ok(permit) => {
                        tokio::spawn(serve(inc, room.clone(), out.clone(), permit));
                    }
                    Err(_) => inc.refuse(),
                }
            }
            _ = tick.tick() => {
                let now = Now::of(&playing(), wall_ms());
                let due = last.as_ref().is_none_or(|(before, at)| {
                    at.elapsed() >= SYNC_EVERY || differs(before, &now, at.elapsed().as_millis() as u64)
                });
                if due {
                    room.share(&now);
                    last = Some((now, Instant::now()));
                }
            }
            cmd = cmds.recv() => match cmd {
                Some(Cmd::Allow(no, may)) => {
                    room.allow(no, may);
                    out.send(Event::Members(room.members()));
                }
                Some(Cmd::Quiz(to, msg)) => room.quiz(to, msg),
                Some(Cmd::Taste(taste)) => {
                    room.share_taste(0, &room.name, taste);
                }
                Some(Cmd::Ask(..) | Cmd::Steer(_)) => {}
                Some(Cmd::Stop) | None => break false,
            },
        }
    };
    room.close_all();
    let _ = tokio::time::timeout(Duration::from_secs(3), ep.close()).await;
    if lost {
        out.send(Event::Ended(End::Lost))
    }
}

/// Waits for the window to end the Jam.
async fn stopped(cmds: &mut mpsc::UnboundedReceiver<Cmd>) {
    while let Some(Cmd::Ask(..) | Cmd::Steer(_) | Cmd::Allow(..) | Cmd::Quiz(..) | Cmd::Taste(_)) = cmds.recv().await {}
}

async fn serve(inc: Incoming, room: Arc<Room>, out: Out, greeting: OwnedSemaphorePermit) {
    let Ok(Ok(conn)) = tokio::time::timeout(Duration::from_secs(20), inc).await else { return };
    let Ok(Ok((send, recv))) = tokio::time::timeout(Duration::from_secs(10), conn.accept_bi()).await else {
        return conn.close(VarInt::from_u32(BYE), b"");
    };
    let (tx, mut msgs) = mpsc::unbounded_channel();
    let reader = tokio::spawn(read_msgs(recv, tx));
    let (name, quiz) = match tokio::time::timeout(Duration::from_secs(10), msgs.recv()).await {
        Ok(Some(Msg::Hello { name, quiz, modes })) => (clean_name(&name), (quiz, modes)),
        _ => {
            reader.abort();
            return conn.close(VarInt::from_u32(BYE), b"");
        }
    };
    drop(greeting);
    let (direct, rx) = mpsc::unbounded_channel();
    let Some(no) = room.enter(&name, quiz, &conn, &direct) else {
        reader.abort();
        return conn.close(VarInt::from_u32(FULL), b"full");
    };
    let all = room.all.subscribe();
    let _ = direct.send(line(&Msg::Welcome { host: room.name.clone() }));
    let _ = direct.send(line(&Msg::Allowed(room.may(no))));
    let last = room.last.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(l) = last {
        let _ = direct.send(l);
    }
    for l in room.tastes_for(no) {
        let _ = direct.send(l);
    }
    let writer = tokio::spawn(write_lines(send, rx, Some(all)));
    room.tell_members();
    out.send(Event::Arrived(name.clone()));
    out.send(Event::Members(room.members()));
    // When each last asked for a song, changed one, paused or seeked, said something of the song
    // quiz, and shared what they heard.
    let (mut asked, mut played, mut turned, mut guessed): (Option<Instant>, Option<Instant>, Option<Instant>, Option<Instant>) = (None, None, None, None);
    let mut tasted: Option<Instant> = None;
    let soon = |last: &mut Option<Instant>, every: Duration| {
        let soon = last.is_some_and(|t| t.elapsed() < every);
        if !soon {
            *last = Some(Instant::now())
        }
        soon
    };
    while let Some(msg) = msgs.recv().await {
        if let Msg::Ping { id, t0_us } = msg {
            let _ = direct.send(line(&Msg::Pong { id, t0_us, t1_us: wall_us() }));
            continue;
        }
        if let Msg::Quiz(msg) = msg {
            // A guess a round at most, so a few a second are plenty. That they left always gets
            // through.
            if let Some(msg) = quiz_in(msg, false, 0.).filter(|m| matches!(m, QuizMsg::QuizLeave { .. }) || !soon(&mut guessed, Duration::from_millis(50))) {
                out.send(Event::Quiz { from: no, msg })
            }
            continue;
        }
        // Once in a while each, under the name they have in the Jam.
        if let Msg::Taste { taste, .. } = msg {
            if let Some(taste) = taste_in(*taste).filter(|_| !soon(&mut tasted, Duration::from_secs(5))) {
                let taste = Taste { name: name.clone(), ..taste };
                if room.share_taste(no, &name, Box::new(taste.clone())) {
                    out.send(Event::Taste { who: no, name: name.clone(), taste: Some(Arc::new(taste)) })
                }
            }
            continue;
        }
        // What they may do is looked up each time, as the host may have changed it.
        match wish(msg, room.may(no)) {
            // One song in a while from each.
            Some(Wish::Queue(track, next)) if !soon(&mut asked, Duration::from_millis(800)) => {
                out.send(Event::Asked { name: name.clone(), track, next })
            }
            Some(Wish::Steer(steer)) => {
                let (last, every) = match steer {
                    Steer::Play { .. } | Steer::Skip(_) => (&mut played, PLAY_EVERY),
                    Steer::Pause(_) | Steer::Seek(_) => (&mut turned, TURN_EVERY),
                };
                if !soon(last, every) {
                    out.send(Event::Steer { name: name.clone(), steer })
                }
            }
            _ => {}
        }
    }
    reader.abort();
    writer.abort();
    room.leave(no);
    room.tell_members();
    if room.forget_taste(no) {
        out.send(Event::Taste { who: no, name: name.clone(), taste: None })
    }
    out.send(Event::Left(name));
    out.send(Event::Members(room.members()));
}

// ---------------------------------------------------------------- a guest

async fn guest(id: EndpointId, name: String, mut cmds: mpsc::UnboundedReceiver<Cmd>, out: Out) {
    let Ok(ep) = Endpoint::builder(presets::N0).bind().await else {
        return out.send(Event::Ended(End::Offline));
    };
    let end = visit(&ep, id, name, &mut cmds, &out).await;
    let _ = tokio::time::timeout(Duration::from_secs(3), ep.close()).await;
    if let Some(end) = end {
        out.send(Event::Ended(end))
    }
}

/// Why the host is gone.
async fn why(conn: &Connection) -> Option<End> {
    let reason = match conn.close_reason() {
        Some(r) => r,
        None => tokio::time::timeout(Duration::from_secs(2), conn.closed()).await.unwrap_or(ConnectionError::TimedOut),
    };
    match reason {
        ConnectionError::ApplicationClosed(c) if c.error_code == VarInt::from_u32(FULL) => Some(End::Full),
        ConnectionError::ApplicationClosed(c) if c.error_code == VarInt::from_u32(ENDED) => Some(End::HostEnded),
        ConnectionError::LocallyClosed => None,
        _ => Some(End::Lost),
    }
}

async fn visit(ep: &Endpoint, id: EndpointId, name: String, cmds: &mut mpsc::UnboundedReceiver<Cmd>, out: &Out) -> Option<End> {
    let connecting = tokio::time::timeout(Duration::from_secs(30), ep.connect(id, ALPN));
    let conn = tokio::select! {
        c = connecting => match c {
            Ok(Ok(c)) => c,
            _ => return Some(End::Unreachable),
        },
        _ = stopped(cmds) => return None,
    };
    let Ok((send, recv)) = conn.open_bi().await else { return why(&conn).await };
    let (direct, rx) = mpsc::unbounded_channel();
    let writer = tokio::spawn(write_lines(send, rx, None));
    let _ = direct.send(line(&Msg::Hello { name, quiz: true, modes: true }));
    let (tx, mut msgs) = mpsc::unbounded_channel();
    let reader = tokio::spawn(read_msgs(recv, tx));
    let mut clock = Clock::default();
    let mut pings: HashMap<u64, Instant> = HashMap::new();
    let mut ping_no = 0u64;
    let mut next_ping = tokio::time::Instant::now();
    let welcome_by = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut welcomed = false;
    let mut path = selected_path(&conn);
    let mut reset_at = Instant::now();
    // Until the clock can place it.
    let mut held: Option<Now> = None;
    let end = loop {
        tokio::select! {
            msg = msgs.recv() => {
                let Some(msg) = msg else { break why(&conn).await };
                let at = Instant::now();
                // Over another way the replies take another time.
                let p = selected_path(&conn);
                if p != path {
                    path = p;
                    clock.reset();
                    reset_at = at;
                }
                match msg {
                    Msg::Welcome { host } => {
                        welcomed = true;
                        out.send(Event::Joined { host: clean_name(&host) });
                    }
                    Msg::Members { names } => {
                        let members = names.iter().take(MAX_GUESTS).map(|n| Member { no: 0, name: clean_name(n), may: May::default(), quiz: false, modes: false });
                        out.send(Event::Members(members.collect()))
                    }
                    Msg::Allowed(may) => out.send(Event::Allowed(may)),
                    Msg::Pong { id, t0_us, t1_us } => {
                        if let Some(sent) = pings.remove(&id).filter(|sent| *sent >= reset_at) {
                            clock.add(at.duration_since(sent).as_secs_f64() * 1000., offset_ms(t0_us, t1_us, wall_us()));
                        }
                    }
                    Msg::Now(mut now) => {
                        now.track = now.track.and_then(clean);
                        held = Some(now);
                    }
                    Msg::Quiz(msg) => {
                        if let Some(msg) = quiz_in(msg, true, clock.offset()) {
                            out.send(Event::Quiz { from: 0, msg })
                        }
                    }
                    Msg::Taste { who, name, taste } => {
                        if let Some(taste) = taste_in(*taste) {
                            let name = clean_name(&name);
                            out.send(Event::Taste { who, name: name.clone(), taste: Some(Arc::new(Taste { name, ..taste })) })
                        }
                    }
                    Msg::TasteGone { who } => out.send(Event::Taste { who, name: String::new(), taste: None }),
                    _ => {}
                }
                if clock.ready() {
                    if let Some(now) = held.take() {
                        out.send(Event::Host(Shared::of(now, clock.offset(), wall_us() as f64 / 1000., Instant::now())));
                    }
                }
            }
            cmd = cmds.recv() => match cmd {
                Some(Cmd::Ask(track, next)) => {
                    if let Some(track) = clean(track) {
                        let _ = direct.send(line(&Msg::QueueAdd { track, next }));
                    }
                }
                Some(Cmd::Steer(steer)) => {
                    if let Some(l) = steer.line() {
                        let _ = direct.send(l);
                    }
                }
                Some(Cmd::Quiz(_, msg)) => {
                    let _ = direct.send(line(&Msg::Quiz(msg)));
                }
                Some(Cmd::Taste(taste)) => {
                    let l = line(&Msg::Taste { who: 0, name: String::new(), taste });
                    if l.len() <= MAX_LINE {
                        let _ = direct.send(l);
                    }
                }
                Some(Cmd::Allow(..)) => {}
                Some(Cmd::Stop) | None => {
                    conn.close(VarInt::from_u32(BYE), b"bye");
                    break None;
                }
            },
            _ = tokio::time::sleep_until(next_ping) => {
                pings.retain(|_, t| t.elapsed() < Duration::from_secs(10));
                pings.insert(ping_no, Instant::now());
                let _ = direct.send(line(&Msg::Ping { id: ping_no, t0_us: wall_us() }));
                // A few quick ones first, so that the first song starts at the right place.
                next_ping += Duration::from_millis(if ping_no < 5 { 200 } else { 1000 });
                ping_no += 1;
            }
            _ = tokio::time::sleep_until(welcome_by), if !welcomed => {
                conn.close(VarInt::from_u32(BYE), b"");
                break Some(End::Unreachable);
            }
        }
    };
    reader.abort();
    writer.abort();
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::{ImageSource, ArtistRef};

    fn song(uri: &str, duration_ms: u64) -> Track {
        Track { uri: uri.into(), title: "Song".into(), duration_ms, playable: true, ..Default::default() }
    }

    fn host_at(t0: Instant, uri: &str, position_ms: u64, paused: bool) -> Shared {
        Shared { track: Some(song(uri, 200_000)), elsewhere: false, position_ms, at: t0, paused, loading: false, advancing: !paused }
    }

    fn local(uri: &str, position_ms: u64) -> Local {
        Local { uri: Some(uri.into()), playing: true, position_ms, ..Default::default() }
    }

    const A: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";
    const B: &str = "ytm:dQw4w9WgXcQ";

    #[test]
    fn invites_come_back_as_they_went() {
        let id = iroh::SecretKey::generate().public();
        let c = code(id);
        assert_eq!(c.len(), 52);
        assert!(c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        assert_eq!(parse_invite(&c), Some(id));
        assert_eq!(link(&c), format!("https://jam.4cord.com/#{c}"));
        assert_eq!(parse_invite(&link(&c)), Some(id), "the link Fourify copies");
        assert_eq!(parse_invite(&format!("{LINK}{c}")), Some(id), "the link the page opens Fourify with");
        assert_eq!(parse_invite(&format!("  FOURIFY://JAM/{}/ ", c.to_uppercase())), Some(id));
        for wrap in ["http://jam.4cord.com/#", "https://Jam.4cord.com/", "jam.4cord.com/#", "jam.4cord.com/"] {
            assert_eq!(parse_invite(&format!("{wrap}{c}")), Some(id), "{wrap}");
        }
        assert_eq!(parse_invite(&format!("https://evil.example/#{c}")), None);
        assert_eq!(parse_invite("https://jam.4cord.com/#"), None);
        assert_eq!(parse_invite(&format!("{}\n{}", &c[..20], &c[20..])), Some(id), "a line break from a message");
        assert_eq!(parse_invite(&id.to_string()), Some(id), "the long form");
        assert_eq!(parse_invite("hello"), None);
        assert_eq!(parse_invite(&c[..51]), None);
    }

    #[test]
    fn messages_are_one_line_each() {
        let now = Now { track: Some(song(A, 1000)), position_ms: 5, sent_at_ms: 7, playing: true, ..Default::default() };
        let l = line(&Msg::Now(now));
        assert!(l.ends_with('\n') && l.matches('\n').count() == 1);
        assert!(l.starts_with(r#"{"type":"now""#), "{l}");
        let Ok(Msg::Now(back)) = serde_json::from_str::<Msg>(&l) else { panic!("{l}") };
        assert_eq!((back.uri(), back.position_ms, back.sent_at_ms), (Some(A), 5, 7));
        let hello = line(&Msg::Hello { name: "Ada".into(), quiz: true, modes: true });
        assert_eq!(&*hello, "{\"type\":\"hello\",\"name\":\"Ada\",\"quiz\":true,\"modes\":true}\n");
        assert!(serde_json::from_str::<Msg>(r#"{"type":"chat","text":"hi"}"#).is_err(), "a later kind is skipped");
    }

    /// Some of the messages as a Fourify before the song quiz reads them.
    #[derive(Deserialize, Debug)]
    #[serde(tag = "type", rename_all = "snake_case")]
    #[allow(dead_code)]
    enum Before {
        Hello { name: String },
        Ping { id: u64, t0_us: u64 },
        Welcome { host: String },
        Members { names: Vec<String> },
    }

    fn quiz_msgs() -> Vec<QuizMsg> {
        let score = Score { id: 3, name: "Bo".into(), total: 1_820, points: 910, answered: true, out: false };
        let choices: Vec<Choice> = (0..4).map(|i| Choice { title: format!("Song {i}"), artists: "Ada".into() }).collect();
        let words: Vec<Choice> = ["night", "light", "road", "home"].iter().map(|w| Choice { title: (*w).into(), artists: String::new() }).collect();
        let clue = Clue { title: "Paper Roads".into(), artists: "Ada Vale".into(), line: format!("Down the {} we go", crate::quiz::BLANK), sung: Some(61_200) };
        vec![
            QuizMsg::QuizStart { game: 9, rounds: 10, source: "Road trip".into(), you: 3, scores: vec![score.clone()], mode: Mode::Song },
            QuizMsg::QuizPrepare { game: 9, n: 2, song: song(A, 200_000) },
            QuizMsg::QuizRound { game: 9, n: 2, song: song(B, 0), start: Cue::Fraction(0.4), for_ms: 10_000, choices, at: 1_000_000, clue: None },
            QuizMsg::QuizAnswered { game: 9, n: 2, scores: vec![score.clone()] },
            QuizMsg::QuizReveal { game: 9, n: 2, answer: 3, scores: vec![score.clone()], song: song(A, 200_000) },
            QuizMsg::QuizEnd { game: 9, scores: vec![score] },
            QuizMsg::QuizStop { game: 9 },
            QuizMsg::QuizGuess { game: 9, n: 2, choice: Some(1), ms: 3_250 },
            QuizMsg::QuizGuess { game: 9, n: 2, choice: None, ms: 15_000 },
            QuizMsg::QuizLeave { game: 9 },
            // A game of finishing lyrics, and a round of it.
            QuizMsg::QuizStart { game: 9, rounds: 10, source: "Road trip".into(), you: 3, scores: Vec::new(), mode: Mode::Lyrics },
            QuizMsg::QuizRound { game: 9, n: 2, song: song(B, 0), start: Cue::Ms(51_200), for_ms: 9_700, choices: words, at: 1_000_000, clue: Some(clue) },
        ]
    }

    #[test]
    fn quiz_messages_cross_and_a_version_before_them_skips_them() {
        for msg in quiz_msgs() {
            let l = line(&Msg::Quiz(msg.clone()));
            assert!(l.ends_with('\n') && l.matches('\n').count() == 1);
            assert!(l.starts_with("{\"type\":\"quiz_"), "{l}");
            let Ok(Msg::Quiz(back)) = serde_json::from_str::<Msg>(&l) else { panic!("{l}") };
            assert_eq!(format!("{back:?}"), format!("{msg:?}"));
            assert!(serde_json::from_str::<Before>(&l).is_err(), "an older Fourify skips {l}");
        }
        // The messages that were there before still read as they did.
        let Ok(Msg::Ping { id: 4, t0_us: 5 }) = serde_json::from_str::<Msg>(r#"{"type":"ping","id":4,"t0_us":5}"#) else { panic!() };
        assert!(serde_json::from_str::<Msg>(r#"{"type":"quiz_round","game":1}"#).is_err(), "a round needs its fields");
        // A host before the quiz reads the hello of a guest after it, and the other way round.
        let hello = line(&Msg::Hello { name: "Ada".into(), quiz: true, modes: true });
        assert!(matches!(serde_json::from_str::<Before>(&hello), Ok(Before::Hello { name }) if name == "Ada"));
        let Ok(Msg::Hello { name, quiz, modes }) = serde_json::from_str::<Msg>(r#"{"type":"hello","name":"Bo"}"#) else { panic!() };
        assert_eq!((name.as_str(), quiz, modes), ("Bo", false, false), "a guest before the quiz cannot play it");
        // One before its other questions plays only the names of the songs.
        let Ok(Msg::Hello { quiz: true, modes: false, .. }) = serde_json::from_str::<Msg>(r#"{"type":"hello","name":"Bo","quiz":true}"#) else { panic!() };
        // A guest before them reads a game of them as one of the names, which a host sends it
        // not, and a host before them starts games a guest after them reads as one of the names.
        let start = r#"{"type":"quiz_start","game":1,"rounds":10,"source":"","you":1,"scores":[]}"#;
        let Ok(Msg::Quiz(QuizMsg::QuizStart { mode: Mode::Song, .. })) = serde_json::from_str::<Msg>(start) else { panic!() };
        let round = line(&Msg::Quiz(quiz_msgs()[2].clone()));
        assert!(!round.contains("clue"), "a round of names goes as it did: {round}");
        let Ok(Msg::Quiz(QuizMsg::QuizRound { clue: None, .. })) = serde_json::from_str::<Msg>(&round) else { panic!("{round}") };
        // A guest of this version does not know a later kind of quiz message either.
        assert!(serde_json::from_str::<Msg>(r#"{"type":"quiz_chat","game":1}"#).is_err());
    }

    #[test]
    fn quiz_messages_come_only_from_their_side_and_cleaned() {
        for msg in quiz_msgs() {
            let host = msg.from_host();
            assert!(quiz_through(&msg, host, 0.).is_some(), "{msg:?}");
            assert!(quiz_through(&msg, !host, 0.).is_none(), "{msg:?} from the wrong side");
        }
        // The time of a round, by the clock of a guest 4 s behind the host.
        let Some(QuizMsg::QuizRound { at, .. }) = quiz_through(&quiz_msgs()[2], true, 4_000.) else { panic!() };
        assert_eq!(at, 996_000);
        let Some(QuizMsg::QuizRound { at, .. }) = quiz_through(&quiz_msgs()[2], true, -2_500.) else { panic!() };
        assert_eq!(at, 1_002_500);
        // Songs of one computer alone, other than four choices, an answer past the four.
        let local = Track { uri: "spotify:local:a:b:c:1".into(), ..song(A, 1) };
        assert!(quiz_in(QuizMsg::QuizPrepare { game: 1, n: 1, song: local.clone() }, true, 0.).is_none());
        let three = (0..3).map(|_| Choice::default()).collect();
        let round = |song, choices| QuizMsg::QuizRound { game: 1, n: 1, song, start: Cue::Ms(0), for_ms: 10_000, choices, at: 0, clue: None };
        assert!(quiz_in(round(song(A, 1), three), true, 0.).is_none());
        let four = || (0..4).map(|_| Choice { title: "t".repeat(400), artists: "\u{7}Ada".into() }).collect::<Vec<_>>();
        assert!(quiz_in(round(local.clone(), four()), true, 0.).is_none());
        assert!(quiz_in(QuizMsg::QuizReveal { game: 1, n: 1, answer: 4, scores: Vec::new(), song: song(A, 1) }, true, 0.).is_none());
        assert!(quiz_in(QuizMsg::QuizReveal { game: 1, n: 1, answer: 0, scores: Vec::new(), song: local }, true, 0.).is_none());
        assert!(quiz_in(QuizMsg::QuizGuess { game: 1, n: 1, choice: Some(4), ms: 0 }, false, 0.).is_none());
        // What is too long or out of place is cut down.
        let clue = Clue { title: "\u{7}Song".into(), artists: "a".repeat(400), line: "w".repeat(900), sung: Some(5) };
        let wild = QuizMsg::QuizRound { game: 1, n: 1, song: song(A, 1), start: Cue::Fraction(f32::NAN), for_ms: 1 << 40, choices: four(), at: 0, clue: Some(clue) };
        let Some(QuizMsg::QuizRound { start, for_ms, choices, clue: Some(clue), .. }) = quiz_in(wild, true, 0.) else { panic!() };
        assert_eq!((start, for_ms, choices[0].title.chars().count(), choices[0].artists.as_str()), (Cue::Fraction(0.5), 30_000, 300, "Ada"));
        assert_eq!((clue.title.as_str(), clue.artists.chars().count(), clue.line.chars().count(), clue.sung), ("Song", 300, 300, Some(5)));
        let far = QuizMsg::QuizRound { game: 1, n: 1, song: song(A, 1), start: Cue::Fraction(3.), for_ms: 10, choices: four(), at: 0, clue: None };
        let Some(QuizMsg::QuizRound { start, for_ms, .. }) = quiz_in(far, true, 0.) else { panic!() };
        assert_eq!(for_ms, 1_000);
        assert_eq!(start, Cue::Fraction(1.));
        let many = (0..40).map(|i| Score { id: i, name: " ".into(), ..Default::default() }).collect();
        let Some(QuizMsg::QuizEnd { scores, .. }) = quiz_in(QuizMsg::QuizEnd { game: 1, scores: many }, true, 0.) else { panic!() };
        assert_eq!((scores.len(), scores[0].name.as_str()), (MAX_GUESTS + 1, "Fourify"));
        let Some(QuizMsg::QuizStart { rounds, .. }) = quiz_in(QuizMsg::QuizStart { game: 1, rounds: 900, source: String::new(), you: 1, scores: Vec::new(), mode: Mode::Year }, true, 0.) else { panic!() };
        assert_eq!(rounds, 50);
    }

    #[test]
    fn permissions_cross_and_a_host_before_them_lets_guests_queue() {
        let l = line(&Msg::Allowed(May { queue: false, control: true }));
        assert_eq!(&*l, "{\"type\":\"allowed\",\"queue\":false,\"control\":true}\n");
        let Ok(Msg::Allowed(may)) = serde_json::from_str::<Msg>(r#"{"type":"allowed"}"#) else { panic!() };
        assert_eq!(may, May { queue: true, control: false });
        assert_eq!(May::default(), may, "what a host before permissions allowed");
    }

    #[test]
    fn a_guest_gets_only_what_the_host_lets_them() {
        let all = May { queue: true, control: true };
        let none = May { queue: false, control: false };
        let queue = || Msg::QueueAdd { track: song(A, 1000), next: true };
        assert!(matches!(wish(queue(), May::default()), Some(Wish::Queue(t, true)) if t.uri == A));
        assert!(wish(queue(), none).is_none());
        assert!(wish(Msg::Skip { step: 1 }, May::default()).is_none(), "the host alone changes the song");
        assert!(wish(Msg::SetPaused { paused: true }, May::default()).is_none());
        assert!(wish(Msg::Seek { position_ms: 9 }, May::default()).is_none());
        assert!(matches!(wish(Msg::Skip { step: -7 }, all), Some(Wish::Steer(Steer::Skip(-1)))));
        assert!(wish(Msg::Skip { step: 0 }, all).is_none());
        assert!(matches!(wish(Msg::SetPaused { paused: true }, all), Some(Wish::Steer(Steer::Pause(true)))));
        assert!(matches!(wish(Msg::Seek { position_ms: 9 }, all), Some(Wish::Steer(Steer::Seek(9)))));
        let local = song("spotify:local:a:b:c:1", 1);
        let play = |tracks: Vec<Track>| Msg::Play { label: "x".repeat(400), uri: "spotify:album:1".into(), tracks };
        assert!(wish(play(vec![local.clone(), song(A, 1)]), all).is_none(), "a file of the guest's computer first");
        assert!(wish(play(vec![song(A, 1)]), May { queue: true, control: false }).is_none());
        let Some(Wish::Steer(Steer::Play { label, uri, tracks })) = wish(play(vec![song(A, 1), local, song(B, 1)]), all) else { panic!() };
        assert_eq!((label.chars().count(), uri.as_str()), (200, "spotify:album:1"));
        assert_eq!(tracks.iter().map(|t| t.uri.as_str()).collect::<Vec<_>>(), [A, B]);
        let many = (0..30).map(|_| song(A, 1)).collect();
        let Some(Wish::Steer(Steer::Play { tracks, .. })) = wish(play(many), all) else { panic!() };
        assert_eq!(tracks.len(), MAX_PLAY);
    }

    #[test]
    fn songs_a_guest_plays_fit_on_a_line() {
        assert!(Steer::Skip(0).line().is_none());
        assert_eq!(Steer::Skip(-3).line().as_deref(), Some("{\"type\":\"skip\",\"step\":-1}\n"));
        assert!(Steer::Play { label: String::new(), uri: String::new(), tracks: vec![song("spotify:local:a:b:c:1", 1)] }.line().is_none());
        // Songs as long as a song may be.
        let big = |n: usize| {
            let mut t = song(A, 1000);
            t.title = "t".repeat(300);
            t.artists = (0..20).map(|i| ArtistRef { uri: format!("spotify:artist:{i}"), name: "a".repeat(200) }).collect();
            t.art.sources = (0..8).map(|i| ImageSource { url: format!("https://i.scdn.co/image/{n}{i}{}", "x".repeat(470)), width: None, height: None }).collect();
            t
        };
        let l = Steer::Play { label: "Album".into(), uri: "spotify:album:1".into(), tracks: (0..MAX_PLAY).map(big).collect() }.line().expect("a line");
        assert!(l.len() <= MAX_LINE, "{}", l.len());
        let Ok(Msg::Play { tracks, uri, .. }) = serde_json::from_str::<Msg>(&l) else { panic!() };
        assert!(!tracks.is_empty() && tracks.len() < MAX_PLAY, "{}", tracks.len());
        assert_eq!(uri, "spotify:album:1");
    }

    #[test]
    fn only_songs_of_spotify_and_youtube_cross() {
        assert!(shareable(A) && shareable(B) && shareable("spotify:episode:0Q86acNRm6V9GYx55SXKwf"));
        for uri in ["spotify:local:Me:Album:Song:180", "ytm:album:MPREb_1", "spotify:album:1", "file:///C:/x.mp3", "spotify:track:", "ytm:a b"] {
            assert!(!shareable(uri), "{uri}");
        }
    }

    #[test]
    fn songs_from_the_other_side_are_cleaned() {
        let mut t = song(A, 1000);
        t.title = format!("Title\u{0}{}", "x".repeat(400));
        t.artists = vec![ArtistRef { uri: "javascript:alert(1)".into(), name: "Ada".into() }, ArtistRef { uri: "spotify:artist:1".into(), name: "Bo".into() }];
        let image = |url: &str| ImageSource { url: url.into(), width: None, height: None };
        t.art.sources = vec![
            image("https://i.scdn.co/image/ab67616d0000b273"),
            image("https://lh3.googleusercontent.com/abc=w544"),
            image("https://evil.example/pixel.png"),
            image("https://i.scdn.co.evil.example/x"),
            image("https://user@i.scdn.co/x"),
            image("http://i.scdn.co/image/x"),
            image("https://notscdn.co/x"),
        ];
        let t = clean(t).expect("a song of Spotify");
        assert_eq!(t.title.chars().count(), 300);
        assert!(!t.title.contains('\u{0}'));
        assert_eq!(t.artists[0].uri, "");
        assert_eq!(t.artists[1].uri, "spotify:artist:1");
        let urls: Vec<&str> = t.art.sources.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(urls, ["https://i.scdn.co/image/ab67616d0000b273", "https://lh3.googleusercontent.com/abc=w544"]);
        assert!(clean(song("spotify:local:a:b:c:1", 1)).is_none());
        assert_eq!(clean_name("  \u{7}\n "), "Fourify");
        assert_eq!(clean_name(&"é".repeat(60)).chars().count(), NAME_LEN);
    }

    #[test]
    fn the_fastest_reply_sets_the_clock() {
        // The host's clock is 5 s ahead. A reply that took 40 ms says it exactly; one that waited
        // 300 ms on the way back says it 150 ms wrong.
        let skew = 5_000_000;
        let exact = offset_ms(1_000_000, 1_020_000 + skew, 1_040_000);
        let slow = offset_ms(2_000_000, 2_010_000 + skew, 2_310_000);
        assert_eq!(exact, 5000.);
        assert_eq!(slow, 4855.);
        let mut c = Clock::default();
        c.add(300., slow);
        assert!(!c.ready());
        c.add(40., exact);
        c.add(120., 4990.);
        assert!(c.ready());
        assert_eq!(c.offset(), 5000.);
        c.reset();
        assert!(!c.ready());
    }

    #[test]
    fn the_host_is_placed_by_its_own_clock() {
        let at = Instant::now();
        let now = Now { track: Some(song(A, 200_000)), position_ms: 10_000, sent_at_ms: 1_000_000, playing: true, ..Default::default() };
        // Here it is 999_200, which is 1_000_200 there: 200 ms since it was sent.
        let s = Shared::of(now.clone(), 1000., 999_200., at);
        assert_eq!(s.position_ms, 10_200);
        assert_eq!(s.position(at + Duration::from_millis(500)), 10_700);
        assert_eq!(s.position(at + Duration::from_secs(600)), 200_000, "not past the end");
        let paused = Shared::of(Now { paused: true, ..now }, 1000., 999_200., at);
        assert_eq!(paused.position(at + Duration::from_secs(5)), 10_000);
    }

    #[test]
    fn the_host_says_at_once_what_changed() {
        let a = Now { track: Some(song(A, 200_000)), position_ms: 10_000, playing: true, ..Default::default() };
        assert!(!differs(&a, &Now { position_ms: 10_250, ..a.clone() }, 250));
        assert!(differs(&a, &Now { position_ms: 60_000, ..a.clone() }, 250), "a seek");
        assert!(differs(&a, &Now { paused: true, ..a.clone() }, 250));
        assert!(differs(&a, &Now { track: Some(song(B, 1)), ..a.clone() }, 250));
        assert!(differs(&a, &Now { generation: 1, ..a.clone() }, 250), "the same song again");
        let paused = Now { paused: true, ..a.clone() };
        assert!(!differs(&paused, &paused.clone(), 900), "a paused song stays where it is");
    }

    #[test]
    fn a_guest_starts_where_the_host_is_and_keeps_close() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        let host = host_at(t0, A, 30_000, false);
        let Some(Action::Load { track, position_ms, paused }) = f.step(&host, &Local::default(), t0) else { panic!() };
        assert_eq!((track.uri.as_str(), position_ms, paused), (A, 30_000, false));
        // Loading: nothing more until it plays.
        let loading = Local { uri: Some(A.into()), loading: true, ..Default::default() };
        assert_eq!(f.step(&host, &loading, t0 + Duration::from_secs(1)), None);
        // 100 ms off is close enough.
        let t = t0 + Duration::from_secs(4);
        assert_eq!(f.step(&host, &local(A, 34_100), t), None);
        // 800 ms behind: a seek, then a rest.
        let t = t0 + Duration::from_secs(5);
        assert_eq!(f.step(&host, &local(A, 34_200), t), Some(Action::Seek(35_000)));
        assert_eq!(f.step(&host, &local(A, 34_300), t + Duration::from_secs(1)), None);
        // It landed 400 ms behind, so the next one goes that much further.
        let t = t0 + Duration::from_secs(9);
        assert_eq!(f.step(&host, &local(A, 38_600), t), Some(Action::Seek(39_400)));
    }

    #[test]
    fn a_guest_pauses_with_the_host_but_may_pause_alone() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        assert!(f.step(&host_at(t0, A, 0, false), &Local::default(), t0).is_some());
        let t = t0 + Duration::from_secs(10);
        // The listener paused here: that stays.
        let paused_here = Local { playing: false, paused: true, ..local(A, 9_000) };
        assert_eq!(f.step(&host_at(t0, A, 0, false), &paused_here, t), None);
        // The host pauses: so does the guest, once.
        let t = t0 + Duration::from_secs(20);
        assert_eq!(f.step(&host_at(t, A, 20_000, true), &local(A, 20_000), t), Some(Action::Pause(true)));
        assert_eq!(f.step(&host_at(t, A, 20_000, true), &local(A, 20_000), t + Duration::from_secs(5)), None);
        // And plays on with it.
        let t = t0 + Duration::from_secs(40);
        assert_eq!(f.step(&host_at(t, A, 20_000, false), &paused_here, t), Some(Action::Pause(false)));
    }

    #[test]
    fn a_guest_follows_to_the_next_song_but_not_into_its_own() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        f.step(&host_at(t0, A, 0, false), &Local::default(), t0);
        let t = t0 + Duration::from_secs(60);
        f.step(&host_at(t, A, 60_000, false), &local(A, 60_000), t);
        // The song ended here a little early and another one started: wait for the host.
        let end = t0 + Duration::from_secs(197);
        assert_eq!(f.step(&host_at(end, A, 197_000, false), &local("spotify:track:other", 100), end), None);
        assert!(!f.alone);
        // The host moves on.
        let next = f.step(&host_at(end, B, 0, false), &local("spotify:track:other", 600), end + Duration::from_secs(1));
        assert!(matches!(next, Some(Action::Load { track, .. }) if track.uri == B));
        let t = end + Duration::from_secs(30);
        f.step(&host_at(t, B, 30_000, false), &local(B, 30_000), t);
        // In the middle of it the listener chose something else.
        let t = end + Duration::from_secs(60);
        assert_eq!(f.step(&host_at(t, B, 60_000, false), &local("spotify:track:mine", 1_000), t), None);
        assert!(f.alone);
        assert_eq!(f.note(Some(&host_at(t, B, 60_000, false))), Some(Note::Alone));
        assert_eq!(f.step(&host_at(t, B, 61_000, false), &local("spotify:track:mine", 2_000), t + Duration::from_secs(1)), None);
        f.rejoin();
        assert!(matches!(f.step(&host_at(t, B, 62_000, false), &local("spotify:track:mine", 3_000), t), Some(Action::Load { .. })));
    }

    #[test]
    fn a_guest_whose_player_went_on_by_itself_comes_back() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        f.step(&host_at(t0, A, 0, false), &Local::default(), t0);
        // What the Jam started plays from its own context.
        let jam = |uri: &str, position_ms| Local { context: A.into(), ..local(uri, position_ms) };
        let t = t0 + Duration::from_secs(60);
        assert_eq!(f.step(&host_at(t, A, 60_000, false), &jam(A, 60_000), t), None);
        // Eight seconds before the end the player blended into a song of its own.
        let t = t0 + Duration::from_secs(192);
        let back = f.step(&host_at(t, A, 192_000, false), &jam("spotify:track:radio", 100), t);
        assert!(matches!(&back, Some(Action::Load { track, position_ms: 192_000, .. }) if track.uri == A), "{back:?}");
        assert!(!f.alone);
        // A song the listener chose comes with a context of its own.
        let t = t + Duration::from_secs(1);
        f.step(&host_at(t, A, 193_000, false), &jam(A, 193_000), t);
        let chosen = Local { context: "spotify:album:mine".into(), ..local("spotify:track:mine", 0) };
        assert_eq!(f.step(&host_at(t, A, 193_000, false), &chosen, t), None);
        assert!(f.alone);
    }

    #[test]
    fn a_song_started_while_the_host_stood_still_plays_with_it() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        // The host neither plays nor pauses: its song ended, or nothing started yet.
        let still = Shared { advancing: false, ..host_at(t0, A, 0, false) };
        let Some(Action::Load { paused, .. }) = f.step(&still, &Local::default(), t0) else { panic!() };
        assert!(paused);
        let waiting = Local { uri: Some(A.into()), paused: true, ..Default::default() };
        assert_eq!(f.step(&still, &waiting, t0 + Duration::from_secs(1)), None);
        // It plays the song again, and the guest with it.
        let t = t0 + Duration::from_secs(2);
        assert_eq!(f.step(&host_at(t, A, 0, false), &waiting, t), Some(Action::Pause(false)));
        assert_eq!(f.step(&host_at(t, A, 0, false), &waiting, t + Duration::from_millis(250)), None, "once");
    }

    #[test]
    fn a_song_that_does_not_play_here_is_left() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        let host = host_at(t0, A, 0, false);
        assert!(f.step(&host, &Local::default(), t0).is_some());
        // The player gave up on it.
        let gave_up = Local { uri: Some("spotify:track:next".into()), playing: true, error_serial: 1, ..Default::default() };
        assert_eq!(f.step(&host, &gave_up, t0 + Duration::from_secs(2)), None);
        assert_eq!(f.note(Some(&host)), Some(Note::Failed));
        assert_eq!(f.step(&host, &gave_up, t0 + Duration::from_secs(3)), None, "and not asked for again");
        // YouTube Music is always on, so its songs play for every guest.
        let yt = host_at(t0, B, 0, false);
        assert_eq!(f.note(Some(&yt)), None);
        assert!(f.step(&yt, &gave_up, t0).is_some());
        let file = Shared { track: None, elsewhere: true, ..host.clone() };
        assert_eq!(f.note(Some(&file)), Some(Note::Elsewhere));
        assert_eq!(f.note(None), Some(Note::Waiting));
    }

    async fn wait_for<T>(jam: &Jam, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            while let Some(e) = jam.next() {
                if let Some(t) = pick(e) {
                    return t;
                }
            }
            assert!(Instant::now() < until, "no {what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Two Jams on this computer, over iroh and the relays of n0:
    /// What someone heard this week, to compare.
    fn taste_of(name: &str) -> Taste {
        let week = crate::compare::Part { span: crate::stats::Span::Week, from: 20_000, to: 20_007, hours: vec![0; 24], ..Default::default() };
        Taste { v: 1, name: name.into(), made: 1, parts: vec![week] }
    }

    #[test]
    fn stats_to_compare_cross_on_a_line_and_are_cleaned() {
        let l = line(&Msg::Taste { who: 3, name: "Bo".into(), taste: Box::new(taste_of("Bo")) });
        assert!(l.ends_with('\n') && l.len() <= MAX_LINE);
        let Ok(Msg::Taste { who, name, taste }) = serde_json::from_str::<Msg>(&l) else { panic!("{l}") };
        assert_eq!((who, name.as_str(), *taste), (3, "Bo", taste_of("Bo")));
        // From a guest, who says nothing of who it is.
        let Ok(Msg::Taste { who: 0, name, .. }) = serde_json::from_str::<Msg>(r#"{"type":"taste","taste":{"name":"x","parts":[{"span":"week","from":1,"to":8}]}}"#) else { panic!() };
        assert_eq!(name, "");
        let Ok(Msg::TasteGone { who: 3 }) = serde_json::from_str::<Msg>(&line(&Msg::TasteGone { who: 3 })) else { panic!() };
        // Nothing to compare does not come in, and nor does more than a line.
        assert_eq!(taste_in(Taste::default()), None);
        let item = crate::compare::Item { uri: "spotify:artist:x".into(), name: "n".repeat(300), by: "b".repeat(400), plays: 1, ..Default::default() };
        let mut big = taste_of("Bo");
        big.parts[0].top_artists = vec![item.clone(); 50];
        big.parts[0].top_songs = vec![item; 50];
        for span in [crate::stats::Span::Month, crate::stats::Span::Year] {
            big.parts.push(crate::compare::Part { span, ..big.parts[0].clone() })
        }
        assert_eq!(taste_in(big.clone()), None);
        assert!(taste_in(crate::compare::fit(big, TASTE_LINE)).is_some());
    }

    #[test]
    fn the_window_keeps_what_each_shared_once() {
        let (mut jam, mut cmds, _out) = Jam::new(false, None);
        jam.take_taste(2, "Bo".into(), Some(Arc::new(taste_of("Bo"))));
        jam.take_taste(2, "Bo".into(), Some(Arc::new(taste_of("Bo again"))));
        jam.take_taste(0, "Ada".into(), Some(Arc::new(taste_of("Ada"))));
        assert_eq!(jam.tastes.iter().map(|(w, _, t)| (*w, t.name.as_str())).collect::<Vec<_>>(), [(2, "Bo again"), (0, "Ada")]);
        jam.take_taste(2, String::new(), None);
        assert_eq!(jam.tastes.len(), 1);
        assert!(!jam.shared_taste);
        jam.share_taste(taste_of("Cy"));
        assert!(jam.shared_taste);
        let Ok(Cmd::Taste(t)) = cmds.try_recv() else { panic!("the stats go to the Jam") };
        assert_eq!(t.name, "Cy");
    }

    /// `cargo test -p rustify --lib jam -- --ignored --nocapture`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the internet"]
    async fn a_guest_hears_the_host_over_iroh() {
        let t0 = Instant::now();
        let state = Arc::new(Mutex::new(Arc::new(PlayerState { now_playing: Some(song(A, 200_000)), playing: true, position_ms: 42_000, ..Default::default() })));
        let source = state.clone();
        let host = Jam::start_with(move || source.lock().unwrap().clone(), "Ada", None);
        let invite = wait_for(&host, "invite code", |e| match e {
            Event::Hosting { code } => Some(code),
            _ => None,
        })
        .await;
        eprintln!("hosting after {:?}: {invite}", t0.elapsed());
        let guest = Jam::join(&format!("{LINK}{invite}"), "Bo", None).expect("an invite");
        let name = wait_for(&guest, "welcome", |e| match e {
            Event::Joined { host } => Some(host),
            _ => None,
        })
        .await;
        assert_eq!(name, "Ada");
        eprintln!("joined after {:?}", t0.elapsed());
        let shared = wait_for(&guest, "the host's song", |e| match e {
            Event::Host(s) => Some(s),
            _ => None,
        })
        .await;
        let at = shared.position(Instant::now());
        eprintln!("first song after {:?}, at {at} ms", t0.elapsed());
        assert_eq!(shared.track.as_ref().map(|t| t.uri.as_str()), Some(A));
        assert!((42_000..43_500).contains(&at), "{at}");
        let arrived = wait_for(&host, "the guest", |e| match e {
            Event::Arrived(n) => Some(n),
            _ => None,
        })
        .await;
        assert_eq!(arrived, "Bo");
        let bo = wait_for(&host, "the guests", |e| match e {
            Event::Members(m) => m.first().map(|m| (m.no, m.may)),
            _ => None,
        })
        .await;
        assert_eq!(bo.1, May::default());
        // They compare what they heard: the guest's goes to the host under the name it has in the
        // Jam, the host's to the guest.
        let (mut host, mut guest) = (host, guest);
        guest.share_taste(crate::compare::Taste { name: "Someone else".into(), ..taste_of("Bo") });
        let (who, name, taste) = wait_for(&host, "the guest's stats", |e| match e {
            Event::Taste { who, name, taste: Some(t) } => Some((who, name, t)),
            _ => None,
        })
        .await;
        assert_eq!((who, name.as_str(), taste.name.as_str()), (bo.0, "Bo", "Bo"));
        host.share_taste(taste_of("Ada"));
        let (who, name) = wait_for(&guest, "the host's stats", |e| match e {
            Event::Taste { who, name, taste: Some(_) } => Some((who, name)),
            _ => None,
        })
        .await;
        assert_eq!((who, name.as_str()), (0, "Ada"));
        guest.ask(song(B, 1000), true);
        let (who, uri, next) = wait_for(&host, "the asked song", |e| match e {
            Event::Asked { name, track, next } => Some((name, track.uri, next)),
            _ => None,
        })
        .await;
        assert_eq!((who.as_str(), uri.as_str(), next), ("Bo", B, true));
        // The host lets the guest control the music, and no longer add songs.
        host.allow(bo.0, May { queue: false, control: true });
        wait_for(&guest, "the permission", |e| matches!(e, Event::Allowed(may) if may.control && !may.queue).then_some(())).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        guest.ask(song(B, 1000), false);
        guest.steer(Steer::Skip(1));
        let first = wait_for(&host, "the skip", |e| match e {
            Event::Asked { .. } => Some(false),
            Event::Steer { name, steer: Steer::Skip(1) } if name == "Bo" => Some(true),
            _ => None,
        })
        .await;
        assert!(first, "the song asked for went to the queue");
        // The host pauses, and the guest hears of it at once.
        let paused_at = Instant::now();
        *state.lock().unwrap() = Arc::new(PlayerState { now_playing: Some(song(A, 200_000)), paused: true, position_ms: 43_000, ..Default::default() });
        wait_for(&guest, "the pause", |e| matches!(e, Event::Host(s) if s.paused).then_some(())).await;
        eprintln!("pause heard after {:?}", paused_at.elapsed());
        assert!(paused_at.elapsed() < Duration::from_secs(2));
        drop(guest);
        // What they shared goes with them.
        let gone = wait_for(&host, "the guest's stats going", |e| match e {
            Event::Taste { who, taste: None, .. } => Some(who),
            _ => None,
        })
        .await;
        assert_eq!(gone, bo.0);
        let left = wait_for(&host, "the guest leaving", |e| match e {
            Event::Left(n) => Some(n),
            _ => None,
        })
        .await;
        assert_eq!(left, "Bo");
        // Another guest, who finds what the host shared, and the host ends the Jam.
        let other = Jam::join(&invite, "Cy", None).expect("an invite");
        wait_for(&other, "welcome", |e| matches!(e, Event::Joined { .. }).then_some(())).await;
        let (who, name) = wait_for(&other, "the stats kept for those who come in", |e| match e {
            Event::Taste { who, name, taste: Some(_) } => Some((who, name)),
            _ => None,
        })
        .await;
        assert_eq!((who, name.as_str()), (0, "Ada"));
        drop(host);
        let end = wait_for(&other, "the end", |e| match e {
            Event::Ended(end) => Some(end),
            _ => None,
        })
        .await;
        assert_eq!(end, End::HostEnded);
        // A code no one has.
        let nobody = Jam::join(&code(iroh::SecretKey::generate().public()), "Di", None).expect("an invite");
        let end = wait_for(&nobody, "giving up", |e| match e {
            Event::Ended(end) => Some(end),
            _ => None,
        })
        .await;
        assert_eq!(end, End::Unreachable);
        eprintln!("done after {:?}", t0.elapsed());
    }

    #[test]
    fn a_song_the_host_plays_again_starts_again() {
        let t0 = Instant::now();
        let mut f = Follower::default();
        f.step(&host_at(t0, A, 0, false), &Local::default(), t0);
        let t = t0 + Duration::from_secs(200);
        f.step(&host_at(t, A, 199_000, false), &local(A, 199_000), t);
        // It ended here and stopped, and the host has it on repeat.
        let t = t0 + Duration::from_secs(210);
        let stopped = Local { uri: Some(A.into()), position_ms: 200_000, ..Default::default() };
        let again = f.step(&host_at(t, A, 8_000, false), &stopped, t);
        assert!(matches!(again, Some(Action::Load { position_ms: 8_000, .. })), "{again:?}");
    }
}
