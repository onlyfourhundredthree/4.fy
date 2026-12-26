//! The HLS audio of YouTube: a playlist of segments of about seven seconds. Each one is "packed
//! audio", an ID3 tag with its time in front of ADTS frames of AAC. Without the tags the segments
//! join into one ADTS stream.

use crate::client::ApiClient;
use crate::error::SpotifyError;
use std::time::Duration;

const MAX_SEGMENTS: usize = 4096;
const TRIES: u32 = 3;

fn other(message: impl Into<String>) -> SpotifyError {
    SpotifyError::Io(std::io::Error::other(message.into()))
}

fn pairs(headers: &[(String, String)]) -> Vec<(&str, &str)> {
    headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

/// What a playlist lists.
#[derive(Debug, PartialEq, Eq)]
enum Playlist {
    Segments(Vec<String>),
    /// A choice of streams, best first.
    Variants(Vec<String>),
}

fn parse(text: &str, base: &reqwest::Url) -> Result<Playlist, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.next() != Some("#EXTM3U") {
        return Err("not an HLS playlist".into());
    }
    let mut segments = Vec::new();
    let mut variants: Vec<(u64, String)> = Vec::new();
    let mut bandwidth = None;
    for line in lines {
        if let Some(tag) = line.strip_prefix('#') {
            if let Some(key) = tag.strip_prefix("EXT-X-KEY:") {
                if !key.split(',').any(|a| a == "METHOD=NONE") {
                    return Err("the stream is encrypted".into());
                }
            } else if tag.starts_with("EXT-X-MAP") || tag.starts_with("EXT-X-BYTERANGE") {
                return Err("the stream is not packed audio".into());
            } else if let Some(attributes) = tag.strip_prefix("EXT-X-STREAM-INF:") {
                let rate = attributes.split(',').find_map(|a| a.strip_prefix("BANDWIDTH=")).and_then(|b| b.parse().ok());
                bandwidth = Some(rate.unwrap_or(0));
            }
            continue;
        }
        let url = base.join(line).map_err(|e| format!("segment address: {e}"))?;
        if url.scheme() != "https" {
            return Err("the stream is not on HTTPS".into());
        }
        match bandwidth.take() {
            Some(rate) => variants.push((rate, url.into())),
            None => segments.push(url.into()),
        }
        if segments.len() + variants.len() > MAX_SEGMENTS {
            return Err("the playlist is too long".into());
        }
    }
    if !variants.is_empty() {
        variants.sort_by(|a, b| b.0.cmp(&a.0));
        return Ok(Playlist::Variants(variants.into_iter().map(|(_, url)| url).collect()));
    }
    if segments.is_empty() {
        return Err("the playlist is empty".into());
    }
    Ok(Playlist::Segments(segments))
}

/// The addresses of the segments, in order.
pub async fn segments(api: &ApiClient, url: &str, headers: &[(String, String)]) -> Result<Vec<String>, SpotifyError> {
    let mut url = url.to_string();
    // A list of streams leads to the list of segments.
    for _ in 0..2 {
        let text = fetch(api, &url, headers).await?;
        let base = reqwest::Url::parse(&url).map_err(|e| other(format!("playlist address: {e}")))?;
        match parse(&String::from_utf8_lossy(&text), &base).map_err(|e| other(format!("YouTube: {e}")))? {
            Playlist::Segments(segments) => return Ok(segments),
            Playlist::Variants(variants) => url = variants[0].clone(),
        }
    }
    Err(other("YouTube: the playlist leads nowhere"))
}

/// One segment, asked for again after a network error.
pub async fn segment(api: &ApiClient, url: &str, headers: &[(String, String)]) -> Result<Vec<u8>, SpotifyError> {
    fetch(api, url, headers).await
}

async fn fetch(api: &ApiClient, url: &str, headers: &[(String, String)]) -> Result<Vec<u8>, SpotifyError> {
    let headers = pairs(headers);
    let mut tries = 0;
    loop {
        tries += 1;
        match api.get_public_bytes(url, &headers).await {
            Ok(data) => return Ok(data),
            // Neither of these gets better by asking again.
            Err(e @ SpotifyError::Status { status: 400..=499, .. }) => return Err(e),
            Err(e) if tries >= TRIES => return Err(e),
            Err(_) => tokio::time::sleep(Duration::from_millis(400 * tries as u64)).await,
        }
    }
}

/// The audio of a segment, without the ID3 tags in front of it.
pub fn strip_id3(mut data: &[u8]) -> &[u8] {
    while data.len() >= 10 && data.starts_with(b"ID3") {
        let size = data[6..10].iter().fold(0usize, |n, &b| (n << 7) | (b & 0x7f) as usize);
        let footer = if data[5] & 0x10 != 0 { 10 } else { 0 };
        let end = 10 + size + footer;
        if end > data.len() {
            return &[];
        }
        data = &data[end..];
    }
    data
}

/// Whether `data` starts with the ADTS frame of MPEG-4 AAC without a checksum, the only kind the
/// decoder reads.
pub fn is_adts(data: &[u8]) -> bool {
    data.len() >= 7 && data[0] == 0xff && data[1] == 0xf1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> reqwest::Url {
        reqwest::Url::parse("https://manifest.googlevideo.com/api/manifest/hls_playlist/id/x/index.m3u8").unwrap()
    }

    #[test]
    fn segments_of_a_media_playlist() {
        let text = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:7\n#EXTINF:6.966,\nhttps://rr1.googlevideo.com/videoplayback/sq/0/file/seg.ts\n#EXTINF:6.966,\nsq/1/file/seg.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(
            parse(text, &base()).unwrap(),
            Playlist::Segments(vec![
                "https://rr1.googlevideo.com/videoplayback/sq/0/file/seg.ts".into(),
                "https://manifest.googlevideo.com/api/manifest/hls_playlist/id/x/sq/1/file/seg.ts".into(),
            ])
        );
    }

    #[test]
    fn the_best_stream_of_a_master_playlist() {
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.5\"\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=140000,CODECS=\"mp4a.40.2\"\nhigh.m3u8\n";
        let Playlist::Variants(v) = parse(text, &base()).unwrap() else { panic!() };
        assert!(v[0].ends_with("/high.m3u8") && v[1].ends_with("/low.m3u8"));
    }

    #[test]
    fn playlists_that_cannot_be_played() {
        for text in [
            "",
            "<html>",
            "#EXTM3U\n",
            "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:6,\na.ts\n",
            "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6,\na.m4s\n",
            "#EXTM3U\n#EXTINF:6,\nhttp://plain.example/a.ts\n",
        ] {
            assert!(parse(text, &base()).is_err(), "{text:?}");
        }
        assert!(parse("#EXTM3U\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:6,\na.ts\n", &base()).is_ok());
    }

    fn id3(body: &[u8], footer: bool) -> Vec<u8> {
        let n = body.len() as u32;
        let size = [(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127];
        let flags = if footer { 0x10 } else { 0 };
        let mut tag = [b"ID3\x04\x00".as_slice(), &[flags], &size, body].concat();
        if footer {
            tag.extend_from_slice(b"3DI\x04\x00\x10\0\0\0\0");
        }
        tag
    }

    #[test]
    fn tags_in_front_of_the_audio_are_dropped() {
        let adts = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc, 1, 2, 3];
        let priv_frame = vec![7u8; 300];
        let segment = [id3(&priv_frame, false), id3(b"x", true), adts.to_vec()].concat();
        assert_eq!(strip_id3(&segment), adts);
        assert!(is_adts(strip_id3(&segment)));
        assert_eq!(strip_id3(&adts), adts);
        // A tag that claims more than there is leaves nothing.
        assert!(strip_id3(&id3(&priv_frame, false)[..100]).is_empty());
        assert!(!is_adts(b"OggS\0\0\0") && !is_adts(&[0xff, 0xf9, 0, 0, 0, 0, 0]));
    }
}
