//! When every word of a line is sung, and how it moves meanwhile.
use super::*;
use rust_glass::{
    geometry::lerp,
    paint::{Lit, Sung},
    text::TextLayout,
};

/// From here on a word is held, and its letters move one after the other.
const HELD: u64 = 750;
/// A held letter settles this long after it was sung.
const SETTLE: u64 = 700;
/// How fast a word lights up where that happens at once.
const RISE: u64 = 140;
/// Lines without word timings are not stretched beyond this.
const LONGEST: u64 = 5400;

/// A word, or a cue in languages without spaces.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
    pub from: u64,
    pub until: u64,
    /// First byte and time of its syllables.
    cues: Vec<(usize, u64)>,
    letters: usize,
}
impl Word {
    fn held(&self) -> bool {
        let time = self.until - self.from;
        self.letters >= 3 && time >= HELD && time >= 90 * self.letters as u64
    }
}

/// How long line `n` lasts. A line's own end can pass the next line, when two are sung at once.
pub fn interval(l: &lyrics::Lyrics, n: usize, duration: u64) -> u64 {
    let x = &l.lines[n];
    let next = l.lines[n + 1..]
        .iter()
        .map(|p| p.start_ms)
        .find(|ms| *ms > x.start_ms)
        .unwrap_or(duration);
    x.end_ms
        .filter(|ms| *ms > x.start_ms)
        .unwrap_or(next)
        .saturating_sub(x.start_ms)
        .max(1)
}
/// Chinese and Japanese are written without spaces. There every letter stands on its own.
fn dense(c: char) -> bool {
    c.is_alphanumeric() && matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff66}'..='\u{ff9f}' | '\u{20000}'..)
}
/// The words of a line that lasts `length`. Without timings they share it by their length.
pub fn words(line: &lyrics::LyricLine, length: u64) -> Vec<Word> {
    let text = &line.words;
    let begins = |at: usize| text[..at].chars().next_back().is_none_or(char::is_whitespace);
    let mut out: Vec<Word> = Vec::new();
    let word = |start, from| Word { start, end: 0, from, until: 0, cues: vec![(start, from)], letters: 0 };
    let mut last = line.start_ms + length;
    if line.syllables.is_empty() {
        let sung = (length as f32 * 0.9).min(LONGEST as f32);
        let all = text.chars().count().max(1) as f32;
        last = line.start_ms + sung as u64;
        let mut last = ' ';
        for (n, (at, c)) in text.char_indices().enumerate() {
            let before = std::mem::replace(&mut last, c);
            if !c.is_whitespace() && (begins(at) || dense(c) || dense(before) && c.is_alphanumeric()) {
                out.push(word(at, line.start_ms + (sung * n as f32 / all) as u64))
            }
        }
    } else {
        // Japanese and Chinese have no spaces, so there every cue counts.
        let spaced = text.trim().contains(char::is_whitespace);
        for c in &line.syllables {
            match out.last_mut() {
                Some(w) if spaced && !begins(c.start) => w.cues.push((c.start, c.start_ms)),
                _ => out.push(word(c.start, c.start_ms)),
            }
        }
    }
    for i in 0..out.len() {
        let (next, limit) = out.get(i + 1).map_or((text.len(), last), |w| (w.start, w.from));
        let w = &mut out[i];
        w.end = w.start + text[w.start..next].trim_end().len();
        w.letters = text[w.start..w.end].chars().filter(|c| c.is_alphanumeric()).count();
        let cue = w.cues.last().map_or(w.from, |c| c.1);
        // Without an end the word may be followed by a pause that is not part of it.
        let guess = cue + 500 + 350 * w.letters as u64;
        let end = line.syllables.iter().find(|s| s.start_ms == cue).and_then(|s| s.end_ms).filter(|e| *e > cue);
        w.until = if line.syllables.is_empty() { limit } else { end.unwrap_or(guess).min(limit) }.max(cue + 1)
    }
    out
}
/// How long this look lasts. 0 while something moves, nothing once all of it is over.
pub fn rest(words: &[Word], now: u64) -> Option<u64> {
    let over = |w: &Word| w.until + if w.held() { SETTLE } else { 0 };
    if words.iter().any(|w| w.from <= now && now < over(w)) {
        return Some(0);
    }
    words.iter().find(|w| w.from > now).map(|w| w.from - now)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}
/// Where the light has come within a word, from 0 to 1, going through its syllables.
fn progress(w: &Word, now: u64, place: impl Fn(usize) -> f32) -> f32 {
    let n = w.cues.partition_point(|c| c.1 <= now);
    let Some(&(at, from)) = n.checked_sub(1).and_then(|n| w.cues.get(n)) else { return 0. };
    let (next, until) = w.cues.get(n).copied().unwrap_or((w.end, w.until));
    let t = (now - from) as f32 / until.saturating_sub(from).max(1) as f32;
    lerp(place(at), place(next), t.min(1.))
}
/// When the light gets to `x`, the reverse of [`progress`].
fn moment(w: &Word, x: f32, place: impl Fn(usize) -> f32) -> f32 {
    for (n, &(at, from)) in w.cues.iter().enumerate() {
        let (next, until) = w.cues.get(n + 1).copied().unwrap_or((w.end, w.until));
        let (a, b) = (place(at), place(next));
        if x <= b || n + 1 == w.cues.len() {
            return lerp(from as f32, until as f32, ((x - a) / (b - a).max(1e-3)).clamp(0., 1.));
        }
    }
    w.until as f32
}
/// How the parts of a line look at `now`, by the byte they begin with.
/// `whole` lights words at once instead of from one end to the other.
pub fn looks(words: &[Word], text: &str, l: &TextLayout, now: u64, rtl: bool, whole: bool) -> Vec<(usize, Sung)> {
    let mut out = Vec::with_capacity(words.len() + 8);
    let em = l.font_size;
    for w in words {
        let held = w.held() && !whole;
        if now < w.from || now >= w.until + if held { SETTLE } else { 0 } {
            let lit = Lit::Part(if now < w.from { 0. } else { 1. });
            out.push((w.start, Sung { lit, ..Default::default() }));
            continue;
        }
        let Some((left, right)) = l.span(w.start, w.end) else { continue };
        let width = (right - left).max(1.);
        // Part of the word that lies before a byte, in the direction it is read.
        let place = |at: usize| {
            let part = if at <= w.start { None } else { l.span(w.start, at) };
            part.map_or(0., |(a, b)| (b - a) / width)
        };
        let since = (now - w.from) as f32;
        let time = (w.until - w.from) as f32;
        let lit = if now >= w.until {
            Lit::Part(1.)
        } else if whole {
            Lit::Part(since / RISE as f32)
        } else {
            let soft = (width * 0.1).clamp(em * 0.1, em * 0.45);
            let on = progress(w, now, place) * (width + 2. * soft) - soft;
            if rtl { Lit::Edge { at: right - on, soft: -soft } } else { Lit::Edge { at: left + on, soft } }
        };
        if !held {
            // Words that fly by would only tremble.
            let up = (since / time * std::f32::consts::PI).sin().max(0.) * (time / 260.).min(1.);
            out.push((w.start, Sung { lit, lift: 0.1 * up, grow: 0.018 * up, center: (left + right) * 0.5 }));
            continue;
        }
        for (at, c) in text[w.start..w.end].char_indices() {
            let at = w.start + at;
            let Some((a, b)) = l.span(at, at + c.len_utf8()) else { continue };
            let center = (a + b) * 0.5;
            let x = if rtl { right - center } else { center - left } / width;
            let t = moment(w, x, place);
            let rise = smooth((now as f32 - (t - 180.).max(w.from as f32)) / 260.);
            let up = rise * (1. - smooth((now as f32 - t - 120.) / (SETTLE as f32 - 120.)));
            out.push((at, Sung { lit, lift: 0.12 * up, grow: 0.03 * up, center }))
        }
    }
    out
}
/// The entry of [`looks`] a byte belongs to.
pub fn look_of(looks: &[(usize, Sung)], byte: usize) -> Sung {
    looks[..looks.partition_point(|l| l.0 <= byte)].last().or(looks.first()).map_or(Sung::default(), |l| l.1)
}

/// What the view shows one below the other: a line, or dots while nobody sings.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub line: Option<usize>,
    pub from: u64,
    pub until: u64,
    pub words: Vec<Word>,
    /// Other lines sung at the same time: a second voice or backing vocals.
    pub also: Vec<(usize, Vec<Word>)>,
}
/// A line of notes stands for music without words.
pub fn silent(words: &str) -> bool {
    !words.chars().any(|c| !c.is_whitespace() && !matches!(c, '♪' | '♫' | '♩' | '♬' | '•' | '·'))
}
/// A shorter overlap than this is just rounding between one line and the next.
const OVERLAP: u64 = 120;
pub fn rows(l: &lyrics::Lyrics, duration: u64) -> Vec<Row> {
    if l.sync_type == "UNSYNCED" {
        return (0..l.lines.len())
            .map(|i| Row {
                line: Some(i),
                from: l.lines[i].start_ms,
                until: l.lines[i].start_ms + interval(l, i, duration),
                words: Vec::new(),
                also: Vec::new(),
            })
            .collect();
    }
    let mut out: Vec<Row> = Vec::with_capacity(l.lines.len() + 4);
    let mut end = 0;
    let n = l.lines.len();
    let mut i = 0;
    while i < n {
        let x = &l.lines[i];
        if silent(&x.words) {
            let until = l.lines.get(i + 1).map_or(duration, |n| n.start_ms);
            // Joins the pause before a line of notes with what that stands for.
            let from = if until.saturating_sub(end) < 9000 { end.max(out.last().map_or(0, |r| r.from)) } else { x.start_ms };
            let guessed = i > 0 && !silent(&l.lines[i - 1].words) && l.lines[i - 1].syllables.is_empty();
            let least = if out.is_empty() { 2000 } else if guessed { 6000 } else { 3000 };
            if until.saturating_sub(from) >= least && !out.last().is_some_and(|r| r.line.is_none()) {
                out.push(Row { line: None, from, until, words: Vec::new(), also: Vec::new() })
            } else if let Some(r) = out.last_mut().filter(|r| r.line.is_none()) {
                r.until = r.until.max(until)
            }
            end = end.max(until);
            i += 1;
            continue;
        }
        let start = x.start_ms;
        let mut group_end = start + interval(l, i, duration);
        let mut next = i + 1;
        while next < n {
            let y = &l.lines[next];
            if silent(&y.words) {
                break;
            }
            let y_end = y.start_ms + interval(l, next, duration);
            // A shared start or a real overlap is another voice, not the next line.
            if y.start_ms < group_end && group_end - y.start_ms >= OVERLAP {
                group_end = group_end.max(y_end);
                next += 1;
            } else {
                break;
            }
        }
        // Where a line without timings ends is only a guess.
        let guessed = i > 0 && !silent(&l.lines[i - 1].words) && l.lines[i - 1].syllables.is_empty();
        let least = if out.is_empty() { 2000 } else if guessed { 6000 } else { 3000 };
        if start.saturating_sub(end) >= least && !out.last().is_some_and(|r| r.line.is_none()) {
            out.push(Row { line: None, from: end, until: start, words: Vec::new(), also: Vec::new() })
        }
        let primary = words(x, interval(l, i, duration));
        let mut last_end = primary.last().map_or(start, |w| w.until);
        let mut also = Vec::with_capacity(next - i - 1);
        for k in i + 1..next {
            let y = &l.lines[k];
            let w = words(y, interval(l, k, duration));
            last_end = last_end.max(w.last().map_or(y.start_ms, |z| z.until));
            also.push((k, w));
        }
        let following = l.lines.get(next).map_or(duration, |z| z.start_ms);
        out.push(Row { line: Some(i), from: start, until: group_end.min(following.max(start)), words: primary, also });
        end = end.max(last_end);
        i = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: usize, start_ms: u64, end_ms: Option<u64>) -> lyrics::Syllable {
        lyrics::Syllable { start, start_ms, end_ms }
    }
    fn line(words: &str, start_ms: u64, syllables: Vec<lyrics::Syllable>) -> lyrics::LyricLine {
        lyrics::LyricLine { start_ms, words: words.into(), syllables, ..Default::default() }
    }
    fn times(w: &[Word]) -> Vec<(usize, usize, u64, u64)> {
        w.iter().map(|w| (w.start, w.end, w.from, w.until)).collect()
    }

    #[test]
    fn interval_uses_server_end_and_bounds() {
        let mut l = lyrics::Lyrics::default();
        for start_ms in [0, 900, 2300] {
            l.lines.push(line("", start_ms, vec![]))
        }
        l.lines[0].end_ms = Some(500);
        assert_eq!(interval(&l, 0, 5000), 500);
        assert_eq!(interval(&l, 1, 5000), 1400);
        assert_eq!(interval(&l, 2, 5000), 2700);
    }
    #[test]
    fn syllables_join_into_words_and_pauses_stay_out() {
        let l = line("uh-uh да ну", 1000, vec![cue(0, 1000, None), cue(3, 1200, None), cue(6, 1500, None), cue(11, 9000, Some(9300))]);
        let w = words(&l, 12_000);
        // Two letters are not held for the seven seconds until the next word.
        assert_eq!(times(&w), [(0, 5, 1000, 1500), (6, 10, 1500, 2700), (11, 15, 9000, 9300)]);
        assert_eq!(w[0].cues, [(0, 1000), (3, 1200)]);
        let kanji = line("夜に駆ける", 0, vec![cue(0, 0, None), cue(3, 300, None), cue(6, 600, None)]);
        assert_eq!(words(&kanji, 3000).len(), 3, "no spaces, so every cue is a word");
    }
    #[test]
    fn words_without_timings_share_the_line() {
        let w = words(&line("ab cdef gh", 1000, vec![]), 2000);
        assert_eq!(times(&w), [(0, 2, 1000, 1540), (3, 7, 1540, 2440), (8, 10, 2440, 2800)]);
        assert_eq!(words(&line("a b", 0, vec![]), 60_000).last().unwrap().until, LONGEST);
        assert!(words(&line("", 0, vec![]), 100).is_empty());
        let w = words(&line("春が、来た yes", 0, vec![]), 2000);
        assert_eq!(w.iter().map(|w| w.start).collect::<Vec<_>>(), [0, 3, 9, 12, 16], "a letter each, commas stay with them");
    }
    #[test]
    fn it_repaints_only_while_something_moves() {
        let l = line("one twooo", 1000, vec![cue(0, 1000, Some(1300)), cue(4, 2000, Some(3000))]);
        let w = words(&l, 4000);
        assert!(!w[0].held() && w[1].held());
        assert_eq!(rest(&w, 400), Some(600));
        assert_eq!(rest(&w, 1100), Some(0));
        assert_eq!(rest(&w, 1500), Some(500));
        assert_eq!(rest(&w, 3200), Some(0), "held letters still settle");
        assert_eq!(rest(&w, 3700), None);
    }
    #[test]
    fn the_light_goes_through_syllables_and_back() {
        let w = Word { start: 0, end: 10, from: 0, until: 1000, cues: vec![(0, 0), (4, 800)], letters: 10 };
        let place = |at: usize| at as f32 / 10.;
        assert!((progress(&w, 400, place) - 0.2).abs() < 1e-3);
        assert!((progress(&w, 900, place) - 0.7).abs() < 1e-3);
        for x in [0.1, 0.4, 0.55, 1.] {
            let t = moment(&w, x, place);
            assert!((progress(&w, t as u64, place) - x).abs() < 0.01, "{x}")
        }
    }
    #[test]
    fn dots_stand_for_music_without_words() {
        let l = lyrics::Lyrics {
            lines: vec![
                line("one", 5000, vec![cue(0, 5000, Some(5400))]),
                line("two", 6000, vec![cue(0, 6000, Some(6400))]),
                line("♪", 8000, vec![]),
                line("three", 20_000, vec![cue(0, 20_000, Some(20_500))]),
                line("four", 30_000, vec![]),
            ],
            ..Default::default()
        };
        let r: Vec<_> = rows(&l, 40_000).into_iter().map(|r| (r.line, r.from, r.until)).collect();
        assert_eq!(r, [(None, 0, 5000), (Some(0), 5000, 6000), (Some(1), 6000, 8000), (None, 8000, 20_000), (Some(3), 20_000, 30_000), (None, 20_500, 30_000), (Some(4), 30_000, 40_000)]);
        let unsynced = lyrics::Lyrics { sync_type: "UNSYNCED".into(), ..l };
        assert_eq!(rows(&unsynced, 40_000).len(), 5);
    }
    #[test]
    fn overlapping_lines_share_a_row() {
        let mut l = lyrics::Lyrics { sync_type: "LINE_SYNCED".into(), ..Default::default() };
        l.lines.push(lyrics::LyricLine { end_ms: Some(15_000), ..line("I will follow the river", 10_000, vec![]) });
        l.lines.push(lyrics::LyricLine { end_ms: Some(16_500), ..line("Follow the river home", 12_500, vec![]) });
        l.lines.push(lyrics::LyricLine { end_ms: Some(19_000), ..line("Next line", 17_000, vec![]) });
        let r = rows(&l, 30_000);
        assert_eq!(r.len(), 3);
        assert_eq!((r[0].line, r[0].from, r[0].until), (None, 0, 10_000));
        assert_eq!((r[1].line, r[1].from, r[1].until), (Some(0), 10_000, 16_500));
        assert_eq!(r[1].also.len(), 1);
        assert_eq!(r[1].also[0].0, 1);
        assert_eq!(r[1].words.last().unwrap().until, 14_500);
        assert_eq!((r[2].line, r[2].from, r[2].until), (Some(2), 17_000, 19_000));
        // Two lines with the same timestamp are two voices of one row too.
        let mut same = lyrics::Lyrics { sync_type: "LINE_SYNCED".into(), ..Default::default() };
        same.lines.push(line("Lead", 1000, vec![]));
        same.lines.push(line("Oh", 1000, vec![]));
        same.lines.push(line("Next", 4000, vec![]));
        let r = rows(&same, 8000);
        assert_eq!((r.len(), r[0].line, r[0].also.len(), r[0].until), (2, Some(0), 1, 4000));
        assert_eq!(r[0].words[0].until, 3700);
    }
}
