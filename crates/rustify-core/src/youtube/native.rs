//! The audio address of a YouTube track, asked of YouTube directly, without yt-dlp.
//!
//! yt-dlp is a Python program and Android has no Python. The `visionos` client of YouTube gives
//! HLS audio without a JavaScript runtime and without the wait of an ad, as [`super::ytdlp`]
//! notes. The player answer names a master playlist (`streamingData.hlsManifestUrl`) whose
//! audio groups hold an audio-only media playlist: the AAC-LC one is the same kind of playlist
//! yt-dlp gives the desktop, and [`super::hls`] reads it as it is.
//!
//! The constants below are the `visionos` client as yt-dlp knows it. If YouTube changes them,
//! every Fourify asks with the old ones; a new Fourify brings the new ones. On the desktop
//! yt-dlp still resolves the address and updates itself.

use super::ytdlp::Source;
use crate::error::SpotifyError;
use crate::proxy::ProxySettings;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

const API: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
const CLIENT_NAME: &str = "VISIONOS";
const CLIENT_VERSION: &str = "1.02";
/// The client number YouTube's web client passes as `X-Youtube-Client-Name`.
const CLIENT_NUMBER: &str = "101";
const ORIGIN: &str = "https://www.youtube.com";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const DEVICE_MAKE: &str = "Apple";
const DEVICE_MODEL: &str = "RealityDevice17,1";
const OS_NAME: &str = "visionOS";
const OS_VERSION: &str = "26.5.23O471";
const TIMEOUT: Duration = Duration::from_secs(20);

static CLIENT: Mutex<Option<(ProxySettings, reqwest::Client)>> = Mutex::new(None);

/// One client per proxy setting, so requests share their connections.
fn client() -> Result<reqwest::Client, SpotifyError> {
    let proxy = crate::proxy::current();
    let mut slot = CLIENT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((settings, client)) = slot.as_ref() {
        if *settings == proxy {
            return Ok(client.clone());
        }
    }
    let client = proxy.client_builder().user_agent(USER_AGENT).timeout(TIMEOUT).build()?;
    *slot = Some((proxy, client.clone()));
    Ok(client)
}

fn other(message: impl Into<String>) -> SpotifyError {
    SpotifyError::Io(std::io::Error::other(message.into()))
}

/// What the player answer says: the master playlist and the length of the track.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    manifest: String,
    duration_ms: u64,
}

fn read_answer(answer: &Value) -> Result<Answer, SpotifyError> {
    let play = &answer["playabilityStatus"];
    let status = play["status"].as_str().unwrap_or("");
    if status != "OK" {
        let reason = play["reason"].as_str().map(str::trim).filter(|r| !r.is_empty()).unwrap_or("Video unavailable");
        // The same words `ytdlp::failure` treats as gone, so the queue goes on past the song.
        let gone = ["unavailable", "private", "removed", "not available", "terminated", "blocked", "Sign in to confirm your age"];
        if gone.iter().any(|g| reason.contains(g)) {
            return Err(SpotifyError::Status { status: 403, body: format!("YouTube: {reason}") });
        }
        return Err(other(format!("YouTube: {reason}")));
    }
    let manifest = answer["streamingData"]["hlsManifestUrl"]
        .as_str()
        .filter(|u| u.starts_with("https://"))
        .ok_or_else(|| other("YouTube offered no audio stream that Fourify can play"))?
        .to_string();
    let seconds = match &answer["videoDetails"]["lengthSeconds"] {
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    };
    let duration_ms = seconds
        .filter(|s| s.is_finite() && *s > 0. && *s < 86_400.)
        .map_or(0, |s| (s * 1000.).round() as u64);
    Ok(Answer { manifest, duration_ms })
}

/// The attributes of an `#EXT-X-…` tag, quoted values kept whole (a CODECS list has commas).
fn attributes(line: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < line.len() {
        while i < line.len() && (bytes[i] == b',' || bytes[i] == b' ') {
            i += 1;
        }
        let key_start = i;
        while i < line.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= line.len() || bytes[i] != b'=' {
            while i < line.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        let key = line[key_start..i].trim();
        i += 1;
        let value = if i < line.len() && bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < line.len() && bytes[i] != b'"' {
                i += 1;
            }
            let value = &line[start..i];
            if i < line.len() {
                i += 1;
            }
            value
        } else {
            let start = i;
            while i < line.len() && bytes[i] != b',' {
                i += 1;
            }
            line[start..i].trim()
        };
        out.push((key, value));
    }
    out
}

fn attribute<'a>(attrs: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// The audio-only playlist of a master playlist, given by `url`.
///
/// A media playlist (one with `#EXTINF`) is already what plays and is returned as it is. In a
/// master playlist the audio groups are the `#EXT-X-MEDIA` lines; the one a variant names for
/// its `mp4a.40.2` (AAC-LC) audio is taken, else the best one a variant names, else the group
/// with the highest number (234 is AAC-LC, 233 HE-AAC).
fn choose_audio(url: &str, text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.first().copied() != Some("#EXTM3U") {
        return None;
    }
    if lines.iter().any(|l| l.starts_with("#EXTINF")) {
        return Some(url.to_string());
    }
    let mut groups: Vec<(&str, &str)> = Vec::new();
    for line in &lines {
        let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") else { continue };
        let attrs = attributes(rest);
        if attribute(&attrs, "TYPE") != Some("AUDIO") {
            continue;
        }
        let (Some(group), Some(uri)) = (attribute(&attrs, "GROUP-ID"), attribute(&attrs, "URI")) else { continue };
        if !uri.starts_with("https://") || groups.iter().any(|(g, _)| *g == group) {
            continue;
        }
        groups.push((group, uri));
    }
    if groups.is_empty() {
        return None;
    }
    let uri_of = |group: &str| groups.iter().find(|(g, _)| *g == group).map(|(_, u)| *u);
    let mut best: Option<((u8, u64), &str)> = None;
    for line in &lines {
        let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let attrs = attributes(rest);
        let Some(group) = attribute(&attrs, "AUDIO").filter(|g| uri_of(g).is_some()) else { continue };
        let rate = attribute(&attrs, "BANDWIDTH").and_then(|b| b.parse::<u64>().ok()).unwrap_or(0);
        let codecs = attribute(&attrs, "CODECS").unwrap_or("");
        let rank = if codecs.split(',').any(|c| c.trim() == "mp4a.40.2") {
            2
        } else if codecs.split(',').any(|c| c.trim().starts_with("mp4a")) {
            1
        } else {
            0
        };
        let score = (rank, rate);
        if rank > 0 && best.is_none_or(|(b, _)| score > b) {
            best = Some((score, group));
        }
    }
    if let Some((_, group)) = best {
        return uri_of(group).map(str::to_string);
    }
    let number = |g: &str| g.parse::<u64>().unwrap_or(0);
    groups.iter().max_by_key(|(g, _)| number(g)).map(|(_, u)| (*u).to_string())
}

/// The text at `url` with the client's headers.
async fn text(url: &str) -> Result<String, SpotifyError> {
    let response = client()?.get(url).send().await?;
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(SpotifyError::Status { status, body: body.chars().take(300).collect() });
    }
    Ok(body)
}

/// The audio of the track with this video id, asked of YouTube's `visionos` client.
pub async fn resolve(id: &str) -> Result<Source, SpotifyError> {
    if !super::valid_video_id(id) {
        return Err(other("not a YouTube video id"));
    }
    let (hl, gl) = super::innertube::locale();
    let body = json!({
        "videoId": id,
        "context": { "client": {
            "clientName": CLIENT_NAME,
            "clientVersion": CLIENT_VERSION,
            "deviceMake": DEVICE_MAKE,
            "deviceModel": DEVICE_MODEL,
            "osName": OS_NAME,
            "osVersion": OS_VERSION,
            "userAgent": USER_AGENT,
            "hl": hl,
            "gl": gl,
        } },
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let response = client()?
        .post(API)
        .header("Origin", ORIGIN)
        .header("X-Youtube-Client-Name", CLIENT_NUMBER)
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
        .json(&body)
        .send()
        .await?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await?;
    if !(200..300).contains(&status) {
        return Err(SpotifyError::Status { status, body: String::from_utf8_lossy(&bytes).chars().take(300).collect() });
    }
    let answer: Value = serde_json::from_slice(&bytes)?;
    let Answer { manifest, duration_ms } = read_answer(&answer)?;
    let master = text(&manifest).await?;
    let audio = choose_audio(&manifest, &master).ok_or_else(|| other("YouTube: audio stream not found"))?;
    let headers = vec![("User-Agent".to_string(), USER_AGENT.to_string())];
    Ok(Source { url: audio, headers, duration_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_names_the_master_playlist_and_the_length() {
        let ok = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": { "hlsManifestUrl": "https://manifest.googlevideo.com/api/manifest/hls_variant/id/x/index.m3u8" },
            "videoDetails": { "lengthSeconds": "213" },
        });
        let answer = read_answer(&ok).unwrap();
        assert!(answer.manifest.ends_with("index.m3u8"));
        assert_eq!(answer.duration_ms, 213_000);
        let numeric = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": { "hlsManifestUrl": "https://manifest.googlevideo.com/x" },
            "videoDetails": { "lengthSeconds": 100.5 },
        });
        assert_eq!(read_answer(&numeric).unwrap().duration_ms, 100_500);
        let no_length = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": { "hlsManifestUrl": "https://manifest.googlevideo.com/x" },
            "videoDetails": {},
        });
        assert_eq!(read_answer(&no_length).unwrap().duration_ms, 0);
    }

    #[test]
    fn a_song_youtube_does_not_play_is_refused() {
        let gone = json!({ "playabilityStatus": { "status": "UNPLAYABLE", "reason": "Video unavailable" } });
        assert!(matches!(&read_answer(&gone).unwrap_err(), SpotifyError::Status { status: 403, body } if body == "YouTube: Video unavailable"));
        let bot = json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you're not a bot" } });
        assert_eq!(read_answer(&bot).unwrap_err().to_string(), "io error: YouTube: Sign in to confirm you're not a bot");
        let bare = json!({ "playabilityStatus": { "status": "OK" } });
        assert!(read_answer(&bare).is_err(), "no audio stream");
        let plain = json!({ "playabilityStatus": { "status": "OK" }, "streamingData": { "hlsManifestUrl": "http://not-https" } });
        assert!(read_answer(&plain).is_err(), "not HTTPS");
    }

    const MASTER: &str = r#"#EXTM3U
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MEDIA:URI="https://manifest.googlevideo.com/low.m3u8",TYPE=AUDIO,GROUP-ID="233",NAME="Default",DEFAULT=YES
#EXT-X-MEDIA:URI="https://manifest.googlevideo.com/high.m3u8",TYPE=AUDIO,GROUP-ID="234",NAME="Default",DEFAULT=YES
#EXT-X-MEDIA:URI="https://manifest.googlevideo.com/en.vtt",TYPE=SUBTITLES,GROUP-ID="vtt",LANGUAGE="en"
#EXT-X-STREAM-INF:BANDWIDTH=300694,CODECS="avc1.4D4015,mp4a.40.5",AUDIO="233"
https://manifest.googlevideo.com/v240.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1248435,CODECS="avc1.4D401F,mp4a.40.2",AUDIO="234"
https://manifest.googlevideo.com/v720.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4688074,CODECS="avc1.640028,mp4a.40.2",AUDIO="234"
https://manifest.googlevideo.com/v1080.m3u8
"#;

    #[test]
    fn the_aac_rendition_of_a_master_playlist_is_the_audio() {
        assert_eq!(choose_audio("https://manifest.googlevideo.com/master.m3u8", MASTER).as_deref(), Some("https://manifest.googlevideo.com/high.m3u8"));
        // AAC-LC (mp4a.40.2) wins even on a slower variant than HE-AAC (mp4a.40.5).
        let lc_slower = r#"#EXTM3U
#EXT-X-MEDIA:URI="https://x/low.m3u8",TYPE=AUDIO,GROUP-ID="233"
#EXT-X-MEDIA:URI="https://x/high.m3u8",TYPE=AUDIO,GROUP-ID="234"
#EXT-X-STREAM-INF:BANDWIDTH=9000000,CODECS="avc1.1,mp4a.40.5",AUDIO="233"
https://x/v1
#EXT-X-STREAM-INF:BANDWIDTH=100000,CODECS="avc1.1,mp4a.40.2",AUDIO="234"
https://x/v2
"#;
        assert_eq!(choose_audio("https://x/master.m3u8", lc_slower).as_deref(), Some("https://x/high.m3u8"));
        // The highest bandwidth wins when both variants have AAC-LC.
        let both_lc = lc_slower.replace("mp4a.40.5", "mp4a.40.2");
        assert_eq!(choose_audio("https://x/master.m3u8", &both_lc).as_deref(), Some("https://x/low.m3u8"));
        // A variant naming an unknown group is skipped, and with no variant to tell, the highest
        // group number wins (234 over 233).
        let alone = MASTER.replace("AUDIO=\"233\"", "AUDIO=\"999\"").replace("AUDIO=\"234\"", "AUDIO=\"999\"");
        assert_eq!(choose_audio("https://x/master.m3u8", &alone).as_deref(), Some("https://manifest.googlevideo.com/high.m3u8"));
    }

    #[test]
    fn a_media_playlist_is_the_audio_itself() {
        let media = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:7\n#EXTINF:5.24,\nhttps://rr1.googlevideo.com/seg0\n#EXT-X-ENDLIST\n";
        assert_eq!(choose_audio("https://manifest.googlevideo.com/audio.m3u8", media).as_deref(), Some("https://manifest.googlevideo.com/audio.m3u8"));
        // A media playlist's own segments are checked by `hls::segments` (HTTPS only).
        for bad in ["", "<html>", "#EXTM3U\n", "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1.1\"\nhttps://x/v\n"] {
            assert_eq!(choose_audio("https://x/m.m3u8", bad), None, "{bad:?}");
        }
        // An audio group that is not HTTPS is not taken.
        let insecure = "#EXTM3U\n#EXT-X-MEDIA:URI=\"http://insecure/a.m3u8\",TYPE=AUDIO,GROUP-ID=\"234\"\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"mp4a.40.2\",AUDIO=\"234\"\nhttps://x/v\n";
        assert_eq!(choose_audio("https://x/m.m3u8", insecure), None);
    }

    #[test]
    fn attributes_keep_quoted_commas() {
        let attrs = attributes("BANDWIDTH=64000,CODECS=\"avc1.4D4015,mp4a.40.2\",AUDIO=\"234\",RESOLUTION=426x240");
        assert_eq!(attribute(&attrs, "BANDWIDTH"), Some("64000"));
        assert_eq!(attribute(&attrs, "CODECS"), Some("avc1.4D4015,mp4a.40.2"));
        assert_eq!(attribute(&attrs, "AUDIO"), Some("234"));
        assert_eq!(attribute(&attrs, "NOPE"), None);
    }

    /// Asks YouTube for the audio of a song and takes its first segment, all for real.
    /// `cargo test -p rustify-core --lib a_track_gets_its_audio -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn a_track_gets_its_audio_from_youtube_itself() {
        let source = resolve("dQw4w9WgXcQ").await.unwrap();
        eprintln!("audio at {} ({} ms)", source.url, source.duration_ms);
        assert!(source.url.starts_with("https://"));
        assert!((source.duration_ms as i64 - 213_000).abs() < 3000, "{}", source.duration_ms);
        let api = crate::client::ApiClient::new("unused");
        let segments = super::super::hls::segments(&api, &source.url, &source.headers).await.unwrap();
        eprintln!("{} segments", segments.len());
        assert!(segments.len() > 10);
        let first = super::super::hls::segment(&api, &segments[0], &source.headers).await.unwrap();
        let body = super::super::hls::strip_id3(&first);
        assert!(super::super::hls::is_adts(body), "first bytes {:?}", &body[..body.len().min(8)]);
    }
}
