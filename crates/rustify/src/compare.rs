//! Stats compared with a friend's: what was heard this week, this month and this year, beside
//! what the friend heard in the same days, and how alike the two are.
//!
//! A friend's come in a link, or from someone in the same Jam. A link holds no stats: Fourify
//! puts them on the site of Fourify (`site/api/compare.js`) for 30 days, encrypted with a key that
//! is only in the link, after its `#`, which no browser sends to a server: deflated JSON, sealed
//! with ChaCha20-Poly1305 as the stats sync seals plays ([`crate::sync`]). The site cannot read
//! them, and no one finds them without the link. In a Jam they go to the others in it the way the
//! music does, directly ([`crate::jam`]).
//!
//! What goes is a summary, not the plays: the time, the plays, the songs and the artists of each
//! span, the time in each hour of the day, and the songs and artists heard most, with their
//! covers on Spotify. Nothing else of the device or the account.
use super::*;
use crate::stats::{Play, Span, DAY};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine as _;
use rust_glass::context::Sense;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read as _, Write as _};
use std::path::Path;

const SERVER: &str = "https://jam.4cord.com/api/compare";
/// The page that opens a link of a comparison in Fourify, as it opens an invite to a Jam. Chat
/// apps show only web addresses as links, so this is the link Fourify shares.
const PAGE: &str = "https://jam.4cord.com/#vs.";
/// What the page opens Fourify with.
const LINK: &str = "fourify://compare/";
/// What a link may come in, the longest first, as for an invite to a Jam.
const WRAPS: [&str; 7] = [
    "https://jam.4cord.com/#",
    "http://jam.4cord.com/#",
    "https://jam.4cord.com/",
    "http://jam.4cord.com/",
    LINK,
    "jam.4cord.com/#",
    "jam.4cord.com/",
];
const HOUR: i64 = 3_600_000;
/// Lines of a top list that go to a friend.
const TOP: usize = 25;
/// Comparisons of friends kept here.
const KEEP: usize = 20;
/// What a comparison is sealed for, so that nothing else sealed with its key passes as one.
const AAD: &[u8] = b"fourify compare 1";
/// The most a comparison opens up to.
const OPENED: u64 = 4 << 20;
/// What is in a comparison now.
const VERSION: u32 = 1;
/// The spans of a comparison.
pub const SPANS: [Span; 3] = [Span::Week, Span::Month, Span::Year];
/// Lines of the lists of a comparison on its page.
const LINES: usize = 10;

// ---------------------------------------------------------------------------------------------
// What goes to a friend

/// What a listener heard, for a friend to compare with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taste {
    pub v: u32,
    /// Who it is of, as the Jam names them.
    pub name: String,
    /// When it was made, in milliseconds since 1970.
    pub made: u64,
    pub parts: Vec<Part>,
}

/// What was heard in one span.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub span: Span,
    /// Its days on the calendar of the one who heard it: the first one, and the one after the last.
    pub from: i64,
    pub to: i64,
    /// Up to when it counts, by their clock: a span that went on is compared up to the same point.
    pub upto: i64,
    pub ms: u64,
    pub plays: u32,
    /// How many songs and artists, each once.
    pub songs: u32,
    pub artists: u32,
    /// The time heard in each hour of the day.
    pub hours: Vec<u64>,
    pub top_artists: Vec<Item>,
    pub top_songs: Vec<Item>,
}

/// A song or an artist of a top list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub uri: String,
    pub name: String,
    /// The artists of a song.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// The cover, by its id on Spotify's server of covers.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub art: String,
    pub plays: u32,
    pub ms: u64,
}

fn short(s: &str, most: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(most).collect()
}

/// A link inside the app, or nothing.
fn clean_uri(uri: &str) -> String {
    let fine = uri.len() <= 120 && uri.contains(':') && uri.bytes().all(|b| b.is_ascii_alphanumeric() || b":_-.".contains(&b));
    if fine { uri.into() } else { String::new() }
}

/// The id of a cover of Spotify, the only covers a comparison carries, so that a friend's cannot
/// make the app load an address of someone else.
fn art_id(url: &str) -> String {
    let id = url.strip_prefix("https://i.scdn.co/image/").unwrap_or("");
    if fine_art(id) { id.into() } else { String::new() }
}
fn fine_art(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}
/// The address of the cover of an [`Item`].
pub fn art_url(id: &str) -> String {
    if id.is_empty() { String::new() } else { format!("https://i.scdn.co/image/{id}") }
}

/// A song, the same whether it played from Spotify or from YouTube Music.
fn song_key(name: &str, by: &str) -> String {
    let first = by.split(", ").next().unwrap_or("");
    format!("{}\u{1f}{}", name.trim().to_lowercase(), first.trim().to_lowercase())
}
fn artist_key(i: &Item) -> String {
    history::key(&i.uri, &i.name)
}

impl Item {
    fn clean(&mut self) {
        self.uri = clean_uri(&self.uri);
        self.name = short(&self.name, 200);
        self.by = short(&self.by, 300);
        if !fine_art(&self.art) {
            self.art.clear()
        }
    }
}

impl Taste {
    /// What may come from someone else: the three spans at most, of a year at most each, lists
    /// and names cut short, covers of Spotify only. Nothing when there is no span in it.
    pub fn cleaned(mut self) -> Option<Taste> {
        self.name = jam::clean_name(&self.name);
        let mut seen = Vec::new();
        self.parts.retain(|p| {
            let fine = SPANS.contains(&p.span) && !seen.contains(&p.span) && p.from >= 0 && p.to > p.from && p.to - p.from <= 366 && p.to < 1_000_000;
            if fine {
                seen.push(p.span)
            }
            fine
        });
        for p in &mut self.parts {
            p.upto = p.upto.clamp(p.from * DAY, p.to * DAY);
            p.hours.resize(24, 0);
            for list in [&mut p.top_artists, &mut p.top_songs] {
                list.truncate(2 * TOP);
                list.iter_mut().for_each(Item::clean)
            }
        }
        (!self.parts.is_empty()).then_some(self)
    }

    /// The part of `span`.
    pub fn part(&self, span: Span) -> Option<&Part> {
        self.parts.iter().find(|p| p.span == span)
    }
}

/// What was heard of `plays` in the days of `span` from `from` up to `to`, until the moment `upto`
/// of the clock it was heard by.
fn part(span: Span, from: i64, to: i64, upto: i64, plays: &[Play]) -> Part {
    let upto = upto.clamp(from * DAY, to * DAY);
    let mut hours = vec![0u64; 24];
    let mut songs: HashMap<String, Item> = HashMap::new();
    let mut artists: HashMap<String, Item> = HashMap::new();
    let (mut ms, mut count) = (0, 0u32);
    let mut order: Vec<&Play> = plays.iter().filter(|p| (from..to).contains(&p.day()) && p.local() < upto).collect();
    // The latest play of a song leaves its name and cover.
    order.sort_by_key(|p| p.at);
    for p in order {
        ms += p.ms;
        count += 1;
        // A long play is heard in each hour it went on in.
        let (mut t, stop) = (p.local(), p.end().min(upto));
        while t < stop {
            let next = ((t.div_euclid(HOUR) + 1) * HOUR).min(stop);
            hours[(t.rem_euclid(DAY) / HOUR) as usize] += (next - t) as u64;
            t = next
        }
        let by = p.artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ");
        let art = art_id(&p.art);
        let song = songs.entry(song_key(&p.title, &by)).or_default();
        song.uri.clone_from(&p.uri);
        song.name.clone_from(&p.title);
        song.by = by;
        if !art.is_empty() {
            song.art.clone_from(&art)
        }
        song.plays += 1;
        song.ms += p.ms;
        for a in p.artists.iter().filter(|a| !a.name.is_empty()) {
            let artist = artists.entry(history::key(&a.uri, &a.name)).or_default();
            artist.uri.clone_from(&a.uri);
            artist.name.clone_from(&a.name);
            if !art.is_empty() {
                artist.art.clone_from(&art)
            }
            artist.plays += 1;
            artist.ms += p.ms;
        }
    }
    let (song_count, artist_count) = (songs.len() as u32, artists.len() as u32);
    let top = |all: HashMap<String, Item>| {
        let mut all: Vec<Item> = all.into_values().collect();
        all.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.ms.cmp(&a.ms)).then_with(|| a.name.cmp(&b.name)));
        all.truncate(TOP);
        all
    };
    Part { span, from, to, upto, ms, plays: count, songs: song_count, artists: artist_count, hours, top_artists: top(artists), top_songs: top(songs) }
}

/// What was heard in `dir` this week, this month and this year, up to `now` on the clock of this
/// device, for a friend: a comparison of `name`, made at `made`.
pub fn taste(dir: &Path, name: &str, now: i64, made: u64) -> Taste {
    let today = now.div_euclid(DAY);
    let parts = SPANS
        .iter()
        .map(|&span| {
            let (from, to) = span.days(today, 0);
            part(span, from, to, now, &stats::plays(dir, from, to))
        })
        .collect();
    Taste { v: VERSION, name: jam::clean_name(name), made, parts }
}

/// What was heard in `dir` in the days of a friend's `parts`, to compare with them.
pub fn mine_for(dir: &Path, parts: &[Part]) -> Vec<Part> {
    parts.iter().map(|p| part(p.span, p.from, p.to, p.upto, &stats::plays(dir, p.from, p.to))).collect()
}

/// `taste` with its top lists cut until its JSON is no longer than `most` bytes, for a line of a
/// Jam.
pub fn fit(mut taste: Taste, most: usize) -> Taste {
    loop {
        if serde_json::to_vec(&taste).map_or(usize::MAX, |b| b.len()) <= most {
            return taste;
        }
        let longest = taste.parts.iter().map(|p| p.top_artists.len().max(p.top_songs.len())).max().unwrap_or(0);
        if longest == 0 {
            if taste.parts.pop().is_none() {
                return taste;
            }
            continue;
        }
        for p in &mut taste.parts {
            p.top_artists.truncate(longest / 2);
            p.top_songs.truncate(longest / 2)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// How alike

/// How alike two parts are, and what they share.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match {
    /// From 0 to 100.
    pub percent: u32,
    /// What both have in their top lists, each as in this one and in the friend's, the most
    /// shared first.
    pub artists: Vec<(Item, Item)>,
    pub songs: Vec<(Item, Item)>,
}

/// How alike `mine` and `theirs` are: the top artists count most, the top songs too. Each is
/// weighed by the root of its plays, so that one artist heard all the time does not make all of
/// it.
pub fn matched(mine: &Part, theirs: &Part) -> Match {
    let (a, artists) = alike(&mine.top_artists, &theirs.top_artists, artist_key);
    let (s, songs) = alike(&mine.top_songs, &theirs.top_songs, |i| song_key(&i.name, &i.by));
    let percent = ((0.65 * a + 0.35 * s) * 100.).round().clamp(0., 100.) as u32;
    Match { percent, artists, songs }
}

/// The cosine of two top lists, and what is in both.
fn alike(mine: &[Item], theirs: &[Item], key: impl Fn(&Item) -> String) -> (f64, Vec<(Item, Item)>) {
    let weight = |i: &Item| f64::from(i.plays).sqrt();
    let mut by_key: HashMap<String, &Item> = HashMap::new();
    for t in theirs {
        by_key.entry(key(t)).or_insert(t);
    }
    let mut both = Vec::new();
    let mut dot = 0.;
    let mut counted = HashSet::new();
    for m in mine {
        let k = key(m);
        if let Some(t) = by_key.get(&k).filter(|_| counted.insert(k.clone())) {
            dot += weight(m) * weight(t);
            both.push((m.clone(), (*t).clone()))
        }
    }
    let norm = |l: &[Item]| l.iter().map(|i| weight(i).powi(2)).sum::<f64>().sqrt();
    let (a, b) = (norm(mine), norm(theirs));
    let cos = if a > 0. && b > 0. { (dot / (a * b)).min(1.) } else { 0. };
    both.sort_by(|(m1, t1), (m2, t2)| (weight(m2) * weight(t2)).total_cmp(&(weight(m1) * weight(t1))));
    (cos, both)
}

// ---------------------------------------------------------------------------------------------
// Links

/// The link of the comparison `id` on the site, which opens with `key`.
pub fn link(id: &str, key: &[u8; 32]) -> String {
    format!("{PAGE}{id}.{}", B64URL.encode(key))
}

/// Whether the id of a comparison on the site can be one.
fn fine_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The id and the key of a link of a comparison, as it was shared or as the page opens Fourify
/// with it. The case of their letters counts, unlike in an invite.
pub fn parse_link(s: &str) -> Option<(String, [u8; 32])> {
    let s = s.trim().trim_end_matches('/');
    let head = |s: &str, w: &str| s.get(..w.len()).is_some_and(|h| h.eq_ignore_ascii_case(w));
    let wrap = WRAPS.iter().find(|w| head(s, w));
    let rest = wrap.map_or(s, |w| &s[w.len()..]);
    let rest = if head(rest, "vs.") {
        &rest[3..]
    } else if wrap == Some(&LINK) {
        rest
    } else {
        return None;
    };
    let (id, key) = rest.split_once('.')?;
    let fine = |p: &str| p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !fine_id(id) || key.len() != 43 || !fine(key) {
        return None;
    }
    let key: [u8; 32] = B64URL.decode(key).ok()?.try_into().ok()?;
    Some((id.into(), key))
}

/// `taste` sealed with `key`, as the site keeps it.
fn seal(key: &[u8; 32], taste: &Taste) -> String {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&serde_json::to_vec(taste).expect("a comparison is JSON")).expect("in memory");
    let deflated = z.finish().expect("in memory");
    B64URL.encode(sync::seal(&sync::stream_key(key), AAD, &deflated))
}
fn open(key: &[u8; 32], blob: &str) -> Option<Taste> {
    let deflated = sync::open(&sync::stream_key(key), AAD, &B64URL.decode(blob).ok()?)?;
    let mut json = Vec::new();
    flate2::read::DeflateDecoder::new(&deflated[..]).take(OPENED).read_to_end(&mut json).ok()?;
    serde_json::from_slice(&json).ok()
}

/// Why a comparison could not go or come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    /// The site could not be reached, or what it said does not read.
    Unreachable,
    /// Its days are over, or there never was one.
    Gone,
    /// Too many from here in a while.
    Later,
    /// It does not open with the key of the link.
    Broken,
}

/// The site, or what the tests have in its place: it takes a body, and gives what it answered.
type Call<'a> = &'a dyn Fn(Value) -> Result<Value, Fail>;

fn site(body: Value) -> Result<Value, Fail> {
    let http = crate::updater::http_client(30).map_err(|_| Fail::Unreachable)?;
    let resp = http.post(SERVER).json(&body).send().map_err(|_| Fail::Unreachable)?;
    let status = resp.status().as_u16();
    let v: Value = resp.json().map_err(|_| Fail::Unreachable)?;
    match status {
        200..=299 => Ok(v),
        404 => Err(Fail::Gone),
        429 => Err(Fail::Later),
        _ => Err(Fail::Unreachable),
    }
}

/// Puts `taste` on the site, and gives the link to it.
fn put(call: Call, taste: &Taste) -> Result<String, Fail> {
    let key = sync::random::<32>();
    let v = call(json!({ "op": "put", "blob": seal(&key, taste) }))?;
    let id = v["id"].as_str().filter(|id| fine_id(id)).ok_or(Fail::Unreachable)?;
    Ok(link(id, &key))
}

/// The comparison `id` on the site, opened with `key`.
fn get(call: Call, id: &str, key: &[u8; 32]) -> Result<Taste, Fail> {
    let v = call(json!({ "op": "get", "id": id }))?;
    let blob = v["blob"].as_str().ok_or(Fail::Unreachable)?;
    open(key, blob).and_then(Taste::cleaned).ok_or(Fail::Broken)
}

// ---------------------------------------------------------------------------------------------
// What this device keeps

/// A friend's comparison that came in a link.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Its id on the site.
    pub id: String,
    /// When it came, in milliseconds since 1970.
    pub got: u64,
    pub taste: Taste,
}

/// `compared.json`: the comparisons of friends, the newest first.
fn store() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("fourify-test-compared-{}.json", std::process::id()));
    }
    user_data::data_dir().join("compared.json")
}
fn load(file: &Path) -> Vec<Arc<Kept>> {
    let all: Vec<Kept> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.into_iter().filter(|k| fine_id(&k.id)).filter_map(|k| Some(Arc::new(Kept { taste: k.taste.cleaned()?, ..k }))).take(KEEP).collect()
}
fn save(file: &Path, all: &[Arc<Kept>]) {
    let all: Vec<&Kept> = all.iter().map(|k| k.as_ref()).collect();
    if let Ok(b) = serde_json::to_vec(&all) {
        saving::write(file.to_owned(), b)
    }
}
/// `all` with `new` first, in the place of one of its id, and no more than are kept.
fn with(mut all: Vec<Arc<Kept>>, new: Kept) -> Vec<Arc<Kept>> {
    all.retain(|k| k.id != new.id);
    all.insert(0, Arc::new(new));
    all.truncate(KEEP);
    all
}

/// What a thread sent, once it did. One that ended without a word gives `gone`.
fn arrived<T>(slot: &mut Option<mpsc::Receiver<T>>, gone: impl FnOnce() -> T) -> Option<T> {
    let got = match slot.as_ref()?.try_recv() {
        Ok(v) => v,
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => gone(),
    };
    *slot = None;
    Some(got)
}

/// What the window keeps of comparisons.
#[derive(Default)]
pub struct Board {
    /// Those that came in links, once read.
    kept: Option<Vec<Arc<Kept>>>,
    /// The span on show, of [`SPANS`].
    pub span: usize,
    /// A link on its way: one being made, and one being opened.
    making: Option<mpsc::Receiver<Result<String, Fail>>>,
    opening: Option<mpsc::Receiver<Result<Kept, Fail>>>,
    /// What this device heard, for the Jam, while it is worked out.
    for_jam: Option<mpsc::Receiver<Option<Taste>>>,
    /// What this device heard in the days of the friend's on show: whose, made when. Worked out
    /// away from the window.
    mine: Option<(String, u64, Arc<Vec<Part>>)>,
    asked: Option<(String, u64, mpsc::Receiver<Vec<Part>>)>,
    /// What is typed into the field for a friend's link.
    pub paste: String,
    /// Who of the Jam is on show.
    pub jam_pick: Option<u64>,
}

impl Board {
    fn kept(&mut self) -> &Vec<Arc<Kept>> {
        self.kept.get_or_insert_with(|| load(&store()))
    }
    fn find(&mut self, id: &str) -> Option<Arc<Kept>> {
        self.kept().iter().find(|k| k.id == id).cloned()
    }
    fn remove(&mut self, id: &str) {
        let mut all = self.kept().clone();
        all.retain(|k| k.id != id);
        save(&store(), &all);
        self.kept = Some(all)
    }
    /// What this device heard in the days of `theirs`, the comparison of `whose`. Nothing while
    /// it is worked out.
    fn mine(&mut self, whose: &str, theirs: &Taste) -> Option<Arc<Vec<Part>>> {
        let is = |k: &str, made: u64| k == whose && made == theirs.made;
        let got = match self.asked.as_ref().map(|(k, made, rx)| (k.clone(), *made, rx.try_recv())) {
            Some((k, made, Ok(parts))) => Some((k, made, parts)),
            Some((k, made, Err(mpsc::TryRecvError::Disconnected))) => Some((k, made, Vec::new())),
            _ => None,
        };
        if let Some((k, made, parts)) = got {
            self.mine = Some((k, made, Arc::new(parts)));
            self.asked = None
        }
        let fresh = self.mine.as_ref().is_some_and(|(k, made, _)| is(k, *made));
        if !fresh && !self.asked.as_ref().is_some_and(|(k, made, _)| is(k, *made)) {
            let (tx, rx) = mpsc::channel();
            let parts = theirs.parts.clone();
            std::thread::spawn(move || {
                let _ = tx.send(mine_for(&stats::folder(), &parts));
            });
            self.asked = Some((whose.into(), theirs.made, rx))
        }
        self.mine.as_ref().filter(|(k, made, _)| is(k, *made)).map(|(_, _, p)| p.clone())
    }
}

// ---------------------------------------------------------------------------------------------
// The window

/// A friend's comparison on show: one of the Jam, or one that came in a link.
enum Theirs {
    Jam(Arc<Taste>),
    Link(Arc<Kept>),
}
impl Theirs {
    fn taste(&self) -> &Taste {
        match self {
            Theirs::Jam(t) => t,
            Theirs::Link(k) => &k.taste,
        }
    }
}

/// What to say when a link could not be made (`making`) or opened.
fn failed(f: Fail, making: bool) -> &'static str {
    match (f, making) {
        (Fail::Later, true) => "Too many comparison links in a short time. Try again later.",
        (Fail::Later, false) => "Too many comparisons opened in a short time. Try again later.",
        (Fail::Gone, _) => "This comparison link has expired",
        (Fail::Broken, _) => "This comparison link is cut off or wrong. Ask for the whole link.",
        (Fail::Unreachable, true) => "Couldn’t make the comparison link. Check your connection.",
        (Fail::Unreachable, false) => "Couldn’t open the comparison. Check your connection.",
    }
}

/// The day of a moment on the calendar of this device.
fn local_day(ms: u64) -> i64 {
    (ms as i64 + i64::from(stats::utc_offset()) * 60_000).div_euclid(DAY)
}

/// The name of the days of a part, as the Stats page names them.
fn period_of(p: &Part) -> String {
    let today = stats::today();
    let back = (-1..=2000).find(|&b| p.span.days(today, b).0 == p.from);
    // The days of another time zone are not one of these: they get their dates.
    stats::period(p.span, back.unwrap_or(2), p.from, p.to)
}

impl Desk {
    /// Takes in a link that was made or opened meanwhile, and what this device heard for the Jam.
    pub fn pump_compare(&mut self, ctx: &mut Context) {
        let b = &mut self.v.compare;
        if b.making.is_some() || b.opening.is_some() || b.for_jam.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120))
        }
        if let Some(made) = arrived(&mut b.making, || Err(Fail::Unreachable)) {
            match made {
                Ok(link) => self.send_compare_link(ctx, link),
                Err(f) => ctx.toast(Some(Icon::Warning), tr(failed(f, true))),
            }
        }
        let b = &mut self.v.compare;
        if let Some(opened) = arrived(&mut b.opening, || Err(Fail::Unreachable)) {
            match opened {
                Ok(kept) => {
                    let id = kept.id.clone();
                    let all = with(b.kept().clone(), kept);
                    save(&store(), &all);
                    b.kept = Some(all);
                    b.span = 0;
                    self.go(Route::Compare(id))
                }
                Err(f) => ctx.toast(Some(Icon::Warning), tr(failed(f, false))),
            }
        }
        if let Some(Some(taste)) = arrived(&mut self.v.compare.for_jam, || None) {
            if let Some(j) = &mut self.jam {
                j.share_taste(taste)
            }
        }
    }

    /// A link of a comparison: opened in a browser, shared from another app or pasted. One that
    /// came here before opens at once.
    pub(crate) fn compare_link(&mut self, ctx: &mut Context, link: &str) {
        let Some((id, key)) = parse_link(link) else {
            return ctx.toast(Some(Icon::Warning), tr("That isn’t a comparison link"));
        };
        if self.v.compare.find(&id).is_some() {
            self.v.compare.span = 0;
            return self.go(Route::Compare(id));
        }
        if self.v.compare.opening.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(get(&site, &id, &key).map(|taste| Kept { id, got: session::now_ms(), taste }));
        });
        self.v.compare.opening = Some(rx);
        ctx.toast(Some(Icon::Chart), tr("Opening the comparison…"))
    }

    /// Makes a link of what was heard here, which goes to the share menu on a phone and is
    /// copied elsewhere.
    fn make_compare_link(&mut self) {
        if self.v.compare.making.is_some() {
            return;
        }
        let name = self.jam_name();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let taste = taste(&stats::folder(), &name, stats::now_local(), session::now_ms());
            let _ = tx.send(put(&site, &taste));
        });
        self.v.compare.making = Some(rx)
    }

    fn send_compare_link(&mut self, ctx: &mut Context, link: String) {
        #[cfg(target_os = "android")]
        {
            let text = tf("Let’s compare what we listen to on Fourify: {link}", &[("link", &link)]);
            if crate::android::share_text(&text, tr("Compare with a friend")) {
                return;
            }
        }
        ctx.copy_text(link);
        ctx.toast(Some(Icon::Copy), tr("Comparison link copied. Send it to a friend."))
    }

    /// Shares what was heard here with the others in the Jam, once, and opens what they shared.
    pub(crate) fn compare_in_jam(&mut self) {
        let shared = self.jam.as_ref().is_none_or(|j| j.shared_taste);
        if !shared && self.v.compare.for_jam.is_none() {
            let name = self.jam_name();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(Some(taste(&stats::folder(), &name, stats::now_local(), session::now_ms())));
            });
            self.v.compare.for_jam = Some(rx)
        }
        self.v.compare.jam_pick = None;
        self.v.compare.span = 0;
        self.go(Route::Compare("jam".into()))
    }

    /// At the end of the Stats page: a link to send, the field for a friend's, and the
    /// comparisons that came before.
    pub fn compare_section(&mut self, ui: &mut Ui) {
        ui.space(30.);
        section_title(ui, tr("Compare with a friend"));
        ui.space(6.);
        para(ui, tr("Send a friend a link to what you listened to this week, this month and this year, and see how alike you are. It’s encrypted, and only those with the link can open it, for 30 days."));
        ui.space(12.);
        let w = ui.available_width();
        let making = self.v.compare.making.is_some();
        let label = if making { tr("Making the link…") } else { tr("Send a comparison link") };
        let a = row(ui, 36.);
        let send = button_width(ui, label, 14., 52., 120.).min(w);
        if pill(ui, "compare-make", sub(a, 0., 0., send, 36.), label, Some(if making { Icon::Clock } else { Icon::Link }), true) && !making {
            self.make_compare_link()
        }
        ui.space(10.);
        let a = row(ui, 36.);
        let open = button_width(ui, tr("Open"), 14., 32., 76.).min(w * 0.4);
        let field = sub(a, 0., 0., w - open - 8., 36.);
        let theme = &mut ui.ctx.theme;
        let usual = (std::mem::replace(&mut theme.control_height, 36.), std::mem::replace(&mut theme.body_size, 13.5));
        let r = ui.in_rect("compare-paste", field, |ui| ui.add(TextEdit::new(&mut self.v.compare.paste).hint(tr("Paste a friend’s comparison link")).width(field.width())));
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = usual;
        ui.ctx.access_label(r.id, tr("Paste a friend’s comparison link"));
        self.v.editing |= r.focused;
        let typed = !self.v.compare.paste.trim().is_empty();
        if pill(ui, "compare-open", sub(a, w - open, 0., open, 36.), tr("Open"), None, false) && typed {
            let link = std::mem::take(&mut self.v.compare.paste);
            self.compare_link(ui.ctx, &link)
        }
        // The others in the Jam, and the friends who sent a link.
        let jam = self.jam.as_ref().filter(|j| !j.members.is_empty() || !j.is_host()).map(|j| j.tastes.len());
        let kept: Vec<(String, String, u64)> = self.v.compare.kept().iter().map(|k| (k.id.clone(), k.taste.name.clone(), k.taste.made)).collect();
        if jam.is_none() && kept.is_empty() {
            return;
        }
        ui.space(14.);
        if let Some(shared) = jam {
            let detail = if shared == 0 { tr("No one has shared their stats yet").to_owned() } else { i18n::tn("{count} shared their stats", "{count} shared their stats", shared as u64) };
            if self.compare_line(ui, "compare-jam", Icon::Connect, tr("Compare in the Jam"), &detail) {
                self.compare_in_jam()
            }
        }
        for (id, name, made) in kept {
            let detail = tf("Shared {date}", &[("date", &stats::date(local_day(made), true))]);
            if self.compare_line(ui, ("compare-kept", &id), Icon::User, &tf("You and {name}", &[("name", &name)]), &detail) {
                self.v.compare.span = 0;
                self.go(Route::Compare(id))
            }
        }
    }

    /// A line that opens a comparison. Whether it was pressed.
    fn compare_line(&mut self, ui: &mut Ui, key: impl std::hash::Hash, i: Icon, title: &str, detail: &str) -> bool {
        let a = row(ui, 58.);
        let (hit, h) = hit_line(ui, key, a, title);
        ui.painter().fill(a, 10., Color::white(0.07 * h));
        let circle = sub(a, 6., 7., 44., 44.);
        ui.painter().fill(circle, 22., Color::white(0.1));
        ui.painter().icon(circle.center(), 19., i, accent_color());
        text(ui, sub(a, 62., 9., a.width() - 100., 22.), title, 15., Weight::Semibold, WHITE);
        text(ui, sub(a, 62., 30., a.width() - 100., 20.), detail, 13., Weight::Regular, MUTED);
        ui.painter().icon(vec2(a.right() - 18., a.center().y), 16., Icon::ChevronRight, muted_color());
        hit.clicked()
    }

    /// The comparison with a friend: `whose` is the id of one that came in a link, or `jam`.
    pub fn compare_page(&mut self, ui: &mut Ui, whose: &str) {
        ui.spacing = 0.;
        let jam = whose == "jam";
        // The friend's, and who else of the Jam shared theirs.
        let (theirs, others): (Option<(String, Theirs)>, Vec<(u64, String)>) = if jam {
            match &self.jam {
                None => (None, Vec::new()),
                Some(j) => {
                    let pick = self.v.compare.jam_pick.filter(|p| j.tastes.iter().any(|(w, ..)| w == p)).or_else(|| j.tastes.first().map(|(w, ..)| *w));
                    let theirs = j.tastes.iter().find(|(w, ..)| Some(*w) == pick).map(|(w, _, t)| (format!("jam:{w}"), Theirs::Jam(t.clone())));
                    (theirs, j.tastes.iter().map(|(w, n, _)| (*w, n.clone())).collect())
                }
            }
        } else {
            (self.v.compare.find(whose).map(|k| (k.id.clone(), Theirs::Link(k))), Vec::new())
        };
        let Some((key, theirs)) = theirs else {
            let (title, detail) = match (&self.jam, jam) {
                (None, true) => (tr("You’re not in a Jam"), tr("Start or join a Jam on the Devices card to compare there.")),
                (Some(_), true) => (tr("No one has shared their stats yet"), tr("Others in the Jam can press Compare stats on the Jam card.")),
                _ => (tr("This comparison isn’t here anymore"), tr("Ask your friend for a new link.")),
            };
            page_title(ui, tr("Compare"));
            lower(ui);
            if state(ui, Icon::Chart, title, detail, Some((tr("Stats"), Icon::Chart))) {
                self.go(Route::Stats)
            }
            return;
        };
        let theirs = theirs.taste();
        page_title(ui, &tf("You and {name}", &[("name", &theirs.name)]));
        ui.space(2.);
        let a = row(ui, 22.);
        let detail = if jam { tr("Shared in this Jam").to_owned() } else { tf("Shared {date}", &[("date", &stats::date(local_day(theirs.made), true))]) };
        text(ui, a, &detail, 14., Weight::Regular, MUTED);
        // Who else of the Jam shared theirs.
        if others.len() > 1 {
            ui.space(14.);
            let widths: Vec<f32> = others.iter().map(|(_, n)| button_width(ui, n, 13.5, 28., 64.)).collect();
            let places = flow(&widths, 8., ui.available_width());
            let lines = places.last().map_or(1, |(_, l)| l + 1);
            let a = row(ui, lines as f32 * 40. - 8.);
            for (((who, name), (x, line)), w) in others.iter().zip(places).zip(widths) {
                let on = key == format!("jam:{who}");
                if chip(ui, ("compare-who", *who), sub(a, x, line as f32 * 40., w, 32.), name, 13.5, on) {
                    self.v.compare.jam_pick = Some(*who)
                }
            }
        }
        ui.space(18.);
        let labels = SPANS.map(|s| tr(s.label()));
        let mut choice = self.v.compare.span.min(SPANS.len() - 1);
        if ui.add(Segmented::new(&mut choice, &labels).width(ui.available_width().min(420.))).changed() {
            self.v.compare.span = choice
        }
        let span = SPANS[choice];
        ui.space(18.);
        let Some(part) = theirs.part(span).cloned() else {
            para(ui, &tf("{name} didn’t share this period", &[("name", &theirs.name)]));
            return;
        };
        let a = row(ui, 30.);
        text(ui, a, &period_of(&part), 18., Weight::Bold, WHITE);
        ui.space(14.);
        let mine = self.v.compare.mine(&key, &theirs);
        let Some(mine) = mine else {
            ui.space(40.);
            let a = row(ui, 40.);
            spinner(ui, a.center(), 1.);
            return;
        };
        let mine = mine.iter().find(|p| p.span == span).cloned().unwrap_or_default();
        let mut covers = |ui: &mut Ui, a: Rect, art: &str, round: bool| self.cover(ui, a, &stats::cover(&art_url(art)), round, if round { Icon::User } else { Icon::Music });
        let pressed = comparison(ui, &theirs.name, &mine, &part, &mut covers);
        if let Some(route) = pressed.as_deref().and_then(Route::link) {
            self.go(route)
        }
        ui.space(30.);
        ui.horizontal(|ui| {
            if jam {
                return;
            }
            if action(ui, tr("Send yours back"), Icon::Link, true) {
                self.make_compare_link()
            }
            if action(ui, tr("Remove"), Icon::Trash, false) {
                self.v.compare.remove(whose);
                self.go(Route::Stats)
            }
        });
        ui.space(12.)
    }
}

// ---------------------------------------------------------------------------------------------
// Drawn

/// The color of the friend in the charts, beside the accent of this listener.
fn theirs_color() -> Color {
    text_color().fade(0.82)
}

/// The comparison of one span: how alike, the numbers side by side, when each listened, and what
/// both heard. `covers` draws the cover of an [`Item`]. Gives the link of what was pressed.
fn comparison(ui: &mut Ui, name: &str, mine: &Part, theirs: &Part, covers: &mut dyn FnMut(&mut Ui, Rect, &str, bool)) -> Option<String> {
    let mut pressed = None;
    let m = matched(mine, theirs);
    match_card(ui, name, mine, theirs, &m);
    ui.space(14.);
    side_by_side(ui, name, mine, theirs);
    if mine.plays + theirs.plays == 0 {
        return None;
    }
    ui.space(30.);
    section_title(ui, tr("When you listened"));
    ui.space(8.);
    legend(ui, name);
    ui.space(8.);
    hours_chart(ui, name, &mine.hours, &theirs.hours);
    let ours = |both: &[(Item, Item)]| -> Vec<(Item, String)> {
        both.iter()
            .take(LINES)
            .map(|(me, them)| {
                let counts = tf("Plays: you {mine} · {name} {theirs}", &[("mine", &me.plays.to_string()), ("name", name), ("theirs", &them.plays.to_string())]);
                let art = if them.art.is_empty() { me.art.clone() } else { them.art.clone() };
                (Item { art, ..them.clone() }, counts)
            })
            .collect()
    };
    if mine.plays > 0 && theirs.plays > 0 {
        ui.space(30.);
        section_title(ui, tr("Artists you share"));
        ui.space(8.);
        let artists = ours(&m.artists);
        if artists.is_empty() {
            para(ui, tr("No artists in common in this period"))
        }
        pressed = pressed.or(lines(ui, "shared-artists", &artists, true, covers));
        let songs = ours(&m.songs);
        if !songs.is_empty() {
            ui.space(30.);
            section_title(ui, tr("Songs you share"));
            ui.space(8.);
            let songs: Vec<(Item, String)> = songs
                .into_iter()
                .map(|(i, counts)| {
                    let detail = if i.by.is_empty() { counts } else { format!("{} · {counts}", i.by) };
                    (i, detail)
                })
                .collect();
            pressed = pressed.or(lines(ui, "shared-songs", &songs, false, covers));
        }
    }
    // What the friend heard most, and whether this listener did too.
    let mine_artists: HashSet<String> = mine.top_artists.iter().map(artist_key).collect();
    let mine_songs: HashSet<String> = mine.top_songs.iter().map(|i| song_key(&i.name, &i.by)).collect();
    let too = tr("You too");
    let plays = |i: &Item| i18n::tn("{count} play", "{count} plays", u64::from(i.plays));
    for (title, list, round, key) in [
        (tf("{name} · Top artists", &[("name", name)]), &theirs.top_artists, true, "their-artists"),
        (tf("{name} · Top songs", &[("name", name)]), &theirs.top_songs, false, "their-songs"),
    ] {
        if list.is_empty() {
            continue;
        }
        ui.space(30.);
        section_title(ui, &title);
        ui.space(8.);
        let rows: Vec<(Item, String)> = list
            .iter()
            .take(LINES)
            .map(|i| {
                let shared = if round { mine_artists.contains(&artist_key(i)) } else { mine_songs.contains(&song_key(&i.name, &i.by)) };
                let mut detail = if round || i.by.is_empty() { plays(i) } else { format!("{} · {}", i.by, plays(i)) };
                if shared {
                    detail = format!("{detail} · {too}")
                }
                (i.clone(), detail)
            })
            .collect();
        pressed = pressed.or(lines(ui, key, &rows, round, covers));
    }
    pressed
}

/// How alike, as a share and in words.
fn match_card(ui: &mut Ui, name: &str, mine: &Part, theirs: &Part, m: &Match) {
    let card = row(ui, 122.);
    surface(ui, card, 20., 0.);
    let w = card.width();
    let said = match (mine.plays, theirs.plays) {
        (0, 0) => Some(tr("Neither of you listened to anything in this period").to_owned()),
        (0, _) => Some(tr("You didn’t listen to anything in this period").to_owned()),
        (_, 0) => Some(tf("{name} didn’t listen to anything in this period", &[("name", name)])),
        _ => None,
    };
    if let Some(said) = said {
        ui.painter().icon(vec2(card.left() + 38., card.center().y), 26., Icon::Chart, muted_color());
        text(ui, sub(card, 70., 0., w - 88., 122.), &said, 15., Weight::Semibold, WHITE);
        return;
    }
    let big = stats::percent(u64::from(m.percent));
    text(ui, sub(card, 20., 14., 150., 52.), &big, 44., Weight::Bold, accent_color());
    text(ui, sub(card, 20., 66., 150., 20.), tr("Match"), 13.5, Weight::Medium, MUTED);
    let left = (ui.ctx.measure(&big, 44., Weight::Bold).x + 44.).max(120.);
    let first = match m.artists.first() {
        Some((a, _)) => tf("Top artist in common: {name}", &[("name", &a.name)]),
        None => tr("No artists in common in this period").to_owned(),
    };
    let counts = format!(
        "{} · {}",
        i18n::tn("{count} artist in common", "{count} artists in common", m.artists.len() as u64),
        i18n::tn("{count} song in common", "{count} songs in common", m.songs.len() as u64)
    );
    text(ui, sub(card, left, 24., w - left - 18., 22.), &first, 15., Weight::Semibold, WHITE);
    text(ui, sub(card, left, 48., w - left - 18., 20.), &counts, 13., Weight::Regular, MUTED);
    // The share, as a bar.
    let track = sub(card, 20., 96., w - 40., 8.);
    ui.painter().fill(track, 4., Color::white(0.1));
    let fill = sub(track, 0., 0., (track.width() * m.percent as f32 / 100.).max(8.), 8.);
    ui.painter().fill(fill, 4., accent_color());
}

/// The time, the plays, the songs and the artists of each.
fn side_by_side(ui: &mut Ui, name: &str, mine: &Part, theirs: &Part) {
    let tiles = [
        (tr("Minutes listened"), mine.ms / 60_000, theirs.ms / 60_000),
        (tr("Plays"), u64::from(mine.plays), u64::from(theirs.plays)),
        (tr("Songs"), u64::from(mine.songs), u64::from(theirs.songs)),
        (tr("Artists"), u64::from(mine.artists), u64::from(theirs.artists)),
    ];
    let cols = if ui.available_width() < 560. { 2 } else { 4 };
    let you = tr("You");
    for (n, b) in cells(ui, tiles.len(), cols, vec2(12., 12.), 104.) {
        let (label, a, t) = tiles[n];
        surface(ui, b, 16., 0.);
        let w = b.width() - 32.;
        text(ui, sub(b, 16., 12., w, 20.), label, 13.5, Weight::Medium, MUTED);
        for (i, (who, value, color)) in [(you, a, accent_color()), (name, t, theirs_color())].into_iter().enumerate() {
            let y = 42. + i as f32 * 28.;
            let value = format_count(value);
            let vw = ui.ctx.measure(&value, 18., Weight::Bold).x.min(w * 0.6);
            ui.painter().fill(sub(b, 16., y + 8., 8., 8.), 4., color);
            text(ui, sub(b, 30., y, (w - vw - 22.).max(0.), 24.), who, 13., Weight::Medium, WHITE);
            right(ui, sub(b, 16., y - 1., w, 26.), &value, 18., Weight::Bold, WHITE)
        }
    }
}

/// Which color is whose.
fn legend(ui: &mut Ui, name: &str) {
    let a = row(ui, 20.);
    let you = tr("You");
    let mut x = a.left();
    for (who, color) in [(you, accent_color()), (name, theirs_color())] {
        ui.painter().fill(rect(x, a.top() + 6., 8., 8.), 4., color);
        let w = ui.ctx.measure(who, 13., Weight::Medium).x.min(a.width() * 0.45);
        text(ui, rect(x + 14., a.top(), w + 2., 20.), who, 13., Weight::Medium, MUTED);
        x += w + 34.
    }
}

/// The time each heard in each hour of the day, side by side.
fn hours_chart(ui: &mut Ui, name: &str, mine: &[u64], theirs: &[u64]) {
    const HIGH: f32 = 150.;
    let a = row(ui, HIGH);
    let gap = if a.width() < 500. { 3. } else { 5. };
    let w = ((a.width() - gap * 23.) / 24.).max(4.);
    let bar = ((w - 1.) / 2.).max(1.);
    let at = |l: &[u64], i: usize| l.get(i).copied().unwrap_or(0);
    let most = (0..24).map(|i| at(mine, i).max(at(theirs, i))).max().unwrap_or(0).max(1);
    let base = a.bottom() - 22.;
    let room = HIGH - 22. - 6.;
    let you = tr("You");
    for i in 0..24 {
        let x = a.left() + i as f32 * (w + gap);
        let column = rect(x, a.top(), w + gap, base - a.top());
        let id = ui.make_id(("compare-hour", i));
        let r = ui.interact(id, column, Sense::Hover);
        let lit = if r.hovered { 1. } else { 0.78 };
        for (n, (ms, color)) in [(at(mine, i), accent_color()), (at(theirs, i), theirs_color())].into_iter().enumerate() {
            let h = if ms == 0 { 3. } else { (ms as f32 / most as f32 * room).max(5.) };
            let c = if ms == 0 { Color::white(0.1) } else { color.fade(lit) };
            ui.painter().fill(rect(x + n as f32 * (bar + 1.), base - h, bar, h), (bar * 0.5).min(4.), c);
        }
        if r.hovered {
            let tip = format!("{i:02}:00 · {you} {} · {name} {}", format_duration_long(at(mine, i)), format_duration_long(at(theirs, i)));
            tooltip(ui.ctx, r.id, column, &tip)
        }
        if i % 6 == 0 {
            center(ui, rect(x - 16., base + 6., w + 32., 16.), &format!("{i:02}"), 11.5, Weight::Medium, MUTED)
        }
    }
}

/// Lines of songs or artists, each with what it says under its name. Gives the link of the one
/// pressed.
fn lines(ui: &mut Ui, kind: &'static str, rows: &[(Item, String)], round: bool, covers: &mut dyn FnMut(&mut Ui, Rect, &str, bool)) -> Option<String> {
    let mut pressed = None;
    for (n, (item, detail)) in rows.iter().enumerate() {
        let a = row(ui, 58.);
        let w = a.width();
        if Route::link(&item.uri).is_some() {
            let (hit, h) = hit_line(ui, ("compare-line", kind, n), a, &item.name);
            ui.painter().fill(a, 10., Color::white(0.07 * h));
            if hit.clicked() {
                pressed = Some(item.uri.clone())
            }
        }
        center(ui, sub(a, 0., 0., 34., 58.), &(n + 1).to_string(), 15., Weight::Bold, MUTED);
        covers(ui, sub(a, 42., 7., 44., 44.), &item.art, round);
        text(ui, sub(a, 98., 9., w - 110., 22.), &item.name, 15., Weight::Semibold, WHITE);
        text(ui, sub(a, 98., 30., w - 110., 20.), detail, 13., Weight::Regular, MUTED)
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::ArtistRef;

    fn play(title: &str, artist: &str, day: i64, minute: i64, ms: u64) -> Play {
        Play {
            at: (day * DAY + minute * 60_000) as u64,
            ms,
            tz: 0,
            uri: format!("spotify:track:{}", title.replace(' ', "")),
            title: title.into(),
            artists: vec![ArtistRef { uri: format!("spotify:artist:{artist}"), name: artist.into() }],
            art: format!("https://i.scdn.co/image/ab67{artist}"),
            ..Default::default()
        }
    }

    #[test]
    fn a_part_counts_the_days_of_its_span_up_to_its_moment() {
        let day = model::days_from_civil(2026, 12, 30);
        let plays = vec![
            play("Slow Lights", "Ada", day, 9 * 60, 200_000),
            play("Slow Lights", "Ada", day, 10 * 60, 200_000),
            play("Paper Roads", "Bo", day, 11 * 60 + 58, 600_000),
            // Later than the moment it was made, and of another week.
            play("Late Bloom", "Cy", day, 20 * 60, 200_000),
            play("Old One", "Dee", day - 30, 60, 200_000),
        ];
        let (from, to) = Span::Week.days(day, 0);
        let p = part(Span::Week, from, to, day * DAY + 19 * HOUR, &plays);
        assert_eq!((p.plays, p.songs, p.artists, p.ms), (3, 2, 2, 1_000_000));
        assert_eq!(p.top_songs[0].name, "Slow Lights");
        assert_eq!(p.top_songs[0].plays, 2);
        assert_eq!(p.top_artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Ada", "Bo"]);
        assert_eq!(p.top_artists[0].art, "ab67Ada", "only the id of the cover goes");
        // The ten minutes from 11:58 are two of them in that hour and eight in the next.
        assert_eq!(p.hours.len(), 24);
        assert_eq!((p.hours[9], p.hours[11], p.hours[12]), (200_000, 120_000, 480_000));
        assert_eq!(p.upto, day * DAY + 19 * HOUR);
    }

    #[test]
    fn a_comparison_has_the_three_spans_of_today() {
        let dir = std::env::temp_dir().join(format!("fourify-test-compare-taste-{}", std::process::id()));
        let day = model::days_from_civil(2026, 12, 30);
        for p in [play("Slow Lights", "Ada", day, 600, 200_000), play("Paper Roads", "Bo", day - 20, 600, 200_000), play("Old", "Cy", day - 400, 600, 200_000)] {
            stats::keep(&dir, &p).unwrap();
        }
        let t = taste(&dir, "  Ada  ", day * DAY + 20 * HOUR, 1);
        assert_eq!(t.name, "Ada");
        assert_eq!(t.parts.iter().map(|p| (p.span, p.plays)).collect::<Vec<_>>(), [(Span::Week, 1), (Span::Month, 2), (Span::Year, 2)]);
        // And what this device heard in the days of a friend's.
        let mine = mine_for(&dir, &t.parts);
        assert_eq!(mine, t.parts);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_come_back_as_they_went() {
        let key = sync::random::<32>();
        let id = "AbC-_dEfGhIjKlMn";
        let l = link(id, &key);
        assert!(l.starts_with("https://jam.4cord.com/#vs.AbC-_dEfGhIjKlMn."), "{l}");
        assert_eq!(parse_link(&l), Some((id.to_owned(), key)));
        let tail = &l["https://jam.4cord.com/#vs.".len()..];
        for form in [format!(" {l} "), format!("{l}/"), format!("fourify://compare/{tail}"), format!("FOURIFY://compare/{tail}/"), format!("jam.4cord.com/#vs.{tail}"), format!("fourify://compare/vs.{tail}")] {
            assert_eq!(parse_link(&form), Some((id.to_owned(), key)), "{form}");
        }
        // The case of the letters counts, and nothing may be missing.
        assert_ne!(parse_link(&l.to_lowercase()).map(|(i, _)| i), Some(id.to_owned()));
        for bad in [
            String::new(),
            tail.to_owned(),
            "https://jam.4cord.com/#vs.".into(),
            format!("https://jam.4cord.com/#{tail}"),
            format!("https://example.com/#vs.{tail}"),
            l[..l.len() - 1].to_owned(),
            format!("{l}A"),
            format!("https://jam.4cord.com/#vs.AbC-_dEfGhIjKlM.{}", &tail[17..]),
            crate::jam::link(&crate::jam::code(iroh::SecretKey::generate().public())),
        ] {
            assert_eq!(parse_link(&bad), None, "{bad}");
        }
    }

    fn some_taste() -> Taste {
        let day = model::days_from_civil(2026, 12, 30);
        let plays: Vec<Play> = (0..40).map(|n| play(&format!("Song {}", n % 7), ["Ada", "Bo", "Cy"][n % 3], day - (n as i64 % 5), 600 + n as i64, 180_000)).collect();
        let parts = SPANS
            .iter()
            .map(|&s| {
                let (from, to) = s.days(day, 0);
                part(s, from, to, day * DAY + 23 * HOUR, &plays)
            })
            .collect();
        Taste { v: VERSION, name: "Ada".into(), made: 1_798_000_000_000, parts }
    }

    #[test]
    fn a_comparison_opens_only_with_its_key() {
        let t = some_taste();
        let key = sync::random::<32>();
        let blob = seal(&key, &t);
        assert!(blob.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "base64url, as the site takes it");
        assert_eq!(open(&key, &blob), Some(t.clone()));
        assert_eq!(open(&sync::random::<32>(), &blob), None);
        assert_eq!(open(&key, &blob[..blob.len() - 2]), None);
        // Nothing of it reads on the site.
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains("Song 1") && !String::from_utf8_lossy(&B64URL.decode(&blob).unwrap()).contains("Song"));
    }

    #[test]
    fn a_comparison_goes_to_the_site_and_comes_back() {
        let kept = std::cell::RefCell::new(None::<String>);
        let call = |body: Value| -> Result<Value, Fail> {
            match body["op"].as_str() {
                Some("put") => {
                    *kept.borrow_mut() = body["blob"].as_str().map(str::to_owned);
                    Ok(json!({ "id": "AAAAAAAAAAAAAAAA", "days": 30 }))
                }
                Some("get") if body["id"] == "AAAAAAAAAAAAAAAA" => kept.borrow().clone().map(|blob| json!({ "blob": blob })).ok_or(Fail::Gone),
                _ => Err(Fail::Gone),
            }
        };
        let t = some_taste();
        let l = put(&call, &t).unwrap();
        let (id, key) = parse_link(&l).unwrap();
        assert_eq!(get(&call, &id, &key), Ok(t.clone().cleaned().unwrap()));
        assert_eq!(get(&call, &id, &sync::random::<32>()), Err(Fail::Broken), "another key");
        assert_eq!(get(&call, "BBBBBBBBBBBBBBBB", &key), Err(Fail::Gone));
        // A site that says something else.
        assert_eq!(put(&|_: Value| -> Result<Value, Fail> { Ok(json!({ "id": "../x" })) }, &t), Err(Fail::Unreachable));
        assert_eq!(put(&|_: Value| -> Result<Value, Fail> { Err(Fail::Later) }, &t), Err(Fail::Later));
    }

    #[test]
    fn what_comes_from_a_friend_is_cleaned() {
        let mut t = some_taste();
        t.name = "\u{7}".repeat(3) + &"N".repeat(100);
        t.parts[0].hours.truncate(3);
        t.parts[0].upto = i64::MAX;
        t.parts[0].top_artists[0].art = "https://evil.example/x".into();
        t.parts[0].top_artists[0].uri = "javascript:alert(1)".into();
        t.parts[0].top_artists[1].name = "x".repeat(1000);
        let mut far = t.parts[2].clone();
        far.from = -5;
        t.parts.push(far);
        t.parts.push(t.parts[1].clone());
        let mut day = t.parts[0].clone();
        day.span = Span::Day;
        t.parts.push(day);
        let c = t.clone().cleaned().unwrap();
        assert_eq!(c.name, "N".repeat(40));
        assert_eq!(c.parts.iter().map(|p| p.span).collect::<Vec<_>>(), SPANS, "a span once, and only those of a comparison");
        assert_eq!(c.parts[0].hours.len(), 24);
        assert_eq!(c.parts[0].upto, c.parts[0].to * DAY);
        assert_eq!((c.parts[0].top_artists[0].art.as_str(), c.parts[0].top_artists[0].uri.as_str()), ("", ""));
        assert_eq!(c.parts[0].top_artists[1].name.chars().count(), 200);
        assert_eq!(Taste { parts: vec![], ..t.clone() }.cleaned(), None);
        // A version after this one, with more in it, opens as far as it can.
        let later: Taste = serde_json::from_str(r#"{"v":2,"name":"Bo","made":1,"mood":"happy","parts":[{"span":"week","from":20000,"to":20007,"top_songs":[{"name":"A","plays":3,"stars":5}]}]}"#).unwrap();
        let later = later.cleaned().unwrap();
        assert_eq!((later.name.as_str(), later.parts[0].top_songs[0].plays, later.parts[0].hours.len()), ("Bo", 3, 24));
    }

    #[test]
    fn alike_is_a_hundred_and_apart_is_nothing() {
        let t = some_taste();
        let p = &t.parts[2];
        let same = matched(p, p);
        assert_eq!(same.percent, 100);
        assert_eq!(same.artists.len(), p.top_artists.len());
        let mut other = p.clone();
        for i in other.top_artists.iter_mut().chain(other.top_songs.iter_mut()) {
            i.uri = format!("{}x", i.uri);
            i.name = format!("{} x", i.name);
        }
        let apart = matched(p, &other);
        assert_eq!((apart.percent, apart.artists.len(), apart.songs.len()), (0, 0, 0));
        // One artist of three in common.
        let mut one = other.clone();
        one.top_artists[0] = p.top_artists[0].clone();
        let m = matched(p, &one);
        assert!((10..60).contains(&m.percent), "{}", m.percent);
        assert_eq!(m.artists.len(), 1);
        assert_eq!(matched(p, &Part::default()).percent, 0);
        // A song from YouTube Music is the same song.
        let mut yt = other.clone();
        yt.top_songs = p.top_songs.iter().map(|s| Item { uri: "ytm:abc".into(), ..s.clone() }).collect();
        assert_eq!(matched(p, &yt).songs.len(), p.top_songs.len());
    }

    #[test]
    fn a_comparison_fits_on_a_line_of_a_jam() {
        let mut t = some_taste();
        for p in &mut t.parts {
            p.top_artists = (0..50).map(|n| Item { name: format!("Artist {n} {}", "a".repeat(150)), uri: format!("spotify:artist:{n}"), plays: 3, ..Default::default() }).collect();
            p.top_songs = p.top_artists.clone();
        }
        assert!(serde_json::to_vec(&t).unwrap().len() > 60_000);
        let f = fit(t.clone(), 30_000);
        assert!(serde_json::to_vec(&f).unwrap().len() <= 30_000);
        assert_eq!(f.parts.len(), 3);
        assert!(f.parts[0].top_artists.len() >= 10);
        assert_eq!(fit(t.clone(), usize::MAX), t);
    }

    #[test]
    fn the_newest_comparison_comes_first_and_the_oldest_go() {
        let file = std::env::temp_dir().join(format!("fourify-test-compared-keep-{}.json", std::process::id()));
        let kept = |n: usize| Kept { id: format!("{n:0>16}"), got: n as u64, taste: some_taste() };
        let mut all = Vec::new();
        for n in 0..KEEP + 3 {
            all = with(all, kept(n));
        }
        assert_eq!(all.len(), KEEP);
        assert_eq!(all[0].id, kept(KEEP + 2).id);
        all = with(all, kept(KEEP + 1));
        assert_eq!((all.len(), all[0].got, all[1].got), (KEEP, (KEEP + 1) as u64, (KEEP + 2) as u64), "one that came again moves up");
        save(&file, &all);
        saving::flush();
        assert_eq!(load(&file), all);
        let _ = std::fs::remove_file(&file);
        assert!(load(&file).is_empty());
    }

    #[test]
    fn a_thread_that_ended_without_a_word_is_heard() {
        let (tx, rx) = mpsc::channel::<u32>();
        let mut slot = Some(rx);
        assert_eq!(arrived(&mut slot, || 0), None);
        tx.send(7).unwrap();
        assert_eq!(arrived(&mut slot, || 0), Some(7));
        assert!(slot.is_none());
        let (tx, rx) = mpsc::channel::<u32>();
        drop(tx);
        let mut slot = Some(rx);
        assert_eq!(arrived(&mut slot, || 9), Some(9));
    }
}
