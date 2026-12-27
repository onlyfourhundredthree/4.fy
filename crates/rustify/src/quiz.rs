//! The song quiz: ten rounds, each with ten seconds of a song and four answers to choose from. The
//! sooner the right one is picked, the more points it brings. A game asks one thing of its songs,
//! its [`Mode`]: their names, who sings them, the year they came out, or the word missing from a
//! line of their lyrics.
//!
//! [`Quiz`] is the game alone. It hears the time, what the player says of the short play and the
//! answers, and says what has to happen: play a song, stop it, pause what played before and let it
//! go on again. The page is in [`Desk`], and all that speaks to the player goes through
//! [`snippet`].
//!
//! Nothing on the page tells the song before it is answered: the choices have no covers, and the
//! window, the tooltips and what a screen reader hears name nothing but the choices themselves.
use super::*;
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Rounds of a game, and the songs it needs at least.
pub const ROUNDS: usize = 10;
pub const MIN_SONGS: usize = 8;
/// How long a song plays, and how long there is to answer from the moment it sounds.
pub const SNIPPET_MS: u64 = 10_000;
pub const ANSWER_MS: u64 = 15_000;
/// How long an answer stays on screen before the next round comes by itself.
pub const REVEAL_MS: u64 = 4_000;
/// A song that has not begun to sound by then counts as one that cannot play.
const LOAD_MS: u64 = 15_000;
/// Songs in a row that cannot play before the game gives up.
const FAILURES: u32 = 3;
/// How far back the top songs go: three months.
const HISTORY_DAYS: i64 = 91;
/// The most of them that take part.
const TOP: usize = 60;
/// Height of the part above the choices.
const PANEL: f32 = 214.;
/// The colors of a right and of a wrong answer.
pub(crate) const RIGHT: Color = Color::hex(0x3ddc84);
pub(crate) const WRONG: Color = Color::hex(0xff5c6c);
/// The songs with lyrics a game needs at least: fewer songs have lyrics that suit.
const LEAST_LYRICS: usize = 5;
/// The artists a game of guessing them needs at least, one for each choice.
pub(crate) const LEAST_ARTISTS: usize = 4;
/// Of how many songs the release years are looked up at most, and how many are enough.
const TRY_YEARS: usize = 50;
const WANT_YEARS: usize = 40;
/// The same for lyrics, which fewer songs have: enough for a game and a few over.
const TRY_LYRICS: usize = 40;
const WANT_LYRICS: usize = 14;
/// Where the missing word of a line of lyrics goes.
pub const BLANK: &str = "_____";
/// The lead up to a line stops this long before it, so that nothing of it is heard.
pub(crate) const LINE_GAP_MS: u64 = 300;

/// What the rounds of a game ask of their songs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Its name.
    #[default]
    Song,
    /// Who sings it.
    Artist,
    /// The year it came out.
    Year,
    /// The word missing from a line of its lyrics, which it plays up to.
    Lyrics,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Song, Mode::Artist, Mode::Year, Mode::Lyrics];
    /// The songs a game of it needs at least.
    pub fn least(self) -> usize {
        if self == Mode::Lyrics {
            LEAST_LYRICS
        } else {
            MIN_SONGS
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Song => tr("Guess the song"),
            Mode::Artist => tr("Guess the artist"),
            Mode::Year => tr("Which year?"),
            Mode::Lyrics => tr("Finish the lyric"),
        }
    }
    /// What is picked, in a few words.
    fn line(self) -> &'static str {
        match self {
            Mode::Song => tr("Pick its name out of four"),
            Mode::Artist => tr("Pick who sings it"),
            Mode::Year => tr("Pick the year it came out"),
            Mode::Lyrics => tr("Pick the missing word"),
        }
    }
    /// How a game goes.
    fn about(self) -> &'static str {
        match self {
            Mode::Song => tr("Hear 10 seconds of a song and pick its name out of four. The sooner you answer, the more points you get."),
            Mode::Artist => tr("Hear 10 seconds of a song and pick who sings it out of four. The sooner you answer, the more points you get."),
            Mode::Year => tr("Hear 10 seconds of a song and pick the year it came out. The sooner you answer, the more points you get."),
            Mode::Lyrics => tr("Hear a song up to a line of its lyrics and pick the word missing from it. The sooner you answer, the more points you get."),
        }
    }
    /// What a round asks.
    pub fn prompt(self) -> &'static str {
        match self {
            Mode::Song => tr("Which song is this?"),
            Mode::Artist => tr("Who sings this?"),
            Mode::Year => tr("Which year is it from?"),
            Mode::Lyrics => tr("Which word is missing?"),
        }
    }
    fn icon(self) -> Icon {
        match self {
            Mode::Song => Icon::Music,
            Mode::Artist => Icon::Mic,
            Mode::Year => Icon::Calendar,
            Mode::Lyrics => Icon::Lyrics,
        }
    }
    /// Whether its songs need more than their names: what is looked up of them.
    fn looks_up(self) -> bool {
        matches!(self, Mode::Year | Mode::Lyrics)
    }
}

/// What is known of songs beyond their names, for the questions that need more.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The year each song came out, by its URI.
    pub years: HashMap<String, u16>,
    /// Lyrics with a line to complete, by URI.
    pub lyrics: HashMap<String, Arc<lyrics::Lyrics>>,
    /// The year it is: no year to choose from is later. None where it is 0.
    pub this_year: u16,
}

/// What is looked up of a song.
pub enum Fact {
    Year(u16),
    Lyrics(Arc<lyrics::Lyrics>),
}

/// The songs of a game, what its rounds ask of them, and what is known of them for that.
#[derive(Clone, Debug, Default)]
pub struct Deck {
    pub mode: Mode,
    pub songs: Vec<Track>,
    pub facts: Facts,
}

impl From<Vec<Track>> for Deck {
    fn from(songs: Vec<Track>) -> Self {
        Self { songs, ..Default::default() }
    }
}

impl Deck {
    /// Only the songs a round can ask of.
    pub fn askable(mut self) -> Self {
        let (mode, facts) = (self.mode, &self.facts);
        self.songs.retain(|t| can_ask(mode, t, facts));
        self
    }
    /// Whether there are enough of them for a game.
    pub fn enough(&self) -> bool {
        self.songs.len() >= self.mode.least() && (self.mode != Mode::Artist || artist_count(&self.songs) >= LEAST_ARTISTS)
    }
}

/// Whether a round of `mode` can ask of `t`.
fn can_ask(mode: Mode, t: &Track, facts: &Facts) -> bool {
    match mode {
        Mode::Song => true,
        Mode::Artist => !first_artist(t).is_empty(),
        Mode::Year => facts.years.contains_key(&t.uri),
        Mode::Lyrics => facts.lyrics.contains_key(&t.uri),
    }
}

/// How many of `songs` a round of `mode` can ask of, of those others in a Jam can play too where
/// `shared`.
pub(crate) fn askable_count(mode: Mode, songs: &[Track], facts: &Facts, shared: bool) -> usize {
    songs.iter().filter(|t| (!shared || jam::shareable(&t.uri)) && can_ask(mode, t, facts)).count()
}

/// The first artist of a song, whom a round of guessing artists names.
fn first_artist(t: &Track) -> String {
    let named = t.artists.first().map(|a| a.name.trim()).filter(|n| !n.is_empty());
    named.unwrap_or_else(|| t.artist_names.split(", ").next().unwrap_or("").trim()).to_owned()
}

/// The first artists of `songs`, each once.
pub(crate) fn artist_count(songs: &[Track]) -> usize {
    songs.iter().map(|t| first_artist(t).to_lowercase()).filter(|a| !a.is_empty()).collect::<HashSet<_>>().len()
}

/// What a round shows of its song beside the clock, and plays with the answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clue {
    /// The song, where its name is no secret.
    pub title: String,
    pub artists: String,
    /// A line of its lyrics with [`BLANK`] where the missing word goes.
    pub line: String,
    /// Where that line is sung, which plays with the answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sung: Option<u64>,
}

/// What a round asks: four answers and the right one, what goes with them, and where its song
/// plays and how long.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// Each with what goes under it.
    pub names: Vec<(String, String)>,
    pub right: usize,
    pub clue: Option<Clue>,
    pub start: Start,
    pub for_ms: u64,
}

/// Random numbers for the choice of songs: SplitMix64, which is plenty for a game.
#[derive(Clone, Debug)]
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn step(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// A number below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.step() % n as u64) as usize
        }
    }
    /// A number from 0 up to 1, without 1.
    pub fn unit(&mut self) -> f32 {
        (self.step() >> 40) as f32 / (1u64 << 24) as f32
    }
}
/// A new seed for every game.
pub(crate) fn seed() -> u64 {
    static GAMES: AtomicU64 = AtomicU64::new(0);
    let n = GAMES.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    session::now_ms() ^ n ^ (u64::from(std::process::id()) << 40)
}

/// Where the songs of a game come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    /// What was heard most on this computer in the last three months.
    #[default]
    History,
    /// The list the quiz was opened from.
    List,
}

/// Where a short play begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    Ms(u64),
    /// A part of the length, for a song whose length is not known yet.
    Fraction(f32),
}

/// How a short play is getting on, as the player tells it.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Loading,
    Playing,
    Ended,
    Failed(String),
}

/// The short play the player has now. `heard_ms` is how much of it has sounded.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub id: u64,
    pub phase: Phase,
    pub heard_ms: u64,
}

/// What the game wants done.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Get this song of the pool ready, so that its play can begin at once later.
    Prepare(usize),
    Play { song: usize, start: Start, for_ms: u64 },
    Stop,
    /// Pause what played before the game.
    PauseMain,
    /// Let it go on again.
    ResumeMain,
    SaveBest { kind: Kind, mode: Mode, score: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// A song plays, or is on its way, and waits for an answer.
    Question,
    /// The answer is on screen.
    Reveal,
    End,
    /// Too many songs in a row could not play.
    GaveUp,
}

/// One song to guess.
#[derive(Clone, Debug)]
pub struct Round {
    pub song: usize,
    /// What it asks of the song, and the four answers.
    pub question: Question,
    snippet: Option<u64>,
    /// When it was asked to play.
    asked: u64,
    /// When it began to sound. The time to answer runs from here.
    pub heard: Option<u64>,
    pub sounding: bool,
    /// Which of the choices was picked. None is no answer in time.
    pub picked: Option<usize>,
    /// How long the answer took.
    pub took: u64,
    pub points: u32,
}
impl Round {
    pub fn right(&self) -> bool {
        self.picked == Some(self.question.right)
    }
}

/// Points of a right answer `took` ms after the song began to sound.
pub fn points(took: u64) -> u32 {
    let left = ANSWER_MS.saturating_sub(took) as f64 / ANSWER_MS as f64;
    100 + (900. * left).round() as u32
}

/// A game of guessing songs. All times are in ms of the same clock.
pub struct Quiz {
    pub kind: Kind,
    pub mode: Mode,
    /// The songs its rounds can ask of.
    pool: Vec<Track>,
    facts: Facts,
    rng: Rng,
    /// Songs that were asked, or could not play.
    used: Vec<bool>,
    /// Rounds the game has.
    pub rounds: usize,
    pub done: Vec<Round>,
    pub round: Option<Round>,
    pub stage: Stage,
    stage_at: u64,
    /// The song of the next round, which gets ready while this one plays.
    next: Option<usize>,
    /// Songs that could not play, and why.
    pub skipped: Vec<(usize, String)>,
    /// Songs in a row that could not play.
    failures: u32,
    pub score: u32,
    pub correct: u32,
    /// Whether what played before has to go on once the game is over.
    resume: bool,
    /// The best score before this game.
    pub best: u32,
    /// Whether this game did better.
    pub record: bool,
}
impl Quiz {
    /// A game with the songs of `deck` that its rounds can ask of, which begins at once. Nothing
    /// for fewer than [`Mode::least`] of them.
    pub fn new(kind: Kind, deck: impl Into<Deck>, seed: u64, now: u64, main_playing: bool, best: u32) -> Option<(Self, Vec<Action>)> {
        let deck = deck.into().askable();
        if !deck.enough() {
            return None;
        }
        let Deck { mode, songs: pool, facts } = deck;
        let mut quiz = Self {
            kind,
            mode,
            rounds: ROUNDS.min(pool.len()),
            used: vec![false; pool.len()],
            pool,
            facts,
            rng: Rng::new(seed),
            done: Vec::new(),
            round: None,
            stage: Stage::Question,
            stage_at: now,
            next: None,
            skipped: Vec::new(),
            failures: 0,
            score: 0,
            correct: 0,
            resume: main_playing,
            best,
            record: false,
        };
        let mut out = Vec::new();
        // Before the first song, so that the two never sound together.
        if main_playing {
            out.push(Action::PauseMain)
        }
        quiz.begin(now, &mut out);
        Some((quiz, out))
    }
    pub fn song(&self, i: usize) -> &Track {
        &self.pool[i]
    }
    /// The number of the round on screen, from 1.
    pub fn number(&self) -> usize {
        (self.done.len() + 1).min(self.rounds)
    }
    /// Whether the round on screen is the last one.
    pub fn last(&self) -> bool {
        self.done.len() + 1 >= self.rounds
    }
    /// How long the stage has been on screen.
    pub fn since(&self, now: u64) -> u64 {
        now.saturating_sub(self.stage_at)
    }
    /// How soon the page has to be drawn again: often while the time runs, never once it is over.
    pub fn wait(&self) -> Option<u64> {
        match self.stage {
            Stage::Question if self.round.as_ref().is_some_and(|r| r.heard.is_some()) => Some(33),
            Stage::Question => Some(100),
            Stage::Reveal => Some(50),
            Stage::End | Stage::GaveUp => None,
        }
    }
    /// The id of the play the page asked for with the last [`Action::Play`].
    pub fn started(&mut self, id: u64) {
        if let Some(r) = self.round.as_mut() {
            r.snippet = Some(id)
        }
    }
    /// The clock and the play went on.
    pub fn tick(&mut self, now: u64, status: Option<&Status>) -> Vec<Action> {
        let mut out = Vec::new();
        match self.stage {
            Stage::Question => self.listen(now, status, &mut out),
            Stage::Reveal if now >= self.stage_at + REVEAL_MS => self.advance(now, &mut out),
            _ => {}
        }
        out
    }
    /// The choice `n` of the four was picked.
    pub fn answer(&mut self, now: u64, n: usize) -> Vec<Action> {
        let mut out = Vec::new();
        // Before the song sounds there is nothing to know it by.
        if self.stage == Stage::Question && n < 4 && self.round.as_ref().is_some_and(|r| r.heard.is_some()) {
            self.reveal(now, Some(n), &mut out)
        }
        out
    }
    /// On to the next round from an answer, before it goes on by itself.
    pub fn next(&mut self, now: u64) -> Vec<Action> {
        let mut out = Vec::new();
        if self.stage == Stage::Reveal {
            self.advance(now, &mut out)
        }
        out
    }
    /// The game is left before it is over, or after.
    pub fn leave(&mut self) -> Vec<Action> {
        let mut out = vec![Action::Stop];
        self.hand_back(&mut out);
        out
    }

    /// A song that is neither asked yet nor the next one.
    fn pick(&mut self) -> Option<usize> {
        let free: Vec<usize> = (0..self.pool.len()).filter(|&i| !self.used[i] && self.next != Some(i)).collect();
        (!free.is_empty()).then(|| free[self.rng.below(free.len())])
    }
    fn begin(&mut self, now: u64, out: &mut Vec<Action>) {
        // A song there is nothing to ask of gives way to another.
        let (song, question) = loop {
            let Some(song) = self.next.take().or_else(|| self.pick()) else {
                return self.finish(now, out);
            };
            self.used[song] = true;
            if let Some(q) = ask(self.mode, &self.pool, &self.facts, song, &mut self.rng) {
                break (song, q);
            }
        };
        let (start, for_ms) = (question.start, question.for_ms);
        self.round = Some(Round { song, question, snippet: None, asked: now, heard: None, sounding: false, picked: None, took: 0, points: 0 });
        self.stage = Stage::Question;
        self.stage_at = now;
        out.push(Action::Play { song, start, for_ms });
        // A song that is not on this computer yet has to come whole before it can play from the
        // middle. The next one does while this one plays.
        if self.done.len() + 1 < self.rounds {
            self.next = self.pick();
            if let Some(n) = self.next {
                out.push(Action::Prepare(n))
            }
        }
    }
    fn listen(&mut self, now: u64, status: Option<&Status>, out: &mut Vec<Action>) {
        let Some(r) = self.round.as_mut() else { return };
        // What the player says of an older play is no news of this one.
        let status = status.filter(|s| r.snippet == Some(s.id));
        match status.map(|s| (&s.phase, s.heard_ms)) {
            Some((Phase::Failed(why), _)) => return self.fail(now, why.clone(), out),
            Some((Phase::Ended, 0)) if r.heard.is_none() => return self.fail(now, "It ended before it sounded".into(), out),
            Some((phase @ (Phase::Playing | Phase::Ended), heard)) => {
                if r.heard.is_none() {
                    r.heard = Some(now.saturating_sub(heard).max(r.asked));
                    self.failures = 0
                }
                r.sounding = *phase == Phase::Playing
            }
            _ => {
                r.sounding = false;
                if r.heard.is_none() && now.saturating_sub(r.asked) >= LOAD_MS {
                    return self.fail(now, "It took too long to load".into(), out);
                }
            }
        }
        let late = self.round.as_ref().and_then(|r| r.heard).is_some_and(|h| now >= h + ANSWER_MS);
        if late {
            self.reveal(now, None, out)
        }
    }
    fn reveal(&mut self, now: u64, picked: Option<usize>, out: &mut Vec<Action>) {
        let Some(r) = self.round.as_mut() else { return };
        r.picked = picked;
        r.took = match (picked, r.heard) {
            (Some(_), Some(h)) => now.saturating_sub(h).min(ANSWER_MS),
            _ => ANSWER_MS,
        };
        r.points = if r.right() { points(r.took) } else { 0 };
        self.score += r.points;
        self.correct += u32::from(r.right());
        // The song plays on while the answer is on screen, and a line of lyrics is sung with it.
        if let Some(at) = r.question.clue.as_ref().and_then(|c| c.sung) {
            out.push(Action::Stop);
            out.push(Action::Play { song: r.song, start: Start::Ms(at), for_ms: REVEAL_MS + 1_000 })
        }
        self.stage = Stage::Reveal;
        self.stage_at = now
    }
    fn advance(&mut self, now: u64, out: &mut Vec<Action>) {
        out.push(Action::Stop);
        if let Some(r) = self.round.take() {
            self.done.push(r)
        }
        if self.done.len() >= self.rounds {
            self.finish(now, out)
        } else {
            self.begin(now, out)
        }
    }
    /// The song of the round cannot play. Another one takes its place, and the round stays the
    /// same.
    fn fail(&mut self, now: u64, why: String, out: &mut Vec<Action>) {
        out.push(Action::Stop);
        if let Some(r) = self.round.take() {
            self.skipped.push((r.song, why))
        }
        self.failures += 1;
        if self.failures >= FAILURES {
            self.next = None;
            self.stage = Stage::GaveUp;
            self.stage_at = now;
            self.hand_back(out)
        } else {
            self.begin(now, out)
        }
    }
    fn finish(&mut self, now: u64, out: &mut Vec<Action>) {
        self.round = None;
        self.next = None;
        self.stage = Stage::End;
        self.stage_at = now;
        if self.score > self.best {
            self.record = true;
            out.push(Action::SaveBest { kind: self.kind, mode: self.mode, score: self.score })
        }
        self.hand_back(out)
    }
    /// What played before goes on, once.
    fn hand_back(&mut self, out: &mut Vec<Action>) {
        if std::mem::take(&mut self.resume) {
            out.push(Action::ResumeMain)
        }
    }
}

/// A title as the choices tell titles apart: without what is in brackets or after a dash, so that
/// a song and its live take are not two choices.
pub fn key(title: &str) -> String {
    let low = title.to_lowercase();
    let cut = [" (", " [", " - ", " – ", " — "].iter().filter_map(|s| low.find(s)).filter(|&i| i > 0).min().unwrap_or(low.len());
    let short = low[..cut].split_whitespace().collect::<Vec<_>>().join(" ");
    if short.is_empty() {
        low.trim().to_owned()
    } else {
        short
    }
}

/// The songs of `tracks` that can be in a game: playable, with a title, each once, and no two with
/// the same title. At most `most` of them, in their order.
pub fn pool(tracks: &[Track], most: usize) -> Vec<Track> {
    let (mut uris, mut titles) = (HashSet::new(), HashSet::new());
    let mut out = Vec::new();
    for t in tracks {
        if out.len() >= most {
            break;
        }
        let spoken = t.narration.is_some() || t.uri.contains(":episode:") || t.uri.contains(":chapter:");
        if !t.playable || spoken || t.uri.is_empty() || t.title.trim().is_empty() {
            continue;
        }
        if uris.insert(t.uri.as_str()) && titles.insert(key(&t.title)) {
            out.push(t.clone())
        }
    }
    out
}

fn picture(url: &str) -> ImageSet {
    let sources = if url.is_empty() { Vec::new() } else { vec![ImageSource { url: url.into(), width: None, height: None }] };
    ImageSet { sources }
}

/// The songs of `plays`, those heard most first.
pub fn history_songs(plays: &[stats::Play]) -> Vec<Track> {
    struct Song<'a> {
        last: &'a stats::Play,
        art: (u64, &'a str),
        plays: u32,
        ms: u64,
    }
    let mut songs: HashMap<&str, Song> = HashMap::new();
    for p in plays.iter().filter(|p| !p.uri.is_empty()) {
        let s = songs.entry(&p.uri).or_insert(Song { last: p, art: (0, ""), plays: 0, ms: 0 });
        s.plays += 1;
        s.ms += p.ms;
        if p.at >= s.last.at {
            s.last = p
        }
        if !p.art.is_empty() && p.at >= s.art.0 {
            s.art = (p.at, &p.art)
        }
    }
    let mut songs: Vec<Song> = songs.into_values().collect();
    songs.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.ms.cmp(&a.ms)).then_with(|| a.last.title.cmp(&b.last.title)).then_with(|| a.last.uri.cmp(&b.last.uri)));
    let tracks: Vec<Track> = songs
        .iter()
        .map(|s| Track {
            uri: s.last.uri.clone(),
            title: s.last.title.clone(),
            artist_names: s.last.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            artists: s.last.artists.clone(),
            album: s.last.album.clone(),
            art: picture(s.art.1),
            playable: true,
            ..Default::default()
        })
        .collect();
    pool(&tracks, TOP)
}

/// The top songs of the last three months up to `today`, from the stats in `dir`.
pub fn load_history(dir: &Path, today: i64) -> Vec<Track> {
    history_songs(&stats::plays(dir, today - HISTORY_DAYS + 1, today + 1))
}

/// `song` and three other songs of `pool` with other titles, in an order of chance.
pub fn choices(pool: &[Track], song: usize, rng: &mut Rng) -> Option<[usize; 4]> {
    let mut others: Vec<usize> = (0..pool.len()).filter(|&i| i != song).collect();
    for i in (1..others.len()).rev() {
        others.swap(i, rng.below(i + 1))
    }
    let mut titles = vec![key(&pool.get(song)?.title)];
    let mut picked = Vec::with_capacity(4);
    for i in others {
        let k = key(&pool[i].title);
        if !titles.contains(&k) {
            titles.push(k);
            picked.push(i);
            if picked.len() == 3 {
                break;
            }
        }
    }
    if picked.len() < 3 {
        return None;
    }
    picked.insert(rng.below(4), song);
    Some([picked[0], picked[1], picked[2], picked[3]])
}

/// Where the play of a song begins: somewhere between a quarter and two thirds of it, away from
/// the quiet beginning.
pub fn start_point(duration_ms: u64, rng: &mut Rng) -> Start {
    let f = 0.25 + 0.40 * rng.unit();
    if duration_ms > 0 {
        Start::Ms((duration_ms as f64 * f64::from(f)).round() as u64)
    } else {
        Start::Fraction(f)
    }
}

/// `v` in an order of chance.
fn shuffle<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() {
        v.swap(i, rng.below(i + 1))
    }
}

/// The question of a round about song `song` of `songs`, as `mode` asks it. Nothing where there
/// is nothing to ask of it, or not enough to choose from.
pub fn ask(mode: Mode, songs: &[Track], facts: &Facts, song: usize, rng: &mut Rng) -> Option<Question> {
    let t = songs.get(song)?;
    let bare = |names: Vec<String>| names.into_iter().map(|n| (n, String::new())).collect();
    match mode {
        Mode::Song => {
            let c = choices(songs, song, rng)?;
            let start = start_point(t.duration_ms, rng);
            let names = c.iter().map(|&i| (songs[i].title.clone(), artists(&songs[i]))).collect();
            Some(Question { names, right: c.iter().position(|&i| i == song)?, clue: None, start, for_ms: SNIPPET_MS })
        }
        Mode::Artist => {
            let (names, right) = artist_choices(songs, song, rng)?;
            let start = start_point(t.duration_ms, rng);
            Some(Question { names: bare(names), right, clue: None, start, for_ms: SNIPPET_MS })
        }
        Mode::Year => {
            let year = *facts.years.get(&t.uri)?;
            let others: Vec<u16> = songs.iter().filter(|s| s.uri != t.uri).filter_map(|s| facts.years.get(&s.uri).copied()).collect();
            let (years, right) = year_choices(year, &others, facts.this_year, rng)?;
            let start = start_point(t.duration_ms, rng);
            let clue = Clue { title: t.title.clone(), artists: artists(t), ..Default::default() };
            Some(Question { names: bare(years.iter().map(u16::to_string).collect()), right, clue: Some(clue), start, for_ms: SNIPPET_MS })
        }
        Mode::Lyrics => {
            let b = blank(facts.lyrics.get(&t.uri)?, rng)?;
            let right = rng.below(4);
            let mut names = b.others;
            names.insert(right, b.word);
            // Up to the line, and not a word of it.
            let from = b.at.saturating_sub(SNIPPET_MS);
            let clue = Clue { title: t.title.clone(), artists: artists(t), line: b.line, sung: Some(b.at) };
            Some(Question { names: bare(names), right, clue: Some(clue), start: Start::Ms(from), for_ms: b.at - LINE_GAP_MS - from })
        }
    }
}

/// The first artist of `song` and three others of `songs`, none of whom sings on it, in an order
/// of chance, and where the first one went.
pub fn artist_choices(songs: &[Track], song: usize, rng: &mut Rng) -> Option<(Vec<String>, usize)> {
    let t = songs.get(song)?;
    let first = first_artist(t);
    if first.is_empty() {
        return None;
    }
    // Everyone who sings on it, so that none of them is a wrong answer.
    let mut own: Vec<String> = t.artists.iter().map(|a| a.name.trim().to_lowercase()).collect();
    own.extend(t.artist_names.split(", ").map(|n| n.trim().to_lowercase()));
    own.push(first.to_lowercase());
    let mut others: Vec<usize> = (0..songs.len()).filter(|&i| i != song).collect();
    shuffle(&mut others, rng);
    let mut picked: Vec<String> = Vec::with_capacity(4);
    for i in others {
        let name = first_artist(&songs[i]);
        let low = name.to_lowercase();
        if !name.is_empty() && !own.contains(&low) && !picked.iter().any(|p| p.to_lowercase() == low) {
            picked.push(name);
            if picked.len() == 3 {
                break;
            }
        }
    }
    if picked.len() < 3 {
        return None;
    }
    let right = rng.below(4);
    picked.insert(right, first);
    Some((picked, right))
}

/// `year` and three others to choose from, in their order, and where `year` is among them. Two
/// of the others at most are years of `others`, the songs beside it; the rest are around it. No
/// two are next to each other, and none is after `latest`, the year it is.
pub fn year_choices(year: u16, others: &[u16], latest: u16, rng: &mut Rng) -> Option<([u16; 4], usize)> {
    let latest = if latest == 0 { u16::MAX } else { latest.max(year) };
    let apart = |picked: &[u16], y: u16| picked.iter().all(|&p| p.abs_diff(y) >= 2);
    let mut picked = vec![year];
    let mut theirs: Vec<u16> = others.iter().copied().filter(|y| y.abs_diff(year) <= 20).collect();
    theirs.sort_unstable();
    theirs.dedup();
    shuffle(&mut theirs, rng);
    for y in theirs {
        if picked.len() >= 3 {
            break;
        }
        if y <= latest && apart(&picked, y) {
            picked.push(y)
        }
    }
    for _ in 0..64 {
        if picked.len() == 4 {
            break;
        }
        let off = 2 + rng.below(9) as u16;
        let y = if rng.below(2) == 0 { year.checked_sub(off) } else { year.checked_add(off) };
        if let Some(y) = y.filter(|&y| (1900..=latest).contains(&y) && apart(&picked, y)) {
            picked.push(y)
        }
    }
    if picked.len() < 4 {
        return None;
    }
    picked.sort_unstable();
    let right = picked.iter().position(|&y| y == year)?;
    Some(([picked[0], picked[1], picked[2], picked[3]], right))
}

/// A line of lyrics to complete.
#[derive(Clone, Debug, PartialEq)]
pub struct Blank {
    /// The line with [`BLANK`] in place of the word.
    pub line: String,
    /// The word as the four write it, small, and three other words of the song.
    pub word: String,
    pub others: Vec<String>,
    /// When the line is sung.
    pub at: u64,
}

/// The words of a line that can be left out of it, each with where it begins: letters alone,
/// four of them at least, without the quotes, commas and brackets around them.
fn words(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut from = None;
    for (i, c) in line.char_indices().chain(std::iter::once((line.len(), ' '))) {
        if !c.is_whitespace() {
            from = from.or(Some(i));
            continue;
        }
        let Some(s) = from.take() else { continue };
        let token = &line[s..i];
        let core = token.trim_matches(|c: char| !c.is_alphanumeric());
        if core.chars().count() >= 4 && core.chars().all(char::is_alphabetic) {
            let lead = token.len() - token.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
            out.push((s + lead, core))
        }
    }
    out
}

/// A line as lines are told apart: small, its words alone.
fn plain_line(line: &str) -> String {
    line.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the lines of these lyrics say when they are sung, and read from left to right.
fn timed(l: &lyrics::Lyrics) -> bool {
    !l.is_rtl
        && l.sync_type != "UNSYNCED"
        && l.lines.iter().any(|x| x.start_ms > 0)
        && l.lines.windows(2).all(|w| w[0].start_ms <= w[1].start_ms)
}

/// A line of `l` to complete and a word to leave out of it, by chance, with three other words of
/// the song to choose from. The line has a few words and is sung a while into the song, and the
/// word is not sung in the ten seconds before it. No other word makes another line of the song.
pub fn blank(l: &lyrics::Lyrics, rng: &mut Rng) -> Option<Blank> {
    if !timed(l) {
        return None;
    }
    let lines = &l.lines;
    let small = |x: &lyrics::LyricLine| words(&x.words).into_iter().map(|(_, w)| w.to_lowercase()).collect::<Vec<_>>();
    let mut vocabulary: Vec<String> = lines.iter().flat_map(small).collect();
    vocabulary.sort_unstable();
    vocabulary.dedup();
    let known: HashSet<String> = lines.iter().map(|x| plain_line(&x.words)).collect();
    let mut asks: Vec<(usize, usize, &str)> = Vec::new();
    for (i, x) in lines.iter().enumerate() {
        let n = x.words.split_whitespace().count();
        if !(3..=14).contains(&n) || x.words.chars().count() > 80 || x.words.contains('_') || x.start_ms < 4_000 {
            continue;
        }
        let from = x.start_ms.saturating_sub(SNIPPET_MS);
        let heard: Vec<String> = (0..i).filter(|&j| lines[j + 1].start_ms > from).flat_map(|j| small(&lines[j])).collect();
        // A word the line says twice would be there to read.
        let here = small(x);
        let once = |w: &str| here.iter().filter(|h| **h == w).count() == 1;
        asks.extend(words(&x.words).into_iter().filter(|(_, w)| !heard.contains(&w.to_lowercase()) && once(&w.to_lowercase())).map(|(at, w)| (i, at, w)));
    }
    shuffle(&mut asks, rng);
    for (i, at, w) in asks {
        let x = &lines[i];
        let low = w.to_lowercase();
        let here = small(x);
        let (before, after) = (&x.words[..at], &x.words[at + w.len()..]);
        let mut others: Vec<&String> = vocabulary
            .iter()
            .filter(|v| **v != low && !here.contains(v))
            // A word that makes another line of the song would be right too.
            .filter(|v| !known.contains(&plain_line(&format!("{before}{v}{after}"))))
            .collect();
        if others.len() < 3 {
            continue;
        }
        shuffle(&mut others, rng);
        // Those about as long first, so that the length tells nothing.
        let len = low.chars().count();
        others.sort_by_key(|v| v.chars().count().abs_diff(len) > 2);
        return Some(Blank { line: format!("{before}{BLANK}{after}"), word: low, others: others.into_iter().take(3).cloned().collect(), at: x.start_ms });
    }
    None
}

/// Whether these lyrics have a line to complete.
pub fn blankable(l: &lyrics::Lyrics) -> bool {
    blank(l, &mut Rng::new(0)).is_some()
}

/// The year the album of a track came out, as `getTrack` says it.
fn year_of(v: &serde_json::Value) -> Option<u16> {
    let date = v.pointer("/data/trackUnion/albumOfTrack/date")?;
    let year = date.get("year").and_then(serde_json::Value::as_u64).or_else(|| date.get("isoString")?.as_str()?.get(..4)?.parse().ok())?;
    u16::try_from(year).ok().filter(|y| (1900..=2100).contains(y))
}

/// The year it is here.
fn this_year() -> u16 {
    u16::try_from(model::civil_from_days(stats::today()).0).unwrap_or(0)
}

/// What `mode` looks up of a song.
async fn fact(mode: Mode, api: &ApiClient, pf: &Pathfinder, uri: &str) -> Option<Fact> {
    match mode {
        Mode::Year => year_of(&pf.get_track(uri).await.ok()?).map(Fact::Year),
        Mode::Lyrics => {
            let l = lyrics::load_lyrics(api, uri).await.ok()?;
            blankable(&l).then(|| Fact::Lyrics(Arc::new(l)))
        }
        Mode::Song | Mode::Artist => None,
    }
}

impl Jobs {
    /// Looks up what `mode` asks of the songs of `uris`, a few at a time, until `need` of them can
    /// be asked of or all of them were looked up. Each comes back as it is found, or as nothing.
    /// It stops when what comes back is no longer wanted.
    pub fn quiz_facts(&self, mode: Mode, uris: Vec<String>, need: usize) -> tokio::sync::mpsc::UnboundedReceiver<(String, Option<Fact>)> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let api = self.api.clone();
        tokio::spawn(async move {
            let pf = Pathfinder::new(api.clone());
            let mut left = uris.into_iter();
            let mut asks = tokio::task::JoinSet::new();
            let mut found = 0;
            loop {
                while asks.len() < 4 && !tx.is_closed() {
                    let Some(uri) = left.next() else { break };
                    let (api, pf) = (api.clone(), pf.clone());
                    asks.spawn(async move {
                        let got = tokio::time::timeout(Duration::from_secs(15), fact(mode, &api, &pf, &uri)).await.ok().flatten();
                        (uri, got)
                    });
                }
                // The rest are let go with the set.
                let Some(done) = asks.join_next().await else { return };
                let Ok((uri, got)) = done else { continue };
                found += usize::from(got.is_some());
                if tx.send((uri, got)).is_err() || found >= need {
                    return;
                }
            }
        });
        rx
    }
}

/// The best scores, one for each kind of songs and each question. Those of guessing songs are
/// where they were before the other questions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Best {
    pub history: u32,
    pub list: u32,
    pub artist: Pair,
    pub year: Pair,
    pub lyrics: Pair,
}
/// The best scores of a question, for each kind of songs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pair {
    pub history: u32,
    pub list: u32,
}
impl Best {
    fn slot(&mut self, kind: Kind, mode: Mode) -> &mut u32 {
        let (history, list) = match mode {
            Mode::Song => (&mut self.history, &mut self.list),
            Mode::Artist => (&mut self.artist.history, &mut self.artist.list),
            Mode::Year => (&mut self.year.history, &mut self.year.list),
            Mode::Lyrics => (&mut self.lyrics.history, &mut self.lyrics.list),
        };
        match kind {
            Kind::History => history,
            Kind::List => list,
        }
    }
    pub fn of(&self, kind: Kind, mode: Mode) -> u32 {
        let mut b = *self;
        *b.slot(kind, mode)
    }
    pub fn set(&mut self, kind: Kind, mode: Mode, score: u32) {
        let best = self.slot(kind, mode);
        *best = (*best).max(score)
    }
}
pub fn best_path() -> PathBuf {
    // Tests neither read nor change the scores of this computer.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("fourify-test-quiz-{}", std::process::id())).join("quiz.json");
    }
    user_data::data_dir().join("quiz.json")
}
pub fn load_best(path: &Path) -> Best {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
pub fn store_best(path: &Path, best: &Best) {
    if let Ok(bytes) = serde_json::to_vec_pretty(best) {
        saving::write(path.to_path_buf(), bytes)
    }
}

/// The one place that speaks to the player's short plays, which sound beside what else plays and
/// leave the queue, the media keys, Discord and the stats alone.
pub mod snippet {
    use super::{Desk, Phase, Start, Status, Track};
    use rustify_player::{AuditionPhase, AuditionStart};

    /// Gets `track` ready, so that a play of it can begin at once.
    pub fn prepare(desk: &mut Desk, track: &Track) {
        desk.player.prepare_audition(track.clone())
    }
    /// Plays `for_ms` of `track` from `start`, and gives the id of the play.
    pub fn play(desk: &mut Desk, track: &Track, start: Start, for_ms: u64) -> u64 {
        let start = match start {
            Start::Ms(ms) => AuditionStart::Ms(ms),
            Start::Fraction(f) => AuditionStart::Fraction(f),
        };
        desk.player.audition(track.clone(), start, for_ms)
    }
    /// Stops the play, if one sounds.
    pub fn stop(desk: &mut Desk) {
        desk.player.stop_audition()
    }
    /// How the last play is getting on. The player keeps the end of a play that is over. From
    /// `local`, not `audio`: that one is the state of another device while Fourify controls it.
    pub fn status(desk: &Desk) -> Option<Status> {
        desk.local.audition.as_ref().map(|a| Status {
            id: a.id,
            phase: match &a.phase {
                AuditionPhase::Loading => Phase::Loading,
                AuditionPhase::Playing => Phase::Playing,
                AuditionPhase::Ended => Phase::Ended,
                AuditionPhase::Failed(why) => Phase::Failed(why.clone()),
            },
            heard_ms: a.heard_ms,
        })
    }
}

/// The page's choice of songs, and the game on it.
#[derive(Default)]
pub struct Board {
    pub kind: Kind,
    /// What the rounds ask.
    pub mode: Mode,
    /// What was looked up of songs for the questions that need more than their names. It stays
    /// while Fourify is open.
    pub(crate) facts: Facts,
    /// Songs looked up for a question while the page is open, found or not.
    tried: HashMap<Mode, HashSet<String>>,
    /// The looking up that goes on: of which songs, for which question, and what comes back.
    finding: Option<(Kind, Mode, tokio::sync::mpsc::UnboundedReceiver<(String, Option<Fact>)>)>,
    /// The URI and the name of the list the quiz was opened from.
    list: Option<(String, String)>,
    /// The top songs, once they are read.
    history: Option<Vec<Track>>,
    asked: Option<mpsc::Receiver<Vec<Track>>>,
    /// The songs of the list, and the page they are from.
    songs: Option<(Arc<Page>, Vec<Track>)>,
    game: Option<Quiz>,
    best: Option<Best>,
    /// When the last game let what played before go on, which may not play again yet.
    pub(crate) resumed: Option<Instant>,
    /// A game with everyone in the Jam.
    pub(crate) party: Option<jam_quiz::Party>,
    /// The game with the Jam this guest left, which does not take them back.
    pub(crate) left: Option<u64>,
}

impl Board {
    /// The songs of `kind`, once they are there.
    pub(crate) fn songs_of(&self, kind: Kind) -> Option<&[Track]> {
        match kind {
            Kind::History => self.history.as_deref(),
            Kind::List => self.songs.as_ref().map(|(_, s)| s.as_slice()),
        }
    }
    /// The name of the list the quiz was opened from.
    pub(crate) fn list_name(&self) -> Option<String> {
        self.list.as_ref().map(|(_, name)| name.clone())
    }
    /// The songs of `kind` for a game of `mode`, with what is known of them.
    pub(crate) fn deck(&self, kind: Kind, mode: Mode) -> Option<Deck> {
        let songs = self.songs_of(kind)?.to_vec();
        let mut facts = Facts { this_year: this_year(), ..Default::default() };
        for t in &songs {
            if let Some(&y) = self.facts.years.get(&t.uri) {
                facts.years.insert(t.uri.clone(), y);
            }
            if let Some(l) = self.facts.lyrics.get(&t.uri) {
                facts.lyrics.insert(t.uri.clone(), l.clone());
            }
        }
        Some(Deck { mode, songs, facts })
    }
    /// Takes in what the looking up found so far.
    fn take_found(&mut self) {
        let Some((_, mode, rx)) = self.finding.as_mut() else { return };
        let mode = *mode;
        let mut over = false;
        loop {
            match rx.try_recv() {
                Ok((uri, got)) => {
                    match got {
                        Some(Fact::Year(y)) => drop(self.facts.years.insert(uri.clone(), y)),
                        Some(Fact::Lyrics(l)) => drop(self.facts.lyrics.insert(uri.clone(), l)),
                        None => {}
                    }
                    self.tried.entry(mode).or_default().insert(uri);
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    over = true;
                    break;
                }
            }
        }
        if over {
            self.finding = None
        }
    }
}

/// Whether the songs of a choice are there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ready {
    Loading,
    Failed,
    /// Their release years or lyrics are being looked up.
    Finding,
    /// This many can be asked of.
    Songs(usize),
    /// They are by this few artists, too few to guess them.
    Artists(usize),
}
impl Ready {
    fn enough(self, mode: Mode) -> bool {
        matches!(self, Self::Songs(n) if n >= mode.least())
    }
}
/// A choice of songs on the first screen.
struct Source {
    kind: Kind,
    icon: Icon,
    title: String,
    ready: Ready,
    /// The question its line speaks of: guessing songs for those not chosen, whose release years
    /// or lyrics are not looked up.
    asks: Mode,
    best: u32,
}
/// What was pressed.
enum Input {
    Choose(Kind),
    Ask(Mode),
    Start,
    /// A game with everyone in the Jam.
    StartJam,
    Answer(usize),
    Next,
    Done,
    Open(String),
}

/// `key` pressed alone this frame, which no one else gets then.
pub(crate) fn plain(ctx: &mut Context, key: Key) -> bool {
    ctx.input.keys.iter().any(|(k, m)| *k == key && !m.ctrl && !m.alt && !m.command) && ctx.input.take_key(key)
}

impl Desk {
    /// Opens the quiz with the songs of the list `uri`.
    pub fn open_quiz(&mut self, uri: String, name: String) {
        self.quiz_end();
        let route = Route::item(&uri);
        self.ensure(&route);
        self.v.quiz.list = Some((route.uri().to_owned(), name));
        self.v.quiz.kind = Kind::List;
        if self.route != Route::Quiz {
            self.visit(Route::Quiz)
        }
    }
    pub fn quiz_page(&mut self, ui: &mut Ui) {
        // The page that leaves during a transition only shows what it was.
        let live = !self.v.rendering_old;
        let now = (ui.ctx.time * 1000.) as u64;
        ui.spacing = 0.;
        page_title(ui, tr("Song quiz"));
        ui.space(14.);
        if self.v.quiz.party.is_some() {
            return self.party_page(ui);
        }
        let mut covers = Vec::new();
        let input = if let Some(game) = &self.v.quiz.game {
            game_screen(ui, game, now, &mut covers)
        } else {
            let sources = self.quiz_sources(live);
            if sources.iter().any(|s| matches!(s.ready, Ready::Loading | Ready::Finding)) {
                ui.ctx.request_repaint_after(Duration::from_millis(80))
            }
            let chosen = self.quiz_chosen();
            let mode = self.v.quiz.mode;
            let lobby = self.party_lobby(chosen, mode);
            start_screen(ui, &sources, chosen, mode, lobby.as_ref())
        };
        for (a, art) in covers {
            self.cover(ui, a, &art, false, Icon::Music)
        }
        if let Some(input) = input.filter(|_| live) {
            self.quiz_input(input, now);
            ui.ctx.request_repaint()
        }
    }
    /// The game goes on with the clock and with what the player says of its song.
    pub fn quiz_tick(&mut self, ctx: &mut Context) {
        if self.v.quiz.party.is_some() {
            return self.party_tick(ctx);
        }
        if self.v.quiz.game.is_none() {
            return;
        }
        if self.route != Route::Quiz {
            return self.quiz_end();
        }
        let now = (ctx.time * 1000.) as u64;
        let status = snippet::status(self);
        let actions = self.v.quiz.game.as_mut().map(|g| g.tick(now, status.as_ref())).unwrap_or_default();
        self.quiz_run(actions);
        if let Some(ms) = self.v.quiz.game.as_ref().and_then(Quiz::wait) {
            ctx.request_repaint_after(Duration::from_millis(ms))
        }
    }
    /// 1 to 4 answer, Enter goes on from an answer.
    pub fn quiz_keys(&mut self, ctx: &mut Context) {
        if self.v.quiz.party.is_some() {
            return self.party_keys(ctx);
        }
        let Some(stage) = self.v.quiz.game.as_ref().map(|g| g.stage) else { return };
        let now = (ctx.time * 1000.) as u64;
        match stage {
            Stage::Question => {
                if let Some(n) = ['1', '2', '3', '4'].into_iter().position(|c| plain(ctx, Key::Char(c))) {
                    self.quiz_input(Input::Answer(n), now);
                    ctx.request_repaint()
                }
            }
            Stage::Reveal if plain(ctx, Key::Enter) => {
                self.quiz_input(Input::Next, now);
                ctx.request_repaint()
            }
            _ => {}
        }
    }
    /// Escape leaves the page, whatever the game is at.
    pub fn quiz_escape(&mut self) {
        if self.v.past.is_empty() {
            self.visit(Route::home())
        } else {
            self.history_back()
        }
    }
    /// The page is left: the game ends, and what it found is read again next time. Songs whose
    /// release years or lyrics did not come may come then.
    pub fn quiz_left(&mut self) {
        self.quiz_end();
        let b = &mut self.v.quiz;
        (b.history, b.asked, b.songs) = (None, None, None);
        b.tried.clear();
        b.finding = None
    }
    /// The window is hidden or became the mini player, where the game cannot be seen.
    pub fn quiz_away(&mut self) {
        self.quiz_end()
    }
    /// Fourify closes or signs out: the song stops, and nothing else begins to play.
    pub fn quiz_quit(&mut self) {
        self.party_quit();
        if self.v.quiz.game.take().is_some() {
            snippet::stop(self)
        }
    }

    /// Ends the game, if there is one: its song stops, and what played before goes on. A game
    /// with the Jam ends for everyone when the host leaves it, and goes on without a guest who
    /// does.
    pub(crate) fn quiz_end(&mut self) {
        self.party_end();
        if let Some(mut game) = self.v.quiz.game.take() {
            let actions = game.leave();
            self.quiz_run(actions)
        }
    }
    fn quiz_input(&mut self, input: Input, now: u64) {
        match input {
            Input::Choose(kind) => self.v.quiz.kind = kind,
            Input::Ask(mode) => self.v.quiz.mode = mode,
            Input::Start => self.quiz_start(now),
            Input::StartJam => self.party_start(),
            Input::Answer(n) => {
                let actions = self.v.quiz.game.as_mut().map(|g| g.answer(now, n)).unwrap_or_default();
                self.quiz_run(actions)
            }
            Input::Next => {
                let actions = self.v.quiz.game.as_mut().map(|g| g.next(now)).unwrap_or_default();
                self.quiz_run(actions)
            }
            Input::Done => self.quiz_end(),
            Input::Open(uri) => {
                if let Some(r) = Route::link(&uri) {
                    self.go(r)
                }
            }
        }
    }
    fn quiz_start(&mut self, now: u64) {
        let (kind, mode) = self.v.quiz.game.as_ref().map_or((self.v.quiz.kind, self.v.quiz.mode), |g| (g.kind, g.mode));
        self.quiz_end();
        let deck = self.v.quiz.deck(kind, mode).unwrap_or_default();
        let best = self.quiz_best().of(kind, mode);
        // What the game before let go on may not play yet.
        let playing = self.audio.is_playing() || self.v.quiz.resumed.is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        if let Some((game, actions)) = Quiz::new(kind, deck, seed(), now, playing, best) {
            self.v.quiz.game = Some(game);
            self.quiz_run(actions)
        }
    }
    fn quiz_run(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Prepare(n) => {
                    if let Some(t) = self.v.quiz.game.as_ref().map(|g| g.song(n).clone()) {
                        snippet::prepare(self, &t)
                    }
                }
                Action::Play { song, start, for_ms } => {
                    if let Some(t) = self.v.quiz.game.as_ref().map(|g| g.song(song).clone()) {
                        let id = snippet::play(self, &t, start, for_ms);
                        if let Some(g) = self.v.quiz.game.as_mut() {
                            g.started(id)
                        }
                    }
                }
                Action::Stop => snippet::stop(self),
                Action::PauseMain => self.quiz_hold(true),
                Action::ResumeMain => self.quiz_hold(false),
                Action::SaveBest { kind, mode, score } => {
                    let mut best = self.quiz_best();
                    best.set(kind, mode, score);
                    self.v.quiz.best = Some(best);
                    store_best(&best_path(), &best)
                }
            }
        }
    }
    /// Pauses what plays, here or on the device Fourify controls, or lets it go on.
    pub(crate) fn quiz_hold(&mut self, pause: bool) {
        if let Some(id) = self.remote_target().map(str::to_owned) {
            if self.audio.is_playing() == pause {
                self.connect.set_paused(&id, pause)
            }
        } else if self.local.now_playing.is_some() && self.local.is_playing() == pause {
            self.player.send(PlayerCommand::SetPaused(pause))
        }
        if !pause {
            self.v.quiz.resumed = Some(Instant::now())
        }
    }
    fn quiz_best(&mut self) -> Best {
        *self.v.quiz.best.get_or_insert_with(|| load_best(&best_path()))
    }
    /// The choices of songs, and whether their songs are there. The top songs are read away from
    /// the window, and only while the page is open.
    fn quiz_sources(&mut self, live: bool) -> Vec<Source> {
        let b = &mut self.v.quiz;
        let got = b.asked.as_ref().map(|rx| rx.try_recv());
        match got {
            Some(Ok(songs)) => (b.history, b.asked) = (Some(songs), None),
            Some(Err(mpsc::TryRecvError::Disconnected)) => (b.history, b.asked) = (Some(Vec::new()), None),
            _ => {}
        }
        if live && b.history.is_none() && b.asked.is_none() {
            let (tx, rx) = mpsc::channel();
            let _ = std::thread::Builder::new().name("Quiz".into()).spawn(move || {
                let _ = tx.send(load_history(&stats::folder(), stats::today()));
            });
            b.asked = Some(rx)
        }
        let history = b.history.as_ref().map_or(Ready::Loading, |s| Ready::Songs(s.len()));
        b.take_found();
        let (mode, chosen) = (self.v.quiz.mode, self.quiz_chosen());
        let best = self.quiz_best();
        let asks = |kind: Kind| if mode.looks_up() && kind != chosen { Mode::Song } else { mode };
        let ready = self.quiz_ready(Kind::History, history, chosen == Kind::History, live);
        let mut out = vec![Source { kind: Kind::History, icon: Icon::Chart, title: tr("Your top songs of the last 3 months").into(), ready, asks: asks(Kind::History), best: best.of(Kind::History, mode) }];
        if let Some((uri, name)) = self.v.quiz.list.clone() {
            let songs = self.quiz_list(&uri, live);
            let ready = self.quiz_ready(Kind::List, songs, chosen == Kind::List, live);
            let icon = if uri == LIKED { Icon::Heart } else { Icon::Music };
            out.push(Source { kind: Kind::List, icon, title: name, ready, asks: asks(Kind::List), best: best.of(Kind::List, mode) })
        }
        out
    }
    /// The kind of songs chosen: the top songs, where there is no list.
    fn quiz_chosen(&self) -> Kind {
        if self.v.quiz.list.is_some() {
            self.v.quiz.kind
        } else {
            Kind::History
        }
    }
    /// How far the songs of `kind`, which are as far as `songs` says, are for a game of the
    /// question chosen. Release years and lyrics are looked up for the chosen songs alone, and
    /// only while the page is open.
    fn quiz_ready(&mut self, kind: Kind, songs: Ready, chosen: bool, live: bool) -> Ready {
        let Ready::Songs(all) = songs else { return songs };
        let b = &self.v.quiz;
        let mode = b.mode;
        let Some(list) = b.songs_of(kind) else { return songs };
        let count = askable_count(mode, list, &b.facts, false);
        if mode == Mode::Artist && all >= MIN_SONGS && artist_count(list) < LEAST_ARTISTS {
            return Ready::Artists(artist_count(list));
        }
        if !mode.looks_up() {
            return Ready::Songs(count);
        }
        if !chosen {
            return Ready::Songs(all);
        }
        if b.finding.as_ref().is_some_and(|(k, m, _)| *k == kind && *m == mode) {
            return Ready::Finding;
        }
        let (most, want) = if mode == Mode::Year { (TRY_YEARS, WANT_YEARS) } else { (TRY_LYRICS, WANT_LYRICS) };
        let tried = b.tried.get(&mode);
        let looked = |t: &Track| tried.is_some_and(|s| s.contains(&t.uri));
        let known = |t: &Track| can_ask(mode, t, &b.facts);
        let done = list.iter().filter(|t| looked(t)).count();
        // Release years and lyrics come from Spotify, for its own songs.
        let mut left: Vec<String> = list.iter().filter(|t| t.uri.starts_with("spotify:track:") && !looked(t) && !known(t)).map(|t| t.uri.clone()).collect();
        if count >= want || left.is_empty() || done >= most {
            return Ready::Songs(count);
        }
        if live {
            shuffle(&mut left, &mut Rng::new(seed()));
            left.truncate(most - done);
            let rx = self.jobs.quiz_facts(mode, left, want - count);
            self.v.quiz.finding = Some((kind, mode, rx));
        }
        Ready::Finding
    }
    /// The songs of the list the quiz was opened from, out of the page of that list.
    fn quiz_list(&mut self, uri: &str, live: bool) -> Ready {
        let route = Route::item(uri);
        let Some(page) = self.pages.get(&route).cloned() else {
            if self.errors.contains_key(&route) {
                return Ready::Failed;
            }
            if live {
                self.ensure(&route)
            }
            return Ready::Loading;
        };
        if !self.v.quiz.songs.as_ref().is_some_and(|(p, _)| Arc::ptr_eq(p, &page)) {
            let songs = page.playback().map(|(_, _, ts)| pool(ts, usize::MAX)).unwrap_or_default();
            self.v.quiz.songs = Some((page, songs))
        }
        Ready::Songs(self.v.quiz.songs.as_ref().map_or(0, |(_, s)| s.len()))
    }
}

pub(crate) fn artists(t: &Track) -> String {
    if !t.artist_names.is_empty() {
        return t.artist_names.clone();
    }
    t.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
}
/// Seconds with a tenth, as the language writes them.
fn seconds(ms: u64) -> String {
    let s = format!("{:.1}", ms as f64 / 1000.);
    let s = if i18n::current() == i18n::Language::English { s } else { s.replace('.', ",") };
    tf("{seconds} s", &[("seconds", &s)])
}

/// The choice of songs, and the way to begin: alone, or in a Jam this app hosts with the guests
/// of `lobby` who can play along.
fn start_screen(ui: &mut Ui, sources: &[Source], chosen: Kind, mode: Mode, lobby: Option<&jam_quiz::Lobby>) -> Option<Input> {
    let mut input = None;
    para(ui, mode.about());
    ui.space(28.);
    section_title(ui, tr("Choose the question"));
    ui.space(10.);
    let w = ui.available_width();
    let cols = if w >= 960. { 4 } else if w >= 420. { 2 } else { 1 };
    for (n, b) in cells(ui, Mode::ALL.len(), cols, vec2(12., 12.), 72.) {
        let m = Mode::ALL[n];
        let (r, h) = hit(ui, ("quiz-mode", m), b, m.name());
        let on = ui.ctx.animate_bool(r.id.with("on"), m == mode, Tuning::SNAP).clamp(0., 1.);
        surface(ui, b, 16., h * 0.6);
        if on > 0.01 {
            ui.painter().stroke(b, 16., 2., accent_color().fade(on))
        }
        let mid = vec2(b.left() + 34., b.center().y);
        ui.painter().fill(Rect::from_center_size(mid, vec2(40., 40.)), Corner::Capsule, accent_color().fade(0.16 + 0.1 * on));
        ui.painter().icon(mid, 19., m.icon(), accent_color());
        let (x, w) = (64., b.width() - 64. - 14.);
        text(ui, sub(b, x, 15., w, 22.), m.name(), 15., Weight::Semibold, WHITE);
        text(ui, sub(b, x, 37., w, 20.), m.line(), 12.5, Weight::Regular, MUTED);
        if r.clicked() {
            input = Some(Input::Ask(m))
        }
    }
    ui.space(22.);
    section_title(ui, tr("Choose the songs"));
    ui.space(10.);
    let cols = if ui.available_width() < 600. { 1 } else { 2 };
    for (n, b) in cells(ui, sources.len(), cols, vec2(12., 12.), 104.) {
        let s = &sources[n];
        let (r, h) = hit(ui, ("quiz-source", s.kind), b, &s.title);
        let on = ui.ctx.animate_bool(r.id.with("on"), s.kind == chosen, Tuning::SNAP).clamp(0., 1.);
        surface(ui, b, 18., h * 0.6);
        if on > 0.01 {
            ui.painter().stroke(b, 18., 2., accent_color().fade(on))
        }
        let mid = vec2(b.left() + 44., b.top() + 52.);
        ui.painter().fill(Rect::from_center_size(mid, vec2(48., 48.)), Corner::Capsule, accent_color().fade(0.16 + 0.1 * on));
        ui.painter().icon(mid, 23., s.icon, accent_color());
        let (x, w) = (84., b.width() - 84. - 52.);
        text(ui, sub(b, x, 18., w, 24.), &s.title, 16., Weight::Semibold, WHITE);
        let needs = |pattern: &str, least: usize, n: usize| tf(pattern, &[("least", &least.to_string()), ("count", &n.to_string())]);
        let (detail, color) = match s.ready {
            Ready::Loading => (tr("Loading…").to_owned(), MUTED),
            Ready::Finding if s.asks == Mode::Year => (tr("Getting release years…").to_owned(), MUTED),
            Ready::Finding => (tr("Finding lyrics…").to_owned(), MUTED),
            Ready::Failed => (tr("Couldn't load the songs").to_owned(), WRONG),
            Ready::Artists(n) => (needs("Needs songs by {least} artists, this has {count}", LEAST_ARTISTS, n), PINK),
            Ready::Songs(n) if n >= s.asks.least() && s.asks == Mode::Lyrics => (i18n::tn("{count} song with lyrics", "{count} songs with lyrics", n as u64), MUTED),
            Ready::Songs(n) if n >= s.asks.least() => (i18n::tn("{count} song", "{count} songs", n as u64), MUTED),
            Ready::Songs(n) => {
                let pattern = match (s.asks, s.kind) {
                    (Mode::Year, _) => "Needs {least} songs with a known year, this has {count}",
                    (Mode::Lyrics, _) => "Needs {least} songs with lyrics, this has {count}",
                    (_, Kind::History) => "Needs {least} songs, you've heard {count}",
                    (_, Kind::List) => "Needs {least} songs that can play, this has {count}",
                };
                (needs(pattern, s.asks.least(), n), PINK)
            }
        };
        text(ui, sub(b, x, 44., w, 20.), &detail, 13.5, Weight::Regular, color);
        if s.best > 0 {
            let best = tf("Best: {score}", &[("score", &format_count(u64::from(s.best)))]);
            text(ui, sub(b, x, 66., w, 20.), &best, 13., Weight::Medium, FAINT)
        }
        if on > 0.01 {
            let m = vec2(b.right() - 28., b.top() + 28.);
            ui.painter().fill(Rect::from_center_size(m, vec2(24., 24.)), Corner::Capsule, accent_color().fade(on));
            ui.painter().icon(m, 15., Icon::Check, ink_color().fade(on))
        }
        if r.clicked() {
            input = Some(Input::Choose(s.kind))
        }
    }
    ui.space(22.);
    let ready = sources.iter().find(|s| s.kind == chosen).is_some_and(|s| s.ready.enough(mode));
    let a = row(ui, 44.);
    let w = button_width(ui, tr("Start"), 15., 64., 140.);
    let opacity = ui.opacity;
    if !ready {
        ui.opacity *= 0.45
    }
    let go = ui.add_enabled(ready, |ui| button(ui, "quiz-start", sub(a, 0., 0., w, 44.), tr("Start"), Some(Icon::Play), 15., Tone::Main, true));
    ui.opacity = opacity;
    if go && ready {
        input = Some(Input::Start)
    }
    if let Some(lobby) = lobby {
        let names = |n: &[String]| n.join(", ");
        let shared = lobby.songs >= mode.least();
        if !lobby.players.is_empty() {
            // Beside the other where there is room for both, under it where there is not.
            let label = tr("Play with everyone in the Jam");
            let jw = button_width(ui, label, 15., 64., 200.);
            let b = if a.width() >= w + 12. + jw {
                sub(a, w + 12., 0., jw, 44.)
            } else {
                ui.space(10.);
                let a = row(ui, 44.);
                sub(a, 0., 0., jw.min(a.width()), 44.)
            };
            let can = ready && shared;
            if !can {
                ui.opacity *= 0.45
            }
            let go = ui.add_enabled(can, |ui| button(ui, "quiz-jam", b, label, Some(Icon::Connect), 15., Tone::Main, false));
            ui.opacity = opacity;
            if go && can {
                input = Some(Input::StartJam)
            }
            ui.space(12.);
            let a = row(ui, 20.);
            text(ui, a, &tf("Playing along: {names}", &[("names", &names(&lobby.players))]), 13.5, Weight::Medium, MUTED);
            if ready && !shared {
                ui.space(4.);
                let a = row(ui, 20.);
                let said = tf("Needs {least} songs others can play too, this has {count}", &[("least", &mode.least().to_string()), ("count", &lobby.songs.to_string())]);
                text(ui, a, &said, 13.5, Weight::Regular, PINK);
            }
        } else {
            ui.space(12.);
        }
        if !lobby.older.is_empty() {
            ui.space(4.);
            let a = row(ui, 20.);
            text(ui, a, &tf("Can't play along, their Fourify is too old: {names}", &[("names", &names(&lobby.older))]), 13.5, Weight::Regular, FAINT);
        }
    }
    ui.space(30.);
    para(ui, tr("What's playing pauses during the quiz and goes on afterwards. Quiz songs don't count in your stats."));
    ui.space(12.);
    input
}

/// The first screen in a Jam, as the pictures of the game with the Jam show it.
#[cfg(test)]
pub(crate) fn start_shot(ui: &mut Ui, lobby: &jam_quiz::Lobby) {
    let sources = vec![
        Source { kind: Kind::History, icon: Icon::Chart, title: tr("Your top songs of the last 3 months").into(), ready: Ready::Songs(46), asks: Mode::Song, best: 6_420 },
        Source { kind: Kind::List, icon: Icon::Music, title: "Late Night Drive".into(), ready: Ready::Songs(31), asks: Mode::Song, best: 0 },
    ];
    start_screen(ui, &sources, Kind::List, Mode::Song, Some(lobby));
}

/// A round, the end, or the word that the songs did not play.
fn game_screen(ui: &mut Ui, game: &Quiz, now: u64, covers: &mut Vec<(Rect, ImageSet)>) -> Option<Input> {
    match (game.stage, game.round.as_ref()) {
        (Stage::Question | Stage::Reveal, Some(r)) => {
            let mut input = None;
            let shown = (game.stage == Stage::Reveal).then_some(r);
            let marks: Vec<bool> = game.done.iter().chain(shown).map(Round::right).collect();
            header(ui, game.number(), game.rounds, game.score, &marks);
            ui.space(18.);
            if game.stage == Stage::Question {
                let clock = match r.heard {
                    None => Clock::Wait(tr("Getting the song ready…")),
                    Some(heard) => Clock::Run { end: heard + ANSWER_MS, sounding: r.sounding, failed: false, prompt: game.mode.prompt() },
                };
                question(ui, clock, now)
            } else {
                let verdict = Verdict { right: r.right(), picked: r.picked.is_some(), points: r.points, took: r.took };
                let next = if game.last() { tr("See results") } else { tr("Next") };
                let k = game.since(now) as f32 / REVEAL_MS as f32;
                if reveal(ui, game.song(r.song), verdict, Some(next), k, covers) {
                    input = Some(Input::Next)
                }
            }
            ui.space(16.);
            let q = &r.question;
            if let Some(c) = &q.clue {
                let filled = (game.stage == Stage::Reveal).then(|| q.names[q.right].0.as_str());
                clue_card(ui, c, filled);
                ui.space(16.);
            }
            let pick = match (game.stage, r.heard) {
                (Stage::Reveal, _) => Pick::Shown { right: q.right, picked: r.picked },
                (_, None) => Pick::Closed,
                _ => Pick::Open,
            };
            if let Some(n) = choice_grid(ui, game.number(), &q.names, pick) {
                input = Some(Input::Answer(n))
            }
            ui.space(16.);
            let hint = if game.stage == Stage::Question { tr("Press 1–4 to answer") } else { tr("Press Enter to go on") };
            let a = row(ui, 20.);
            center(ui, a, hint, 13., Weight::Medium, FAINT);
            input
        }
        (Stage::GaveUp, _) => gave_up(ui),
        _ => end_screen(ui, game, covers),
    }
}

/// The round, the score, and a mark for each round: how it went, or that it is still to come.
/// `marks` are those that went, right or not.
pub(crate) fn header(ui: &mut Ui, number: usize, rounds: usize, score: u32, marks: &[bool]) {
    let a = row(ui, 26.);
    let round = tf("Round {n} of {total}", &[("n", &number.to_string()), ("total", &rounds.to_string())]);
    text(ui, sub(a, 0., 0., a.width() * 0.6, 26.), &round, 15., Weight::Semibold, MUTED);
    right(ui, a, &i18n::tn("{count} point", "{count} points", u64::from(score)), 15., Weight::Bold, WHITE);
    ui.space(10.);
    let a = row(ui, 6.);
    let n = rounds.max(1);
    let gap = 6.;
    let w = (a.width() - gap * (n - 1) as f32) / n as f32;
    for i in 0..n {
        let c = match marks.get(i) {
            Some(true) => RIGHT,
            Some(false) => WRONG,
            None if i + 1 == number => accent_color(),
            None => Color::white(0.12),
        };
        ui.painter().fill(sub(a, i as f32 * (w + gap), 0., w, 6.), Corner::Capsule, c)
    }
}

/// How the time to answer stands.
pub(crate) enum Clock<'a> {
    /// Nothing to answer yet: a spinner and these words.
    Wait(&'a str),
    /// The time runs out at `end`. `failed` where the song could not play, and it runs all the
    /// same.
    Run { end: u64, sounding: bool, failed: bool, prompt: &'a str },
    /// The answer is in with `left` ms to go, or the time ran out.
    Held { left: u64, prompt: &'a str },
}

/// The time left to answer, as a ring that empties.
pub(crate) fn question(ui: &mut Ui, clock: Clock, now: u64) {
    let a = row(ui, PANEL);
    surface(ui, a, 22., 0.);
    let mid = vec2(a.center().x, a.top() + 88.);
    let (radius, width) = (52., 8.);
    let track = Color::white(0.1);
    ui.painter().arc(mid, radius, width, 0., TAU, track, track);
    let prompt = sub(a, 0., PANEL - 52., a.width(), 26.);
    let ring = |ui: &mut Ui, left: u64| {
        let k = left as f32 / ANSWER_MS as f32;
        // The last five seconds turn red.
        let c = accent_color().lerp(WRONG, (1. - left as f32 / 5_000.).clamp(0., 1.));
        if k > 0.002 {
            ui.painter().arc(mid, radius, width, -FRAC_PI_2, TAU * k, c, c)
        }
    };
    match clock {
        Clock::Wait(words) => {
            sized_spinner(ui, mid, 0.7, 16.);
            center(ui, prompt, words, 16., Weight::Semibold, MUTED);
        }
        Clock::Run { end, sounding, failed, prompt: words } => {
            let left = end.saturating_sub(now).min(ANSWER_MS);
            ring(ui, left);
            center(ui, Rect::from_center_size(mid - vec2(0., 7.), vec2(90., 40.)), &left.div_ceil(1000).to_string(), 34., Weight::Bold, WHITE);
            if failed {
                ui.painter().icon(mid + vec2(0., 27.), 16., Icon::Warning, WRONG);
                center(ui, prompt, words, 17., Weight::Semibold, WRONG)
            } else {
                bars(ui, mid + vec2(0., 27.), 18., sounding);
                center(ui, prompt, words, 17., Weight::Semibold, WHITE)
            }
        }
        Clock::Held { left, prompt: words } => {
            ring(ui, left.min(ANSWER_MS));
            if left > 0 {
                ui.painter().fill(Rect::from_center_size(mid, vec2(46., 46.)), Corner::Capsule, accent_color().fade(0.18));
                ui.painter().icon(mid, 24., Icon::Check, accent_color())
            } else {
                center(ui, Rect::from_center_size(mid - vec2(0., 2.), vec2(90., 40.)), "0", 34., Weight::Bold, MUTED)
            }
            center(ui, prompt, words, 16., Weight::Semibold, MUTED)
        }
    }
}

/// How an answer went.
pub(crate) struct Verdict {
    pub right: bool,
    /// One of the four was picked, rather than none in time.
    pub picked: bool,
    pub points: u32,
    pub took: u64,
}

/// The song after the answer, and the way on: `next`, the words of a button, and `k`, how far
/// the line to the next round is. Returns whether the button was pressed.
pub(crate) fn reveal(ui: &mut Ui, song: &Track, v: Verdict, next: Option<&str>, k: f32, covers: &mut Vec<(Rect, ImageSet)>) -> bool {
    let a = row(ui, PANEL);
    surface(ui, a, 22., 0.);
    let side = if a.width() < 520. { 104. } else { 150. };
    covers.push((sub(a, 28., 28., side, side), song.art.clone()));
    let x = 28. + side + 24.;
    let w = a.width() - x - 28.;
    let (verdict, color) = if v.right {
        (tr("Correct!"), RIGHT)
    } else if v.picked {
        (tr("Not quite"), WRONG)
    } else {
        (tr("Time's up"), WRONG)
    };
    text(ui, sub(a, x, 26., w, 32.), verdict, 26., Weight::Bold, color);
    let gained = if v.points > 0 {
        format!("+{} · {}", i18n::tn("{count} point", "{count} points", u64::from(v.points)), seconds(v.took))
    } else {
        tr("No points").to_owned()
    };
    text(ui, sub(a, x, 60., w, 20.), &gained, 14., Weight::Medium, MUTED);
    text(ui, sub(a, x, 94., w, 28.), &song.title, 21., Weight::Bold, WHITE);
    text(ui, sub(a, x, 124., w, 22.), &artists(song), 15., Weight::Regular, MUTED);
    let pressed = next.is_some_and(|label| {
        let bw = button_width(ui, label, 14., 56., 120.);
        let b = sub(a, a.width() - 28. - bw, PANEL - 28. - 40., bw, 40.);
        button(ui, "quiz-next", b, label, Some(Icon::ChevronRight), 14., Tone::Main, true)
    });
    // It goes on by itself when this line is full.
    let line = sub(a, 28., PANEL - 14., a.width() - 56., 3.);
    ui.painter().fill(line, Corner::Capsule, Color::white(0.08));
    ui.painter().fill(sub(line, 0., 0., line.width() * k.clamp(0., 1.), 3.), Corner::Capsule, accent_color().fade(0.8));
    pressed
}

/// What can be done with the four names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pick {
    /// Nothing yet, before the song sounds.
    Closed,
    Open,
    /// This one was picked, and the answer is still to come.
    Picked(usize),
    /// The answer: `right` is green, a wrong pick red.
    Shown { right: usize, picked: Option<usize> },
}

/// The four names, each a title and its artists. Returns the one clicked. `key` tells the rounds
/// apart.
pub(crate) fn choice_grid(ui: &mut Ui, key: usize, names: &[(String, String)], pick: Pick) -> Option<usize> {
    let cols = if ui.available_width() < 600. { 1 } else { 2 };
    let mut out = None;
    for (i, b) in cells(ui, names.len().min(4), cols, vec2(12., 12.), 76.) {
        let (title, by) = &names[i];
        let opacity = ui.opacity;
        let (mut hover, mut mark) = (0., None);
        match pick {
            Pick::Open => {
                let label = if by.is_empty() { title.clone() } else { format!("{title} · {by}") };
                let (resp, h) = hit(ui, ("quiz-choice", key, i), b, &label);
                hover = h;
                if resp.clicked() {
                    out = Some(i)
                }
            }
            // Nothing to know it by yet.
            Pick::Closed => ui.opacity *= 0.55,
            Pick::Picked(p) if p == i => mark = Some((accent_color(), None)),
            Pick::Picked(_) => ui.opacity *= 0.4,
            Pick::Shown { right, .. } if right == i => mark = Some((RIGHT, Some(Icon::Check))),
            Pick::Shown { picked: Some(p), .. } if p == i => mark = Some((WRONG, Some(Icon::Close))),
            Pick::Shown { .. } => ui.opacity *= 0.4,
        }
        surface(ui, b, 18., hover);
        if let Some((c, _)) = mark {
            ui.painter().fill(b, 18., c.fade(0.14));
            ui.painter().stroke(b, 18., 2., c)
        } else if hover > 0.01 {
            ui.painter().stroke(b, 18., 1.5, accent_color().fade(0.6 * hover))
        }
        let badge = Rect::from_center_size(vec2(b.left() + 34., b.center().y), vec2(32., 32.));
        ui.painter().fill(badge, Corner::Capsule, mark.map_or(Color::white(0.1 + 0.08 * hover), |(c, _)| c.fade(0.3)));
        center(ui, badge, &(i + 1).to_string(), 15., Weight::Bold, WHITE);
        let x = 66.;
        let w = b.width() - x - if mark.is_some_and(|(_, i)| i.is_some()) { 50. } else { 18. };
        // An artist, a year or a word alone is in the middle.
        if by.is_empty() {
            text(ui, sub(b, x, 0., w, b.height()), title, 18., Weight::Semibold, WHITE);
        } else {
            text(ui, sub(b, x, 15., w, 24.), title, 16.5, Weight::Semibold, WHITE);
            text(ui, sub(b, x, 40., w, 20.), by, 13.5, Weight::Regular, MUTED);
        }
        if let Some((c, Some(i))) = mark {
            ui.painter().icon(vec2(b.right() - 28., b.center().y), 20., i, c)
        }
        ui.opacity = opacity
    }
    out
}

/// What a round shows of its song: its name, or a line of its lyrics with the missing word, which
/// is `filled` in once the answer is out.
pub(crate) fn clue_card(ui: &mut Ui, c: &Clue, filled: Option<&str>) {
    let lyric = !c.line.is_empty();
    let a = row(ui, if lyric { 104. } else { 70. });
    surface(ui, a, 18., 0.);
    let w = a.width() - 48.;
    if !lyric {
        text(ui, sub(a, 24., 12., w, 26.), &c.title, 18., Weight::Bold, WHITE);
        text(ui, sub(a, 24., 38., w, 20.), &c.artists, 14., Weight::Regular, MUTED);
        return;
    }
    let by = if c.artists.is_empty() { c.title.clone() } else { format!("{} · {}", c.title, c.artists) };
    ui.painter().icon(vec2(a.left() + 32., a.top() + 27.), 15., Icon::Lyrics, muted_color());
    text(ui, sub(a, 48., 15., w - 24., 24.), &by, 13.5, Weight::Medium, MUTED);
    lyric_line(ui, sub(a, 24., 52., w, 36.), &c.line, filled);
}

/// A line of lyrics with its gap, as large as fits.
fn lyric_line(ui: &mut Ui, a: Rect, line: &str, filled: Option<&str>) {
    let (before, after) = line.split_once(BLANK).unwrap_or((line, ""));
    // The first word of a line begins with a capital.
    let word = filled.map(|w| {
        if before.chars().any(char::is_alphanumeric) {
            w.to_owned()
        } else {
            let mut cs = w.chars();
            cs.next().map(|f| f.to_uppercase().chain(cs).collect()).unwrap_or_default()
        }
    });
    let widths = |ui: &mut Ui, size: f32| {
        let gap = match &word {
            Some(w) => ui.ctx.measure(w, size, Weight::Bold).x + 16.,
            None => 84. * size / 22.,
        };
        (ui.ctx.measure(before, size, Weight::Semibold).x, gap, ui.ctx.measure(after, size, Weight::Semibold).x)
    };
    let mut size = 22.;
    let mut w = widths(ui, size);
    while size > 14. && w.0 + w.1 + w.2 > a.width() {
        size -= 1.;
        w = widths(ui, size)
    }
    let (bw, gw, aw) = w;
    let mut x = ((a.width() - bw - gw - aw) * 0.5).max(0.);
    text(ui, sub(a, x, 0., bw + 1., a.height()), before, size, Weight::Semibold, WHITE);
    x += bw;
    let gap = sub(a, x + 3., 2., gw - 6., a.height() - 4.);
    match &word {
        Some(w) => {
            ui.painter().fill(gap, 8., RIGHT.fade(0.16));
            center(ui, gap, w, size, Weight::Bold, RIGHT)
        }
        None => {
            ui.painter().fill(gap, 8., accent_color().fade(0.14));
            ui.painter().fill(sub(gap, 8., gap.height() - 6., gap.width() - 16., 3.), Corner::Capsule, accent_color())
        }
    }
    x += gw;
    text(ui, sub(a, x, 0., (a.width() - x).max(0.), a.height()), after, size, Weight::Semibold, WHITE)
}

/// The score, the way to play again, and every song with its answer.
fn end_screen(ui: &mut Ui, game: &Quiz, covers: &mut Vec<(Rect, ImageSet)>) -> Option<Input> {
    let mut input = None;
    if game.record {
        let a = row(ui, 30.);
        let s = tr("New best!");
        let w = ui.ctx.measure(s, 13.5, Weight::Bold).x + 46.;
        let b = sub(a, 0., 0., w, 30.);
        ui.painter().fill(b, Corner::Capsule, accent_color().fade(0.2));
        ui.painter().icon(vec2(b.left() + 18., b.center().y), 15., Icon::Star, accent_color());
        text(ui, sub(b, 32., 0., w - 36., 30.), s, 13.5, Weight::Bold, ACCENT);
        ui.space(14.);
    }
    let tiles = [
        (format_count(u64::from(game.score)), tr("Your score")),
        (format!("{}/{}", game.correct, game.done.len()), tr("Correct answers")),
        (format_count(u64::from(game.best.max(game.score))), tr("Best score")),
    ];
    let cols = if ui.available_width() < 520. { 1 } else { 3 };
    for (n, b) in cells(ui, tiles.len(), cols, vec2(12., 12.), 92.) {
        let (value, label) = &tiles[n];
        surface(ui, b, 16., 0.);
        text(ui, sub(b, 18., 14., b.width() - 36., 40.), value, 28., Weight::Bold, if n == 0 { ACCENT } else { WHITE });
        text(ui, sub(b, 18., 56., b.width() - 36., 20.), label, 13.5, Weight::Medium, MUTED)
    }
    ui.space(20.);
    let a = row(ui, 44.);
    let w = button_width(ui, tr("Play again"), 15., 64., 150.);
    if button(ui, "quiz-again", sub(a, 0., 0., w, 44.), tr("Play again"), Some(Icon::Repeat), 15., Tone::Main, true) {
        input = Some(Input::Start)
    }
    let d = button_width(ui, tr("Done"), 14., 44., 110.);
    if outline(ui, "quiz-done", sub(a, w + 12., 2., d, 40.), tr("Done")) {
        input = Some(Input::Done)
    }
    if !game.skipped.is_empty() {
        ui.space(14.);
        let n = game.skipped.len() as u64;
        let a = row(ui, 20.);
        text(ui, a, &i18n::tn("{count} song couldn't play and was left out", "{count} songs couldn't play and were left out", n), 13.5, Weight::Regular, MUTED)
    }
    if game.done.is_empty() {
        return input;
    }
    ui.space(32.);
    section_title(ui, tr("Your answers"));
    ui.space(8.);
    if let Some(uri) = answers(ui, game.done.iter().map(|r| (game.song(r.song), r.points, r.right())), covers) {
        input = Some(Input::Open(uri))
    }
    input
}

/// Every song of a game, with what its answer brought and whether it was right. Returns the link
/// of the one clicked.
pub(crate) fn answers<'a>(ui: &mut Ui, done: impl Iterator<Item = (&'a Track, u32, bool)>, covers: &mut Vec<(Rect, ImageSet)>) -> Option<String> {
    let mut out = None;
    for (n, (song, points, good)) in done.enumerate() {
        let a = row(ui, 58.);
        let w = a.width();
        if Route::link(&song.uri).is_some() {
            let (hit, h) = hit_line(ui, ("quiz-answer", n), a, &song.title);
            ui.painter().fill(a, 10., Color::white(0.07 * h));
            if hit.clicked() {
                out = Some(song.uri.clone())
            }
        }
        center(ui, sub(a, 0., 0., 34., 58.), &(n + 1).to_string(), 15., Weight::Bold, MUTED);
        covers.push((sub(a, 42., 7., 44., 44.), song.art.clone()));
        let words = w - 98. - 130.;
        text(ui, sub(a, 98., 9., words, 22.), &song.title, 15., Weight::Semibold, WHITE);
        text(ui, sub(a, 98., 30., words, 20.), &artists(song), 13., Weight::Regular, MUTED);
        let said = if points > 0 { format!("+{}", format_count(u64::from(points))) } else { "0".to_owned() };
        right(ui, sub(a, w - 130., 0., 84., 58.), &said, 15., Weight::Semibold, if points > 0 { WHITE } else { MUTED });
        let (i, c) = if good { (Icon::Check, RIGHT) } else { (Icon::Close, WRONG) };
        ui.painter().icon(vec2(a.right() - 24., a.center().y), 18., i, c)
    }
    out
}

fn gave_up(ui: &mut Ui) -> Option<Input> {
    ui.space(24.);
    state(ui, Icon::Warning, tr("Couldn't play the songs"), tr("A few songs in a row didn't play. Try again in a moment."), None);
    // Both ways out side by side, under the words.
    let a = row(ui, 40.);
    let (once, done) = (tr("Try again"), tr("Done"));
    let w = button_width(ui, once, 14., 58., 130.);
    let v = button_width(ui, done, 14., 44., 110.);
    let x = (a.width() - w - 10. - v) * 0.5;
    let again = button(ui, "quiz-again", sub(a, x, 1., w, 38.), once, Some(Icon::Repeat), 14., Tone::Main, true);
    let done = outline(ui, "quiz-done", sub(a, x + w + 10., 1., v, 38.), done);
    if again {
        Some(Input::Start)
    } else if done {
        Some(Input::Done)
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    fn song(n: usize) -> Track {
        Track {
            uri: format!("spotify:track:s{n}"),
            title: format!("Song {n}"),
            artist_names: format!("Artist {}", n % 3),
            duration_ms: 200_000,
            playable: true,
            ..Default::default()
        }
    }
    fn songs(n: usize) -> Vec<Track> {
        (0..n).map(song).collect()
    }
    fn status(id: u64, phase: Phase, heard_ms: u64) -> Status {
        Status { id, phase, heard_ms }
    }
    /// The song the action plays.
    fn played(actions: &[Action]) -> Option<usize> {
        actions.iter().find_map(|a| match a {
            Action::Play { song, .. } => Some(*song),
            _ => None,
        })
    }
    fn prepared(actions: &[Action]) -> Option<usize> {
        actions.iter().find_map(|a| match a {
            Action::Prepare(n) => Some(*n),
            _ => None,
        })
    }
    /// Which of the four is right.
    fn right_choice(q: &Quiz) -> usize {
        let r = q.round.as_ref().unwrap();
        // Of a game of guessing songs, the right one is the song of the round.
        if q.mode == Mode::Song {
            assert_eq!(r.question.names[r.question.right].0, q.song(r.song).title);
        }
        r.question.right
    }
    /// Plays the rounds that are left the way `answer` says, from `now` on, with play ids from
    /// `id`. Gives every action and the time after.
    fn play_out(q: &mut Quiz, mut now: u64, mut id: u64, answer: impl Fn(usize) -> Option<bool>) -> (Vec<Action>, u64) {
        let mut all = Vec::new();
        while q.stage == Stage::Question {
            id += 1;
            q.started(id);
            now += 500;
            all.extend(q.tick(now, Some(&status(id, Phase::Playing, 0))));
            now += 2_000;
            let right = right_choice(q);
            match answer(q.number()) {
                Some(true) => all.extend(q.answer(now, right)),
                Some(false) => all.extend(q.answer(now, (right + 1) % 4)),
                None => {
                    now += ANSWER_MS;
                    all.extend(q.tick(now, Some(&status(id, Phase::Ended, SNIPPET_MS))))
                }
            }
            assert_eq!(q.stage, Stage::Reveal);
            now += 1_000;
            all.extend(q.next(now));
        }
        (all, now)
    }

    #[test]
    fn choices_hold_the_answer_and_three_other_titles_anywhere() {
        let pool = songs(12);
        let mut rng = Rng::new(3);
        let mut at = [0; 4];
        for n in 0..400 {
            let song = n % pool.len();
            let c = choices(&pool, song, &mut rng).unwrap();
            assert!(c.contains(&song));
            let mut unique = c.to_vec();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), 4, "{c:?}");
            let mut titles: Vec<String> = c.iter().map(|&i| key(&pool[i].title)).collect();
            titles.sort();
            titles.dedup();
            assert_eq!(titles.len(), 4);
            at[c.iter().position(|&i| i == song).unwrap()] += 1
        }
        // The right one is in every place about as often.
        assert!(at.iter().all(|&n| n > 60), "{at:?}");
    }

    #[test]
    fn choices_need_other_titles() {
        let titled = |ts: &[&str]| ts.iter().enumerate().map(|(n, t)| Track { title: (*t).into(), ..song(n) }).collect::<Vec<_>>();
        let mut rng = Rng::new(9);
        // A live take of the same song is no other choice.
        let pool = titled(&["Paper Roads", "Paper Roads (Live)", "Ocean Hours", "Late Bloom"]);
        assert_eq!(choices(&pool, 0, &mut rng), None);
        let pool = titled(&["Paper Roads", "Paper Roads - Live at Home", "Ocean Hours", "Late Bloom", "Slow Lights"]);
        for _ in 0..50 {
            let c = choices(&pool, 0, &mut rng).unwrap();
            assert!(!c.contains(&1), "{c:?}");
        }
        assert_eq!(key("Paper Roads  [2019 Remaster]"), "paper roads");
        assert_eq!(key("(Sitting On) The Dock"), "(sitting on) the dock");
    }

    #[test]
    fn a_game_needs_eight_songs() {
        assert!(Quiz::new(Kind::List, songs(7), 1, 0, false, 0).is_none());
        let (q, _) = Quiz::new(Kind::List, songs(8), 1, 0, false, 0).unwrap();
        assert_eq!(q.rounds, 8);
        let (q, _) = Quiz::new(Kind::List, songs(40), 1, 0, false, 0).unwrap();
        assert_eq!(q.rounds, ROUNDS);
    }

    #[test]
    fn pools_leave_out_what_cannot_be_a_choice() {
        let mut ts = songs(6);
        ts[1].playable = false;
        ts[2].uri = "spotify:episode:e".into();
        ts.push(Track { title: "Song 0 - Remastered".into(), uri: "spotify:track:again".into(), ..song(0) });
        ts.push(song(3));
        ts.push(Track { title: " ".into(), ..song(30) });
        let p = pool(&ts, usize::MAX);
        let uris: Vec<&str> = p.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(uris, ["spotify:track:s0", "spotify:track:s3", "spotify:track:s4", "spotify:track:s5"]);
        assert_eq!(pool(&ts, 2).len(), 2);
    }

    #[test]
    fn songs_play_from_the_middle() {
        let mut rng = Rng::new(5);
        let (mut low, mut high) = (u64::MAX, 0);
        for _ in 0..1000 {
            match start_point(200_000, &mut rng) {
                Start::Ms(ms) => {
                    assert!((50_000..=130_000).contains(&ms), "{ms}");
                    (low, high) = (low.min(ms), high.max(ms))
                }
                s => panic!("{s:?}"),
            }
        }
        // All of that span is used.
        assert!(low < 55_000 && high > 125_000, "{low} {high}");
        for _ in 0..1000 {
            match start_point(0, &mut rng) {
                Start::Fraction(f) => assert!((0.25..0.65).contains(&f), "{f}"),
                s => panic!("{s:?}"),
            }
        }
    }

    #[test]
    fn the_time_runs_from_when_the_song_sounds() {
        let (mut q, actions) = Quiz::new(Kind::History, songs(10), 7, 1_000, false, 0).unwrap();
        assert!(played(&actions).is_some());
        q.started(1);
        // It loads: no clock yet, and no answer.
        assert!(q.tick(5_000, Some(&status(1, Phase::Loading, 0))).is_empty());
        assert!(q.answer(5_000, 0).is_empty());
        assert_eq!((q.stage, q.round.as_ref().unwrap().heard), (Stage::Question, None));
        // What the player says of another play is not about this one.
        assert!(q.tick(5_100, Some(&status(99, Phase::Failed("old".into()), 0))).is_empty());
        assert!(q.tick(5_100, Some(&status(99, Phase::Playing, 0))).is_empty());
        assert_eq!(q.round.as_ref().unwrap().heard, None);
        // It sounds from 6 s on, and the player is heard of 200 ms later.
        q.tick(6_200, Some(&status(1, Phase::Playing, 200)));
        let r = q.round.as_ref().unwrap();
        assert_eq!((r.heard, r.sounding), (Some(6_000), true));
        // The right answer 3 s after it began.
        let right = right_choice(&q);
        q.answer(9_000, right);
        let r = q.round.as_ref().unwrap();
        assert_eq!((q.stage, r.took, r.points, q.score, q.correct), (Stage::Reveal, 3_000, 820, 820, 1));
        // A second answer changes nothing.
        q.answer(9_100, (right + 1) % 4);
        assert_eq!(q.score, 820);
    }

    #[test]
    fn scores() {
        assert_eq!(points(0), 1000);
        assert_eq!(points(7_500), 550);
        assert_eq!(points(ANSWER_MS), 100);
        assert_eq!(points(ANSWER_MS + 5_000), 100);
        assert_eq!(points(1), 1000);
        assert_eq!(points(10), 999);
    }

    #[test]
    fn no_answer_in_time_is_no_points() {
        let (mut q, _) = Quiz::new(Kind::History, songs(10), 2, 0, false, 0).unwrap();
        q.started(1);
        q.tick(1_000, Some(&status(1, Phase::Playing, 0)));
        q.tick(12_000, Some(&status(1, Phase::Ended, SNIPPET_MS)));
        assert_eq!(q.stage, Stage::Question);
        assert!(!q.round.as_ref().unwrap().sounding);
        q.tick(15_999, Some(&status(1, Phase::Ended, SNIPPET_MS)));
        assert_eq!(q.stage, Stage::Question);
        q.tick(16_000, Some(&status(1, Phase::Ended, SNIPPET_MS)));
        let r = q.round.as_ref().unwrap();
        assert_eq!((q.stage, r.picked, r.points, r.took, q.score), (Stage::Reveal, None, 0, ANSWER_MS, 0));
        // A wrong answer is none either.
        let (mut q, _) = Quiz::new(Kind::History, songs(10), 2, 0, false, 0).unwrap();
        q.started(1);
        q.tick(0, Some(&status(1, Phase::Playing, 0)));
        let wrong = (right_choice(&q) + 2) % 4;
        q.answer(1_000, wrong);
        assert_eq!((q.score, q.correct, q.round.as_ref().unwrap().right()), (0, 0, false));
    }

    #[test]
    fn the_answer_goes_on_by_itself() {
        let (mut q, _) = Quiz::new(Kind::History, songs(10), 4, 0, false, 0).unwrap();
        q.started(1);
        q.tick(100, Some(&status(1, Phase::Playing, 0)));
        q.answer(2_000, 0);
        assert!(q.tick(2_000 + REVEAL_MS - 1, None).is_empty());
        let actions = q.tick(2_000 + REVEAL_MS, None);
        assert_eq!(actions[0], Action::Stop);
        assert!(played(&actions).is_some());
        assert_eq!((q.stage, q.number(), q.done.len()), (Stage::Question, 2, 1));
    }

    #[test]
    fn the_next_song_gets_ready_while_one_plays() {
        let (mut q, actions) = Quiz::new(Kind::List, songs(12), 11, 0, false, 0).unwrap();
        let (first, second) = (played(&actions).unwrap(), prepared(&actions).unwrap());
        assert_ne!(first, second);
        // The first two at once, before anything else.
        assert!(matches!(actions.as_slice(), [Action::Play { .. }, Action::Prepare(_)]));
        q.started(1);
        q.tick(100, Some(&status(1, Phase::Playing, 0)));
        q.answer(500, 0);
        let actions = q.next(600);
        assert_eq!(played(&actions), Some(second));
        let third = prepared(&actions).unwrap();
        assert!(third != first && third != second);
        // Nothing gets ready for after the last round.
        let (all, _) = play_out(&mut q, 1_000, 10, |_| Some(true));
        assert_eq!(q.stage, Stage::End);
        assert_eq!(all.iter().filter(|a| matches!(a, Action::Prepare(_))).count(), ROUNDS - 3);
        // No song twice.
        let mut asked: Vec<usize> = q.done.iter().map(|r| r.song).collect();
        asked.sort();
        asked.dedup();
        assert_eq!(asked.len(), ROUNDS);
    }

    #[test]
    fn a_song_that_cannot_play_gives_way_to_another() {
        let (mut q, actions) = Quiz::new(Kind::History, songs(12), 21, 0, true, 0).unwrap();
        let (first, ready) = (played(&actions).unwrap(), prepared(&actions).unwrap());
        q.started(1);
        let actions = q.tick(800, Some(&status(1, Phase::Failed("gone".into()), 0)));
        assert_eq!(actions[0], Action::Stop);
        // The song that got ready plays in its place, and the round is still the first one.
        assert_eq!(played(&actions), Some(ready));
        assert_ne!(ready, first);
        assert_eq!((q.stage, q.number(), q.done.len()), (Stage::Question, 1, 0));
        assert_eq!(q.skipped, vec![(first, "gone".to_owned())]);
        // A play that sounds puts the count of failures back.
        q.started(2);
        q.tick(1_000, Some(&status(2, Phase::Playing, 0)));
        q.answer(1_500, right_choice(&q));
        q.next(2_000);
        q.started(3);
        q.tick(2_100, Some(&status(3, Phase::Failed("gone".into()), 0)));
        q.started(4);
        q.tick(2_200, Some(&status(4, Phase::Failed("gone".into()), 0)));
        assert_eq!((q.stage, q.number()), (Stage::Question, 2));
        // The third in a row is too many.
        q.started(5);
        let actions = q.tick(2_300, Some(&status(5, Phase::Failed("gone".into()), 0)));
        assert_eq!(q.stage, Stage::GaveUp);
        assert_eq!(actions, vec![Action::Stop, Action::ResumeMain]);
        assert!(q.tick(9_000, None).is_empty());
        assert_eq!(q.wait(), None);
        assert_eq!(q.leave(), vec![Action::Stop]);
    }

    #[test]
    fn a_song_that_does_not_come_counts_as_one_that_cannot_play() {
        let (mut q, actions) = Quiz::new(Kind::History, songs(10), 8, 0, false, 0).unwrap();
        let first = played(&actions).unwrap();
        q.started(1);
        assert!(q.tick(LOAD_MS - 1, Some(&status(1, Phase::Loading, 0))).is_empty());
        let actions = q.tick(LOAD_MS, None);
        assert_eq!(actions[0], Action::Stop);
        assert!(played(&actions).is_some_and(|s| s != first));
        // One that ends without a sound did not play either.
        q.started(2);
        let actions = q.tick(LOAD_MS + 100, Some(&status(2, Phase::Ended, 0)));
        assert!(played(&actions).is_some());
        assert_eq!(q.skipped.len(), 2);
    }

    #[test]
    fn ten_rounds_and_the_end() {
        let (mut q, _) = Quiz::new(Kind::History, songs(30), 13, 0, true, 5_000).unwrap();
        let (all, _) = play_out(&mut q, 0, 0, |n| Some(n != 4).filter(|_| n != 7));
        assert_eq!((q.stage, q.done.len(), q.correct), (Stage::End, ROUNDS, 8));
        // Eight right answers 2 s after the song began: 100 + 900 * 13 / 15.
        assert_eq!(q.score, 8 * 880);
        assert!(q.record);
        assert!(all.contains(&Action::SaveBest { kind: Kind::History, mode: Mode::Song, score: 8 * 880 }));
        assert_eq!(all.iter().filter(|a| **a == Action::ResumeMain).count(), 1);
        assert_eq!(q.wait(), None);
        // Nothing more happens.
        assert!(q.tick(1 << 40, None).is_empty());
        assert!(q.next(1 << 40).is_empty());
        // A score that is no better is not kept.
        let (mut q, _) = Quiz::new(Kind::List, songs(8), 13, 0, false, 9_000).unwrap();
        let (all, _) = play_out(&mut q, 0, 0, |_| Some(true));
        assert_eq!((q.done.len(), q.score, q.record), (8, 8 * 880, false));
        assert!(!all.iter().any(|a| matches!(a, Action::SaveBest { .. } | Action::ResumeMain)));
    }

    #[test]
    fn a_game_with_too_few_songs_left_ends_early() {
        let (mut q, _) = Quiz::new(Kind::List, songs(8), 17, 0, false, 0).unwrap();
        q.started(1);
        q.tick(100, Some(&status(1, Phase::Failed("gone".into()), 0)));
        play_out(&mut q, 200, 1, |_| Some(true));
        assert_eq!((q.stage, q.done.len(), q.skipped.len()), (Stage::End, 7, 1));
    }

    #[test]
    fn what_played_before_pauses_and_goes_on() {
        let (mut q, actions) = Quiz::new(Kind::History, songs(10), 1, 0, true, 0).unwrap();
        assert_eq!(actions[0], Action::PauseMain);
        assert_eq!(q.leave(), vec![Action::Stop, Action::ResumeMain]);
        assert_eq!(q.leave(), vec![Action::Stop]);
        // Nothing to pause, nothing to let go on.
        let (mut q, actions) = Quiz::new(Kind::History, songs(10), 1, 0, false, 0).unwrap();
        assert!(!actions.contains(&Action::PauseMain));
        let (all, _) = play_out(&mut q, 0, 0, |_| Some(false));
        assert!(!all.contains(&Action::ResumeMain));
        assert_eq!(q.leave(), vec![Action::Stop]);
        // It goes on once the game is over, and only then.
        let (mut q, _) = Quiz::new(Kind::History, songs(10), 1, 0, true, 0).unwrap();
        let (all, _) = play_out(&mut q, 0, 0, |_| None);
        assert_eq!(all.last(), Some(&Action::ResumeMain));
        assert_eq!(all.iter().filter(|a| **a == Action::ResumeMain).count(), 1);
        assert_eq!(q.leave(), vec![Action::Stop]);
    }

    #[test]
    fn best_scores_are_kept() {
        let dir = std::env::temp_dir().join(format!("fourify-test-quiz-best-{}", std::process::id()));
        let path = dir.join("quiz.json");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(load_best(&path), Best::default());
        let mut best = Best::default();
        best.set(Kind::History, Mode::Song, 4_200);
        best.set(Kind::List, Mode::Song, 900);
        best.set(Kind::List, Mode::Song, 300);
        best.set(Kind::List, Mode::Lyrics, 2_500);
        store_best(&path, &best);
        saving::flush();
        assert_eq!(load_best(&path), Best { history: 4_200, list: 900, lyrics: Pair { history: 0, list: 2_500 }, ..Default::default() });
        assert_eq!(load_best(&path).of(Kind::List, Mode::Song), 900);
        // Each question has its own.
        assert_eq!((load_best(&path).of(Kind::List, Mode::Lyrics), load_best(&path).of(Kind::List, Mode::Year)), (2_500, 0));
        fs::write(&path, b"{\"history\": 12").unwrap();
        assert_eq!(load_best(&path), Best::default());
        // The scores kept before the other questions are those of guessing songs.
        fs::write(&path, b"{\"list\": 12}").unwrap();
        assert_eq!(load_best(&path), Best { list: 12, ..Default::default() });
        // The tests keep away from the scores of this computer.
        assert!(best_path().starts_with(std::env::temp_dir()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn top_songs_come_from_the_last_three_months() {
        let dir = std::env::temp_dir().join(format!("fourify-test-quiz-history-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let today = model::days_from_civil(2026, 12, 26);
        let keep = |n: usize, day: i64, times: u64| {
            for i in 0..times {
                let p = stats::Play {
                    at: (day * stats::DAY) as u64 + (8 + i) * 3_600_000,
                    ms: 60_000,
                    uri: format!("spotify:track:h{n}"),
                    title: format!("Song {n}"),
                    artists: vec![ArtistRef { uri: "spotify:artist:a".into(), name: "Ada".into() }],
                    art: if i == 0 { format!("https://i.scdn.co/image/{n}") } else { String::new() },
                    ..Default::default()
                };
                stats::keep(&dir, &p).unwrap()
            }
        };
        // Six songs this month, one in October, and one too long ago.
        for n in 0..6 {
            keep(n, today - n as i64, 1 + n as u64)
        }
        keep(6, today - 80, 2);
        keep(7, today - 200, 30);
        let found = load_history(&dir, today);
        assert_eq!(found.len(), 7);
        assert!(Quiz::new(Kind::History, found, 1, 0, false, 0).is_none());
        // One more is enough.
        keep(8, today, 1);
        let found = load_history(&dir, today);
        assert_eq!(found.len(), 8);
        // The ones heard most first.
        assert_eq!(found[0].uri, "spotify:track:h5");
        assert_eq!(found[0].artist_names, "Ada");
        assert_eq!(found[0].art.sources[0].url, "https://i.scdn.co/image/5");
        assert!(found.iter().all(|t| t.playable && t.uri != "spotify:track:h7"));
        assert!(Quiz::new(Kind::History, found, 1, 0, false, 0).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Lyrics whose lines are sung at the times beside them.
    pub(crate) fn sung(lines: &[(u64, &str)]) -> lyrics::Lyrics {
        let lines = lines.iter().map(|&(start_ms, w)| lyrics::LyricLine { start_ms, words: w.into(), ..Default::default() }).collect();
        lyrics::Lyrics { sync_type: "LINE_SYNCED".into(), lines, ..Default::default() }
    }
    pub(crate) const SUNG: [(u64, &str); 7] = [
        (1_000, "Here we go again tonight"),
        (12_000, "Driving down the empty road"),
        (16_000, "Under neon lights we wander"),
        (20_000, "Never, never say goodbye"),
        (24_000, "Driving down the empty road"),
        (40_000, "Calling every name I know"),
        (60_000, "Calling every star I know"),
    ];

    #[test]
    fn words_that_can_be_left_out() {
        assert_eq!(words("Hold on, (tonight) we're here"), [(0, "Hold"), (10, "tonight"), (25, "here")]);
        // Where they begin is in bytes, as the line is cut there.
        assert_eq!(words("ve gönlüm \"yanıyor\""), [(3, "gönlüm"), (13, "yanıyor")]);
        assert!(words("oh oh 1999 la-la-la").is_empty());
        assert_eq!(plain_line("Never, NEVER  say goodbye!"), "never never say goodbye");
    }

    #[test]
    fn a_line_to_finish() {
        let l = sung(&SUNG);
        let known: HashSet<String> = SUNG.iter().map(|(_, w)| plain_line(w)).collect();
        let mut asked = HashSet::new();
        let mut rng = Rng::new(11);
        for _ in 0..400 {
            let b = blank(&l, &mut rng).unwrap();
            assert_eq!(b.line.matches(BLANK).count(), 1, "{b:?}");
            let whole = plain_line(&b.line.replacen(BLANK, &b.word, 1));
            let (at, line) = *SUNG.iter().find(|(_, w)| plain_line(w) == whole).unwrap_or_else(|| panic!("{b:?}"));
            assert_eq!(b.at, at);
            // Not the line before 4 s, nor the one whose words were all sung just before it.
            assert!(at != 1_000 && at != 24_000, "{b:?}");
            match at {
                // A word said twice in the line is not asked.
                20_000 => assert_eq!(b.word, "goodbye"),
                // Those of the line before are heard in the lead-up to it.
                60_000 => assert_eq!(b.word, "star"),
                _ => {}
            }
            assert_eq!(b.word, b.word.to_lowercase());
            let mut four = b.others.clone();
            four.push(b.word.clone());
            four.sort();
            four.dedup();
            assert_eq!(four.len(), 4, "{b:?}");
            let in_line: Vec<String> = words(line).into_iter().map(|(_, w)| w.to_lowercase()).collect();
            for o in &b.others {
                assert!(!in_line.contains(o), "{o} is in the line: {b:?}");
                // A word that makes another line would be right as well.
                assert!(!known.contains(&plain_line(&b.line.replacen(BLANK, o, 1))), "{o} makes a line: {b:?}");
            }
            asked.insert(at);
        }
        assert_eq!(asked, HashSet::from([12_000, 16_000, 20_000, 40_000, 60_000]));
        // Lyrics that say not when they are sung, or that read from the right, have none.
        let mut l = sung(&SUNG);
        l.sync_type = "UNSYNCED".into();
        assert!(!blankable(&l));
        let mut l = sung(&SUNG);
        l.is_rtl = true;
        assert!(!blankable(&l));
        assert!(!blankable(&sung(&SUNG.map(|(_, w)| (0, w)))));
        assert!(!blankable(&sung(&[(30_000, "Driving down the empty road"), (5_000, "Under neon lights we wander"), (9_000, "Calling every name I know")])));
        // Nor where there are no other words to choose from.
        assert!(!blankable(&sung(&[(5_000, "Driving down the empty road")])));
        assert!(blankable(&sung(&SUNG)));
    }

    #[test]
    fn years_to_choose_from() {
        let others = [1985, 1986, 1990, 2003, 1950, 2026];
        let mut rng = Rng::new(5);
        for n in 0..300 {
            let year = [1987, 2025, 1903][n % 3];
            let (ys, right) = year_choices(year, &others, 2026, &mut rng).unwrap();
            assert_eq!(ys[right], year);
            assert!(ys.windows(2).all(|w| w[1] >= w[0] + 2), "in order and apart: {ys:?}");
            assert!(ys.iter().all(|y| (1900..=2026).contains(y)), "{ys:?}");
            assert!(!ys.contains(&1950), "too far away: {ys:?}");
        }
        // A year that is later than it is now, as a clock that is wrong says, is no bound.
        assert!(year_choices(2030, &[], 2026, &mut rng).is_some_and(|(ys, _)| ys.iter().all(|&y| y <= 2030)));
        assert!(year_choices(2025, &[], 0, &mut rng).is_some());
    }

    #[test]
    fn artists_to_choose_from() {
        let by = |n: usize, names: &str| Track { uri: format!("spotify:track:a{n}"), title: format!("Song {n}"), artist_names: names.into(), playable: true, ..Default::default() };
        let mut pool: Vec<Track> = (0..10).map(|n| by(n, &format!("Artist {}", n % 5))).collect();
        // Artist 1 sings on the last one too.
        pool.push(by(10, "Artist 0, Artist 1"));
        let mut rng = Rng::new(9);
        let mut at = [0; 4];
        for n in 0..300 {
            let song = n % pool.len();
            let (names, right) = artist_choices(&pool, song, &mut rng).unwrap();
            assert_eq!(names[right], first_artist(&pool[song]));
            let mut unique = names.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), 4, "{names:?}");
            if song == 10 {
                assert!(!names.contains(&"Artist 1".to_owned()), "{names:?}");
            }
            at[right] += 1;
        }
        assert!(at.iter().all(|&n| n > 30), "{at:?}");
        // Three artists are too few to choose from, and a game needs four.
        let three = songs(12);
        assert!(artist_choices(&three, 0, &mut rng).is_none());
        assert!(Quiz::new(Kind::List, Deck { mode: Mode::Artist, songs: three, ..Default::default() }, 1, 0, false, 0).is_none());
        let (q, _) = Quiz::new(Kind::List, Deck { mode: Mode::Artist, songs: pool, ..Default::default() }, 1, 0, false, 0).unwrap();
        assert!(q.round.as_ref().unwrap().question.names.iter().all(|(n, under)| n.starts_with("Artist") && under.is_empty()));
    }

    #[test]
    fn years_of_tracks() {
        let of = |date: serde_json::Value| year_of(&serde_json::json!({ "data": { "trackUnion": { "albumOfTrack": { "date": date } } } }));
        assert_eq!(of(serde_json::json!({ "isoString": "1987-11-12T00:00:00Z", "precision": "DAY", "year": 1987 })), Some(1987));
        assert_eq!(of(serde_json::json!({ "isoString": "2001-01-01T00:00:00Z", "precision": "YEAR" })), Some(2001));
        assert_eq!(of(serde_json::json!({ "year": 0 })), None);
        assert_eq!(of(serde_json::json!({})), None);
        assert_eq!(year_of(&serde_json::json!({ "data": {} })), None);
    }

    #[test]
    fn a_game_of_years_names_the_song_and_asks_its_year() {
        let pool = songs(10);
        let mut facts = Facts { this_year: 2026, ..Default::default() };
        for (n, t) in pool.iter().enumerate().filter(|(n, _)| *n != 3) {
            facts.years.insert(t.uri.clone(), 1980 + n as u16 * 3);
        }
        let years = facts.years.clone();
        let (mut q, _) = Quiz::new(Kind::History, Deck { mode: Mode::Year, songs: pool, facts }, 4, 0, false, 0).unwrap();
        assert_eq!(q.rounds, 9, "the song without a year is left out");
        let (mut now, mut id) = (0, 0);
        while q.stage == Stage::Question {
            let r = q.round.as_ref().unwrap();
            let t = q.song(r.song).clone();
            let shown: Vec<u16> = r.question.names.iter().map(|(y, _)| y.parse().unwrap()).collect();
            assert_eq!(shown[r.question.right], years[&t.uri]);
            assert!(shown.windows(2).all(|w| w[0] < w[1]));
            let clue = r.question.clue.as_ref().unwrap();
            assert_eq!((clue.title.as_str(), clue.line.as_str(), clue.sung), (t.title.as_str(), "", None));
            assert_eq!(r.question.for_ms, SNIPPET_MS);
            id += 1;
            q.started(id);
            now += 500;
            q.tick(now, Some(&status(id, Phase::Playing, 0)));
            let right = right_choice(&q);
            // Nothing else plays with the answer.
            assert!(q.answer(now + 1_000, right).is_empty());
            now += 2_000;
            q.next(now);
        }
        assert_eq!((q.stage, q.correct), (Stage::End, 9));
    }

    #[test]
    fn a_game_of_lyrics_plays_up_to_the_line_and_then_the_line() {
        let pool = songs(6);
        let mut facts = Facts::default();
        for t in &pool[..5] {
            facts.lyrics.insert(t.uri.clone(), Arc::new(sung(&SUNG)));
        }
        let deck = |facts: &Facts| Deck { mode: Mode::Lyrics, songs: pool.clone(), facts: facts.clone() };
        let mut four = facts.clone();
        four.lyrics.remove(&pool[0].uri);
        assert!(Quiz::new(Kind::List, deck(&four), 1, 0, false, 0).is_none(), "too few with lyrics");
        let (mut q, out) = Quiz::new(Kind::List, deck(&facts), 1, 0, false, 0).unwrap();
        assert_eq!(q.rounds, 5, "the song without lyrics is left out");
        let r = q.round.as_ref().unwrap();
        let song = r.song;
        let clue = r.question.clue.clone().unwrap();
        let at = clue.sung.unwrap();
        assert!(clue.line.contains(BLANK) && clue.title == q.song(song).title, "{clue:?}");
        // Its song plays up to the line, and not a word of it.
        let from = at.saturating_sub(SNIPPET_MS);
        assert_eq!(out[0], Action::Play { song, start: Start::Ms(from), for_ms: at - LINE_GAP_MS - from });
        assert!(r.question.names.iter().all(|(w, under)| !w.contains(' ') && under.is_empty()));
        q.started(1);
        q.tick(500, Some(&status(1, Phase::Playing, 0)));
        let right = right_choice(&q);
        // With the answer, the line is sung.
        let out = q.answer(2_000, right);
        assert_eq!(out, [Action::Stop, Action::Play { song, start: Start::Ms(at), for_ms: REVEAL_MS + 1_000 }]);
        assert!(q.round.as_ref().unwrap().right());
        q.next(3_000);
        let (all, _) = play_out(&mut q, 3_000, 1, |_| Some(true));
        assert!(all.iter().any(|a| matches!(a, Action::SaveBest { kind: Kind::List, mode: Mode::Lyrics, .. })), "{all:?}");
        assert_eq!(q.correct, 5);
    }

    /// The made up songs of the pictures.
    fn shown_songs() -> Vec<Track> {
        const SONGS: [(&str, &str); 12] = [
            ("Paper Roads", "Ada Vale"),
            ("Northern Glow", "The Cyans"),
            ("Ocean Hours", "Bo Harlan"),
            ("Late Bloom", "Dee Morrow"),
            ("Slow Lights", "Ada Vale"),
            ("Glass Harbor", "Eli Stone & The Tide"),
            ("Velvet Static", "The Cyans"),
            ("Golden Hour Drive", "Bo Harlan"),
            ("Neon Rivers", "Mira Kaya"),
            ("Quiet Engines", "Dee Morrow"),
            ("Summer Static (Night Version)", "Mira Kaya"),
            ("Lantern Hearts", "Eli Stone & The Tide"),
        ];
        SONGS
            .iter()
            .enumerate()
            .map(|(n, (title, by))| Track { uri: format!("spotify:track:q{n}"), title: (*title).into(), artist_names: (*by).into(), duration_ms: 210_000, playable: true, ..Default::default() })
            .collect()
    }

    /// The first screen, a round, an answer, the end and the songs that did not play, as PNGs in
    /// `QUIZ_SHOTS`.
    #[test]
    #[ignore = "needs a GPU and QUIZ_SHOTS"]
    fn quiz_shots() {
        use rust_glass::{headless::Headless, input::Event as E};
        enum Screen {
            /// The first screen, with how far the list's songs are, the chosen kind and question.
            Start(Ready, Kind, Mode),
            Game(Quiz, u64),
        }
        // Made in every frame, as the page makes them, so they are in the language of the shot.
        fn sources(list: Ready, chosen: Kind, mode: Mode) -> Vec<Source> {
            // What is not chosen is not looked up.
            let asks = |kind: Kind| if mode.looks_up() && kind != chosen { Mode::Song } else { mode };
            vec![
                Source { kind: Kind::History, icon: Icon::Chart, title: tr("Your top songs of the last 3 months").into(), ready: Ready::Songs(46), asks: asks(Kind::History), best: 6_420 },
                Source { kind: Kind::List, icon: Icon::Music, title: "Late Night Drive".into(), ready: list, asks: asks(Kind::List), best: 0 },
            ]
        }
        struct Shot {
            screen: Screen,
            glow: Option<ImageId>,
            spotify: bool,
        }
        impl App for Shot {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                if self.spotify {
                    let id = Id::new("quiz-shot-back");
                    let layer = ctx.layer(id, Order::Background);
                    let screen = ctx.screen;
                    Ui::new(ctx, layer, id, screen).painter().fill(screen, 0., css::PANEL);
                } else {
                    let g = *self.glow.get_or_insert_with(|| glow(ctx));
                    background(ctx, g, 0x8056fa);
                }
                let area = ctx.screen.shrink(28.);
                let id = Id::new("quiz-shot");
                let layer = ctx.layer(id, Order::Content);
                let mut ui = Ui::new(ctx, layer, id, area);
                ui.spacing = 0.;
                page_title(&mut ui, tr("Song quiz"));
                ui.space(14.);
                let mut covers = Vec::new();
                match &self.screen {
                    Screen::Start(list, kind, mode) => {
                        start_screen(&mut ui, &sources(*list, *kind, *mode), *kind, *mode, None);
                    }
                    Screen::Game(game, now) => {
                        game_screen(&mut ui, game, *now, &mut covers);
                    }
                }
                for (a, _) in covers {
                    ui.painter().gradient(a, cover_radius(a.width()), Color::hex(0x7a5cff), Color::hex(0x24194d), vec2(0.3, 1.));
                    ui.painter().icon(a.center(), a.width() * 0.36, Icon::Music, Color::white(0.7))
                }
            }
        }
        let new = |seed: u64| Quiz::new(Kind::History, shown_songs(), seed, 0, true, 6_420).unwrap().0;
        let hear = |q: &mut Quiz, id: u64, at: u64| {
            q.started(id);
            q.tick(at, Some(&status(id, Phase::Playing, 0)));
        };
        // A round in its sixth second.
        let mut asking = new(5);
        hear(&mut asking, 1, 1_000);
        asking.answer(3_000, right_choice(&asking));
        asking.next(4_000);
        hear(&mut asking, 2, 4_500);
        let mut narrow = new(5);
        hear(&mut narrow, 1, 100);
        // Getting the first song.
        let loading = new(6);
        // A wrong answer, and a right one.
        let mut wrong = new(7);
        hear(&mut wrong, 1, 1_000);
        wrong.answer(4_100, (right_choice(&wrong) + 1) % 4);
        let mut right = new(8);
        hear(&mut right, 1, 1_000);
        right.answer(3_400, right_choice(&right));
        // The end of a game.
        let mut end = new(9);
        play_out(&mut end, 0, 0, |n| match n {
            3 => Some(false),
            6 => None,
            _ => Some(true),
        });
        let mut gave_up = new(10);
        for id in 1..=3 {
            gave_up.started(id);
            gave_up.tick(id * 100, Some(&status(id, Phase::Failed("gone".into()), 0)));
        }
        // The other questions.
        let asked = |mode: Mode, seed: u64| {
            let songs = shown_songs();
            let mut facts = Facts { this_year: 2026, ..Default::default() };
            for (n, t) in songs.iter().enumerate() {
                facts.years.insert(t.uri.clone(), 1984 + n as u16 * 3);
                facts.lyrics.insert(t.uri.clone(), Arc::new(sung(&SUNG)));
            }
            let mut q = Quiz::new(Kind::History, Deck { mode, songs, facts }, seed, 0, true, 0).unwrap().0;
            hear(&mut q, 1, 1_000);
            q
        };
        let mut lyric_right = asked(Mode::Lyrics, 3);
        lyric_right.answer(2_800, right_choice(&lyric_right));
        let mut year_wrong = asked(Mode::Year, 4);
        year_wrong.answer(5_200, (right_choice(&year_wrong) + 1) % 4);
        let shots: Vec<(&str, Screen, u32, u32)> = vec![
            ("start", Screen::Start(Ready::Songs(5), Kind::History, Mode::Song), 1100, 800),
            ("start-list", Screen::Start(Ready::Songs(5), Kind::List, Mode::Song), 1100, 800),
            ("start-loading", Screen::Start(Ready::Loading, Kind::List, Mode::Song), 560, 1080),
            ("start-lyrics", Screen::Start(Ready::Songs(9), Kind::List, Mode::Lyrics), 1100, 800),
            ("start-finding", Screen::Start(Ready::Finding, Kind::List, Mode::Year), 560, 1080),
            ("start-artists", Screen::Start(Ready::Artists(3), Kind::List, Mode::Artist), 1100, 800),
            ("artist-question", Screen::Game(asked(Mode::Artist, 5), 1_000 + 4_200), 1100, 680),
            ("year-question", Screen::Game(asked(Mode::Year, 6), 1_000 + 6_000), 1100, 760),
            ("year-reveal-wrong", Screen::Game(year_wrong, 5_200 + 1_500), 1100, 760),
            ("lyrics-question", Screen::Game(asked(Mode::Lyrics, 7), 1_000 + 3_500), 1100, 800),
            ("lyrics-question-narrow", Screen::Game(asked(Mode::Lyrics, 8), 1_000 + 3_500), 560, 1000),
            ("lyrics-reveal-right", Screen::Game(lyric_right, 2_800 + 1_500), 1100, 800),
            ("loading", Screen::Game(loading, 500), 1100, 680),
            ("question", Screen::Game(asking, 4_500 + 6_400), 1100, 680),
            ("question-narrow", Screen::Game(narrow, 100 + 12_300), 560, 900),
            ("reveal-wrong", Screen::Game(wrong, 4_100 + 1_500), 1100, 680),
            ("reveal-right", Screen::Game(right, 3_400 + 2_500), 1100, 680),
            ("end", Screen::Game(end, 0), 1100, 1240),
            ("gave-up", Screen::Game(gave_up, 400), 1100, 560),
        ];
        let out = PathBuf::from(std::env::var_os("QUIZ_SHOTS").expect("QUIZ_SHOTS"));
        fs::create_dir_all(&out).unwrap();
        let turkish = ["start", "question", "reveal-wrong", "end", "gave-up", "start-lyrics", "start-finding", "start-artists", "lyrics-question", "year-reveal-wrong"];
        let spotify = ["start", "question", "reveal-right", "end"];
        // Every picture in English, some of them in Turkish and in the look of Spotify too.
        for (name, screen, w, h) in shots {
            let looks: Vec<(i18n::Language, bool, String)> = [(i18n::Language::English, false, format!("quiz-{name}"))]
                .into_iter()
                .chain(turkish.contains(&name).then(|| (i18n::Language::Turkish, false, format!("quiz-{name}-tr"))))
                .chain(spotify.contains(&name).then(|| (i18n::Language::English, true, format!("quiz-{name}-spotify"))))
                .collect();
            let mut app = Shot { screen, glow: None, spotify: false };
            for (language, look, file) in looks {
                i18n::set(language);
                css::set_skin(if look { Skin::Spotify } else { Skin::Glass });
                let mut host = Headless::new(w, h, 1.).unwrap();
                host.ctx.theme.dark = true;
                host.ctx.theme.accent = ACCENT;
                host.ctx.theme.body_size = 15.;
                crate::add_fonts(&mut host.ctx);
                Look::of(if look { Skin::Spotify } else { Skin::Glass }, &Default::default()).apply(&mut host.ctx);
                css::apply_to_context(&mut host.ctx, ACCENT);
                app.spotify = look;
                app.glow = None;
                host.step(&mut app, 0.02, &[E::Focus(true)]);
                host.settle(&mut app, 0.6);
                image::RgbaImage::from_raw(w, h, host.pixels()).unwrap().save(out.join(format!("{file}.png"))).unwrap();
            }
        }
        css::set_skin(Skin::Glass);
        i18n::set(i18n::Language::English);
    }
}
