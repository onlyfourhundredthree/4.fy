//! All that was heard on this computer, summed up: the time and the plays of each day, for the
//! calendar and the streak of the Stats page, and what each artist was to the listener, for the
//! page of the artist and the Now Playing panel. With them is every play, held small, for the
//! summaries of the Stats page (see [`crate::ledger`]).
//!
//! The files of `stats/` are read once, away from the window, when one of those is first shown or
//! when a play is kept before that. Every play kept later is added to the sums, so they are never
//! read again while Fourify runs.
use super::*;
use rust_glass::context::{Cursor, Sense};
use stats::Play;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Weeks of the calendar: a year, and the week it began in.
pub const WEEKS: i64 = 53;
/// The place of an artist among all of them is told up to this one.
const RANKED: usize = 50;
pub(crate) const LONG_WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
/// A streak that grew longer ago than this is no news when the window gets its next frame.
const NEWS: u64 = 5_000;

/// What was heard in a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Day {
    pub ms: u64,
    pub plays: u32,
}

/// What was heard of an artist.
#[derive(Clone, Debug, PartialEq)]
pub struct Artist {
    pub name: String,
    /// When the play that gave the name began. A later one names them anew.
    named: u64,
    /// When they were first heard, in milliseconds since 1970 (UTC), and that day on the
    /// calendar of this computer.
    pub first: u64,
    pub first_day: i64,
    pub ms: u64,
    pub plays: u32,
    /// The plays and the time of each of their songs, by its address.
    songs: HashMap<String, (u32, u64)>,
    /// The time heard in each month, counted as `year * 12 + month - 1`, and in each year.
    months: BTreeMap<i64, u64>,
    years: BTreeMap<i64, u64>,
}

/// The sums of every play. Plays may come in any order: the sums are the same.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// Each day with plays, counted from 1970-01-01 on the calendar of this computer.
    pub days: BTreeMap<i64, Day>,
    /// By [`key`].
    pub artists: HashMap<String, Artist>,
    /// The title of each song as it was last heard, when that began, and what tells the song
    /// apart, the same for each of its addresses.
    titles: HashMap<String, (u64, String, String)>,
    /// Every play.
    pub plays: ledger::Ledger,
}

/// How an artist is told apart, as the summaries of the Stats page do: by the address, or by the
/// name alone for the artist of a file of this computer.
pub fn key(uri: &str, name: &str) -> String {
    if uri.is_empty() { name.to_lowercase() } else { uri.to_owned() }
}

/// Days in a row with something heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Streak {
    /// Up to today, or up to yesterday while nothing was heard today yet.
    pub current: u32,
    /// The most of them, and their first and last day. Of two as long, the later one.
    pub longest: u32,
    pub from: i64,
    pub to: i64,
}

/// What the listener has had of an artist, a song or an album, for the page of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mine {
    pub first_day: i64,
    pub ms: u64,
    pub plays: u32,
    /// The song of the artist or the album heard most often: its address, its title and its plays.
    pub song: Option<(String, String, u32)>,
    /// The month they were heard longest in, as `year * 12 + month - 1`, and that time.
    pub month: Option<(i64, u64)>,
    /// The place of the artist among all of them by the time heard in the year asked for, or that
    /// of the song or the album by the plays, from 1.
    pub rank: Option<usize>,
    /// The day a song was heard most often in, and its plays then, when there were two or more.
    pub most: Option<(i64, u32)>,
}

impl History {
    pub fn add(&mut self, p: &Play) {
        self.plays.add(p);
        let day = p.day();
        let d = self.days.entry(day).or_default();
        d.ms += p.ms;
        d.plays += 1;
        let (y, m, _) = model::civil_from_days(day);
        let month = y * 12 + m - 1;
        match self.titles.get_mut(&p.uri) {
            Some(t) if t.0 > p.at => {}
            Some(t) => *t = (p.at, p.title.clone(), p.song()),
            None => {
                self.titles.insert(p.uri.clone(), (p.at, p.title.clone(), p.song()));
            }
        }
        // An artist named twice on a song heard it once.
        let mut seen: Vec<String> = Vec::with_capacity(p.artists.len());
        for a in p.artists.iter().filter(|a| !a.name.is_empty()) {
            let key = key(&a.uri, &a.name);
            if seen.contains(&key) {
                continue;
            }
            let e = self.artists.entry(key.clone()).or_insert_with(|| Artist {
                name: String::new(),
                named: 0,
                first: u64::MAX,
                first_day: i64::MAX,
                ms: 0,
                plays: 0,
                songs: HashMap::new(),
                months: BTreeMap::new(),
                years: BTreeMap::new(),
            });
            seen.push(key);
            if e.name.is_empty() || p.at >= e.named {
                e.name.clone_from(&a.name);
                e.named = p.at
            }
            if p.at < e.first {
                (e.first, e.first_day) = (p.at, day)
            }
            e.ms += p.ms;
            e.plays += 1;
            match e.songs.get_mut(&p.uri) {
                Some(s) => *s = (s.0 + 1, s.1 + p.ms),
                None => {
                    e.songs.insert(p.uri.clone(), (1, p.ms));
                }
            }
            *e.months.entry(month).or_default() += p.ms;
            *e.years.entry(y).or_default() += p.ms;
        }
    }

    /// Every play of the month files in `dir`. A line that is broken is left out.
    pub fn scan(dir: &Path) -> Self {
        let mut h = Self::default();
        let Ok(entries) = fs::read_dir(dir) else { return h };
        let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| is_month_file(p)).collect();
        files.sort();
        for f in files {
            let Ok(bytes) = fs::read(&f) else { continue };
            for p in String::from_utf8_lossy(&bytes).lines().filter_map(|l| serde_json::from_str::<Play>(l).ok()) {
                h.add(&p)
            }
        }
        h
    }

    fn heard(&self, day: i64) -> bool {
        self.days.get(&day).is_some_and(|d| d.plays > 0)
    }
    /// The days in a row with plays that end with `day`.
    fn run(&self, day: i64) -> u32 {
        let mut n = 0;
        while self.heard(day - i64::from(n)) {
            n += 1
        }
        n
    }
    pub fn streak(&self, today: i64) -> Streak {
        let current = if self.heard(today) { self.run(today) } else { self.run(today - 1) };
        let mut s = Streak { current, ..Default::default() };
        let mut from = i64::MIN;
        let mut last = i64::MIN;
        for (&day, _) in self.days.iter().filter(|(_, d)| d.plays > 0) {
            if last == i64::MIN || last + 1 != day {
                from = day
            }
            last = day;
            let n = (day - from + 1) as u32;
            if n >= s.longest {
                (s.longest, s.from, s.to) = (n, from, day)
            }
        }
        s
    }
    /// When the play just added to `day` is its first one, the days in a row it makes, if two
    /// or more.
    pub fn new_streak(&self, day: i64) -> Option<u32> {
        (self.days.get(&day)?.plays == 1).then(|| self.run(day)).filter(|&n| n >= 2)
    }

    /// The days alone, with the plays in `live`, which go on now and are not in the sums yet.
    pub fn days_with(&self, live: &[Play]) -> History {
        let mut with = History { days: self.days.clone(), ..Default::default() };
        live.iter().for_each(|p| with.add(p));
        with
    }
    /// What was heard of the artist of `key`, and their place among all artists in `year`. The
    /// plays in `live` go on now, and are not in the sums yet.
    pub fn mine(&self, key: &str, year: i64, live: &[Play]) -> Option<Mine> {
        let theirs = |p: &&Play| p.artists.iter().any(|a| !a.name.is_empty() && self::key(&a.uri, &a.name) == key);
        let mut live = live.iter().filter(theirs).peekable();
        if live.peek().is_none() {
            return self.mine_of(self.artists.get(key)?, &self.titles, year);
        }
        // The sums of this artist alone, with what plays now.
        let mut with = History::default();
        if let Some(a) = self.artists.get(key) {
            with.titles = a.songs.keys().filter_map(|uri| Some((uri.clone(), self.titles.get(uri)?.clone()))).collect();
            with.artists.insert(key.to_owned(), a.clone());
        }
        live.for_each(|p| with.add(p));
        self.mine_of(with.artists.get(key)?, &with.titles, year)
    }
    fn mine_of(&self, a: &Artist, titles: &HashMap<String, (u64, String, String)>, year: i64) -> Option<Mine> {
        // The addresses of a song together: its plays, its time, and its address and title of the
        // latest one. That of Spotify is the one to open, if it has one.
        let mut songs: HashMap<&str, (u32, u64, (bool, u64, &str), &str)> = HashMap::new();
        for (uri, &(plays, ms)) in &a.songs {
            let (at, title, song) = titles.get(uri).map_or((0, "", uri.as_str()), |t| (t.0, t.1.as_str(), t.2.as_str()));
            let address = (uri.starts_with("spotify:"), at, uri.as_str());
            let s = songs.entry(song).or_insert((0, 0, address, title));
            (s.0, s.1) = (s.0 + plays, s.1 + ms);
            if address >= s.2 {
                (s.2, s.3) = (address, title)
            }
        }
        // Of two heard as often, the longer one, and else the first address, so that it does
        // not change from frame to frame.
        let song = songs
            .values()
            .max_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(&y.1)).then_with(|| y.2 .2.cmp(x.2 .2)))
            .map(|(plays, _, (_, _, uri), title)| ((*uri).to_owned(), (*title).to_owned(), *plays));
        let month = a.months.iter().max_by(|x, y| x.1.cmp(y.1).then(y.0.cmp(x.0))).map(|(&m, &ms)| (m, ms));
        let this = a.years.get(&year).copied().unwrap_or(0);
        let rank = (this > 0).then(|| 1 + self.artists.values().filter(|o| o.years.get(&year).is_some_and(|&ms| ms > this)).count());
        Some(Mine { first_day: a.first_day, ms: a.ms, plays: a.plays, song, month, rank, most: None })
    }
    /// The first day with something heard, also of the plays in `live`.
    pub fn first_day(&self, live: &[Play]) -> Option<i64> {
        self.days.keys().next().copied().into_iter().chain(live.iter().map(Play::day)).min()
    }
}

/// `2026-12.jsonl`, and nothing else.
pub(crate) fn is_month_file(p: &Path) -> bool {
    let Some(n) = p.file_name().and_then(|n| n.to_str()) else { return false };
    let b = n.as_bytes();
    n.len() == 13 && n.ends_with(".jsonl") && b[4] == b'-' && b[..4].iter().chain(&b[5..7]).all(u8::is_ascii_digit)
}

/// The shades between which the days of the listener fall in four groups as large, so that the
/// calendar of one who listens a little has as many shades as that of one who listens all day.
pub fn thresholds(ms: impl Iterator<Item = u64>) -> [u64; 3] {
    let mut v: Vec<u64> = ms.filter(|&m| m > 0).collect();
    if v.is_empty() {
        return [u64::MAX; 3];
    }
    v.sort_unstable();
    let n = v.len();
    [v[n / 4], v[n / 2], v[3 * n / 4]]
}
/// 0 for a day without anything heard, up to 4 for the longest ones.
pub fn shade(ms: u64, t: &[u64; 3]) -> u8 {
    if ms == 0 {
        return 0;
    }
    1 + t.iter().filter(|&&x| ms >= x).count() as u8
}

/// The calendar of the Stats page, worked out once for each change.
#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    /// The Monday of its first week.
    pub start: i64,
    pub today: i64,
    /// Each day from `start` up to today, with its shade.
    pub days: Vec<(Day, u8)>,
    pub streak: Streak,
    /// Nothing was ever heard.
    pub empty: bool,
}
impl Calendar {
    pub fn of(h: &History, today: i64) -> Self {
        let monday = today - (today + 3).rem_euclid(7);
        let start = monday - 7 * (WEEKS - 1);
        let mut days = vec![Day::default(); (today - start + 1) as usize];
        for (&d, &v) in h.days.range(start..=today) {
            days[(d - start) as usize] = v
        }
        let t = thresholds(days.iter().map(|d| d.ms));
        let days = days.into_iter().map(|d| (d, shade(d.ms, &t))).collect();
        Self { start, today, days, streak: h.streak(today), empty: h.days.is_empty() }
    }
    pub fn day(&self, day: i64) -> Option<(Day, u8)> {
        usize::try_from(day - self.start).ok().and_then(|i| self.days.get(i).copied())
    }
}

struct State {
    history: Option<Arc<History>>,
    /// Somebody reads the files.
    loading: bool,
}
/// The sums, shared with the window.
pub struct Index {
    /// Held while a play is written and added, and while the files are read. A play kept while
    /// they are read waits, and is added to what was read. One kept before is in the files read.
    write: Mutex<()>,
    state: Mutex<State>,
    /// Grows with every change. 0 until the files were read.
    version: AtomicU64,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
impl Index {
    pub const fn new() -> Self {
        Self { write: Mutex::new(()), state: Mutex::new(State { history: None, loading: false }), version: AtomicU64::new(0) }
    }
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
    pub fn get(&self) -> Option<Arc<History>> {
        lock(&self.state).history.clone()
    }
    /// Whether the files are to be read now: the first time something asks.
    fn ask(&self) -> bool {
        let mut s = lock(&self.state);
        let first = s.history.is_none() && !s.loading;
        s.loading |= first;
        first
    }
    fn publish(&self, h: Arc<History>) {
        let mut s = lock(&self.state);
        (s.history, s.loading) = (Some(h), false);
        self.version.fetch_add(1, Ordering::AcqRel);
    }
    /// Reads the files, unless that was done meanwhile.
    pub fn load(&self, dir: &Path) {
        let _write = lock(&self.write);
        if lock(&self.state).history.is_none() {
            self.publish(Arc::new(History::scan(dir)))
        }
    }
    /// Keeps a play in the file of its month and adds it. Before the files were read, they are
    /// read now with `load`, or else later with the play among them. Returns the days in a row
    /// the play makes when it is the first one of its day.
    pub fn record(&self, dir: &Path, p: &Play, load: bool) -> io::Result<Option<u32>> {
        let _write = lock(&self.write);
        stats::keep(dir, p)?;
        let mut s = lock(&self.state);
        if let Some(h) = &mut s.history {
            // A copy only when the window holds the sums at this moment.
            Arc::make_mut(h).add(p);
            self.version.fetch_add(1, Ordering::AcqRel);
            return Ok(h.new_streak(p.day()));
        }
        if !load {
            return Ok(None);
        }
        s.loading = true;
        drop(s);
        let h = Arc::new(History::scan(dir));
        self.publish(h.clone());
        Ok(h.new_streak(p.day()))
    }
    /// Keeps the plays that are not in the files yet, and adds them: those heard elsewhere, or
    /// lost when Fourify could not close. A play is kept when `same` tells it is of none kept
    /// before. Returns how many were kept.
    pub fn record_new(&self, dir: &Path, plays: &[Play], same: fn(&Play, &Play) -> bool) -> io::Result<usize> {
        let _write = lock(&self.write);
        let (Some(first), Some(last)) = (plays.iter().map(Play::day).min(), plays.iter().map(Play::day).max()) else { return Ok(0) };
        // Of those kept before, not of each other: a song on repeat is a play each time.
        let kept = stats::plays(dir, first - 1, last + 2);
        let mut n = 0;
        for p in plays.iter().filter(|p| !kept.iter().any(|q| same(p, q))) {
            stats::keep(dir, p)?;
            n += 1;
            if let Some(h) = &mut lock(&self.state).history {
                Arc::make_mut(h).add(p);
                self.version.fetch_add(1, Ordering::AcqRel);
            }
        }
        Ok(n)
    }
    /// Changes the files in `dir` with `change`, which nothing writes to meanwhile, and which
    /// tells how many plays it changed. The sums are read again then; the window has the ones
    /// before until they are there.
    pub fn rewrite(&self, dir: &Path, change: impl FnOnce() -> io::Result<usize>) -> io::Result<usize> {
        let _write = lock(&self.write);
        let out = change();
        if !matches!(out, Ok(0)) && self.get().is_some() {
            self.publish(Arc::new(History::scan(dir)))
        }
        out
    }
}

static INDEX: Index = Index::new();

/// The sums, once the files were read. The first ask has them read on a thread of its own, which
/// wakes the window when they are there.
pub fn history(ctx: &mut Context) -> Option<Arc<History>> {
    let h = INDEX.get();
    if h.is_none() {
        if INDEX.ask() {
            let dir = stats::folder();
            let read = std::thread::Builder::new().name("Stats index".into()).spawn(move || {
                INDEX.load(&dir);
                tray::wake()
            });
            if read.is_err() {
                lock(&INDEX.state).loading = false
            }
        }
        // Without a window there is nothing to wake.
        ctx.request_repaint_after(Duration::from_millis(150))
    }
    h
}

/// Something worked out of the sums on a thread of its own, as it may take longer than a frame.
/// What was there before stays until the new one is.
pub struct Worked<K, T> {
    shown: Option<(K, Arc<T>)>,
    asked: Option<(K, mpsc::Receiver<T>)>,
}
impl<K, T> Default for Worked<K, T> {
    fn default() -> Self {
        Self { shown: None, asked: None }
    }
}
impl<K: Copy + PartialEq, T: Send + 'static> Worked<K, T> {
    /// What `work` makes of the sums for `key`, or what it made for a key before that is of the
    /// `same` choice, and whether a newer one is on its way.
    pub fn get(&mut self, ctx: &mut Context, key: K, same: fn(&K, &K) -> bool, work: impl FnOnce(&History) -> T + Send + 'static) -> (Option<Arc<T>>, bool) {
        match self.asked.as_ref().map(|(k, rx)| (*k, rx.try_recv())) {
            Some((k, Ok(v))) => {
                self.shown = Some((k, Arc::new(v)));
                self.asked = None
            }
            Some((_, Err(mpsc::TryRecvError::Disconnected))) => self.asked = None,
            _ => {}
        }
        let fresh = self.shown.as_ref().is_some_and(|(k, _)| *k == key);
        // One of the same choice on its way is shown first, however old it is by then: a song that
        // plays makes it old all the time.
        if !fresh && !self.asked.as_ref().is_some_and(|(k, _)| same(k, &key)) {
            if let Some(h) = history(ctx) {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(work(&h));
                });
                self.asked = Some((key, rx))
            }
        }
        (self.shown.as_ref().filter(|(k, _)| same(k, &key)).map(|(_, v)| v.clone()), !fresh)
    }
}

/// The streak that has just grown, and when.
static GREW: Mutex<Option<(u32, u64)>> = Mutex::new(None);
static TELL: AtomicBool = AtomicBool::new(false);
/// The last day whose streak was told of.
static TOLD: AtomicI64 = AtomicI64::new(i64::MIN);

/// Keeps a play that has ended and adds it, on the thread that follows the player. The first
/// play of today that makes two days or more in a row is told of once.
pub fn record(dir: &Path, p: &Play) {
    let Ok(Some(n)) = INDEX.record(dir, p, true) else { return };
    let day = p.day();
    if day == stats::today() && TOLD.swap(day, Ordering::Relaxed) != day {
        *lock(&GREW) = Some((n, session::now_ms()));
        TELL.store(true, Ordering::Release);
        tray::wake()
    }
}
/// Keeps the play that ends as Fourify closes, without reading the files for it.
pub fn record_last(dir: &Path, p: &Play) {
    let _ = INDEX.record(dir, p, false);
}
/// Keeps the plays that are not kept yet, by `same`, without telling of a streak. Returns how
/// many.
pub fn record_new(dir: &Path, plays: &[Play], same: fn(&Play, &Play) -> bool) -> io::Result<usize> {
    INDEX.record_new(dir, plays, same)
}
/// Changes the files of the plays in `dir` with `change`, which nothing writes to meanwhile, and
/// which tells how many plays it changed.
pub fn rewrite(dir: &Path, change: impl FnOnce() -> io::Result<usize>) -> io::Result<usize> {
    INDEX.rewrite(dir, change)
}
/// Grows with every change of the sums. 0 until the files were read.
pub fn version() -> u64 {
    INDEX.version()
}

/// Tells of a streak that has just grown, in a frame of the window. A hidden or minimized window
/// gets none, and when it is shown again, the news is old and left untold.
pub fn announce(ctx: &mut Context) {
    if !TELL.load(Ordering::Acquire) || !TELL.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some((n, at)) = lock(&GREW).take() else { return };
    if session::now_ms().saturating_sub(at) <= NEWS {
        ctx.toast(Some(Icon::Sparkles), tf("Your streak is now {count} days", &[("count", &format_count(u64::from(n)))]))
    }
}

/// How often what the window keeps of the sums is worked out again while a song plays, which
/// counts in them at once.
const LIVE: u64 = 10_000;

/// What the window keeps worked out from the sums, until they change or the day does.
#[derive(Default)]
pub struct Cache {
    key: Now,
    calendar: Option<Arc<Calendar>>,
    mine: HashMap<String, Option<Arc<Mine>>>,
    /// Of songs and albums, whose place among all of them takes longer to work out.
    own: HashMap<ledger::Own, Worked<Now, Option<Mine>>>,
}
/// The sums, the day, and what plays.
type Now = (u64, i64, stats::Live);
impl Cache {
    /// Whether the sums are there. They are asked for when not.
    fn fresh(&mut self, ctx: &mut Context) -> bool {
        let key = (INDEX.version(), stats::today(), stats::live_key(LIVE, i64::MAX));
        if key.0 == 0 {
            history(ctx);
            return false;
        }
        if self.key != key {
            self.key = key;
            self.calendar = None;
            self.mine.clear()
        }
        true
    }
    pub fn calendar(&mut self, ctx: &mut Context) -> Option<Arc<Calendar>> {
        if !self.fresh(ctx) {
            return None;
        }
        if self.calendar.is_none() {
            let h = INDEX.get()?;
            self.calendar = Some(Arc::new(Calendar::of(&h.days_with(&stats::live(&h)), self.key.1)))
        }
        self.calendar.clone()
    }
    /// What the listener has had of the artist of `key`. Nothing when they never heard them.
    pub fn mine(&mut self, ctx: &mut Context, key: &str) -> Option<Arc<Mine>> {
        if !self.fresh(ctx) {
            return None;
        }
        if let Some(m) = self.mine.get(key) {
            return m.clone();
        }
        let h = INDEX.get()?;
        if self.mine.len() >= 64 {
            self.mine.clear()
        }
        let m = h.mine(key, model::civil_from_days(self.key.1).0, &stats::live(&h)).map(Arc::new);
        self.mine.insert(key.to_owned(), m.clone());
        m
    }
    /// What the listener has had of a song or an album, once it is worked out. Nothing when they
    /// never heard it.
    pub fn own(&mut self, ctx: &mut Context, own: ledger::Own) -> Option<Arc<Mine>> {
        if !self.fresh(ctx) {
            return None;
        }
        let key = self.key;
        if self.own.len() >= 16 && !self.own.contains_key(&own) {
            self.own.clear()
        }
        let of = own.clone();
        let (m, busy) = self.own.entry(own).or_default().get(ctx, key, |_, _| true, move |h| h.plays.own(&of, model::civil_from_days(key.1).0, &stats::live(h)));
        if busy {
            ctx.request_repaint_after(Duration::from_millis(60))
        }
        m.and_then(|m| (*m).clone()).map(Arc::new)
    }
}

/// Between the days of the calendar.
const GAP: f32 = 3.;
/// Room for the names of the days on the left, and for those of the months above.
const LEFT: f32 = 30.;
const TOP: f32 = 20.;
/// Smallest and largest day of the calendar.
const SMALLEST: f32 = 9.;
const LARGEST: f32 = 16.;

/// The weeks a page `w` wide has room for, the last ones, and the size of a day.
pub fn fit(w: f32) -> (usize, f32) {
    let room = (w - LEFT).max(0.) + GAP;
    let cell = room / WEEKS as f32 - GAP;
    if cell >= SMALLEST {
        (WEEKS as usize, cell.min(LARGEST))
    } else {
        ((room / (SMALLEST + GAP)).floor().max(1.) as usize, SMALLEST)
    }
}
pub(crate) fn shades() -> [Color; 5] {
    let accent = accent_color();
    [Color::white(0.07), accent.fade(0.3), accent.fade(0.5), accent.fade(0.74), accent]
}
/// "Thursday, March 12 · 1 hr 24 min · 23 plays", with the year when it is not this one.
fn day_text(day: i64, today: i64, v: Day) -> String {
    let (y, m, d) = model::civil_from_days(day);
    let weekday = tr(LONG_WEEKDAYS[(day + 3).rem_euclid(7) as usize]);
    let pattern = if y == model::civil_from_days(today).0 { "{weekday}, {month} {day}" } else { "{weekday}, {month} {day}, {year}" };
    let name = tf(pattern, &[("weekday", weekday), ("month", stats::month(m)), ("day", &d.to_string()), ("year", &y.to_string())]);
    if v.plays == 0 {
        format!("{name} · {}", tr("No plays"))
    } else {
        format!("{name} · {} · {}", format_duration_long(v.ms), i18n::tn("{count} play", "{count} plays", u64::from(v.plays)))
    }
}

/// The days of the last year, a column for each week from Monday, shaded by the time heard.
/// `chosen` is outlined. Returns the day that was pressed. Until the sums are there it keeps
/// their place.
pub fn calendar(ui: &mut Ui, cal: Option<&Calendar>, chosen: Option<i64>) -> Option<i64> {
    let (weeks, cell) = fit(ui.available_width());
    let step = cell + GAP;
    let a = row(ui, TOP + 7. * step - GAP);
    if !a.intersects(&ui.clip) {
        return None;
    }
    let grid = rect(a.left() + LEFT, a.top() + TOP, weeks as f32 * step - GAP, 7. * step - GAP);
    let round = (cell * 0.24).min(3.);
    let place = |w: i64, d: i64| rect(grid.left() + w as f32 * step, grid.top() + d as f32 * step, cell, cell);
    let Some(cal) = cal else {
        let mut p = ui.painter();
        for w in 0..weeks as i64 {
            for d in 0..7 {
                p.fill(place(w, d), round, Color::white(0.035))
            }
        }
        return None;
    };
    let first = cal.start + 7 * (WEEKS - weeks as i64);
    // The name of a month over the first week that begins in it. The first column may be the end
    // of one, too near the name of the next.
    let mut months: Vec<(i64, i64)> = Vec::new();
    for w in 0..weeks as i64 {
        let m = model::civil_from_days(first + 7 * w).1;
        if months.last().is_none_or(|l| l.1 != m) {
            months.push((w, m))
        }
    }
    if months.len() > 1 && months[1].0 < 3 {
        months.remove(0);
    }
    for (w, m) in months {
        text(ui, rect(grid.left() + w as f32 * step, a.top(), 3. * step + 10., 14.), &stats::short_month(m), 11.5, Weight::Medium, MUTED)
    }
    for d in [0, 2, 4] {
        let y = grid.top() + d as f32 * step + cell * 0.5;
        text(ui, rect(a.left(), y - 8., LEFT - 4., 16.), tr(stats::WEEKDAYS[d]), 11., Weight::Medium, MUTED)
    }
    let colors = shades();
    let mut p = ui.painter();
    for w in 0..weeks as i64 {
        for d in 0..7 {
            let Some((_, level)) = cal.day(first + 7 * w + d) else { break };
            p.fill(place(w, d), round, colors[usize::from(level.min(4))])
        }
    }
    let at = |day: i64| (day >= first && day <= cal.today).then(|| place((day - first) / 7, (day - first) % 7));
    if let Some(c) = chosen.and_then(at) {
        p.stroke(c.expand(1.5), round + 1.5, 1.5, WHITE.fade(0.9))
    }
    let id = ui.make_id("stats-calendar");
    let r = ui.interact(id, grid, Sense::Click);
    let pointer = ui.ctx.input.pointer.filter(|_| r.hovered)?;
    let (w, d) = (((pointer.x - grid.left()) / step).floor() as i64, ((pointer.y - grid.top()) / step).floor() as i64);
    if !(0..weeks as i64).contains(&w) || !(0..7).contains(&d) {
        return None;
    }
    let day = first + 7 * w + d;
    let (v, _) = cal.day(day)?;
    let c = place(w, d);
    ui.ctx.cursor = Cursor::Pointer;
    ui.painter().stroke(c, round, 1., WHITE.fade(0.7));
    tooltip(ui.ctx, id, c, &day_text(day, cal.today, v));
    r.clicked().then_some(day)
}

/// "Current streak: 12 days · Longest: 41 days", with the days of the longest one on hover.
pub fn streak_line(ui: &mut Ui, cal: Option<&Calendar>) {
    const SIZE: f32 = 13.5;
    let a = row(ui, 20.);
    let Some(s) = cal.filter(|c| !c.empty).map(|c| c.streak) else { return };
    let current = i18n::tn("Current streak: {count} day", "Current streak: {count} days", u64::from(s.current));
    let longest = format!(" · {}", i18n::tn("Longest: {count} day", "Longest: {count} days", u64::from(s.longest)));
    let w = ui.ctx.measure(&current, SIZE, Weight::Semibold).x.ceil().min(a.width());
    text(ui, sub(a, 0., 0., w + 1., a.height()), &current, SIZE, Weight::Semibold, WHITE);
    let rest = ui.ctx.measure(&longest, SIZE, Weight::Medium).x.ceil().min(a.width() - w);
    let place = sub(a, w, 0., rest + 1., a.height());
    text(ui, place, &longest, SIZE, Weight::Medium, MUTED);
    let id = ui.make_id("stats-streak");
    if s.longest > 0 && ui.interact(id, place, Sense::Hover).hovered {
        let range = if s.from == s.to { stats::date(s.from, true) } else { format!("{} – {}", stats::date(s.from, true), stats::date(s.to, true)) };
        tooltip(ui.ctx, id, place, &tf("Longest streak: {range}", &[("range", &range)]))
    }
}

/// "March 2025".
fn month_name(n: i64) -> String {
    format!("{} {}", stats::month(n.rem_euclid(12) + 1), n.div_euclid(12))
}
/// "14 h" from an hour on, "52 min" below.
pub(crate) fn hours(ms: u64) -> String {
    if ms >= 3_600_000 {
        tf("{count} h", &[("count", &format_count(ms / 3_600_000))])
    } else {
        format_duration_long(ms)
    }
}
/// "312 plays · 14 h", what was heard of an artist in a few words.
pub fn brief(m: &Mine) -> String {
    format!("{} · {}", i18n::tn("{count} play", "{count} plays", u64::from(m.plays)), hours(m.ms))
}
/// "312 plays · 14 h · since March 2025".
pub fn line(m: &Mine) -> String {
    let (y, mo, _) = model::civil_from_days(m.first_day);
    format!("{} · {}", brief(m), tf("since {date}", &[("date", &format!("{} {y}", stats::month(mo)))]))
}

/// What a page with the tiles of [`together`] is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    Artist,
    Song,
    Album,
}
/// What the listener and an artist, a song or an album have had, as tiles on the page of it.
/// Returns the address of the song that was pressed.
pub fn together(ui: &mut Ui, whose: Whose, name: &str, m: &Mine) -> Option<String> {
    ui.space(24.);
    let (title, rank) = match whose {
        Whose::Artist => (tf("You and {artist}", &[("artist", name)]), "Your #{n} artist this year"),
        Whose::Song => (tf("You and {name}", &[("name", name)]), "Your #{n} song this year"),
        Whose::Album => (tf("You and {name}", &[("name", name)]), "Your #{n} album this year"),
    };
    section_title(ui, &title);
    if let Some(n) = m.rank.filter(|&n| n <= RANKED) {
        let a = row(ui, 20.);
        text(ui, a, &tf(rank, &[("n", &n.to_string())]), 14., Weight::Regular, MUTED)
    }
    ui.space(12.);
    let plays = |n: u32| i18n::tn("{count} play", "{count} plays", u64::from(n));
    let mut facts = vec![
        (tr("First listened"), stats::date(m.first_day, true), String::new()),
        (tr("Total"), format_duration_long(m.ms), plays(m.plays)),
    ];
    let top = m.song.as_ref().filter(|s| !s.1.is_empty());
    if let Some((_, title, n)) = top {
        facts.push((tr("Most played"), title.clone(), plays(*n)))
    }
    if let Some((day, n)) = m.most {
        facts.push((tr("Most in one day"), plays(n), stats::date(day, true)))
    }
    if let Some((month, ms)) = m.month {
        facts.push((tr("Busiest month"), month_name(month), format_duration_long(ms)))
    }
    // The tile of the song opens it.
    let song = top.map(|s| s.0.as_str()).filter(|uri| Route::link(uri).is_some());
    tiles(ui, "you-and-song", &facts, song.map(|_| 2)).then(|| song.map(str::to_owned)).flatten()
}
/// Facts as tiles, each with what it is, its value and more of it. The one at `link` can be
/// pressed. Returns whether it was.
pub fn tiles(ui: &mut Ui, key: &str, facts: &[(&str, String, String)], link: Option<usize>) -> bool {
    let cols = if ui.available_width() < 560. { 2 } else { 4 };
    let mut pressed = false;
    for (n, b) in cells(ui, facts.len(), cols, vec2(12., 12.), 92.) {
        let (label, value, detail) = &facts[n];
        let mut lit = 0.;
        if link == Some(n) {
            let (r, h) = hit(ui, key, b, value);
            lit = h;
            pressed = r.clicked()
        }
        surface(ui, b, 16., lit);
        let w = b.width() - 36.;
        text(ui, sub(b, 18., 14., w, 18.), label, 13., Weight::Medium, MUTED);
        text(ui, sub(b, 18., 34., w, 28.), value, 19., Weight::Bold, WHITE);
        text(ui, sub(b, 18., 62., w, 18.), detail, 13., Weight::Regular, MUTED)
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use stats::DAY;
    use std::io::Write;

    const HOUR: i64 = 3_600_000;
    fn day(y: i64, m: i64, d: i64) -> i64 {
        model::days_from_civil(y, m, d)
    }
    /// A play that began `minute` minutes into `day` on a computer `tz` minutes east of UTC.
    fn play(song: &str, artists: &[&str], day: i64, minute: i64, tz: i32, ms: u64) -> Play {
        Play {
            at: (day * DAY + minute * 60_000 - i64::from(tz) * 60_000) as u64,
            ms,
            tz,
            uri: format!("spotify:track:{song}"),
            title: format!("Song {song}"),
            artists: artists.iter().map(|a| ArtistRef { uri: format!("spotify:artist:{a}"), name: (*a).into() }).collect(),
            ..Default::default()
        }
    }
    fn of(plays: &[Play]) -> History {
        let mut h = History::default();
        for p in plays {
            h.add(p)
        }
        h
    }
    /// A day for each of `days`, with one play.
    fn on(days: &[i64]) -> History {
        of(&days.iter().map(|&d| play("a", &["Ada"], d, 600, 180, 60_000)).collect::<Vec<_>>())
    }
    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!("fourify-history-{}", uuid::Uuid::new_v4()))
    }
    /// Plays of three artists over two years, some near midnight and some in other time zones.
    fn many() -> Vec<Play> {
        let start = day(2025, 1, 1);
        let mut seed = 7u64;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        (0..900)
            .map(|i| {
                let d = start + next(720) as i64;
                let who: &[&str] = match next(4) {
                    0 => &["Ada"],
                    1 => &["Bo"],
                    2 => &["Ada", "Cy"],
                    _ => &["Cy", "Cy"],
                };
                let tz = [180, 0, -300, 330][(i % 4) as usize];
                play(&next(12).to_string(), who, d, next(1440) as i64, tz, 30_000 + next(300_000))
            })
            .collect()
    }

    #[test]
    fn a_play_near_midnight_is_on_its_own_day() {
        let d = day(2026, 3, 12);
        let h = of(&[
            // 23:59 in Istanbul is 20:59 in UTC, one minute later is the next day.
            play("a", &["Ada"], d, 23 * 60 + 59, 180, 60_000),
            play("b", &["Ada"], d + 1, 1, 180, 120_000),
            // 23:30 in New York is already the next day in UTC.
            play("c", &["Ada"], d, 23 * 60 + 30, -300, 180_000),
            // 00:15 in India is still the day before in UTC.
            play("d", &["Ada"], d + 2, 15, 330, 240_000),
        ]);
        let days: Vec<_> = h.days.iter().map(|(&k, v)| (k - d, v.ms, v.plays)).collect();
        assert_eq!(days, [(0, 240_000, 2), (1, 120_000, 1), (2, 240_000, 1)]);
        let utc = play("e", &["Ada"], d + 1, 1, 180, 1);
        assert_eq!((utc.at as i64).div_euclid(DAY), d, "it began on the day before in UTC");
    }

    #[test]
    fn shades_follow_the_listeners_own_days() {
        assert_eq!(thresholds([0, 0].into_iter()), [u64::MAX; 3]);
        assert_eq!(shade(0, &thresholds(std::iter::empty())), 0);
        // One who listens a little has all four shades.
        let light = [60_000, 120_000, 180_000, 240_000, 0, 0];
        let t = thresholds(light.into_iter());
        assert_eq!(light.map(|ms| shade(ms, &t)), [1, 2, 3, 4, 0, 0]);
        // And so has one who listens all day.
        let heavy: Vec<u64> = (1..=8).map(|h| h * 3 * HOUR as u64).collect();
        let t = thresholds(heavy.iter().copied());
        assert_eq!(heavy.iter().map(|&ms| shade(ms, &t)).collect::<Vec<_>>(), [1, 1, 2, 2, 3, 3, 4, 4]);
        // Days alike are all the brightest, and a single one too.
        let t = thresholds([5_000; 9].into_iter());
        assert_eq!(shade(5_000, &t), 4);
        assert_eq!(shade(1, &thresholds([1].into_iter())), 4);
        assert_eq!(shade(u64::MAX - 1, &t), 4);
    }

    #[test]
    fn streaks_count_days_in_a_row() {
        let today = day(2026, 12, 26);
        assert_eq!(History::default().streak(today), Streak::default());
        // Nothing yet today: the streak of yesterday goes on.
        let h = on(&[today - 9, today - 8, today - 7, today - 3, today - 2, today - 1]);
        let s = h.streak(today);
        assert_eq!((s.current, s.longest, s.from, s.to), (3, 3, today - 3, today - 1), "the later of two as long");
        assert_eq!(on(&[today - 9, today - 8, today - 7, today - 6, today - 2, today - 1, today]).streak(today).current, 3);
        let s = on(&[today - 9, today - 8, today - 7, today - 6, today - 2]).streak(today);
        assert_eq!((s.current, s.longest, s.from, s.to), (0, 4, today - 9, today - 6), "a day without breaks it");
        let s = on(&[today]).streak(today);
        assert_eq!((s.current, s.longest, s.from, s.to), (1, 1, today, today));
        assert_eq!(on(&[today - 1]).streak(today).current, 1);
        // The first play of a day is told of when it makes two days or more.
        let mut h = on(&[today - 2, today - 1]);
        h.add(&play("b", &["Bo"], today, 60, 180, 40_000));
        assert_eq!(h.new_streak(today), Some(3));
        h.add(&play("c", &["Bo"], today, 90, 180, 40_000));
        assert_eq!(h.new_streak(today), None, "only the first one");
        let mut h = on(&[today - 5]);
        h.add(&play("b", &["Bo"], today, 60, 180, 40_000));
        assert_eq!(h.new_streak(today), None, "one day is no streak");
    }

    #[test]
    fn what_an_artist_was() {
        let year = 2026;
        let (jan, mar) = (day(year, 1, 10), day(year, 3, 5));
        let mut plays = vec![
            play("x", &["Ada"], day(2025, 11, 2), 600, 180, 50_000),
            play("y", &["Ada"], jan, 600, 180, 200_000),
            play("y", &["Ada", "Bo"], mar, 600, 180, 200_000),
            play("y", &["Ada"], mar + 1, 600, 180, 200_000),
            play("x", &["Ada"], mar + 2, 600, 180, 900_000),
            play("z", &["Bo", "Bo"], mar, 700, 180, 2_000_000),
            play("w", &["Cy"], mar, 800, 180, 100_000),
        ];
        // An artist of a file has no address, and is told apart by the name.
        plays.push(Play { artists: vec![ArtistRef { uri: String::new(), name: "Local Hero".into() }], ..play("f", &[], mar, 900, 180, 60_000) });
        let h = of(&plays);
        let ada = h.mine("spotify:artist:Ada", year, &[]).unwrap();
        assert_eq!((ada.first_day, ada.plays, ada.ms), (day(2025, 11, 2), 5, 1_550_000));
        assert_eq!(ada.song, Some(("spotify:track:y".into(), "Song y".into(), 3)), "the most plays, not the most time");
        assert_eq!(ada.month, Some((year * 12 + 2, 1_300_000)));
        assert_eq!(ada.rank, Some(2), "Bo was heard longer this year");
        let bo = h.mine("spotify:artist:Bo", year, &[]).unwrap();
        assert_eq!((bo.plays, bo.ms, bo.rank), (2, 2_200_000, Some(1)), "named twice, heard once");
        assert_eq!(h.mine("spotify:artist:Ada", 2025, &[]).unwrap().rank, Some(1));
        assert_eq!(h.mine("spotify:artist:Ada", 2024, &[]).unwrap().rank, None, "not heard that year");
        assert_eq!(h.mine("local hero", year, &[]).unwrap().plays, 1);
        assert_eq!(h.artists["local hero"].name, "Local Hero");
        assert!(h.mine("spotify:artist:Nobody", year, &[]).is_none());
        // What plays now counts at once, as if it had ended.
        let live = [play("y", &["Bo", "Dee"], mar + 9, 600, 180, 70_000), play("w", &["Cy"], mar + 9, 601, 180, 80_000)];
        let mut then = h.clone();
        live.iter().for_each(|p| then.add(p));
        for artist in ["Ada", "Bo", "Cy", "Dee"].map(|a| format!("spotify:artist:{a}")) {
            assert_eq!(h.mine(&artist, year, &live), then.mine(&artist, year, &[]), "{artist}");
        }
        assert_eq!(h.mine("spotify:artist:Dee", year, &live).unwrap().plays, 1, "never heard before");
        let today = live[0].day();
        assert_eq!(Calendar::of(&h.days_with(&live), today), Calendar::of(&then, today));
        assert_ne!(Calendar::of(&h.days_with(&[]), today), Calendar::of(&then, today));
        assert_eq!(h.days_with(&[]).days, h.days);
        // The name and the title of the latest play stay, whatever the order of the plays.
        let mut late = play("y", &["Ada"], mar + 3, 600, 180, 60_000);
        late.title = "Song y (Remastered)".into();
        late.artists[0].name = "Ada L.".into();
        let mut both = vec![late.clone()];
        both.extend(plays.iter().cloned());
        let h = of(&both);
        assert_eq!(h.mine("spotify:artist:Ada", year, &[]).unwrap().song.unwrap().1, "Song y (Remastered)");
        assert_eq!(h.artists["spotify:artist:Ada"].name, "Ada L.");
    }

    #[test]
    fn adding_plays_one_by_one_is_reading_them_all() {
        let dir = temp();
        let plays = many();
        let mut one_by_one = History::default();
        for p in &plays {
            stats::keep(&dir, p).unwrap();
            one_by_one.add(p)
        }
        let read = History::scan(&dir);
        assert_eq!(read, one_by_one);
        let mut backwards = plays.clone();
        backwards.reverse();
        assert_eq!(of(&backwards), one_by_one, "the order does not matter");
        assert_eq!(read.days.values().map(|d| d.plays).sum::<u32>(), 900);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_index_reads_the_month_files() {
        let dir = temp();
        assert_eq!(History::scan(&dir), History::default(), "no folder yet");
        let d = day(2026, 1, 31);
        let plays = [play("a", &["Ada"], d, 600, 180, 60_000), play("b", &["Bo"], d + 1, 600, 180, 90_000), play("c", &["Ada"], d - 400, 600, 180, 30_000)];
        for p in &plays {
            stats::keep(&dir, p).unwrap()
        }
        fs::OpenOptions::new().append(true).open(dir.join("2026-02.jsonl")).unwrap().write_all(b"{broken\n").unwrap();
        fs::write(dir.join("notes.jsonl"), serde_json::to_vec(&plays[0]).unwrap()).unwrap();
        fs::write(dir.join("2026-03.jsonl.bak"), serde_json::to_vec(&plays[0]).unwrap()).unwrap();
        let h = History::scan(&dir);
        assert_eq!(h, of(&plays));
        assert_eq!(h.days.len(), 3);
        assert!(is_month_file(Path::new("2026-12.jsonl")) && !is_month_file(Path::new("2026-1.jsonl")) && !is_month_file(Path::new("x026-12.jsonl")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_changed_are_read_again_at_once() {
        let dir = temp();
        let plays = many();
        plays.iter().for_each(|p| stats::keep(&dir, p).unwrap());
        let index = Index::new();
        // Nothing asked for the sums yet: they are not read for this.
        assert_eq!(index.rewrite(&dir, || Ok(1)).unwrap(), 1);
        assert!(index.get().is_none() && index.version() == 0);
        index.load(&dir);
        index.rewrite(&dir, || Ok(0)).unwrap();
        assert_eq!(index.version(), 1, "nothing changed");
        let file = dir.join("2026-02.jsonl");
        index.rewrite(&dir, || fs::remove_file(&file).map(|()| 1)).unwrap();
        assert_eq!(index.version(), 2);
        let left: Vec<Play> = plays.into_iter().filter(|p| model::civil_from_days(p.day()).1 != 2 || model::civil_from_days(p.day()).0 != 2026).collect();
        assert_eq!(*index.get().expect("never without the sums"), of(&left));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_play_kept_while_the_files_are_read_counts_once() {
        let dir = temp();
        let plays = many();
        let index = Index::new();
        // Before the files are read, a play waits in its file.
        assert_eq!(index.record(&dir, &plays[0], false).unwrap(), None);
        assert!(index.get().is_none() && index.version() == 0);
        index.load(&dir);
        assert_eq!(*index.get().unwrap(), of(&plays[..1]));
        index.load(&dir);
        assert_eq!(*index.get().unwrap(), of(&plays[..1]), "read once");
        // Then each one is added.
        let held = index.get();
        index.record(&dir, &plays[1], true).unwrap();
        assert_eq!(*index.get().unwrap(), of(&plays[..2]));
        assert_eq!(*held.unwrap(), of(&plays[..1]), "what the window holds stays as it was");
        // Reading while plays are kept, in every order the two threads happen to take.
        for round in 0..8 {
            let dir = temp();
            let index = Index::new();
            let (early, late) = plays.split_at(40 + round * 10);
            for p in early {
                stats::keep(&dir, p).unwrap()
            }
            std::thread::scope(|s| {
                s.spawn(|| index.load(&dir));
                for p in late.iter().take(120) {
                    index.record(&dir, p, round % 2 == 0).unwrap();
                }
            });
            index.load(&dir);
            let all: Vec<Play> = early.iter().chain(late.iter().take(120)).cloned().collect();
            assert_eq!(*index.get().unwrap(), of(&all), "round {round}");
            assert_eq!(History::scan(&dir), of(&all));
            let _ = fs::remove_dir_all(&dir);
        }
        // The first play of a new day after a day with plays makes a streak.
        let today = day(2026, 12, 26);
        assert_eq!(index.record(&dir, &play("n", &["Ada"], today - 1, 60, 180, 40_000), true).unwrap(), None);
        assert_eq!(index.record(&dir, &play("n", &["Ada"], today, 60, 180, 40_000), true).unwrap(), Some(2));
        assert_eq!(index.record(&dir, &play("m", &["Ada"], today, 90, 180, 40_000), true).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_calendar_ends_with_this_week() {
        // Saturday, 26 December 2026.
        let today = day(2026, 12, 26);
        let h = on(&[today, today - 1, today - 371, today - 400]);
        let c = Calendar::of(&h, today);
        assert_eq!(c.start, day(2025, 12, 22));
        assert_eq!((c.start + 3).rem_euclid(7), 0, "a Monday");
        assert_eq!(c.days.len() as i64, 7 * 52 + 6);
        assert_eq!(c.day(today).map(|d| d.0.plays), Some(1));
        assert_eq!(c.day(today + 1), None);
        assert_eq!(c.day(c.start - 1), None);
        assert_eq!(c.day(today - 2).map(|d| d.1), Some(0));
        assert_eq!(c.streak.current, 2);
        assert!(!c.empty && Calendar::of(&History::default(), today).empty);
        // A narrow page has the last weeks.
        assert_eq!(fit(1200.), (53, LARGEST));
        let (weeks, cell) = fit(700.);
        assert_eq!(weeks, 53);
        assert!(cell > SMALLEST && cell < LARGEST);
        assert_eq!(fit(400.), (((400. - LEFT + GAP) / (SMALLEST + GAP)) as usize, SMALLEST));
        assert!(fit(0.).0 >= 1);
    }

    #[test]
    fn the_name_of_a_day_in_the_calendar() {
        if i18n::current() != i18n::Language::English {
            return;
        }
        let today = day(2026, 12, 26);
        let heard = Day { ms: 84 * 60_000, plays: 23 };
        assert_eq!(day_text(day(2026, 3, 12), today, heard), "Thursday, March 12 · 1 hr 24 min · 23 plays");
        assert_eq!(day_text(day(2025, 12, 28), today, Day::default()), "Sunday, December 28, 2025 · No plays");
        let m = Mine { first_day: day(2025, 3, 9), ms: 14 * HOUR as u64 + 60_000, plays: 312, song: None, month: None, rank: None, most: None };
        assert_eq!(line(&m), "312 plays · 14 h · since March 2025");
        assert_eq!(brief(&Mine { ms: 52 * 60_000, plays: 1, ..m }), "1 play · 52 min");
        assert_eq!(month_name(2026 * 12 + 2), "March 2026");
    }
}
