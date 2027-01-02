//! The web API of music.youtube.com ("InnerTube", client `WEB_REMIX`), as the site uses it
//! without an account: search, the home page, the charts, albums and playlists.
//!
//! Its answers are the layout of the site, not data. The parsers below take what they know and
//! skip the rest, so a changed shelf costs that shelf, not the page.

use super::{track_uri, valid_video_id, Kind};
use crate::catalog::{AlbumPage, AlbumRef, ArtistRef, Card, EntityKind, HomeData, HomeSection, ImageSet, ImageSource, PlaylistPage, Track};
use crate::error::SpotifyError;
use crate::proxy::ProxySettings;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

const API: &str = "https://music.youtube.com/youtubei/v1/";
pub const CLIENT_VERSION: &str = "1.20261201.01.00";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
/// Search results of songs only.
const SONGS: &str = "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ==";
/// Search results of videos only. What people upload is not among the songs, however it sounds.
const VIDEOS: &str = "EgWKAQIQAWoQEAMQBBAJEAoQBRAREBAQFQ==";
/// What the site asks `next` for when a song starts its radio.
const RADIO: &str = "wAEB";
/// Pages of a playlist after the first, a hundred tracks each.
const MAX_PAGES: usize = 20;
/// The size Google's image server is asked for. It scales any picture to it.
const ART: u32 = 544;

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
    let client = proxy.client_builder().user_agent(USER_AGENT).timeout(Duration::from_secs(20)).build()?;
    *slot = Some((proxy, client.clone()));
    Ok(client)
}

pub(super) fn locale() -> (String, String) {
    let hl = crate::client::language_code().unwrap_or_else(|| "en".into());
    let gl = crate::client::region_code().unwrap_or_else(|| "US".into());
    (hl, gl)
}

async fn call(endpoint: &str, mut body: Value) -> Result<Value, SpotifyError> {
    let (hl, gl) = locale();
    body["context"] = json!({ "client": { "clientName": "WEB_REMIX", "clientVersion": CLIENT_VERSION, "hl": hl, "gl": gl } });
    let response = client()?
        .post(format!("{API}{endpoint}?prettyPrint=false"))
        .header("Content-Type", "application/json")
        .header("Origin", "https://music.youtube.com")
        .header("X-Youtube-Client-Name", "67")
        .header("X-Youtube-Client-Version", CLIENT_VERSION)
        .json(&body)
        .send()
        .await?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await?;
    if !(200..300).contains(&status) {
        return Err(SpotifyError::Status { status, body: String::from_utf8_lossy(&bytes).chars().take(300).collect() });
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// Songs for `query`, then videos.
pub async fn search(query: &str) -> Result<Vec<Track>, SpotifyError> {
    let (songs, videos) = tokio::join!(
        call("search", json!({ "query": query, "params": SONGS })),
        call("search", json!({ "query": query, "params": VIDEOS })),
    );
    let found = |answer: Result<Value, SpotifyError>| answer.map(|a| search_tracks(&a)).unwrap_or_default();
    let tracks = match (songs, videos) {
        (Err(e), Err(_)) => return Err(e),
        // Either is worth showing without the other.
        (songs, videos) => merge(query, found(songs), found(videos)),
    };
    super::remember(&tracks);
    Ok(tracks)
}

/// The videos after the songs, each once. Whatever is called what was typed comes first, as one
/// who types a whole title wants that one.
fn merge(query: &str, songs: Vec<Track>, videos: Vec<Track>) -> Vec<Track> {
    let mut all = songs;
    for video in videos {
        if !all.iter().any(|t| t.uri == video.uri) {
            all.push(video)
        }
    }
    let wanted = words(query);
    if !wanted.is_empty() {
        // Stable: the order of YouTube stays among the rest.
        all.sort_by_key(|t| words(&t.title) != wanted);
    }
    all
}

/// The words of a title as one would type them, also on a keyboard without Turkish letters: small
/// letters, no punctuation, and "bugün" as "bugun".
fn words(s: &str) -> String {
    let plain: String = s
        .to_lowercase()
        .chars()
        // What is left of the dot of İ.
        .filter(|&c| c != '\u{307}')
        .map(|c| match c {
            'ı' | 'î' => 'i',
            'ü' | 'û' => 'u',
            'ö' => 'o',
            'ç' => 'c',
            'ş' => 's',
            'ğ' => 'g',
            'â' => 'a',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A track by its URI: as a page showed it before, or as the site's player has it.
pub async fn track(uri: &str) -> Result<Track, SpotifyError> {
    if let Some(track) = super::known_track(uri) {
        return Ok(track);
    }
    let id = super::video_id(uri).ok_or_else(|| SpotifyError::Status { status: 400, body: format!("not a YouTube Music track: {uri}") })?;
    let answer = call("next", json!({ "videoId": id, "isAudioOnly": true })).await?;
    let track = watch_track(&answer, id).ok_or_else(|| unknown("track"))?;
    super::remember(std::slice::from_ref(&track));
    Ok(track)
}

/// The home page and the playlists of the charts.
pub async fn home() -> Result<HomeData, SpotifyError> {
    let (_, gl) = locale();
    let (home, charts) = tokio::join!(
        call("browse", json!({ "browseId": "FEmusic_home" })),
        call("browse", json!({ "browseId": "FEmusic_charts", "formData": { "selectedValues": [gl] } })),
    );
    let mut sections = shelves(&home?);
    // The charts are a page of their own on the site. Without them a home page of an unknown
    // listener has little on it.
    if let Ok(charts) = charts {
        sections.extend(shelves(&charts));
    }
    if sections.is_empty() {
        return Err(SpotifyError::Status { status: 200, body: "YouTube Music sent an empty home page".into() });
    }
    Ok(HomeData { greeting: String::new(), chips: Vec::new(), sections })
}

pub async fn album(uri: &str) -> Result<AlbumPage, SpotifyError> {
    let id = browse_id(uri, Kind::Album)?;
    let answer = call("browse", json!({ "browseId": id })).await?;
    let page = album_page(uri, &answer).ok_or_else(|| unknown("album"))?;
    super::remember(&page.tracks);
    Ok(page)
}

pub async fn playlist(uri: &str) -> Result<PlaylistPage, SpotifyError> {
    let id = browse_id(uri, Kind::Playlist)?;
    let answer = call("browse", json!({ "browseId": id })).await?;
    let (mut page, mut next) = playlist_page(uri, &answer).ok_or_else(|| unknown("playlist"))?;
    for _ in 0..MAX_PAGES {
        let Some(token) = next.take() else { break };
        // A page that does not come is the end of the list, not an error.
        let Ok(more) = call("browse", json!({ "continuation": token })).await else { break };
        let (tracks, token) = continuation(&more);
        if tracks.is_empty() {
            break;
        }
        page.tracks.extend(tracks);
        next = token;
    }
    page.total_tracks = page.tracks.len() as u64;
    page.total_ms = page.tracks.iter().map(|t| t.duration_ms).sum();
    super::remember(&page.tracks);
    Ok(page)
}

fn browse_id(uri: &str, want: Kind) -> Result<&str, SpotifyError> {
    match super::container(uri) {
        Some((kind, id)) if kind == want => Ok(id),
        _ => Err(SpotifyError::Status { status: 400, body: format!("not a YouTube Music {want:?}: {uri}") }),
    }
}

fn unknown(what: &str) -> SpotifyError {
    SpotifyError::Status { status: 200, body: format!("YouTube Music sent a {what} page Fourify does not know") }
}

/// The text of a `runs` or `simpleText` object.
fn text(v: &Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_string();
    }
    runs(v).iter().filter_map(|r| r["text"].as_str()).collect()
}

fn runs(v: &Value) -> &[Value] {
    v["runs"].as_array().map_or(&[], Vec::as_slice)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn page_type(endpoint: &Value) -> &str {
    endpoint["browseEndpoint"]["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"]
        .as_str()
        .unwrap_or("")
}

/// The pictures of an item, with a large one made by the image server where it can.
fn art(v: &Value) -> ImageSet {
    let thumbs = [
        &v["musicThumbnailRenderer"]["thumbnail"]["thumbnails"],
        &v["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"],
        &v["thumbnailRenderer"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"],
        &v["croppedSquareThumbnailRenderer"]["thumbnail"]["thumbnails"],
        &v["thumbnails"],
    ];
    let found = thumbs.into_iter().map(list).find(|t| !t.is_empty()).unwrap_or(&[]);
    let mut sources: Vec<ImageSource> = found
        .iter()
        .filter_map(|t| {
            let url = t["url"].as_str()?;
            url.starts_with("https://").then(|| ImageSource {
                url: url.to_string(),
                width: t["width"].as_u64().map(|w| w as u32),
                height: t["height"].as_u64().map(|h| h as u32),
            })
        })
        .collect();
    if let Some(large) = sources.last().and_then(|s| larger(&s.url)) {
        if sources.iter().all(|s| s.width.unwrap_or(0) < ART) {
            sources.push(ImageSource { url: large, width: Some(ART), height: Some(ART) });
        }
    }
    ImageSet { sources }
}

/// `…=w60-h60-l90-rj` asks Google's image server for 60 pixels. It has any other size too.
fn larger(url: &str) -> Option<String> {
    let host = url.strip_prefix("https://")?.split('/').next()?;
    if !host.ends_with(".googleusercontent.com") {
        return None;
    }
    let (base, size) = url.rsplit_once('=')?;
    let mut parts = size.split('-');
    let sized = |p: Option<&str>, c| p.and_then(|p| p.strip_prefix(c)).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    (sized(parts.next(), 'w') && sized(parts.next(), 'h')).then(|| format!("{base}=w{ART}-h{ART}-l90-rj"))
}

/// "4:50" or "1:02:03".
fn duration_ms(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts.iter().any(|p| p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let seconds = parts.iter().fold(0u64, |n, p| n * 60 + p.parse::<u64>().unwrap_or(0));
    Some(seconds * 1000)
}

fn explicit(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.iter().any(|(key, value)| key != "menu" && (value.as_str() == Some("MUSIC_EXPLICIT_BADGE") || explicit(value))),
        Value::Array(items) => items.iter().any(explicit),
        _ => false,
    }
}

/// Who made a song, its album and its length, from texts like "artists • album • length".
#[derive(Default)]
struct Byline {
    artists: Vec<ArtistRef>,
    /// Artists without a page of their own.
    named: Vec<String>,
    album: Option<AlbumRef>,
    duration: Option<u64>,
}

impl Byline {
    /// Names before the first dot are artists, linked or not, where `names` says so.
    fn read(&mut self, runs: &[Value], names: bool) {
        let mut part = 0;
        for run in runs {
            let words = run["text"].as_str().unwrap_or("").trim();
            if words == "•" {
                part += 1;
                continue;
            }
            if words.is_empty() || words == "&" || words == "," {
                continue;
            }
            let endpoint = &run["navigationEndpoint"];
            let browse = endpoint["browseEndpoint"]["browseId"].as_str().unwrap_or("");
            match page_type(endpoint) {
                "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" if !browse.is_empty() => {
                    self.artists.push(ArtistRef { uri: Kind::Artist.uri(browse), name: words.to_string() })
                }
                "MUSIC_PAGE_TYPE_ALBUM" if !browse.is_empty() => self.album = Some(AlbumRef { uri: Kind::Album.uri(browse), name: words.to_string() }),
                _ if endpoint.is_null() => {
                    if let Some(ms) = duration_ms(words) {
                        self.duration = Some(ms);
                    } else if names && part == 0 {
                        self.named.push(words.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    fn artist_names(&self) -> String {
        let mut names: Vec<&str> = self.artists.iter().map(|a| a.name.as_str()).collect();
        for name in &self.named {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names.join(", ")
    }
}

/// The site's player queue, as `next` sends it with a song.
fn queue_panel(answer: &Value) -> &Value {
    &answer["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]["watchNextTabbedResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["musicQueueRenderer"]["content"]["playlistPanelRenderer"]
}

/// The songs of the site's player queue, as `next` sends them.
fn queue_songs(answer: &Value) -> impl Iterator<Item = &Value> {
    panel_songs(queue_panel(answer))
}

/// The songs of a page of the site's player queue.
fn panel_songs(panel: &Value) -> impl Iterator<Item = &Value> {
    // A song that also has a video comes wrapped, the song first.
    list(&panel["contents"]).iter().map(|item| match &item["playlistPanelVideoRenderer"] {
        Value::Null => &item["playlistPanelVideoWrapperRenderer"]["primaryRenderer"]["playlistPanelVideoRenderer"],
        song => song,
    })
}

/// A song of the site's player queue.
fn queue_track(song: &Value) -> Option<Track> {
    let id = song["videoId"].as_str().filter(|id| valid_video_id(id))?;
    let title = text(&song["title"]);
    if title.is_empty() {
        return None;
    }
    let mut by = Byline::default();
    by.read(runs(&song["longBylineText"]), true);
    let duration = duration_ms(&text(&song["lengthText"])).or(by.duration);
    Some(Track {
        uri: track_uri(id),
        title,
        artist_names: by.artist_names(),
        artists: by.artists,
        album: by.album,
        duration_ms: duration.unwrap_or(0),
        art: art(&song["thumbnail"]),
        playable: song["unplayableText"].is_null(),
        explicit: explicit(song),
        ..Default::default()
    })
}

/// The song the site's player queue starts with: what Fourify knows of a track that no page
/// showed it.
fn watch_track(answer: &Value, id: &str) -> Option<Track> {
    queue_songs(answer).find(|song| song["videoId"].as_str() == Some(id)).and_then(queue_track)
}

/// Songs of a radio, and how to ask for the songs after them.
#[derive(Clone, Debug, Default)]
pub struct Radio {
    pub tracks: Vec<Track>,
    /// The token `radio_more` takes for the next songs. `None` where the radio ends.
    pub more: Option<String>,
}

/// What the site plays after a song that was opened by itself, from a link or a search: its radio,
/// "Up next" on the site. About fifty songs, without that one.
pub async fn radio(uri: &str) -> Result<Radio, SpotifyError> {
    let id = super::video_id(uri).ok_or_else(|| SpotifyError::Status { status: 400, body: format!("not a YouTube Music track: {uri}") })?;
    let answer = call("next", json!({ "videoId": id, "playlistId": format!("RDAMVM{id}"), "params": RADIO, "isAudioOnly": true })).await?;
    found(radio_page(queue_panel(&answer), Some(id)))
}

/// The next songs of a radio, by the token of the songs before. The site plays a radio on for as
/// long as one listens, about fifty songs a page. Pages share many of their songs, and the player
/// keeps each once.
pub async fn radio_more(token: &str) -> Result<Radio, SpotifyError> {
    // The token knows the radio, the song it started from and where it got to.
    let answer = call("next", json!({ "continuation": token, "isAudioOnly": true })).await?;
    found(radio_page(&answer["continuationContents"]["playlistPanelContinuation"], None))
}

/// A radio that has songs, which are remembered for what needs their names and length later.
fn found(radio: Radio) -> Result<Radio, SpotifyError> {
    if radio.tracks.is_empty() {
        return Err(unknown("radio"));
    }
    super::remember(&radio.tracks);
    Ok(radio)
}

/// The songs of a page of a radio, each once and without the song it started from, and the token
/// of the next page.
fn radio_page(panel: &Value, seed: Option<&str>) -> Radio {
    let mut seen: std::collections::HashSet<String> = seed.map(track_uri).into_iter().collect();
    let tracks = panel_songs(panel).filter_map(queue_track).filter(|t| seen.insert(t.uri.clone())).collect();
    let more = list(&panel["continuations"])
        .iter()
        .find_map(|c| c["nextRadioContinuationData"]["continuation"].as_str())
        .filter(|token| !token.is_empty())
        .map(str::to_string);
    Radio { tracks, more }
}

/// A song in a list: search results, albums, playlists and the shelves of the home page.
/// `album` fills in what an album page leaves out of its rows.
fn list_track(item: &Value, album: Option<&AlbumPage>) -> Option<Track> {
    // A row that opens a page is an artist or an album, even where it has a play button.
    if !item["navigationEndpoint"]["browseEndpoint"].is_null() {
        return None;
    }
    let columns: Vec<&Value> = list(&item["flexColumns"]).iter().map(|c| &c["musicResponsiveListItemFlexColumnRenderer"]["text"]).collect();
    let title = columns.first()?;
    let watch = |v: &Value| v["watchEndpoint"]["videoId"].as_str().map(str::to_string);
    let id = item["playlistItemData"]["videoId"]
        .as_str()
        .map(str::to_string)
        .or_else(|| runs(title).first().and_then(|r| watch(&r["navigationEndpoint"])))
        .or_else(|| watch(&item["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]["playNavigationEndpoint"]))?;
    if !valid_video_id(&id) {
        return None;
    }
    let mut by = Byline::default();
    for (column, text) in columns.iter().enumerate().skip(1) {
        // The second column is "artists • album • length" in search results and "artists •
        // plays" on the home page.
        by.read(runs(text), column == 1);
    }
    if let Some(fixed) = list(&item["fixedColumns"]).first() {
        by.duration = by.duration.or_else(|| duration_ms(&text(&fixed["musicResponsiveListItemFixedColumnRenderer"]["text"])));
    }
    if let Some(album) = album {
        if by.artists.is_empty() && by.named.is_empty() {
            by.artists = album.artists.clone();
        }
        by.album.get_or_insert_with(|| AlbumRef { uri: album.uri.clone(), name: album.title.clone() });
    }
    let artist_names = by.artist_names();
    let Byline { artists, album: album_ref, duration, .. } = by;
    let mut art = art(&item["thumbnail"]);
    if art.sources.is_empty() {
        if let Some(album) = album {
            art = album.art.clone();
        }
    }
    let track_number = text(&item["index"]).trim().parse().unwrap_or(0);
    Some(Track {
        uri: track_uri(&id),
        title: text(title),
        artists,
        artist_names,
        album: album_ref,
        duration_ms: duration.unwrap_or(0),
        art,
        playable: item["musicItemRendererDisplayPolicy"].as_str() != Some("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"),
        explicit: explicit(item),
        track_number,
        disc_number: if track_number > 0 { 1 } else { 0 },
        ..Default::default()
    })
}

fn track_card(track: Track) -> Card {
    Card {
        uri: track.uri.clone(),
        kind: EntityKind::Track,
        title: track.title.clone(),
        subtitle: track.artist_names.clone(),
        art: track.art.clone(),
        color: None,
        round: false,
        track: Some(track),
    }
}

/// An album, a playlist or a song in a shelf of large covers.
fn two_row_card(item: &Value) -> Option<Card> {
    let title = text(&item["title"]);
    let subtitle = text(&item["subtitle"]);
    let art = art(&item["thumbnailRenderer"]);
    let endpoint = &item["navigationEndpoint"];
    if let Some(id) = endpoint["watchEndpoint"]["videoId"].as_str().filter(|id| valid_video_id(id)) {
        let track = Track { uri: track_uri(id), title, artist_names: subtitle, art, playable: true, ..Default::default() };
        return Some(track_card(track));
    }
    let id = endpoint["browseEndpoint"]["browseId"].as_str().filter(|id| !id.is_empty())?;
    let (kind, entity) = match page_type(endpoint) {
        "MUSIC_PAGE_TYPE_ALBUM" => (Kind::Album, EntityKind::Album),
        "MUSIC_PAGE_TYPE_PLAYLIST" => (Kind::Playlist, EntityKind::Playlist),
        // Artist pages are not here yet.
        _ => return None,
    };
    let uri = kind.uri(id);
    super::container(&uri)?;
    Some(Card { uri, kind: entity, title, subtitle, art, color: None, round: false, track: None })
}

/// The shelves of a browse page that Fourify can show.
fn shelves(answer: &Value) -> Vec<HomeSection> {
    let contents = &answer["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"];
    list(contents)
        .iter()
        .filter_map(|section| {
            let shelf = &section["musicCarouselShelfRenderer"];
            let title = text(&shelf["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"]);
            let cards: Vec<Card> = list(&shelf["contents"])
                .iter()
                .filter_map(|item| match &item["musicResponsiveListItemRenderer"] {
                    Value::Null => two_row_card(&item["musicTwoRowItemRenderer"]),
                    row => list_track(row, None).map(track_card),
                })
                .collect();
            (!title.is_empty() && !cards.is_empty()).then(|| HomeSection { title, subtitle: String::new(), cards })
        })
        .collect()
}

fn search_tracks(answer: &Value) -> Vec<Track> {
    let sections = &answer["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"];
    list(sections)
        .iter()
        .flat_map(|s| list(&s["musicShelfRenderer"]["contents"]))
        .filter_map(|item| list_track(&item["musicResponsiveListItemRenderer"], None))
        .collect()
}

/// The header of an album or a playlist page.
fn header(answer: &Value) -> &Value {
    &answer["contents"]["twoColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0]["musicResponsiveHeaderRenderer"]
}

fn rows(answer: &Value, shelf: &str) -> Vec<Value> {
    let contents = &answer["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"]["contents"];
    list(contents).iter().flat_map(|c| list(&c[shelf]["contents"])).cloned().collect()
}

fn description(header: &Value) -> String {
    text(&header["description"]["musicDescriptionShelfRenderer"]["description"])
}

fn album_page(uri: &str, answer: &Value) -> Option<AlbumPage> {
    let header = header(answer);
    let title = text(&header["title"]);
    if title.is_empty() {
        return None;
    }
    let artists: Vec<ArtistRef> = runs(&header["straplineTextOne"])
        .iter()
        .filter_map(|r| {
            let id = r["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()?;
            Some(ArtistRef { uri: Kind::Artist.uri(id), name: r["text"].as_str()?.to_string() })
        })
        .collect();
    let strapline = text(&header["straplineTextOne"]);
    let subtitle: Vec<String> = runs(&header["subtitle"]).iter().filter_map(|r| r["text"].as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s != "•").collect();
    let year = subtitle.iter().find(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())).cloned().unwrap_or_default();
    let mut page = AlbumPage {
        uri: uri.to_string(),
        title,
        artist_names: if artists.is_empty() { strapline } else { artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ") },
        artists,
        art: art(&header["thumbnail"]),
        year,
        album_type: subtitle.first().cloned().unwrap_or_default(),
        copyright: description(header),
        ..Default::default()
    };
    let tracks: Vec<Track> = rows(answer, "musicShelfRenderer").iter().filter_map(|row| list_track(&row["musicResponsiveListItemRenderer"], Some(&page))).collect();
    page.total_ms = tracks.iter().map(|t| t.duration_ms).sum();
    page.tracks = tracks;
    Some(page)
}

fn continuation_token(item: &Value) -> Option<String> {
    item["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]["token"].as_str().map(str::to_string)
}

fn playlist_page(uri: &str, answer: &Value) -> Option<(PlaylistPage, Option<String>)> {
    let header = header(answer);
    let title = text(&header["title"]);
    if title.is_empty() {
        return None;
    }
    let rows = rows(answer, "musicPlaylistShelfRenderer");
    let tracks: Vec<Track> = rows.iter().filter_map(|row| list_track(&row["musicResponsiveListItemRenderer"], None)).collect();
    let next = rows.last().and_then(continuation_token);
    let owner = match text(&header["straplineTextOne"]) {
        owner if owner.is_empty() => text(&header["subtitle"]),
        owner => owner,
    };
    let page = PlaylistPage {
        uri: uri.to_string(),
        title,
        description: description(header),
        owner,
        owner_id: String::new(),
        art: art(&header["thumbnail"]),
        color: None,
        total_tracks: tracks.len() as u64,
        total_ms: tracks.iter().map(|t| t.duration_ms).sum(),
        tracks,
        uids: Vec::new(),
        ..Default::default()
    };
    Some((page, next))
}

/// The next rows of a playlist and the token of the page after them.
fn continuation(answer: &Value) -> (Vec<Track>, Option<String>) {
    let items: Vec<&Value> = list(&answer["onResponseReceivedActions"])
        .iter()
        .flat_map(|a| list(&a["appendContinuationItemsAction"]["continuationItems"]))
        .collect();
    let tracks = items.iter().filter_map(|row| list_track(&row["musicResponsiveListItemRenderer"], None)).collect();
    let next = items.last().and_then(|item| continuation_token(item));
    (tracks, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Value {
        json!({ "text": text })
    }

    fn link(text: &str, id: &str, page: &str) -> Value {
        json!({ "text": text, "navigationEndpoint": { "browseEndpoint": { "browseId": id,
            "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": { "pageType": page } } } } })
    }

    fn column(runs: Vec<Value>) -> Value {
        json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } })
    }

    fn thumbnail(url: &str) -> Value {
        json!({ "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [{ "url": url, "width": 60, "height": 60 }] } } })
    }

    /// A song as search results have it.
    fn song() -> Value {
        json!({
            "thumbnail": thumbnail("https://yt3.googleusercontent.com/abc=w60-h60-l90-rj"),
            "flexColumns": [
                column(vec![json!({ "text": "Gidiyorum", "navigationEndpoint": { "watchEndpoint": { "videoId": "5cLimFRY88U" } } })]),
                column(vec![
                    link("Sezen Aksu", "UCNaGLJRPE3ohleIDM7RFtlQ", "MUSIC_PAGE_TYPE_ARTIST"),
                    run(" • "),
                    link("Sezen Aksu Söylüyor", "MPREb_4fHYzPoio74", "MUSIC_PAGE_TYPE_ALBUM"),
                    run(" • "),
                    run("4:50"),
                ]),
                column(vec![run("51 Mn dinlenme")]),
            ],
            "badges": [{ "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } }],
            "menu": { "menuRenderer": { "items": [] } },
            "playlistItemData": { "videoId": "5cLimFRY88U" },
        })
    }

    #[test]
    fn a_song_of_the_search_results() {
        let answer = json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [{ "tabRenderer": { "content": { "sectionListRenderer": {
            "contents": [{ "musicShelfRenderer": { "contents": [{ "musicResponsiveListItemRenderer": song() }, { "musicResponsiveListItemRenderer": {} }] } }] } } } }] } } });
        let tracks = search_tracks(&answer);
        assert_eq!(tracks.len(), 1);
        let t = &tracks[0];
        assert_eq!((t.uri.as_str(), t.title.as_str(), t.artist_names.as_str()), ("ytm:5cLimFRY88U", "Gidiyorum", "Sezen Aksu"));
        assert_eq!(t.artists[0].uri, "ytm:artist:UCNaGLJRPE3ohleIDM7RFtlQ");
        assert_eq!(t.album.as_ref().map(|a| a.uri.as_str()), Some("ytm:album:MPREb_4fHYzPoio74"));
        assert_eq!(t.duration_ms, 290_000);
        assert!(t.playable && t.explicit);
        assert_eq!(t.art.pick(300).as_deref(), Some("https://yt3.googleusercontent.com/abc=w544-h544-l90-rj"));
    }

    /// A video someone uploaded, as the videos of the search results have it.
    fn video() -> Value {
        json!({
            "flexColumns": [
                column(vec![json!({ "text": "yarın olmaz bugün, yarım olmaz bütün", "navigationEndpoint": { "watchEndpoint": { "videoId": "bLmX-J31Tn8" } } })]),
                column(vec![link("Tuanna", "UCx", "MUSIC_PAGE_TYPE_USER_CHANNEL"), run(" • "), run("160 B görüntüleme"), run(" • "), run("3:05")]),
            ],
            "playlistItemData": { "videoId": "bLmX-J31Tn8" },
        })
    }

    #[test]
    fn a_video_of_the_search_results() {
        let t = list_track(&video(), None).unwrap();
        assert_eq!((t.uri.as_str(), t.artist_names.as_str(), t.duration_ms), ("ytm:bLmX-J31Tn8", "Tuanna", 185_000));
        assert!(t.album.is_none(), "{:?}", t.album);
    }

    #[test]
    fn the_title_that_was_typed_comes_first() {
        let song = |id: &str, title: &str| Track { uri: track_uri(id), title: title.into(), ..Default::default() };
        let songs = vec![song("aaaaaaaaaaa", "İntihaşk"), song("bbbbbbbbbbb", "Yarın")];
        // The same song can be among both.
        let videos = vec![song("bbbbbbbbbbb", "Yarın"), song("ccccccccccc", "Feride - İntihaşk"), list_track(&video(), None).unwrap()];
        let order = |q: &str| {
            let found = merge(q, songs.clone(), videos.clone());
            found.iter().map(|t| if t.uri == "ytm:bLmX-J31Tn8" { 't' } else { t.uri.as_bytes()[4] as char }).collect::<String>()
        };
        assert_eq!(order("Yarın olmaz bugün, yarım olmaz bütün!"), "tabc");
        assert_eq!(order("yarin olmaz bugun yarim olmaz butun"), "tabc", "typed without Turkish letters");
        assert_eq!(order("yarın olmaz"), "abct", "only a whole title");
        assert_eq!(order("intihaşk"), "abct");
        assert_eq!(order("INTIHAŞK"), "abct");
        assert_eq!(order("feride   intihaşk"), "cabt");
        assert_eq!(order("…"), "abct");
        assert_eq!(words("Yarın olmaz bugün, yarım olmaz bütün"), "yarin olmaz bugun yarim olmaz butun");
    }

    #[test]
    fn a_song_of_the_home_page() {
        let mut item = song();
        item["flexColumns"][1] = column(vec![run("Mabel Matiz"), run(" • "), run("141 Mn dinlenme")]);
        item["flexColumns"][2] = column(vec![link("Umrumdışı", "MPREb_x", "MUSIC_PAGE_TYPE_ALBUM")]);
        item["musicItemRendererDisplayPolicy"] = json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
        item.as_object_mut().unwrap().remove("badges");
        let t = list_track(&item, None).unwrap();
        assert_eq!((t.artist_names.as_str(), t.duration_ms), ("Mabel Matiz", 0));
        assert!(t.artists.is_empty() && !t.playable && !t.explicit);
        assert_eq!(t.album.unwrap().name, "Umrumdışı");
    }

    #[test]
    fn a_song_the_player_queue_starts_with() {
        let song = json!({ "playlistPanelVideoRenderer": {
            "videoId": "5cLimFRY88U",
            "title": { "runs": [run("Gidiyorum")] },
            "longBylineText": { "runs": [
                link("Sezen Aksu", "UCNaGLJRPE3ohleIDM7RFtlQ", "MUSIC_PAGE_TYPE_ARTIST"),
                run(" • "),
                link("Sezen Aksu Söylüyor", "MPREb_4fHYzPoio74", "MUSIC_PAGE_TYPE_ALBUM"),
                run(" • "),
                run("1989"),
            ] },
            "lengthText": { "runs": [run("4:50")] },
            "thumbnail": { "thumbnails": [{ "url": "https://i.ytimg.com/vi/5cLimFRY88U/sddefault.jpg", "width": 640, "height": 480 }] },
        } });
        let other = json!({ "playlistPanelVideoRenderer": { "videoId": "aaaaaaaaaaa", "title": { "runs": [run("Next")] } } });
        let answer = json!({ "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": { "watchNextTabbedResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
            "musicQueueRenderer": { "content": { "playlistPanelRenderer": { "contents": [other, song] } } } } } }] } } } } });
        let t = watch_track(&answer, "5cLimFRY88U").unwrap();
        assert_eq!((t.uri.as_str(), t.title.as_str(), t.artist_names.as_str(), t.duration_ms), ("ytm:5cLimFRY88U", "Gidiyorum", "Sezen Aksu", 290_000));
        assert_eq!(t.album.unwrap().name, "Sezen Aksu Söylüyor");
        assert_eq!(t.art.sources.len(), 1);
        assert!(watch_track(&answer, "bbbbbbbbbbb").is_none());
    }

    /// A song of the site's player queue.
    fn queued(id: &str, title: &str) -> Value {
        json!({ "videoId": id, "title": { "runs": [run(title)] },
            "longBylineText": { "runs": [link("Sezen Aksu", "UCNaGLJRPE3ohleIDM7RFtlQ", "MUSIC_PAGE_TYPE_ARTIST")] }, "lengthText": { "runs": [run("4:50")] } })
    }

    /// The token of the next page of a radio, as the site sends it.
    fn next_page(token: &str) -> Value {
        json!([{ "nextRadioContinuationData": { "continuation": token, "clickTrackingParams": "CAEQxyAi" } }])
    }

    #[test]
    fn a_radio_goes_on_from_its_song() {
        let mut gone = queued("ccccccccccc", "Gone");
        gone["unplayableText"] = json!({ "runs": [run("Video unavailable")] });
        let answer = json!({ "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": { "watchNextTabbedResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
            "musicQueueRenderer": { "content": { "playlistPanelRenderer": { "contents": [
                { "playlistPanelVideoRenderer": queued("5cLimFRY88U", "Gidiyorum") },
                { "playlistPanelVideoRenderer": queued("aaaaaaaaaaa", "Son Bakış") },
                { "playlistPanelVideoWrapperRenderer": { "primaryRenderer": { "playlistPanelVideoRenderer": queued("bbbbbbbbbbb", "Hatıran Yeter") } } },
                { "playlistPanelVideoRenderer": queued("aaaaaaaaaaa", "Son Bakış") },
                { "playlistPanelVideoRenderer": gone },
                { "playlistPanelVideoRenderer": queued("short", "Not a song") },
                { "automixPreviewVideoRenderer": {} },
            ], "playlistId": "RDAMVM5cLimFRY88U", "isInfinite": true, "continuations": next_page("CDISPhILcVQ4eS00VmNqVXci") } } } } } }] } } } } });
        let radio = radio_page(queue_panel(&answer), Some("5cLimFRY88U"));
        let ids: Vec<&str> = radio.tracks.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(ids, ["ytm:aaaaaaaaaaa", "ytm:bbbbbbbbbbb", "ytm:ccccccccccc"]);
        let first = &radio.tracks[0];
        assert_eq!((first.artist_names.as_str(), first.duration_ms), ("Sezen Aksu", 290_000));
        assert!(radio.tracks[0].playable && radio.tracks[1].playable && !radio.tracks[2].playable);
        assert_eq!(radio.more.as_deref(), Some("CDISPhILcVQ4eS00VmNqVXci"));
        assert_eq!(watch_track(&answer, "bbbbbbbbbbb").map(|t| t.title), Some("Hatıran Yeter".into()));
        let none = radio_page(queue_panel(&json!({})), Some("5cLimFRY88U"));
        assert!(none.tracks.is_empty() && none.more.is_none());
    }

    #[test]
    fn the_next_page_of_a_radio() {
        // As `next` answers a token: the songs of the page, some of them again, and the next token.
        let answer = json!({ "responseContext": {}, "contents": {}, "continuationContents": { "playlistPanelContinuation": {
            "contents": [
                { "playlistPanelVideoRenderer": queued("DFkjyxLmc74", "Yalnızca Sitem") },
                { "playlistPanelVideoRenderer": queued("RjE_EKVtrj8", "Firuze") },
                { "playlistPanelVideoRenderer": queued("DFkjyxLmc74", "Yalnızca Sitem") },
            ],
            "playlistId": "RDAMVM5cLimFRY88U", "isInfinite": true, "numItemsToShow": 25,
            "continuations": next_page("CDISPhILZk9qajYxSWF1aWci"),
        } } });
        let page = &answer["continuationContents"]["playlistPanelContinuation"];
        let radio = radio_page(page, None);
        let ids: Vec<&str> = radio.tracks.iter().map(|t| t.uri.as_str()).collect();
        assert_eq!(ids, ["ytm:DFkjyxLmc74", "ytm:RjE_EKVtrj8"]);
        assert_eq!(radio.tracks[1].title, "Firuze");
        assert_eq!(radio.more.as_deref(), Some("CDISPhILZk9qajYxSWF1aWci"));
        // The last page, as far as the site goes.
        let mut last = page.clone();
        last.as_object_mut().unwrap().remove("continuations");
        assert!(radio_page(&last, None).more.is_none());
        last["continuations"] = next_page("");
        assert!(radio_page(&last, None).more.is_none());
    }

    #[tokio::test]
    #[ignore = "asks music.youtube.com"]
    async fn a_radio_of_youtube_music() {
        let radio = radio("ytm:5cLimFRY88U").await.unwrap();
        let tracks = &radio.tracks;
        assert!(tracks.len() >= 20, "{}", tracks.len());
        assert!(tracks.iter().all(|t| t.uri != "ytm:5cLimFRY88U" && !t.title.is_empty()));
        assert!(tracks.iter().filter(|t| t.duration_ms > 0 && !t.artist_names.is_empty()).count() >= tracks.len() / 2);
        let more = radio_more(&radio.more.expect("a radio goes on")).await.unwrap();
        let new = more.tracks.iter().filter(|t| tracks.iter().all(|r| r.uri != t.uri)).count();
        assert!(new > 0, "{} songs, none new", more.tracks.len());
        assert!(more.tracks.iter().all(|t| !t.title.is_empty()));
        assert!(more.more.is_some(), "and on");
    }

    fn header(title: &str) -> Value {
        json!({ "musicResponsiveHeaderRenderer": {
            "title": { "runs": [run(title)] },
            "subtitle": { "runs": [run("Albüm"), run(" • "), run("1989")] },
            "straplineTextOne": { "runs": [link("Sezen Aksu", "UCNaGLJRPE3ohleIDM7RFtlQ", "MUSIC_PAGE_TYPE_ARTIST")] },
            "thumbnail": thumbnail("https://yt3.googleusercontent.com/cover=w544-h544-l90-rj"),
        } })
    }

    fn page(header: Value, shelf: &str, rows: Vec<Value>) -> Value {
        json!({ "contents": { "twoColumnBrowseResultsRenderer": {
            "tabs": [{ "tabRenderer": { "content": { "sectionListRenderer": { "contents": [header] } } } }],
            "secondaryContents": { "sectionListRenderer": { "contents": [{ shelf: { "contents": rows } }] } },
        } } })
    }

    #[test]
    fn an_album_and_its_tracks() {
        let row = json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [column(vec![run("Bırak Beni")]), column(vec![]), column(vec![run("7,9 Mn dinlenme")])],
            "fixedColumns": [{ "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [run("5:20")] } } }],
            "index": { "runs": [run("1")] },
            "playlistItemData": { "videoId": "Fjx4Enb1w3g" },
        } });
        let a = album_page("ytm:album:MPREb_4fHYzPoio74", &page(header("Sezen Aksu Söylüyor"), "musicShelfRenderer", vec![row])).unwrap();
        assert_eq!((a.title.as_str(), a.artist_names.as_str(), a.year.as_str(), a.album_type.as_str()), ("Sezen Aksu Söylüyor", "Sezen Aksu", "1989", "Albüm"));
        let t = &a.tracks[0];
        assert_eq!((t.uri.as_str(), t.artist_names.as_str(), t.duration_ms, t.track_number), ("ytm:Fjx4Enb1w3g", "Sezen Aksu", 320_000, 1));
        assert_eq!(t.album.as_ref().unwrap().uri, "ytm:album:MPREb_4fHYzPoio74");
        assert_eq!(t.art.pick(100), a.art.pick(100));
        assert_eq!(a.total_ms, 320_000);
        assert!(album_page("ytm:album:x", &json!({})).is_none());
    }

    #[test]
    fn a_playlist_goes_on_after_its_first_page() {
        let row = |title: &str, id: &str| json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [column(vec![run(title)]), column(vec![link("Yevgeniy Nikitenko", "UC3", "MUSIC_PAGE_TYPE_ARTIST")]), column(vec![])],
            "fixedColumns": [{ "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [run("4:14")] } } }],
            "playlistItemData": { "videoId": id },
        } });
        let more = json!({ "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "next-page" } } } });
        let first = page(header("Yeni Çıkanlar Listesi"), "musicPlaylistShelfRenderer", vec![row("Bamboleo", "4rUDEr0a240"), more]);
        let (p, next) = playlist_page("ytm:playlist:VLRDTMAK5uy", &first).unwrap();
        assert_eq!((p.tracks.len(), next.as_deref(), p.owner.as_str()), (1, Some("next-page"), "Sezen Aksu"));
        assert_eq!(p.tracks[0].artist_names, "Yevgeniy Nikitenko");
        let second = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": { "continuationItems": [row("Two", "aaaaaaaaaaa"), row("Three", "bbbbbbbbbbb")] } }] });
        let (tracks, next) = continuation(&second);
        assert_eq!((tracks.len(), next), (2, None));
    }

    #[test]
    fn shelves_of_the_home_page() {
        let card = |id: &str, page: &str| json!({ "musicTwoRowItemRenderer": {
            "title": { "runs": [run("Yeni Çıkanlar Listesi")] },
            "subtitle": { "runs": [run("Raven Astrid, BARTEE")] },
            "navigationEndpoint": { "browseEndpoint": { "browseId": id, "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": { "pageType": page } } } },
            "thumbnailRenderer": thumbnail("https://music.youtube.com/image/mixart?r=x"),
        } });
        let shelf = |title: &str, contents: Vec<Value>| json!({ "musicCarouselShelfRenderer": {
            "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [run(title)] } } }, "contents": contents } });
        let answer = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
            shelf("Şarkı mix'leri", vec![json!({ "musicResponsiveListItemRenderer": song() })]),
            shelf("Yeni çıkanlar", vec![card("VLRDTMAK5uy", "MUSIC_PAGE_TYPE_PLAYLIST"), card("MPREb_1", "MUSIC_PAGE_TYPE_ALBUM"), card("UC1", "MUSIC_PAGE_TYPE_ARTIST")]),
            shelf("Popüler sanatçılar", vec![card("UC2", "MUSIC_PAGE_TYPE_ARTIST")]),
            json!({ "musicTastebuilderShelfRenderer": {} }),
        ] } } } }] } } });
        let sections = shelves(&answer);
        assert_eq!(sections.len(), 2);
        let songs = &sections[0].cards[0];
        assert_eq!((songs.kind, songs.track.as_ref().map(|t| t.uri.as_str())), (EntityKind::Track, Some("ytm:5cLimFRY88U")));
        let uris: Vec<&str> = sections[1].cards.iter().map(|c| c.uri.as_str()).collect();
        assert_eq!(uris, ["ytm:playlist:VLRDTMAK5uy", "ytm:album:MPREb_1"]);
        // Mix covers are not on Google's image server and keep their size.
        assert_eq!(sections[1].cards[0].art.sources.len(), 1);
    }

    #[test]
    fn lengths_and_sizes() {
        assert_eq!(duration_ms("4:50"), Some(290_000));
        assert_eq!(duration_ms("1:02:03"), Some(3_723_000));
        for bad in ["", "4", "4:", "a:10", "51 Mn", "1:2:3:4", "100:00"] {
            assert_eq!(duration_ms(bad), None, "{bad}");
        }
        assert_eq!(larger("https://lh3.googleusercontent.com/x=w120-h120-l90-rj").as_deref(), Some("https://lh3.googleusercontent.com/x=w544-h544-l90-rj"));
        assert_eq!(larger("https://i.ytimg.com/vi/x/hqdefault.jpg"), None);
        assert_eq!(larger("https://yt3.googleusercontent.com/x=s120"), None);
    }
}
