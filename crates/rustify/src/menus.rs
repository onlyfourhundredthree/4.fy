use super::*;
use actions::{PlaylistPosition as Position, RootlistPosition as Root};
use changes::Change;
use rust_glass::{geometry::smoothstep, widgets::popup::{place, Bubble}};

pub struct MenuExit {
    at: f64,
    confirmed: bool,
    /// What it showed. A choice can change the lines while they are still in sight.
    entries: Vec<Entry>,
}

#[derive(Clone)]
pub enum Menu {
    Create,
    Edit {
        uri: String,
        name: String,
        desc: String,
        folder: bool,
    },
    Delete(String, String),
    Logout,
    Clear,
    Song(Box<Track>, Option<(String, String)>),
    Artist {
        uri: String,
        name: String,
    },
    Library(LibraryItem),
    Details(String, String, bool),
    Move(String),
    /// The menu of a profile: its gear/settings and the "more" button.
    Profile { username: String, own: bool },
    /// Editing the listener's display name.
    ProfileEdit {
        username: String,
        name: String,
        original: String,
        avatar: ImageSet,
        saving: bool,
        error: bool,
    },
    /// An invitation to a Blend, opened from its link. What Spotify says of it comes in a moment.
    Invite {
        id: String,
        invitation: Option<rustify_core::blend::Invitation>,
        joining: bool,
        error: bool,
    },
    /// What can be done with a theme of the listener's folder.
    ThemeFile(String),
    /// Asks for the name of a theme, and what is typed so far.
    ThemeName(themes::Naming, String),
}
impl Menu {
    pub fn track(t: Track, src: Option<(String, String)>) -> Self {
        Self::Song(Box::new(t), src)
    }
    pub fn artist(artist: ArtistRef) -> Self {
        Self::Artist {
            uri: artist.uri,
            name: artist.name,
        }
    }
    pub fn library_item(item: &LibraryItem) -> Self {
        if item.kind == LibraryKind::Artist {
            Self::artist(ArtistRef {
                uri: item.uri.clone(),
                name: item.name.clone(),
            })
        } else {
            Self::Library(item.clone())
        }
    }
    fn key(&self) -> String {
        match self {
            Song(t, src) => format!(
                "song:{}|{}",
                t.uri,
                src.as_ref()
                    .map(|(u, id)| format!("{u}:{id}"))
                    .unwrap_or_default()
            ),
            Artist { uri, .. } => format!("artist:{uri}"),
            Library(i) => format!("library:{}", i.uri),
            Details(u, ..) => format!("details:{u}"),
            Create => "create".into(),
            Edit { uri, folder, .. } => format!("edit:{uri}:{folder}"),
            Delete(u, _) => format!("delete:{u}"),
            Move(u) => format!("move:{u}"),
            Logout => "logout".into(),
            Clear => "clear".into(),
            Profile { username, .. } => format!("profile:{username}"),
            ProfileEdit { username, .. } => format!("profile-edit:{username}"),
            Invite { id, .. } => format!("invite:{id}"),
            ThemeFile(id) => format!("theme:{id}"),
            ThemeName(..) => "theme-name".into(),
        }
    }
    pub fn same_target(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
    pub fn dialog(&self) -> bool {
        matches!(self, Edit { .. } | Delete(..) | Clear | Logout | ProfileEdit { .. } | Invite { .. } | ThemeName(..))
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SleepChoice {
    Minutes(u64),
    EndOfTrack,
    Cancel,
}

pub struct PickState {
    pub track: Track,
    pub query: String,
    pub folder: Option<LibraryItem>,
    pub items: Option<Vec<LibraryItem>>,
    pub loading: bool,
    pub request: u64,
    pub focus: bool,
    pub error: Option<&'static str>,
}
impl PickState {
    fn new(track: Track) -> Self {
        Self {
            track,
            query: String::new(),
            folder: None,
            items: None,
            loading: false,
            request: 0,
            focus: true,
            error: None,
        }
    }
}

pub enum Submenu {
    Sleep,
    Artists(Vec<ArtistRef>),
    Pick(PickState),
}

#[derive(Clone)]
enum SubKind {
    Sleep,
    Artists(Vec<ArtistRef>),
    Pick(Box<Track>),
}

struct Entry {
    icon: Icon,
    label: String,
    action: Option<Do>,
    submenu: Option<SubKind>,
    hint: Option<String>,
    divider: bool,
    danger: bool,
}
impl Entry {
    fn new(icon: Icon, label: impl Into<String>, action: Do) -> Self {
        Self {
            icon,
            label: label.into(),
            action: Some(action),
            submenu: None,
            hint: None,
            divider: false,
            danger: false,
        }
    }
    fn submenu(icon: Icon, label: impl Into<String>, kind: SubKind) -> Self {
        Self {
            icon,
            label: label.into(),
            action: None,
            submenu: Some(kind),
            hint: None,
            divider: false,
            danger: false,
        }
    }
    fn picture(&self) -> Self {
        Self {
            icon: self.icon,
            label: self.label.clone(),
            action: None,
            submenu: self.submenu.clone(),
            hint: self.hint.clone(),
            divider: self.divider,
            danger: self.danger,
        }
    }
    fn divider(mut self) -> Self {
        self.divider = true;
        self
    }
    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

enum Do {
    Open(Route),
    Play(Route),
    Change(Change),
    Copy(String),
    Share(String),
    OpenUrl(String),
    Next(Menu),
    PlayTrack,
    Queue(bool),
    Edit(String),
    Pin(String, bool),
    Sleep(SleepChoice),
    Radio {
        label: String,
        context: String,
        seed: String,
    },
    BlockArtist {
        uri: String,
        name: String,
        blocked: bool,
    },
    Credits(Box<Track>),
    Cover(String),
    CoverReset(String),
    Download(String),
    DownloadTrack(Box<Track>),
    DownloadCancel(String),
    DownloadRemove(String),
    /// Takes an imported song out of Fourify.
    Unimport(String),
    Export {
        tracks: Vec<Track>,
        source: String,
        pick: bool,
    },
    SelectTracks(String),
    EditProfile(String),
    CopyProfile(String),
    LyricCard(String),
    /// The song quiz with the songs of a list: its URI and its name.
    Quiz(String, String),
    /// The cleaner of a playlist: its URI and its name.
    Clean(String, String),
    /// A new invitation to a Blend, whose link is copied to share.
    MakeBlend,
    Theme(String, themes::Act),
    NameTheme(themes::Naming, String),
}
use Menu::*;

pub fn copy(ctx: &mut Context, uri: &str) {
    let youtube = rustify_core::youtube::web_link(uri);
    let link = youtube.unwrap_or_else(|| uri.strip_prefix("spotify:").map_or_else(
        || uri.to_owned(),
        |s| format!("https://open.spotify.com/{}", s.replace(':', "/")),
    ));
    ctx.copy_text(link);
    ctx.toast(Some(Icon::Copy), tr("Link copied"))
}

/// Public link of a profile, with the share id Spotify adds when copying it.
fn profile_link(username: &str) -> String {
    let user = username.strip_prefix("spotify:user:").unwrap_or(username);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let si = nanos ^ (user.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    format!("https://open.spotify.com/user/{user}?si={si:016x}")
}

const ROW_H: f32 = 38.;
const DIVIDER_H: f32 = 9.;
const MENU_PAD: f32 = 10.;
const PICK_W: f32 = 300.;
/// Size of the drop that a menu under the pointer grows from.
const DROP: f32 = 28.;

enum PickAction {
    Back,
    OpenFolder(LibraryItem),
    Add(LibraryItem, Track),
    Create(Track),
}

impl Desk {
    pub fn popup(&mut self, ctx: &mut Context, menu: Menu) {
        if matches!(&menu, Menu::Song(t, _) if t.narration.is_some()) {
            self.open_dj();
            return;
        }
        self.v.menu_focus = matches!(menu, Edit { .. } | ProfileEdit { .. } | ThemeName(..));
        self.v.menu = Some(menu);
        self.v.menu_exit = None;
        self.v.menu_time = ctx.time;
        self.v.menu_pos = ctx.pointer_or(ctx.screen.center());
        self.v.menu_anchor = if ctx.input.secondary_clicked { None } else { pressed_button(ctx) };
        self.v.submenu = None;
        self.v.submenu_time = ctx.time;
        self.v.menu_from = ctx.key_focus().or(self.v.menu_from);
        ctx.set_focus(None);
        ctx.request_repaint()
    }

    /// Next to the button that opened it, or under the pointer.
    fn menu_area(&self, ctx: &Context, size: Vec2) -> Rect {
        match self.v.menu_anchor {
            Some(button) => place(button, size, ctx.screen),
            None => Rect::from_min_size(self.v.menu_pos, size).clamp_inside(ctx.screen.shrink(12.)),
        }
    }

    /// A menu that is on its way out no longer keeps anything from the rest.
    pub fn menu_leaves(&self) -> bool {
        self.v.menu_exit.is_some() && self.v.menu.as_ref().is_some_and(|m| !m.dialog())
    }

    /// Gives the focus back to what the keyboard opened the menu from.
    fn leave_menu(&mut self, ctx: &mut Context) {
        ctx.set_focus(self.v.menu_from.take());
        if ctx.key_focus().is_none() {
            ctx.set_focus(None);
        }
    }

    /// Opens the profile details dialog for the listener's own profile.
    pub fn open_profile_edit(&mut self, ctx: &mut Context, username: &str) {
        let mut data = None;
        for page in self.pages.values() {
            match page.as_ref() {
                Page::User(u) if u.is_current_user || u.username == username => {
                    data = Some((u.display_name.clone(), u.image.clone()));
                    break;
                }
                Page::Profile(u) if u.username == username || u.username.is_empty() => {
                    data = Some((u.display_name.clone(), u.avatar.clone()));
                    break;
                }
                _ => {}
            }
        }
        let (display, avatar) = data.unwrap_or_default();
        let name = if display.is_empty() { username.to_string() } else { display };
        self.popup(
            ctx,
            ProfileEdit {
                username: username.strip_prefix("spotify:user:").unwrap_or(username).to_string(),
                name: name.clone(),
                original: name,
                avatar,
                saving: false,
                error: false,
            },
        );
    }

    /// Opens the invitation to a Blend that `link` names, as the Spotify app would, if it names
    /// one. What Spotify says of it fills the dialog once it comes.
    pub fn open_invitation(&mut self, ctx: &mut Context, link: &str) -> bool {
        let Some(id) = rustify_core::blend::invitation(link) else {
            return false;
        };
        if !self.invite_shown(&id) {
            self.dj_close();
            self.popup(ctx, Invite { id: id.clone(), invitation: None, joining: false, error: false });
            self.jobs.blend_view(id);
        }
        true
    }
    /// Whether the dialog of the invitation `id` is open, and not on its way out.
    pub fn invite_shown(&self, id: &str) -> bool {
        self.v.menu_exit.is_none() && matches!(&self.v.menu, Some(Invite { id: shown, .. }) if shown == id)
    }
    fn options(&self, m: &Menu, ctx: &Context) -> Vec<Entry> {
        let mut list = Vec::new();
        match m {
            Create => {
                for folder in [false, true] {
                    // Between the two, as in Spotify's own menu.
                    if folder {
                        list.push(Entry::new(Icon::Share, tr("New Blend"), Do::MakeBlend));
                    }
                    list.push(Entry::new(
                        if folder { Icon::Folder } else { Icon::Music },
                        if folder {
                            tr("New folder")
                        } else {
                            tr("New playlist")
                        },
                        Do::Next(Edit {
                            uri: String::new(),
                            name: String::new(),
                            desc: String::new(),
                            folder,
                        }),
                    ))
                }
            }
            Song(t, src) => {
                let track = (**t).clone();
                // Spotify knows neither files nor songs of YouTube Music.
                let youtube = rustify_core::youtube::is_track(&track.uri);
                let local = local_files::is_local_uri(&track.uri) || youtube;
                list.push(Entry::new(Icon::Play, tr("Play"), Do::PlayTrack));
                list.push(Entry::new(Icon::Forward, tr("Play next"), Do::Queue(true)));
                if !local {
                    list.push(
                        Entry::submenu(
                            Icon::Plus,
                            tr("Add to playlist"),
                            SubKind::Pick(Box::new(track.clone())),
                        )
                        .divider(),
                    );
                    if track.uri.starts_with("spotify:track:") {
                        let saved = self.saved(&track.uri);
                        list.push(Entry::new(
                            Icon::Heart,
                            if saved {
                                tr("Remove from Liked Songs")
                            } else {
                                tr("Add to Liked Songs")
                            },
                            Do::Change(Change::Like(track.clone(), !saved)),
                        ));
                    }
                    list.push(Entry::new(
                        Icon::Queue,
                        tr("Add to queue"),
                        Do::Queue(false),
                    ));
                } else {
                    // Fourify keeps these in playlists itself, see `playlist_extras`.
                    list.push(
                        Entry::submenu(Icon::Plus, tr("Add to playlist"), SubKind::Pick(Box::new(track.clone()))).divider(),
                    );
                    list.push(Entry::new(
                        Icon::Queue,
                        tr("Add to queue"),
                        Do::Queue(false),
                    ));
                }
                if !local && offline::can_download(&track) {
                    if self
                        .download
                        .as_ref()
                        .is_some_and(|d| d.uri == track.uri)
                    {
                        list.push(Entry::new(
                            Icon::Close,
                            tr("Cancel download"),
                            Do::DownloadCancel(track.uri.clone()),
                        ));
                    } else if self.downloads.has_track(&track.uri) {
                        list.push(
                            Entry::new(
                                Icon::Trash,
                                tr("Remove download"),
                                Do::DownloadRemove(track.uri.clone()),
                            )
                            .danger(),
                        );
                    } else {
                        list.push(Entry::new(
                            Icon::Download,
                            tr("Download"),
                            Do::DownloadTrack(Box::new(track.clone())),
                        ));
                    }
                    // Android saves files of songs in one folder, `offline::PHONE_FOLDER`.
                    if !cfg!(target_os = "android") {
                        list.push(Entry::new(
                            Icon::Folder,
                            tr("Download to…"),
                            Do::Export {
                                tracks: vec![track.clone()],
                                source: String::new(),
                                pick: true,
                            },
                        ));
                    }
                }
                let sleep =
                    Entry::submenu(Icon::Clock, tr("Sleep timer"), SubKind::Sleep).divider();
                list.push(if let Some(hint) = self.sleep_status() {
                    sleep.hint(hint)
                } else {
                    sleep
                });
                if !local {
                    list.push(
                        Entry::new(
                            Icon::Music,
                            tr("Go to track radio"),
                            Do::Radio {
                                label: tf("{name} Radio", &[("name", &track.title)]),
                                context: track.uri.clone(),
                                seed: track.uri.clone(),
                            },
                        )
                        .divider(),
                    );
                    let artists: Vec<ArtistRef> = track
                        .artists
                        .iter()
                        .filter(|a| !a.uri.is_empty() && a.uri.starts_with("spotify:artist:"))
                        .cloned()
                        .collect();
                    if artists.len() == 1 {
                        list.push(Entry::new(
                            Icon::User,
                            tr("Go to artist"),
                            Do::Open(Route::item(&artists[0].uri)),
                        ));
                    } else if artists.len() > 1 {
                        list.push(Entry::submenu(
                            Icon::User,
                            tr("Go to artist"),
                            SubKind::Artists(artists),
                        ));
                    }
                    if let Some(al) = track.album.as_ref().filter(|a| !a.uri.is_empty()) {
                        list.push(Entry::new(
                            Icon::Layers,
                            tr("Go to album"),
                            Do::Open(Route::item(&al.uri)),
                        ));
                    }
                    if track.uri.starts_with("spotify:track:") {
                        list.push(Entry::new(
                            Icon::Info,
                            tr("View credits"),
                            Do::Credits(Box::new(track.clone())),
                        ));
                    }
                    if let Some((u, id)) = src {
                        if let Some(Page::List(p)) =
                            self.pages.get(&Route::item(u)).map(AsRef::as_ref)
                        {
                            if let Some(i) = p.uids.iter().position(|v| v == id) {
                                let mv = |pos| Do::Change(Change::Move(u.clone(), id.clone(), pos));
                                let mut added = false;
                                let mut add = |entry: Entry| {
                                    if !added {
                                        list.push(Entry {
                                            divider: true,
                                            ..entry
                                        });
                                        added = true;
                                    } else {
                                        list.push(entry);
                                    }
                                };
                                if self.playlist_sort_for(u, false).key == PlaylistSort::Custom {
                                    if i > 0 {
                                        add(Entry::new(
                                            Icon::ChevronUp,
                                            tr("Move up"),
                                            mv(Position::BeforeUid(p.uids[i - 1].clone())),
                                        ));
                                        add(Entry::new(
                                            Icon::ArrowUp,
                                            tr("Move to top"),
                                            mv(Position::Top),
                                        ))
                                    }
                                    // Songs added through Fourify stay after those of Spotify.
                                    let spotify = p.uids.iter().filter(|u| !playlist_extras::is_extra(u)).count();
                                    if i + 1 < spotify {
                                        add(Entry::new(
                                            Icon::ChevronDown,
                                            tr("Move down"),
                                            mv(Position::AfterUid(p.uids[i + 1].clone())),
                                        ));
                                        add(Entry::new(
                                            Icon::Download,
                                            tr("Move to bottom"),
                                            mv(Position::Bottom),
                                        ))
                                    }
                                }
                                add(Entry::new(
                                    Icon::Trash,
                                    tr("Remove from playlist"),
                                    Do::Change(Change::Remove(u.clone(), id.clone())),
                                )
                                .danger())
                            }
                        }
                    }
                    let shift = ctx.input.modifiers.shift;
                    list.push(
                        if shift {
                            Entry::new(Icon::Copy, tr("Copy link"), Do::Copy(track.uri.clone()))
                        } else {
                            Entry::new(Icon::Share, tr("Share"), Do::Share(track.uri.clone()))
                        }
                        .divider(),
                    );
                }
                if youtube {
                    if let Some(al) = track.album.as_ref().filter(|a| rustify_core::youtube::container(&a.uri).is_some()) {
                        list.push(Entry::new(Icon::Layers, tr("Go to album"), Do::Open(Route::item(&al.uri))).divider());
                    }
                    list.push(Entry::new(Icon::Copy, tr("Copy link"), Do::Copy(track.uri.clone())).divider());
                }
                if local {
                    if let Some((u, id)) = src.as_ref().filter(|(_, id)| playlist_extras::is_extra(id)) {
                        list.push(
                            Entry::new(Icon::Trash, tr("Remove from playlist"), Do::Change(Change::Remove(u.clone(), id.clone())))
                                .danger()
                                .divider(),
                        );
                    }
                    // Songs of the folders of older versions are not Fourify's to delete: it says so.
                    if local_files::is_local_uri(&track.uri) {
                        list.push(Entry::new(Icon::Close, tr("Remove from Fourify"), Do::Unimport(track.uri.clone())).danger());
                    }
                }
                if self.lyric_card_possible(&track.uri) {
                    list.push(Entry::new(Icon::Lyrics, tr("Make a card from lyrics"), Do::LyricCard(track.uri.clone())).divider());
                }
            }
            Artist { uri, name } => {
                let following = self.saved(uri);
                list.push(Entry::new(
                    if following { Icon::Check } else { Icon::Plus },
                    if following {
                        tr("Unfollow")
                    } else {
                        tr("Follow")
                    },
                    Do::Change(Change::Save(
                        LibraryItem {
                            uri: uri.clone(),
                            kind: LibraryKind::Artist,
                            name: name.clone(),
                            ..Default::default()
                        },
                        !following,
                    )),
                ));
                let blocked = self.artist_blocked(uri);
                list.push(Entry::new(
                    Icon::Minus,
                    if blocked {
                        tr("Allow this artist")
                    } else {
                        tr("Don't play this artist")
                    },
                    Do::BlockArtist {
                        uri: uri.clone(),
                        name: name.clone(),
                        blocked: !blocked,
                    },
                ));
                list.push(Entry::new(
                    Icon::Music,
                    tr("Go to artist radio"),
                    Do::Radio {
                        label: tf("{name} Radio", &[("name", &name)]),
                        context: uri.clone(),
                        seed: String::new(),
                    },
                ));
                list.push(Entry::new(
                    Icon::Warning,
                    tr("Report"),
                    Do::OpenUrl("https://support.spotify.com/content-policy-reporting/".into()),
                ));
                let shift = ctx.input.modifiers.shift;
                list.push(if shift {
                    Entry::new(Icon::Copy, tr("Copy link"), Do::Copy(uri.clone()))
                } else {
                    Entry::new(Icon::Share, tr("Share"), Do::Share(uri.clone()))
                });
            }
            Library(i) if i.kind == LibraryKind::Folder => {
                list.push(Entry::new(
                    Icon::Folder,
                    tr("Open folder"),
                    Do::Open(Route::Library(i.uri.clone())),
                ));
                list.push(Entry::new(
                    Icon::Pencil,
                    tr("Rename"),
                    Do::Next(Edit {
                        uri: i.uri.clone(),
                        name: i.name.clone(),
                        desc: String::new(),
                        folder: true,
                    }),
                ));
                list.push(
                    Entry::new(
                        Icon::Trash,
                        tr("Delete folder"),
                        Do::Next(Delete(i.uri.clone(), i.name.clone())),
                    )
                    .danger(),
                );
            }
            Library(_) | Details(..) => {
                let (u, name, own, item) = match m {
                    Library(i) => (
                        &i.uri,
                        &i.name,
                        i.kind == LibraryKind::Playlist && i.subtitle == "You",
                        Some(i),
                    ),
                    Details(u, n, b) => (u, n, *b, self.library().iter().find(|i| i.uri == *u)),
                    _ => unreachable!(),
                };
                let u = match item.map(|i| i.kind) {
                    Some(LibraryKind::LikedSongs) => LIKED.into(),
                    Some(LibraryKind::YourEpisodes) => {
                        format!("spotify:playlist:{YOUR_EPISODES_PLAYLIST_ID}")
                    }
                    _ => u.clone(),
                };
                list.push(Entry::new(
                    Icon::Play,
                    tr("Play"),
                    Do::Play(Route::item(&u)),
                ));
                list.push(Entry::new(
                    Icon::ChevronRight,
                    tr("Open"),
                    Do::Open(Route::item(&u)),
                ));
                // Lists of songs, not of episodes or artists.
                let songs = u.starts_with("spotify:playlist:") || u.starts_with("spotify:album:") || u == LIKED || rustify_core::youtube::container(&u).is_some_and(|(k, _)| k != rustify_core::youtube::Kind::Artist);
                if songs && !matches!(item.map(|i| i.kind), Some(LibraryKind::YourEpisodes)) {
                    list.push(Entry::new(Icon::Flash, tr("Play a song quiz"), Do::Quiz(u.clone(), item_title(&u, name).to_owned())))
                }
                if let Some(i) = item {
                    list.push(Entry::new(
                        Icon::Pin,
                        if i.pinned {
                            tr("Unpin")
                        } else {
                            tr("Pin to library")
                        },
                        Do::Pin(i.uri.clone(), !i.pinned),
                    ));
                    if i.kind == LibraryKind::Playlist {
                        list.push(Entry::new(
                            Icon::Folder,
                            tr("Move to:"),
                            Do::Next(Move(u.clone())),
                        ))
                    }
                    if !own
                        && !matches!(i.kind, LibraryKind::LikedSongs | LibraryKind::YourEpisodes)
                    {
                        list.push(Entry::new(
                            Icon::Minus,
                            tr("Remove from library"),
                            Do::Change(Change::Save(i.clone(), false)),
                        ))
                    }
                }
                if own {
                    list.push(Entry::new(
                        Icon::Pencil,
                        tr("Edit details"),
                        Do::Edit(u.clone()),
                    ));
                    if u.starts_with("spotify:playlist:") {
                        list.push(Entry::new(Icon::Sparkles, tr("Clean up playlist"), Do::Clean(u.clone(), item_title(&u, name).to_owned())))
                    }
                    list.push(Entry::new(
                        Icon::Eye,
                        tr("Make public"),
                        Do::Change(Change::Public(u.clone(), true)),
                    ));
                    list.push(Entry::new(
                        Icon::User,
                        tr("Make private"),
                        Do::Change(Change::Public(u.clone(), false)),
                    ));
                    list.push(
                        Entry::new(
                            Icon::Trash,
                            tr("Delete playlist"),
                            Do::Next(Delete(u.clone(), name.clone())),
                        )
                        .danger(),
                    );
                }
                if u.starts_with("spotify:playlist:")
                    || u == LIKED
                    || matches!(item.map(|i| i.kind), Some(LibraryKind::LikedSongs))
                {
                    list.push(Entry::new(
                        Icon::Photo,
                        tr("Set custom cover"),
                        Do::Cover(u.clone()),
                    ));
                    if self.extra.playlist_covers.contains_key(&u) {
                        list.push(Entry::new(
                            Icon::Trash,
                            tr("Remove custom cover"),
                            Do::CoverReset(u.clone()),
                        ));
                    }
                    if self
                        .download
                        .as_ref()
                        .is_some_and(|d| canonical_uri(&d.uri) == canonical_uri(&u))
                    {
                        list.push(Entry::new(
                            Icon::Close,
                            tr("Cancel download"),
                            Do::DownloadCancel(u.clone()),
                        ));
                    } else if self.is_downloaded(&u) {
                        list.push(Entry::new(
                            Icon::Trash,
                            tr("Remove download"),
                            Do::DownloadRemove(u.clone()),
                        ));
                    } else {
                        list.push(Entry::new(
                            Icon::Download,
                            tr("Download for offline listening"),
                            Do::Download(u.clone()),
                        ));
                    }
                }
                // Saving files of songs is for Spotify's.
                if matches!(m, Details(..)) && !rustify_core::youtube::is_uri(&u) {
                    if let Some(tracks) = self.export_tracks_for(&u) {
                        list.push(Entry::new(
                            Icon::Download,
                            tr("Download all tracks"),
                            Do::Export {
                                tracks: tracks.clone(),
                                source: u.clone(),
                                pick: false,
                            },
                        ));
                        if !cfg!(target_os = "android") {
                            list.push(Entry::new(
                                Icon::Folder,
                                tr("Download all to…"),
                                Do::Export {
                                    tracks: tracks.clone(),
                                    source: u.clone(),
                                    pick: true,
                                },
                            ));
                        }
                        if tracks.len() > 1 {
                            list.push(Entry::new(
                                Icon::CheckCircle,
                                tr("Select tracks"),
                                Do::SelectTracks(u.clone()),
                            ));
                        }
                    }
                }
                // A kept week is on this computer only, so there is no link to it.
                if !rustify_core::weekly::is_week(&u) {
                    list.push(Entry::new(Icon::Link, tr("Copy link"), Do::Copy(u)))
                }
            }
            Move(u) => {
                list.push(Entry::new(
                    Icon::ArrowUp,
                    tr("Top of library"),
                    Do::Change(Change::Place(u.clone(), Root::Top)),
                ));
                list.push(Entry::new(
                    Icon::Download,
                    tr("Bottom of library"),
                    Do::Change(Change::Place(u.clone(), Root::Bottom)),
                ));
                for f in self
                    .library()
                    .iter()
                    .filter(|i| i.kind == LibraryKind::Folder)
                {
                    if let Some((_, hash)) = f.uri.rsplit_once(":folder:") {
                        list.push(Entry::new(
                            Icon::Folder,
                            f.name.clone(),
                            Do::Change(Change::Place(
                                u.clone(),
                                Root::BeforeUri(format!("spotify:end-group:{hash}")),
                            )),
                        ))
                    }
                }
            }
            Profile { username, own } => {
                if *own {
                    list.push(Entry::new(
                        Icon::Pencil,
                        tr("Edit profile"),
                        Do::EditProfile(username.clone()),
                    ));
                }
                list.push(Entry::new(
                    Icon::Link,
                    tr("Copy link to profile"),
                    Do::CopyProfile(username.clone()),
                ));
            }
            ThemeFile(id) => {
                for (label, i, act, apart) in self.theme_tools(id) {
                    let entry = Entry::new(i, tr(label), Do::Theme(id.clone(), act));
                    let entry = if apart { entry.divider() } else { entry };
                    list.push(if act == themes::Act::Remove { entry.danger() } else { entry })
                }
            }
            _ => (),
        }
        list
    }

    fn dismiss_menu(&mut self, ctx: &mut Context, menu: Menu, entries: Vec<Entry>, confirmed: bool) {
        if matches!(menu, Edit { .. }) {
            self.v.create_add_track = None;
        }
        ctx.set_focus(None);
        ctx.request_repaint();
        if ctx.theme.reduce_motion {
            self.v.logout = confirmed && matches!(menu, Logout);
            self.leave_menu(ctx);
        } else {
            if !menu.dialog() {
                self.leave_menu(ctx)
            }
            self.v.menu_exit = Some(MenuExit {
                at: ctx.time,
                confirmed,
                entries,
            });
            self.v.menu = Some(menu);
        }
    }

    fn menu_dims(&self, ctx: &Context, m: &Menu, entries: &[Entry]) -> (f32, f32, f32) {
        let dialog = m.dialog();
        let w = if matches!(m, ProfileEdit { .. }) {
            448.
        } else if dialog {
            428.
        } else if matches!(m, Song(..)) || matches!(m, Artist { .. }) {
            286.
        } else {
            278.
        };
        let pad = if dialog { 22. } else { MENU_PAD };
        let content: f32 = entries
            .iter()
            .enumerate()
            .map(|(i, e)| ROW_H + if i > 0 && e.divider { DIVIDER_H } else { 0. })
            .sum();
        let h = match m {
            Edit { uri, folder, .. } if !uri.is_empty() && !*folder => 300.,
            Edit { .. } | ThemeName(..) => 200.,
            ProfileEdit { .. } => 330.,
            Delete(..) | Clear => 206.,
            Invite { invitation, error, .. } => {
                let footnote = invitation.as_ref().is_some_and(|i| !i.footnote.is_empty());
                // Unread, the error stands where the words would.
                let error = *error && invitation.is_some();
                206. + if footnote { 46. } else { 0. } + if error { 26. } else { 0. }
            }
            _ => (content + pad * 2. + 2.).clamp(62., (ctx.screen.height() - 24.).max(62.)),
        };
        (w, h, pad)
    }

    fn pick_items(&self, pick: &PickState) -> Vec<LibraryItem> {
        let source: Vec<LibraryItem> = if pick.folder.is_some() {
            pick.items.clone().unwrap_or_default()
        } else {
            self.library()
                .iter()
                .filter(|i| {
                    matches!(
                        i.kind,
                        LibraryKind::LikedSongs | LibraryKind::Playlist | LibraryKind::Folder
                    )
                })
                // Spotify cannot like a song of this computer or of YouTube Music.
                .filter(|i| i.kind != LibraryKind::LikedSongs || !playlist_extras::can_hold(&pick.track.uri))
                .cloned()
                .collect()
        };
        let q = pick.query.trim().to_lowercase();
        source
            .into_iter()
            .filter(|i| q.is_empty() || i.name.to_lowercase().contains(&q))
            .collect()
    }

    fn submenu_size(&self, ctx: &Context, sub: &Submenu) -> Vec2 {
        match sub {
            Submenu::Sleep => {
                let rows = 7 + if self.v.sleep.is_some() { 1 } else { 0 };
                let extra = if self.v.sleep.is_some() {
                    DIVIDER_H
                } else {
                    0.
                };
                vec2(226., ROW_H * rows as f32 + extra + MENU_PAD * 2. + 2.)
            }
            Submenu::Artists(artists) => {
                let h = ROW_H * artists.len().max(1) as f32 + MENU_PAD * 2. + 2.;
                vec2(236., h.min((ctx.screen.height() - 24.).max(120.)))
            }
            Submenu::Pick(pick) => {
                let items = self.pick_items(pick);
                let rows = if pick.loading || items.is_empty() {
                    1
                } else {
                    items.len()
                };
                let list_h = (rows as f32 * ROW_H).min(ROW_H * 9.);
                let back = if pick.folder.is_some() { 34. } else { 0. };
                let h = MENU_PAD * 2. + 42. + back + ROW_H + 10. + list_h + 4.;
                vec2(PICK_W, h.clamp(220., (ctx.screen.height() - 24.).max(220.)))
            }
        }
    }

    fn submenu_pos(ctx: &Context, anchor: Rect, size: Vec2) -> Vec2 {
        let screen = ctx.screen.shrink(10.);
        let x = if anchor.right() + 8. + size.x <= screen.right() {
            anchor.right() + 8.
        } else {
            (anchor.left() - 8. - size.x).max(screen.left())
        };
        let y = anchor.top().min(screen.bottom() - size.y).max(screen.top());
        vec2(x, y)
    }

    fn same_submenu(sub: &Submenu, kind: &SubKind) -> bool {
        match (sub, kind) {
            (Submenu::Sleep, SubKind::Sleep) => true,
            (Submenu::Artists(a), SubKind::Artists(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.uri == y.uri)
            }
            (Submenu::Pick(p), SubKind::Pick(t)) => p.track.uri == t.uri,
            _ => false,
        }
    }

    fn open_pick_folder(&mut self, folder: LibraryItem, request: u64) {
        if let Some(Submenu::Pick(pick)) = self.v.submenu.as_mut() {
            pick.folder = Some(folder);
            pick.items = None;
            pick.loading = true;
            pick.error = None;
            pick.query.clear();
            pick.request = request;
            pick.focus = true;
        }
        if let Some(Submenu::Pick(pick)) = self.v.submenu.as_ref() {
            if let Some(folder) = &pick.folder {
                self.jobs.library_folder(folder.uri.clone(), request);
            }
        }
    }

    pub fn menu(&mut self, ctx: &mut Context) {
        let Some(mut m) = self.v.menu.take() else {
            return;
        };
        let mut entries = match &self.v.menu_exit {
            Some(exit) => exit.entries.iter().map(Entry::picture).collect(),
            None => self.options(&m, ctx),
        };
        let picture = |entries: &[Entry]| entries.iter().map(Entry::picture).collect::<Vec<_>>();
        if ctx.input.secondary_clicked && ctx.time > self.v.menu_time && self.v.menu_exit.is_none()
        {
            let pointer = ctx.input.pointer.unwrap_or(self.v.menu_pos);
            let covered = self.v.floating.iter().any(|f| f.contains(pointer));
            let target = self.v.right_targets[if covered { self.v.page_targets } else { 0 }..]
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains(pointer))
                .map(|(_, menu)| menu.clone());
            let (w, h, _) = self.menu_dims(ctx, &m, &entries);
            let area = if m.dialog() {
                Rect::from_center_size(ctx.screen.center(), vec2(w, h))
            } else {
                self.menu_area(ctx, vec2(w, h))
            };
            let sub_rect = self.v.submenu.as_ref().map(|sub| {
                let size = self.submenu_size(ctx, sub);
                Rect::from_min_size(self.v.submenu_pos, size).clamp_inside(ctx.screen.shrink(8.))
            });
            let inside = area.contains(pointer) || sub_rect.is_some_and(|r| r.contains(pointer));
            if inside {
                // Right-clicks inside the open dialog/menu belong to its fields.
            } else if let Some(target_menu) = target {
                if target_menu.same_target(&m) {
                    self.dismiss_menu(ctx, m.clone(), picture(&entries), false);
                    if self.v.menu_exit.is_none() {
                        return;
                    }
                } else {
                    self.v.menu = Some(target_menu.clone());
                    self.v.menu_exit = None;
                    self.v.menu_time = ctx.time;
                    self.v.menu_pos = pointer;
                    self.v.menu_anchor = None;
                    self.v.submenu = None;
                    self.v.submenu_time = ctx.time;
                    self.v.menu_from = None;
                    ctx.set_focus(None);
                    ctx.request_repaint();
                    m = target_menu;
                    entries = self.options(&m, ctx);
                }
            } else {
                self.dismiss_menu(ctx, m.clone(), picture(&entries), false);
                if self.v.menu_exit.is_none() {
                    return;
                }
            }
        }
        let closing = self.v.menu_exit.is_some();
        let dialog = m.dialog();
        let entered = |now: f64| ((now - self.v.menu_time) / 0.18).clamp(0., 1.) as f32;
        let appear = |t: f32| 1. - (1. - t).powi(3);
        let (t, presence) = if !dialog {
            (1., 1.)
        } else if let Some(exit) = &self.v.menu_exit {
            let progress = ((ctx.time - exit.at) / 0.15) as f32;
            if progress >= 1. || ctx.theme.reduce_motion {
                self.v.logout = exit.confirmed && matches!(m, Logout);
                self.v.menu_exit = None;
                self.v.submenu = None;
                self.leave_menu(ctx);
                ctx.request_repaint();
                return;
            }
            let from = entered(exit.at);
            let fade = 1. - smoothstep(0., 1., progress);
            (from * (1. - progress), appear(from) * fade)
        } else if ctx.theme.reduce_motion {
            (1., 1.)
        } else {
            let t = entered(ctx.time);
            (t, appear(t))
        };
        if t < 1. || closing {
            ctx.request_repaint();
        }
        let gone = closing && !dialog;
        if !gone {
            // Tab stays in the menu: a press of Enter must not reach what is under it.
            ctx.clear_focus_list();
        }
        let mut escape = !gone && ctx.input.take_key(Key::Escape);
        if matches!(m, Logout) {
            match sign_out_dialog(ctx, self.v.menu_time, t, presence, closing, escape) {
                Some(confirmed) if !closing => self.dismiss_menu(ctx, m, Vec::new(), confirmed),
                _ => self.v.menu = Some(m),
            }
            return;
        }
        if !closing && escape && self.v.submenu.is_some() && !self.v.submenu_leaves {
            self.v.submenu_leaves = true;
            escape = false;
            let back = self.v.submenu_from.filter(|_| ctx.key_focus().is_some());
            ctx.set_focus(back);
            ctx.request_repaint();
        }
        let (w, h, pad) = self.menu_dims(ctx, &m, &entries);
        let area = if dialog {
            Rect::from_center_size(ctx.screen.center(), vec2(w, h))
        } else {
            self.menu_area(ctx, vec2(w, h))
        };
        if !gone {
            let s = ctx.screen;
            let block = ctx.layer(Id::new("scrim"), Order::Modal);
            ctx.interact(Id::new("block"), s, s, block, Sense::Click);
            if dialog {
                ctx.painter(block, s).fill(s, 0., Color::black(0.52 * t));
            }
        }
        let mut submenu = self.v.submenu.take();
        let sub_rect_now = submenu.as_ref().filter(|_| !self.v.submenu_leaves).map(|sub| {
            let size = self.submenu_size(ctx, sub);
            Rect::from_min_size(self.v.submenu_pos, size).clamp_inside(ctx.screen.shrink(8.))
        });
        let mut close = escape;
        if ctx.input.pressed && !gone {
            if let Some(p) = ctx.input.pointer {
                if !area.contains(p) && !sub_rect_now.is_some_and(|r| r.contains(p)) {
                    close = true;
                }
            }
        }
        let mut selected: Option<Do> = None;
        let mut pick_action: Option<PickAction> = None;
        let mut open_sub: Option<(SubKind, Rect, Id)> = None;
        let mut plain_hover = false;
        let shown = picture(&entries);
        let id = Id::new(("options", self.v.menu_time.to_bits()));
        let anchor = self.v.menu_anchor.unwrap_or_else(|| Rect::from_center_size(self.v.menu_pos, Vec2::splat(DROP)));
        let content = |ui: &mut Ui| {
                if dialog && closing || close {
                    freeze_menu(ui);
                }
                let a = ui.available();
                match &mut m {
                    Edit {
                        uri,
                        name,
                        desc,
                        folder,
                    } => {
                        let create = uri.is_empty();
                        heading(
                            ui,
                            match (create, *folder) {
                                (true, true) => tr("Create folder"),
                                (true, false) => tr("Create playlist"),
                                (false, true) => tr("Rename folder"),
                                _ => tr("Edit playlist"),
                            },
                        );
                        let r = ui.add(TextEdit::new(name).width(a.width()).hint(tr("Name")));
                        if self.v.menu_focus {
                            ui.ctx.set_focus(Some(r.id));
                            self.v.menu_focus = false;
                        }
                        if !*folder && !create {
                            ui.add(
                                TextEdit::new(desc)
                                    .width(a.width())
                                    .rows(3)
                                    .hint(tr("Description")),
                            );
                        }
                        let valid = !name.trim().is_empty();
                        if buttons(ui, a, if create { tr("Create") } else { tr("Save") }, Tone::Main, &mut close)
                            && valid
                        {
                            selected = Some(Do::Change(if create {
                                Change::Create(name.trim().into(), *folder)
                            } else {
                                Change::Edit(
                                    uri.clone(),
                                    name.trim().into(),
                                    desc.trim().into(),
                                )
                            }))
                        }
                    }
                    ThemeName(naming, name) => {
                        heading(
                            ui,
                            match naming {
                                themes::Naming::New => tr("New theme"),
                                themes::Naming::Colors => tr("Save as a theme"),
                                themes::Naming::Rename(_) => tr("Rename theme"),
                            },
                        );
                        let r = ui.add(TextEdit::new(name).width(a.width()).hint(tr("Name")));
                        if self.v.menu_focus {
                            ui.ctx.set_focus(Some(r.id));
                            self.v.menu_focus = false;
                        }
                        let ok = if matches!(naming, themes::Naming::New) { tr("Create") } else { tr("Save") };
                        let valid = !name.trim().is_empty();
                        if buttons(ui, a, ok, Tone::Main, &mut close) && valid {
                            selected = Some(Do::NameTheme(naming.clone(), name.trim().into()))
                        }
                    }
                    Delete(..) | Clear => {
                        let (label, body, ok) = match &m {
                            Delete(u, n) => (
                                tr("Remove from library?"),
                                if u.contains(":folder:") {
                                    tf(
                                        "Delete “{name}” and all playlists inside this folder?",
                                        &[("name", &n)],
                                    )
                                } else {
                                    tf("Remove “{name}” from your library?", &[("name", &n)])
                                },
                                tr("Delete"),
                            ),
                            _ => (
                                tr("Clear audio cache?"),
                                tr("Downloaded audio will be fetched again as needed. Local files are kept.")
                                    .into(),
                                tr("Clear"),
                            ),
                        };
                        heading(ui, label);
                        para(ui, &ellipsize(&body, 120));
                        if buttons(ui, a, ok, Tone::Danger, &mut close) {
                            match &m {
                                Delete(u, _) => {
                                    selected = Some(Do::Change(Change::Delete(u.clone())))
                                }
                                _ => self.jobs.cache(true),
                            }
                            close = true
                        }
                    }
                    ProfileEdit { username, name, original, avatar, saving, error } => {
                        let head_row = row(ui, 34.);
                        text(
                            ui,
                            sub(head_row, 0., 0., head_row.width() - 40., 34.),
                            tr("Profile details"),
                            20.,
                            Weight::Bold,
                            WHITE,
                        );
                        if icon(
                            ui,
                            "profile-edit-close",
                            sub(head_row, head_row.width() - 34., 0., 34., 34.),
                            Icon::Close,
                            tr("Close"),
                            false,
                        ) {
                            close = true;
                        }
                        ui.space(8.);
                        let body = row(ui, 144.);
                        self.cover(ui, sub(body, 0., 6., 120., 120.), avatar, true, Icon::User);
                        let bx = 140.;
                        let bw = (body.width() - bx).max(120.);
                        let input_rect = sub(body, bx, 8., bw, 46.);
                        let r = ui.in_rect(("profile-edit-name", username.as_str()), input_rect, |ui| {
                            ui.add(TextEdit::new(name).width(bw).hint(tr("Name")))
                        });
                        if self.v.menu_focus {
                            ui.ctx.set_focus(Some(r.id));
                            self.v.menu_focus = false;
                        }
                        let valid = !name.trim().is_empty()
                            && name.trim() != original.as_str()
                            && !*saving
                            && !close;
                        let sw = 92.;
                        let save_rect = sub(body, bx + bw - sw, 66., sw, 36.);
                        let old = ui.enabled;
                        ui.enabled = old && valid;
                        let label = if *saving { tr("Saving…") } else { tr("Save") };
                        let save = pill(ui, "profile-edit-save", save_rect, label, None, false);
                        ui.enabled = old;
                        if save && valid {
                            *saving = true;
                            *error = false;
                            self.jobs
                                .set_profile_name(username.clone(), name.trim().to_string());
                            ui.ctx.request_repaint();
                        }
                        if *error {
                            text(
                                ui,
                                sub(body, bx, 112., bw, 24.),
                                tr("Couldn’t update profile. Try again."),
                                12.5,
                                Weight::Regular,
                                warn_color(),
                            );
                        }
                        ui.space(10.);
                        para(
                            ui,
                            tr("By proceeding, you agree to give Spotify access to the image you choose to upload. Please make sure you have the right to upload the image."),
                        );
                    }
                    Invite { id, invitation, joining, error } => {
                        use rustify_core::blend::Stage;
                        let blank = |s: &str, or: &str| if s.is_empty() { or.to_owned() } else { s.to_owned() };
                        let (title, body, footnote, join) = match invitation.as_ref() {
                            Some(i) => (
                                ellipsize(&blank(&i.title, tr("Blend invite")), 40),
                                ellipsize(&blank(&i.subtitle, if i.stage == Stage::Ready { "" } else { tr("This invite can’t be joined.") }), 120),
                                ellipsize(&i.footnote, 120),
                                (i.stage == Stage::Ready).then(|| ellipsize(&blank(&i.button, tr("Join")), 24)),
                            ),
                            None => (tr("Blend invite").to_owned(), if *error { String::new() } else { tr("Loading…").to_owned() }, String::new(), None),
                        };
                        heading(ui, &title);
                        para(ui, &body);
                        if !footnote.is_empty() {
                            ui.space(10.);
                            para(ui, &footnote);
                        }
                        if *error {
                            ui.space(8.);
                            let line = row(ui, 20.);
                            let said = if invitation.is_some() { tr("Couldn’t join this Blend. Try again.") } else { tr("Couldn’t open this invite. Try again.") };
                            text(ui, line, said, 13., Weight::Regular, warn_color());
                        }
                        match join {
                            Some(label) => {
                                let label = if *joining { tr("Joining…") } else { label.as_str() };
                                if buttons(ui, a, label, Tone::Main, &mut close) && !*joining && !close {
                                    *joining = true;
                                    *error = false;
                                    self.jobs.blend_join(id.clone());
                                    ui.ctx.request_repaint();
                                }
                            }
                            None => {
                                if close_button(ui, a) {
                                    close = true
                                }
                            }
                        }
                    }
                    _ => {
                        if entries.is_empty() {
                            para(ui, tr("No editable playlists. Create one in Your Library."));
                        }
                        ScrollArea::new().show(ui, |ui| {
                            ui.spacing = 0.;
                            for (n, entry) in entries.into_iter().enumerate() {
                                if n > 0 && entry.divider {
                                    let sp = row(ui, DIVIDER_H);
                                    ui.painter().fill(
                                        rect(sp.left() + 11., sp.center().y, sp.width() - 22., 1.),
                                        0.,
                                        Color::white(0.09),
                                    );
                                }
                                let b = row(ui, ROW_H);
                                let (r, hv) = hit_line(ui, ("menu-item", n), b, &entry.label);
                                let down = press(ui, &r);
                                let item = b.shrink(down * 1.5);
                                let danger = entry.danger;
                                let icon_color = if danger || entry.icon == Icon::Heart && css::spotify() {
                                    warn_color()
                                } else {
                                    MUTED.lerp(WHITE, hv)
                                };
                                let text_color = if danger {
                                    warn_color()
                                } else {
                                    WHITE.lerp(MUTED, 0.08 * (1. - hv))
                                };
                                let mut p = ui.painter();
                                p.fill(item, 12., Color::white(0.105 * hv));
                                p.stroke(item, 12., 1., Color::white(0.075 * hv));
                                p.icon(
                                    vec2(item.left() + 20., item.center().y),
                                    18.,
                                    entry.icon,
                                    icon_color,
                                );
                                drop(p);
                                let mut label_right = item.right() - 14.;
                                if entry.submenu.is_some() {
                                    ui.painter().icon(
                                        vec2(item.right() - 17., item.center().y),
                                        15.,
                                        Icon::ChevronRight,
                                        MUTED.lerp(WHITE, hv),
                                    );
                                    label_right -= 22.;
                                }
                                if let Some(hint) = &entry.hint {
                                    let tw = ui.ctx.measure(hint, 12.5, Weight::Medium).x;
                                    text(
                                        ui,
                                        rect(
                                            label_right - tw - 4.,
                                            item.top(),
                                            tw + 4.,
                                            ROW_H,
                                        ),
                                        hint,
                                        12.5,
                                        Weight::Medium,
                                        FAINT.lerp(MUTED, hv),
                                    );
                                    label_right -= tw + 10.;
                                }
                                text(
                                    ui,
                                    rect(
                                        item.left() + 42.,
                                        item.top(),
                                        (label_right - item.left() - 42.).max(20.),
                                        ROW_H,
                                    ),
                                    &entry.label,
                                    14.5,
                                    Weight::Medium,
                                    text_color,
                                );
                                // A pointer that only lies there does not argue with the keyboard.
                                let still = ui.ctx.key_focus().is_some() && ui.ctx.input.delta == Vec2::ZERO;
                                if r.hovered && !still {
                                    if let Some(kind) = entry.submenu.clone() {
                                        open_sub = Some((kind, b, r.id));
                                    } else if entry.action.is_some() {
                                        plain_hover = true;
                                    }
                                }
                                if r.clicked() {
                                    if let Some(action) = entry.action {
                                        selected = Some(action);
                                    } else if let Some(kind) = entry.submenu.clone() {
                                        open_sub = Some((kind, b, r.id));
                                    }
                                }
                            }
                        });
                    }
                }
            };
        if dialog {
            let offset = 1. - presence;
            Panel::new(id, area.scale_from_center(1. - 0.08 * offset, 1. - 0.12 * offset))
                .presence(presence)
                .order(Order::Popup)
                .padding(pad)
                .corner(24.)
                .show(ctx, content)
        } else if (Bubble { id, anchor, full: area, open: !closing, pad }).show(ctx, content).is_none() {
            self.v.menu_exit = None;
            ctx.request_repaint();
            return;
        }
        if let Some((kind, anchor, from)) = open_sub {
            if submenu
                .as_ref()
                .is_some_and(|sub| Self::same_submenu(sub, &kind))
            {
                self.v.submenu_leaves = false
            } else {
                let (sub, size) = match kind {
                    SubKind::Sleep => (Submenu::Sleep, Vec2::ZERO),
                    SubKind::Artists(a) => (Submenu::Artists(a), Vec2::ZERO),
                    SubKind::Pick(t) => (Submenu::Pick(PickState::new(*t)), Vec2::ZERO),
                };
                let size = if size.x > 0. {
                    size
                } else {
                    self.submenu_size(ctx, &sub)
                };
                self.v.submenu_pos = Self::submenu_pos(ctx, anchor, size);
                // It comes out of the end of the line that it opens at.
                let end = if self.v.submenu_pos.x > anchor.left() { anchor.right() - 34. } else { anchor.left() };
                self.v.submenu_anchor = Rect::from_min_size(vec2(end, anchor.top()), vec2(34., anchor.height()));
                self.v.submenu_leaves = false;
                self.v.submenu_time = ctx.time;
                self.v.submenu_from = Some(from);
                submenu = Some(sub);
                ctx.request_repaint();
            }
        } else if plain_hover {
            self.v.submenu_leaves = true
        }
        if let Some(mut sub) = submenu {
            let size = self.submenu_size(ctx, &sub);
            let screen = ctx.screen.shrink(8.);
            let pos = vec2(
                self.v
                    .submenu_pos
                    .x
                    .min(screen.right() - size.x)
                    .max(screen.left()),
                self.v
                    .submenu_pos
                    .y
                    .min(screen.bottom() - size.y)
                    .max(screen.top()),
            );
            self.v.submenu_pos = pos;
            let mark = ctx.focus_mark();
            let bubble = Bubble {
                id: Id::new(("submenu", self.v.submenu_time.to_bits())),
                anchor: self.v.submenu_anchor,
                full: Rect::from_min_size(pos, size),
                open: !closing && !self.v.submenu_leaves,
                pad: MENU_PAD,
            };
            let there = bubble.show(ctx, |ui| {
                if close {
                    freeze_menu(ui);
                }
                match self.draw_submenu(ui, &mut sub) {
                    Some(SubAction::Do(d)) => selected = Some(d),
                    Some(SubAction::Pick(p)) => pick_action = Some(p),
                    None => {}
                }
            });
            if let Some(from) = self.v.submenu_from {
                ctx.focus_after(mark, from);
            }
            if there.is_some() {
                self.v.submenu = Some(sub);
            }
        }
        if !closing && !dialog {
            let step = ctx.input.take_key(Key::Down) as i32 - ctx.input.take_key(Key::Up) as i32;
            if step != 0 {
                ctx.step_focus(step);
            }
        }
        if closing {
            self.v.menu = Some(m);
        } else if let Some(action) = pick_action {
            match action {
                PickAction::Back => {
                    if let Some(Submenu::Pick(pick)) = self.v.submenu.as_mut() {
                        pick.folder = None;
                        pick.items = None;
                        pick.loading = false;
                        pick.error = None;
                        pick.query.clear();
                        pick.focus = true;
                    }
                    self.v.menu = Some(m);
                }
                PickAction::OpenFolder(folder) => {
                    let request = if let Some(Submenu::Pick(pick)) = self.v.submenu.as_mut() {
                        pick.request += 1;
                        pick.request
                    } else {
                        1
                    };
                    self.open_pick_folder(folder, request);
                    self.v.menu = Some(m);
                }
                PickAction::Add(item, track) => {
                    self.dismiss_menu(ctx, m, shown, false);
                    if item.kind == LibraryKind::LikedSongs {
                        if !self.saved(&track.uri) {
                            self.like(ctx, &track);
                        } else {
                            ctx.toast(Some(Icon::Info), tr("Already in Liked Songs"));
                        }
                    } else {
                        self.change(ctx, Change::Add(item.uri, track));
                    }
                }
                PickAction::Create(track) => {
                    self.v.create_add_track = Some(track);
                    self.v.submenu = None;
                    ctx.set_focus(None);
                    self.popup(
                        ctx,
                        Edit {
                            uri: String::new(),
                            name: String::new(),
                            desc: String::new(),
                            folder: false,
                        },
                    );
                }
            }
        } else if let Some(d) = selected {
            let seen = m.clone();
            ctx.set_focus(None);
            match d {
                Do::Change(Change::Like(t, _)) => self.like(ctx, &t),
                Do::Change(c) => self.change(ctx, c),
                Do::Open(r) => self.go(r),
                Do::Copy(u) => copy(ctx, &u),
                Do::Share(u) => copy(ctx, &u),
                Do::OpenUrl(u) => ctx
                    .host_commands
                    .push(rust_glass::context::HostCommand::OpenUrl(u)),
                Do::Play(r) => self.play_route(ctx, r),
                Do::Pin(u, on) => self.change(ctx, Change::Pin(u, on)),
                Do::Next(menu) => self.popup(ctx, menu),
                Do::Edit(u) => {
                    if let Some(Page::List(p)) = self.pages.get(&Route::item(&u)).map(AsRef::as_ref)
                    {
                        self.popup(
                            ctx,
                            Edit {
                                uri: u,
                                name: p.title.clone(),
                                desc: p.description.clone(),
                                folder: false,
                            },
                        )
                    } else {
                        self.go(Route::item(&u));
                        self.v.edit_when_ready = Some(u)
                    }
                }
                Do::PlayTrack => {
                    if let Song(t, _) = m {
                        if self.track_blocked(&t) {
                            ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
                        } else {
                            self.single(&t)
                        }
                    }
                }
                Do::Queue(next) => {
                    if let Song(t, _) = m {
                        self.queue_song(ctx, &t, next)
                    }
                }
                Do::Sleep(choice) => match choice {
                    SleepChoice::Minutes(minutes) => self.set_sleep_minutes(ctx, minutes),
                    SleepChoice::EndOfTrack => self.set_sleep_end_of_track(ctx),
                    SleepChoice::Cancel => self.clear_sleep(Some(ctx)),
                },
                Do::Radio {
                    label,
                    context,
                    seed,
                } => {
                    let seed = if !seed.is_empty() {
                        seed
                    } else {
                        self.audio
                            .now_playing
                            .as_ref()
                            .filter(|t| {
                                t.uri == context || t.artists.iter().any(|a| a.uri == context)
                            })
                            .map(|t| t.uri.clone())
                            .unwrap_or_default()
                    };
                    self.v.radio_seq = self.v.radio_seq.wrapping_add(1);
                    let request = self.v.radio_seq;
                    self.jobs.radio(label, context, seed, request);
                    ctx.toast(Some(Icon::Music), tr("Starting radio…"));
                }
                Do::BlockArtist { uri, name, blocked } => {
                    if blocked {
                        if !self.extra.blocked_artists.contains(&uri) {
                            self.extra.blocked_artists.push(uri);
                        }
                        ctx.toast(
                            Some(Icon::Info),
                            &tf("{name} won't be played", &[("name", &name)]),
                        );
                    } else {
                        self.extra.blocked_artists.retain(|u| u != &uri);
                        ctx.toast(
                            Some(Icon::Info),
                            &tf("{name} can be played again", &[("name", &name)]),
                        );
                    }
                    self.player
                        .set_blocked_artists(self.extra.blocked_artists.clone());
                    if blocked
                        && self
                            .audio
                            .now_playing
                            .as_ref()
                            .is_some_and(|t| self.track_blocked(t))
                    {
                        let has_next = self
                            .audio
                            .upcoming
                            .iter()
                            .any(|u| !self.track_blocked(&u.track));
                        if has_next {
                            self.skip(1);
                        } else if self.audio.is_playing() {
                            self.player.send(PlayerCommand::SetPaused(true));
                        }
                    }
                    self.save();
                }
                Do::Credits(track) => self.open_credits(ctx, *track),
                Do::Cover(u) => self.choose_playlist_cover(ctx, &u),
                Do::CoverReset(u) => self.set_playlist_cover(ctx, &u, None),
                Do::Download(u) => self.start_download(ctx, &u),
                Do::DownloadTrack(track) => self.start_track_download(ctx, &track),
                Do::DownloadCancel(u) => self.cancel_download(ctx, &u),
                Do::DownloadRemove(u) => self.remove_download(ctx, &u),
                Do::Unimport(u) => self.unimport(vec![u]),
                Do::Export {
                    tracks,
                    source,
                    pick,
                } => {
                    if pick {
                        self.pick_download_folder(
                            ctx,
                            Some(offline::ExportPick { tracks, source }),
                        );
                    } else {
                        self.start_export(ctx, tracks, source, None);
                    }
                }
                Do::EditProfile(u) => self.open_profile_edit(ctx, &u),
                Do::MakeBlend => self.jobs.blend_invite(),
                Do::CopyProfile(u) => {
                    ctx.copy_text(profile_link(&u));
                    ctx.toast(Some(Icon::Copy), tr("Link copied"))
                }
                Do::SelectTracks(uri) => {
                    self.v.selecting = true;
                    self.v.selection_uri = canonical_uri(&uri);
                    self.v.selected_tracks.clear();
                    self.v.selection_anchor = None;
                    ctx.request_repaint();
                }
                Do::LyricCard(uri) => self.pick_lyrics(&uri, ctx.frame),
                Do::Quiz(uri, name) => self.open_quiz(uri, name),
                Do::Clean(uri, name) => self.open_cleanup(ctx, uri, name),
                Do::Theme(id, act) => self.theme_tool(ctx, &id, act),
                Do::NameTheme(naming, name) => self.name_theme(ctx, &naming, &name),
            }
            // Unless the choice led to another menu, this one flows back.
            if self.v.menu.is_none() && !dialog {
                self.v.menu_from = None;
                self.dismiss_menu(ctx, seen, shown, false)
            }
        } else if close {
            self.dismiss_menu(ctx, m, shown, false);
        } else {
            self.v.menu = Some(m);
        }
    }

    fn draw_submenu(&self, ui: &mut Ui, menu_sub: &mut Submenu) -> Option<SubAction> {
        ui.spacing = 0.;
        match menu_sub {
            Submenu::Sleep => {
                for (label, choice) in [
                    (tr("5 minutes"), SleepChoice::Minutes(5)),
                    (tr("10 minutes"), SleepChoice::Minutes(10)),
                    (tr("15 minutes"), SleepChoice::Minutes(15)),
                    (tr("30 minutes"), SleepChoice::Minutes(30)),
                    (tr("45 minutes"), SleepChoice::Minutes(45)),
                    (tr("1 hour"), SleepChoice::Minutes(60)),
                    (tr("End of track"), SleepChoice::EndOfTrack),
                ] {
                    let item = submenu_row(ui, label, label, None, false);
                    if item.clicked {
                        return Some(SubAction::Do(Do::Sleep(choice)));
                    }
                }
                if self.v.sleep.is_some() && submenu_divider(ui, tr("Turn off timer"), false) {
                    return Some(SubAction::Do(Do::Sleep(SleepChoice::Cancel)));
                }
                None
            }
            Submenu::Artists(artists) => {
                if artists.is_empty() {
                    submenu_label_row(ui, tr("No artists listed"));
                    return None;
                }
                ScrollArea::new().id("artists").show(ui, |ui| {
                    ui.spacing = 0.;
                    let mut open = None;
                    for (n, ar) in artists.iter().enumerate() {
                        // Two of them can have the same name.
                        if submenu_row(ui, (n, &ar.uri), &ar.name, Some(Icon::User), false).clicked {
                            open = Some(SubAction::Do(Do::Open(Route::item(&ar.uri))));
                        }
                    }
                    open
                })
            }
            Submenu::Pick(pick) => {
                let sr = row(ui, 42.);
                let hint = if pick.folder.is_some() {
                    tr("Search this folder")
                } else {
                    tr("Search playlists")
                };
                let r = ui.in_rect("pick-search", sr, |ui| {
                    ui.add(
                        TextEdit::new(&mut pick.query)
                            .search()
                            .hint(hint)
                            .width(sr.width()),
                    )
                });
                if pick.focus {
                    ui.ctx.set_focus(Some(r.id));
                    pick.focus = false;
                }
                if let Some(folder) = pick.folder.clone() {
                    let b = row(ui, 34.);
                    let (r, h) = hit_line(ui, "pick-back", b, tr("Back"));
                    ui.painter().fill(b, 11., Color::white(0.06 * h));
                    ui.painter().icon(
                        vec2(b.left() + 14., b.center().y),
                        16.,
                        Icon::ChevronLeft,
                        MUTED.lerp(WHITE, h),
                    );
                    text(
                        ui,
                        sub(b, 32., 0., b.width() - 40., 34.),
                        &tf("Back to playlists  ·  {name}", &[("name", &folder.name)]),
                        13.5,
                        Weight::Medium,
                        MUTED.lerp(WHITE, h),
                    );
                    if r.clicked() {
                        return Some(SubAction::Pick(PickAction::Back));
                    }
                }
                let track = pick.track.clone();
                let create = submenu_row(ui, "create", tr("Create playlist"), Some(Icon::Plus), false);
                if create.clicked {
                    return Some(SubAction::Pick(PickAction::Create(track)));
                }
                let line = row(ui, 10.);
                ui.painter().fill(
                    rect(line.left() + 8., line.center().y, line.width() - 16., 1.),
                    0.,
                    Color::white(0.10),
                );
                let list_h = ui.available_height().max(60.);
                if let Some(err) = pick.error {
                    let mut retry = false;
                    ScrollArea::new()
                        .id("pick-list")
                        .height(list_h)
                        .show(ui, |ui| {
                            let a = row(ui, 68.);
                            center(ui, a, tr(err), 13.5, Weight::Regular, MUTED);
                            let b = row(ui, 34.);
                            let w = 132.;
                            if pill(
                                ui,
                                "pick-retry",
                                rect(b.center().x - w * 0.5, b.top(), w, 34.),
                                tr("Try again"),
                                Some(Icon::Repeat),
                                false,
                            ) {
                                retry = true;
                            }
                        });
                    if retry {
                        if let Some(folder) = pick.folder.clone() {
                            return Some(SubAction::Pick(PickAction::OpenFolder(folder)));
                        }
                    }
                    return None;
                }
                if pick.loading {
                    ScrollArea::new()
                        .id("pick-list")
                        .height(list_h)
                        .show(ui, |ui| {
                            let a = row(ui, 76.);
                            spinner(ui, a.center(), 1.);
                        });
                    return None;
                }
                let items = self.pick_items(pick);
                if items.is_empty() {
                    ScrollArea::new()
                        .id("pick-list")
                        .height(list_h)
                        .show(ui, |ui| {
                            let a = row(ui, 54.);
                            center(
                                ui,
                                a,
                                if pick.query.trim().is_empty() {
                                    tr("No playlists yet")
                                } else {
                                    tr("No matching playlists")
                                },
                                13.5,
                                Weight::Regular,
                                MUTED,
                            );
                        });
                    return None;
                }
                let mut action = None;
                ScrollArea::new()
                    .id("pick-list")
                    .height(list_h)
                    .fade(6., 14.)
                    .show(ui, |ui| {
                        ui.spacing = 0.;
                        for (n, item) in items.iter().enumerate() {
                            if action.is_some() {
                                break;
                            }
                            let b = row(ui, ROW_H);
                            // One more on each side, so that Tab finds the row it scrolls to.
                            if !ui.clip.expand(ROW_H).intersects(&b) {
                                continue;
                            }
                            let (r, h) = hit_line(
                                ui,
                                ("pick-item", n, &item.uri),
                                b,
                                item_title(&item.uri, &item.name),
                            );
                            ui.painter().fill(b, 11., Color::white(0.085 * h));
                            let is_folder = item.kind == LibraryKind::Folder;
                            let is_liked = item.kind == LibraryKind::LikedSongs;
                            let icon = if is_folder {
                                Icon::Folder
                            } else if is_liked {
                                Icon::Heart
                            } else {
                                Icon::Music
                            };
                            let ic = if is_liked && css::spotify() { PINK } else { MUTED.lerp(WHITE, h) };
                            ui.painter()
                                .icon(vec2(b.left() + 19., b.center().y), 17., icon, ic);
                            let c = MUTED.lerp(WHITE, h);
                            text(
                                ui,
                                sub(b, 40., 0., b.width() - 72., ROW_H),
                                item_title(&item.uri, &item.name),
                                14.5,
                                Weight::Medium,
                                c,
                            );
                            if is_folder {
                                ui.painter().icon(
                                    vec2(b.right() - 18., b.center().y),
                                    15.,
                                    Icon::ChevronRight,
                                    MUTED,
                                );
                            }
                            if r.clicked() {
                                if is_folder {
                                    action = Some(PickAction::OpenFolder(item.clone()));
                                } else {
                                    action = Some(PickAction::Add(item.clone(), track.clone()));
                                }
                            }
                        }
                    });
                action.map(SubAction::Pick)
            }
        }
    }
}

enum SubAction {
    Do(Do),
    Pick(PickAction),
}

struct SubRow {
    clicked: bool,
}
fn submenu_row(ui: &mut Ui, key: impl std::hash::Hash, label: &str, icon: Option<Icon>, danger: bool) -> SubRow {
    let b = row(ui, ROW_H);
    let (r, h) = hit_line(ui, ("submenu-row", key), b, label);
    let down = press(ui, &r);
    let item = b.shrink(down * 1.5);
    let color = if danger { warn_color() } else { MUTED.lerp(WHITE, h) };
    let mut p = ui.painter();
    p.fill(item, 12., Color::white(0.105 * h));
    p.stroke(item, 12., 1., Color::white(0.075 * h));
    if let Some(icon) = icon {
        p.icon(vec2(item.left() + 20., item.center().y), 18., icon, color);
    }
    drop(p);
    text(
        ui,
        sub(
            item,
            if icon.is_some() { 42. } else { 14. },
            0.,
            item.width() - if icon.is_some() { 48. } else { 20. },
            ROW_H,
        ),
        label,
        14.5,
        Weight::Medium,
        if danger { warn_color() } else { WHITE },
    );
    SubRow {
        clicked: r.clicked(),
    }
}
fn submenu_label_row(ui: &mut Ui, label: &str) {
    let a = row(ui, 54.);
    center(ui, a, label, 13.5, Weight::Regular, MUTED);
}
fn submenu_divider(ui: &mut Ui, label: &str, danger: bool) -> bool {
    let sp = row(ui, DIVIDER_H);
    ui.painter().fill(
        rect(sp.left() + 10., sp.center().y, sp.width() - 20., 1.),
        0.,
        Color::white(0.09),
    );
    submenu_row(ui, label, label, None, danger).clicked
}

fn freeze_menu(ui: &mut Ui) {
    ui.enabled = false;
    // Cancel rust-glass's disabled tint; the panel already fades its contents.
    ui.opacity /= 0.4;
}

fn sign_out_dialog(
    ctx: &mut Context,
    opened: f64,
    t: f32,
    presence: f32,
    closing: bool,
    escape: bool,
) -> Option<bool> {
    let screen = ctx.screen;
    let area = Rect::from_center_size(screen.center(), vec2(506., 200.));
    let layer = ctx.layer(Id::new("sign-out-scrim"), Order::Modal);
    ctx.interact(
        Id::new("sign-out-block"),
        screen,
        screen,
        layer,
        Sense::Click,
    );
    let dismiss = escape || ctx.pressed_outside(area);
    if !ctx.theme.reduce_motion && !ctx.quality_in_effect().at_most_low() && t > 0.01 {
        ctx.painter(layer, screen).blur(screen, 0., 8. * t);
    }
    ctx.painter(layer, screen)
        .fill(screen, 0., Color::black(0.42 * t));
    let offset = 1. - presence;
    let panel = area.scale_from_center(1. - 0.08 * offset, 1. - 0.12 * offset);
    Panel::new("sign-out", panel)
        .order(Order::Popup)
        .presence(presence)
        .corner(36.)
        .padding(28.)
        .show(ctx, |ui| {
            if closing || dismiss {
                freeze_menu(ui);
            }
            let a = ui.available();
            center(
                ui,
                sub(a, 0., 0., a.width(), 38.),
                tr("Sign out of Fourify?"),
                30.,
                Weight::Bold,
                WHITE,
            );
            center(
                ui,
                sub(a, 0., 39., a.width(), 24.),
                tr("Playback will stop and you’ll be signed out on this device."),
                14.,
                Weight::Medium,
                MUTED,
            );
            let w = (a.width() - 12.) * 0.5;
            let cancel = rect(a.left(), a.bottom() - 54., w, 54.);
            let confirm = cancel.translate(vec2(w + 12., 0.));
            if ui.enabled && ui.ctx.time > opened && !ui.ctx.shows_focus(ui.make_id("sign-out")) {
                ui.ctx.set_focus(Some(ui.make_id("update-secondary")));
            }
            let cancelled = updater::update_secondary(ui, cancel, tr("Cancel"));
            let sure = button(ui, "sign-out", confirm, tr("Sign out"), None, 17., Tone::Danger, true);
            if dismiss || cancelled {
                Some(false)
            } else if sure {
                Some(true)
            } else {
                None
            }
        })
}

fn buttons(ui: &mut Ui, a: Rect, ok: &str, tone: Tone, close: &mut bool) -> bool {
    let w = button_width(ui, ok, 14., 32., 114.);
    let b = rect(a.right() - w, a.bottom() - 39., w, 39.);
    if pill(
        ui,
        "cancel",
        b.translate(vec2(-w - 12., 0.)),
        tr("Cancel"),
        None,
        false,
    ) {
        *close = true
    }
    button(ui, "confirm", b, ok, None, 14., tone, true)
}
/// The one button of a dialog that only tells something.
fn close_button(ui: &mut Ui, a: Rect) -> bool {
    let label = tr("Close");
    let w = button_width(ui, label, 14., 32., 114.);
    button(ui, "confirm", rect(a.right() - w, a.bottom() - 39., w, 39.), label, None, 14., Tone::Main, true)
}

#[cfg(all(test, feature = "lab"))]
mod invite_frames {
    use super::*;
    use rust_glass::headless::Headless;
    use rustify_core::blend::{Invitation, Stage};

    struct Demo(Desk, ImageId);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.1, 0x8056fa);
            self.0.menu(ctx);
        }
    }

    /// The dialog of an invitation as it loads, can be joined, fails, or cannot be joined.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn invite_frames() {
        assert!(crate::lab::fixture::active());
        std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
        let out = PathBuf::from(std::env::var_os("LAB_OUT").unwrap());
        std::fs::create_dir_all(&out).unwrap();
        let ready = Invitation {
            stage: Stage::Ready,
            title: "Ayşe invited you to a Blend".into(),
            subtitle: "Combine your tastes into a playlist that updates daily with songs you both like.".into(),
            button: "Join Blend".into(),
            footnote: "Joining lets Ayşe see some of your listening, like your top artists.".into(),
            playlist: None,
        };
        let full = Invitation {
            stage: Stage::Full,
            title: "This Blend is full".into(),
            subtitle: "A Blend can have up to 10 people.".into(),
            ..Default::default()
        };
        for (tag, skin) in [("glass", Skin::Glass), ("island", Skin::Island), ("spotify", Skin::Spotify)] {
            css::set_skin(skin);
            let (w, h) = (900u32, 640u32);
            let mut host = Headless::new(w, h, 1.).unwrap();
            host.ctx.theme.dark = true;
            Look::of(skin, &Default::default()).apply(&mut host.ctx);
            let desk = Desk::new(AuthSession::from_default().await.unwrap());
            let g = glow(&mut host.ctx);
            let mut app = Demo(desk, g);
            for (name, invitation, joining, error) in [
                ("loading", None, false, false),
                ("ready", Some(ready.clone()), false, false),
                ("joining", Some(ready.clone()), true, false),
                ("failed", Some(ready.clone()), false, true),
                ("unread", None, false, true),
                ("full", Some(full.clone()), false, false),
            ] {
                app.0.popup(&mut host.ctx, Invite { id: "AbC12".into(), invitation, joining, error });
                for _ in 0..30 {
                    host.step(&mut app, 1. / 60., &[]);
                }
                let frame = image::RgbaImage::from_raw(w, h, host.pixels()).unwrap();
                frame.save(out.join(format!("invite-{tag}-{name}.png"))).unwrap();
            }
        }
    }
}
