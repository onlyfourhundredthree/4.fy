//! What went wrong: the last errors for the debug info, in words that give nobody away.
use crate::model::friendly;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// So many errors are remembered.
const KEPT: usize = 8;

struct Seen {
    cause: String,
    at: Instant,
    times: u32,
}

static LAST: Mutex<VecDeque<Seen>> = Mutex::new(VecDeque::new());

/// What to tell the listener of the error `e`, which is remembered for the debug info.
pub fn told(e: &str) -> &'static str {
    remember(&mut LAST.lock().unwrap_or_else(PoisonError::into_inner), cause(e));
    friendly(e)
}

fn remember(last: &mut VecDeque<Seen>, cause: String) {
    let times = last.iter().position(|s| s.cause == cause).and_then(|i| last.remove(i)).map_or(1, |s| s.times + 1);
    last.push_front(Seen { cause, at: Instant::now(), times });
    last.truncate(KEPT)
}

/// The last errors, the newest first.
pub fn last() -> Vec<String> {
    let last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    last.iter().map(|s| format!("{} ({}, {} min ago)", s.cause, if s.times == 1 { "once".into() } else { format!("{} times", s.times) }, s.at.elapsed().as_secs() / 60)).collect()
}

/// Parts of the app's own error texts that say where it went wrong.
const PLACES: [&str; 11] = [
    "clienttoken", "playplay", "PlayPlay", "xmeta", "storage-resolve", "no CDN URL", "no supported audio format", "no playable Ogg format", "yt-dlp", "YouTube", "range request",
];

/// The kind of an error and the server it is about. The error itself may hold ids, paths and what a
/// server sent, so nothing else of it is taken.
pub fn cause(e: &str) -> String {
    let place = PLACES.iter().find(|p| e.contains(**p)).map_or(String::new(), |p| format!(", {p}"));
    if let Some(status) = e.split_once("http status ").map(|(_, s)| s.chars().take_while(char::is_ascii_digit).collect::<String>()) {
        return format!("status {status}{place}");
    }
    if e.contains("http error") {
        let kind = ["error sending request", "error decoding response body", "request or response body error"].into_iter().find(|k| e.contains(k)).unwrap_or("no connection");
        return format!("{kind}, {}", server(e));
    }
    let kind = [
        ("no access token", "no access token"),
        ("token refresh failed", "token refresh failed"),
        ("json error", "an answer that is no JSON"),
        ("unknown GraphQL query", "unknown query"),
        ("local file", "a local file"),
        ("Decode error", "the audio could not be decoded"),
        ("Audio output error", "the audio output"),
        ("cannot be played", "no audio for the song"),
        ("cache entry", "the cached audio"),
        ("io error", "input or output"),
    ];
    let kind = kind.into_iter().find(|(said, _)| e.contains(said)).map_or("something else", |(_, kind)| kind);
    format!("{kind}{place}")
}

/// The host of the address in `e` and the first part of the path, if it is a server that every
/// Fourify talks to.
fn server(e: &str) -> String {
    let Some((_, url)) = e.split_once("https://") else { return "no address".into() };
    let end = url.find([')', ' ', '?', '"']).unwrap_or(url.len());
    let (host, path) = url[..end].split_once('/').unwrap_or((&url[..end], ""));
    let known = [".spotify.com", ".scdn.co", ".spotifycdn.com", ".googlevideo.com", "music.youtube.com", "lrclib.net", "github.com", "jam.4cord.com"];
    if !known.iter().any(|k| host.ends_with(k)) || host.contains(['@', ':']) {
        return "another server".into();
    }
    if !host.ends_with(".spotify.com") {
        return host.into();
    }
    let first = path.split('/').next().unwrap_or_default();
    format!("{host}/{first}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cause_names_the_server_but_no_song_and_nobody() {
        for (e, said) in [
            (
                "Playback error: http error: error sending request for url (https://spclient.wg.spotify.com/playplay/v1/key/0a1b2c?token=secret)",
                "error sending request, spclient.wg.spotify.com/playplay",
            ),
            ("http error: error sending request for url (https://audio-fa.scdn.co/audio/0a1b2c?secret)", "error sending request, audio-fa.scdn.co"),
            ("http error: error sending request for url (http://toji:secret@home.example/)", "error sending request, no address"),
            ("http error: error sending request for url (https://toji@home.example/a)", "error sending request, another server"),
            ("Playback error: http status 403: {\"user\":\"toji\"}", "status 403"),
            ("http status 200: clienttoken: no granted field", "status 200, clienttoken"),
            ("json error: expected value at line 1 column 1", "an answer that is no JSON"),
            ("Decode error: local file /home/toji/Secret.flac: not found", "a local file"),
            ("Decode error: end of stream", "the audio could not be decoded"),
            ("io error: yt-dlp: secret", "input or output, yt-dlp"),
            ("secret", "something else"),
        ] {
            assert_eq!(cause(e), said, "{e}");
        }
    }

    #[test]
    fn an_error_counts_up_and_only_a_few_are_kept() {
        let mut last = VecDeque::new();
        for i in 0..20 {
            remember(&mut last, format!("error {i}"));
            remember(&mut last, "again".into());
        }
        assert_eq!(last.len(), KEPT);
        assert_eq!((last[0].cause.as_str(), last[0].times), ("again", 20));
        assert_eq!((last[1].cause.as_str(), last[1].times), ("error 19", 1));
    }

    #[test]
    fn only_a_missing_connection_is_blamed_on_the_connection() {
        let connection = friendly("Playback error: http error: error sending request for url (https://spclient.wg.spotify.com/x)");
        assert!(connection.contains("Check connection"), "{connection}");
        for other in ["json error: expected value", "Decode error: end of stream", "http status 404: Not Found", "io error: engine", "io error: yt-dlp: no", "unknown GraphQL query: x", "Playback error: this track cannot be played"] {
            let said = friendly(other);
            assert!(!said.to_lowercase().contains("connect") && !said.is_empty(), "{other}: {said}");
        }
    }
}
