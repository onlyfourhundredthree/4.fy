//! Every play in memory, held small, and the summaries of the Stats page worked out from them.
//!
//! A song played a hundred times is kept once, and so is the list it played from: a play is a row
//! of 24 bytes that points at both. The files of `stats/` are read once, by [`crate::history`],
//! and a summary of any span goes over the rows, not over the files.
use super::*;
use stats::{better, Ending, Play, Ranked, Span, Summary, DAY};
use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};

const HOUR: i64 = 3_600_000;
/// Lines of a top list.
const TOP: usize = 10;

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
/// A line of a top list in the making.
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
}
fn top<'a>(lines: impl Iterator<Item = Line<'a>>) -> Vec<Ranked> {
    let mut all: Vec<Line> = lines.collect();
    all.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.ms.cmp(&a.ms)).then_with(|| a.name.cmp(b.name)));
    all.truncate(TOP);
    let detail = |l: &Line| if l.artists.is_empty() { l.by.1.to_owned() } else { names(l.artists) };
    all.iter().map(|l| Ranked { uri: l.uri.into(), name: l.name.into(), detail: detail(l), art: l.art.into(), plays: l.plays, ms: l.ms }).collect()
}
fn names(artists: &[ArtistRef]) -> String {
    artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")
}
/// How an artist or an album is told apart: by the address, or else by the name alone.
fn key<'a>(uri: &'a str, name: &str) -> Cow<'a, str> {
    if uri.is_empty() { Cow::Owned(name.to_lowercase()) } else { Cow::Borrowed(uri) }
}

/// The moments the bars of a span begin at, and the one the last of them ends at.
fn edges(span: Span, from: i64, to: i64) -> Vec<i64> {
    match span {
        Span::Day => (0..=24).map(|h| from * DAY + h * HOUR).collect(),
        Span::Week | Span::Month => (from..=to).map(|d| d * DAY).collect(),
        Span::Year => {
            let y = model::civil_from_days(from).0;
            (0..=12).map(|m| model::days_from_civil(y + m / 12, m % 12 + 1, 1) * DAY).collect()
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
    fn play(&self, r: &Row) -> Play {
        let (what, way) = (self.whats.all[r.what as usize].clone(), self.ways.all[r.way as usize].clone());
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
        self.rows.iter().rev().any(|r| r.at == p.at && self.whats.all[r.what as usize].uri == p.uri)
    }

    /// The summary of the days from `from` up to `to`, and of how long was heard in those from
    /// `was` up to `from`, to compare. When the span is still going on at `now`, only what was
    /// heard up to the same point of the span before counts: this morning goes with yesterday
    /// morning, not with all of it. The plays in `live` go on now, and are not in here yet.
    pub fn summary(&self, span: Span, (was, from, to): (i64, i64, i64), now: Option<i64>, live: &[Play]) -> Summary {
        let (start, stop) = (from * DAY, to * DAY);
        // A shorter month or year before is whole once its length is past.
        let cut = now.map_or(i64::MAX, |now| (was * DAY + (now - start)).min(start));
        let edges = edges(span, from, to);
        let mut bars = vec![0; edges.len().saturating_sub(1)];
        let mut heard = Vec::new();
        let mut before = 0;
        let mut going = Ledger::default();
        live.iter().for_each(|p| going.add(p));
        let mut told: Vec<(&What, Sum)> = Vec::new();
        for l in [self, &going] {
            let mut sums = vec![Sum::default(); l.whats.all.len()];
            for r in &l.rows {
                let began = r.local();
                let ended = began + i64::from(r.ms);
                if began < was * DAY || began >= stop {
                    continue;
                }
                if began < start {
                    // Of the span before. What was heard of it in this one is on its chart.
                    before += u64::try_from(ended.min(cut) - began).unwrap_or(0);
                    if ended <= start {
                        continue;
                    }
                } else {
                    let s = &mut sums[r.what as usize];
                    s.first = if s.plays == 0 { r.at } else { s.first.min(r.at) };
                    s.last = s.last.max(r.at);
                    s.plays += 1;
                    s.ms += u64::from(r.ms)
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
                if span == Span::Day {
                    heard.push(l.play(r))
                }
            }
            told.extend(l.whats.all.iter().zip(sums).filter(|(_, s)| s.plays > 0))
        }
        heard.sort_by_key(|p| p.at);
        // The latest play of a song, an artist or an album leaves its name and cover.
        told.sort_by_key(|(_, s)| s.last);
        // The song of each address, by the name it was last heard under.
        let mut song_of: HashMap<&str, &str> = HashMap::new();
        for (w, _) in told.iter().rev() {
            song_of.entry(&w.uri).or_insert(&w.song);
        }
        let mut songs: HashMap<&str, Line> = HashMap::new();
        let mut artists: HashMap<Cow<str>, Line> = HashMap::new();
        let mut albums: HashMap<Cow<str>, Line> = HashMap::new();
        let (mut ms, mut plays) = (0, 0);
        for (w, s) in &told {
            ms += s.ms;
            plays += s.plays;
            let song = songs.entry(song_of[w.uri.as_str()]).or_default();
            song.add(&w.title, &w.art, s);
            song.artists = &w.artists;
            if better(&w.uri, song.uri) {
                song.uri = &w.uri
            }
            for a in w.artists.iter().filter(|a| !a.name.is_empty()) {
                let artist = artists.entry(key(&a.uri, &a.name)).or_default();
                artist.add(&a.name, &w.art, s);
                artist.uri = &a.uri
            }
            if let Some(a) = w.album.as_ref().filter(|a| !a.name.is_empty()) {
                let album = albums.entry(key(&a.uri, &a.name)).or_default();
                album.add(&a.name, &w.art, s);
                album.uri = &a.uri;
                // The artist of the first of its songs that was heard.
                let by = w.artists.first().map_or("", |a| a.name.as_str());
                if !by.is_empty() && (album.by.1.is_empty() || s.first < album.by.0) {
                    album.by = (s.first, by)
                }
            }
        }
        Summary {
            span,
            from,
            to,
            ms,
            plays,
            songs: songs.len(),
            artists: artists.len(),
            top_songs: top(songs.into_values()),
            top_artists: top(artists.into_values()),
            top_albums: top(albums.into_values()),
            bars,
            before,
            heard,
        }
    }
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
            span,
            from,
            to,
            ms: order.iter().map(|p| p.ms).sum(),
            plays: order.len() as u32,
            songs: songs.len(),
            artists: artists.len(),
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
}
