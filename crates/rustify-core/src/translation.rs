//! Lyrics in the language of the app, line by line.
//!
//! Spotify shows the translations of Musixmatch only to some clients and countries, and sends
//! none here (`translationLanguages` stays empty), so a machine translates: the free endpoints of
//! Google Translate. Only the words of the lyrics go there. What came back is kept on disk for
//! each song and language, so a song is translated once.
//!
//! Lyrics already in the language of the app never go: [`language_of`] hears that here, from the
//! words, where whoever wrote them down did not say.

use crate::client::ApiClient;
use crate::error::SpotifyError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Google cuts a request off somewhere past 5000 letters; a long song goes in a few.
const BATCH: usize = 1800;
const AGENT: &str = "Mozilla/5.0";
/// Asked first. It answers each line on its own, so that no line gets the words of another.
const BY_LINE: &str = "https://clients5.google.com/translate_a/t";
/// Asked when the first does not answer. It translates the lines as one text.
const AS_TEXT: &str = "https://translate.googleapis.com/translate_a/single";
/// How long no translator is asked once both said they were asked too often.
const REST: Duration = Duration::from_secs(10 * 60);
/// When both translators last said so.
static TURNED_AWAY: Mutex<Option<Instant>> = Mutex::new(None);
/// Fewer letters than this say nothing sure of a language.
const FEW_LETTERS: usize = 40;

/// A translation of the lines of some lyrics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Translation {
    /// The language the lyrics are in, as the translator heard it ("en").
    pub from: String,
    /// The language the lines were translated to.
    #[serde(default)]
    pub to: String,
    /// One for each line of the lyrics. Empty where a line has no words.
    pub lines: Vec<String>,
}

impl Translation {
    /// The lyrics were in `lang` already, so there is nothing to show.
    pub fn is_in(&self, lang: &str) -> bool {
        same_language(Some(&self.from), lang)
    }
}

/// The language lyrics are translated to: that of the app.
pub fn target() -> String {
    crate::client::language_code().filter(|c| !c.is_empty()).unwrap_or_else(|| "en".into()).to_ascii_lowercase()
}

/// Whether a language tag ("pt-BR", "tr") is the language `lang`.
pub fn same_language(tag: Option<&str>, lang: &str) -> bool {
    tag.and_then(|t| t.split(['-', '_']).next()).is_some_and(|t| !t.is_empty() && t.eq_ignore_ascii_case(lang))
}

/// A line that says something, and not just ♪.
fn has_words(line: &str) -> bool {
    line.chars().any(char::is_alphanumeric)
}

/// The language the words of these lines are in, when they say it surely: in two letters for the
/// languages of the app ("tr"), in three for the others ("aze"). Nothing goes over the network.
pub fn language_of<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let text = lines.into_iter().filter(|l| has_words(l)).map(str::trim).collect::<Vec<_>>().join("\n");
    if text.chars().filter(|c| c.is_alphabetic()).count() < FEW_LETTERS {
        return None;
    }
    let info = whatlang::detect(&text).filter(whatlang::Info::is_reliable)?;
    use whatlang::Lang;
    let code = match info.lang() {
        Lang::Eng => "en",
        Lang::Tur => "tr",
        Lang::Rus => "ru",
        Lang::Pol => "pl",
        Lang::Deu => "de",
        Lang::Spa => "es",
        Lang::Ind => "id",
        Lang::Fra => "fr",
        other => other.code(),
    };
    Some(code.into())
}

/// The translators said they were asked too often, and are left alone for a while.
pub fn is_busy(e: &SpotifyError) -> bool {
    matches!(e, SpotifyError::Status { status: 429, .. })
}

fn busy() -> SpotifyError {
    SpotifyError::Status { status: 429, body: "the translators were asked too often".into() }
}

/// Whether the translators may be asked at `now`, when both turned Fourify away at `since`.
fn rested(since: Option<Instant>, now: Instant) -> bool {
    since.is_none_or(|t| now.saturating_duration_since(t) >= REST)
}

/// The language most of the letters were heard in. `heard` has a language and the letters of a line
/// in it, for each line.
fn most_heard(heard: &[(String, usize)]) -> String {
    let mut sums: Vec<(&str, usize)> = Vec::new();
    for (lang, letters) in heard.iter().filter(|(l, _)| !l.is_empty()) {
        match sums.iter_mut().find(|(l, _)| l == lang) {
            Some((_, n)) => *n += letters,
            None => sums.push((lang, *letters)),
        }
    }
    // The first one heard wins a tie.
    let most = sums.iter().map(|(_, n)| *n).max().unwrap_or(0);
    sums.iter().find(|(_, n)| *n == most).map_or_else(String::new, |(l, _)| l.to_string())
}

/// Says whether a translation on disk was made of these very lines. The same on every build,
/// unlike the hasher of std.
fn fingerprint(lines: &[String]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for line in lines {
        for b in line.bytes().chain([0]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

#[derive(Serialize, Deserialize)]
struct Kept {
    of: u64,
    #[serde(flatten)]
    translation: Translation,
}

fn dir() -> PathBuf {
    crate::user_data::data_dir().join("cache").join("translations")
}

fn file(dir: &Path, uri: &str, lang: &str) -> PathBuf {
    let name: String = uri.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let lang: String = lang.chars().filter(char::is_ascii_alphanumeric).collect();
    dir.join(format!("{name}.{lang}.json"))
}

fn kept(path: &Path, of: u64) -> Option<Translation> {
    let kept: Kept = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (kept.of == of).then_some(kept.translation)
}

fn keep(path: &Path, of: u64, translation: &Translation) {
    let Some(parent) = path.parent() else { return };
    let Ok(bytes) = serde_json::to_vec(&Kept { of, translation: translation.clone() }) else { return };
    let tmp = path.with_extension("json.part");
    if std::fs::create_dir_all(parent).is_ok() && std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Translates `lines`, the lyrics of `uri`, to `lang`, or takes what was translated before. While
/// the translators rest, says [`is_busy`] at once.
pub async fn translate(api: &ApiClient, uri: &str, lines: &[String], lang: &str) -> Result<Translation, SpotifyError> {
    let (of, path) = (fingerprint(lines), file(&dir(), uri, lang));
    if let Some(t) = kept(&path, of) {
        return Ok(t);
    }
    if !rested(*TURNED_AWAY.lock().unwrap_or_else(|e| e.into_inner()), Instant::now()) {
        return Err(busy());
    }
    let said: Vec<usize> = (0..lines.len()).filter(|&i| has_words(&lines[i])).collect();
    let out = match by_line(api, lines, &said, lang).await {
        Ok(out) => out,
        Err(first) => match as_text(api, lines, &said, lang).await {
            Ok(out) => out,
            Err(second) if is_busy(&first) && is_busy(&second) => {
                *TURNED_AWAY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                return Err(busy());
            }
            Err(second) => return Err(second),
        },
    };
    if !said.is_empty() {
        keep(&path, of, &out)
    }
    Ok(out)
}

fn query_failed(e: impl ToString) -> SpotifyError {
    SpotifyError::Status { status: 0, body: e.to_string() }
}

fn answered_else() -> SpotifyError {
    SpotifyError::Status { status: 200, body: "the translator answered something else".into() }
}

/// One `q` for each line said, and one answer for each, with the language it was heard in.
async fn by_line(api: &ApiClient, lines: &[String], said: &[usize], lang: &str) -> Result<Translation, SpotifyError> {
    let mut out = Translation { from: String::new(), to: lang.into(), lines: vec![String::new(); lines.len()] };
    let mut heard = Vec::new();
    for batch in batches(lines, said) {
        let mut query = vec![("client", "dict-chrome-ex"), ("sl", "auto"), ("tl", lang)];
        query.extend(batch.iter().map(|&i| ("q", lines[i].trim())));
        let url = reqwest::Url::parse_with_params(BY_LINE, query).map_err(query_failed)?;
        let bytes = api.get_public_bytes(url.as_str(), &[("User-Agent", AGENT)]).await?;
        let v: Value = serde_json::from_slice(&bytes)?;
        let got = parse_lines(&v, batch.len()).ok_or_else(answered_else)?;
        for (&i, (words, from)) in batch.iter().zip(got) {
            heard.push((from, lines[i].chars().filter(|c| c.is_alphabetic()).count()));
            out.lines[i] = words
        }
    }
    out.from = most_heard(&heard);
    Ok(out)
}

/// The lines joined by line breaks, which the answer says again where it can.
async fn as_text(api: &ApiClient, lines: &[String], said: &[usize], lang: &str) -> Result<Translation, SpotifyError> {
    let mut out = Translation { from: String::new(), to: lang.into(), lines: vec![String::new(); lines.len()] };
    for batch in batches(lines, said) {
        let text = batch.iter().map(|&i| lines[i].trim()).collect::<Vec<_>>().join("\n");
        let query = [("client", "gtx"), ("sl", "auto"), ("tl", lang), ("dt", "t"), ("q", text.as_str())];
        let url = reqwest::Url::parse_with_params(AS_TEXT, query).map_err(query_failed)?;
        let bytes = api.get_public_bytes(url.as_str(), &[("User-Agent", AGENT)]).await?;
        let v: Value = serde_json::from_slice(&bytes)?;
        let (from, got) = parse(&v, batch.len()).ok_or_else(answered_else)?;
        if out.from.is_empty() {
            out.from = from
        }
        for (&i, words) in batch.iter().zip(got) {
            out.lines[i] = words
        }
    }
    Ok(out)
}

/// The answer to `count` lines asked one by one: a translation and the language heard for each.
/// It is a list of pairs while the language is left to the translator, of words alone otherwise.
fn parse_lines(v: &Value, count: usize) -> Option<Vec<(String, String)>> {
    let answers = v.as_array().filter(|a| a.len() == count)?;
    answers
        .iter()
        .map(|a| match a {
            Value::String(words) => Some((words.trim().to_string(), String::new())),
            Value::Array(pair) => {
                let words = pair.first()?.as_str()?.trim().to_string();
                Some((words, pair.get(1).and_then(Value::as_str).unwrap_or_default().to_string()))
            }
            _ => None,
        })
        .collect()
}

/// The lines with words, in groups that each fit in one request.
fn batches(lines: &[String], said: &[usize]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut size = 0;
    for &i in said {
        let n = lines[i].trim().chars().count() + 1;
        match out.last_mut() {
            Some(last) if size + n <= BATCH => last.push(i),
            _ => {
                out.push(vec![i]);
                size = 0
            }
        }
        size += n
    }
    out
}

/// The language Google heard and `count` lines from its answer to lines joined by line breaks.
/// It answers in sentences, each with the words it was given, which say where a line ends even
/// when the translation of it lost its break.
fn parse(v: &Value, count: usize) -> Option<(String, Vec<String>)> {
    let from = v.get(2).and_then(Value::as_str).unwrap_or_default().to_string();
    let mut lines = vec![String::new()];
    for part in v.get(0)?.as_array()? {
        let (Some(said), Some(given)) = (part.get(0).and_then(Value::as_str), part.get(1).and_then(Value::as_str)) else { continue };
        let breaks = given.matches('\n').count();
        let pieces: Vec<&str> = said.split('\n').collect();
        if pieces.len() == breaks + 1 {
            for (k, piece) in pieces.into_iter().enumerate() {
                if k > 0 {
                    lines.push(String::new())
                }
                lines.last_mut().unwrap().push_str(piece)
            }
        } else {
            lines.last_mut().unwrap().push_str(&said.replace('\n', " "));
            lines.extend(std::iter::repeat_n(String::new(), breaks))
        }
    }
    let mut lines: Vec<String> = lines.into_iter().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    lines.resize(count, String::new());
    Some((from, lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn each_line_gets_its_own_translation() {
        // A line of two sentences, two lines in one sentence, and a break the translation lost.
        let v = json!([
            [
                ["Merhaba. ", "Hello. ", null, null, 10],
                ["Nasılsın?\n", "How are you?\n", null, null, 10],
                ["Gel\nburaya\n", "Come\nhere\n", null, null, 10],
                ["Gitme şimdi", "Don't go\nnow", null, null, 10],
                [null, null, "Merhaba"]
            ],
            null,
            "en"
        ]);
        let (from, lines) = parse(&v, 5).unwrap();
        assert_eq!(from, "en");
        assert_eq!(lines, strings(&["Merhaba. Nasılsın?", "Gel", "buraya", "Gitme şimdi", ""]));
    }

    #[test]
    fn long_lyrics_go_in_parts_and_lines_without_words_stay_out() {
        let long = "la ".repeat(500);
        let lines = strings(&[&long, "♪", "", &long, "Short", &long]);
        let said: Vec<usize> = (0..lines.len()).filter(|&i| has_words(&lines[i])).collect();
        assert_eq!(said, [0, 3, 4, 5]);
        let parts = batches(&lines, &said);
        assert_eq!(parts, [vec![0], vec![3, 4], vec![5]]);
        assert!(parts.iter().all(|p| p.iter().map(|&i| lines[i].trim().chars().count() + 1).sum::<usize>() <= BATCH));
    }

    #[test]
    fn a_translation_is_kept_for_the_lines_it_was_made_of() {
        let dir = std::env::temp_dir().join(format!("fourify-translations-{}", std::process::id()));
        let path = file(&dir, "spotify:track:abc", "tr");
        assert!(path.ends_with("spotify_track_abc.tr.json"));
        let lines = strings(&["Hello", "World"]);
        let t = Translation { from: "en".into(), to: "tr".into(), lines: strings(&["Merhaba", "Dünya"]) };
        keep(&path, fingerprint(&lines), &t);
        assert_eq!(kept(&path, fingerprint(&lines)), Some(t));
        // Other lyrics of the same song, from LRCLIB say, are translated anew.
        assert_eq!(kept(&path, fingerprint(&strings(&["Hello", "World!"]))), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_line_is_answered_on_its_own() {
        let v = json!([["Bu gece yalnız yürüyorum ", "en"], ["gümüş ayın altında", "en"], ["Gel buraya", "tr"]]);
        let lines = parse_lines(&v, 3).unwrap();
        assert_eq!(lines[0], ("Bu gece yalnız yürüyorum".into(), "en".into()));
        assert_eq!(lines[2], ("Gel buraya".into(), "tr".into()));
        assert_eq!(parse_lines(&v, 2), None, "an answer for another number of lines would shift them");
        // With the language given, the answer has the words alone.
        assert_eq!(parse_lines(&json!(["Merhaba", "Dünya"]), 2).unwrap()[1], ("Dünya".into(), String::new()));
        assert_eq!(parse_lines(&json!([["Merhaba", "en"], 7]), 2), None);
        assert_eq!(parse_lines(&json!({"error": "nope"}), 1), None);
    }

    #[test]
    fn the_language_of_most_letters_is_the_language_of_the_song() {
        let heard = |h: &[(&str, usize)]| most_heard(&h.iter().map(|(l, n)| (l.to_string(), *n)).collect::<Vec<_>>());
        assert_eq!(heard(&[("en", 20), ("tr", 12), ("tr", 12), ("en", 2)]), "tr");
        assert_eq!(heard(&[("en", 10), ("tr", 10)]), "en", "the first one heard wins a tie");
        assert_eq!(heard(&[("", 40), ("es", 3)]), "es", "a line heard in no language says nothing");
        assert_eq!(heard(&[]), "");
    }

    #[test]
    fn the_language_is_heard_from_the_words() {
        let turkish = ["Bu akşam eve erken dönmek istiyorum", "♪", "Yağmur yağarken pencereden dışarı bakıyorum", "Kahvemi içip kitabımı okuyacağım", "Yarın sabah hep birlikte denize gideceğiz"];
        assert_eq!(language_of(turkish).as_deref(), Some("tr"));
        let english = ["I want to go home early tonight", "I am looking out of the window while it rains", "I will drink my coffee and read my book", "Tomorrow morning we are going to the sea"];
        assert_eq!(language_of(english).as_deref(), Some("en"));
        assert_eq!(language_of(["Oh oh oh", "Yeah", "♪"]), None, "too few letters to say");
        assert_eq!(language_of([]), None);
    }

    #[test]
    fn the_translators_rest_once_they_turned_fourify_away() {
        let now = Instant::now();
        assert!(rested(None, now));
        assert!(!rested(Some(now), now));
        assert!(!rested(Some(now), now + Duration::from_secs(9 * 60)));
        assert!(rested(Some(now), now + REST));
        assert!(!rested(Some(now + Duration::from_secs(5)), now), "a clock that went back does not end the rest");
        assert!(is_busy(&busy()));
        assert!(!is_busy(&SpotifyError::Status { status: 500, body: String::new() }));
    }

    /// Sends only the made-up lines below. Leaves the translations on disk alone.
    #[tokio::test]
    #[ignore = "asks Google Translate over the network"]
    async fn made_up_lines_are_translated_one_by_one() {
        let lines = strings(&["I walk alone tonight", "♪", "under the silver moon", "and I don't know why I keep on thinking of you"]);
        let said: Vec<usize> = (0..lines.len()).filter(|&i| has_words(&lines[i])).collect();
        let t = by_line(&ApiClient::new("unused"), &lines, &said, "tr").await.unwrap();
        println!("{t:?}");
        assert_eq!((t.from.as_str(), t.to.as_str(), t.lines.len()), ("en", "tr", 4));
        assert!(t.lines[1].is_empty(), "♪ is not asked");
        assert!([0, 2, 3].iter().all(|&i| !t.lines[i].is_empty() && t.lines[i] != lines[i]), "{:?}", t.lines);
    }

    #[test]
    fn languages_are_compared_without_their_region() {
        assert!(same_language(Some("tr"), "tr"));
        assert!(same_language(Some("pt-BR"), "pt"));
        assert!(same_language(Some("EN"), "en"));
        assert!(!same_language(Some("en"), "tr"));
        assert!(!same_language(None, "tr"));
        assert!(!same_language(Some(""), "tr"));
        assert!(Translation { from: "tr".into(), ..Default::default() }.is_in("tr"));
    }
}
