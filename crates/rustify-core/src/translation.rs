//! Lyrics in the language of the app, line by line.
//!
//! Spotify shows the translations of Musixmatch only to some clients and countries, and sends
//! none here (`translationLanguages` stays empty), so a machine translates: the free endpoint of
//! Google Translate that the web page of it uses. Only the words of the lyrics go there. What came
//! back is kept on disk for each song and language, so a song is translated once.

use crate::client::ApiClient;
use crate::error::SpotifyError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Google cuts a request off somewhere past 5000 letters; a long song goes in a few.
const BATCH: usize = 1800;
const AGENT: &str = "Mozilla/5.0";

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

/// Translates `lines`, the lyrics of `uri`, to `lang`, or takes what was translated before.
pub async fn translate(api: &ApiClient, uri: &str, lines: &[String], lang: &str) -> Result<Translation, SpotifyError> {
    let (of, path) = (fingerprint(lines), file(&dir(), uri, lang));
    if let Some(t) = kept(&path, of) {
        return Ok(t);
    }
    let said: Vec<usize> = (0..lines.len()).filter(|&i| has_words(&lines[i])).collect();
    let mut out = Translation { from: String::new(), to: lang.into(), lines: vec![String::new(); lines.len()] };
    for batch in batches(lines, &said) {
        let text = batch.iter().map(|&i| lines[i].trim()).collect::<Vec<_>>().join("\n");
        let query = [("client", "gtx"), ("sl", "auto"), ("tl", lang), ("dt", "t"), ("q", text.as_str())];
        let url = reqwest::Url::parse_with_params("https://translate.googleapis.com/translate_a/single", query)
            .map_err(|e| SpotifyError::Status { status: 0, body: e.to_string() })?;
        let bytes = api.get_public_bytes(url.as_str(), &[("User-Agent", AGENT)]).await?;
        let v: Value = serde_json::from_slice(&bytes)?;
        let (from, got) = parse(&v, batch.len()).ok_or_else(|| SpotifyError::Status { status: 200, body: "the translator answered something else".into() })?;
        if out.from.is_empty() {
            out.from = from
        }
        for (&i, words) in batch.iter().zip(got) {
            out.lines[i] = words
        }
    }
    if !said.is_empty() {
        keep(&path, of, &out)
    }
    Ok(out)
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
