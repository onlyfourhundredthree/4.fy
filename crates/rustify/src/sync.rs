//! Stats sync: the devices signed in to one Spotify account share what each of them heard,
//! through the site of Fourify (`site/api/sync.js`), also while the others are off.
//!
//! Only the devices can read it. Each has a key pair of X25519 and a stream key of its own, which
//! encrypts what it sends: deflated JSON of plays, sealed with ChaCha20-Poly1305. It wraps that
//! key for every other device of the account, with a key that only the two of them can derive.
//! A device that joins gives its key to the others at once. It can read one of them once that one
//! has run Fourify after it joined, and from then on all it sends, whether it is on or not.
//!
//! What a device sends is what it keeps in `stats/`: what it played, and what Connect and
//! Spotify told it of. What comes from the others is added to the files here unless it is there
//! already ([`stats::same_synced`]), with their id in `via`. It is sent on only in a snapshot of
//! all a device has: for a device that joined, which may no longer get it from where it came, as
//! a phone that Fourify was put on anew; and when the chunks are many. Spotify tells the site who
//! the listener is once, when a device joins; the site keeps no token.
use crate::history;
use crate::stats::{self, Play};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use curve25519_dalek::montgomery::MontgomeryPoint;
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const SERVER: &str = "https://jam.4cord.com/api/sync";
/// How often the others are asked what they sent.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// Back in front, they are asked at once if the sync before is older than this.
const BACK: Duration = Duration::from_secs(60);
/// A play kept goes this long after, but never sooner than [`SPACE`] after the sync before.
const SOON: Duration = Duration::from_secs(90);
const SPACE: Duration = Duration::from_secs(5 * 60);
/// Plays in one chunk, at most.
const CHUNK: usize = 1000;
/// The longest chunk the site takes is 400 000 characters.
const LONGEST: usize = 380_000;
/// Chunks a device keeps on the site, after which it sends one snapshot of all in their place.
const COMPACT: u64 = 500;
/// The most a chunk opens up to.
const OPENED: u64 = 32 << 20;

// ---------------------------------------------------------------------------------------------
// Keys

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    SystemRandom::new().fill(&mut b).expect("the system gives random bytes");
    b
}
/// The public key of a secret one.
fn public(secret: &[u8; 32]) -> [u8; 32] {
    MontgomeryPoint::mul_base_clamped(*secret).to_bytes()
}
/// What the keys of two devices share. None for a public key that shares nothing: one of the few
/// points that would give every device the same.
fn shared(secret: &[u8; 32], other: &[u8; 32]) -> Option<[u8; 32]> {
    let s = MontgomeryPoint(*other).mul_clamped(*secret).to_bytes();
    (s != [0; 32]).then_some(s)
}
/// The key that the device of `from` wraps its stream key with for the device of `to`.
fn wrapping(shared: &[u8; 32], from: &[u8; 32], to: &[u8; 32]) -> LessSafeKey {
    let prk = ring::hkdf::Salt::new(ring::hkdf::HKDF_SHA256, b"fourify sync 1").extract(shared);
    let info = [b"wrap".as_slice(), from.as_slice(), to.as_slice()];
    let okm = prk.expand(&info, &CHACHA20_POLY1305).expect("a key is short enough");
    LessSafeKey::new(UnboundKey::from(okm))
}
/// `plain` sealed with `key`: a nonce of its own, then the ciphertext. The comparisons of
/// [`crate::compare`] are sealed so too.
pub(crate) fn seal(key: &LessSafeKey, aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let nonce = random::<12>();
    let mut out = plain.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad), &mut out).expect("short enough to seal");
    [&nonce[..], &out].concat()
}
pub(crate) fn open(key: &LessSafeKey, aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 12 + aead::MAX_TAG_LEN {
        return None;
    }
    let (nonce, rest) = sealed.split_at(12);
    let mut buf = rest.to_vec();
    let plain = key.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::from(aad), &mut buf).ok()?;
    Some(plain.to_vec())
}
const WRAP: &[u8] = b"fourify stream key";

/// The stream key of this device, wrapped for the device of `to`.
fn wrap(secret: &[u8; 32], to: &[u8; 32], stream: &[u8; 32]) -> Option<String> {
    let key = wrapping(&shared(secret, to)?, &public(secret), to);
    Some(B64.encode(seal(&key, WRAP, stream)))
}
/// The stream key of the device of `from`, as it wrapped it for this one.
fn unwrap(secret: &[u8; 32], from: &[u8; 32], wrapped: &str) -> Option<[u8; 32]> {
    let key = wrapping(&shared(secret, from)?, from, &public(secret));
    open(&key, WRAP, &B64.decode(wrapped).ok()?)?.try_into().ok()
}
pub(crate) fn stream_key(stream: &[u8; 32]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, stream).expect("32 bytes"))
}
/// Plays, as the device of `owner` sends them with its stream key.
fn seal_plays(stream: &[u8; 32], owner: &[u8; 32], plays: &[Play]) -> String {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&serde_json::to_vec(plays).expect("plays are JSON")).expect("in memory");
    let deflated = z.finish().expect("in memory");
    B64.encode(seal(&stream_key(stream), &[b"fourify plays".as_slice(), owner].concat(), &deflated))
}
fn open_plays(stream: &[u8; 32], owner: &[u8; 32], chunk: &str) -> Option<Vec<Play>> {
    let deflated = open(&stream_key(stream), &[b"fourify plays".as_slice(), owner].concat(), &B64.decode(chunk).ok()?)?;
    let mut json = Vec::new();
    flate2::read::DeflateDecoder::new(&deflated[..]).take(OPENED).read_to_end(&mut json).ok()?;
    serde_json::from_slice(&json).ok()
}
fn key32(s: &str) -> Option<[u8; 32]> {
    B64.decode(s).ok()?.try_into().ok()
}

// ---------------------------------------------------------------------------------------------
// What this device keeps

/// `sync.json`: the keys of this device, and how far it sent and read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Taken out of the sync on another device: it stays out until it joins again.
    removed: bool,
    /// The Spotify account it joined for.
    account: String,
    device: String,
    /// What the site knows it by.
    secret: String,
    key: String,
    stream: String,
    /// How far each month file was sent, by its name.
    sent: BTreeMap<String, Sent>,
    /// How far what each other device sent was read, by its id.
    read: BTreeMap<String, Pos>,
    /// Devices given the key of this one, which get what came here from the others too.
    relay: BTreeSet<String>,
    /// When it last went through, in milliseconds since 1970.
    synced: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Sent {
    at: u64,
    /// The bytes before `at`, in hex, which tell that the file was not written anew.
    tail: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Pos {
    gen: u64,
    next: u64,
}

fn load(file: &Path) -> State {
    fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn save(file: &Path, s: &State) -> Result<(), Fail> {
    let part = file.with_extension("json.part");
    let write = || -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?
        }
        fs::write(&part, serde_json::to_vec_pretty(s)?)?;
        fs::rename(&part, file)
    };
    write().map_err(|_| Fail::Disk)
}

fn tail(bytes: &[u8], at: usize) -> String {
    data_encoding::HEXLOWER.encode(&bytes[at.saturating_sub(16)..at])
}
fn month_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().filter_map(|e| Some(e.ok()?.path())).filter(|p| history::is_month_file(p)).collect();
    files.sort();
    files
}
/// The plays of a month file from `from` up to its last whole line, and where that line ends.
fn plays_from(bytes: &[u8], from: usize) -> (Vec<Play>, Sent) {
    let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let from = from.min(end);
    let plays = bytes[from..end].split(|&b| b == b'\n').filter_map(|l| serde_json::from_slice::<Play>(l.trim_ascii()).ok()).collect();
    (plays, Sent { at: end as u64, tail: tail(bytes, end) })
}
/// [`plays_from`], of the plays heard here: those that came from the sync are read past.
fn own_plays(bytes: &[u8], from: usize) -> (Vec<Play>, Sent) {
    let (mut plays, to) = plays_from(bytes, from);
    plays.retain(|p| p.via.is_empty());
    (plays, to)
}
/// Whether the month files in `dir` have a play that came from another device than one of `to`:
/// what that one may not get from where it came.
fn kept_for(dir: &Path, to: &BTreeSet<String>) -> bool {
    month_files(dir).iter().filter_map(|f| fs::read(f).ok()).any(|bytes| plays_from(&bytes, 0).0.iter().any(|p| !p.via.is_empty() && to.iter().any(|t| *t != p.via)))
}
/// The plays of the month files in `dir` that were not sent yet, file by file. A file written
/// anew since is sent again whole; the other devices know what they have.
fn unsent(dir: &Path, sent: &BTreeMap<String, Sent>) -> Vec<(String, Vec<Play>, Sent)> {
    let mut out = Vec::new();
    for path in month_files(dir) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
        let had = sent.get(&name);
        if had.is_some_and(|s| fs::metadata(&path).is_ok_and(|m| m.len() == s.at)) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        let still = |s: &&Sent| {
            let at = s.at as usize;
            at <= bytes.len() && (at == 0 || bytes[at - 1] == b'\n') && tail(&bytes, at) == s.tail
        };
        let from = had.filter(still).map_or(0, |s| s.at as usize);
        let (plays, to) = own_plays(&bytes, from);
        if had != Some(&to) {
            out.push((name, plays, to))
        }
    }
    out
}
/// The plays as the others get them: those heard here by the name of this device.
fn as_sent(plays: &[Play], label: &str) -> Vec<Play> {
    plays.iter().map(|p| Play { device: if p.device.is_empty() { label.to_owned() } else { p.device.clone() }, via: String::new(), ..p.clone() }).collect()
}
/// Chunks of plays the site takes, each as long as it may be.
fn chunks(stream: &[u8; 32], owner: &[u8; 32], plays: &[Play]) -> Vec<String> {
    let mut out = Vec::new();
    for piece in plays.chunks(CHUNK) {
        let c = seal_plays(stream, owner, piece);
        if c.len() <= LONGEST || piece.len() == 1 {
            out.push(c)
        } else {
            let (a, b) = piece.split_at(piece.len() / 2);
            out.extend(chunks(stream, owner, a));
            out.extend(chunks(stream, owner, b));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The site

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// The site answered with this status and error.
    Said(u16, String),
    /// It could not be reached, or what it said does not read.
    Unreachable,
    /// Spotify gave no token to join with, or did not tell the site whose it is.
    Spotify,
    /// The files of this device could not be written.
    Disk,
}
/// The site, or what the tests have in its place.
pub trait Server {
    fn call(&self, op: &str, auth: &str, body: Value) -> Result<Value, Fail>;
}
struct Site {
    http: reqwest::blocking::Client,
    url: String,
}
impl Server for Site {
    fn call(&self, op: &str, auth: &str, mut body: Value) -> Result<Value, Fail> {
        body["op"] = op.into();
        let resp = self.http.post(&self.url).header("Authorization", format!("Bearer {auth}")).json(&body).send().map_err(|_| Fail::Unreachable)?;
        let status = resp.status().as_u16();
        let v: Value = resp.json().map_err(|_| Fail::Unreachable)?;
        if (200..300).contains(&status) {
            Ok(v)
        } else {
            Err(Fail::Said(status, v["error"].as_str().unwrap_or_default().to_owned()))
        }
    }
}

/// A device of the account, as Settings shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub kind: String,
    /// This one.
    pub here: bool,
    /// Its plays can be read here: it ran Fourify since this one joined.
    pub shares: bool,
    /// When it was last in touch, in milliseconds since 1970.
    pub seen: u64,
}
struct Peer {
    id: String,
    key: [u8; 32],
    kind: String,
    gen: u64,
    len: u64,
    seen: u64,
}

/// What the kind of this device is, for the site.
pub fn kind() -> &'static str {
    if cfg!(target_os = "android") {
        "android"
    } else if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else {
        "linux"
    }
}
/// The name of a kind of device, in English.
pub fn kind_name(kind: &str) -> &'static str {
    match kind {
        "windows" => "Windows computer",
        "android" => "Android phone",
        "macos" => "Mac",
        "linux" => "Linux computer",
        "ios" => "iPhone",
        _ => "Device",
    }
}
/// The device of the plays it heard itself, when they come here.
fn label(kind: &str) -> String {
    let name = match kind {
        "windows" => "Windows",
        "android" => "Android",
        "macos" => "Mac",
        "linux" => "Linux",
        "ios" => "iOS",
        _ => "?",
    };
    format!("Fourify ({name})")
}

/// Where a sync of this device reads and writes.
pub struct Here<'a> {
    pub stats: &'a Path,
    pub file: &'a Path,
    pub account: &'a str,
    pub kind: &'a str,
    pub compact: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Removed,
    /// The account has as many devices as the site keeps.
    Full,
    /// How many plays came, and how many went.
    Synced { got: usize, sent: usize },
}

/// One sync: joins when this device has not, gives its key to new devices, reads what the others
/// sent since, and sends what was heard here. Each step is kept as it is done, so one that
/// breaks off goes on from there the next time. `token` is the access token of Spotify, only
/// asked for to join; `remove` are devices to take out of the sync first.
pub fn cycle(server: &dyn Server, here: &Here, token: &mut dyn FnMut() -> Option<String>, remove: &[String], devices: &mut Vec<Device>) -> Result<Done, Fail> {
    let mut st = load(here.file);
    if st.removed {
        return Ok(Done::Removed);
    }
    let keys = (key32(&st.key), key32(&st.stream));
    let (secret, stream) = match keys {
        (Some(k), Some(s)) if st.account == here.account && !st.device.is_empty() && !st.secret.is_empty() => (k, s),
        _ => {
            let (secret, stream) = (random::<32>(), random::<32>());
            let token = token().ok_or(Fail::Spotify)?;
            let v = match server.call("join", &token, json!({ "key": B64.encode(public(&secret)), "kind": here.kind })) {
                Err(Fail::Said(409, _)) => return Ok(Done::Full),
                Err(Fail::Said(403 | 502, e)) if e == "spotify" => return Err(Fail::Spotify),
                r => r?,
            };
            let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned).ok_or(Fail::Unreachable);
            st = State { account: here.account.to_owned(), device: text("device")?, secret: text("secret")?, key: B64.encode(secret), stream: B64.encode(stream), ..Default::default() };
            save(here.file, &st)?;
            (secret, stream)
        }
    };
    let mine = public(&secret);
    let auth = st.secret.clone();
    for id in remove.iter().filter(|id| **id != st.device) {
        match server.call("remove", &auth, json!({ "device": id })) {
            Ok(_) | Err(Fail::Said(404, _)) => {}
            Err(e) => return Err(e),
        }
    }
    let v = match server.call("state", &auth, json!({})) {
        Err(Fail::Said(401, _)) => {
            save(here.file, &State { removed: true, account: st.account, ..Default::default() })?;
            devices.clear();
            return Ok(Done::Removed);
        }
        r => r?,
    };
    let peers: Vec<Peer> = v["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            Some(Peer {
                id: d["id"].as_str()?.to_owned(),
                key: key32(d["key"].as_str()?)?,
                kind: d["kind"].as_str().unwrap_or_default().to_owned(),
                gen: d["gen"].as_u64().unwrap_or(0),
                len: d["len"].as_u64().unwrap_or(0),
                seen: d["seen"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    let given: BTreeMap<String, String> = v["keys"].as_object().into_iter().flatten().filter_map(|(k, w)| Some((k.clone(), w.as_str()?.to_owned()))).collect();
    let wrapped: BTreeSet<&str> = v["wrapped"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    *devices = peers
        .iter()
        .map(|p| Device { id: p.id.clone(), kind: p.kind.clone(), here: p.id == st.device, shares: p.id == st.device || given.contains_key(&p.id), seen: p.seen })
        .collect();

    // The key of this device for those that do not have it yet.
    let gives: serde_json::Map<String, Value> =
        peers.iter().filter(|p| p.id != st.device && !wrapped.contains(p.id.as_str())).filter_map(|p| Some((p.id.clone(), wrap(&secret, &p.key, &stream)?.into()))).collect();
    if !gives.is_empty() {
        server.call("wrap", &auth, json!({ "keys": gives }))?;
        st.relay.extend(gives.keys().cloned());
        save(here.file, &st)?;
    }

    // What the others sent since.
    let mut got = 0;
    for p in peers.iter().filter(|p| p.id != st.device) {
        let Some(theirs) = given.get(&p.id).and_then(|w| unwrap(&secret, &p.key, w)) else { continue };
        let mut at = st.read.get(&p.id).copied().filter(|a| a.gen == p.gen).unwrap_or(Pos { gen: p.gen, next: 0 });
        let mut len = p.len;
        while at.next < len {
            let v = server.call("pull", &auth, json!({ "from": p.id, "gen": at.gen, "start": at.next }))?;
            let (gen, start) = (v["gen"].as_u64().unwrap_or(0), v["start"].as_u64().unwrap_or(0));
            len = v["len"].as_u64().unwrap_or(0);
            let list = v["chunks"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                break;
            }
            // Chunk by chunk, each against the days it has: a snapshot may have years of them.
            for mut plays in list.iter().filter_map(|c| open_plays(&theirs, &p.key, c.as_str()?)) {
                for q in &mut plays {
                    q.via.clone_from(&p.id);
                    if q.device.is_empty() {
                        q.device = label(&p.kind)
                    }
                }
                got += history::record_new(here.stats, &plays, stats::same_synced).map_err(|_| Fail::Disk)?;
            }
            at = Pos { gen, next: start + list.len() as u64 };
            st.read.insert(p.id.clone(), at);
            save(here.file, &st)?;
        }
    }
    st.read.retain(|id, _| peers.iter().any(|p| p.id == *id));
    st.relay.retain(|id| peers.iter().any(|p| p.id == *id));

    // What was heard here since.
    let me = peers.iter().find(|p| p.id == st.device);
    let label = label(here.kind);
    let mut sent = 0;
    let mut compact = me.is_some_and(|p| p.len >= here.compact);
    // A device given the key gets all that came here too, in one snapshot: the one it came from
    // may never run Fourify again, as a phone that Fourify was taken off.
    if !compact && !st.relay.is_empty() {
        compact = kept_for(here.stats, &st.relay);
        if !compact {
            st.relay.clear();
            save(here.file, &st)?;
        }
    }
    if !compact {
        'files: for (name, plays, to) in unsent(here.stats, &st.sent) {
            for c in chunks(&stream, &mine, &as_sent(&plays, &label)) {
                match server.call("push", &auth, json!({ "chunk": c })) {
                    Ok(_) => {}
                    // Kept too much: all of it once, in place of the chunks there.
                    Err(Fail::Said(413, _)) => {
                        compact = true;
                        break 'files;
                    }
                    Err(e) => return Err(e),
                }
            }
            sent += plays.len();
            st.sent.insert(name, to);
            save(here.file, &st)?;
        }
    }
    if compact {
        sent = snapshot(server, &auth, here, &mut st, &stream, &mine, &label)?;
    }
    st.synced = crate::session::now_ms();
    save(here.file, &st)?;
    Ok(Done::Synced { got, sent })
}

/// Sends all the stats here have, what came from the others too, in place of all sent before.
/// When the site keeps less than all, it is what was heard here. Returns how many plays went.
fn snapshot(server: &dyn Server, auth: &str, here: &Here, st: &mut State, stream: &[u8; 32], mine: &[u8; 32], label: &str) -> Result<usize, Fail> {
    let mut all = Vec::new();
    let mut sent = BTreeMap::new();
    for path in month_files(here.stats) {
        let (Some(name), Ok(bytes)) = (path.file_name().and_then(|n| n.to_str()), fs::read(&path)) else { continue };
        let (plays, to) = plays_from(&bytes, 0);
        all.extend(plays);
        sent.insert(name.to_owned(), to);
    }
    let send = |plays: &[Play]| -> Result<(), Fail> {
        for (i, c) in chunks(stream, mine, &as_sent(plays, label)).into_iter().enumerate() {
            server.call("push", auth, json!({ "chunk": c, "stage": true, "first": i == 0 }))?;
        }
        server.call("commit", auth, json!({})).map(drop)
    };
    match send(&all) {
        Err(Fail::Said(413, _)) if all.iter().any(|p| !p.via.is_empty()) => {
            all.retain(|p| p.via.is_empty());
            // With none, what was sent before stays: the half sent goes away by itself.
            if !all.is_empty() {
                send(&all)?
            }
        }
        r => r?,
    }
    st.sent = sent;
    st.relay.clear();
    save(here.file, st)?;
    Ok(all.len())
}

// ---------------------------------------------------------------------------------------------
// While Fourify runs

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Starting,
    Working,
    Synced,
    Removed,
    Full,
    /// The site has no storage yet.
    Unready,
    Unreachable,
    /// Spotify did not tell the site whose this device is: [`Fail::Spotify`].
    Spotify,
}
/// What Settings shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub phase: Phase,
    /// When it last went through, in milliseconds since 1970.
    pub synced: u64,
    pub devices: Vec<Device>,
}

static STATUS: Mutex<Status> = Mutex::new(Status { phase: Phase::Starting, synced: 0, devices: Vec::new() });
/// Grows with each sign-in, whose sync takes the place of the one before.
static RUN: AtomicU64 = AtomicU64::new(0);
static WAKE: Mutex<Wake> = Mutex::new(Wake { kick: false, soon: None, remove: Vec::new(), last: None });
static WOKEN: Condvar = Condvar::new();
struct Wake {
    /// Now.
    kick: bool,
    /// A play was kept: soon.
    soon: Option<Instant>,
    remove: Vec<String>,
    /// When the last sync began.
    last: Option<Instant>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn file() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("fourify-test-sync-{}.json", std::process::id()));
    }
    rustify_core::user_data::data_dir().join("sync.json")
}
fn kick() {
    lock(&WAKE).kick = true;
    WOKEN.notify_all()
}

/// How the sync stands. Every device takes part: it can't be turned off.
pub fn status() -> Status {
    lock(&STATUS).clone()
}
/// Joins again after it was taken out of the sync on another device.
pub fn join_again() {
    let f = file();
    if save(&f, &State::default()).is_ok() {
        lock(&STATUS).phase = Phase::Working;
        kick()
    }
}
/// Takes another device out of the sync.
pub fn remove(id: &str) {
    lock(&STATUS).devices.retain(|d| d.id != id);
    lock(&WAKE).remove.push(id.to_owned());
    kick()
}
/// The window is in front again: what the others sent while it was away is asked for now, unless
/// a sync began only a moment ago.
pub fn back() {
    let mut w = lock(&WAKE);
    if asks_back(w.last, Instant::now()) {
        w.kick = true;
        WOKEN.notify_all()
    }
}
/// Before the first sync of a sign-in there is nothing to ask again: that one comes by itself.
fn asks_back(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|last| now.saturating_duration_since(last) >= BACK)
}
/// A play was kept: the others get it in a little while.
pub fn soon() {
    let mut w = lock(&WAKE);
    if w.soon.is_none() {
        w.soon = Some(Instant::now() + SOON);
        WOKEN.notify_all()
    }
}

/// Waits until `until`, or until something asks for a sync sooner. False when another sign-in
/// took the place of this one.
fn wait(me: u64, until: Instant, last: Instant) -> bool {
    let mut w = lock(&WAKE);
    loop {
        if RUN.load(Ordering::Relaxed) != me {
            return false;
        }
        if w.kick {
            w.kick = false;
            return true;
        }
        let now = Instant::now();
        let due = w.soon.map_or(until, |s| until.min(s.max(last + SPACE)));
        if now >= due {
            w.soon = None;
            return true;
        }
        w = WOKEN.wait_timeout(w, due - now).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// Syncs the stats of `account` on a thread of its own while Fourify runs, the first time a
/// little after it starts. The sync of a new sign-in takes the place of the one before.
pub fn start(api: rustify_core::client::ApiClient, account: String) {
    if cfg!(test) || account.is_empty() {
        return;
    }
    let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
    let me = RUN.fetch_add(1, Ordering::Relaxed) + 1;
    WOKEN.notify_all();
    let _ = std::thread::Builder::new().name("Sync".into()).spawn(move || {
        let Ok(http) = crate::updater::http_client(40) else { return };
        let server = Site { http, url: SERVER.into() };
        let (stats, file) = (stats::folder(), file());
        let mut token = || rt.block_on(async { tokio::time::timeout(Duration::from_secs(20), api.access_token()).await.ok()?.ok() });
        let mut failed = 0u32;
        let mut last = Instant::now();
        if !wait(me, last + Duration::from_secs(15), last) {
            return;
        }
        loop {
            last = Instant::now();
            let remove = {
                let mut w = lock(&WAKE);
                w.last = Some(last);
                std::mem::take(&mut w.remove)
            };
            let mut devices = lock(&STATUS).devices.clone();
            lock(&STATUS).phase = Phase::Working;
            crate::tray::wake();
            let here = Here { stats: &stats, file: &file, account: &account, kind: kind(), compact: COMPACT };
            let done = cycle(&server, &here, &mut token, &remove, &mut devices);
            let (phase, next) = match &done {
                Ok(Done::Synced { .. }) => (Phase::Synced, EVERY),
                Ok(Done::Removed) => (Phase::Removed, Duration::from_secs(3600)),
                Ok(Done::Full) => (Phase::Full, Duration::from_secs(3600)),
                Err(Fail::Said(503, _)) => (Phase::Unready, Duration::from_secs(30 * 60)),
                // Again a little later each time: 2, 4, 8 and then every 30 minutes.
                Err(e) => {
                    let phase = if *e == Fail::Spotify { Phase::Spotify } else { Phase::Unreachable };
                    (phase, Duration::from_secs((120u64 << failed.min(4)).min(30 * 60)))
                }
            };
            failed = if done.is_ok() { 0 } else { failed + 1 };
            if done.is_err() {
                // What was asked for is asked again.
                lock(&WAKE).remove.extend(remove);
            }
            {
                let mut s = lock(&STATUS);
                s.phase = phase;
                s.devices = devices;
                s.synced = load(&file).synced;
            }
            crate::tray::wake();
            if !wait(me, Instant::now() + next, last) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::ArtistRef;
    use std::cell::RefCell;
    use std::collections::HashMap;

    fn play(uri: &str, at: u64, ms: u64, device: &str) -> Play {
        let artists = vec![ArtistRef { uri: String::new(), name: "Ada".into() }];
        Play { at, ms, tz: 180, uri: uri.into(), title: uri.rsplit(':').next().unwrap_or_default().into(), artists, device: device.into(), ..Default::default() }
    }
    const T: u64 = 1_798_000_000_000;

    #[test]
    fn back_in_front_the_others_are_asked_at_once_unless_that_was_a_moment_ago() {
        let then = Instant::now();
        assert!(!asks_back(None, then + Duration::from_secs(3600)), "no sync yet: the first comes by itself");
        assert!(!asks_back(Some(then), then + Duration::from_secs(20)));
        assert!(asks_back(Some(then), then + BACK));
        assert!(asks_back(Some(then), then + EVERY));
        assert!(!asks_back(Some(then + BACK), then), "a clock that went back");
    }

    #[test]
    fn a_wrapped_key_opens_only_on_the_device_it_was_wrapped_for() {
        let (a, b, c) = (random::<32>(), random::<32>(), random::<32>());
        let stream = random::<32>();
        let w = wrap(&a, &public(&b), &stream).unwrap();
        assert_eq!(unwrap(&b, &public(&a), &w), Some(stream));
        assert_eq!(unwrap(&c, &public(&a), &w), None, "a third device");
        assert_eq!(unwrap(&b, &public(&c), &w), None, "said to be of another device");
        let mut bad = B64.decode(&w).unwrap();
        bad[20] ^= 1;
        assert_eq!(unwrap(&b, &public(&a), &B64.encode(bad)), None, "changed on the way");
        assert_eq!(wrap(&a, &[0; 32], &stream), None, "a key that shares nothing");
    }

    #[test]
    fn plays_open_with_the_key_and_the_device_that_sent_them() {
        let (stream, owner, other) = (random::<32>(), public(&random::<32>()), public(&random::<32>()));
        let plays = vec![play("spotify:track:a", T, 200_000, ""), play("spotify:track:b", T + 300_000, 40_000, "Pixel")];
        let c = seal_plays(&stream, &owner, &plays);
        assert_eq!(open_plays(&stream, &owner, &c), Some(plays));
        assert_eq!(open_plays(&stream, &other, &c), None, "moved to another device");
        assert_eq!(open_plays(&random::<32>(), &owner, &c), None);
        let many: Vec<Play> = (0..2500).map(|i| play(&format!("spotify:track:{i}"), T + i * 1000, 30_000, "")).collect();
        let cs = chunks(&stream, &owner, &many);
        assert_eq!(cs.len(), 3);
        assert_eq!(cs.iter().filter_map(|c| open_plays(&stream, &owner, c)).flatten().count(), 2500);
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fourify-sync-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn append(dir: &Path, p: &Play) {
        stats::keep(dir, p).unwrap()
    }
    fn uris(plays: &[Play]) -> Vec<&str> {
        plays.iter().map(|p| p.uri.as_str()).collect()
    }

    #[test]
    fn what_was_sent_is_not_sent_again_nor_what_came_from_the_sync() {
        let dir = temp("unsent");
        append(&dir, &play("spotify:track:a", T, 200_000, ""));
        append(&dir, &Play { via: "0a0a0a0a0a0a0a0a0a".into(), ..play("spotify:track:b", T + 300_000, 200_000, "Fourify (Android)") });
        append(&dir, &play("spotify:track:c", T + 600_000, 200_000, "Pixel"));
        let mut sent = BTreeMap::new();
        let first = unsent(&dir, &sent);
        assert_eq!(first.len(), 1);
        assert_eq!(uris(&first[0].1), ["spotify:track:a", "spotify:track:c"]);
        sent.insert(first[0].0.clone(), first[0].2.clone());
        assert!(unsent(&dir, &sent).is_empty(), "nothing new");
        append(&dir, &play("spotify:track:d", T + 900_000, 200_000, ""));
        assert_eq!(uris(&unsent(&dir, &sent)[0].1), ["spotify:track:d"]);
        // Written anew, as when the plays of songs on repeat were split into their turns: all of
        // it again.
        let file = dir.join(&first[0].0);
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, format!("{}\n{text}", text.lines().next().unwrap())).unwrap();
        assert_eq!(uris(&unsent(&dir, &sent)[0].1), ["spotify:track:a", "spotify:track:a", "spotify:track:c", "spotify:track:d"]);
        let _ = fs::remove_dir_all(dir);
    }

    /// The site, as `site/api/sync.js` answers, in memory.
    #[derive(Default)]
    struct Fake {
        db: RefCell<FakeDb>,
    }
    #[derive(Default)]
    struct FakeDb {
        next: u32,
        /// Secret: (account, device).
        auth: HashMap<String, (String, String)>,
        /// Account: device: (key, kind).
        devices: HashMap<String, BTreeMap<String, (String, String)>>,
        /// (account, from, to): wrapped key.
        wraps: BTreeMap<(String, String, String), String>,
        /// (account, device): (generation, chunks, staged).
        logs: HashMap<(String, String), (u64, Vec<String>, Vec<String>)>,
        /// The most chunks a snapshot may have, as the site keeps so many bytes; none when 0.
        staged: usize,
        calls: Vec<String>,
    }
    impl Server for Fake {
        fn call(&self, op: &str, auth: &str, body: Value) -> Result<Value, Fail> {
            let mut db = self.db.borrow_mut();
            db.calls.push(op.to_owned());
            if op == "join" {
                let account = auth.strip_prefix("account:").ok_or(Fail::Said(403, "spotify".into()))?.to_owned();
                if db.devices.get(&account).is_some_and(|d| d.len() >= 8) {
                    return Err(Fail::Said(409, "full".into()));
                }
                db.next += 1;
                let (device, secret) = (format!("{:018x}", db.next), format!("secret-{}", db.next));
                let entry = (body["key"].as_str().unwrap().to_owned(), body["kind"].as_str().unwrap().to_owned());
                db.devices.entry(account.clone()).or_default().insert(device.clone(), entry);
                db.auth.insert(secret.clone(), (account, device.clone()));
                return Ok(json!({ "device": device, "secret": secret }));
            }
            let (u, d) = db.auth.get(auth).cloned().ok_or(Fail::Said(401, "unknown".into()))?;
            let log = |db: &FakeDb, id: &str| db.logs.get(&(u.clone(), id.to_owned())).cloned().unwrap_or_default();
            match op {
                "state" => {
                    let all = db.devices.get(&u).cloned().unwrap_or_default();
                    let devices: Vec<Value> = all
                        .iter()
                        .map(|(id, (key, kind))| {
                            let (gen, chunks, _) = log(&db, id);
                            json!({ "id": id, "key": key, "kind": kind, "gen": gen, "len": chunks.len(), "seen": 1 })
                        })
                        .collect();
                    let keys: serde_json::Map<String, Value> = db.wraps.iter().filter(|((a, _, to), _)| *a == u && *to == d).map(|((_, from, _), w)| (from.clone(), w.clone().into())).collect();
                    let wrapped: Vec<&String> = db.wraps.keys().filter(|(a, from, _)| *a == u && *from == d).map(|(_, _, to)| to).collect();
                    Ok(json!({ "me": d, "devices": devices, "keys": keys, "wrapped": wrapped }))
                }
                "wrap" => {
                    for (to, w) in body["keys"].as_object().unwrap() {
                        assert!(db.devices[&u].contains_key(to));
                        db.wraps.insert((u.clone(), d.clone(), to.clone()), w.as_str().unwrap().to_owned());
                    }
                    Ok(json!({ "ok": true }))
                }
                "push" => {
                    let c = body["chunk"].as_str().unwrap().to_owned();
                    assert!(c.len() <= 400_000);
                    let most = db.staged;
                    let l = db.logs.entry((u, d)).or_default();
                    if body["stage"] == true {
                        if body["first"] == true {
                            l.2.clear()
                        }
                        if most > 0 && l.2.len() >= most {
                            return Err(Fail::Said(413, "quota".into()));
                        }
                        l.2.push(c)
                    } else {
                        l.1.push(c)
                    }
                    Ok(json!({ "gen": l.0, "len": l.1.len() }))
                }
                "commit" => {
                    let l = db.logs.entry((u, d)).or_default();
                    l.1 = std::mem::take(&mut l.2);
                    l.0 += 1;
                    Ok(json!({ "gen": l.0, "len": l.1.len() }))
                }
                "pull" => {
                    let (gen, chunks, _) = log(&db, body["from"].as_str().unwrap());
                    let start = if body["gen"].as_u64() == Some(gen) { body["start"].as_u64().unwrap().min(chunks.len() as u64) } else { 0 };
                    // Two at a time, to read in more than one go.
                    let part: Vec<&String> = chunks.iter().skip(start as usize).take(2).collect();
                    Ok(json!({ "gen": gen, "start": start, "len": chunks.len(), "chunks": part }))
                }
                "remove" => {
                    let id = body["device"].as_str().unwrap().to_owned();
                    db.devices.get_mut(&u).unwrap().remove(&id);
                    db.auth.retain(|_, (a, dev)| !(*a == u && *dev == id));
                    db.wraps.retain(|(a, from, to), _| !(*a == u && (*from == id || *to == id)));
                    db.logs.remove(&(u, id));
                    Ok(json!({ "ok": true }))
                }
                _ => Err(Fail::Said(400, "op".into())),
            }
        }
    }

    struct Dev {
        stats: PathBuf,
        file: PathBuf,
        kind: &'static str,
        devices: Vec<Device>,
    }
    impl Dev {
        fn new(name: &str, kind: &'static str) -> Self {
            let dir = temp(name);
            Self { stats: dir.join("stats"), file: dir.join("sync.json"), kind, devices: Vec::new() }
        }
        fn sync_with(&mut self, server: &dyn Server, account: &str, remove: &[String], compact: u64) -> Result<Done, Fail> {
            let here = Here { stats: &self.stats, file: &self.file, account, kind: self.kind, compact };
            let token = format!("account:{account}");
            cycle(server, &here, &mut || Some(token.clone()), remove, &mut self.devices)
        }
        fn sync(&mut self, server: &dyn Server) -> Done {
            self.sync_with(server, "ada", &[], COMPACT).unwrap()
        }
        fn plays(&self) -> Vec<Play> {
            let day = (T / stats::DAY as u64) as i64;
            let mut all = stats::plays(&self.stats, day - 40, day + 40);
            all.sort_by_key(|p| p.at);
            all
        }
        fn id(&self) -> String {
            load(&self.file).device
        }
    }

    #[test]
    fn all_that_is_known_of_a_play_goes_with_it_but_not_what_was_skipped() {
        let site = Fake::default();
        let (mut pc, mut phone) = (Dev::new("pc-all", "windows"), Dev::new("phone-all", "android"));
        let heard = Play {
            length: 210_000,
            from: "spotify:playlist:p".into(),
            from_name: "Road trip".into(),
            source: "autoplay".into(),
            shuffle: true,
            jam: true,
            ending: stats::Ending::Skip,
            ..play("spotify:track:a", T, 200_000, "")
        };
        append(&pc.stats, &heard);
        fs::write(pc.stats.join("skips-2026-12.jsonl"), format!("{}\n", serde_json::to_string(&play("spotify:track:b", T, 9_000, "")).unwrap())).unwrap();
        for _ in 0..2 {
            pc.sync(&site);
            phone.sync(&site);
        }
        assert_eq!(phone.plays(), [Play { device: "Fourify (Windows)".into(), via: pc.id(), ..heard }]);
        let _ = [&pc.stats, &phone.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }

    #[test]
    fn two_devices_share_their_plays_and_go_on_while_the_other_is_off() {
        let site = Fake::default();
        let (mut pc, mut phone) = (Dev::new("pc", "windows"), Dev::new("phone", "android"));
        append(&pc.stats, &play("spotify:track:pc1", T, 200_000, ""));
        // The computer heard through Connect what the phone played.
        append(&pc.stats, &play("spotify:track:ph1", T + 1_000_000, 180_000, "Pixel"));
        append(&phone.stats, &play("spotify:track:ph1", T + 1_000_400, 179_000, ""));
        append(&phone.stats, &play("spotify:track:ph2", T + 2_000_000, 150_000, ""));
        // Spotify told the phone later of what the computer played, its time about right.
        append(&phone.stats, &Play { at: T - 20_000, ms: 240_000, ..play("spotify:track:pc1", 0, 0, "Spotify") });

        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 2 });
        // The phone joins later. The computer did not give it its key yet.
        assert_eq!(phone.sync(&site), Done::Synced { got: 0, sent: 3 });
        assert!(phone.devices.iter().any(|d| !d.here && !d.shares), "it waits for the computer");
        // The computer runs again: it gives its key, and reads the plays of the phone.
        assert_eq!(pc.sync(&site), Done::Synced { got: 1, sent: 0 });
        assert_eq!(uris(&pc.plays()), ["spotify:track:pc1", "spotify:track:ph1", "spotify:track:ph2"], "the play heard through Connect stays once");
        let came = pc.plays().into_iter().find(|p| p.uri.ends_with("ph2")).unwrap();
        assert_eq!((came.via, came.device.as_str()), (phone.id(), "Fourify (Android)"));
        assert_eq!(phone.sync(&site), Done::Synced { got: 0, sent: 0 }, "what it knew of already is not kept twice");
        assert!(phone.devices.iter().all(|d| d.shares));

        // The phone is off now. The computer goes on, and sends nothing that came from the phone.
        append(&pc.stats, &play("spotify:track:pc2", T + 3_000_000, 200_000, ""));
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 1 });
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 0 });
        // Back on, the phone has it.
        assert_eq!(phone.sync(&site), Done::Synced { got: 1, sent: 0 });
        assert_eq!(uris(&phone.plays()), ["spotify:track:pc1", "spotify:track:ph1", "spotify:track:ph2", "spotify:track:pc2"]);
        let _ = [&pc.stats, &phone.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }

    #[test]
    fn a_snapshot_takes_the_place_of_the_chunks_and_the_others_keep_nothing_twice() {
        let site = Fake::default();
        let (mut pc, mut phone) = (Dev::new("snap-pc", "windows"), Dev::new("snap-phone", "android"));
        pc.sync(&site);
        phone.sync(&site);
        pc.sync(&site);
        let pid = phone.id();
        let mut heard = |i: u64| {
            append(&phone.stats, &play(&format!("spotify:track:{i}"), T + i * 1_000_000, 200_000, ""));
            phone.sync_with(&site, "ada", &[], 3).unwrap()
        };
        heard(0);
        heard(1);
        assert_eq!(pc.sync(&site), Done::Synced { got: 2, sent: 0 });
        heard(2);
        // Three chunks: the fourth play goes with all the others in one snapshot.
        assert_eq!(heard(3), Done::Synced { got: 0, sent: 4 });
        let log = |site: &Fake, id: String| site.db.borrow().logs[&("ada".into(), id)].clone();
        assert_eq!((log(&site, pid.clone()).0, log(&site, pid).1.len()), (1, 1));
        assert_eq!(pc.sync(&site), Done::Synced { got: 2, sent: 0 }, "read anew, without the two it had");
        heard(4);
        assert_eq!(pc.sync(&site), Done::Synced { got: 1, sent: 0 });
        assert_eq!(pc.plays().len(), 5);
        let _ = [&pc.stats, &phone.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }

    #[test]
    fn a_phone_that_fourify_was_put_on_anew_gets_what_the_old_one_sent_from_the_others() {
        let site = Fake::default();
        let (mut pc, mut old) = (Dev::new("anew-pc", "windows"), Dev::new("anew-old", "android"));
        append(&pc.stats, &play("spotify:track:pc1", T, 200_000, ""));
        append(&old.stats, &play("spotify:track:ph1", T + 1_000_000, 200_000, ""));
        pc.sync(&site);
        old.sync(&site);
        // Only what the phone sent itself came: it needs none of it back.
        assert_eq!(pc.sync(&site), Done::Synced { got: 1, sent: 0 });
        assert_eq!(old.sync(&site), Done::Synced { got: 1, sent: 0 });

        // Fourify is taken off the phone and put on again: a device that has nothing.
        let mut new = Dev::new("anew-new", "android");
        assert_eq!(new.sync(&site), Done::Synced { got: 0, sent: 0 });
        // The computer gives it its key, and with it all it has, that of the old phone too.
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 2 });
        assert_eq!(new.sync(&site), Done::Synced { got: 2, sent: 0 });
        assert_eq!(uris(&new.plays()), ["spotify:track:pc1", "spotify:track:ph1"]);
        let came = new.plays().into_iter().find(|p| p.uri.ends_with("ph1")).unwrap();
        assert_eq!((came.via, came.device.as_str()), (pc.id(), "Fourify (Android)"));
        // Once: the next sync sends nothing again.
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 0 });
        // Were the old phone still on, it would do as the computer did, and nothing is kept twice.
        assert_eq!(old.sync(&site), Done::Synced { got: 0, sent: 2 });
        assert_eq!(new.sync(&site), Done::Synced { got: 0, sent: 0 });
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 0 });

        // The old phone may be taken out: what it heard stays.
        pc.sync_with(&site, "ada", &[old.id()], COMPACT).unwrap();
        append(&new.stats, &play("spotify:track:ph2", T + 2_000_000, 200_000, ""));
        assert_eq!(new.sync(&site), Done::Synced { got: 0, sent: 1 });
        assert_eq!(pc.sync(&site), Done::Synced { got: 1, sent: 0 });
        assert_eq!(uris(&pc.plays()), ["spotify:track:pc1", "spotify:track:ph1", "spotify:track:ph2"]);
        assert_eq!(uris(&new.plays()), ["spotify:track:pc1", "spotify:track:ph1", "spotify:track:ph2"]);
        let _ = [&pc.stats, &old.stats, &new.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }

    #[test]
    fn a_snapshot_has_only_what_was_heard_here_when_all_is_more_than_the_site_keeps() {
        let site = Fake::default();
        site.db.borrow_mut().staged = 2;
        let (mut pc, mut phone) = (Dev::new("most-pc", "windows"), Dev::new("most-phone", "android"));
        append(&pc.stats, &play("spotify:track:pc1", T, 200_000, ""));
        // Of a device that is gone: three chunks.
        for i in 0..2500 {
            append(&pc.stats, &Play { via: "0b0b0b0b0b0b0b0b0b".into(), ..play(&format!("spotify:track:{i}"), T + 1_000_000 + i * 1000, 500, "Fourify (Android)") });
        }
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 1 });
        phone.sync(&site);
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 1 });
        let log = site.db.borrow().logs[&("ada".into(), pc.id())].clone();
        assert_eq!((log.0, log.1.len()), (1, 1));
        assert_eq!(phone.sync(&site), Done::Synced { got: 1, sent: 0 });
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 0 }, "not tried again");
        let _ = [&pc.stats, &phone.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }

    #[test]
    fn a_device_taken_out_stays_out_until_it_joins_again_and_another_account_begins_anew() {
        let site = Fake::default();
        let (mut pc, mut old) = (Dev::new("rm-pc", "windows"), Dev::new("rm-old", "android"));
        pc.sync(&site);
        old.sync(&site);
        let id = old.id();
        pc.sync_with(&site, "ada", &[id], COMPACT).unwrap();
        assert_eq!(pc.devices.len(), 1);
        assert_eq!(old.sync(&site), Done::Removed);
        assert_eq!(old.sync(&site), Done::Removed);
        assert_eq!(site.db.borrow().calls.iter().filter(|c| *c == "join").count(), 2, "not by itself");
        let before = pc.id();
        assert!(matches!(pc.sync_with(&site, "bob", &[], COMPACT), Ok(Done::Synced { .. })));
        assert_ne!(pc.id(), before, "a device of another account");
        let _ = [&pc.stats, &old.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }

    #[test]
    fn a_device_that_spotify_does_not_vouch_for_says_so_and_keeps_nothing() {
        let site = Fake::default();
        let mut pc = Dev::new("spotify", "windows");
        let here = Here { stats: &pc.stats, file: &pc.file, account: "ada", kind: pc.kind, compact: COMPACT };
        // The Fake knows no such token, as Spotify said of it.
        assert_eq!(cycle(&site, &here, &mut || Some("not of spotify".into()), &[], &mut pc.devices), Err(Fail::Spotify));
        assert_eq!(cycle(&site, &here, &mut || None, &[], &mut pc.devices), Err(Fail::Spotify), "no token");
        assert!(!pc.file.exists());
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 0 });
        let _ = fs::remove_dir_all(pc.stats.parent().unwrap());
    }

    #[test]
    fn a_device_once_turned_off_takes_part_again() {
        // The sync could be turned off for a while; it no longer can.
        let site = Fake::default();
        let mut pc = Dev::new("off", "windows");
        fs::create_dir_all(pc.file.parent().unwrap()).unwrap();
        fs::write(&pc.file, br#"{"off":true}"#).unwrap();
        assert_eq!(pc.sync(&site), Done::Synced { got: 0, sent: 0 });
        assert!(!pc.id().is_empty());
        let _ = fs::remove_dir_all(pc.stats.parent().unwrap());
    }

    /// Against the site served on this computer: `node scripts/sync-server.test.js --serve 8787`,
    /// then `FOURIFY_SYNC_TEST_URL=http://127.0.0.1:8787/api/sync cargo test -p rustify --lib
    /// sync::tests::through_the_site -- --ignored`.
    #[test]
    #[ignore]
    fn through_the_site() {
        let url = std::env::var("FOURIFY_SYNC_TEST_URL").expect("FOURIFY_SYNC_TEST_URL");
        assert!(url.starts_with("http://127.0.0.1:"), "only a site of this computer");
        let site = Site { http: crate::updater::http_client(20).unwrap(), url };
        let account = format!("test{}", std::process::id());
        let (mut pc, mut phone) = (Dev::new("site-pc", "windows"), Dev::new("site-phone", "android"));
        append(&pc.stats, &play("spotify:track:pc1", T, 200_000, ""));
        append(&phone.stats, &play("spotify:track:ph1", T + 1_000_000, 200_000, ""));
        let mut sync = |d: &mut Dev| d.sync_with(&site, &account, &[], COMPACT).unwrap();
        assert_eq!(sync(&mut pc), Done::Synced { got: 0, sent: 1 });
        assert_eq!(sync(&mut phone), Done::Synced { got: 0, sent: 1 });
        assert_eq!(sync(&mut pc), Done::Synced { got: 1, sent: 0 });
        append(&pc.stats, &play("spotify:track:pc2", T + 2_000_000, 200_000, ""));
        assert_eq!(sync(&mut pc), Done::Synced { got: 0, sent: 1 });
        assert_eq!(sync(&mut phone), Done::Synced { got: 2, sent: 0 });
        assert_eq!(phone.sync_with(&site, &account, &[], 1).unwrap(), Done::Synced { got: 0, sent: 3 }, "a snapshot, of what came too");
        assert_eq!(sync(&mut pc), Done::Synced { got: 0, sent: 0 });
        let id = phone.id();
        pc.sync_with(&site, &account, &[id], COMPACT).unwrap();
        assert_eq!(sync(&mut phone), Done::Removed);
        let _ = [&pc.stats, &phone.stats].map(|d| fs::remove_dir_all(d.parent().unwrap()));
    }
}
