use super::*;
pub use crate::i18n::Language;
pub use rustify_core::spclient::AudioQuality;

pub const LIKED: &str = COLLECTION_TRACKS_URI;
pub const LOCAL: &str = "rustify:files";
/// Whether lyrics of a song can be looked up: songs of Spotify and of YouTube Music.
pub fn has_lyrics(uri: &str) -> bool {
    uri.starts_with("spotify:track:") || youtube::is_track(uri)
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Route {
    Home(String),
    Search(String),
    Library(String),
    Item(String, u64),
    Recents(u64),
    Files,
    Themes,
    /// One theme, by the name of its file. Without a name it is the usual colors.
    Theme(String),
    Settings,
    /// What was heard on this computer in a day, a week, a month or a year.
    Stats,
    /// The stats beside a friend's: of one that came in a link, by its id, or `jam`.
    Compare(String),
    /// The game of guessing songs from ten seconds of them.
    Quiz,
    Profile,
    Lyrics(String),
    User(String),
    /// A grid of cards opened from a shelf's "Show all" button.
    Cards(String),
}
impl Route {
    pub fn home() -> Self {
        Self::Home(String::new())
    }
    pub fn library() -> Self {
        Self::Library(String::new())
    }
    pub fn item(u: &str) -> Self {
        Self::Item(if u == LIKED_SONGS_URI { LIKED } else { u }.into(), 0)
    }
    /// Whether it needs nothing from Spotify, so that there is no page to load.
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Settings | Self::Themes | Self::Theme(_) | Self::Stats | Self::Compare(_) | Self::Quiz)
    }
    /// Whether the app can open on this page the next time. What came in with a link, a game and the
    /// cards of a shelf are gone with the app.
    pub fn comes_back(&self) -> bool {
        !matches!(self, Self::Compare(_) | Self::Quiz | Self::Profile | Self::Lyrics(_) | Self::Cards(_))
    }
    pub fn uri(&self) -> &str {
        match self {
            Self::Item(u, _) | Self::Library(u) => u,
            Self::Files => LOCAL,
            _ => "",
        }
    }
    pub fn link(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        // Albums and playlists of YouTube Music have pages. Its songs play from where they are.
        let youtube = rustify_core::youtube::from_link(raw).or_else(|| rustify_core::youtube::is_uri(raw).then(|| raw.to_owned()));
        if let Some(uri) = youtube.filter(|_| rustify_core::youtube::PLAYS) {
            return rustify_core::youtube::container(&uri)
                .filter(|(kind, _)| *kind != rustify_core::youtube::Kind::Artist)
                .map(|_| Self::item(&uri));
        }
        // A week of Discover Weekly that Fourify kept.
        if rustify_core::weekly::is_week(raw) {
            return Some(Self::item(raw));
        }
        // A Blend's own link to its playlist.
        if let Some(uri) = rustify_core::blend::playlist(raw) {
            return Some(Self::item(&uri));
        }
        let uri = if let Some(link) = raw.strip_prefix("https://open.spotify.com/") {
            let mut parts = link
                .split(['?', '#'])
                .next()?
                .trim_matches('/')
                .split('/')
                .rev();
            let id = parts.next()?;
            format!("spotify:{}:{id}", parts.next()?)
        } else {
            raw.to_owned()
        };
        if rustify_core::dj::is_uri(&uri) {
            return Some(Self::item(rustify_core::dj::URI));
        }
        let mut parts = uri.split(':');
        if parts.next() != Some("spotify") {
            return None;
        }
        let k = parts.next()?;
        let id = parts.next()?;
        if k == "user" && parts.clone().next().is_none() {
            return Some(Self::User(format!("spotify:user:{}", person(id)?)));
        }
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            return None;
        }
        if k == "user" && parts.next() == Some("folder") {
            return Some(Self::Library(uri));
        }
        matches!(
            k,
            "track"
                | "playlist"
                | "artist"
                | "album"
                | "episode"
                | "show"
                | "collection"
                | "audiobook"
                | "chapter"
        )
        .then(|| {
            Self::item(
                &uri.replace("spotify:audiobook:", "spotify:show:")
                    .replace("spotify:chapter:", "spotify:episode:"),
            )
        })
    }
    /// A `spotify:` link opened in a browser or in Discord, as Windows hands it over:
    /// `spotify:track:<id>`, now and then with `?si=…` or more after the id (`:play`),
    /// `spotify://track/<id>`, or the old `spotify:user:<name>:playlist:<id>`.
    pub fn outside(raw: &str) -> Option<Self> {
        if let Some(uri) = rustify_core::blend::playlist(raw) {
            return Some(Self::item(&uri));
        }
        let bare = raw.trim().split(['?', '#']).next()?.trim_end_matches('/');
        let uri = match bare.strip_prefix("spotify://") {
            Some(path) => format!("spotify:{}", path.replace('/', ":")),
            None => bare.to_owned(),
        };
        let parts: Vec<&str> = uri.split(':').collect();
        let uri = match parts.as_slice() {
            ["spotify", "user", _, "playlist", id, ..] => format!("spotify:playlist:{id}"),
            ["spotify", "user", ..] => uri.clone(),
            ["spotify", kind, id, _, ..] => format!("spotify:{kind}:{id}"),
            _ => uri.clone(),
        };
        Self::link(&uri)
    }
}

/// The name in a link to a profile. It may hold any letter, which links write as `%C3%A9`.
fn person(id: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut rest = id.bytes();
    while let Some(b) = rest.next() {
        out.push(if b == b'%' {
            let hex = [rest.next()?, rest.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            b
        });
    }
    let name = String::from_utf8(out).ok()?;
    (!name.is_empty() && !name.contains(|c: char| c.is_control() || c.is_whitespace() || "/:?#%".contains(c))).then_some(name)
}

#[derive(Clone)]
pub enum Page {
    Home(HomeData),
    Browse(Vec<BrowseCard>),
    Search(SearchData),
    Library(LibraryV3),
    List(PlaylistPage),
    Album(AlbumPage),
    Artist(ArtistPage),
    Show(ShowPage, Vec<Track>),
    Episode(podcast::Episode),
    Track(Track),
    Recent(RecentsPage),
    Files(Vec<Track>),
    Profile(actions::UserProfile),
    Lyrics(lyrics::Lyrics),
    User(UserProfileView),
    Cards(CardPage),
}
/// All the cards of one shelf on their own page.
#[derive(Clone)]
pub struct CardPage {
    pub title: String,
    pub subtitle: String,
    pub cards: Vec<Card>,
    /// The page it was opened from, when that has a shelf of them.
    pub from: Option<(Route, Shelf)>,
}
/// Where a shelf has its title and the covers in view.
#[derive(Clone, Default)]
pub struct Shelf {
    pub title: Rect,
    pub tiles: Vec<(usize, Rect)>,
}
/// The covers of a shelf on their way to the page with all of them, or back.
#[derive(Clone)]
pub struct Flight {
    /// The page with all of them.
    pub page: Route,
    /// Title of the shelf.
    pub title: String,
    pub shelf: Shelf,
    pub back: bool,
}
impl Page {
    pub fn playback(&self) -> Option<(&str, &str, &[Track])> {
        Some(match self {
            Self::List(p) => (item_title(&p.uri, &p.title), &p.uri, &p.tracks),
            Self::Album(p) => (&p.title, &p.uri, &p.tracks),
            Self::Artist(p) => (&p.name, &p.uri, &p.top_tracks),
            Self::Show(p, ts) => (&p.show.name, &p.show.uri, ts),
            Self::Track(t) => (&t.title, &t.uri, std::slice::from_ref(t)),
            Self::Files(ts) => (tr("Local Files"), LOCAL, ts),
            // The results of a search are no list to listen to.
            _ => return None,
        })
    }
    pub fn color(&self) -> Option<u32> {
        match self {
            Self::List(p) => p.color,
            Self::Album(p) => p.color,
            Self::Artist(p) => p.color,
            Self::Show(p, _) => p.show.color,
            Self::Episode(e) => e.color,
            Self::Track(t) => t.color,
            _ => None,
        }
    }
}

/// Local playlist cover art, keyed by the playlist URI. The image is copied
/// into the app's data dir and loaded by the worker without network requests.
pub fn playlist_cover_art(path: &str) -> ImageSet {
    ImageSet {
        sources: vec![ImageSource {
            url: format!("rustify-cover:{path}"),
            width: Some(640),
            height: Some(640),
        }],
    }
}

pub fn apply_playlist_covers(page: &mut Page, covers: &HashMap<String, String>) {
    let mut card = |c: &mut Card| {
        if let Some(path) = covers.get(&c.uri) {
            c.art = playlist_cover_art(path);
        }
    };
    match page {
        Page::List(l) => {
            if let Some(path) = covers.get(&l.uri) {
                l.art = playlist_cover_art(path);
            }
        }
        Page::Library(l) => {
            for item in &mut l.items {
                if item.kind == LibraryKind::Playlist {
                    if let Some(path) = covers.get(&item.uri) {
                        item.art = playlist_cover_art(path);
                    }
                }
            }
        }
        Page::Home(h) => {
            for section in &mut h.sections {
                for c in &mut section.cards {
                    card(c);
                }
            }
        }
        Page::Search(s) => {
            if let Some(TopResult::Card(c)) = s.top.as_mut() {
                card(c);
            }
            for c in &mut s.playlists {
                card(c);
            }
        }
        Page::Recent(r) => {
            for item in &mut r.items {
                if let Some(path) = covers.get(&item.uri) {
                    item.art = playlist_cover_art(path);
                }
            }
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Pane {
    #[default]
    None,
    Queue,
    Lyrics,
    Connect,
    AudioOutput,
    Details,
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Transition {
    #[default]
    None,
    Reveal,
    Slide(f32),
    SlideX(f32),
    Morph,
    /// Covers fly between a shelf and the page with all of them, see [`Flight`].
    Unfold,
}
pub const MORPH_DURATION: f64 = 0.26;
/// How long a cover flies, and all of them together: one starts after the other.
pub const FLIGHT: f64 = 0.36;
pub const UNFOLD: f64 = 0.54;
pub const PAGE_FADE: f64 = 0.26;
pub const SPINNER_FADE: f64 = 0.26;
#[derive(Clone)]
pub struct CoverMorph {
    pub art: ImageSet,
    /// Whether the cover is a circle where the flight starts and where it ends.
    pub round: [bool; 2],
    pub fallback: Icon,
    pub from: Rect,
    pub to: Rect,
    pub dest_route: Route,
    pub at: f64,
    pub reverse: bool,
}
#[derive(Clone)]
pub struct MorphBack {
    pub origin: Route,
    pub dest: Route,
    pub art: ImageSet,
    /// Whether the cover is a circle in the card and on the page.
    pub round: [bool; 2],
    pub fallback: Icon,
    pub card: Rect,
    pub hero: Option<Rect>,
}
#[derive(Clone)]
pub struct ArtistModal {
    pub uri: String,
    pub gallery: usize,
    pub pending: Option<usize>,
    pub dir: f32,
    pub at: f64,
    pub opened: f64,
    pub closing_at: Option<f64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FpsLimit {
    /// A phone starts here: its screen may run at 120 Hz, which is twice the glass to draw.
    #[cfg_attr(target_os = "android", default)]
    Fps60,
    Fps90,
    #[cfg_attr(not(target_os = "android"), default)]
    #[serde(alias = "Monitor")]
    Adaptive,
}
impl FpsLimit {
    pub fn interval(self) -> Option<std::time::Duration> {
        match self {
            Self::Fps60 => Some(std::time::Duration::from_micros(16_666)),
            Self::Fps90 => Some(std::time::Duration::from_micros(11_111)),
            Self::Adaptive => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ArtworkQuality {
    Low,
    #[default]
    Default,
    Highest,
}
impl ArtworkQuality {
    pub const ALL: [Self; 3] = [Self::Low, Self::Default, Self::Highest];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Default => "Default",
            Self::Highest => "Highest",
        }
    }
}
/// The versions of the interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Skin {
    #[default]
    Glass,
    Island,
    Spotify,
}
impl Skin {
    pub const ALL: [(Self, &'static str); 3] = [(Self::Spotify, "Spotify"), (Self::Island, "Floating island"), (Self::Glass, "Liquid Glass")];
}
/// How the line that is being sung lights up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LyricMode {
    Word,
    Line,
    #[default]
    Fill,
}
impl LyricMode {
    pub const ALL: [(Self, &'static str); 3] = [(Self::Word, "By word"), (Self::Line, "By line"), (Self::Fill, "Fill")];
}
/// How the lyrics of the big player (full screen) move and glow while a song plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LyricFx {
    #[default]
    Classic,
    Neon,
    Aurora,
    Stars,
    Wave,
    Shimmer,
    Bounce,
    Typewriter,
    Spotlight,
    Embers,
    Echo,
}
impl LyricFx {
    pub const ALL: [(Self, &'static str); 11] = [
        (Self::Classic, "Classic"),
        (Self::Neon, "Neon glow"),
        (Self::Aurora, "Aurora"),
        (Self::Stars, "Starfield"),
        (Self::Wave, "Wave"),
        (Self::Shimmer, "Shimmer"),
        (Self::Bounce, "Bounce"),
        (Self::Typewriter, "Typewriter"),
        (Self::Spotlight, "Spotlight"),
        (Self::Embers, "Embers"),
        (Self::Echo, "Echo"),
    ];
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CloseBehavior {
    #[default]
    MinimizeToTray,
    Quit,
}
/// Whose activity Discord shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DiscordSource {
    /// Fourify's own, sent to the Discord app on this computer.
    Own,
    /// The one Discord gets from the Spotify account. Services like Lanyard read it too.
    /// Fourify: the default, so Discord shows the usual "Listening to Spotify" card.
    #[default]
    Spotify,
}
/// How the library column shows what is saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LibraryView {
    CompactList,
    #[default]
    List,
    CompactGrid,
    Grid,
}
impl LibraryView {
    pub const ALL: [(Self, &'static str, Icon); 4] = [
        (Self::CompactList, "Compact list", Icon::ListCompact),
        (Self::List, "Default list", Icon::List),
        (Self::CompactGrid, "Compact grid", Icon::GridSmall),
        (Self::Grid, "Default grid", Icon::Grid),
    ];
    pub fn icon(self) -> Icon {
        match self {
            Self::List if css::spotify() => Icon::Listing,
            _ => Self::ALL[self as usize].2,
        }
    }
}
/// Order of the library. Pinned entries stay on top in all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LibrarySort {
    #[default]
    Recents,
    Added,
    Name,
    Creator,
}
impl LibrarySort {
    pub const ALL: [(Self, &'static str); 4] = [(Self::Recents, "Recents"), (Self::Added, "Recently added"), (Self::Name, "Alphabetical"), (Self::Creator, "Creator")];
}
/// Sizes of the interface, the same steps as in Spotify. The usual one is in the middle.
const ZOOM: [f32; 7] = [0.7, 0.8, 0.9, 1., 1.1, 1.2, 1.3];
/// Steps there are in either direction.
pub const ZOOM_STEPS: i8 = 3;
/// The factor `steps` away from the usual size.
pub fn zoom(steps: i8) -> f32 {
    ZOOM[(ZOOM_STEPS + steps.clamp(-ZOOM_STEPS, ZOOM_STEPS)) as usize]
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSort {
    #[default]
    Custom,
    Title,
    Artist,
    Album,
    Added,
    Duration,
}
impl PlaylistSort {
    pub fn default_desc(self) -> bool {
        matches!(self, Self::Added)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlaylistSortSetting {
    pub key: PlaylistSort,
    pub desc: bool,
}
impl PlaylistSortSetting {
    pub fn new(key: PlaylistSort) -> Self {
        Self {
            key,
            desc: key.default_desc(),
        }
    }
}
pub const PLAYLIST_SORTS: [PlaylistSort; 6] = [
    PlaylistSort::Custom,
    PlaylistSort::Title,
    PlaylistSort::Artist,
    PlaylistSort::Album,
    PlaylistSort::Added,
    PlaylistSort::Duration,
];
/// Order of a podcast's episodes. Oldest first unless the listener picks otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeSort {
    #[default]
    Oldest,
    Newest,
}
impl EpisodeSort {
    pub const ALL: [Self; 2] = [Self::Oldest, Self::Newest];
    pub fn label(self) -> &'static str {
        match self {
            Self::Oldest => tr("Oldest first"),
            Self::Newest => tr("Newest first"),
        }
    }
}
pub const LIKED_SORTS: [PlaylistSort; 5] = [
    PlaylistSort::Added,
    PlaylistSort::Title,
    PlaylistSort::Artist,
    PlaylistSort::Album,
    PlaylistSort::Duration,
];
pub fn playlist_sort_label(key: PlaylistSort, liked: bool) -> &'static str {
    match key {
        PlaylistSort::Custom => tr("Custom order"),
        PlaylistSort::Title => tr("Title"),
        PlaylistSort::Artist => tr("Artist"),
        PlaylistSort::Album => tr("Album"),
        PlaylistSort::Added if liked => tr("Recently added"),
        PlaylistSort::Added => tr("Added to playlist"),
        PlaylistSort::Duration => tr("Duration"),
    }
}
pub fn playlist_sort_order(tracks: &[Track], setting: PlaylistSortSetting) -> Vec<usize> {
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    if setting.key == PlaylistSort::Custom || tracks.len() < 2 {
        return order;
    }
    let desc = setting.desc;
    order.sort_by(|&ia, &ib| {
        let a = &tracks[ia];
        let b = &tracks[ib];
        let cmp = match setting.key {
            PlaylistSort::Custom => std::cmp::Ordering::Equal,
            PlaylistSort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            PlaylistSort::Artist => a
                .artist_names
                .to_lowercase()
                .cmp(&b.artist_names.to_lowercase()),
            PlaylistSort::Album => {
                let an = a.album.as_ref().map_or("", |x| x.name.as_str());
                let bn = b.album.as_ref().map_or("", |x| x.name.as_str());
                an.to_lowercase().cmp(&bn.to_lowercase())
            }
            PlaylistSort::Added => {
                return match (a.added_at.is_empty(), b.added_at.is_empty()) {
                    (true, true) => std::cmp::Ordering::Equal,
                    (true, false) => std::cmp::Ordering::Greater,
                    (false, true) => std::cmp::Ordering::Less,
                    _ if desc => b.added_at.cmp(&a.added_at),
                    _ => a.added_at.cmp(&b.added_at),
                };
            }
            PlaylistSort::Duration => a.duration_ms.cmp(&b.duration_ms),
        };
        if desc {
            cmp.reverse()
        } else {
            cmp
        }
    });
    order
}
/// What is open in the window, so that the app opens the way it was closed.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Left {
    /// The page, or the last one before it that is there again after a start.
    pub page: Option<Route>,
    /// The panel on the right.
    pub pane: Pane,
    pub queue_tab: u8,
    /// The library was opened by hand where the window folds it.
    pub library: bool,
}
impl Left {
    /// The page to open again: this one, or the last one before it that is there after a start.
    pub fn page_of<'a>(now: &'a Route, past: &'a [Route]) -> Option<&'a Route> {
        std::iter::once(now).chain(past.iter().rev()).find(|r| r.comes_back())
    }
}
/// Something a later version wrote and this one does not know is the usual value, and not a reason to
/// lose all the settings.
fn or_usual<'de, D: serde::Deserializer<'de>, T: Default + serde::de::DeserializeOwned>(d: D) -> Result<T, D::Error> {
    let value = <serde_json::Value as serde::Deserialize>::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Extras {
    /// Version of the interface. `None` until the listener has chosen one.
    #[serde(deserialize_with = "or_usual")]
    pub skin: Option<Skin>,
    #[serde(deserialize_with = "or_usual")]
    pub left: Left,
    pub last_volume: Option<f32>,
    pub history: Vec<String>,
    /// Songs played here, the latest first.
    pub played: Vec<RecentItem>,
    pub discord: bool,
    pub discord_migrated: bool,
    pub discord_source: DiscordSource,
    pub reduce: bool,
    /// The library is folded to covers.
    pub compact: bool,
    pub library_view: LibraryView,
    pub library_sort: LibrarySort,
    /// Width the listener gave the library. 0 is the usual one.
    pub library_width: f32,
    /// Width the listener gave the panel on the right of the Spotify version. 0 is the usual one.
    pub side_width: f32,
    /// Steps larger or smaller than usual, for [`zoom`].
    pub zoom: i8,
    pub eco: bool,
    pub fps_limit: FpsLimit,
    pub close_behavior: CloseBehavior,
    pub plain: bool,
    pub output: Option<String>,
    pub audio_quality: AudioQuality,
    pub download_quality: AudioQuality,
    pub quality_split: bool,
    /// Change it with [`Desk::set_artwork`].
    pub artwork: ArtworkQuality,
    #[serde(default)]
    pub language: Option<Language>,
    pub no_keys: bool,
    /// Keys the listener gave to actions in the window.
    pub shortcuts: shortcuts::Shortcuts,
    /// Shortcuts that work in other windows too.
    #[serde(default)]
    pub hotkeys: bool,
    pub custom_css: bool,
    /// The file name of the theme over the version. Without one the version is as it comes.
    #[serde(default)]
    pub custom: Option<String>,
    /// The color theme of a version that still had some. [`themes::settle`] finds a place for it.
    #[serde(skip_serializing)]
    pub theme: Option<String>,
    /// The background of the theme instead of the cover of the song, in the glass version.
    #[serde(default)]
    pub theme_background: bool,
    /// Element color overrides shared by both interface versions.
    #[serde(default)]
    pub colors: crate::css::ThemeColors,
    pub glass: glass::GlassStyle,
    pub skip_dj_speech: bool,
    /// How fast songs play, and in what room.
    #[serde(deserialize_with = "or_usual")]
    pub pace: pace::Pace,
    #[serde(default)]
    pub dj_access: Option<bool>,
    pub connect_id: String,
    #[serde(default = "normal_size")]
    pub lyric_size: usize,
    pub offset: i32,
    pub lyric_mode: LyricMode,
    /// Animation of the big (full screen) lyrics.
    #[serde(default)]
    pub lyric_fx: LyricFx,
    /// Lyrics show a translation into the language of the app under each line.
    pub translate_lyrics: bool,
    /// No notification of the system when an artist one follows puts out something new.
    pub no_release_alerts: bool,
    /// This Fourify is not in the anonymous counts of [`crate::pulse`].
    pub no_counts: bool,
    /// `spotify:` links, from a browser or Discord say, open the Spotify app and not Fourify.
    pub no_spotify_links: bool,
    /// Places taken out of the line above the page, by their English names. Settings lead to each.
    #[serde(default)]
    pub hidden_places: Vec<String>,
    /// From before there were modes. [`Desk::new`] turns it into one.
    #[serde(skip_serializing)]
    pub no_sweep: bool,
    /// Offline cache of search-history entities; listening history is separate.
    #[serde(default)]
    pub local_recent: Vec<RecentItem>,
    #[serde(default)]
    pub search_history_v2: bool,
    #[serde(default)]
    pub hidden_recent: Vec<String>,
    #[serde(default)]
    pub blocked_artists: Vec<String>,
    /// Songs play as loud as they were made, and not all alike.
    pub no_even: bool,
    pub eq_enabled: bool,
    #[serde(default = "flat_eq")]
    pub eq_gains: [f32; EQ_BANDS],
    pub eq_preset: usize,
    pub eq_pro: bool,
    pub eq_detail: [f32; 6],
    pub eq_preamp: Option<f32>,
    pub eq_no_spectrum: bool,
    #[serde(
        default,
        alias = "eq_underwater",
        deserialize_with = "crate::equalizer::deserialize_effect_index"
    )]
    pub eq_effect: u8,
    pub eq_saved: Vec<(String, equalizer::Curve)>,
    pub eq_devices: HashMap<String, equalizer::Profile>,
    pub eq_name: Option<String>,
    #[serde(default)]
    pub playlist_sort: HashMap<String, PlaylistSortSetting>,
    /// Episode order picked per podcast. Missing means oldest first.
    #[serde(default)]
    pub show_sort: HashMap<String, EpisodeSort>,
    /// Playlists whose songs go over into each other, by URI.
    pub mixes: HashMap<String, mixer::Mix>,
    /// Whether the new Mix effects and looping controls were opted into.
    #[serde(default)]
    pub mix_effects: bool,
    /// Local cover images (playlist URI -> file path inside the data dir).
    #[serde(default)]
    pub playlist_covers: HashMap<String, String>,
    /// Folder track downloads are saved to. `None` means the system Downloads folder.
    #[serde(default)]
    pub download_dir: Option<String>,
}
fn normal_size() -> usize {
    1
}
fn flat_eq() -> [f32; EQ_BANDS] {
    [0.0; EQ_BANDS]
}
pub const EQ_CUSTOM: usize = EQ_PRESETS.len();
pub const EQ_PRESETS: &[(&str, [f32; EQ_BANDS])] = &[
    ("Flat", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Acoustic", [4.0, 3.0, 1.0, 1.5, 2.5, 2.0]),
    ("Bass Booster", [5.0, 4.0, 3.0, 1.0, 0.0, 0.0]),
    ("Bass Reducer", [-3.0, -3.0, -1.0, 0.0, 0.0, 0.0]),
    ("Classical", [4.0, 3.0, 0.0, 0.0, 0.0, 3.0]),
    ("Dance", [5.0, 3.0, 0.0, 1.0, 3.0, 4.0]),
    ("Deep", [4.0, 2.0, 0.0, 1.0, 3.0, 2.0]),
    ("Electronic", [4.0, 2.0, 0.0, 0.0, 3.0, 5.0]),
    ("Hip-Hop", [5.0, 3.0, 0.0, 1.0, 2.0, 1.0]),
    ("Jazz", [3.0, 1.0, 0.0, 1.0, 2.0, 3.0]),
    ("Latin", [3.0, 0.0, 0.0, 1.0, 3.0, 4.0]),
    ("Loudness", [5.0, 3.0, 0.0, 0.0, 3.0, 4.0]),
    ("Lounge", [3.0, 0.0, 0.0, 0.0, 2.0, 3.0]),
    ("Piano", [3.0, 1.0, 0.0, 1.0, 2.0, 3.0]),
    ("Pop", [-1.0, -1.0, 2.0, 3.0, 2.0, 0.0]),
    ("R&B", [4.0, 2.0, 0.0, 1.0, 2.0, 1.0]),
    ("Rock", [4.0, 2.0, 0.0, 1.0, 3.0, 4.0]),
    ("Small Speakers", [4.0, 2.0, 0.0, -1.0, -2.0, -2.0]),
    ("Spoken Word", [-2.0, -1.0, 0.0, 2.0, 3.0, 1.0]),
    ("Treble Booster", [0.0, 0.0, 0.0, 1.0, 3.0, 5.0]),
    ("Treble Reducer", [0.0, 0.0, 0.0, -2.0, -3.0, -3.0]),
    ("Vocal Booster", [-1.0, -2.0, 0.0, 3.0, 3.0, 2.0]),
];
/// Whether Fourify can show its own card in Discord: that needs the Discord app of a computer.
/// A phone has none, so Discord shows the Spotify card there, from what Spotify is told plays.
pub const DESKTOP_DISCORD: bool = !cfg!(target_os = "android");

impl Extras {
    /// Rich Presence is on by default now that Fourify ships a built-in Discord
    /// application. Existing configs predate the marker and migrate once;
    /// turning the toggle off afterwards is preserved.
    /// Whether Fourify sends its own activity to Discord.
    pub fn own_presence(&self) -> bool {
        DESKTOP_DISCORD && self.discord && self.discord_source == DiscordSource::Own
    }
    /// Whether Fourify sends its own activity for what the Spotify card cannot show: songs of
    /// YouTube Music and files of this computer.
    pub fn fill_presence(&self) -> bool {
        DESKTOP_DISCORD && self.discord && self.discord_source == DiscordSource::Spotify
    }
    /// Spotify passes on what plays to Discord unless the session is private.
    pub fn private_session(&self) -> bool {
        !self.discord || DESKTOP_DISCORD && self.discord_source == DiscordSource::Own
    }
    pub fn migrate_discord_default(&mut self) -> bool {
        if self.discord_migrated {
            return false;
        }
        self.discord_migrated = true;
        self.discord = true;
        true
    }
    pub fn toggle_mute(&mut self, current: f32) -> f32 {
        if current > 0.0 {
            self.last_volume = Some(current);
            0.0
        } else {
            self.last_volume.unwrap_or(0.3)
        }
    }

    pub fn remember(&mut self, q: &str) {
        if q.trim().is_empty() {
            return;
        }
        self.history.retain(|s| !s.eq_ignore_ascii_case(q));
        self.history.insert(0, q.into());
        self.history.truncate(10)
    }
}
pub type Pages = HashMap<Route, Arc<Page>>;
/// A horizontal shelf being dragged with the mouse.
#[derive(Clone, Debug)]
pub struct StripDrag {
    pub key: String,
    pub active: bool,
    pub origin: Vec2,
    pub start_scroll: f32,
    pub last_x: f32,
    pub last_time: f64,
    pub velocity: f32,
}
/// Momentum left after a horizontal shelf is released.
#[derive(Clone, Debug)]
pub struct StripInertia {
    pub key: String,
    pub scroll: f32,
    pub velocity: f32,
}
impl StripInertia {
    /// Advances momentum by `dt`, stopping at either end, and returns the new offset.
    pub fn step(&mut self, dt: f32, max: f32) -> f32 {
        if dt <= 0.0 || max <= 0.0 || self.velocity.abs() <= 15.0 {
            self.velocity = 0.0;
            self.scroll = self.scroll.clamp(0.0, max.max(0.0));
            return self.scroll;
        }
        self.scroll = (self.scroll + self.velocity * dt).clamp(0.0, max);
        if (self.scroll <= 0.0 && self.velocity < 0.0)
            || (self.scroll >= max && self.velocity > 0.0)
        {
            self.velocity = 0.0;
        }
        self.velocity *= (-dt * 4.0).exp();
        if self.velocity.abs() <= 15.0 {
            self.velocity = 0.0;
        }
        self.scroll
    }
    pub fn moving(&self) -> bool {
        self.velocity != 0.0
    }
}
#[derive(Default)]
pub struct View {
    pub stats: stats::Board,
    pub compare: compare::Board,
    pub quiz: quiz::Board,
    pub card_seq: u64,
    pub eq: equalizer::Editor,
    pub plan: String,
    pub market: String,
    pub edit_when_ready: Option<String>,
    pub membership: HashMap<String, bool>,
    pub revision: u64,
    pub radio_seq: u64,
    pub remote_ab: connect::RemoteAbRepeat,
    pub mini_requested: bool,
    pub mini_artwork: mini::MiniArtwork,
    pub mini_lyrics: mini::MiniLyricsCache,
    pub recent_start: Option<(String, f64)>,
    pub past: Vec<Route>,
    pub forward: Vec<Route>,
    pub entered: f64,
    pub query: String,
    pub search_at: Option<f64>,
    pub focus_search: bool,
    /// Some text field has the keyboard, so letters are not shortcuts.
    pub editing: bool,
    /// What is typed into the invite field of the Jam.
    pub jam_invite: String,
    /// Auto-advance as the listener had it, while following a host keeps it off.
    pub jam_advance: Option<bool>,
    /// What the player was last told about how songs sound.
    pub sound: rustify_player::Sound,
    /// The menu behind More shows the speed and the reverb.
    pub more_pace: bool,
    /// What to tell a guest whose press the host does not let through.
    pub jam_notice: Option<&'static str>,
    /// The search field has it.
    pub searching: bool,
    /// Library filter, an index into `library::KINDS`. `None` shows everything.
    pub kind: Option<usize>,
    /// The library entry Tab lands on. Up and Down move it, so the list is one stop, not forty.
    pub shelf_row: usize,
    /// The filtered library, the whole one and the open folder, in order. Kept until something
    /// they depend on changes.
    pub found: [Option<library::Found>; 3],
    /// The search of the library alone: whether it is open, has the keyboard, and what it says.
    pub library_search: bool,
    pub library_typing: bool,
    pub library_focus: bool,
    pub library_query: String,
    /// The open tab of the settings, and the search that looks through all of them.
    pub settings_tab: settings::Tab,
    pub settings_query: String,
    /// What the system says about this machine, once the settings have asked.
    pub machine: Option<Vec<(&'static str, String)>>,
    /// The button that the menu of sort orders and views grows from.
    pub library_sort: Rect,
    /// The list that played last, and since when which ones did. Spotify learns that later.
    /// When what is on an open page of the library had played last. It stays in its place there, and
    /// moves up with the next visit.
    pub library_plays: HashMap<Route, HashMap<String, String>>,
    pub library_last: String,
    pub library_played: HashMap<String, String>,
    /// When the library was last read. What changed on another device, a Blend made on the phone
    /// say, comes in with the next read.
    pub library_read: Option<std::time::Instant>,
    /// The window had the keyboard in the frame before.
    pub had_focus: bool,
    /// The short link of Spotify that was put in the search, while spotify.link is asked where it
    /// leads.
    pub short_link: Option<String>,
    /// The library shows covers only.
    pub rail: bool,
    /// The window is narrow enough to fold the library by itself, and the listener opened it.
    pub library_narrow: bool,
    pub library_open: bool,
    /// The window is too narrow for the library to open at all, as in a small tile.
    pub library_stuck: bool,
    /// The button above the page for the places without room there, and how many come before them.
    pub more_places: Option<(Rect, usize)>,
    /// How the player of the island version is.
    pub island: island::Island,
    /// Where the edge of the library was drawn, and how far it is dragged, past limits too.
    pub library_edge: Rect,
    pub library_pull: f32,
    /// How wide it was when its edge was pressed.
    pub library_grabbed: f32,
    /// Lists and texts that were asked to show everything.
    pub opened: HashSet<String>,
    /// Home categories stay in place while the next one loads.
    pub chips: Vec<HomeChip>,
    /// The Home facet that is sliding out while another one slides in.
    pub home_prev: Option<HomeData>,
    pub home_dir: f32,
    pub home_at: f64,
    /// Glass that floats over the page: the player, the parts of the line above the page, and the
    /// editor of a transition.
    pub floating: [Rect; 5],
    /// How far the page is scrolled.
    pub page_scroll: f32,
    /// Horizontal shelf being dragged, and the momentum after letting go.
    pub strip_drag: Option<StripDrag>,
    pub strip_inertia: Option<StripInertia>,
    /// The line of buttons in the head of a list, where the Spotify version puts its sort order.
    /// What the buttons in the head of a page leave of their line.
    pub head_actions: Rect,
    /// What the sidebar showed last, and what fades out of it since `pane_at`.
    pub pane_seen: Option<Pane>,
    pub pane_prev: Option<Pane>,
    pub pane_at: f64,
    /// The pointer is on the strip that opens the song, and how far a drag has pulled the panel.
    pub side_peek: bool,
    pub side_pull: f32,
    /// 0 for the queue, 1 for what was played before.
    pub queue_tab: u8,
    pub queue_tab_at: f64,
    /// Credits of the song in the sidebar, once they are there.
    pub side_credits: (String, Option<TrackCredits>),
    /// The song that went into the played ones last.
    pub played_last: String,
    /// The button the player menu grows from, and whether volume is in reach without it.
    pub more: Rect,
    pub more_has_volume: bool,
    pub local_filter: String,
    /// The search in the songs of a playlist, while it is open.
    pub find: Option<find::Find>,
    pub files_tab: u8,
    pub pane: Pane,
    pub last_pane: Pane,
    pub expanded: bool,
    pub seek: Option<f32>,
    pub menu: Option<menus::Menu>,
    pub menu_pos: Vec2,
    /// The button it grows from. Without one it does so from the pointer.
    pub menu_anchor: Option<Rect>,
    pub menu_time: f64,
    pub menu_focus: bool,
    pub menu_exit: Option<menus::MenuExit>,
    /// What the keyboard opened the menu from, which gets the focus back.
    pub menu_from: Option<Id>,
    pub submenu: Option<menus::Submenu>,
    pub submenu_pos: Vec2,
    pub submenu_anchor: Rect,
    pub submenu_time: f64,
    /// It flows back into its line.
    pub submenu_leaves: bool,
    /// The line of the menu it belongs to.
    pub submenu_from: Option<Id>,
    pub right_targets: Vec<(Rect, menus::Menu)>,
    /// How many of them belong to the page, and so lie under the player.
    pub page_targets: usize,
    pub create_add_track: Option<Track>,
    pub sleep: Option<SleepTimer>,
    pub credits: Option<credits::Modal>,
    /// The card being made to share, and then shown.
    pub share: Option<share::Preview>,
    pub logout: bool,
    pub proxy: proxy::Form,
    /// The proxy changed, so the session has to be built again.
    pub reconnect: bool,
    /// Settings asked for it, and says this once it is done. `Fourify::update` has the window and
    /// the timings it needs.
    pub copy_debug_info: Option<&'static str>,
    pub check: crate::check::Check,
    /// The check has more to show than before, and where that ends on the screen.
    pub check_new: bool,
    pub check_end: Option<f32>,
    /// The timings of the last frames, for that.
    pub frames: crate::debug_info::Frames,
    pub cache_bytes: Option<u64>,
    pub scanning: bool,
    pub rescan: bool,
    /// Songs are being copied into Fourify.
    pub importing: bool,
    /// Files dropped on the window, imported together once the drop is over.
    pub dropped: Vec<PathBuf>,
    /// The settings could not be written the last time.
    pub unsaved: bool,
    /// Checksums of the preferences and the interface settings as they were last saved.
    pub saved: [u64; 2],
    pub error_serial: u64,
    pub empty_next_serial: u64,
    pub finished: u64,
    pub saved_at: f64,
    pub snapshot_ready: bool,
    /// What Discord was last told: the song, when it began (ms) and its length.
    pub last_presence: Option<(String, i64, u64)>,
    /// Whether Discord gets Fourify's own activity. The settings can be ahead of it, see
    /// `Desk::discord_changed`.
    pub own_presence: bool,
    /// Whether it gets Fourify's activity for what the Spotify card cannot show, the same way.
    pub fill_presence: bool,
    pub discord_changed: Option<std::time::Instant>,
    pub discord_due: Option<std::time::Instant>,
    pub pending_play: Option<Route>,
    pub restore: Option<Route>,
    pub started: bool,
    pub outputs: Option<Vec<(String, String)>>,
    pub fullscreen: bool,
    /// What `Desk::look` was made from.
    pub look_from: Option<(Skin, glass::GlassStyle, [Option<f32>; crate::css::SIZES.len()])>,
    pub media_tried: bool,
    pub hotkeys_tried: bool,
    pub media_error: bool,
    pub stage: stage::Stage,
    pub loading_done: Option<f64>,
    pub loading_out_from: f32,
    pub loading_since: Option<f64>,
    pub page_in_at: f64,
    /// The last page that was there, which the background goes by.
    pub wall_route: Option<Route>,
    pub cover_morph: Option<CoverMorph>,
    pub morph_back: Option<MorphBack>,
    pub flight: Option<Flight>,
    /// The action that waits for its new keys.
    pub recording: Option<shortcuts::Action>,
    pub hero_current: Option<(Route, Rect)>,
    /// The picture that flew to the head of a page, and until when. It stays there until the page
    /// has loaded its own, which may be another file.
    pub hero_stand: Option<(Route, ImageId, f64)>,
    pub rendering_old: bool,
    pub search_history_open: bool,
    pub search_rect: Rect,
    pub search_id: Option<Id>,
    pub history_searches: Vec<RecentItem>,
    pub history_loading: bool,
    pub history_at: f64,
    /// Kind of results the search page is narrowed to.
    pub search_kind: &'static str,
    pub search_filter: usize,
    /// When the current UI language was picked, for the fade/slide swap.
    pub lang_at: f64,
    /// Scroll position of each search page and filter. The state of a scroll
    /// area is forgotten when it is not drawn for a while.
    pub search_scroll: HashMap<(Route, usize), Place>,
    /// Where the endless list of the search page drawn last starts on screen.
    pub search_list: Option<(ListKind, f32)>,
    pub search_loading: HashSet<(Route, SearchGroup)>,
    pub search_errors: HashMap<(Route, SearchGroup), &'static str>,
    pub transition: Transition,
    pub transition_at: f64,
    pub next_transition: Option<Transition>,
    pub side_index: usize,
    pub prev_route: Option<Route>,
    pub prev_page: Option<Arc<Page>>,
    pub artist_modal: Option<ArtistModal>,
    pub artist_years: HashMap<String, Option<u32>>,
    /// All the songs of an artist, to play on after their popular ones, for this run of the app.
    pub artist_songs: HashMap<String, Arc<Vec<Track>>>,
    /// The play of an artist that waits for all their songs, by its `radio_seq`, and the songs it
    /// has already, by [`rustify_core::catalog::song_key`].
    pub artist_wait: Option<(u64, HashSet<String>)>,
    pub bar_old: Option<Track>,
    /// The format label of the song sliding out in the player bar.
    pub bar_old_format: String,
    pub bar_since: f64,
    pub bar_sign: f32,
    pub player_more: Option<Rect>,
    pub connect: connect::ConnectState,
    pub remote_tracks: HashMap<String, Track>,
    pub connect_fetching: HashSet<String>,
    pub connect_skipped: HashSet<String>,
    pub connect_fetch_at: f64,
    pub connect_remote: String,
    pub connect_prefetched: String,
    pub connect_pending: Option<(String, f64)>,
    pub connect_volume: Option<RemoteVolume>,
    pub connect_active: Option<connect::DeviceView>,
    pub connect_prev_active: Option<connect::DeviceView>,
    pub connect_switch_at: f64,
    /// Track export to a folder the listener can open in any player.
    pub export: Option<offline::ActiveExport>,
    pub export_queue: Vec<offline::ExportRequest>,
    pub export_seq: u64,
    pub pending_download_pick: Option<offline::ExportPick>,
    /// Track selection mode in the song table.
    pub selecting: bool,
    pub selection_uri: String,
    pub selected_tracks: HashSet<String>,
    pub selection_anchor: Option<usize>,
    /// Lines of the lyrics being picked for a card.
    pub lyric_pick: Option<verse::LyricPick>,
    /// The card asked for: the song and the lines of its lyrics, as indices into their `lines` in
    /// the order they are sung. The overlays take it from here and make the card.
    pub lyric_card: Option<(String, Vec<usize>)>,
    /// Translations of the lyrics of songs, by song.
    pub translations: HashMap<String, verse::Translated>,
    /// The song whose translation was just asked for, which hears it when there is none to show.
    pub translate_asked: Option<String>,
    /// The cleaner of a playlist, while it is open.
    pub cleanup: Option<cleanup::Modal>,
    /// What the task that looks for new releases shares with the window.
    pub release_watch: Option<Arc<new_releases::Watch>>,
    /// The library page the artists it looks at came from.
    pub release_library: usize,
}
/// An endless list on the search page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListKind {
    Tracks,
    /// Covers close to `wish` wide, `gap` apart.
    Cards { wish: f32, gap: f32 },
}
impl ListKind {
    /// Items in a row and the height of a row, in a list this wide.
    pub fn rows(self, width: f32) -> (usize, f32) {
        match self {
            Self::Tracks => (1, 60.),
            Self::Cards { wish, gap } => {
                let (count, _, h) = tiles(width, wish, gap);
                (count, h + gap + 2.)
            }
        }
    }
}
/// Covers about `wish` wide with their names below, as many in a row as fit: their number, the
/// width of one, and its height with the name.
pub fn tiles(width: f32, wish: f32, gap: f32) -> (usize, f32, f32) {
    let count = ((width + gap) / (wish + gap)).round().max(2.) as usize;
    let size = (width + gap) / count as f32 - gap;
    (count, size, size + 46.)
}
/// A scroll position that stays at the same item when the width changes, and
/// with it the number of cards in a row.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    pub y: f32,
    /// The list, and where it starts in the content.
    list: Option<(ListKind, f32)>,
    width: f32,
    /// The item at the top, and how much of its row is scrolled away. There is
    /// none while the page is above the list.
    pub item: Option<usize>,
    part: f32,
}
impl Place {
    /// Takes over a position the reader scrolled to. The item stays the same
    /// if the position did, so going through several widths adds up to nothing.
    pub fn scrolled(&mut self, y: f32) {
        if (y - self.y).abs() <= 0.5 {
            return;
        }
        self.y = y;
        self.item = None;
        if let Some((kind, top)) = self.list.filter(|(_, top)| y > *top) {
            let (count, height) = kind.rows(self.width);
            let row = ((y - top) / height).round();
            self.item = Some(row as usize * count);
            self.part = (y - top) / height - row;
        }
    }
    /// Notes the layout of this frame. Returns `true` if the position moved.
    pub fn laid_out(&mut self, list: Option<(ListKind, f32)>, width: f32) -> bool {
        let same = self.width == width
            && match (self.list, list) {
                (Some((a, x)), Some((b, y))) => a == b && (x - y).abs() <= 1.,
                (a, b) => a == b,
            };
        if same {
            return false;
        }
        let old = self.y;
        let first = self.list.is_none();
        (self.list, self.width) = (list, width);
        if first {
            self.y = f32::NEG_INFINITY;
            self.scrolled(old);
        } else if let (Some(item), Some((kind, top))) = (self.item, list) {
            let (count, height) = kind.rows(width);
            self.y = (top + ((item / count) as f32 + self.part) * height).max(0.);
        }
        (self.y - old).abs() > 0.5
    }
    pub fn resized(&mut self, width: f32) -> bool {
        self.laid_out(self.list, width)
    }
}
#[derive(Clone)]
pub struct RemoteVolume {
    pub target: String,
    pub value: f32,
    pub changed_at: f64,
    pub sent_at: f64,
}
pub enum SleepTimer {
    Minutes {
        until: std::time::Instant,
        minutes: u64,
    },
    EndOfTrack {
        uri: String,
    },
}

pub fn friendly(e: &str) -> &'static str {
    if e.starts_with("Transition preview") {
        tr("Transition preview unavailable")
    } else if e.contains("http status 429") {
        tr("Spotify rate limit reached. Wait a minute and try again.")
    } else if e.contains("http status 403") {
        tr("This track can’t be played on your account. It may be restricted by explicit-content settings, unavailable in your region, or require Premium.")
    } else if e.contains("http status 401")
        || e.contains("token refresh failed")
        || e.contains("no access token")
    {
        tr("Session expired. Sign in again from Settings.")
    } else if e.contains("http status 5") {
        if connect::PHONE {
            tr("Spotify’s server has a problem right now. Try again later. Songs saved on this phone still play.")
        } else {
            tr("Spotify’s server has a problem right now. Try again later. Songs saved on this computer still play.")
        }
    } else if e.contains("output") {
        tr("Check your audio output device and try again.")
    } else if e.contains("local file") {
        tr("File unavailable. Rescan your music folders.")
    } else if e.contains("http error") {
        tr("Couldn’t connect. “Check connection” in Settings says why.")
    } else if e.contains("http status 404") {
        tr("Spotify doesn’t have this any more, or it is private.")
    } else if e.contains("yt-dlp") || e.contains("YouTube") {
        tr("YouTube Music didn’t answer as expected. Try again later.")
    } else if e.contains("Decode error") {
        tr("The audio of this song couldn’t be read. Play it again.")
    } else if e.contains("cannot be played") {
        tr("This song can’t be played.")
    } else {
        tr("Something unexpected went wrong. Try again, and update Fourify if it stays.")
    }
}
/// Order of the places in the library column. Pages slide in from the side they are on.

fn parse_iso_seconds(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |start: usize, len: usize| -> Option<i64> {
        std::str::from_utf8(&b[start..start + len]).ok()?.parse().ok()
    };
    let (y, m, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hh, mm, ss) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3_600 + mm * 60 + ss)
}

pub(crate) use rustify_core::time_zone::{civil_from_days, days_from_civil};

fn ago_key(lang: Language, n: i64, unit: &str) -> String {
    match i18n::plural(lang, n.unsigned_abs()) {
        i18n::Plural::One => format!("{{count}} {unit} ago"),
        i18n::Plural::Few => format!("{{count}} {unit}s few ago"),
        i18n::Plural::Many if matches!(lang, Language::Russian | Language::Polish) => format!("{{count}} {unit}s many ago"),
        i18n::Plural::Many => format!("{{count}} {unit}s ago"),
    }
}

pub fn format_added_at(iso: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let Some(ts) = parse_iso_seconds(iso) else {
        return String::new();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let diff = (now - ts).max(0);
    if diff < 60 {
        return tr("Just now").into();
    }
    let lang = i18n::current();
    let (n, unit) = if diff < 3_600 {
        (diff / 60, "minute")
    } else if diff < 86_400 {
        (diff / 3_600, "hour")
    } else if diff < 7 * 86_400 {
        (diff / 86_400, "day")
    } else if diff < 28 * 86_400 {
        (diff / (7 * 86_400), "week")
    } else {
        let (y, m, d) = civil_from_days(ts.div_euclid(86_400));
        if lang == Language::English {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            return format!("{} {}, {}", MONTHS[(m - 1) as usize], d, y);
        }
        if matches!(lang, Language::Spanish | Language::French) {
            return format!("{d:02}/{m:02}/{y}");
        }
        return format!("{d:02}.{m:02}.{y}");
    };
    tf(&ago_key(lang, n, unit), &[("count", &n.to_string())])
}

pub fn sidebar_index(route: &Route) -> Option<usize> {
    match route {
        Route::Home(_) => Some(0),
        Route::Search(_) => Some(1),
        Route::Item(u, _) if u == LIKED => Some(2),
        Route::Recents(_) => Some(3),
        Route::Files => Some(4),
        Route::Themes | Route::Theme(_) => Some(5),
        Route::Stats | Route::Compare(_) => Some(6),
        Route::Quiz => Some(7),
        Route::Library(_) => Some(8),
        _ => None,
    }
}
/// Name of a list or track, with Spotify's built-in ones translated.
pub fn item_title<'a>(uri: &str, title: &'a str) -> &'a str {
    if matches!(uri, COLLECTION_TRACKS_URI | LIKED_SONGS_URI) {
        tr("Liked Songs")
    } else if matches!(title, "Your Episodes" | "Unavailable track" | "Unknown track") {
        tr(title)
    } else {
        title
    }
}
pub fn as_card(t: &Track) -> Card {
    Card {
        uri: t.uri.clone(),
        kind: EntityKind::Track,
        title: t.title.clone(),
        subtitle: t.artist_names.clone(),
        art: t.art.clone(),
        color: t.color,
        round: false,
        track: Some(t.clone()),
    }
}
pub fn recent_item_from_card(c: &Card) -> RecentItem {
    RecentItem {
        uri: c.uri.clone(),
        kind: c.kind,
        title: c.title.clone(),
        subtitle: strip_html(&c.subtitle),
        art: c.art.clone(),
        color: c.color,
        added_at: String::new(),
    }
}
pub fn recent_item_from_track(t: &Track) -> RecentItem {
    RecentItem {
        uri: t.uri.clone(),
        kind: if t.uri.starts_with("spotify:episode:") {
            EntityKind::Other
        } else {
            EntityKind::Track
        },
        title: t.title.clone(),
        subtitle: t.artist_names.clone(),
        art: t.art.clone(),
        color: t.color,
        added_at: String::new(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_place_stays_at_its_item_through_widths() {
        let cards = ListKind::Cards { wish: 168., gap: 18. };
        let (count, height) = cards.rows(1000.);
        assert!(count == 5 && (height - 251.6).abs() < 0.01, "as the page draws them: {count}, {height}");
        let list = Some((cards, 57.));
        let mut p = Place::default();
        p.scrolled(4000.);
        p.laid_out(list, 1076.);
        let (y, item) = (p.y, p.item.unwrap());
        assert!(y == 4000. && item > 0 && item % 6 == 0);
        // A drawer slides open and shut: every width on the way is drawn.
        for w in (500..=1076).rev().chain(500..=1076) {
            p.resized(w as f32);
            p.scrolled(p.y);
            p.laid_out(list, w as f32);
            let (count, height) = cards.rows(w as f32);
            let top = 57. + (item / count) as f32 * height;
            assert!((p.y - top).abs() <= height * 0.51, "width {w}");
            assert_eq!(p.item, Some(item));
        }
        assert!((p.y - y).abs() < 0.5);

        // Songs keep their row when the shelves above them grow.
        let mut p = Place::default();
        p.scrolled(3000.);
        p.laid_out(Some((ListKind::Tracks, 2000.)), 1076.);
        assert!(p.laid_out(Some((ListKind::Tracks, 2150.)), 900.));
        assert!((p.y - 3150.).abs() < 0.5);
    }

    #[test]
    fn mute_preserves_quiet_volume_across_restart() {
        let mut prefs: Extras = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs.toggle_mute(0.0), 0.3);
        assert_eq!(prefs.toggle_mute(0.02), 0.0);
        let mut restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(restored.toggle_mute(0.0), 0.02);
    }
    #[test]
    fn equalizer_prefs_roundtrip_and_defaults() {
        let mut prefs = Extras::default();
        assert!(!prefs.eq_enabled);
        assert_eq!(prefs.eq_gains, [0.0; EQ_BANDS]);
        assert_eq!(prefs.eq_preset, 0);
        prefs.eq_enabled = true;
        prefs.eq_gains = EQ_PRESETS[2].1;
        prefs.eq_preset = 2;
        let restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert!(restored.eq_enabled);
        assert_eq!(restored.eq_gains, prefs.eq_gains);
        assert_eq!(restored.eq_preset, 2);
        let legacy: Extras = serde_json::from_str("{\"history\":[]}").unwrap();
        assert!(!legacy.eq_enabled);
        assert_eq!(legacy.eq_gains, [0.0; EQ_BANDS]);
        assert_eq!(legacy.eq_preset, 0);
        for (name, gains) in EQ_PRESETS {
            assert!(
                gains.iter().all(|g| g.abs() <= EQ_MAX_DB),
                "preset {name} out of range"
            );
        }
    }
    #[test]
    fn discord_defaults_on_with_one_time_opt_out() {
        let mut fresh = Extras::default();
        assert!(!fresh.discord_migrated);
        assert!(fresh.migrate_discord_default());
        assert!(fresh.discord);
        assert!(!fresh.migrate_discord_default());
        fresh.discord = false;
        let mut restored: Extras =
            serde_json::from_slice(&serde_json::to_vec(&fresh).unwrap()).unwrap();
        assert!(!restored.migrate_discord_default());
        assert!(!restored.discord);
        let mut legacy: Extras = serde_json::from_str("{\"discord\":false}").unwrap();
        assert!(legacy.migrate_discord_default());
        assert!(legacy.discord);
    }
    #[test]
    fn discord_shows_one_activity_at_a_time() {
        let mut e: Extras = serde_json::from_str("{\"discord\":true}").unwrap();
        assert_eq!(e.discord_source, DiscordSource::Spotify);
        assert!(!e.own_presence() && e.fill_presence() && !e.private_session());
        e.discord_source = DiscordSource::Own;
        let mut e: Extras = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        assert!(e.own_presence() && !e.fill_presence() && e.private_session());
        e.discord = false;
        assert!(!e.own_presence() && !e.fill_presence() && e.private_session());
        e.discord_source = DiscordSource::Spotify;
        assert!(!e.fill_presence());
        // Switches of before, now always on, are left behind.
        let old: Extras = serde_json::from_str("{\"no_connect\":true,\"youtube_music\":false,\"discord\":true}").unwrap();
        assert!(old.discord && old.fill_presence());
    }
    #[test]
    fn links() {
        assert_eq!(
            Route::link("https://open.spotify.com/intl-de/album/abcdef?si=x"),
            Some(Route::item("spotify:album:abcdef"))
        );
        assert_eq!(
            Route::link("spotify:playlist:37i9dQZF1F5p3rmiWPIYgZ"),
            Some(Route::item(LIKED))
        );
        assert_eq!(Route::link("other:track:abc"), None);
        let person = |name: &str| Some(Route::User(format!("spotify:user:{name}")));
        assert_eq!(Route::link("https://open.spotify.com/user/electropos%C3%A9?si=x"), person("electroposé"));
        assert_eq!(Route::link("spotify:user:electroposé"), person("electroposé"));
        assert_eq!(Route::link("spotify:user:some.one_1"), person("some.one_1"));
        for bad in ["spotify:user:", "spotify:user:a%2Fb", "spotify:user:a%4", "spotify:user:a%FF"] {
            assert_eq!(Route::link(bad), None, "{bad}");
        }
        assert_eq!(
            Route::link("spotify:user:a:folder:b"),
            Some(Route::Library("spotify:user:a:folder:b".into()))
        );
    }
    #[test]
    fn links_from_a_browser_or_discord_open_their_page() {
        let track = Some(Route::item("spotify:track:6rqhFgbbKwnb9MLmUQDhG6"));
        for link in [
            "spotify:track:6rqhFgbbKwnb9MLmUQDhG6",
            "spotify:track:6rqhFgbbKwnb9MLmUQDhG6?si=a1b2c3",
            "spotify:track:6rqhFgbbKwnb9MLmUQDhG6:play",
            "spotify://track/6rqhFgbbKwnb9MLmUQDhG6/",
            " spotify:track:6rqhFgbbKwnb9MLmUQDhG6#x ",
        ] {
            assert_eq!(Route::outside(link), track, "{link}");
        }
        assert_eq!(Route::outside("spotify:user:toji:playlist:37i9dQZF1EJGsGJxz09JB2"), Some(Route::item("spotify:playlist:37i9dQZF1EJGsGJxz09JB2")));
        assert_eq!(Route::outside("spotify:user:toji"), Some(Route::User("spotify:user:toji".into())));
        assert_eq!(Route::outside("spotify:album:abc?si=x"), Some(Route::item("spotify:album:abc")));
        // Where a short link from the phone leads.
        let long = "https://open.spotify.com/track/6rqhFgbbKwnb9MLmUQDhG6?si=k&utm_source=copy-link&nd=1&_branch_match_id=link-1";
        assert_eq!(Route::outside(long), track);
        for none in ["spotify:", "spotify://", "spotify:track:", "spotify:home", "fourify://jam/abc/"] {
            assert_eq!(Route::outside(none), None, "{none}");
        }
        // A Blend's link to its playlist opens the playlist. Its invitation has a dialog of its own.
        let blend = Some(Route::item("spotify:playlist:37i9dQZF1EJxyz"));
        assert_eq!(Route::outside("spotify:blend:ci:37i9dQZF1EJxyz"), blend);
        assert_eq!(Route::link("https://open.spotify.com/intl-tr/blend/ci/37i9dQZF1EJxyz?si=a"), blend);
        assert_eq!(Route::outside("spotify:blend:taste-match:AbC12"), None);
        assert_eq!(Route::link("https://open.spotify.com/blend/taste-match/AbC12"), None);
        // What played last can be a kept week of Discover Weekly.
        let week = "fourify:weekly:37i9dQZEVXcA:2026-12-21";
        assert_eq!(Route::link(week), Some(Route::item(week)));
        assert_eq!(Route::link("fourify:weekly:../x:2026-12-21"), None);
    }
    #[test]
    fn frame_rate_limit_defaults_to_adaptive() {
        let extras: Extras = serde_json::from_str("{}").unwrap();
        assert_eq!(extras.fps_limit, FpsLimit::Adaptive);
        assert_eq!(extras.close_behavior, CloseBehavior::MinimizeToTray);
        assert_eq!(extras.audio_quality, AudioQuality::Auto);
        assert_eq!(extras.artwork, ArtworkQuality::Default);
        assert_eq!(extras.language, None);
        assert!(!extras.custom_css);
        assert_eq!(
            FpsLimit::Fps60.interval(),
            Some(std::time::Duration::from_micros(16_666))
        );
        assert_eq!(
            FpsLimit::Fps90.interval(),
            Some(std::time::Duration::from_micros(11_111))
        );
        assert_eq!(FpsLimit::Adaptive.interval(), None);
    }
    #[test]
    fn podcast_order_defaults_to_oldest_and_persists_per_show() {
        let extras: Extras = serde_json::from_str(r#"{"show_sort":{"spotify:show:x":"newest"}}"#).unwrap();
        assert_eq!(extras.show_sort.get("spotify:show:x"), Some(&EpisodeSort::Newest));
        let None = extras.show_sort.get("spotify:show:other") else { panic!("unexpected order") };
        assert_eq!(EpisodeSort::default(), EpisodeSort::Oldest);
        assert_eq!(EpisodeSort::ALL.map(EpisodeSort::label), ["Oldest first", "Newest first"]);
    }
    #[test]
    fn history() {
        let mut x = Extras::default();
        for n in 0..15 {
            x.remember(&n.to_string())
        }
        x.remember("12");
        assert_eq!(x.history.len(), 10);
        assert_eq!(x.history[0], "12");
    }
    #[test]
    fn strip_inertia_moves_decays_and_stops_at_the_end() {
        let mut i = StripInertia {
            key: "albums".into(),
            scroll: 100.0,
            velocity: 800.0,
        };
        let after = i.step(0.016, 10_000.0);
        assert!(after > 100.0 && i.moving());
        let mut last = after;
        for _ in 0..200 {
            let now = i.step(0.016, 10_000.0);
            assert!(now >= last);
            last = now;
        }
        assert!(!i.moving());
        let mut edge = StripInertia {
            key: "albums".into(),
            scroll: 990.0,
            velocity: 900.0,
        };
        assert_eq!(edge.step(0.016, 1000.0), 1000.0);
        assert!(!edge.moving());
        let mut back = StripInertia {
            key: "albums".into(),
            scroll: 10.0,
            velocity: -900.0,
        };
        assert_eq!(back.step(0.016, 1000.0), 0.0);
        assert!(!back.moving());
    }
}
