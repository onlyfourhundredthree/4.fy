//! The song quiz with everyone in a Jam. The host picks the songs, asks the rounds and keeps the
//! scores. Every player hears each song on their own computer, as the Jam plays songs: one of
//! Spotify with their own account, one of YouTube Music from YouTube. It starts at the moment the
//! host names, and the time to answer runs from when it sounds there, or from that moment where
//! it cannot play. Nothing tells the answer before the host does: the song of a round goes without
//! its name, and the right one of the four comes with the answer.
//!
//! [`Host`] and [`Guest`] are the game of each side. Like [`quiz::Quiz`] they hear the time, the
//! short play here, the answers and the messages, and say what has to happen; all times are in ms
//! of the clock of this computer, and a guest hears the host's times by it. The page and what
//! speaks to the Jam and to the player come after them.
use super::*;
use jam::{Choice, Cue, QuizMsg, Score};
use quiz::{snippet, Clock, Clue, Deck, Facts, Kind, Mode, Phase, Pick, Question, Rng, Start, Status, Verdict, ANSWER_MS, RIGHT, ROUNDS};
#[cfg(test)]
use quiz::SNIPPET_MS;

/// How long before a round sounds it goes out, so that everyone has it in time. The first one
/// waits longer, while the others open the page and fetch its song.
pub const LEAD_MS: u64 = 1_500;
pub const FIRST_LEAD_MS: u64 = 3_000;
/// How long after its time to answer the host waits for answers that do not come: a song sounds
/// sooner on one computer than on another.
pub const GRACE_MS: u64 = 3_000;
/// How long the answer and the scores stay before the next round.
pub const REVEAL_MS: u64 = 5_000;
/// A song that has not begun to sound that long after its round began could not play here. The
/// time to answer runs from the round then, so there is still some left to answer by the names.
const LOAD_MS: u64 = 6_000;
/// The host in the scores.
pub const HOST: u64 = 0;
/// From this width the players are beside the game.
const WIDE: f32 = 760.;
const SIDE: f32 = 270.;
const GAP: f32 = 16.;
/// Height of a player in the list.
const LINE: f32 = 46.;

/// What a side of the game wants done.
#[derive(Clone, Debug)]
pub enum Do {
    /// Fetch this song, so that its play can begin at once later.
    Prepare(Track),
    Play { track: Track, start: Start, for_ms: u64 },
    Stop,
    /// Pause what played before the game.
    PauseMain,
    /// Let it go on again.
    ResumeMain,
    /// The host to guest `Some(no)` or to all who play, a guest to the host.
    Send(Option<u64>, QuizMsg),
}

fn cue(start: Start) -> Cue {
    match start {
        Start::Ms(ms) => Cue::Ms(ms),
        Start::Fraction(f) => Cue::Fraction(f),
    }
}
fn start(cue: Cue) -> Start {
    match cue {
        Cue::Ms(ms) => Start::Ms(ms),
        Cue::Fraction(f) => Start::Fraction(f),
    }
}
/// A song as it goes before its answer: what plays it, and not its name.
fn bare(t: &Track) -> Track {
    Track { uri: t.uri.clone(), duration_ms: t.duration_ms, playable: true, ..Default::default() }
}

/// One player's part of a round: the song starts at `at`, and the time to answer runs from when
/// it sounds here, or from `at` where it cannot play.
#[derive(Clone, Debug)]
pub struct Turn {
    song: Track,
    start: Start,
    for_ms: u64,
    pub at: u64,
    /// When the song was asked to play.
    asked: Option<u64>,
    snippet: Option<u64>,
    pub heard: Option<u64>,
    pub sounding: bool,
    /// The song did not play here.
    pub failed: bool,
    /// Which of the four was picked. None is no answer in time.
    pub picked: Option<usize>,
    /// The answer is in, or the time ran out.
    pub answered: bool,
    /// How long the answer took.
    pub took: u64,
}

impl Turn {
    fn new(song: Track, start: Start, for_ms: u64, at: u64) -> Self {
        Self { song, start, for_ms, at, asked: None, snippet: None, heard: None, sounding: false, failed: false, picked: None, answered: false, took: 0 }
    }
    /// When the time to answer began.
    pub fn from(&self) -> Option<u64> {
        if self.failed {
            Some(self.at)
        } else {
            self.heard
        }
    }
    /// Whether one of the four can be picked now.
    pub fn open(&self, now: u64) -> bool {
        !self.answered && self.from().is_some_and(|f| now < f + ANSWER_MS)
    }
    fn started(&mut self, id: u64) {
        self.snippet = Some(id)
    }
    /// The clock and the play went on. Returns whether the song was asked to play, and whether
    /// the time to answer ran out, both just now.
    fn tick(&mut self, now: u64, status: Option<&Status>, out: &mut Vec<Do>) -> (bool, bool) {
        let Some(asked) = self.asked else {
            if now < self.at {
                return (false, false);
            }
            self.asked = Some(now);
            out.push(Do::Play { track: self.song.clone(), start: self.start, for_ms: self.for_ms });
            return (true, false);
        };
        // What the player says of an older play is no news of this one.
        let status = status.filter(|s| self.snippet == Some(s.id));
        if !self.failed {
            match status.map(|s| (&s.phase, s.heard_ms)) {
                Some((Phase::Failed(_), _)) => self.fail(out),
                Some((Phase::Ended, 0)) if self.heard.is_none() => self.fail(out),
                Some((phase @ (Phase::Playing | Phase::Ended), heard)) => {
                    if self.heard.is_none() {
                        self.heard = Some(now.saturating_sub(heard).max(asked))
                    }
                    self.sounding = *phase == Phase::Playing
                }
                _ => {
                    self.sounding = false;
                    if self.heard.is_none() && now.saturating_sub(self.at) >= LOAD_MS {
                        self.fail(out)
                    }
                }
            }
        }
        if !self.answered && self.from().is_some_and(|f| now >= f + ANSWER_MS) {
            self.answered = true;
            self.took = ANSWER_MS;
            return (false, true);
        }
        (false, false)
    }
    fn fail(&mut self, out: &mut Vec<Do>) {
        self.failed = true;
        self.sounding = false;
        out.push(Do::Stop)
    }
    /// Picks choice `n`. Whether that counts.
    fn answer(&mut self, now: u64, n: usize) -> bool {
        if n >= 4 || !self.open(now) {
            return false;
        }
        self.took = now.saturating_sub(self.from().unwrap_or(now)).min(ANSWER_MS);
        self.picked = Some(n);
        self.answered = true;
        true
    }
    /// The round is over, answered or not.
    fn close(&mut self) {
        if !self.answered {
            self.answered = true;
            self.took = ANSWER_MS
        }
    }
}

/// A round that is over, as this player had it.
#[derive(Clone, Debug)]
pub struct Done {
    pub song: Track,
    pub right: bool,
    pub points: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The game is on, before the first round. Only a guest has it.
    Waiting,
    Question,
    Reveal,
    End,
    Stopped(Why),
}

/// Why a game stopped before its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The host stopped it, or left it.
    Host,
    /// The Jam is over.
    Jam,
}

/// Someone who plays, as the host keeps them.
#[derive(Clone, Debug)]
pub struct Player {
    pub id: u64,
    pub name: String,
    pub total: u32,
    /// Of this round. They count once the answer is out.
    pub points: u32,
    pub answered: bool,
    pub out: bool,
}

pub struct HostRound {
    pub n: usize,
    pub song: usize,
    /// What it asks of the song, and the four answers.
    pub question: Question,
    /// The host's own part.
    pub turn: Turn,
}

/// The game of the host, who plays it too.
pub struct Host {
    pub game: u64,
    pub source: String,
    pub mode: Mode,
    /// The songs its rounds can ask of, and what is known of them for that.
    pool: Vec<Track>,
    facts: Facts,
    rng: Rng,
    used: Vec<bool>,
    pub rounds: usize,
    /// The host first.
    pub players: Vec<Player>,
    pub round: Option<HostRound>,
    pub done: Vec<Done>,
    pub stage: Stage,
    stage_at: u64,
    /// The song of the next round, which the players fetch while this one plays.
    next: Option<usize>,
    resume: bool,
}

impl Host {
    /// A game of `game` with the songs of `deck` that others can play too and its rounds can ask
    /// of, and the guests that can play, which begins at once. Nothing for fewer than
    /// [`Mode::least`] songs, or no guests.
    #[allow(clippy::too_many_arguments)]
    pub fn new(game: u64, source: String, deck: impl Into<Deck>, seed: u64, now: u64, main_playing: bool, name: &str, guests: &[(u64, String)]) -> Option<(Self, Vec<Do>)> {
        let mut deck = deck.into();
        deck.songs.retain(|t| jam::shareable(&t.uri));
        let deck = deck.askable();
        if !deck.enough() || guests.is_empty() {
            return None;
        }
        let Deck { mode, songs: pool, facts } = deck;
        let player = |id: u64, name: &str| Player { id, name: name.into(), total: 0, points: 0, answered: false, out: false };
        let players = std::iter::once(player(HOST, name)).chain(guests.iter().map(|(id, n)| player(*id, n))).collect();
        let mut host = Self {
            game,
            source,
            mode,
            rounds: ROUNDS.min(pool.len()),
            used: vec![false; pool.len()],
            pool,
            facts,
            rng: Rng::new(seed),
            players,
            round: None,
            done: Vec::new(),
            stage: Stage::Question,
            stage_at: now,
            next: None,
            resume: main_playing,
        };
        // Through the Jam, the music pauses for everyone who follows.
        let mut out = Vec::new();
        if main_playing {
            out.push(Do::PauseMain)
        }
        let scores = host.scores(false);
        for p in &host.players[1..] {
            let start = QuizMsg::QuizStart { game, rounds: host.rounds as u32, source: host.source.clone(), you: p.id, scores: scores.clone(), mode };
            out.push(Do::Send(Some(p.id), start))
        }
        host.begin(now, FIRST_LEAD_MS, &mut out);
        Some((host, out))
    }
    pub fn song(&self, i: usize) -> &Track {
        &self.pool[i]
    }
    /// The number of the round on screen, from 1.
    pub fn number(&self) -> usize {
        self.round.as_ref().map_or(self.done.len(), |r| r.n).clamp(1, self.rounds)
    }
    pub fn last(&self) -> bool {
        self.round.as_ref().is_some_and(|r| r.n >= self.rounds)
    }
    pub fn since(&self, now: u64) -> u64 {
        now.saturating_sub(self.stage_at)
    }
    /// How soon the page has to be drawn again.
    pub fn wait(&self) -> Option<u64> {
        match self.stage {
            Stage::Question => Some(33),
            Stage::Waiting | Stage::Reveal => Some(50),
            Stage::End | Stage::Stopped(_) => None,
        }
    }
    /// The players and how they stand. The points of a round only once its answer is out.
    pub fn scores(&self, points: bool) -> Vec<Score> {
        let points = points && self.stage != Stage::Question;
        self.players
            .iter()
            .map(|p| Score { id: p.id, name: p.name.clone(), total: p.total, points: if points { p.points } else { 0 }, answered: p.answered, out: p.out })
            .collect()
    }
    /// The id of the play the page asked for with the last [`Do::Play`].
    pub fn started(&mut self, id: u64) {
        if let Some(r) = self.round.as_mut() {
            r.turn.started(id)
        }
    }
    pub fn tick(&mut self, now: u64, status: Option<&Status>) -> Vec<Do> {
        let mut out = Vec::new();
        match self.stage {
            Stage::Question => {
                let Some(r) = self.round.as_mut() else { return out };
                let at = r.turn.at;
                let (played, ran_out) = r.turn.tick(now, status, &mut out);
                if played {
                    self.prepare_next(&mut out)
                }
                if ran_out {
                    self.players[0].answered = true;
                    out.push(self.answered())
                }
                if self.all_in() || now >= at + ANSWER_MS + GRACE_MS {
                    self.reveal(now, &mut out)
                }
            }
            Stage::Reveal if now >= self.stage_at + REVEAL_MS => self.advance(now, &mut out),
            _ => {}
        }
        out
    }
    /// The host picked choice `n` of the four.
    pub fn answer(&mut self, now: u64, n: usize) -> Vec<Do> {
        let mut out = Vec::new();
        let Some(r) = self.round.as_mut().filter(|_| self.stage == Stage::Question) else { return out };
        if !r.turn.answer(now, n) {
            return out;
        }
        let right = n == r.question.right;
        let took = r.turn.took;
        let me = &mut self.players[0];
        (me.answered, me.points) = (true, if right { quiz::points(took) } else { 0 });
        out.push(self.answered());
        if self.all_in() {
            self.reveal(now, &mut out)
        }
        out
    }
    /// What guest `from` says.
    pub fn hear(&mut self, now: u64, from: u64, msg: QuizMsg) -> Vec<Do> {
        match msg {
            QuizMsg::QuizGuess { game, n, choice, ms } if game == self.game => self.guess(now, from, n, choice, ms),
            QuizMsg::QuizLeave { game } if game == self.game => self.gone(now, from),
            _ => Vec::new(),
        }
    }
    /// Who is in the Jam now: those who are not have left the game.
    pub fn members(&mut self, now: u64, nos: &[u64]) -> Vec<Do> {
        let gone: Vec<u64> = self.players.iter().filter(|p| p.id != HOST && !p.out && !nos.contains(&p.id)).map(|p| p.id).collect();
        gone.into_iter().flat_map(|id| self.gone(now, id)).collect()
    }
    /// On to the next round from an answer, before it goes on by itself.
    pub fn next(&mut self, now: u64) -> Vec<Do> {
        let mut out = Vec::new();
        if self.stage == Stage::Reveal {
            self.advance(now, &mut out)
        }
        out
    }
    /// The host stops the game or leaves it, which ends it for everyone.
    pub fn stop(&mut self) -> Vec<Do> {
        let mut out = vec![Do::Stop];
        if matches!(self.stage, Stage::Question | Stage::Reveal) {
            out.push(Do::Send(None, QuizMsg::QuizStop { game: self.game }));
            self.stage = Stage::Stopped(Why::Host);
            self.round = None;
        }
        self.hand_back(&mut out);
        out
    }

    /// A guess of a guest who plays, in time for the round on screen and the first one of theirs.
    /// The points are by the same rule as here, `ms` no longer than the time there is.
    fn guess(&mut self, now: u64, from: u64, n: u32, choice: Option<u8>, ms: u64) -> Vec<Do> {
        let mut out = Vec::new();
        let Some(r) = self.round.as_ref().filter(|r| self.stage == Stage::Question && r.n == n as usize) else { return out };
        let right = choice.map(usize::from) == Some(r.question.right);
        let Some(p) = self.players.iter_mut().find(|p| p.id == from && p.id != HOST && !p.out && !p.answered) else { return out };
        (p.answered, p.points) = (true, if right { quiz::points(ms.min(ANSWER_MS)) } else { 0 });
        out.push(self.answered());
        if self.all_in() {
            self.reveal(now, &mut out)
        }
        out
    }
    /// Guest `id` plays no more: they left the page or the Jam.
    fn gone(&mut self, now: u64, id: u64) -> Vec<Do> {
        let mut out = Vec::new();
        let Some(p) = self.players.iter_mut().find(|p| p.id == id && p.id != HOST && !p.out) else { return out };
        p.out = true;
        if self.stage == Stage::Question {
            out.push(self.answered());
            if self.all_in() {
                self.reveal(now, &mut out)
            }
        }
        out
    }
    fn answered(&self) -> Do {
        Do::Send(None, QuizMsg::QuizAnswered { game: self.game, n: self.number() as u32, scores: self.scores(false) })
    }
    /// Everyone who plays has answered.
    fn all_in(&self) -> bool {
        self.players.iter().filter(|p| !p.out).all(|p| p.answered)
    }
    /// A song that is neither asked yet nor the next one.
    fn pick(&mut self) -> Option<usize> {
        let free: Vec<usize> = (0..self.pool.len()).filter(|&i| !self.used[i] && self.next != Some(i)).collect();
        (!free.is_empty()).then(|| free[self.rng.below(free.len())])
    }
    fn begin(&mut self, now: u64, lead: u64, out: &mut Vec<Do>) {
        // A song there is nothing to ask of gives way to another.
        let (song, question) = loop {
            let Some(song) = self.next.take().or_else(|| self.pick()) else { return self.finish(now, out) };
            self.used[song] = true;
            if let Some(q) = quiz::ask(self.mode, &self.pool, &self.facts, song, &mut self.rng) {
                break (song, q);
            }
        };
        let (start, for_ms) = (question.start, question.for_ms);
        let n = self.done.len() + 1;
        let at = now + lead;
        if n == 1 {
            // The first song is fetched while the others open the page.
            out.push(Do::Prepare(self.pool[song].clone()));
            out.push(Do::Send(None, QuizMsg::QuizPrepare { game: self.game, n: 1, song: bare(&self.pool[song]) }));
        }
        for p in &mut self.players {
            (p.points, p.answered) = (0, false)
        }
        let names = question.names.iter().map(|(title, artists)| Choice { title: title.clone(), artists: artists.clone() }).collect();
        let clue = question.clue.clone();
        out.push(Do::Send(None, QuizMsg::QuizRound { game: self.game, n: n as u32, song: bare(&self.pool[song]), start: cue(start), for_ms, choices: names, at, clue }));
        self.round = Some(HostRound { n, song, question, turn: Turn::new(self.pool[song].clone(), start, for_ms, at) });
        self.stage = Stage::Question;
        self.stage_at = now;
    }
    /// The song of the next round is fetched while this one plays, here and by every player.
    fn prepare_next(&mut self, out: &mut Vec<Do>) {
        let n = self.done.len() + 2;
        if n > self.rounds {
            return;
        }
        self.next = self.pick();
        if let Some(i) = self.next {
            out.push(Do::Prepare(self.pool[i].clone()));
            out.push(Do::Send(None, QuizMsg::QuizPrepare { game: self.game, n: n as u32, song: bare(&self.pool[i]) }))
        }
    }
    fn reveal(&mut self, now: u64, out: &mut Vec<Do>) {
        let Some(r) = self.round.as_mut() else { return };
        r.turn.close();
        let answer = r.question.right;
        let right = r.turn.picked == Some(answer);
        let (n, song, sung) = (r.n, r.song, r.question.clue.as_ref().and_then(|c| c.sung));
        for p in &mut self.players {
            p.total += p.points
        }
        self.done.push(Done { song: self.pool[song].clone(), right, points: self.players[0].points });
        // The song plays on while the answer is on screen, and a line of lyrics is sung with it.
        if let Some(at) = sung {
            out.push(Do::Stop);
            out.push(Do::Play { track: self.pool[song].clone(), start: Start::Ms(at), for_ms: REVEAL_MS })
        }
        self.stage = Stage::Reveal;
        self.stage_at = now;
        let scores = self.scores(true);
        out.push(Do::Send(None, QuizMsg::QuizReveal { game: self.game, n: n as u32, answer: answer as u8, scores, song: self.pool[song].clone() }))
    }
    fn advance(&mut self, now: u64, out: &mut Vec<Do>) {
        out.push(Do::Stop);
        if self.done.len() >= self.rounds {
            self.finish(now, out)
        } else {
            self.begin(now, LEAD_MS, out)
        }
    }
    fn finish(&mut self, now: u64, out: &mut Vec<Do>) {
        self.round = None;
        self.next = None;
        self.stage = Stage::End;
        self.stage_at = now;
        out.push(Do::Send(None, QuizMsg::QuizEnd { game: self.game, scores: self.scores(true) }));
        self.hand_back(out)
    }
    /// What played before goes on, once.
    fn hand_back(&mut self, out: &mut Vec<Do>) {
        if std::mem::take(&mut self.resume) {
            out.push(Do::ResumeMain)
        }
    }
}

pub struct GuestRound {
    pub n: usize,
    pub choices: Vec<Choice>,
    /// What it shows beside the clock.
    pub clue: Option<Clue>,
    pub turn: Turn,
    /// The right one of the four and the song, once the host says them.
    pub answer: Option<(usize, Track)>,
}

/// The game of a guest: the host asks, this one plays and answers.
pub struct Guest {
    pub game: u64,
    /// Who this one is in the scores.
    pub you: u64,
    pub host: String,
    pub source: String,
    pub mode: Mode,
    pub rounds: usize,
    pub stage: Stage,
    pub round: Option<GuestRound>,
    pub scores: Vec<Score>,
    pub done: Vec<Done>,
    stage_at: u64,
    resume: bool,
}

impl Guest {
    /// The game a [`QuizMsg::QuizStart`] of `host` begins.
    pub fn new(msg: &QuizMsg, host: &str, now: u64, main_playing: bool) -> Option<(Self, Vec<Do>)> {
        let QuizMsg::QuizStart { game, rounds, source, you, scores, mode } = msg else { return None };
        let guest = Self {
            game: *game,
            you: *you,
            host: host.into(),
            source: source.clone(),
            mode: *mode,
            rounds: *rounds as usize,
            stage: Stage::Waiting,
            round: None,
            scores: scores.clone(),
            done: Vec::new(),
            stage_at: now,
            resume: main_playing,
        };
        Some((guest, if main_playing { vec![Do::PauseMain] } else { Vec::new() }))
    }
    pub fn number(&self) -> usize {
        self.round.as_ref().map_or(1, |r| r.n).clamp(1, self.rounds.max(1))
    }
    pub fn last(&self) -> bool {
        self.round.as_ref().is_some_and(|r| r.n >= self.rounds)
    }
    pub fn since(&self, now: u64) -> u64 {
        now.saturating_sub(self.stage_at)
    }
    /// What this one has, by what the host says.
    pub fn me(&self) -> Option<&Score> {
        self.scores.iter().find(|s| s.id == self.you)
    }
    pub fn wait(&self) -> Option<u64> {
        match self.stage {
            Stage::Question => Some(33),
            Stage::Waiting | Stage::Reveal => Some(50),
            Stage::End | Stage::Stopped(_) => None,
        }
    }
    /// The game is still on.
    pub fn live(&self) -> bool {
        !matches!(self.stage, Stage::End | Stage::Stopped(_))
    }
    pub fn started(&mut self, id: u64) {
        if let Some(r) = self.round.as_mut() {
            r.turn.started(id)
        }
    }
    /// What the host says. Messages of another game, or that come too late, change nothing.
    pub fn hear(&mut self, now: u64, msg: QuizMsg) -> Vec<Do> {
        let mut out = Vec::new();
        let seen = self.round.as_ref().map_or(0, |r| r.n);
        let asking = |g: &Self, n: u32| g.stage == Stage::Question && seen == n as usize;
        match msg {
            _ if !self.live() => {}
            QuizMsg::QuizPrepare { game, song, .. } if game == self.game => out.push(Do::Prepare(song)),
            QuizMsg::QuizRound { game, n, song, start: from, for_ms, choices, at, clue } if game == self.game && n as usize > seen && choices.len() == 4 => {
                if self.round.is_some() {
                    out.push(Do::Stop)
                }
                for s in &mut self.scores {
                    (s.points, s.answered) = (0, false)
                }
                self.round = Some(GuestRound { n: n as usize, choices, clue, turn: Turn::new(song, start(from), for_ms, at), answer: None });
                self.stage = Stage::Question;
                self.stage_at = now;
            }
            QuizMsg::QuizAnswered { game, n, scores } if game == self.game && asking(self, n) => {
                self.scores = scores;
                // This one's answer may still be on its way there.
                if self.round.as_ref().is_some_and(|r| r.turn.answered) {
                    self.mark_answered()
                }
            }
            QuizMsg::QuizReveal { game, n, answer, scores, song } if game == self.game && asking(self, n) => {
                self.scores = scores;
                let points = self.me().map_or(0, |s| s.points);
                if let Some(r) = self.round.as_mut() {
                    r.turn.close();
                    let answer = usize::from(answer);
                    self.done.push(Done { song: song.clone(), right: r.turn.picked == Some(answer), points });
                    r.answer = Some((answer, song));
                    // A line of lyrics is sung with its answer, where the song plays here.
                    if let Some(at) = r.clue.as_ref().and_then(|c| c.sung).filter(|_| !r.turn.failed) {
                        out.push(Do::Stop);
                        out.push(Do::Play { track: r.turn.song.clone(), start: Start::Ms(at), for_ms: REVEAL_MS })
                    }
                }
                self.stage = Stage::Reveal;
                self.stage_at = now;
            }
            QuizMsg::QuizEnd { game, scores } if game == self.game => {
                self.scores = scores;
                self.round = None;
                self.stage = Stage::End;
                self.stage_at = now;
                out.push(Do::Stop);
                self.hand_back(&mut out)
            }
            QuizMsg::QuizStop { game } if game == self.game => out.extend(self.ended(Why::Host)),
            _ => {}
        }
        out
    }
    pub fn tick(&mut self, now: u64, status: Option<&Status>) -> Vec<Do> {
        let mut out = Vec::new();
        let Some(r) = self.round.as_mut().filter(|_| self.stage == Stage::Question) else { return out };
        let (_, ran_out) = r.turn.tick(now, status, &mut out);
        if ran_out {
            let n = r.n as u32;
            out.push(Do::Send(None, QuizMsg::QuizGuess { game: self.game, n, choice: None, ms: ANSWER_MS }));
            self.mark_answered()
        }
        out
    }
    /// This one picked choice `n` of the four.
    pub fn answer(&mut self, now: u64, n: usize) -> Vec<Do> {
        let mut out = Vec::new();
        let Some(r) = self.round.as_mut().filter(|_| self.stage == Stage::Question) else { return out };
        if r.turn.answer(now, n) {
            out.push(Do::Send(None, QuizMsg::QuizGuess { game: self.game, n: r.n as u32, choice: Some(n as u8), ms: r.turn.took }));
            self.mark_answered()
        }
        out
    }
    /// This one leaves the page, and plays no more of the game.
    pub fn leave(&mut self) -> Vec<Do> {
        let mut out = vec![Do::Stop];
        if self.live() {
            out.push(Do::Send(None, QuizMsg::QuizLeave { game: self.game }));
            self.stage = Stage::Stopped(Why::Host);
        }
        self.hand_back(&mut out);
        out
    }
    /// The game stops before its end, as the host or the Jam ended it. Once.
    pub fn ended(&mut self, why: Why) -> Vec<Do> {
        let mut out = Vec::new();
        if self.live() {
            out.push(Do::Stop);
            self.stage = Stage::Stopped(why);
            self.round = None;
        }
        self.hand_back(&mut out);
        out
    }
    fn mark_answered(&mut self) {
        let you = self.you;
        if let Some(s) = self.scores.iter_mut().find(|s| s.id == you) {
            s.answered = true
        }
    }
    fn hand_back(&mut self, out: &mut Vec<Do>) {
        if std::mem::take(&mut self.resume) {
            out.push(Do::ResumeMain)
        }
    }
}

/// A game with the Jam, on either side.
pub enum Party {
    Host(Host),
    Guest(Guest),
}

impl Party {
    pub fn game(&self) -> u64 {
        match self {
            Party::Host(h) => h.game,
            Party::Guest(g) => g.game,
        }
    }
    pub fn stage(&self) -> Stage {
        match self {
            Party::Host(h) => h.stage,
            Party::Guest(g) => g.stage,
        }
    }
    fn wait(&self) -> Option<u64> {
        match self {
            Party::Host(h) => h.wait(),
            Party::Guest(g) => g.wait(),
        }
    }
    fn started(&mut self, id: u64) {
        match self {
            Party::Host(h) => h.started(id),
            Party::Guest(g) => g.started(id),
        }
    }
}

/// Who in the Jam can play along, for the first screen of the host.
pub struct Lobby {
    pub players: Vec<String>,
    /// Guests whose Fourify is older than the game with the Jam, or than its question.
    pub older: Vec<String>,
    /// The songs of the chosen kind that the others can play too and the question can ask of.
    pub songs: usize,
}

/// Whether `m` can play a game of `mode`.
fn plays(m: &jam::Member, mode: Mode) -> bool {
    m.quiz && (mode == Mode::Song || m.modes)
}

/// What was pressed.
pub enum Input {
    Answer(usize),
    Next,
    /// The host ends the game for everyone.
    Stop,
    /// A guest leaves it.
    Leave,
    Again,
    Done,
    Open(String),
}

impl Desk {
    /// Who can play along in the Jam this app hosts, with the songs of `kind` and the question
    /// `mode`.
    pub(crate) fn party_lobby(&self, kind: Kind, mode: Mode) -> Option<Lobby> {
        let jam = self.jam.as_ref().filter(|j| j.is_host() && !j.members.is_empty())?;
        let (players, older) = jam.members.iter().partition::<Vec<_>, _>(|m| plays(m, mode));
        let names = |ms: Vec<&jam::Member>| -> Vec<String> { ms.into_iter().map(|m| m.name.clone()).collect() };
        let songs = self.v.quiz.songs_of(kind).map_or(0, |s| quiz::askable_count(mode, s, &self.v.quiz.facts, true));
        Some(Lobby { players: names(players), older: names(older), songs })
    }
    /// The host starts a game with everyone in the Jam who can play.
    pub(crate) fn party_start(&mut self) {
        self.quiz_end();
        let (kind, mode) = (self.v.quiz.kind, self.v.quiz.mode);
        let Some(jam) = self.jam.as_ref().filter(|j| j.is_host()) else { return };
        let guests: Vec<(u64, String)> = jam.members.iter().filter(|m| plays(m, mode)).map(|m| (m.no, m.name.clone())).collect();
        let deck = self.v.quiz.deck(kind, mode).unwrap_or_default();
        let source = match kind {
            Kind::History => String::new(),
            Kind::List => self.v.quiz.list_name().unwrap_or_default(),
        };
        let playing = self.audio.is_playing() || self.v.quiz.resumed.is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        let name = self.jam_name();
        if let Some((host, dos)) = Host::new(quiz::seed(), source, deck, quiz::seed(), session::now_ms(), playing, &name, &guests) {
            self.v.quiz.party = Some(Party::Host(host));
            self.party_run(dos)
        }
    }
    /// A host who plays with the guests, whose music the guests may not change meanwhile.
    pub(crate) fn party_hosting(&self) -> bool {
        matches!(&self.v.quiz.party, Some(Party::Host(h)) if matches!(h.stage, Stage::Question | Stage::Reveal))
    }
    /// What the Jam says of the song quiz.
    pub(crate) fn party_news(&mut self, ctx: &mut Context, from: u64, msg: QuizMsg) {
        let now = session::now_ms();
        let Some(jam) = self.jam.as_ref() else { return };
        if jam.is_host() {
            let dos = match &mut self.v.quiz.party {
                Some(Party::Host(h)) => h.hear(now, from, msg),
                _ => Vec::new(),
            };
            return self.party_run(dos);
        }
        if let QuizMsg::QuizStart { game, .. } = &msg {
            let game = *game;
            let same = self.v.quiz.party.as_ref().is_some_and(|p| p.game() == game);
            if same || self.v.quiz.left == Some(game) {
                return;
            }
            let host = jam.host.clone().unwrap_or_default();
            // The music of a guest who follows the host pauses with the host's.
            let alone = jam.follower.alone;
            self.quiz_end();
            let playing = alone && self.audio.is_playing();
            let Some((guest, dos)) = Guest::new(&msg, &host, now, playing) else { return };
            self.v.quiz.party = Some(Party::Guest(guest));
            self.party_run(dos);
            ctx.toast(Some(Icon::Flash), tf("{name} started a song quiz", &[("name", &host)]));
            if self.route != Route::Quiz {
                self.visit(Route::Quiz)
            }
            return;
        }
        let dos = match &mut self.v.quiz.party {
            Some(Party::Guest(g)) => g.hear(now, msg),
            _ => Vec::new(),
        };
        self.party_run(dos)
    }
    /// The guests of the Jam changed: those who are gone play no more.
    pub(crate) fn party_members(&mut self) {
        let Some(nos) = self.jam.as_ref().filter(|j| j.is_host()).map(|j| j.members.iter().map(|m| m.no).collect::<Vec<_>>()) else { return };
        let dos = match &mut self.v.quiz.party {
            Some(Party::Host(h)) => h.members(session::now_ms(), &nos),
            _ => Vec::new(),
        };
        self.party_run(dos)
    }
    /// The game goes on with the clock and the short play.
    pub(crate) fn party_tick(&mut self, ctx: &mut Context) {
        if self.route != Route::Quiz {
            return self.party_end();
        }
        let now = session::now_ms();
        let status = snippet::status(self);
        let jam_host = self.jam.as_ref().map(jam::Jam::is_host);
        let dos = match &mut self.v.quiz.party {
            // The Jam is over, so is the game in it.
            Some(Party::Host(h)) if jam_host != Some(true) => h.stop(),
            Some(Party::Guest(g)) if jam_host != Some(false) => g.ended(Why::Jam),
            Some(Party::Host(h)) => h.tick(now, status.as_ref()),
            Some(Party::Guest(g)) => g.tick(now, status.as_ref()),
            None => return,
        };
        if jam_host != Some(true) && matches!(self.v.quiz.party, Some(Party::Host(_))) {
            self.v.quiz.party = None
        }
        self.party_run(dos);
        if let Some(ms) = self.v.quiz.party.as_ref().and_then(Party::wait) {
            ctx.request_repaint_after(Duration::from_millis(ms))
        }
    }
    /// 1 to 4 answer, Enter goes on from an answer, for the host.
    pub(crate) fn party_keys(&mut self, ctx: &mut Context) {
        let Some(stage) = self.v.quiz.party.as_ref().map(Party::stage) else { return };
        match stage {
            Stage::Question => {
                if let Some(n) = ['1', '2', '3', '4'].into_iter().position(|c| quiz::plain(ctx, Key::Char(c))) {
                    self.party_input(Input::Answer(n));
                    ctx.request_repaint()
                }
            }
            Stage::Reveal if matches!(self.v.quiz.party, Some(Party::Host(_))) && quiz::plain(ctx, Key::Enter) => {
                self.party_input(Input::Next);
                ctx.request_repaint()
            }
            _ => {}
        }
    }
    /// The page is left, or the game: the host ends it for everyone, a guest leaves it.
    pub(crate) fn party_end(&mut self) {
        let dos = match self.v.quiz.party.take() {
            Some(Party::Host(mut h)) => h.stop(),
            Some(Party::Guest(mut g)) => {
                self.v.quiz.left = Some(g.game);
                g.leave()
            }
            None => return,
        };
        self.party_run(dos)
    }
    /// Fourify closes or signs out: the song stops, the others hear of it, and nothing else begins
    /// to play.
    pub(crate) fn party_quit(&mut self) {
        let dos = match self.v.quiz.party.take() {
            Some(Party::Host(mut h)) => h.stop(),
            Some(Party::Guest(mut g)) => g.leave(),
            None => return,
        };
        self.party_run(dos.into_iter().filter(|d| !matches!(d, Do::ResumeMain)).collect())
    }
    fn party_input(&mut self, input: Input) {
        let now = session::now_ms();
        let dos = match input {
            Input::Answer(n) => match &mut self.v.quiz.party {
                Some(Party::Host(h)) => h.answer(now, n),
                Some(Party::Guest(g)) => g.answer(now, n),
                None => return,
            },
            Input::Next => match &mut self.v.quiz.party {
                Some(Party::Host(h)) => h.next(now),
                _ => return,
            },
            Input::Stop | Input::Leave => return self.party_end(),
            Input::Again => return self.party_start(),
            Input::Done => {
                if let Some(p) = self.v.quiz.party.take() {
                    self.v.quiz.left = Some(p.game())
                }
                return;
            }
            Input::Open(uri) => {
                if let Some(r) = Route::link(&uri) {
                    self.go(r)
                }
                return;
            }
        };
        self.party_run(dos)
    }
    fn party_run(&mut self, dos: Vec<Do>) {
        for d in dos {
            match d {
                Do::Prepare(t) => snippet::prepare(self, &t),
                Do::Play { track, start, for_ms } => {
                    let id = snippet::play(self, &track, start, for_ms);
                    if let Some(p) = self.v.quiz.party.as_mut() {
                        p.started(id)
                    }
                }
                Do::Stop => snippet::stop(self),
                Do::PauseMain => self.quiz_hold(true),
                Do::ResumeMain => self.quiz_hold(false),
                Do::Send(to, msg) => {
                    if let Some(j) = &self.jam {
                        j.quiz(to, msg)
                    }
                }
            }
        }
    }
    /// The page of a game with the Jam.
    pub(crate) fn party_page(&mut self, ui: &mut Ui) {
        // The page that leaves during a transition only shows what it was.
        let live = !self.v.rendering_old;
        let now = session::now_ms();
        let mut covers = Vec::new();
        let input = self.v.quiz.party.as_ref().and_then(|p| screen(ui, p, now, &mut covers));
        for (a, art) in covers {
            self.cover(ui, a, &art, false, Icon::Music)
        }
        if let Some(input) = input.filter(|_| live) {
            self.party_input(input);
            ui.ctx.request_repaint()
        }
    }
}

// ---------------------------------------------------------------- the page

/// A round as one player sees it.
struct Shown<'a> {
    host: bool,
    mode: Mode,
    number: usize,
    rounds: usize,
    score: u32,
    marks: Vec<bool>,
    turn: &'a Turn,
    names: Vec<(String, String)>,
    clue: Option<&'a Clue>,
    /// The right one of the four, the song and what this player got, once they are out.
    answer: Option<(usize, &'a Track, u32)>,
    since: u64,
    last: bool,
    scores: &'a [Score],
    you: u64,
}

/// The game of either side.
pub(crate) fn screen(ui: &mut Ui, party: &Party, now: u64, covers: &mut Vec<(Rect, ImageSet)>) -> Option<Input> {
    let one = |n: usize| i18n::tn("{count} player", "{count} players", n as u64);
    // The question, where it is not the names of the songs.
    let asks = |mode: Mode| if mode == Mode::Song { String::new() } else { format!(" · {}", mode.name()) };
    match party {
        Party::Host(h) => {
            let source = if h.source.is_empty() { tr("Your top songs of the last 3 months").to_owned() } else { h.source.clone() };
            subtitle_line(ui, &format!("{} · {source}{}", one(h.players.len()), asks(h.mode)));
            match (h.stage, h.round.as_ref()) {
                (Stage::Question | Stage::Reveal, Some(r)) => {
                    let reveal = h.stage == Stage::Reveal;
                    let answer = reveal.then(|| (r.question.right, h.song(r.song), h.players[0].points));
                    let scores = h.scores(true);
                    let shown = Shown {
                        host: true,
                        mode: h.mode,
                        number: r.n,
                        rounds: h.rounds,
                        score: h.players[0].total,
                        marks: h.done.iter().map(|d| d.right).collect(),
                        turn: &r.turn,
                        names: r.question.names.clone(),
                        clue: r.question.clue.as_ref(),
                        answer,
                        since: h.since(now),
                        last: h.last(),
                        scores: &scores,
                        you: HOST,
                    };
                    round_screen(ui, shown, now, covers)
                }
                _ => end_screen(ui, &h.scores(true), HOST, &h.done, true, covers),
            }
        }
        Party::Guest(g) => {
            let source = if g.source.is_empty() { tr("Their top songs of the last 3 months").to_owned() } else { g.source.clone() };
            subtitle_line(ui, &format!("{} · {source}{}", tf("{name}’s song quiz", &[("name", &g.host)]), asks(g.mode)));
            match (g.stage, g.round.as_ref()) {
                (Stage::Stopped(why), _) => stopped(ui, why, &g.host),
                (Stage::End, _) => end_screen(ui, &g.scores, g.you, &g.done, false, covers),
                (Stage::Question | Stage::Reveal, Some(r)) => {
                    let answer = r.answer.as_ref().filter(|_| g.stage == Stage::Reveal).map(|(a, song)| (*a, song, g.me().map_or(0, |s| s.points)));
                    let shown = Shown {
                        host: false,
                        mode: g.mode,
                        number: r.n,
                        rounds: g.rounds,
                        score: g.me().map_or(0, |s| s.total),
                        marks: g.done.iter().map(|d| d.right).collect(),
                        turn: &r.turn,
                        names: r.choices.iter().map(|c| (c.title.clone(), c.artists.clone())).collect(),
                        clue: r.clue.as_ref(),
                        answer,
                        since: g.since(now),
                        last: g.last(),
                        scores: &g.scores,
                        you: g.you,
                    };
                    round_screen(ui, shown, now, covers)
                }
                _ => {
                    // The game is on, and its first round is on its way.
                    let marks: Vec<bool> = g.done.iter().map(|d| d.right).collect();
                    quiz::header(ui, g.number(), g.rounds, g.me().map_or(0, |s| s.total), &marks);
                    ui.space(18.);
                    columns(ui, |ui| quiz::question(ui, Clock::Wait(tr("Get ready…")), now), |ui| players(ui, &g.scores, g.you, Board::Answering));
                    ui.space(18.);
                    leave_button(ui, false)
                }
            }
        }
    }
}

fn subtitle_line(ui: &mut Ui, s: &str) {
    let a = row(ui, 22.);
    text(ui, a, s, 14., Weight::Medium, MUTED);
    ui.space(12.);
}

/// The time to answer of this player's turn, in a round of `mode`.
fn clock(t: &Turn, mode: Mode, now: u64) -> Clock<'static> {
    if t.answered {
        Clock::Held { left: if t.picked.is_some() { ANSWER_MS.saturating_sub(t.took) } else { 0 }, prompt: tr("Waiting for the others…") }
    } else if now < t.at {
        Clock::Wait(tr("Get ready…"))
    } else if let Some(from) = t.from() {
        let prompt = if t.failed { tr("Couldn't play this one") } else { mode.prompt() };
        Clock::Run { end: from + ANSWER_MS, sounding: t.sounding, failed: t.failed, prompt }
    } else {
        Clock::Wait(tr("Getting the song ready…"))
    }
}

fn round_screen(ui: &mut Ui, s: Shown, now: u64, covers: &mut Vec<(Rect, ImageSet)>) -> Option<Input> {
    quiz::header(ui, s.number, s.rounds, s.score, &s.marks);
    ui.space(18.);
    let board = if s.answer.is_some() { Board::Round } else { Board::Answering };
    let mut input = columns(
        ui,
        |ui| {
            let mut input = None;
            match s.answer {
                None => quiz::question(ui, clock(s.turn, s.mode, now), now),
                Some((right, song, points)) => {
                    let t = s.turn;
                    let v = Verdict { right: t.picked == Some(right), picked: t.picked.is_some(), points, took: t.took };
                    let next = s.host.then(|| if s.last { tr("See results") } else { tr("Next") });
                    if quiz::reveal(ui, song, v, next, s.since as f32 / REVEAL_MS as f32, covers) {
                        input = Some(Input::Next)
                    }
                }
            }
            ui.space(16.);
            if let Some(c) = s.clue {
                let filled = s.answer.and_then(|(right, ..)| s.names.get(right)).map(|(word, _)| word.as_str());
                quiz::clue_card(ui, c, filled);
                ui.space(16.);
            }
            let pick = match s.answer {
                Some((right, ..)) => Pick::Shown { right, picked: s.turn.picked },
                None if s.turn.open(now) => Pick::Open,
                None => s.turn.picked.map_or(Pick::Closed, Pick::Picked),
            };
            if let Some(n) = quiz::choice_grid(ui, s.number, &s.names, pick) {
                input = Some(Input::Answer(n))
            }
            ui.space(16.);
            let hint = match s.answer {
                None if s.turn.open(now) => Some(tr("Press 1–4 to answer")),
                Some(_) if s.host => Some(tr("Press Enter to go on")),
                Some(_) => Some(tr("The next round starts soon")),
                None => None,
            };
            let a = row(ui, 20.);
            if let Some(hint) = hint {
                center(ui, a, hint, 13., Weight::Medium, FAINT);
            }
            input
        },
        |ui| players(ui, s.scores, s.you, board),
    );
    ui.space(16.);
    if let Some(i) = leave_button(ui, s.host) {
        input = Some(i)
    }
    input
}

/// The way out of a game that goes on: the host ends it for everyone, a guest leaves it.
fn leave_button(ui: &mut Ui, host: bool) -> Option<Input> {
    let label = if host { tr("End quiz") } else { tr("Leave quiz") };
    let a = row(ui, 40.);
    let w = button_width(ui, label, 14., 44., 120.);
    outline(ui, "party-leave", sub(a, 0., 0., w, 40.), label).then_some(if host { Input::Stop } else { Input::Leave })
}

/// The game beside the players where there is room, the players under it where there is not.
fn columns<R>(ui: &mut Ui, main: impl FnOnce(&mut Ui) -> R, side: impl FnOnce(&mut Ui)) -> R {
    let w = ui.available_width();
    if w < WIDE {
        let out = main(ui);
        ui.space(18.);
        side(ui);
        return out;
    }
    let top = ui.available().min;
    let main_w = w - SIDE - GAP;
    // As tall as they need: they take their place below once both are drawn.
    let tall = 4_000.;
    let (out, a) = ui.in_rect_sized("party-main", Rect::from_min_size(top, vec2(main_w, tall)), |ui| {
        ui.spacing = 0.;
        main(ui)
    });
    let ((), b) = ui.in_rect_sized("party-side", Rect::from_min_size(top + vec2(main_w + GAP, 0.), vec2(SIDE, tall)), |ui| {
        ui.spacing = 0.;
        side(ui)
    });
    ui.space(a.y.max(b.y));
    out
}

/// What the list of players shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Board {
    /// Who has answered the round, in the order they joined.
    Answering,
    /// The scores after an answer, with what it brought.
    Round,
    /// The scores at the end.
    Final,
}

/// The scores, the highest first, with their places: those with as many points share one.
fn ranked(scores: &[Score]) -> Vec<(usize, &Score)> {
    let mut list: Vec<&Score> = scores.iter().collect();
    list.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then(a.id.cmp(&b.id)));
    list.iter().map(|s| (1 + scores.iter().filter(|o| o.total > s.total).count(), *s)).collect()
}

/// The players and how each stands.
fn players(ui: &mut Ui, scores: &[Score], you: u64, board: Board) {
    let list: Vec<(usize, &Score)> = if board == Board::Answering { scores.iter().map(|s| (0, s)).collect() } else { ranked(scores) };
    let a = row(ui, 54. + list.len() as f32 * LINE + 8.);
    surface(ui, a, 22., 0.);
    let w = a.width();
    let title = if board == Board::Final { tr("Final scores") } else { tr("Players") };
    text(ui, sub(a, 18., 16., w - 36., 22.), title, 15., Weight::Bold, WHITE);
    if board == Board::Answering {
        let playing: Vec<&Score> = scores.iter().filter(|s| !s.out).collect();
        let answered = playing.iter().filter(|s| s.answered).count();
        let said = tf("{count} of {total} answered", &[("count", &answered.to_string()), ("total", &playing.len().to_string())]);
        right(ui, sub(a, 18., 17., w - 36., 20.), &said, 12.5, Weight::Medium, MUTED);
    }
    for (i, (place, s)) in list.iter().enumerate() {
        let r = sub(a, 8., 50. + i as f32 * LINE, w - 16., LINE - 4.);
        let me = s.id == you;
        if me {
            ui.painter().fill(r, 12., Color::white(0.06))
        }
        let opacity = ui.opacity;
        if s.out {
            ui.opacity *= 0.5
        }
        let badge = Rect::from_center_size(vec2(r.left() + 22., r.center().y), vec2(30., 30.));
        let first = s.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
        let (mark, fill) = match board {
            Board::Answering => (first, Color::white(0.1)),
            _ if *place == 1 => (place.to_string(), accent_color().fade(0.35)),
            _ => (place.to_string(), Color::white(0.1)),
        };
        ui.painter().fill(badge, Corner::Capsule, fill);
        center(ui, badge, &mark, 13., Weight::Bold, WHITE);
        let name = if me { tf("{name} (you)", &[("name", &s.name)]) } else { s.name.clone() };
        let (x, end) = (46., 64.);
        let tw = r.width() - x - end - 6.;
        let detail = if s.out { tr("Left the game").to_owned() } else { i18n::tn("{count} point", "{count} points", u64::from(s.total)) };
        if board == Board::Final {
            text(ui, sub(r, x, 0., tw, r.height()), &name, 14., Weight::Semibold, WHITE);
        } else {
            text(ui, sub(r, x, 3., tw, 20.), &name, 14., Weight::Semibold, WHITE);
            text(ui, sub(r, x, 22., tw, 18.), &detail, 12., Weight::Medium, MUTED);
        }
        let side = sub(r, r.width() - end - 4., 0., end, r.height());
        match board {
            _ if s.out && board != Board::Final => {}
            Board::Answering if s.answered => ui.painter().icon(vec2(side.right() - 12., side.center().y), 18., Icon::Check, accent_color()),
            Board::Answering => sized_spinner(ui, vec2(side.right() - 12., side.center().y), 0.5, 7.),
            Board::Round => {
                let (said, c) = if s.points > 0 { (format!("+{}", format_count(u64::from(s.points))), RIGHT) } else { ("+0".to_owned(), MUTED) };
                right(ui, side, &said, 13.5, Weight::Bold, c)
            }
            Board::Final => right(ui, side, &format_count(u64::from(s.total)), 15., Weight::Bold, WHITE),
        }
        ui.opacity = opacity
    }
}

/// The scores, the way to play again for the host, and every song with its answer.
fn end_screen(ui: &mut Ui, scores: &[Score], you: u64, done: &[Done], host: bool, covers: &mut Vec<(Rect, ImageSet)>) -> Option<Input> {
    let mut input = None;
    let board = ranked(scores);
    let best = board.first().map_or(0, |(_, s)| s.total);
    let winners: Vec<&Score> = board.iter().filter(|(p, _)| *p == 1).map(|(_, s)| *s).collect();
    if best > 0 {
        let said = match winners.as_slice() {
            [w] if w.id == you => tr("You won!").to_owned(),
            [w] => tf("{name} won!", &[("name", &w.name)]),
            _ => tr("It's a tie!").to_owned(),
        };
        let a = row(ui, 30.);
        let w = ui.ctx.measure(&said, 13.5, Weight::Bold).x + 46.;
        let b = sub(a, 0., 0., w, 30.);
        ui.painter().fill(b, Corner::Capsule, accent_color().fade(0.2));
        ui.painter().icon(vec2(b.left() + 18., b.center().y), 15., Icon::Star, accent_color());
        text(ui, sub(b, 32., 0., w - 36., 30.), &said, 13.5, Weight::Bold, ACCENT);
        ui.space(14.);
    }
    let me = scores.iter().find(|s| s.id == you);
    let place = board.iter().find(|(_, s)| s.id == you).map_or(0, |(p, _)| *p);
    let tiles = [
        (format_count(u64::from(me.map_or(0, |s| s.total))), tr("Your score")),
        (format!("{}/{}", done.iter().filter(|d| d.right).count(), done.len()), tr("Correct answers")),
        (format!("{place}/{}", scores.len()), tr("Your place")),
    ];
    let cols = if ui.available_width() < 520. { 1 } else { 3 };
    for (n, b) in cells(ui, tiles.len(), cols, vec2(12., 12.), 92.) {
        let (value, label) = &tiles[n];
        surface(ui, b, 16., 0.);
        text(ui, sub(b, 18., 14., b.width() - 36., 40.), value, 28., Weight::Bold, if n == 0 { ACCENT } else { WHITE });
        text(ui, sub(b, 18., 56., b.width() - 36., 20.), label, 13.5, Weight::Medium, MUTED)
    }
    ui.space(16.);
    players(ui, scores, you, Board::Final);
    ui.space(20.);
    let a = row(ui, 44.);
    let mut x = 0.;
    if host {
        let w = button_width(ui, tr("Play again"), 15., 64., 150.);
        if button(ui, "quiz-again", sub(a, 0., 0., w, 44.), tr("Play again"), Some(Icon::Repeat), 15., Tone::Main, true) {
            input = Some(Input::Again)
        }
        x = w + 12.;
    }
    let d = button_width(ui, tr("Done"), 14., 44., 110.);
    if outline(ui, "quiz-done", sub(a, x, 2., d, 40.), tr("Done")) {
        input = Some(Input::Done)
    }
    if !done.is_empty() {
        ui.space(32.);
        section_title(ui, tr("Your answers"));
        ui.space(8.);
        if let Some(uri) = quiz::answers(ui, done.iter().map(|d| (&d.song, d.points, d.right)), covers) {
            input = Some(Input::Open(uri))
        }
    }
    input
}

/// A game that stopped before its end, and why.
fn stopped(ui: &mut Ui, why: Why, host: &str) -> Option<Input> {
    ui.space(24.);
    let detail = match why {
        Why::Host => tf("{name} stopped the song quiz.", &[("name", host)]),
        Why::Jam => tr("The Jam ended").to_owned(),
    };
    state(ui, Icon::Info, tr("The quiz was stopped"), &detail, Some((tr("Done"), Icon::Check))).then_some(Input::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn guests() -> Vec<(u64, String)> {
        vec![(1, "Bo".into()), (2, "Cy".into())]
    }
    fn sent(dos: &[Do]) -> Vec<&QuizMsg> {
        dos.iter().filter_map(|d| if let Do::Send(_, m) = d { Some(m) } else { None }).collect()
    }
    fn played(dos: &[Do]) -> bool {
        dos.iter().any(|d| matches!(d, Do::Play { .. }))
    }
    /// The round the host sends.
    fn round_of(dos: &[Do]) -> Option<(u32, u64, Vec<Choice>, String)> {
        sent(dos).into_iter().find_map(|m| match m {
            QuizMsg::QuizRound { n, at, choices, song, .. } => Some((*n, *at, choices.clone(), song.title.clone())),
            _ => None,
        })
    }
    fn right_choice(h: &Host) -> usize {
        let r = h.round.as_ref().unwrap();
        if h.mode == Mode::Song {
            assert_eq!(r.question.names[r.question.right].0, h.song(r.song).title);
        }
        r.question.right
    }
    /// A game of the host with Bo and Cy, whose first song sounds here at 3.2 s.
    fn hosting() -> Host {
        let (mut h, _) = Host::new(7, String::new(), songs(12), 3, 0, false, "Ada", &guests()).unwrap();
        assert!(played(&h.tick(FIRST_LEAD_MS, None)));
        h.started(1);
        h.tick(FIRST_LEAD_MS + 200, Some(&status(1, Phase::Playing, 0)));
        h
    }

    #[test]
    fn the_game_starts_for_each_guest_and_hides_the_answer() {
        let (h, dos) = Host::new(7, "Road trip".into(), songs(12), 3, 1_000, true, "Ada", &guests()).unwrap();
        assert!(matches!(dos[0], Do::PauseMain));
        // Each guest learns who they are.
        let starts: Vec<(Option<u64>, u64)> = dos
            .iter()
            .filter_map(|d| match d {
                Do::Send(to, QuizMsg::QuizStart { you, rounds, source, scores, .. }) => {
                    assert_eq!((*rounds, source.as_str(), scores.len()), (10, "Road trip", 3));
                    Some((*to, *you))
                }
                _ => None,
            })
            .collect();
        assert_eq!(starts, [(Some(1), 1), (Some(2), 2)]);
        // The first song is fetched first, and sounds 3 s later for everyone.
        let (n, at, choices, title) = round_of(&dos).unwrap();
        assert_eq!((n, at, choices.len()), (1, 1_000 + FIRST_LEAD_MS, 4));
        assert!(title.is_empty(), "the song goes without its name");
        assert!(sent(&dos).iter().any(|m| matches!(m, QuizMsg::QuizPrepare { n: 1, song, .. } if song.title.is_empty())));
        let r = h.round.as_ref().unwrap();
        assert!(choices.iter().zip(&r.question.names).all(|(c, (title, _))| &c.title == title));
        // Nothing sent says which one is right.
        let all: String = sent(&dos).iter().map(|m| format!("{m:?}")).collect();
        assert!(!all.contains("answer:") && !all.contains("QuizReveal"), "{all}");
        let right = h.song(r.song);
        assert_eq!(all.matches(&format!("{:?}", right.title)).count(), 1, "the right title only among the four");
        // Songs of this computer alone cannot be in it, nor a game without guests.
        let mut local = songs(12);
        for t in &mut local[..5] {
            t.uri = format!("spotify:local:a:b:{}:1", t.title);
        }
        assert!(Host::new(7, String::new(), local, 3, 0, false, "Ada", &guests()).is_none());
        assert!(Host::new(7, String::new(), songs(12), 3, 0, false, "Ada", &[]).is_none());
    }

    #[test]
    fn the_host_scores_the_guesses() {
        let mut h = hosting();
        let right = right_choice(&h) as u8;
        // Bo is right after 3 s of his own, Cy wrong.
        let dos = h.hear(4_000, 1, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(right), ms: 3_000 });
        assert!(matches!(sent(&dos)[..], [QuizMsg::QuizAnswered { scores, .. }] if scores[1].answered && scores.iter().all(|s| s.points == 0)));
        // A second answer of his, or one of another game or round, is not heard.
        for msg in [
            QuizMsg::QuizGuess { game: 7, n: 1, choice: Some((right + 1) % 4), ms: 10 },
            QuizMsg::QuizGuess { game: 8, n: 1, choice: Some(right), ms: 10 },
            QuizMsg::QuizGuess { game: 7, n: 2, choice: Some(right), ms: 10 },
        ] {
            assert!(h.hear(4_100, 1, msg.clone()).is_empty(), "{msg:?}");
            assert!(h.hear(4_100, 9, msg).is_empty(), "no one of the game");
        }
        assert_eq!(h.players[1].points, 820);
        h.hear(4_200, 2, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some((right + 1) % 4), ms: 1_000 });
        assert_eq!((h.players[2].points, h.stage), (0, Stage::Question));
        // The host answers last, 1.5 s after its song sounded, and the answer is out at once.
        let dos = h.answer(FIRST_LEAD_MS + 200 + 1_500, right as usize);
        assert_eq!(h.stage, Stage::Reveal);
        let Some(QuizMsg::QuizReveal { answer, scores, n: 1, song, .. }) = sent(&dos).into_iter().find(|m| matches!(m, QuizMsg::QuizReveal { .. })) else { panic!() };
        assert_eq!(usize::from(*answer), right as usize);
        assert_eq!(song.title, h.song(h.round.as_ref().unwrap().song).title);
        let points: Vec<(u64, u32, u32)> = scores.iter().map(|s| (s.id, s.points, s.total)).collect();
        assert_eq!(points, [(0, 910, 910), (1, 820, 820), (2, 0, 0)]);
        // An answer after it is too late.
        assert!(h.hear(9_000, 2, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(right), ms: 100 }).is_empty());
        assert_eq!(h.players[2].total, 0);
    }

    #[test]
    fn a_guess_counts_no_more_than_the_time_there_is() {
        let mut h = hosting();
        let right = right_choice(&h) as u8;
        h.hear(5_000, 1, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(right), ms: 60_000 });
        h.hear(5_000, 2, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(9), ms: 0 });
        assert_eq!((h.players[1].points, h.players[2].points), (100, 0));
        assert!(h.players[2].answered, "a choice that is none of the four is a wrong one");
    }

    #[test]
    fn the_answer_waits_for_everyone_or_for_the_time() {
        let mut h = hosting();
        let at = FIRST_LEAD_MS;
        // Bo answers; Cy and the host do not.
        h.hear(5_000, 1, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(0), ms: 1_800 });
        let ended = status(1, Phase::Ended, SNIPPET_MS);
        let heard = Some(&ended);
        // The host's own time runs out 15 s after its song sounded.
        let dos = h.tick(at + 200 + ANSWER_MS, heard);
        assert!(h.players[0].answered && h.round.as_ref().unwrap().turn.picked.is_none());
        assert!(matches!(sent(&dos)[..], [QuizMsg::QuizAnswered { .. }]));
        assert_eq!(h.stage, Stage::Question);
        assert!(h.tick(at + ANSWER_MS + GRACE_MS - 1, heard).is_empty());
        // Cy's never comes: 18 s after the round began it is out without it.
        let dos = h.tick(at + ANSWER_MS + GRACE_MS, heard);
        assert_eq!(h.stage, Stage::Reveal);
        let Some(QuizMsg::QuizReveal { scores, .. }) = sent(&dos).into_iter().next() else { panic!("{dos:?}") };
        assert!(!scores[2].answered && scores[2].points == 0);
        assert!(h.answer(at + ANSWER_MS + GRACE_MS + 10, 0).is_empty(), "the host is too late as well");
    }

    #[test]
    fn rounds_go_on_with_the_next_song_ready() {
        let mut h = hosting();
        let first = h.round.as_ref().unwrap().song;
        // The song of round 2 was fetched when round 1 began to play, by everyone.
        let (mut h2, dos) = Host::new(7, String::new(), songs(12), 3, 0, false, "Ada", &guests()).unwrap();
        assert!(!sent(&dos).iter().any(|m| matches!(m, QuizMsg::QuizPrepare { n: 2, .. })));
        let dos = h2.tick(FIRST_LEAD_MS, None);
        assert!(sent(&dos).iter().any(|m| matches!(m, QuizMsg::QuizPrepare { n: 2, .. })));
        assert!(dos.iter().any(|d| matches!(d, Do::Prepare(_))));
        // Everyone answers.
        let now = 5_000;
        h.answer(now, 0);
        h.hear(now, 1, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(1), ms: 500 });
        h.hear(now, 2, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(2), ms: 500 });
        assert_eq!(h.stage, Stage::Reveal);
        assert!(h.tick(now + REVEAL_MS - 1, None).is_empty());
        let dos = h.tick(now + REVEAL_MS, None);
        assert!(matches!(dos[0], Do::Stop));
        let (n, at, ..) = round_of(&dos).unwrap();
        assert_eq!((n, at, h.stage), (2, now + REVEAL_MS + LEAD_MS, Stage::Question));
        assert_ne!(h.round.as_ref().unwrap().song, first);
        // Nobody has answered round 2 yet.
        assert!(h.players.iter().all(|p| !p.answered && p.points == 0));
        // The host may go on before the time.
        let mut now = at;
        let mut ended = Vec::new();
        while h.stage != Stage::End {
            h.tick(now, None);
            h.started(now);
            h.tick(now + 100, Some(&status(now, Phase::Playing, 0)));
            h.answer(now + 500, 0);
            h.hear(now + 500, 1, QuizMsg::QuizGuess { game: 7, n: h.number() as u32, choice: Some(0), ms: 400 });
            h.hear(now + 500, 2, QuizMsg::QuizLeave { game: 7 });
            assert_eq!(h.stage, Stage::Reveal, "Cy is out, so everyone has answered");
            ended = h.next(now + 1_000);
            now += 1_000 + LEAD_MS;
        }
        assert_eq!(h.done.len(), 10);
        assert!(sent(&ended).iter().any(|m| matches!(m, QuizMsg::QuizEnd { scores, .. } if scores[2].out)));
        assert_eq!(h.wait(), None);
        assert!(h.tick(1 << 40, None).is_empty());
    }

    #[test]
    fn those_who_leave_are_not_waited_for() {
        let mut h = hosting();
        h.answer(4_000, 0);
        h.hear(4_000, 1, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(0), ms: 500 });
        assert_eq!(h.stage, Stage::Question);
        // Cy leaves the Jam.
        let dos = h.members(4_100, &[1]);
        assert_eq!(h.stage, Stage::Reveal);
        assert!(sent(&dos).iter().any(|m| matches!(m, QuizMsg::QuizReveal { scores, .. } if scores[2].out)));
        // A guess of one who left changes nothing.
        assert!(h.hear(4_200, 2, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(0), ms: 1 }).is_empty());
    }

    #[test]
    fn the_host_stops_the_game_for_everyone() {
        let (mut h, _) = Host::new(7, String::new(), songs(12), 3, 0, true, "Ada", &guests()).unwrap();
        let dos = h.stop();
        assert!(matches!(dos[..], [Do::Stop, Do::Send(None, QuizMsg::QuizStop { game: 7 }), Do::ResumeMain]), "{dos:?}");
        assert_eq!(h.stage, Stage::Stopped(Why::Host));
        // Once is enough.
        assert!(matches!(h.stop()[..], [Do::Stop]));
    }

    fn joined(main_playing: bool) -> (Guest, Vec<Do>) {
        let start = QuizMsg::QuizStart { game: 7, rounds: 10, source: String::new(), you: 2, scores: Vec::new(), mode: Mode::Song };
        Guest::new(&start, "Ada", 0, main_playing).unwrap()
    }
    fn round(n: u32, at: u64) -> QuizMsg {
        let choices = (0..4).map(|i| Choice { title: format!("Song {i}"), artists: "Ada".into() }).collect();
        QuizMsg::QuizRound { game: 7, n, song: Track { uri: "spotify:track:x".into(), ..Default::default() }, start: Cue::Ms(40_000), for_ms: SNIPPET_MS, choices, at, clue: None }
    }
    fn guess(dos: &[Do]) -> Option<(u32, Option<u8>, u64)> {
        sent(dos).into_iter().find_map(|m| match m {
            QuizMsg::QuizGuess { n, choice, ms, .. } => Some((*n, *choice, *ms)),
            _ => None,
        })
    }

    #[test]
    fn a_guest_plays_at_the_time_and_answers_from_when_it_sounds() {
        let (mut g, dos) = joined(true);
        assert!(matches!(dos[..], [Do::PauseMain]));
        assert_eq!(g.stage, Stage::Waiting);
        g.hear(100, round(1, 2_000));
        assert_eq!(g.stage, Stage::Question);
        // Nothing plays before the time, and there is nothing to answer.
        assert!(g.tick(1_999, None).is_empty());
        assert!(g.answer(1_999, 0).is_empty());
        let dos = g.tick(2_000, None);
        assert!(matches!(&dos[..], [Do::Play { start: Start::Ms(40_000), for_ms: SNIPPET_MS, .. }]));
        g.started(5);
        // It loads for a while here, and sounds at 3.5 s.
        g.tick(3_000, Some(&status(5, Phase::Loading, 0)));
        assert!(g.answer(3_000, 0).is_empty());
        g.tick(3_600, Some(&status(5, Phase::Playing, 100)));
        assert_eq!(g.round.as_ref().unwrap().turn.heard, Some(3_500));
        let dos = g.answer(5_500, 2);
        assert_eq!(guess(&dos), Some((1, Some(2), 2_000)));
        assert!(g.me().is_none_or(|s| s.answered));
        // Once.
        assert!(g.answer(5_600, 1).is_empty());
        assert!(g.tick(30_000, Some(&status(5, Phase::Ended, SNIPPET_MS))).is_empty(), "no second guess when the time is over");
    }

    #[test]
    fn a_guest_whose_song_does_not_play_answers_by_the_names() {
        let (mut g, _) = joined(false);
        g.hear(0, round(1, 1_000));
        g.tick(1_000, None);
        g.started(5);
        let dos = g.tick(1_800, Some(&status(5, Phase::Failed("gone".into()), 0)));
        assert!(matches!(dos[..], [Do::Stop]));
        let t = &g.round.as_ref().unwrap().turn;
        assert!(t.failed && t.open(1_800));
        // The time runs from when the round began.
        assert_eq!(guess(&g.answer(4_000, 1)), Some((1, Some(1), 3_000)));
        // Another one that does not come in time: the time runs out by itself and the host hears of it.
        g.hear(0, round(2, 20_000));
        g.tick(20_000, None);
        g.started(6);
        assert!(g.tick(20_000 + LOAD_MS - 1, Some(&status(6, Phase::Loading, 0))).is_empty());
        let dos = g.tick(20_000 + LOAD_MS, Some(&status(6, Phase::Loading, 0)));
        assert!(matches!(dos[..], [Do::Stop]), "{dos:?}");
        let t = &g.round.as_ref().unwrap().turn;
        assert!(t.failed && t.open(20_000 + LOAD_MS));
        assert!(g.tick(20_000 + ANSWER_MS - 1, None).is_empty());
        assert_eq!(guess(&g.tick(20_000 + ANSWER_MS, None)), Some((2, None, ANSWER_MS)));
        assert!(g.me().is_none_or(|s| s.answered));
    }

    #[test]
    fn a_guest_hears_the_answer_and_the_end_and_nothing_old() {
        let (mut g, _) = joined(true);
        g.hear(0, round(1, 1_000));
        g.tick(1_000, None);
        g.started(5);
        g.tick(1_100, Some(&status(5, Phase::Playing, 0)));
        g.answer(2_000, 3);
        let score = |id, points, total| Score { id, name: format!("P{id}"), total, points, answered: true, out: false };
        // Who has answered, and then the answer.
        g.hear(2_100, QuizMsg::QuizAnswered { game: 7, n: 1, scores: vec![score(0, 0, 0), score(2, 0, 0)] });
        assert_eq!(g.scores.len(), 2);
        g.hear(2_200, QuizMsg::QuizReveal { game: 8, n: 1, answer: 3, scores: Vec::new(), song: song(1) });
        assert_eq!(g.stage, Stage::Question, "another game");
        g.hear(2_300, QuizMsg::QuizReveal { game: 7, n: 1, answer: 3, scores: vec![score(0, 500, 500), score(2, 940, 940)], song: song(1) });
        assert_eq!(g.stage, Stage::Reveal);
        assert_eq!((g.done.len(), g.done[0].right, g.done[0].points), (1, true, 940));
        assert_eq!(g.round.as_ref().unwrap().answer.as_ref().map(|(a, s)| (*a, s.title.as_str())), Some((3, "Song 1")));
        // A round that came before is no new one.
        g.hear(2_400, round(1, 9_000));
        assert_eq!(g.stage, Stage::Reveal);
        g.hear(7_000, round(2, 8_500));
        assert_eq!((g.stage, g.number()), (Stage::Question, 2));
        assert!(g.scores.iter().all(|s| !s.answered && s.points == 0));
        let dos = g.hear(9_000, QuizMsg::QuizEnd { game: 7, scores: vec![score(0, 0, 500), score(2, 0, 940)] });
        assert!(matches!(dos[..], [Do::Stop, Do::ResumeMain]));
        assert_eq!((g.stage, g.wait()), (Stage::End, None));
        assert!(g.hear(9_100, round(3, 10_000)).is_empty());
        assert!(g.leave().iter().all(|d| !matches!(d, Do::Send(..))), "nothing to leave once it is over");
    }

    #[test]
    fn a_guest_who_leaves_says_so_and_a_stop_ends_it() {
        let (mut g, _) = joined(true);
        g.hear(0, round(1, 1_000));
        let dos = g.leave();
        assert!(matches!(dos[..], [Do::Stop, Do::Send(None, QuizMsg::QuizLeave { game: 7 }), Do::ResumeMain]), "{dos:?}");
        let (mut g, _) = joined(false);
        let dos = g.hear(0, QuizMsg::QuizStop { game: 7 });
        assert!(matches!(dos[..], [Do::Stop]));
        assert_eq!(g.stage, Stage::Stopped(Why::Host));
        let (mut g, _) = joined(true);
        assert!(matches!(g.ended(Why::Jam)[..], [Do::Stop, Do::ResumeMain]));
        assert_eq!(g.stage, Stage::Stopped(Why::Jam));
    }

    #[test]
    fn a_game_of_lyrics_with_the_jam_sends_the_line_and_sings_it_with_the_answer() {
        use crate::quiz::tests::{sung, SUNG};
        let pool = songs(6);
        let lyrics = std::sync::Arc::new(sung(&SUNG));
        let facts = Facts { lyrics: pool.iter().map(|t| (t.uri.clone(), lyrics.clone())).collect(), ..Default::default() };
        let deck = Deck { mode: Mode::Lyrics, songs: pool, facts };
        let (mut h, dos) = Host::new(7, String::new(), deck, 3, 0, false, "Ada", &guests()).unwrap();
        // Everyone learns what it asks, and the line with the round.
        let starts = sent(&dos).into_iter().filter(|m| matches!(m, QuizMsg::QuizStart { mode: Mode::Lyrics, .. })).count();
        assert_eq!(starts, 2);
        let Some(QuizMsg::QuizRound { clue: Some(clue), start, for_ms, .. }) = sent(&dos).into_iter().find(|m| matches!(m, QuizMsg::QuizRound { .. })).cloned() else { panic!("{dos:?}") };
        let at = clue.sung.unwrap();
        let from = at.saturating_sub(SNIPPET_MS);
        assert!(matches!(start, Cue::Ms(s) if s == from), "{start:?}");
        assert_eq!(for_ms, at - quiz::LINE_GAP_MS - from);
        let r = h.round.as_ref().unwrap();
        assert_eq!(clue, r.question.clue.clone().unwrap());
        let word = r.question.names[r.question.right].0.clone();
        assert!(clue.line.contains(quiz::BLANK) && !clue.line.to_lowercase().contains(&word), "{clue:?}");
        assert!(played(&h.tick(FIRST_LEAD_MS, None)));
        h.started(1);
        h.tick(FIRST_LEAD_MS + 200, Some(&status(1, Phase::Playing, 0)));
        let right = right_choice(&h) as u8;
        for guest in [1, 2] {
            h.hear(4_000, guest, QuizMsg::QuizGuess { game: 7, n: 1, choice: Some(right), ms: 1_000 });
        }
        // With the answer the line is sung here.
        let dos = h.answer(FIRST_LEAD_MS + 1_000, right as usize);
        assert_eq!(h.stage, Stage::Reveal);
        assert!(dos.windows(2).any(|w| matches!(w, [Do::Stop, Do::Play { start: Start::Ms(s), for_ms: REVEAL_MS, .. }] if *s == at)), "{dos:?}");
        // A game of another question is only for those whose Fourify knows it.
        let member = |quiz, modes| jam::Member { no: 1, name: "Bo".into(), may: jam::May::default(), quiz, modes };
        assert!(plays(&member(true, false), Mode::Song) && !plays(&member(true, false), Mode::Lyrics));
        assert!(plays(&member(true, true), Mode::Year) && !plays(&member(false, true), Mode::Song));
    }

    #[test]
    fn a_guest_sings_the_line_with_the_answer_where_its_song_played() {
        let start = QuizMsg::QuizStart { game: 7, rounds: 10, source: String::new(), you: 2, scores: Vec::new(), mode: Mode::Lyrics };
        let (mut g, _) = Guest::new(&start, "Ada", 0, false).unwrap();
        assert_eq!(g.mode, Mode::Lyrics);
        let clue = Clue { title: "Song 1".into(), artists: "Ada".into(), line: format!("Driving down the {} road", quiz::BLANK), sung: Some(24_000) };
        let asking = |n: u32, at: u64| match round(n, at) {
            QuizMsg::QuizRound { game, n, song, choices, at, .. } => QuizMsg::QuizRound { game, n, song, start: Cue::Ms(14_000), for_ms: 9_700, choices, at, clue: Some(clue.clone()) },
            _ => unreachable!(),
        };
        g.hear(0, asking(1, 1_000));
        assert_eq!(g.round.as_ref().unwrap().clue.as_ref(), Some(&clue));
        assert!(matches!(&g.tick(1_000, None)[..], [Do::Play { start: Start::Ms(14_000), for_ms: 9_700, .. }]));
        g.started(5);
        g.tick(1_100, Some(&status(5, Phase::Playing, 0)));
        g.answer(2_000, 1);
        let dos = g.hear(2_200, QuizMsg::QuizReveal { game: 7, n: 1, answer: 1, scores: Vec::new(), song: song(1) });
        assert!(matches!(&dos[..], [Do::Stop, Do::Play { start: Start::Ms(24_000), for_ms: REVEAL_MS, .. }]), "{dos:?}");
        // Where it did not play, nothing does with the answer.
        g.hear(3_000, asking(2, 4_000));
        g.tick(4_000, None);
        g.started(6);
        g.tick(4_500, Some(&status(6, Phase::Failed("gone".into()), 0)));
        let dos = g.hear(6_000, QuizMsg::QuizReveal { game: 7, n: 2, answer: 0, scores: Vec::new(), song: song(2) });
        assert!(!played(&dos), "{dos:?}");
        assert_eq!(g.stage, Stage::Reveal);
    }

    #[test]
    fn places_are_shared_by_equal_scores() {
        let s = |id, name: &str, total| Score { id, name: name.into(), total, ..Default::default() };
        let scores = [s(0, "Ada", 900), s(1, "bo", 1_500), s(2, "Cy", 900), s(3, "Di", 0)];
        let places: Vec<(usize, &str)> = ranked(&scores).into_iter().map(|(p, s)| (p, s.name.as_str())).collect();
        assert_eq!(places, [(1, "bo"), (2, "Ada"), (2, "Cy"), (4, "Di")]);
    }

    fn host_did(h: &mut Host, dos: Vec<Do>, now: u64, ids: &mut u64, play: &mut Option<(u64, u64)>, wire: &mut Vec<(Option<u64>, QuizMsg)>) {
        for d in dos {
            match d {
                Do::Send(to, m) => wire.push((to, m)),
                Do::Play { .. } => {
                    *ids += 1;
                    h.started(*ids);
                    *play = Some((*ids, now))
                }
                _ => {}
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn guest_did(g: &mut Guest, dos: Vec<Do>, id: u64, local: u64, ids: &mut u64, play: &mut Option<(u64, u64)>, back: &mut Vec<(u64, QuizMsg)>) {
        for d in dos {
            match d {
                Do::Send(_, m) => back.push((id, m)),
                Do::Play { .. } => {
                    *ids += 1;
                    g.started(*ids);
                    *play = Some((*ids, local))
                }
                _ => {}
            }
        }
    }
    /// A play asked at `asked` that sounds 300 ms later.
    fn sounds(play: Option<(u64, u64)>, now: u64) -> Option<Status> {
        play.map(|(id, asked)| if now < asked + 300 { status(id, Phase::Loading, 0) } else { status(id, Phase::Playing, now - asked - 300) })
    }

    /// A game of the host and two guests from start to end, every message through the lines of
    /// the Jam as they go: Bo's clock is 4 s behind the host's, as the pings of the Jam measured
    /// it, and Cy's songs do not play.
    #[test]
    fn a_game_with_the_jam_from_start_to_end() {
        let offsets = [4_000u64, 0];
        let mut now = 100_000u64;
        let (mut h, dos) = Host::new(7, String::new(), songs(20), 11, now, false, "Ada", &guests()).unwrap();
        let mut gs: Vec<Option<Guest>> = vec![None, None];
        let (mut ids, mut plays) = (0u64, [None::<(u64, u64)>; 3]);
        // From the host to the guests, and back.
        let mut wire: Vec<(Option<u64>, QuizMsg)> = Vec::new();
        let mut back: Vec<(u64, QuizMsg)> = Vec::new();
        host_did(&mut h, dos, now, &mut ids, &mut plays[0], &mut wire);
        while now < 400_000 && h.stage != Stage::End {
            now += 50;
            let dos = h.tick(now, sounds(plays[0], now).as_ref());
            host_did(&mut h, dos, now, &mut ids, &mut plays[0], &mut wire);
            // The host knows them all, two seconds after it hears them.
            if h.round.as_ref().is_some_and(|r| r.turn.open(now) && r.turn.heard.is_some_and(|t| now >= t + 2_000)) {
                let right = right_choice(&h);
                let dos = h.answer(now, right);
                host_did(&mut h, dos, now, &mut ids, &mut plays[0], &mut wire);
            }
            for (to, msg) in std::mem::take(&mut wire) {
                for (i, g) in gs.iter_mut().enumerate() {
                    let id = i as u64 + 1;
                    if to.is_some_and(|t| t != id) {
                        continue;
                    }
                    let local = now - offsets[i];
                    let msg = jam::quiz_through(&msg, true, offsets[i] as f64).expect("what the host says crosses");
                    match g {
                        Some(g) => {
                            let dos = g.hear(local, msg);
                            guest_did(g, dos, id, local, &mut ids, &mut plays[i + 1], &mut back)
                        }
                        None => *g = Guest::new(&msg, "Ada", local, false).map(|(g, _)| g),
                    }
                }
            }
            for (i, g) in gs.iter_mut().enumerate() {
                let Some(g) = g else { continue };
                let (id, local) = (i as u64 + 1, now - offsets[i]);
                let st = if i == 0 { sounds(plays[1], local) } else { plays[2].map(|(p, _)| status(p, Phase::Failed("no account".into()), 0)) };
                let dos = g.tick(local, st.as_ref());
                guest_did(g, dos, id, local, &mut ids, &mut plays[i + 1], &mut back);
                // A second in, Bo picks the first of the four and Cy the right one, by the names.
                // No guest knows which one that is: the test asks the host.
                if g.round.as_ref().is_some_and(|r| r.turn.open(local) && r.turn.from().is_some_and(|f| local >= f + 1_000)) {
                    let n = if i == 0 { 0 } else { right_choice(&h) };
                    let dos = g.answer(local, n);
                    guest_did(g, dos, id, local, &mut ids, &mut plays[i + 1], &mut back);
                }
            }
            for (from, msg) in std::mem::take(&mut back) {
                let msg = jam::quiz_through(&msg, false, 0.).expect("a guess crosses");
                let dos = h.hear(now, from, msg);
                host_did(&mut h, dos, now, &mut ids, &mut plays[0], &mut wire);
            }
        }
        assert_eq!(h.stage, Stage::End, "the game ends");
        assert_eq!(h.done.len(), 10);
        for (to, msg) in std::mem::take(&mut wire) {
            for (i, g) in gs.iter_mut().enumerate().filter(|(i, _)| to.is_none_or(|t| t == *i as u64 + 1)) {
                let msg = jam::quiz_through(&msg, true, offsets[i] as f64).unwrap();
                g.as_mut().unwrap().hear(now - offsets[i], msg);
            }
        }
        // The host was right each time two seconds in: 100 + 900 * 13 / 15 = 880.
        let totals: Vec<u32> = h.players.iter().map(|p| p.total).collect();
        assert_eq!(totals[0], 10 * 880);
        // Cy's songs never played, and he still scored by the names a second after each round
        // began: 100 + 900 * 14 / 15 = 940.
        assert_eq!(totals[2], 10 * 940);
        // Bo heard each one 300 ms late by his own clock, and picked the first a second later,
        // which was right now and then.
        let bo = gs[0].as_ref().unwrap();
        let right = bo.done.iter().filter(|d| d.right).count() as u32;
        assert!(right > 0 && right < 10, "{right}");
        assert_eq!(totals[1], right * 940);
        for g in gs.iter().map(|g| g.as_ref().unwrap()) {
            assert_eq!((g.stage, g.done.len()), (Stage::End, 10));
            let mine = g.me().unwrap().total;
            assert_eq!(mine, totals[g.you as usize]);
            assert_eq!(g.done.iter().map(|d| d.points).sum::<u32>(), mine);
            // Every song with its name once the answer was out.
            assert!(g.done.iter().all(|d| d.song.title.starts_with("Song ")));
        }
        // Each of the three played each of the ten songs once.
        assert_eq!(ids, 3 * 10);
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

    /// A game of the pictures: the host Ada, and Bo, Cy and Dee. Cy is the guest whose screen
    /// the pictures show.
    struct Table {
        host: Host,
        cy: Guest,
        ids: u64,
    }
    impl Table {
        fn new() -> Self {
            let guests = [(1, "Bo".to_owned()), (2, "Cy".to_owned()), (3, "Dee".to_owned())];
            let (host, dos) = Host::new(5, "Late Night Drive".into(), shown_songs(), 4, 0, false, "Ada", &guests).unwrap();
            let start = dos.iter().find_map(|d| match d {
                Do::Send(Some(2), m @ QuizMsg::QuizStart { .. }) => Some(m.clone()),
                _ => None,
            });
            let (cy, _) = Guest::new(&jam::quiz_through(&start.unwrap(), true, 0.).unwrap(), "Ada", 0, false).unwrap();
            let mut t = Self { host, cy, ids: 0 };
            t.tell(dos, 0);
            t
        }
        /// What the host says reaches Cy.
        fn tell(&mut self, dos: Vec<Do>, now: u64) {
            for d in dos {
                if let Do::Send(None, m) = d {
                    let m = jam::quiz_through(&m, true, 0.).unwrap();
                    self.cy.hear(now, m);
                }
            }
        }
        /// The song of the round sounds on the host and on Cy, `failed` where it does not play
        /// on Cy. Gives when it sounded.
        fn sound(&mut self, failed: bool) -> u64 {
            let at = self.host.round.as_ref().unwrap().turn.at;
            let dos = self.host.tick(at, None);
            self.tell(dos, at);
            self.cy.tick(at, None);
            self.ids += 1;
            let id = self.ids;
            self.host.started(id);
            self.cy.started(id);
            let heard = at + 300;
            let dos = self.host.tick(heard, Some(&status(id, Phase::Playing, 0)));
            self.tell(dos, heard);
            let st = if failed { status(id, Phase::Failed("no".into()), 0) } else { status(id, Phase::Playing, 0) };
            self.cy.tick(heard, Some(&st));
            heard
        }
        /// `who` answers `ms` after the song sounded, right or not.
        fn pick(&mut self, who: u64, right: bool, at: u64) {
            let r = right_choice(&self.host);
            let c = if right { r } else { (r + 1 + who as usize % 3) % 4 };
            let dos = match who {
                HOST => self.host.answer(at, c),
                2 => {
                    let mut out = Vec::new();
                    for d in self.cy.answer(at, c) {
                        if let Do::Send(_, m) = d {
                            out.extend(self.host.hear(at, 2, jam::quiz_through(&m, false, 0.).unwrap()))
                        }
                    }
                    out
                }
                _ => {
                    let n = self.host.number() as u32;
                    self.host.hear(at, who, QuizMsg::QuizGuess { game: 5, n, choice: Some(c as u8), ms: at - self.heard() })
                }
            };
            self.tell(dos, at)
        }
        fn heard(&self) -> u64 {
            self.host.round.as_ref().unwrap().turn.heard.unwrap()
        }
        /// A whole round, the answers as `picks` says, and on to the next one. Gives the time
        /// the answer came out.
        fn round(&mut self, picks: &[(u64, bool, u64)]) -> u64 {
            let heard = self.sound(false);
            let mut now = heard;
            for &(who, right, ms) in picks {
                now = heard + ms;
                self.pick(who, right, now)
            }
            assert_eq!(self.host.stage, Stage::Reveal);
            now
        }
        fn next(&mut self, now: u64) {
            let dos = self.host.next(now);
            self.tell(dos, now)
        }
    }

    /// The first screen with the Jam, a guest's round with who has answered, the scores after an
    /// answer and at the end, as PNGs in `QUIZ_SHOTS`.
    #[test]
    #[ignore = "needs a GPU and QUIZ_SHOTS"]
    fn jamquiz_shots() {
        use rust_glass::{headless::Headless, input::Event as E};
        use std::fs;
        enum Screen {
            Lobby(Lobby),
            Party(Party, u64),
        }
        struct Shot {
            screen: Screen,
            glow: Option<ImageId>,
        }
        impl App for Shot {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let g = *self.glow.get_or_insert_with(|| glow(ctx));
                background(ctx, g, 0x8056fa);
                let area = ctx.screen.shrink(28.);
                let id = Id::new("jamquiz-shot");
                let layer = ctx.layer(id, Order::Content);
                let mut ui = Ui::new(ctx, layer, id, area);
                ui.spacing = 0.;
                page_title(&mut ui, tr("Song quiz"));
                ui.space(14.);
                let mut covers = Vec::new();
                match &self.screen {
                    Screen::Lobby(lobby) => quiz::start_shot(&mut ui, lobby),
                    Screen::Party(party, now) => {
                        screen(&mut ui, party, *now, &mut covers);
                    }
                }
                for (a, _) in covers {
                    ui.painter().gradient(a, cover_radius(a.width()), Color::hex(0x7a5cff), Color::hex(0x24194d), vec2(0.3, 1.));
                    ui.painter().icon(a.center(), a.width() * 0.36, Icon::Music, Color::white(0.7))
                }
            }
        }
        let lobby = || Lobby { players: vec!["Bo".into(), "Cy".into()], older: vec!["Dee".into()], songs: 24 };
        // Two rounds that went, and the third one.
        let played = || {
            let mut t = Table::new();
            let at = t.round(&[(1, true, 1_400), (HOST, true, 2_600), (2, false, 3_100), (3, true, 6_800)]);
            t.next(at + 1_000);
            let at = t.round(&[(2, true, 1_900), (HOST, false, 2_200), (1, true, 4_000), (3, false, 9_000)]);
            t.next(at + 1_000);
            t
        };
        // Ada and Bo have answered, Cy has not yet.
        let asking = || {
            let mut t = played();
            let heard = t.sound(false);
            t.pick(HOST, true, heard + 1_800);
            t.pick(1, false, heard + 2_500);
            (t, heard + 5_600)
        };
        // Cy has answered too, and waits for Dee.
        let waiting = || {
            let (mut t, now) = asking();
            t.pick(2, true, now);
            (t, now + 900)
        };
        // The round is on its way.
        let ready = played();
        let ready_now = ready.host.round.as_ref().unwrap().turn.at - 800;
        // Cy's song did not play.
        let mut failed = played();
        failed.sound(true);
        let failed_now = failed.host.round.as_ref().unwrap().turn.at + 4_300;
        // The answer of the third round, with the scores.
        let mut answer = played();
        let heard = answer.sound(false);
        for (who, right, ms) in [(HOST, true, 1_800), (1, false, 2_500), (2, true, 3_200), (3, true, 5_000)] {
            answer.pick(who, right, heard + ms)
        }
        let answer_now = heard + 5_000 + 1_800;
        // The end, from where the host stands too.
        let mut end = played();
        while end.host.stage != Stage::End {
            let n = end.host.number() as u64;
            let at = end.round(&[(HOST, n % 3 != 0, 2_000), (1, n % 2 == 0, 1_500), (2, true, 2_400 + n * 100), (3, n == 4, 7_000)]);
            end.next(at + 1_000);
        }
        let Table { host: end_host, cy: end_cy, .. } = end;
        let mut stopped = played();
        let dos = stopped.host.stop();
        stopped.tell(dos, 0);
        let (question, question_now) = asking();
        let (narrow, narrow_now) = asking();
        let (wait, wait_now) = waiting();
        // A round of finishing lyrics, where Cy is.
        let lyric = {
            let scores = ["Ada", "Bo", "Cy"].iter().enumerate().map(|(id, n)| Score { id: id as u64, name: (*n).into(), ..Default::default() }).collect();
            let start = QuizMsg::QuizStart { game: 7, rounds: 10, source: "Late Night Drive".into(), you: 2, scores, mode: Mode::Lyrics };
            let (mut g, _) = Guest::new(&start, "Ada", 0, false).unwrap();
            let choices = ["road", "night", "home", "light"].iter().map(|w| Choice { title: (*w).into(), artists: String::new() }).collect();
            let clue = Clue { title: "Paper Roads".into(), artists: "Ada Vale".into(), line: format!("Driving down the empty {}", quiz::BLANK), sung: Some(24_000) };
            let song = Track { uri: "spotify:track:x".into(), ..Default::default() };
            g.hear(0, QuizMsg::QuizRound { game: 7, n: 1, song, start: Cue::Ms(14_000), for_ms: 9_700, choices, at: 1_000, clue: Some(clue) });
            g.tick(1_000, None);
            g.started(5);
            g.tick(1_100, Some(&status(5, Phase::Playing, 0)));
            g
        };
        let shots: Vec<(&str, Screen, u32, u32)> = vec![
            ("lyrics", Screen::Party(Party::Guest(lyric), 1_100 + 3_800), 1100, 900),
            ("lobby", Screen::Lobby(lobby()), 1100, 760),
            ("lobby-narrow", Screen::Lobby(lobby()), 560, 980),
            ("question", Screen::Party(Party::Guest(question.cy), question_now), 1100, 760),
            ("question-narrow", Screen::Party(Party::Guest(narrow.cy), narrow_now), 560, 1300),
            ("waiting", Screen::Party(Party::Guest(wait.cy), wait_now), 1100, 760),
            ("ready", Screen::Party(Party::Guest(ready.cy), ready_now), 1100, 760),
            ("failed", Screen::Party(Party::Guest(failed.cy), failed_now), 1100, 760),
            ("host", Screen::Party(Party::Host(question.host), question_now), 1100, 760),
            ("scoreboard", Screen::Party(Party::Guest(answer.cy), answer_now), 1100, 760),
            ("end", Screen::Party(Party::Guest(end_cy), 0), 1100, 1500),
            ("end-host", Screen::Party(Party::Host(end_host), 0), 1100, 1500),
            ("stopped", Screen::Party(Party::Guest(stopped.cy), 0), 1100, 560),
        ];
        let out = PathBuf::from(std::env::var_os("QUIZ_SHOTS").expect("QUIZ_SHOTS"));
        fs::create_dir_all(&out).unwrap();
        let turkish = ["lobby", "question", "question-narrow", "scoreboard", "end", "failed", "stopped", "lyrics"];
        for (name, screen, w, h) in shots {
            let looks: Vec<(i18n::Language, String)> = [(i18n::Language::English, format!("jamquiz-{name}"))]
                .into_iter()
                .chain(turkish.contains(&name).then(|| (i18n::Language::Turkish, format!("jamquiz-{name}-tr"))))
                .collect();
            let mut app = Shot { screen, glow: None };
            for (language, file) in looks {
                i18n::set(language);
                css::set_skin(Skin::Glass);
                let mut host = Headless::new(w, h, 1.).unwrap();
                host.ctx.theme.dark = true;
                host.ctx.theme.accent = ACCENT;
                host.ctx.theme.body_size = 15.;
                crate::add_fonts(&mut host.ctx);
                Look::of(Skin::Glass, &Default::default()).apply(&mut host.ctx);
                css::apply_to_context(&mut host.ctx, ACCENT);
                app.glow = None;
                host.step(&mut app, 0.02, &[E::Focus(true)]);
                host.settle(&mut app, 0.6);
                image::RgbaImage::from_raw(w, h, host.pixels()).unwrap().save(out.join(format!("{file}.png"))).unwrap();
            }
        }
        i18n::set(i18n::Language::English);
    }
}
