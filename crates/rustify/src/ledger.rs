//! Every play in memory, held small, and what the Stats page tells of them worked out from them.
//!
//! A song played a hundred times is kept once, and so is the list it played from: a play is a row
//! of 24 bytes that points at both. The files of `stats/` are read once, by [`crate::history`],
//! and a summary, a list or the habits of any days go over the rows, not over the files.
use super::*;
use history::Mine;
use stats::{better, Ending, Grain, Play, Ranked, Reach, Summary, DAY};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

const HOUR: i64 = 3_600_000;
/// Lines of a top list, and of the short ones among the habits.
const TOP: usize = 10;
const FEW: usize = 5;
/// Songs with less than this between them, in milliseconds, were heard in one go.
const PAUSE: i64 = 15 * 60_000;

/// Different values, each kept once and known by its number.
#[derive(Clone, Debug)]
struct Table<T> {
    all: Vec<T>,
    /// The number of a value by its hash, or by the next free number after it.
    at: HashMap<u64, u32>,
}
impl<T> Default for Table<T> {
    fn default() -> Self {
        Self { all: Vec::new(), at: HashMap::new() }
    }
}
impl<T> Table<T> {
    /// The number of the value that is the `same`, of this `hash`, which `make` makes if it is
    /// not there yet.
    fn number(&mut self, hash: impl Hash, same: impl Fn(&T) -> bool, make: impl FnOnce() -> T) -> u32 {
        let mut h = DefaultHasher::new();
        hash.hash(&mut h);
        let mut h = h.finish();
        while let Some(&n) = self.at.get(&h) {
            if same(&self.all[n as usize]) {
                return n;
            }
            h = h.wrapping_add(1)
        }
        let n = self.all.len() as u32;
        self.all.push(make());
        self.at.insert(h, n);
        n
    }
}

/// What a play tells of its song.
#[derive(Clone, Debug)]
struct What {
    uri: String,
    title: String,
    artists: Vec<ArtistRef>,
    album: Option<AlbumRef>,
    art: String,
    length: u64,
    /// The same for each address of the song, as [`Play::song`] tells.
    song: String,
}
impl What {
    /// Its artists that have a name, by what tells them apart.
    fn artists(&self) -> impl Iterator<Item = (Cow<'_, str>, &ArtistRef)> {
        self.artists.iter().filter(|a| !a.name.is_empty()).map(|a| (key(&a.uri, &a.name), a))
    }
    /// Its album, if it has a name, by what tells it apart.
    fn album(&self) -> Option<(Cow<'_, str>, &AlbumRef)> {
        self.album.as_ref().filter(|a| !a.name.is_empty()).map(|a| (key(&a.uri, &a.name), a))
    }
}
/// Where a play was heard, and what it was played from.
#[derive(Clone, Debug)]
struct Way {
    device: String,
    via: String,
    from: String,
    from_name: String,
    source: String,
    shuffle: bool,
    jam: bool,
}
impl Way {
    /// Heard on this device, not told of by another one.
    fn here(&self) -> bool {
        self.device.is_empty() && self.via.is_empty()
    }
}
#[derive(Clone, Copy, Debug)]
struct Row {
    at: u64,
    ms: u32,
    what: u32,
    way: u32,
    tz: i16,
    ending: Ending,
}
impl Row {
    /// When it began, on the clock of the computer that heard it.
    fn local(&self) -> i64 {
        self.at as i64 + i64::from(self.tz) * 60_000
    }
    fn end(&self) -> i64 {
        self.local() + i64::from(self.ms)
    }
    fn day(&self) -> i64 {
        self.local().div_euclid(DAY)
    }
}

/// Every play, in the order they came.
#[derive(Clone, Debug, Default)]
pub struct Ledger {
    rows: Vec<Row>,
    whats: Table<What>,
    ways: Table<Way>,
}
/// The same plays, whatever order they came in.
impl PartialEq for Ledger {
    fn eq(&self, other: &Self) -> bool {
        let plays = |l: &Self| {
            let mut all: Vec<Play> = l.rows.iter().map(|r| l.play(r)).collect();
            all.sort_by(|a, b| (a.at, &a.uri, a.ms, &a.title).cmp(&(b.at, &b.uri, b.ms, &b.title)));
            all
        };
        self.rows.len() == other.rows.len() && plays(self) == plays(other)
    }
}

/// What was heard of a [`What`] in a span: how often, how long, and when the first and the last of
/// its plays began.
#[derive(Clone, Copy, Default)]
struct Sum {
    plays: u32,
    ms: u64,
    first: u64,
    last: u64,
}
impl Sum {
    fn add(&mut self, r: &Row) {
        self.first = if self.plays == 0 { r.at } else { self.first.min(r.at) };
        self.last = self.last.max(r.at);
        self.plays += 1;
        self.ms += u64::from(r.ms)
    }
}
/// A line of a list in the making.
#[derive(Default)]
struct Line<'a> {
    uri: &'a str,
    name: &'a str,
    art: &'a str,
    /// The artists of a song.
    artists: &'a [ArtistRef],
    /// The artist of an album, and when the play that told it began.
    by: (u64, &'a str),
    plays: u32,
    ms: u64,
}
impl<'a> Line<'a> {
    fn add(&mut self, name: &'a str, art: &'a str, s: &Sum) {
        self.name = name;
        // The latest play leaves its cover, if it has one.
        if !art.is_empty() {
            self.art = art
        }
        self.plays += s.plays;
        self.ms += s.ms
    }
    fn ranked(&self) -> Ranked {
        let detail = if self.artists.is_empty() { self.by.1.to_owned() } else { names(self.artists) };
        Ranked { uri: self.uri.into(), name: self.name.into(), detail, art: self.art.into(), plays: self.plays, ms: self.ms }
    }
    /// The one heard more often first, and of two heard as often the one heard for longer.
    fn by_plays(&self, other: &Self) -> Ordering {
        other.plays.cmp(&self.plays).then(other.ms.cmp(&self.ms)).then_with(|| self.by_name(other))
    }
    fn by_time(&self, other: &Self) -> Ordering {
        other.ms.cmp(&self.ms).then(other.plays.cmp(&self.plays)).then_with(|| self.by_name(other))
    }
    fn by_name(&self, other: &Self) -> Ordering {
        self.name.cmp(other.name).then_with(|| self.uri.cmp(other.uri))
    }
}
/// The `most` lines heard most often.
fn top<'a>(lines: impl Iterator<Item = Line<'a>>, most: usize) -> Vec<Ranked> {
    let mut all: Vec<Line> = lines.collect();
    all.sort_by(|a, b| a.by_plays(b));
    all.truncate(most);
    all.iter().map(Line::ranked).collect()
}
/// All lines by how often they were heard, each with its places by the plays and by the time,
/// from 1.
fn ordered<'a, K>(lines: HashMap<K, Line<'a>>) -> Vec<(K, Line<'a>, [u32; 2])> {
    let mut all: Vec<_> = lines.into_iter().map(|(k, l)| (k, l, [0; 2])).collect();
    all.sort_by(|a, b| a.1.by_time(&b.1));
    for (n, l) in all.iter_mut().enumerate() {
        l.2[1] = n as u32 + 1
    }
    all.sort_by(|a, b| a.1.by_plays(&b.1));
    for (n, l) in all.iter_mut().enumerate() {
        l.2[0] = n as u32 + 1
    }
    all
}
fn names(artists: &[ArtistRef]) -> String {
    artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")
}
/// How an artist or an album is told apart: by the address, or else by the name alone.
fn key<'a>(uri: &'a str, name: &str) -> Cow<'a, str> {
    if uri.is_empty() { Cow::Owned(name.to_lowercase()) } else { Cow::Borrowed(uri) }
}
/// `s` as a search compares it: in small letters and without their marks, so that "sarki" finds
/// "Şarkı".
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
            'ğ' => 'g',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
            'ł' => 'l',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ř' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ț' | 'ţ' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ž' | 'ż' => 'z',
            '’' | '‘' | '`' => '\'',
            c => c,
        })
        .collect()
}

/// What was heard in some days, each song, artist and album once.
#[derive(Default)]
struct Told<'a> {
    ms: u64,
    plays: u32,
    songs: HashMap<&'a str, Line<'a>>,
    artists: HashMap<Cow<'a, str>, Line<'a>>,
    albums: HashMap<Cow<'a, str>, Line<'a>>,
}
/// Puts together what was heard of each [`What`].
fn tell<'a>(heard: impl Iterator<Item = (&'a What, Sum)>) -> Told<'a> {
    let mut heard: Vec<(&What, Sum)> = heard.collect();
    // The latest play of a song, an artist or an album leaves its name and cover.
    heard.sort_by_key(|(_, s)| s.last);
    // The song of each address, by the name it was last heard under.
    let mut song_of: HashMap<&str, &str> = HashMap::new();
    for (w, _) in heard.iter().rev() {
        song_of.entry(&w.uri).or_insert(&w.song);
    }
    let mut t = Told::default();
    for (w, s) in &heard {
        t.ms += s.ms;
        t.plays += s.plays;
        let song = t.songs.entry(song_of[w.uri.as_str()]).or_default();
        song.add(&w.title, &w.art, s);
        song.artists = &w.artists;
        if better(&w.uri, song.uri) {
            song.uri = &w.uri
        }
        for (key, a) in w.artists() {
            let artist = t.artists.entry(key).or_default();
            artist.add(&a.name, &w.art, s);
            artist.uri = &a.uri
        }
        if let Some((key, a)) = w.album() {
            let album = t.albums.entry(key).or_default();
            album.add(&a.name, &w.art, s);
            album.uri = &a.uri;
            // The artist of the first of its songs that was heard.
            let by = w.artists.first().map_or("", |a| a.name.as_str());
            if !by.is_empty() && (album.by.1.is_empty() || s.first < album.by.0) {
                album.by = (s.first, by)
            }
        }
    }
    t
}

/// The moments the bars of the days from `from` up to `to` begin at, and the one the last of them
/// ends at. The first and the last bar may be shorter than the others: a chart of chosen days may
/// begin in the middle of a month.
pub fn edges(grain: Grain, from: i64, to: i64) -> Vec<i64> {
    if grain == Grain::Hour {
        return (0..=24).map(|h| from * DAY + h * HOUR).collect();
    }
    let mut out = Vec::new();
    let mut day = from;
    while day < to {
        out.push(day * DAY);
        day = grain.next(day)
    }
    out.push(to * DAY);
    out
}

/// A line of a list of everything heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub line: Ranked,
    /// Its places by the plays and by the time, from 1.
    pub place: [u32; 2],
    /// Its places in the days before. None when it was not heard then.
    pub was: Option<[u32; 2]>,
    /// Its name and its artists, as a search compares them (see [`fold`]).
    pub words: String,
}
/// Everything heard in some days: the songs, the artists and the albums, each by their plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub songs: Vec<Listed>,
    pub artists: Vec<Listed>,
    pub albums: Vec<Listed>,
    /// Something was heard in the days before, whose places can be compared.
    pub compared: bool,
}
fn listed<K: Eq + Hash>(now: HashMap<K, Line>, before: HashMap<K, Line>) -> Vec<Listed> {
    let was: HashMap<K, [u32; 2]> = ordered(before).into_iter().map(|(k, _, place)| (k, place)).collect();
    ordered(now)
        .into_iter()
        .map(|(k, l, place)| {
            let line = l.ranked();
            Listed { words: fold(&format!("{} {}", line.name, line.detail)), was: was.get(&k).copied(), place, line }
        })
        .collect()
}

/// What a song was played from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    Liked,
    Playlist,
    Album,
    Artist,
    Show,
    Files,
    Queue,
    Autoplay,
    /// The song alone.
    Alone,
    Other,
}
impl Origin {
    /// Nothing for a play kept before it was told, or told of by Spotify later.
    fn of(w: &Way, ending: Ending) -> Option<Self> {
        let from = w.from.as_str();
        let part = |name: &str| from.split(':').any(|p| p == name);
        Some(match w.source.as_str() {
            stats::QUEUE => Self::Queue,
            stats::AUTOPLAY => Self::Autoplay,
            _ if from.is_empty() && ending == Ending::Unknown => return None,
            _ if from.is_empty() => Self::Alone,
            _ if from == LOCAL => Self::Files,
            _ if from == LIKED_SONGS_URI => Self::Liked,
            _ if part("playlist") => Self::Playlist,
            _ if part("album") => Self::Album,
            _ if part("artist") => Self::Artist,
            _ if part("show") => Self::Show,
            _ if part("collection") => Self::Liked,
            _ => Self::Other,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Liked => "Liked Songs",
            Self::Playlist => "Playlists",
            Self::Album => "Albums",
            Self::Artist => "Artists",
            Self::Show => "Podcasts",
            Self::Files => "Local files",
            Self::Queue => "Queue",
            Self::Autoplay => "Autoplay",
            Self::Alone => "Songs on their own",
            Self::Other => "Other",
        }
    }
}
/// How often and how long.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub plays: u32,
    pub ms: u64,
}
impl Share {
    fn add(&mut self, r: &Row) {
        self.plays += 1;
        self.ms += u64::from(r.ms)
    }
}
/// `all` with the largest first.
fn shares<K: Ord>(all: HashMap<K, Share>) -> Vec<(K, Share)> {
    let mut all: Vec<(K, Share)> = all.into_iter().collect();
    all.sort_by(|a, b| b.1.ms.cmp(&a.1.ms).then(b.1.plays.cmp(&a.1.plays)).then_with(|| a.0.cmp(&b.0)));
    all
}
/// Songs heard one after the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sitting {
    /// When it began and when it ended, on the clock of the computer that heard it.
    pub from: i64,
    pub to: i64,
    /// How long something was heard in it.
    pub ms: u64,
    pub plays: u32,
}
/// What was heard for the first time ever.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fresh {
    pub songs: usize,
    pub artists: usize,
    pub top_songs: Vec<Ranked>,
    pub top_artists: Vec<Ranked>,
}
/// How the listener listened in some days.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Habits {
    pub from: i64,
    pub to: i64,
    pub ms: u64,
    pub plays: u32,
    /// The days with something heard.
    pub active: u32,
    /// The time heard in each hour of each day of the week, from Monday.
    pub hours: [[u64; 24]; 7],
    /// How many songs begun on this device are known to have ended, and how many of them were
    /// skipped.
    pub skipped: (u32, u32),
    /// The song heard most often in one day, with its plays and its time of that day, and the day.
    pub again: Option<(Ranked, i64)>,
    pub longest: Option<Sitting>,
    /// By the name of the device. This one has none.
    pub devices: Vec<(String, Share)>,
    pub origins: Vec<(Origin, Share)>,
    /// The playlists most was played from.
    pub playlists: Vec<Ranked>,
    /// None when nothing was heard before these days: then all of it is new.
    pub fresh: Option<Fresh>,
}

/// What the page of a song or of an album asks for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Own {
    /// By its address, and by [`Play::song`], which its other addresses have too.
    Song { uri: String, song: String },
    /// By its address.
    Album(String),
}
impl Own {
    fn is(&self, w: &What) -> bool {
        match self {
            Self::Song { uri, song } => w.uri == *uri || w.song == *song,
            Self::Album(uri) => w.album().is_some_and(|(key, _)| key == uri.as_str()),
        }
    }
}

impl Ledger {
    pub fn add(&mut self, p: &Play) {
        let what = self.whats.number(
            (&p.uri, &p.title, &p.art, p.length),
            |w| w.uri == p.uri && w.title == p.title && w.art == p.art && w.length == p.length && w.artists == p.artists && w.album == p.album,
            || What { uri: p.uri.clone(), title: p.title.clone(), artists: p.artists.clone(), album: p.album.clone(), art: p.art.clone(), length: p.length, song: p.song() },
        );
        let way = self.ways.number(
            (&p.device, &p.via, &p.from, &p.source, p.shuffle, p.jam),
            |w| (&w.device, &w.via, &w.from, &w.from_name, &w.source, w.shuffle, w.jam) == (&p.device, &p.via, &p.from, &p.from_name, &p.source, p.shuffle, p.jam),
            || Way {
                device: p.device.clone(),
                via: p.via.clone(),
                from: p.from.clone(),
                from_name: p.from_name.clone(),
                source: p.source.clone(),
                shuffle: p.shuffle,
                jam: p.jam,
            },
        );
        let tz = p.tz.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        self.rows.push(Row { at: p.at, ms: p.ms.min(u64::from(u32::MAX)) as u32, what, way, tz, ending: p.ending })
    }
    fn of<'a>(plays: impl IntoIterator<Item = &'a Play>) -> Self {
        let mut l = Self::default();
        plays.into_iter().for_each(|p| l.add(p));
        l
    }
    fn what(&self, r: &Row) -> &What {
        &self.whats.all[r.what as usize]
    }
    fn way(&self, r: &Row) -> &Way {
        &self.ways.all[r.way as usize]
    }
    fn play(&self, r: &Row) -> Play {
        let (what, way) = (self.what(r).clone(), self.way(r).clone());
        Play {
            at: r.at,
            ms: u64::from(r.ms),
            tz: i32::from(r.tz),
            uri: what.uri,
            title: what.title,
            artists: what.artists,
            album: what.album,
            art: what.art,
            device: way.device,
            via: way.via,
            length: what.length,
            from: way.from,
            from_name: way.from_name,
            source: way.source,
            shuffle: way.shuffle,
            jam: way.jam,
            ending: r.ending,
        }
    }
    /// Whether it has `p`, maybe heard for longer since.
    pub fn has(&self, p: &Play) -> bool {
        self.rows.iter().rev().any(|r| r.at == p.at && self.what(r).uri == p.uri)
    }
    /// The plays that began in the days from `from` up to `to`.
    fn within(&self, from: i64, to: i64) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(move |r| (from * DAY..to * DAY).contains(&r.local()))
    }
    /// What was heard of each [`What`] in `rows`.
    fn sums<'a>(&'a self, rows: impl Iterator<Item = &'a Row>) -> impl Iterator<Item = (&'a What, Sum)> {
        let mut sums = vec![Sum::default(); self.whats.all.len()];
        rows.for_each(|r| sums[r.what as usize].add(r));
        self.whats.all.iter().zip(sums).filter(|(_, s)| s.plays > 0)
    }

    /// The summary of the days from `from` up to `to`, and of how long was heard in those from
    /// `was` up to `from`, to compare. When the span is still going on at `now`, only what was
    /// heard up to the same point of the span before counts: this morning goes with yesterday
    /// morning, not with all of it. The plays in `live` go on now, and are not in here yet.
    pub fn summary(&self, reach: impl Into<Reach>, (was, from, to): (i64, i64, i64), now: Option<i64>, live: &[Play]) -> Summary {
        let reach = reach.into();
        let (start, stop) = (from * DAY, to * DAY);
        // A shorter month or year before is whole once its length is past.
        let cut = now.map_or(i64::MAX, |now| (was * DAY + (now - start)).min(start));
        let grain = Grain::of(reach, from, to);
        let edges = edges(grain, from, to);
        let mut bars = vec![0; edges.len().saturating_sub(1)];
        let mut heard = Vec::new();
        let mut before = 0;
        let going = Ledger::of(live);
        let mut told: Vec<(&What, Sum)> = Vec::new();
        for l in [self, &going] {
            let mut sums = vec![Sum::default(); l.whats.all.len()];
            for r in l.within(was, to) {
                let (began, ended) = (r.local(), r.end());
                if began < start {
                    // Of the span before. What was heard of it in this one is on its chart.
                    before += u64::try_from(ended.min(cut) - began).unwrap_or(0);
                    if ended <= start {
                        continue;
                    }
                } else {
                    sums[r.what as usize].add(r)
                }
                // A long play, or a song on repeat, is heard in each hour or day it went on in, up
                // to the end of the span: the bar of an hour holds an hour at most.
                let (mut t, end) = (began.max(start), ended.min(stop));
                let mut bar = edges.partition_point(|&e| e <= t).saturating_sub(1);
                while t < end && bar < bars.len() {
                    let next = edges[bar + 1].min(end);
                    bars[bar] += (next - t) as u64;
                    (t, bar) = (next, bar + 1)
                }
                if grain == Grain::Hour {
                    heard.push(l.play(r))
                }
            }
            told.extend(l.whats.all.iter().zip(sums).filter(|(_, s)| s.plays > 0))
        }
        heard.sort_by_key(|p| p.at);
        let t = tell(told.into_iter());
        Summary {
            reach,
            grain,
            from,
            to,
            ms: t.ms,
            plays: t.plays,
            songs: t.songs.len(),
            artists: t.artists.len(),
            albums: t.albums.len(),
            top_songs: top(t.songs.into_values(), TOP),
            top_artists: top(t.artists.into_values(), TOP),
            top_albums: top(t.albums.into_values(), TOP),
            bars,
            before,
            heard,
        }
    }

    /// Everything heard in the days from `from` up to `to`, with the places it had in those from
    /// `was` up to `from`.
    pub fn lists(&self, (was, from, to): (i64, i64, i64), live: &[Play]) -> Lists {
        let going = Ledger::of(live);
        let heard = |from, to| tell([self, &going].into_iter().flat_map(|l| l.sums(l.within(from, to))));
        let (now, before) = (heard(from, to), heard(was, from));
        Lists {
            compared: before.plays > 0,
            songs: listed(now.songs, before.songs),
            artists: listed(now.artists, before.artists),
            albums: listed(now.albums, before.albums),
        }
    }

    /// How the listener listened in the days from `from` up to `to`.
    pub fn habits(&self, from: i64, to: i64, live: &[Play]) -> Habits {
        let going = Ledger::of(live);
        let both = [self, &going];
        let mut rows: Vec<(&Ledger, &Row)> = both.iter().flat_map(|l| l.within(from, to).map(move |r| (*l, r))).collect();
        rows.sort_by_key(|(_, r)| r.at);
        let mut h = Habits { from, to, ..Default::default() };
        let mut days: HashSet<i64> = HashSet::new();
        let mut again: HashMap<(&str, i64), (Share, &What)> = HashMap::new();
        let mut devices: HashMap<&str, Share> = HashMap::new();
        let mut origins: HashMap<Origin, Share> = HashMap::new();
        let mut playlists: HashMap<&str, Line> = HashMap::new();
        let (mut sitting, mut zone) = (Sitting::default(), 0);
        for (l, r) in rows {
            let (what, way, day) = (l.what(r), l.way(r), r.day());
            h.plays += 1;
            h.ms += u64::from(r.ms);
            days.insert(day);
            let (mut t, end) = (r.local(), r.end().min(to * DAY));
            while t < end {
                let next = ((t.div_euclid(HOUR) + 1) * HOUR).min(end);
                // 1970-01-01 was a Thursday.
                let (weekday, hour) = ((t.div_euclid(DAY) + 3).rem_euclid(7), t.rem_euclid(DAY) / HOUR);
                h.hours[weekday as usize][hour as usize] += (next - t) as u64;
                t = next
            }
            if way.here() && r.ending != Ending::Unknown {
                h.skipped.0 += 1;
                h.skipped.1 += u32::from(r.ending == Ending::Skip)
            }
            let a = again.entry((&what.song, day)).or_insert((Share::default(), what));
            a.0.add(r);
            a.1 = what;
            devices.entry(&way.device).or_default().add(r);
            if let Some(origin) = Origin::of(way, r.ending) {
                origins.entry(origin).or_default().add(r);
                if origin == Origin::Playlist && !way.from_name.is_empty() {
                    let list = playlists.entry(&way.from).or_default();
                    (list.uri, list.name) = (&way.from, &way.from_name);
                    (list.plays, list.ms) = (list.plays + 1, list.ms + u64::from(r.ms))
                }
            }
            // Two devices may play at once: a moment is heard once. On the clock of the first song,
            // as a journey may change the time zone in between.
            let began = r.at as i64;
            if sitting.plays == 0 || began + zone - sitting.to >= PAUSE {
                zone = i64::from(r.tz) * 60_000;
                sitting = Sitting { from: began + zone, to: began + zone, ..Default::default() }
            }
            let (began, ended) = (began + zone, began + zone + i64::from(r.ms));
            sitting.ms += u64::try_from(ended - began.max(sitting.to)).unwrap_or(0);
            sitting.to = sitting.to.max(ended);
            sitting.plays += 1;
            if h.longest.is_none_or(|s| sitting.ms >= s.ms) {
                h.longest = Some(sitting)
            }
        }
        h.active = days.len() as u32;
        h.again = again
            .into_iter()
            .filter(|(_, (s, _))| s.plays > 1)
            // Of two as often, the one heard for longer, and then the later one.
            .max_by(|((song, day), (s, _)), ((song2, day2), (s2, _))| s.plays.cmp(&s2.plays).then(s.ms.cmp(&s2.ms)).then(day.cmp(day2)).then_with(|| song2.cmp(song)))
            .map(|((_, day), (s, w))| (Ranked { uri: w.uri.clone(), name: w.title.clone(), detail: names(&w.artists), art: w.art.clone(), plays: s.plays, ms: s.ms }, day));
        h.devices = shares(devices).into_iter().map(|(name, s)| (name.to_owned(), s)).collect();
        h.origins = shares(origins);
        h.playlists = top(playlists.into_values(), FEW);
        h.fresh = fresh(both, from, to);
        h
    }

    /// What the listener has had of a song or an album, with its place among the songs or the
    /// albums of `year` by the plays. Nothing when it was never heard.
    pub fn own(&self, own: &Own, year: i64, live: &[Play]) -> Option<Mine> {
        let going = Ledger::of(live);
        let both = [self, &going];
        let theirs: Vec<Vec<bool>> = both.iter().map(|l| l.whats.all.iter().map(|w| own.is(w)).collect()).collect();
        let mut sums = Vec::new();
        let mut months: BTreeMap<i64, u64> = BTreeMap::new();
        let mut days: BTreeMap<i64, Share> = BTreeMap::new();
        for (l, theirs) in both.into_iter().zip(&theirs) {
            let rows = || l.rows.iter().filter(|r| theirs[r.what as usize]);
            for r in rows() {
                let (y, m, _) = model::civil_from_days(r.day());
                *months.entry(y * 12 + m - 1).or_default() += u64::from(r.ms);
                days.entry(r.day()).or_default().add(r)
            }
            sums.extend(l.sums(rows()))
        }
        let t = tell(sums.into_iter());
        let album = matches!(own, Own::Album(_));
        let song = if album { top(t.songs.into_values(), 1).pop().map(|r| (r.uri, r.name, r.plays)) } else { None };
        // The day it was heard most often in, and of two such days the later one.
        let most = days.iter().filter(|_| !album).max_by_key(|(_, s)| s.plays).map(|(&day, s)| (day, s.plays)).filter(|m| m.1 > 1);
        let (from, to) = (model::days_from_civil(year, 1, 1), model::days_from_civil(year + 1, 1, 1));
        let heard = tell(both.into_iter().flat_map(|l| l.sums(l.within(from, to))));
        let rank = match own {
            Own::Song { uri, song } => ordered(heard.songs).into_iter().find(|(k, l, _)| k == song || l.uri == uri).map(|l| l.2[0]),
            Own::Album(uri) => ordered(heard.albums).into_iter().find(|(k, ..)| k == uri.as_str()).map(|l| l.2[0]),
        };
        Some(Mine {
            first_day: *days.first_key_value()?.0,
            ms: t.ms,
            plays: t.plays,
            song,
            month: months.iter().max_by(|x, y| x.1.cmp(y.1).then(y.0.cmp(x.0))).map(|(&m, &ms)| (m, ms)),
            rank: rank.map(|n| n as usize),
            most,
        })
    }
}
/// The songs and the artists that were heard in the days from `from` up to `to` and never before.
fn fresh(both: [&Ledger; 2], from: i64, to: i64) -> Option<Fresh> {
    let mut songs: HashSet<&str> = HashSet::new();
    let mut artists: HashSet<Cow<str>> = HashSet::new();
    for l in both {
        for (w, _) in l.sums(l.rows.iter().filter(|r| r.day() < from)) {
            // By its address too: a song may be told by another name since.
            songs.extend([w.song.as_str(), w.uri.as_str()]);
            artists.extend(w.artists().map(|(key, _)| key))
        }
    }
    if songs.is_empty() {
        return None;
    }
    let t = tell(both.into_iter().flat_map(|l| l.sums(l.within(from, to))));
    let new_songs: Vec<Line> = t.songs.into_iter().filter(|(k, l)| !songs.contains(k) && !songs.contains(l.uri)).map(|(_, l)| l).collect();
    let new_artists: Vec<Line> = t.artists.into_iter().filter(|(k, _)| !artists.contains(k)).map(|(_, l)| l).collect();
    Some(Fresh { songs: new_songs.len(), artists: new_artists.len(), top_songs: top(new_songs.into_iter(), FEW), top_artists: top(new_artists.into_iter(), FEW) })
}

#[cfg(test)]
pub fn of(plays: &[Play]) -> Ledger {
    let mut l = Ledger::default();
    plays.iter().for_each(|p| l.add(p));
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use stats::Span;

    /// `n` plays of the days from `from` up to `to`: songs of many addresses, some with no cover,
    /// album or artist, some across midnight, and some heard in another time zone.
    fn many(n: usize, from: i64, to: i64) -> Vec<Play> {
        let mut seed = 5u64;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        (0..n)
            .map(|_| {
                let (song, address) = (next(300), next(3));
                let artist = song % 40;
                let named = |a: u64| ArtistRef { uri: if a % 9 == 0 { String::new() } else { format!("spotify:artist:{a}") }, name: format!("Artist {a}") };
                let mut artists = vec![named(artist)];
                if song % 5 == 0 {
                    artists.push(named(artist + 1))
                }
                if song % 31 == 0 {
                    artists.clear()
                }
                let album = song / 6;
                Play {
                    at: (from as u64 + next((to - from) as u64)) * DAY as u64 + next(DAY as u64),
                    ms: 30_000 + next(if song % 50 == 0 { 9_000_000 } else { 300_000 }),
                    tz: [180, 180, 180, 0, -300, 330][next(6) as usize],
                    uri: if address == 2 { format!("ytm:{song}") } else { format!("spotify:track:{song}-{address}") },
                    // A few were renamed.
                    title: if song % 60 == 7 && next(2) == 0 { format!("Song {song} (New)") } else { format!("Song {song}") },
                    artists,
                    album: (song % 4 != 0).then(|| AlbumRef { uri: if album % 3 == 0 { String::new() } else { format!("spotify:album:{album}") }, name: format!("Album {album}") }),
                    art: if next(3) == 0 { String::new() } else { format!("https://i.scdn.co/image/{song}{address}") },
                    device: ["", "", "Pixel", "Spotify"][next(4) as usize].into(),
                    length: [0, 200_000][next(2) as usize],
                    from: ["", "spotify:playlist:p", "spotify:album:x"][next(3) as usize].into(),
                    from_name: ["", "Road trip"][next(2) as usize].into(),
                    shuffle: next(2) == 0,
                    jam: next(20) == 0,
                    ending: [Ending::Unknown, Ending::Done, Ending::Skip, Ending::Stop][next(4) as usize],
                    ..Default::default()
                }
            })
            .collect()
    }

    /// The summary of a span, play by play, as it was worked out from the files before.
    fn by_hand(span: Span, (was, from, to): (i64, i64, i64), now: Option<i64>, all: &[Play]) -> Summary {
        let bar_at = |t: i64| {
            let day = t.div_euclid(DAY);
            match span {
                Span::Day => ((t - from * DAY).div_euclid(HOUR) as usize, t - t.rem_euclid(HOUR) + HOUR),
                Span::Week | Span::Month => ((day - from) as usize, (day + 1) * DAY),
                Span::Year => {
                    let (y, m, _) = model::civil_from_days(day);
                    ((m - 1) as usize, model::days_from_civil(y + m / 12, m % 12 + 1, 1) * DAY)
                }
            }
        };
        let mut order: Vec<&Play> = all.iter().filter(|p| (from..to).contains(&p.day())).collect();
        order.sort_by_key(|p| p.at);
        let earlier: Vec<&Play> = all.iter().filter(|p| (was..from).contains(&p.day())).collect();
        let cut = now.map(|now| (was * DAY + (now - from * DAY)).min(from * DAY));
        let before = earlier.iter().map(|p| cut.map_or(p.ms, |cut| u64::try_from(p.end().min(cut) - p.local()).unwrap_or(0))).sum();
        let spill: Vec<&Play> = earlier.into_iter().filter(|p| p.end() > from * DAY).collect();
        let mut bars = vec![0; match span { Span::Day => 24, Span::Year => 12, _ => (to - from) as usize }];
        for p in order.iter().chain(&spill) {
            let (mut t, stop) = (p.local().max(from * DAY), p.end().min(to * DAY));
            while t < stop {
                let (bar, next) = bar_at(t);
                bars[bar] += (next.min(stop) - t) as u64;
                t = next.min(stop)
            }
        }
        let mut heard: Vec<Play> = if span == Span::Day { spill.iter().chain(&order).map(|p| (*p).clone()).collect() } else { Vec::new() };
        heard.sort_by_key(|p| p.at);
        let latest = |uri: &str| order.iter().rev().find(|p| p.uri == uri).map(|p| p.song()).unwrap();
        let (mut songs, mut artists, mut albums) = (HashMap::<String, Ranked>::new(), HashMap::<String, Ranked>::new(), HashMap::<String, Ranked>::new());
        let mut keys: HashMap<&str, String> = HashMap::new();
        for p in &order {
            let mut lines = Vec::new();
            let song = songs.entry(keys.entry(&p.uri).or_insert_with(|| latest(&p.uri)).clone()).or_default();
            if better(&p.uri, &song.uri) {
                song.uri = p.uri.clone()
            }
            song.name = p.title.clone();
            song.detail = names(&p.artists);
            lines.push(song);
            if let Some(a) = p.album.as_ref().filter(|a| !a.name.is_empty()) {
                let album = albums.entry(history::key(&a.uri, &a.name)).or_default();
                (album.uri, album.name) = (a.uri.clone(), a.name.clone());
                if album.detail.is_empty() {
                    album.detail = p.artists.first().map(|a| a.name.clone()).unwrap_or_default()
                }
                lines.push(album)
            }
            for line in lines {
                (line.plays, line.ms) = (line.plays + 1, line.ms + p.ms);
                if !p.art.is_empty() {
                    line.art = p.art.clone()
                }
            }
            for a in p.artists.iter().filter(|a| !a.name.is_empty()) {
                let artist = artists.entry(history::key(&a.uri, &a.name)).or_default();
                (artist.uri, artist.name) = (a.uri.clone(), a.name.clone());
                (artist.plays, artist.ms) = (artist.plays + 1, artist.ms + p.ms);
                if !p.art.is_empty() {
                    artist.art = p.art.clone()
                }
            }
        }
        let top = |all: HashMap<String, Ranked>| {
            let mut all: Vec<Ranked> = all.into_values().collect();
            all.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.ms.cmp(&a.ms)).then_with(|| a.name.cmp(&b.name)));
            all.truncate(TOP);
            all
        };
        Summary {
            reach: span.into(),
            grain: match span { Span::Day => Grain::Hour, Span::Year => Grain::Month, _ => Grain::Day },
            from,
            to,
            ms: order.iter().map(|p| p.ms).sum(),
            plays: order.len() as u32,
            songs: songs.len(),
            artists: artists.len(),
            albums: albums.len(),
            top_songs: top(songs),
            top_artists: top(artists),
            top_albums: top(albums),
            bars,
            before,
            heard,
        }
    }

    #[test]
    fn a_summary_is_the_one_of_the_plays() {
        let today = model::days_from_civil(2026, 12, 30);
        let plays = many(40_000, today - 800, today + 1);
        let all = of(&plays);
        let now = today * DAY + 13 * HOUR + 5;
        let mut spilled = 0;
        for span in Span::ALL {
            for back in [0, 1, 2, 9] {
                let (from, to) = span.days(today, back);
                let days = (span.days(today, back + 1).0, from, to);
                let now = (back == 0).then_some(now);
                let s = all.summary(span, days, now, &[]);
                assert_eq!(s, by_hand(span, days, now, &plays), "{span:?} {back}");
                assert!(s.plays > 0 || back == 9 || span == Span::Day, "{span:?} {back}");
                spilled += usize::from(s.bars.iter().sum::<u64>() != s.ms)
            }
        }
        assert!(spilled > 0, "some went on past the end of a span");
    }

    #[test]
    fn plays_come_back_as_they_were() {
        let today = model::days_from_civil(2026, 12, 30);
        let plays = many(3_000, today - 30, today);
        let l = of(&plays);
        assert_eq!(l.rows.iter().map(|r| l.play(r)).collect::<Vec<_>>(), plays);
        assert!(l.whats.all.len() < 3_000 && l.ways.all.len() < 400, "each song and each way once");
        let mut backwards = plays.clone();
        backwards.reverse();
        assert_eq!(of(&backwards), l);
        backwards[0].ms += 1;
        assert_ne!(of(&backwards), l);
        assert_eq!(std::mem::size_of::<Row>(), 24);
        // Values of the same hash are still told apart.
        let mut t = Table::<&str>::default();
        let mut number = |v: &'static str| t.number(0, |w| *w == v, || v);
        assert_eq!([number("a"), number("b"), number("a"), number("c"), number("b")], [0, 1, 0, 2, 1]);
    }

    #[test]
    fn what_plays_now_counts_at_once() {
        let today = model::days_from_civil(2026, 12, 30);
        let mut plays = many(500, today - 40, today + 1);
        // The song that plays now, heard once before, and one of an artist never heard.
        let mut going = plays[7].clone();
        (going.at, going.tz, going.ms) = ((today * DAY + 20 * HOUR) as u64, 0, 40_000);
        let mut new = Play { uri: "spotify:track:new".into(), title: "New".into(), ..going.clone() };
        (new.at, new.artists) = (going.at + 1, vec![ArtistRef { uri: "spotify:artist:new".into(), name: "Newcomer".into() }]);
        let live = [going.clone(), new.clone()];
        let l = of(&plays);
        assert!(!l.has(&going));
        let days = |span: Span| (span.days(today, 1).0, span.days(today, 0).0, span.days(today, 0).1);
        let shown = Span::ALL.map(|span| l.summary(span, days(span), None, &live));
        // Once they ended it is the same, and what is kept is not counted again.
        plays.extend(live.iter().cloned());
        let kept = of(&plays);
        for (span, shown) in Span::ALL.into_iter().zip(shown) {
            assert_eq!(shown, kept.summary(span, days(span), None, &[]), "{span:?}");
            assert_eq!(shown.plays, l.summary(span, days(span), None, &[]).plays + 2);
        }
        assert!(kept.has(&going) && kept.has(&Play { ms: 1, ..new }));
    }

    #[test]
    fn chosen_days_have_bars_for_all_that_was_heard_in_them() {
        let today = model::days_from_civil(2026, 12, 30);
        let plays = many(6_000, today - 1_500, today + 1);
        let all = of(&plays);
        for (n, grain, bars) in [(1, Grain::Hour, 24), (2, Grain::Day, 2), (31, Grain::Day, 31), (32, Grain::Week, 6), (190, Grain::Week, 28), (191, Grain::Month, 7), (1_100, Grain::Month, 37), (1_501, Grain::Year, 5)] {
            let (from, to) = (today + 1 - n, today + 1);
            let s = all.summary(Reach::Days, (from - n, from, to), None, &[]);
            assert_eq!((s.grain, s.bars.len()), (grain, bars), "{n}");
            let edges = edges(grain, from, to);
            assert!(edges[0] == from * DAY && edges[edges.len() - 1] == to * DAY && edges.windows(2).all(|w| w[0] < w[1]));
            // Each bar has what was heard while it lasted, also of a play that began before.
            for (i, &ms) in s.bars.iter().enumerate() {
                let heard = |p: &&Play| p.day() >= from - n && p.day() < to;
                let within = plays.iter().filter(heard).map(|p| (p.end().min(edges[i + 1]) - p.local().max(edges[i])).max(0) as u64).sum::<u64>();
                assert_eq!(ms, within, "{n} {i}")
            }
            assert_eq!(s.plays as usize, plays.iter().filter(|p| (from..to).contains(&p.day())).count());
        }
        // Weeks, months and years begin where they do, but for the first one.
        let (from, to) = (model::days_from_civil(2026, 1, 15), model::days_from_civil(2026, 12, 20));
        let starts: Vec<(i64, i64, i64)> = edges(Grain::Month, from, to).iter().map(|t| model::civil_from_days(t / DAY)).collect();
        assert_eq!((starts[0], starts[1], starts[11], starts[12]), ((2026, 1, 15), (2026, 2, 1), (2026, 12, 1), (2026, 12, 20)));
        assert!(edges(Grain::Week, from, to)[1..].iter().rev().skip(1).all(|t| (t / DAY + 3) % 7 == 0));
    }

    #[test]
    fn the_lists_have_everything_and_its_places() {
        let today = model::days_from_civil(2026, 12, 30);
        let plays = many(9_000, today - 100, today + 1);
        let all = of(&plays);
        let (from, to) = Span::Month.days(today, 0);
        let was = Span::Month.days(today, 1).0;
        let l = all.lists((was, from, to), &[]);
        let s = by_hand(Span::Month, (was, from, to), None, &plays);
        assert_eq!((l.songs.len(), l.artists.len(), l.albums.len()), (s.songs, s.artists, s.albums));
        assert!(l.songs.len() > 200 && l.compared);
        let first = |l: &[Listed]| l.iter().take(TOP).map(|l| l.line.clone()).collect::<Vec<_>>();
        assert_eq!((first(&l.songs), first(&l.artists), first(&l.albums)), (s.top_songs, s.top_artists, s.top_albums));
        let before = all.lists((was - 31, was, from), &[]);
        for (now, then) in [(&l.songs, &before.songs), (&l.artists, &before.artists), (&l.albums, &before.albums)] {
            for (n, line) in now.iter().enumerate() {
                assert_eq!(line.place[0] as usize, n + 1);
                assert_eq!(line.place[1] as usize, 1 + now.iter().filter(|o| (o.line.ms, o.line.plays) > (line.line.ms, line.line.plays)).count());
                // Songs that are told apart by their address have their name more than once.
                let same: Vec<&Listed> = then.iter().filter(|o| o.line.name == line.line.name && o.line.detail == line.line.detail).collect();
                if same.len() == 1 && !line.line.detail.is_empty() && !line.line.name.ends_with("(New)") {
                    assert_eq!(line.was, Some(same[0].place), "{:?}", line.line)
                }
            }
        }
        assert!(l.songs.iter().any(|l| l.was.is_none()) || before.songs.len() >= l.songs.len());
        // Nothing before all that was heard, and what plays now is in the list.
        let new = Play { uri: "spotify:track:new".into(), title: "New".into(), at: (today * DAY) as u64, ms: 40_000, ..Default::default() };
        let whole = all.lists((today - 102, today - 102, today + 2), &[new]);
        assert!(!whole.compared && whole.songs.iter().all(|l| l.was.is_none()));
        assert_eq!(whole.songs.iter().map(|l| l.line.plays).sum::<u32>(), 9_001);
        assert!(whole.songs.iter().any(|l| l.line.name == "New"));
    }

    #[test]
    fn habits_are_those_of_the_plays() {
        let today = model::days_from_civil(2026, 12, 30);
        let plays = many(5_000, today - 60, today + 1);
        let (from, to) = (today - 29, today + 1);
        let h = of(&plays).habits(from, to, &[]);
        let these: Vec<&Play> = plays.iter().filter(|p| (from..to).contains(&p.day())).collect();
        assert_eq!((h.plays as usize, h.ms), (these.len(), these.iter().map(|p| p.ms).sum()));
        assert_eq!(h.active as usize, these.iter().map(|p| p.day()).collect::<HashSet<_>>().len());
        // Minute by minute it is the same map, but for what is cut from a minute at the ends.
        for (d, day) in h.hours.iter().enumerate() {
            for (hour, &ms) in day.iter().enumerate() {
                let within = |day: i64| {
                    let start = day * DAY + hour as i64 * HOUR;
                    these.iter().map(|p| (p.end().min(start + HOUR) - p.local().max(start)).max(0) as u64).sum::<u64>()
                };
                assert_eq!(ms, (from..to).filter(|day| (day + 3) % 7 == d as i64).map(within).sum::<u64>(), "{d} {hour}")
            }
        }
        for (name, share) in &h.devices {
            let of: Vec<_> = these.iter().filter(|p| p.device == *name).collect();
            assert_eq!((share.plays as usize, share.ms), (of.len(), of.iter().map(|p| p.ms).sum()), "{name}")
        }
        assert_eq!(h.devices.iter().map(|d| d.1.plays).sum::<u32>(), h.plays);
        assert!(h.devices.windows(2).all(|w| w[0].1.ms >= w[1].1.ms));
        let known = |p: &&&Play| !p.from.is_empty() || p.ending != Ending::Unknown;
        assert_eq!(h.origins.iter().map(|o| o.1.plays as usize).sum::<usize>(), these.iter().filter(known).count());
        assert_eq!(h.origins.iter().map(|o| o.0).collect::<HashSet<_>>(), HashSet::from([Origin::Playlist, Origin::Album, Origin::Alone]));
        let here: Vec<_> = these.iter().filter(|p| p.device.is_empty() && p.ending != Ending::Unknown).collect();
        assert_eq!(h.skipped, (here.len() as u32, here.iter().filter(|p| p.ending == Ending::Skip).count() as u32));
        assert_eq!((h.playlists.len(), h.playlists[0].name.as_str(), h.playlists[0].uri.as_str()), (1, "Road trip", "spotify:playlist:p"));
        let (song, day) = h.again.clone().unwrap();
        let mut often: HashMap<(String, i64), u32> = HashMap::new();
        these.iter().for_each(|p| *often.entry((p.song(), p.day())).or_default() += 1);
        assert_eq!(song.plays, *often.values().max().unwrap());
        assert!(often.iter().any(|((_, d), n)| *d == day && *n == song.plays));
        // Every song of theirs was heard in the month before.
        assert_eq!(h.fresh.as_ref().map(|f| f.artists), Some(0));
        assert_eq!(of(&[]).habits(from, to, &[]), Habits { from, to, ..Default::default() });
    }

    /// A play of `title` by `artist` that began `minute` minutes into `day`, `tz` minutes east of
    /// UTC, and lasted `minutes`.
    fn play(title: &str, artist: &str, day: i64, minute: i64, tz: i32, minutes: u64) -> Play {
        Play {
            at: (day * DAY + (minute - i64::from(tz)) * 60_000) as u64,
            ms: minutes * 60_000,
            tz,
            uri: format!("spotify:track:{title}"),
            title: title.into(),
            artists: vec![ArtistRef { uri: format!("spotify:artist:{artist}"), name: artist.into() }],
            ..Default::default()
        }
    }

    #[test]
    fn songs_in_a_row_are_heard_in_one_go() {
        let day = model::days_from_civil(2026, 12, 30);
        let heard = [
            play("a", "Ada", day, 600, 180, 5),
            play("b", "Ada", day, 606, 180, 4),
            // A phone plays along for a while, in another time zone.
            play("c", "Bo", day, 608 - 180, 0, 6),
            // Twenty minutes later it is another time.
            play("d", "Bo", day, 634, 180, 9),
            // Over midnight.
            play("e", "Cy", day, 1_430, 180, 11),
            play("f", "Cy", day + 1, 3, 180, 1),
        ];
        let h = of(&heard).habits(day, day + 2, &[]);
        let at = |minute: i64| day * DAY + minute * 60_000;
        assert_eq!(h.longest, Some(Sitting { from: at(600), to: at(614), ms: 13 * 60_000, plays: 3 }));
        let night = of(&heard[4..]).habits(day, day + 2, &[]).longest.unwrap();
        assert_eq!((night.from, night.to, night.plays), (at(1_430), at(1_444), 2));
        assert_eq!(night.ms, 12 * 60_000);
        assert_eq!(h.again, None, "nothing twice");
        assert_eq!(h.fresh, None, "nothing before");
    }

    #[test]
    fn what_was_never_heard_before_is_new() {
        let day = model::days_from_civil(2026, 12, 30);
        let old = play("Old", "Ada", day - 9, 600, 180, 3);
        let live = play("Live", "Dee", day, 900, 180, 1);
        let mut again = play("Old", "Ada", day, 600, 180, 3);
        again.uri = "ytm:old".into();
        let heard = [old, again, play("New", "Ada", day, 610, 180, 3), play("New", "Ada", day, 620, 180, 3), play("Else", "Bo", day, 630, 180, 3)];
        let f = of(&heard).habits(day, day + 1, &[live]).fresh.unwrap();
        assert_eq!((f.songs, f.artists), (3, 2), "New, Else and Live, of Bo and Dee");
        assert_eq!(f.top_songs.iter().map(|s| (s.name.as_str(), s.plays)).collect::<Vec<_>>(), [("New", 2), ("Else", 1), ("Live", 1)]);
        assert_eq!(f.top_artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Bo", "Dee"]);
    }

    #[test]
    fn where_a_song_played_from() {
        let of = |from: &str, source: &str, ending| {
            let way = Way { device: String::new(), via: String::new(), from: from.into(), from_name: String::new(), source: source.into(), shuffle: false, jam: false };
            Origin::of(&way, ending)
        };
        for (from, origin) in [
            ("spotify:playlist:1", Origin::Playlist),
            ("spotify:user:me:playlist:1", Origin::Playlist),
            ("ytm:playlist:1", Origin::Playlist),
            (LIKED, Origin::Liked),
            (LIKED_SONGS_URI, Origin::Liked),
            ("spotify:user:me:collection", Origin::Liked),
            ("spotify:album:1", Origin::Album),
            ("spotify:artist:1", Origin::Artist),
            ("spotify:show:1", Origin::Show),
            (LOCAL, Origin::Files),
            ("spotify:station:track:1", Origin::Other),
            ("", Origin::Alone),
        ] {
            assert_eq!(of(from, "", Ending::Done), Some(origin), "{from}")
        }
        assert_eq!(of("", "", Ending::Unknown), None, "kept before it was told");
        assert_eq!(of("", stats::QUEUE, Ending::Unknown), Some(Origin::Queue));
        assert_eq!(of("spotify:album:1", stats::AUTOPLAY, Ending::Done), Some(Origin::Autoplay), "after the album, not of it");
    }

    #[test]
    fn a_song_and_an_album_have_their_own_sums() {
        let today = model::days_from_civil(2026, 12, 30);
        let plays = many(9_000, today - 500, today + 1);
        let all = of(&plays);
        let year = model::days_from_civil(2026, 1, 1);
        let lists = all.lists((year, year, model::days_from_civil(2027, 1, 1)), &[]);
        for n in [3, 8, 41, 122, 299] {
            let some = plays.iter().find(|p| p.title == format!("Song {n}")).unwrap();
            let (uri, song) = (some.uri.clone(), some.song());
            let theirs: Vec<&Play> = plays.iter().filter(|p| p.song() == song).collect();
            let m = all.own(&Own::Song { uri, song: song.clone() }, 2026, &[]).unwrap();
            assert_eq!((m.plays as usize, m.ms), (theirs.len(), theirs.iter().map(|p| p.ms).sum()), "{n}");
            assert_eq!(m.first_day, theirs.iter().map(|p| p.day()).min().unwrap());
            assert_eq!(m.song, None);
            let place = lists.songs.iter().find(|l| l.line.name == some.title).unwrap().place[0];
            assert_eq!(m.rank, Some(place as usize));
            let on = |day: i64| theirs.iter().filter(|p| p.day() == day).count() as u32;
            let most = theirs.iter().map(|p| (on(p.day()), p.day())).max().unwrap();
            assert_eq!(m.most, (most.0 > 1).then_some((most.1, most.0)));
        }
        let uri = "spotify:album:7";
        let theirs: Vec<&Play> = plays.iter().filter(|p| p.album.as_ref().is_some_and(|a| a.uri == uri)).collect();
        let m = all.own(&Own::Album(uri.into()), 2026, &[]).unwrap();
        assert_eq!((m.plays as usize, m.ms, m.most), (theirs.len(), theirs.iter().map(|p| p.ms).sum(), None));
        assert_eq!(m.rank, Some(lists.albums.iter().find(|l| l.line.uri == uri).unwrap().place[0] as usize));
        let (_, title, n) = m.song.unwrap();
        let count = |t: &str| theirs.iter().filter(|p| p.title == t).count() as u32;
        assert!(count(&title) <= n && theirs.iter().all(|p| count(&p.title) <= n));
        // One that was never heard, and one that plays for the first time.
        let new = play("Nobody knows", "Zed", today, 600, 180, 2);
        let own = Own::Song { uri: new.uri.clone(), song: new.song() };
        assert_eq!(all.own(&own, 2026, &[]), None);
        assert_eq!(all.own(&Own::Album(String::new()), 2026, &[]), None, "an album without an address is no page");
        let m = all.own(&own, 2026, &[new]).unwrap();
        assert_eq!((m.plays, m.first_day, m.most), (1, today, None));
        assert_eq!(all.own(&own, 2025, &[]), None);
    }

    #[test]
    fn a_search_reads_past_marks_and_capitals() {
        assert_eq!(fold("Şarkı İSTANBUL ığüşöç"), "sarki istanbul igusoc");
        assert_eq!(fold("Beyoncé – Déjà Vu"), "beyonce – deja vu");
        assert_eq!(fold("Don’t"), "don't");
        assert_eq!(fold("Ода 雨宿り"), "ода 雨宿り");
    }
}