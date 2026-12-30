//! The library: the column that is always there, its cover grid, track tables, local files and settings.
use super::*;
use menus::Menu;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::scroll::{scroll_offset, scroll_to, set_scroll_offset};
use std::{cell::Cell, rc::Rc};

thread_local! {
    /// Whether the active settings search showed any row.
    static SETTINGS_FOUND: Cell<usize> = const { Cell::new(0) };
}

pub fn settings_hit_any(query: &str, labels: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let mut haystack = String::new();
    for label in labels {
        for text in [*label, tr(label)] {
            haystack.push_str(text);
            haystack.push(' ');
            for key in crate::i18n::keys_for(text) {
                haystack.push_str(key);
                haystack.push(' ');
            }
        }
    }
    let haystack = haystack.to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

fn settings_hit(query: &str, label: &str) -> bool {
    settings_hit_any(query, &[label])
}

pub fn settings_mark() {
    SETTINGS_FOUND.set(SETTINGS_FOUND.get() + 1);
}

/// The page of the listener's own profile, as others see it, with who follows them and whom
/// they follow.
pub fn own_profile(user: &actions::UserProfile) -> Option<Route> {
    (!user.username.is_empty()).then(|| Route::User(format!("spotify:user:{}", user.username)))
}

/// Takes the place called `label` out of the menu, or puts it back.
fn set_shown(hidden: &mut Vec<String>, label: &str, shown: bool) {
    hidden.retain(|h| h != label);
    if !shown {
        hidden.push(label.into())
    }
}

/// "6 followers • 5 following", as under the name on the profile page of Spotify.
fn follow_counts(followers: u64, following: u64) -> String {
    let following = tf("{count} following", &[("count", &format_count(following))]);
    format!("{} • {following}", i18n::tn("{count} follower", "{count} followers", followers))
}

/// The places that can be taken out of the menu on the left: all but Home, the library and the
/// settings. The Spotify look has only the last five, above the page.
pub const OPTIONAL_PLACES: [&str; 7] = ["Search", "Liked Songs", "Recents", "Local files", "Themes", "Stats", "Song quiz"];

/// Library filters. At most four choices; none selected means everything.
pub const KINDS: [&str; 6] = ["Playlists", "Albums", "Artists", "Podcasts", "Audiobooks", "Folders"];
/// Height of an entry in the column: with its cover, as a line of text, and as a cover in the rail.
const ITEM: f32 = 46.;
const LINE: f32 = 30.;
const RAIL_ITEM: f32 = 54.;
/// Widths that covers in the column come close to, with a name below them and without.
const COVER: f32 = 124.;
const SMALL_COVER: f32 = 80.;
/// Height of a place in the column, and how high the column has to be for that.
const PLACE: f32 = 38.;
const TALL: f32 = 560.;
/// Between the places and the library, with the line in the middle.
const LIBRARY_GAP: f32 = 17.;

/// A filtered and sorted library, kept until something it is made of changes.
pub struct Found {
    page: Arc<Page>,
    /// How many pages there were for a search. The folders it looks into are among them.
    pages: usize,
    kind: Option<usize>,
    sort: LibrarySort,
    q: String,
    /// Without Liked Songs, which are among the places above the list.
    apart: bool,
    items: Rc<Vec<LibraryItem>>,
}
/// How an entry is drawn: a line of text, a cover next to two lines, or just a cover this large.
#[derive(Clone, Copy)]
enum Shape {
    Line,
    Row,
    Cover(f32),
}
/// A track table.
pub struct Rows<'a> {
    pub name: &'a str,
    pub uri: &'a str,
    pub tracks: &'a [Track],
    /// Row order into `tracks`, when the listener sorted the list.
    pub order: Option<&'a [usize]>,
    /// Set for the listener's own playlist: its rows can be moved and removed from the menu.
    pub own: Option<&'a PlaylistPage>,
    pub limit: usize,
    /// Album pages leave covers out, they would all be the same.
    pub art: bool,
}
pub fn item_route(i: &LibraryItem) -> Option<Route> {
    match i.kind {
        LibraryKind::YourEpisodes => Some(Route::item(&format!("spotify:playlist:{YOUR_EPISODES_PLAYLIST_ID}"))),
        LibraryKind::Folder => Some(Route::Library(i.uri.clone())),
        _ => Route::link(&i.uri),
    }
}
/// "Album, Vera Lund": the kind first, then whatever is known.
pub fn item_line(i: &LibraryItem) -> String {
    use LibraryKind::*;
    let raw_kind = match i.kind {
        Playlist => "Playlist",
        Album => "Album",
        Artist => "Artist",
        Show | YourEpisodes | Episode => "Podcast",
        Audiobook => "Audiobook",
        Folder => "Folder",
        LikedSongs | Other => "",
    };
    let kind = tr(raw_kind);
    let count = i.count.filter(|_| i.kind == LikedSongs && i.subtitle.is_empty()).map(|n| i18n::tn("{count} song", "{count} songs", n as u64));
    let more = count.as_deref().unwrap_or(&i.subtitle);
    // Spotify repeats the kind for artists, in English whichever language Fourify speaks.
    let more = if more == kind || more == raw_kind || !readable(more) { "" } else { i18n::label(more) };
    [kind, more].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(if css::spotify() { " • " } else { ", " })
}
/// Owners who never chose a name come as a generated id, which tells a reader nothing.
pub fn readable(name: &str) -> bool {
    let generated = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !(name.len() >= 20 && name.bytes().all(generated) && name.bytes().any(|b| b.is_ascii_digit()))
}
fn item_icon(i: &LibraryItem) -> Icon {
    match i.kind {
        LibraryKind::LikedSongs => Icon::Heart,
        LibraryKind::Folder => Icon::Folder,
        LibraryKind::Artist => Icon::User,
        LibraryKind::Show | LibraryKind::YourEpisodes | LibraryKind::Episode => Icon::Mic,
        _ => Icon::Music,
    }
}
fn item_card(i: &LibraryItem) -> Card {
    let round = i.kind == LibraryKind::Artist;
    let uri = item_route(i).map_or_else(|| i.uri.clone(), |r| r.uri().to_owned());
    let title = item_title(&i.uri, &i.name).to_owned();
    Card { uri, kind: if round { EntityKind::Artist } else { EntityKind::Other }, title, subtitle: item_line(i), art: i.art.clone(), color: i.color, round, track: None }
}
/// Whether an entry belongs under `kind`, an index into [`KINDS`]. Folders hold playlists, so
/// they are under both.
fn fits(i: &LibraryItem, kind: usize) -> bool {
    use LibraryKind::*;
    match kind {
        0 => matches!(i.kind, Playlist | LikedSongs | Folder),
        1 => i.kind == Album,
        2 => i.kind == Artist,
        3 => matches!(i.kind, Show | YourEpisodes | Episode),
        4 => i.kind == Audiobook,
        _ => i.kind == Folder,
    }
}
/// The later of the days an entry was played and saved.
fn used(i: &LibraryItem) -> &str {
    if i.played_at > i.added_at { &i.played_at } else { &i.added_at }
}
/// Sorts by creator: what is yours, then everybody else by name, then what has no creator.
fn creator(i: &LibraryItem) -> (u8, String, String) {
    let by = match i.kind {
        LibraryKind::LikedSongs | LibraryKind::YourEpisodes => "You",
        LibraryKind::Artist => &i.name,
        LibraryKind::Folder => "",
        _ => Some(&*i.subtitle).filter(|s| readable(s)).unwrap_or_default(),
    };
    (if by == "You" { 0 } else if by.is_empty() { 2 } else { 1 }, by.to_lowercase(), i.name.to_lowercase())
}
/// Entries of one kind that match `q`, sorted, pinned ones first.
fn filter<'a>(all: impl Iterator<Item = &'a LibraryItem>, kind: Option<usize>, q: &str, sort: LibrarySort) -> Vec<LibraryItem> {
    let q = q.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut out: Vec<_> = all
        .filter(|i| {
            // Every artist has the subtitle "Artist", so it says nothing about a match.
            kind.is_none_or(|k| fits(i, k)) && (q.is_empty() || i.name.to_lowercase().contains(&q) || i.kind != LibraryKind::Artist && i.subtitle.to_lowercase().contains(&q))
        })
        .filter(|i| q.is_empty() || seen.insert(&i.uri))
        .cloned()
        .collect();
    // All of these are stable: what has no date keeps the order Spotify sent.
    match sort {
        LibrarySort::Recents => out.sort_by(|a, b| used(b).cmp(used(a))),
        LibrarySort::Added => out.sort_by(|a, b| b.added_at.cmp(&a.added_at)),
        LibrarySort::Name => out.sort_by_cached_key(|i| i.name.to_lowercase()),
        LibrarySort::Creator => out.sort_by_cached_key(creator),
    }
    // Liked Songs and Your Episodes were never saved on a day, and would end up last for it.
    let undated = |i: &LibraryItem| {
        matches!(i.kind, LibraryKind::LikedSongs | LibraryKind::YourEpisodes)
            && match sort {
                LibrarySort::Recents => used(i).is_empty(),
                LibrarySort::Added => i.added_at.is_empty(),
                _ => false,
            }
    };
    out.sort_by_key(|i| (!i.pinned, !undated(i)));
    out
}

impl Desk {
    /// What the column and the library page show, or the `whole` library for the rail.
    pub fn found(&mut self, whole: bool) -> Option<Rc<Vec<LibraryItem>>> {
        // Folded, the field of the library is gone, and so is what it filtered.
        let q = if whole { "" } else { self.library_filter() }.to_owned();
        self.sorted(whole as usize, &Route::library(), self.v.kind.filter(|_| !whole), q)
    }
    /// What the library is searched for. The search above the page leaves it alone.
    fn library_filter(&self) -> &str {
        if self.v.library_search && !self.v.rail { &self.v.library_query } else { "" }
    }
    fn sorted(&mut self, slot: usize, route: &Route, kind: Option<usize>, q: String) -> Option<Rc<Vec<LibraryItem>>> {
        let page = self.pages.get(route)?.clone();
        let sort = self.extra.library_sort;
        let search = !q.trim().is_empty();
        let pages = if search { self.pages.len() } else { 0 };
        let apart = slot < 2 && self.v.liked_apart && !search;
        if let Some(f) = self.v.found[slot].as_ref().filter(|f| Arc::ptr_eq(&f.page, &page) && (f.pages, f.kind, f.sort, f.apart) == (pages, kind, sort, apart) && f.q == q) {
            return Some(f.items.clone());
        }
        // A search looks into folders too. Those that are not loaded yet join in when they arrive.
        let (mut lists, mut n, mut seen) = (vec![page.clone()], 0, HashSet::new());
        while search && n < lists.len() {
            if let Page::Library(l) = &*lists[n].clone() {
                for i in l.items.iter().filter(|i| i.kind == LibraryKind::Folder && seen.insert(i.uri.clone())) {
                    let folder = Route::Library(i.uri.clone());
                    if self.errors.contains_key(&folder) && !self.loading.contains_key(&folder) {
                        self.errors.remove(&folder);
                        self.reload(folder.clone());
                    } else {
                        self.ensure(&folder);
                    }
                    lists.extend(self.pages.get(&folder).cloned())
                }
            }
            n += 1
        }
        let all = lists.iter().flat_map(|p| match &**p {
            Page::Library(l) => &l.items[..],
            _ => &[],
        });
        let mut items = if slot == 2 {
            let plays = self.v.library_plays.entry(route.clone()).or_default();
            let held: Vec<_> = all
                .map(|i| {
                    let played_at = plays.entry(i.uri.clone()).or_insert_with(|| i.played_at.clone()).clone();
                    LibraryItem { played_at, ..i.clone() }
                })
                .collect();
            filter(held.iter(), kind, &q, sort)
        } else {
            filter(all, kind, &q, sort)
        };
        if apart {
            items.retain(|i| i.kind != LibraryKind::LikedSongs)
        }
        let items = Rc::new(items);
        self.v.found[slot] = Some(Found { page, pages, kind, sort, q, apart, items: items.clone() });
        Some(items)
    }
    /// Where [`sidebar_index`] says they are. Home is above the page, next to the search.
    fn places(&self) -> [(Icon, &'static str, Route); 9] {
        // Among the outlines of the other places a filled heart would stand out.
        let heart = if css::spotify() { Icon::Heart } else { Icon::HeartLine };
        [
            (Icon::Home, "Home", Route::home()),
            (Icon::Search, "Search", Route::Search(String::new())),
            (heart, "Liked Songs", Route::item(LIKED)),
            (Icon::Clock, "Recents", Route::Recents(0)),
            (Icon::Folder, "Local files", Route::Files),
            (Icon::Palette, "Themes", Route::Themes),
            (Icon::Chart, "Stats", Route::Stats),
            (Icon::Flash, "Song quiz", Route::Quiz),
            (Icon::Books, "Library", Route::library()),
        ]
    }
    /// Whether the place called `label`, as in [`Desk::places`], is in the menu. Home, the library
    /// and the settings always are.
    pub fn place_shown(&self, label: &str) -> bool {
        !OPTIONAL_PLACES.contains(&label) || !self.extra.hidden_places.iter().any(|h| h == label)
    }
    /// The places in the menu, each with where [`sidebar_index`] says it is.
    fn shown_places(&self) -> Vec<(usize, (Icon, &'static str, Route))> {
        self.places().into_iter().enumerate().filter(|(_, (_, label, _))| self.place_shown(label)).collect()
    }
    /// The page with the listener's own files, not the downloads it shares a place with.
    pub fn go_local(&mut self) {
        self.v.files_tab = 0;
        self.go(Route::Files)
    }
    pub fn visit(&mut self, route: Route) {
        if route == Route::Files {
            self.v.files_tab = 0;
        }
        self.v.focus_search = matches!(&route, Route::Search(_));
        // Settings are below everything else.
        let index = sidebar_index(&route).unwrap_or(usize::MAX);
        self.navigate_side(route, index)
    }
    pub fn fold_library(&mut self, fold: bool) {
        if fold {
            self.v.searching = false;
        }
        if self.v.library_narrow {
            self.v.library_open = !fold;
        } else if self.extra.compact != fold {
            self.extra.compact = fold;
            self.save()
        }
    }
    /// The library column: the places, everything saved, and the settings.
    pub fn shelf(&mut self, ui: &mut Ui) {
        let a = ui.available();
        let w = a.width() - 32.;
        // A low window needs the room for the library. The rest is in reach from there or above
        // the page.
        let tall = a.height() >= TALL;
        // Liked Songs taken out of the menu are back in the list.
        self.v.liked_apart = tall && self.place_shown("Liked Songs");
        let mut y = 10.;
        if tall {
            let rows: Vec<_> = self.shown_places().into_iter().filter(|(n, _)| (1..8).contains(n)).collect();
            let high = PLACE * rows.len() as f32;
            self.place_rows(ui, sub(a, 8., y, a.width() - 16., high), &rows);
            y += high + 8.;
            let b = sub(a, 8., a.height() - PLACE - 8., a.width() - 16., PLACE);
            let on = self.route == Route::Settings;
            let t = ui.ctx.animate_bool(ui.make_id("settings-on"), on, Tuning::SNAP).clamp(0., 1.);
            ui.painter().fill(b, 10., chosen(t));
            if place(ui, b, Icon::Gear, "Settings", on) {
                self.visit(Route::Settings)
            }
        } else {
            let places: Vec<_> = self.shown_places().into_iter().filter(|(n, _)| [1, 3, 4, 5, 6, 7].contains(n)).map(|(_, p)| p).collect();
            let at = sidebar_index(&self.route);
            // As wide as six would be, and in the middle when fewer are left.
            let cell = (w - 20.) / 6.;
            let left = 16. + (w - places.len() as f32 * (cell + 4.) + 4.) * 0.5;
            for (n, (i, label, route)) in places.iter().cloned().enumerate() {
                let c = sub(a, left + n as f32 * (cell + 4.), y, cell, 48.);
                let (r, h) = hit(ui, label, c, tr(label));
                let t = ui.ctx.animate_bool(r.id.with("on"), at == sidebar_index(&route), Tuning::SNAP);
                let color = muted_color().lerp(WHITE, h.max(t));
                ui.painter().fill(c, 10., Color::white(0.1 * t + 0.06 * h * (1. - t)));
                ui.painter().icon(vec2(c.center().x, c.top() + 17.), 18., i, color);
                center(ui, sub(c, 1., 27., cell - 2., 16.), tr(label), 11.5, Weight::Medium, color);
                if r.clicked() {
                    self.visit(route)
                }
            }
            if !places.is_empty() {
                y += 56.
            }
        }
        y += LIBRARY_GAP - 8.;
        // The name of the list is a place too, the whole library on a page.
        let b = sub(a, 8., y, a.width() - 16., PLACE);
        let whole = self.route == Route::library();
        if !tall {
            let t = ui.ctx.animate_bool(ui.make_id("library-on"), whole, Tuning::SNAP).clamp(0., 1.);
            ui.painter().fill(b, 10., chosen(t));
        }
        self.library_line(ui, b, whole);
        y += PLACE + 2.;
        self.kinds_line(ui, sub(a, 0., y, a.width(), 28.), 16.);
        let bottom = a.bottom() - if tall { PLACE + 12. } else { 0. };
        self.items(ui, Rect { min: vec2(a.left(), a.top() + y + 38.), max: vec2(a.right(), bottom) }, false)
    }
    /// The name of the library, its search, order and the plus. The search opens in this line: the
    /// name leaves to the left, the magnifier goes after it and becomes the cross that ends the
    /// search, and the field grows in the room behind it.
    fn library_line(&mut self, ui: &mut Ui, a: Rect, whole: bool) {
        let on = self.v.library_search;
        let t = ui.ctx.animate_bool(ui.make_id("search-open"), on, Tuning::new(0.36, 1.)).clamp(0., 1.);
        let b = sub(a, 8., (PLACE - 28.) * 0.5, a.width() - 16., 28.);
        let w = b.width();
        // Whole pixels, so that all that moves keeps its distance.
        let ppp = ui.ctx.pixels_per_point;
        let gone = ((w - 92.) * t * ppp).round() / ppp;
        let name = place_moved(ui, a, None, "Library", whole, (!on, gone, 1. - smoothstep(0.1, 0.75, t)));
        // The second click of a double click on the cross is not meant for the name that comes back.
        if name && t < 0.5 {
            self.visit(Route::library())
        }
        let find = sub(b, w - 92. - gone, 0., 28., 28.);
        let field = Rect { min: vec2(find.right() + 6., b.top() - 1.), max: vec2(b.left() + w - 66., b.bottom() + 1.) };
        self.library_field(ui, field, w - 100., t);
        if search_cross(ui, find, t, on) {
            self.search_library(ui.ctx, !on)
        }
        self.sort_button(ui, sub(b, w - 60., 0., 28., 28.), tr("Sort and view"));
        if icon(ui, "create", sub(b, w - 28., 0., 28., 28.), Icon::Plus, tr("Create playlist or folder"), false) {
            self.popup(ui.ctx, Menu::Create)
        }
    }
    /// The places as lines. The mark of the open one slides from line to line, and to the library
    /// below them.
    fn place_rows(&mut self, ui: &mut Ui, a: Rect, rows: &[(usize, (Icon, &'static str, Route))]) {
        let at = sidebar_index(&self.route);
        // A folder has a line of its own in the list. A place taken out of the menu has none.
        let line = match at {
            Some(8) if self.route == Route::library() => Some(rows.len() as f32 * PLACE + LIBRARY_GAP),
            Some(n) => rows.iter().position(|(m, _)| *m == n).map(|k| k as f32 * PLACE),
            None => None,
        };
        let last = ui.make_id("place-last");
        if let Some(y) = line {
            ui.ctx.set(last, y)
        }
        let to: f32 = ui.ctx.get(last);
        let y = ui.ctx.animate(ui.make_id("place-at"), to, Tuning::SNAP);
        let shown = ui.ctx.animate_bool(ui.make_id("place-shown"), line.is_some(), Tuning::SNAP).clamp(0., 1.);
        let mark = sub(a, 0., y, a.width(), PLACE);
        ui.painter().fill(mark, 10., chosen(shown));
        for (k, (n, (i, label, route))) in rows.iter().cloned().enumerate() {
            if place(ui, sub(a, 0., k as f32 * PLACE, a.width(), PLACE), i, label, at == Some(n)) {
                self.visit(route)
            }
        }
    }
    /// The search field of the library alone, which is `whole` points wide once `t` is 1.
    pub fn library_field(&mut self, ui: &mut Ui, a: Rect, whole: f32, t: f32) {
        if !self.v.library_search && t <= 0.001 {
            if !self.v.library_query.is_empty() {
                self.v.library_query.clear()
            }
            return;
        }
        let opacity = ui.opacity;
        ui.opacity = opacity * smoothstep(0.2, 0.7, t);
        // What fits once it is open, so that the hint stays the same while it grows.
        let hint = tr("Name or creator");
        let hint = if ui.ctx.measure(hint, 14., Weight::Regular).x <= whole - 28. { hint } else { tr("Search") };
        let theme = &mut ui.ctx.theme;
        let usual = (std::mem::replace(&mut theme.control_height, a.height()), std::mem::replace(&mut theme.body_size, 14.));
        let a = sub(a, 0., 0., a.width().max(30.), a.height());
        let r = ui.in_rect("library-find", a, |ui| ui.add(TextEdit::new(&mut self.v.library_query).hint(hint).width(a.width())));
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = usual;
        ui.opacity = opacity;
        ui.ctx.access_label(r.id, tr("Library search"));
        if std::mem::take(&mut self.v.library_focus) {
            ui.ctx.set_focus(Some(r.id))
        }
        // On its way out it takes nothing in.
        if !self.v.library_search {
            if r.focused {
                ui.ctx.set_focus(None)
            }
            return;
        }
        self.v.library_typing = r.focused;
        self.v.editing |= r.focused
    }
    /// Opens or closes the search of the library alone. It leaves the page next to it as it is.
    pub fn search_library(&mut self, ctx: &mut Context, on: bool) {
        self.v.library_search = on;
        self.v.library_focus = on;
        // It looks into folders, and gets another chance with those that did not load.
        self.errors.retain(|r, _| !matches!(r, Route::Library(u) if !u.is_empty()));
        // The words leave together with the field.
        if on {
            self.v.library_query.clear()
        }
        self.v.found = Default::default();
        if !on && std::mem::take(&mut self.v.library_typing) {
            ctx.set_focus(None)
        }
    }
    pub fn sort_id() -> Id {
        Id::new("library-sort")
    }
    pub fn sort_button(&mut self, ui: &mut Ui, a: Rect, label: &str) {
        self.v.library_sort = a;
        let on = ui.ctx.popup_open(Self::sort_id());
        if icon(ui, "sort", a, Icon::Sort, label, on) {
            ui.ctx.toggle_popup(Self::sort_id())
        }
    }
    /// Sort orders, and views of the column. It stays open, so they can be tried one after another.
    pub fn library_menu(&mut self, ctx: &mut Context) {
        let anchor = std::mem::take(&mut self.v.library_sort);
        if anchor.width() < 1. && ctx.popup_open(Self::sort_id()) {
            ctx.set_popup(Self::sort_id(), false)
        }
        // Next to the column, or it would cover what it sorts.
        let at = (!self.v.rail).then(|| vec2(self.v.library_edge.right(), anchor.top()));
        rust_glass::widgets::popup::popup_at(ctx, Self::sort_id(), anchor, at, 208., |ui| {
            let title = |ui: &mut Ui, s: &str| {
                let a = row(ui, 28.);
                text(ui, sub(a, 12., 2., a.width() - 24., 26.), s, 12.5, Weight::Semibold, MUTED)
            };
            let before = (self.extra.library_sort, self.extra.library_view);
            title(ui, tr("Sort by"));
            for (sort, label) in LibrarySort::ALL {
                if ui.add(MenuItem::new(tr(label)).checked(sort == before.0)).clicked() {
                    self.extra.library_sort = sort
                }
            }
            // The page of the library is always a grid.
            if !self.v.rail {
                title(ui, tr("View as"));
                for (view, label, _) in LibraryView::ALL {
                    if ui.add(MenuItem::new(tr(label)).icon(view.icon()).checked(view == before.1)).clicked() {
                        self.extra.library_view = view
                    }
                }
            }
            if before != (self.extra.library_sort, self.extra.library_view) {
                self.save()
            }
        })
    }
    /// The kinds the library has. The chosen one stays even when nothing is left of its kind, so it
    /// can be turned off.
    fn kinds_there(&self) -> Vec<usize> {
        let all = self.library();
        (0..KINDS.len()).filter(|k| self.v.kind == Some(*k) || all.iter().any(|i| fits(i, *k))).collect()
    }
    /// Filters for the kinds the library has, in one line that moves sideways when it is too long.
    /// They begin `margin` from the edge, and run past it when they move.
    pub fn kinds_line(&mut self, ui: &mut Ui, a: Rect, margin: f32) {
        let shown = self.kinds_there();
        let labels: Vec<&str> = shown.iter().map(|k| tr(KINDS[*k])).collect();
        let on = shown.iter().position(|k| self.v.kind == Some(*k));
        if let Some(n) = chip_line(ui, "kinds", a, margin, &labels, 12.5, on) {
            self.v.kind = (on != Some(n)).then_some(shown[n])
        }
    }
    /// The same in as many lines as they need. Returns their height.
    pub fn kinds(&mut self, ui: &mut Ui, a: Rect) -> f32 {
        let size = 12.5;
        let shown = self.kinds_there();
        let words: Vec<f32> = shown.iter().map(|k| ui.ctx.measure(tr(KINDS[*k]), size, Weight::Semibold).x).collect();
        let spare = (a.width() + 4. - words.iter().map(|w| w + 4.).sum::<f32>()) / words.len().max(1) as f32;
        let pad = if spare < 14. { 22. } else { spare.min(28.) };
        let widths: Vec<f32> = words.iter().map(|w| w + pad).collect();
        let at = flow(&widths, 4., a.width());
        for (n, i) in shown.into_iter().enumerate() {
            let on = self.v.kind == Some(i);
            if chip(ui, ("kind", i), sub(a, at[n].0, at[n].1 as f32 * 32., widths[n], 28.), tr(KINDS[i]), size, on) {
                self.v.kind = (!on).then_some(i)
            }
        }
        28. + 32. * at.last().map_or(0, |p| p.1) as f32
    }
    pub fn items(&mut self, ui: &mut Ui, a: Rect, rail: bool) {
        let route = Route::library();
        let line = sub(a, 16., 4., a.width() - 32., 36.);
        let Some(items) = self.found(rail) else {
            if self.errors.contains_key(&route) {
                if !rail {
                    text(ui, line, tr("Couldn’t load your library"), 13., Weight::Regular, MUTED);
                }
                if icon(ui, "again", sub(a, a.width() * 0.5 - 18., 40., 36., 36.), Icon::Repeat, tr("Try again"), false) {
                    self.reload(route)
                }
            } else {
                ui.in_rect("wait", a.shrink2(vec2(16., 4.)), |ui| {
                    spinner(ui, sub(a, 16., 18., 22., 22.).center(), 1.)
                });
            }
            return;
        };
        if items.is_empty() {
            let q = self.library_filter().trim();
            let what = match self.v.kind {
                None => tr("Nothing").to_string(),
                Some(k) => {
                    let kind = tr(KINDS[k]);
                    let kind = if i18n::current() == Language::English { kind.to_lowercase() } else { kind.to_string() };
                    tf("No {kind}", &[("kind", &kind)])
                }
            };
            let s = if q.is_empty() {
                tf("{what} in your library yet", &[("what", &what)])
            } else {
                tf("{what} in your library for “{q}”", &[("what", &what), ("q", q)])
            };
            text(ui, line, &s, 13., Weight::Regular, MUTED);
            return;
        }
        let (sort, view) = (self.extra.library_sort, self.extra.library_view);
        let (item, rail_item) = if css::spotify() { (64., 64.) } else { (ITEM, RAIL_ITEM) };
        let (shape, h, cols) = match view {
            _ if rail => (Shape::Cover(rail_item - if css::spotify() { 16. } else { 8. }), rail_item, 1),
            LibraryView::CompactList => (Shape::Line, LINE, 1),
            LibraryView::CompactGrid => {
                let w = a.width() - 24.;
                let cols = (w / (SMALL_COVER + 8.)).round().max(2.) as usize;
                (Shape::Cover(w / cols as f32 - 8.), w / cols as f32, cols)
            }
            _ => (Shape::Row, item, 1),
        };
        self.v.shelf_row = self.v.shelf_row.min(items.len() - 1);
        let mut moved = None;
        ui.in_rect("list", a, |ui| {
            ui.spacing = 0.;
            let grid = !rail && view == LibraryView::Grid;
            let key = ui.make_id("filter");
            let now = if rail { Id::new(sort) } else { Id::new((self.v.kind, self.library_filter(), sort, view)) };
            if ui.ctx.try_get::<Id>(key) != Some(now) {
                ui.ctx.set(key, now);
                set_scroll_offset(ui, if grid { "covers" } else { "items" }, Vec2::ZERO);
                self.v.shelf_row = 0
            }
            if grid {
                ScrollArea::new().id("covers").content_width(a.width() - 32.).fade(8., 24.).insets(6., 16.).show(ui, |ui| self.covers(ui, &items, COVER));
                return;
            }
            ScrollArea::new().id("items").fade(8., 24.).insets(0., 12.).show_rows(ui, h, items.len().div_ceil(cols), |ui, range| {
                for line in range {
                    let b = row(ui, h);
                    for n in line * cols..((line + 1) * cols).min(items.len()) {
                        let c = if cols > 1 { sub(b, 12. + (n % cols) as f32 * h, 0., h, h) } else { b.shrink2(vec2(8., 0.)) };
                        if let Some(step) = self.item(ui, c, &items[n], n, shape, cols) {
                            let next = n.saturating_add_signed(step).min(items.len() - 1);
                            self.v.shelf_row = next;
                            ui.ctx.set_focus(Some(ui.make_id(("item", &items[next].uri))));
                            moved = Some((next / cols) as f32 * h)
                        }
                    }
                }
            });
            if let Some(y) = moved {
                let at = scroll_offset(ui, "items").y;
                let lo = (y + h * 2. - a.height()).max(0.).min(y);
                scroll_to(ui, "items", vec2(0., at.clamp(lo, y)))
            }
        })
    }
    /// One library entry in `c`, with `cols` of them in a line. Returns a step when the arrow keys
    /// leave it.
    fn item(&mut self, ui: &mut Ui, c: Rect, i: &LibraryItem, n: usize, shape: Shape, cols: usize) -> Option<isize> {
        let id = ui.make_id(("item", &i.uri));
        let display = item_title(&i.uri, &i.name);
        self.v.right_targets.push((c, Menu::library_item(i)));
        let r = ui.interact(id, c, Sense::Click);
        if let Some(node) = ui.access(id, rust_glass::accessibility::Role::Button, c) {
            node.label(display);
        }
        if n == self.v.shelf_row {
            ui.focusable(id)
        }
        let h = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
        let route = item_route(i);
        let open = route.as_ref().is_some_and(|x| x.uri() == self.route.uri());
        let t = ui.ctx.animate_bool(id.with("on"), open, Tuning::SNAP);
        let plays = self.audio.is_context_active(route.as_ref().map_or(&i.uri, |r| r.uri()));
        let flat = css::spotify();
        let lit = if flat { 0.14 * t + 0.07 * h * (1. - t) } else { 0.1 * t + 0.06 * h * (1. - t) };
        ui.painter().fill(c, if flat { 6. } else { 10. }, Color::white(lit));
        let color = if plays { accent_color() } else { WHITE };
        let line = item_line(i);
        match shape {
            Shape::Cover(z) => {
                let art = Rect::from_center_size(c.center(), Vec2::splat(z));
                self.item_art(ui, art, i);
                if plays {
                    let m = Rect::from_center_size(art.max - vec2(9., 9.), vec2(20., 20.));
                    ui.painter().fill(m, 6., ink_color().fade(0.9));
                    bars(ui, m.center(), 11., self.audio.is_playing())
                }
                if r.hovered && cols > 1 {
                    tooltip(ui.ctx, id, c, display)
                } else if r.hovered {
                    beside(ui, id, c, display)
                }
            }
            Shape::Row => {
                let (z, x, name, weight, small) = if flat { (48., 68., 16., Weight::Regular, 14.) } else { (36., 54., 14.5, Weight::Semibold, 12.5) };
                let mid = c.height() * 0.5;
                self.item_art(ui, sub(c, 8., mid - z * 0.5, z, z), i);
                let w = c.width() - x - if plays { 32. } else { 8. };
                // Without a second line the name sits in the middle.
                let y = if line.is_empty() && !i.pinned { mid - 11. } else { mid - 19. };
                text(ui, sub(c, x, y, w, 21.), display, name, weight, color);
                let pin = if i.pinned { 16. } else { 0. };
                if i.pinned {
                    let color = if flat { accent_color() } else { faint_color() };
                    ui.painter().icon(vec2(c.left() + x + 6., c.top() + mid + 10.), 13., if flat { Icon::Pinned } else { Icon::Pin }, color)
                }
                text(ui, sub(c, x + pin, mid + 1., w - pin, 18.), &line, small, Weight::Regular, MUTED)
            }
            Shape::Line => {
                let w = c.width() - 16. - if plays || i.pinned { 24. } else { 0. };
                let name = ui.ctx.measure(display, 14., Weight::Semibold).x + 10.;
                text(ui, sub(c, 8., 0., w, c.height()), display, 14., Weight::Semibold, color);
                // Less than this holds no word.
                if w - name > 40. {
                    text(ui, sub(c, 8. + name, 0.5, w - name, c.height()), &line, 12.5, Weight::Regular, MUTED)
                }
                if i.pinned && !plays {
                    let color = if flat { accent_color() } else { faint_color() };
                    ui.painter().icon(vec2(c.right() - 16., c.center().y), 13., if flat { Icon::Pinned } else { Icon::Pin }, color)
                }
            }
        }
        if plays && !matches!(shape, Shape::Cover(_)) {
            bars(ui, vec2(c.right() - 18., c.center().y), 14., self.audio.is_playing())
        }
        ui.focus_ring(id, c.shrink(3.), 10.);
        if r.hovered {
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer
        }
        if r.clicked() {
            self.v.shelf_row = n;
            match route {
                Some(route) => self.navigate_side(route, 7 + n),
                None => self.open(ui.ctx, &i.uri),
            }
        } else if r.secondary_clicked {
            self.popup(ui.ctx, Menu::library_item(i))
        }
        if !r.focused {
            return None;
        }
        let line = cols as isize;
        let keys = [(Key::Down, line), (Key::Up, -line), (Key::Right, 1), (Key::Left, -1)];
        let keys = &keys[..if cols > 1 { 4 } else { 2 }];
        keys.iter().find(|(k, _)| ui.ctx.input.take_key(*k)).map(|(_, step)| *step)
    }
    fn item_art(&mut self, ui: &mut Ui, a: Rect, i: &LibraryItem) {
        if i.kind == LibraryKind::Folder {
            folder_art(ui, a)
        } else {
            self.cover(ui, a, &i.art, i.kind == LibraryKind::Artist, item_icon(i))
        }
    }
    /// The library folded to covers. A press on its edge opens it again.
    pub fn rail(&mut self, ui: &mut Ui) {
        let a = ui.available();
        let at = sidebar_index(&self.route);
        self.v.liked_apart = self.place_shown("Liked Songs");
        let line = |ui: &mut Ui, y: f32, i: Icon, label: &'static str, on: bool| {
            let b = sub(a, a.width() * 0.5 - 22., y, 44., 34.);
            let (r, h) = hit(ui, label, b, tr(label));
            let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SNAP);
            ui.painter().fill(b, 10., Color::white(0.06 * h * (1. - t) + 0.1 * t));
            ui.painter().icon(b.center(), 19., i, place_color(i, h, t));
            if r.hovered {
                beside(ui, r.id, b, tr(label))
            }
            r.clicked()
        };
        let mut y = 12.;
        for (n, (i, label, route)) in self.shown_places().into_iter().filter(|(n, _)| *n > 0) {
            if line(ui, y, i, label, at == Some(n)) {
                self.visit(route)
            }
            y += 36.
        }
        let mut bottom = a.bottom();
        if a.height() >= TALL {
            if line(ui, a.height() - 46., Icon::Gear, "Settings", self.route == Route::Settings) {
                self.visit(Route::Settings)
            }
            bottom -= 50.
        }
        self.items(ui, Rect { min: vec2(a.left(), a.top() + y + 8.), max: vec2(a.right(), bottom) }, true)
    }
    /// The library as covers, for people who search by eye. It follows the filters of the column.
    pub fn library_page(&mut self, ui: &mut Ui, route: &Route) {
        ui.spacing = 0.;
        let root = route.uri().is_empty();
        // A folder in a folder is only named on the page it was opened from.
        let folder = self.pages.iter().find_map(|(r, p)| match (r, p.as_ref()) {
            (Route::Library(_), Page::Library(l)) => l.items.iter().find(|i| i.uri == route.uri()),
            _ => None,
        });
        let name = folder.map_or_else(|| tr("Library").to_string(), |i| item_title(&i.uri, &i.name).to_string());
        page_title(ui, &name);
        ui.space(12.);
        if root && self.v.rail {
            let a = Rect::from_min_size(ui.next_pos(), vec2(ui.available_width(), 32.));
            let kinds = self.kinds(ui, sub(a, 0., 0., (a.width() - 80.).min(480.), 28.));
            row(ui, kinds);
            self.sort_button(ui, sub(a, a.width() - 68., -2., 32., 32.), tr("Sort"));
            if icon(ui, "create", sub(a, a.width() - 32., -2., 32., 32.), Icon::Plus, tr("Create playlist or folder"), false) {
                self.popup(ui.ctx, Menu::Create)
            }
            ui.space(16.);
        }
        let (kind, q) = if root { (self.v.kind, self.library_filter().to_owned()) } else { (None, String::new()) };
        let items = self.sorted(2, route, kind, q).unwrap_or_default();
        if items.is_empty() {
            let (title, hint) = if root {
                (tr("Nothing here"), tr("Choose another filter, or clear the search"))
            } else {
                (tr("This folder is empty"), tr("Move playlists here from their menu"))
            };
            state(ui, if root { Icon::Books } else { Icon::Folder }, title, hint, None);
            return;
        }
        self.covers(ui, &items, self.look.card)
    }
    /// Covers about `wish` wide with their names below, as many in a line as fit.
    fn covers(&mut self, ui: &mut Ui, items: &[LibraryItem], wish: f32) {
        let gap = self.look.space;
        let (cols, z, h) = model::tiles(ui.available_width(), wish, gap);
        for (n, b) in cells(ui, items.len(), cols, vec2(gap, gap + 2.), h) {
            let i = &items[n];
            if i.kind != LibraryKind::Folder {
                self.tile(ui, ("tile", &i.uri), b, &item_card(i), Menu::library_item(i));
                continue;
            }
            let title = item_title(&i.uri, &i.name);
            let (r, h) = hit(ui, ("tile", &i.uri), b, title);
            self.v.right_targets.push((b, Menu::library_item(i)));
            folder_art(ui, sub(b, 0., 0., z, z));
            text(ui, sub(b, 1., z + 7., z - 2., 21.), title, 14.5, Weight::Semibold, WHITE.lerp(accent_color(), h));
            text(ui, sub(b, 1., z + 27., z - 2., 19.), &item_line(i), 13., Weight::Regular, MUTED);
            if r.clicked() {
                self.go(Route::Library(i.uri.clone()))
            } else if r.secondary_clicked {
                self.popup(ui.ctx, Menu::library_item(i))
            }
        }
    }
    pub fn current(&self, u: &str) -> bool {
        self.audio.now_playing.as_ref().is_some_and(|t| t.uri == u)
    }
    pub fn playing(&self, u: &str) -> bool {
        self.audio.is_playing() && (self.current(u) || self.audio.is_context_active(u))
    }
    /// Pressing this row pauses or resumes instead of starting over.
    fn is_here(&self, u: &str, t: &Track, _idx: usize) -> bool {
        self.current(&t.uri) && self.audio.context_uri == u
    }
    pub fn play_index(&mut self, name: &str, u: &str, ts: &[Track], idx: usize, now: f64) {
        if ts.get(idx).is_none_or(|t| self.track_blocked(t)) {
            return;
        }
        if self.is_here(u, &ts[idx], idx) {
            if self.v.recent_start.as_ref().is_some_and(|(uri, at)| uri == &ts[idx].uri && now - *at < 0.45) {
                return;
            }
            self.toggle()
        } else {
            self.v.recent_start = Some((ts[idx].uri.clone(), now));
            if u.is_empty() {
                // Results of a search only share a word in their names. Alone, the song is followed
                // by music like it.
                self.single(&ts[idx])
            } else {
                self.start(name, u, ts, idx)
            }
        }
    }
    pub fn selected_tracks_in(&self, list: &Rows) -> Vec<Track> {
        if self.v.selected_tracks.is_empty() {
            return Vec::new();
        }
        let len = list.order.map_or(list.tracks.len(), |o| o.len().min(list.tracks.len()));
        let mut out = Vec::new();
        for i in 0..len {
            let src = list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
            if let Some(t) = list.tracks.get(src) {
                if self.v.selected_tracks.contains(&t.uri) {
                    out.push(t.clone());
                }
            }
        }
        out
    }

    fn clear_track_selection(&mut self) {
        self.v.selecting = false;
        self.v.selected_tracks.clear();
        self.v.selection_uri.clear();
        self.v.selection_anchor = None;
    }

    fn click_track_row_selection(&mut self, ui: &mut Ui, list: &Rows, display_index: usize, shift: bool) {
        let key = canonical_uri(list.uri);
        if !self.v.selecting || self.v.selection_uri != key {
            self.v.selecting = true;
            self.v.selection_uri = key;
            self.v.selected_tracks.clear();
            self.v.selection_anchor = None;
        }
        let len = list.order.map_or(list.tracks.len(), |o| o.len().min(list.tracks.len()));
        let idx_at = |i: usize| list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
        let at = |i: usize| list.tracks.get(idx_at(i));
        if shift {
            if let Some(anchor) = self.v.selection_anchor {
                let (a, b) = if anchor <= display_index {
                    (anchor, display_index)
                } else {
                    (display_index, anchor)
                };
                for i in a..=b.min(len.saturating_sub(1)) {
                    if let Some(t) = at(i) {
                        if offline::can_download(t) {
                            self.v.selected_tracks.insert(t.uri.clone());
                        }
                    }
                }
                self.v.selection_anchor = Some(display_index);
                ui.ctx.request_repaint();
                return;
            }
        }
        if let Some(t) = at(display_index) {
            if offline::can_download(t) {
                if !self.v.selected_tracks.remove(&t.uri) {
                    self.v.selected_tracks.insert(t.uri.clone());
                }
                self.v.selection_anchor = Some(display_index);
                ui.ctx.request_repaint();
            }
        }
    }

    fn track_selection_bar(&mut self, ui: &mut Ui, list: &Rows) {
        let a = row(ui, 44.);
        ui.painter().fill(a, 8., Color::white(0.06));
        let tracks = self.selected_tracks_in(list);
        let count = self.v.selected_tracks.len();
        let label = if count == 0 {
            tr("Select tracks").to_string()
        } else {
            tf("{count} selected", &[("count", &count.to_string())])
        };
        let room = (a.width() - 340.).max(110.);
        let l = clamp(ui, &label, 13.5, Weight::Semibold, room, 1);
        ui.painter().text(vec2(a.left() + 14., a.center().y - l.size.y * 0.5), &l, WHITE);
        let can = !tracks.is_empty();
        let mut x = a.right() - 8.;
        let cancel_w = 32.;
        let cancel = rect(x - cancel_w, a.top() + 6., cancel_w, 32.);
        let clear = icon(ui, "select-cancel", cancel, Icon::Close, tr("Cancel"), false);
        x -= cancel_w + 8.;
        let dl = tr("Download");
        let dl_w = (ui.ctx.measure(dl, 13.5, Weight::Semibold).x + 44.).max(94.);
        let dl_rect = rect(x - dl_w, a.top() + 6., dl_w, 32.);
        let old = ui.enabled;
        ui.enabled = old && can;
        let download = pill(ui, "select-download", dl_rect, dl, Some(Icon::Download), false);
        ui.enabled = old;
        x -= dl_w + 8.;
        let to_label = tr("Download to…");
        let to_w = (ui.ctx.measure(to_label, 13.5, Weight::Semibold).x + 44.).max(112.);
        let mut to_folder = false;
        // Android saves them in one folder, `offline::PHONE_FOLDER`.
        if x - to_w > a.left() + 90. && !cfg!(target_os = "android") {
            let to_rect = rect(x - to_w, a.top() + 6., to_w, 32.);
            ui.enabled = old && can;
            to_folder = pill(ui, "select-download-to", to_rect, to_label, Some(Icon::Folder), false);
            ui.enabled = old;
        }
        if clear {
            self.clear_track_selection();
            ui.ctx.request_repaint();
        } else if can && download {
            let source = list.uri.to_string();
            self.clear_track_selection();
            self.start_export(ui.ctx, tracks, source, None);
        } else if can && to_folder {
            let source = list.uri.to_string();
            self.clear_track_selection();
            self.pick_download_folder(ui.ctx, Some(offline::ExportPick { tracks, source }));
        }
    }

    pub fn rows(&mut self, ui: &mut Ui, list: Rows) {
        let (w, h) = (ui.available_width(), self.look.row);
        let ts = list.tracks;
        let len = list.order.map_or(ts.len(), |o| o.len().min(ts.len()));
        let album = w > 640.
            && !list.uri.starts_with("spotify:album:")
            && ts.iter().take(30).any(|t| t.album.as_ref().is_some_and(|a| !a.name.is_empty()));
        let mix = self.mixes(list.uri);
        if mix {
            self.want_tempos(list.uri, ts.len(), ts.iter().map(|t| t.uri.as_str()))
        }
        // Tempo and key take the place of how often a song was played.
        let tempo_w = if mix && w > 520. { 150. } else { 0. };
        let plays = !mix && w > 860. && ts.iter().take(30).any(|t| t.playcount.is_some());
        let flat = css::spotify();
        if self.v.selecting && canonical_uri(list.uri) == self.v.selection_uri {
            self.track_selection_bar(ui, &list);
        }
        let choosing = self.v.selecting && canonical_uri(list.uri) == self.v.selection_uri;
        let liked_page = list.uri == LIKED || list.uri == LIKED_SONGS_URI || self.route.uri() == LIKED;
        let added = w > 760. && (liked_page || flat && ts.iter().take(30).any(|t| !t.added_at.is_empty()));
        const DATE_W: f32 = 132.;
        let time_x = w - 92.;
        let cols_right = time_x - 40.;
        let date_x = if added { cols_right - DATE_W } else { cols_right };
        let plays_x = if plays { date_x - if flat && added { 28. } else { 8. } - 96. } else { date_x };
        let text_x = if list.art { 46. + h } else { 46. };
        let free = plays_x - text_x - 8. - tempo_w;
        let title_w = (if album { free * 0.57 } else { free }).max(60.);
        let tempo_x = text_x + title_w + 18.;
        let album_x = tempo_x + tempo_w;
        // Spotify leaves the popular songs of an artist without one.
        let names = if flat { !list.uri.starts_with("spotify:artist:") } else { album || plays || added || mix };
        if names {
            let a = row(ui, if flat { 34. } else { 36. });
            let (size, quiet) = (12.5, if flat { MUTED } else { FAINT });
            let a = sub(a, 0., 0., w, if flat { 32. } else { 33. });
            if flat {
                center(ui, sub(a, 0., 0., 42., 26.), "#", size, Weight::Regular, MUTED);
                ui.painter().fill(sub(a, 0., 31., w, 1.), 0., Color::white(0.1))
            } else {
                ui.painter().fill(sub(a, 0., 32., w, 1.), 0., Color::white(0.08))
            }
            text(ui, sub(a, if flat { 46. } else { text_x }, 0., 120., 26.), tr("Title"), size, Weight::Medium, quiet);
            if tempo_w > 0. {
                text(ui, sub(a, tempo_x, 0., 60., 26.), tr("BPM"), size, Weight::Medium, quiet);
                text(ui, sub(a, tempo_x + 76., 0., 70., 26.), tr("Key"), size, Weight::Medium, quiet)
            }
            if album {
                text(ui, sub(a, album_x, 0., 120., 26.), tr("Album"), size, Weight::Medium, quiet);
            }
            if added {
                text(ui, sub(a, date_x, 0., DATE_W, 26.), tr("Date added"), size, Weight::Medium, quiet);
            }
            if plays {
                right(ui, sub(a, plays_x, 0., 92., 26.), tr("Plays"), size, Weight::Medium, quiet);
            }
            if flat {
                ui.painter().icon(vec2(a.left() + time_x + 42., a.top() + 13.), 17., Icon::Clock, muted_color())
            } else {
                right(ui, sub(a, time_x, 0., 50., 26.), tr("Time"), size, Weight::Medium, quiet)
            }
        }
        // Text next to and below the names of songs.
        let small = if flat { 12.2 } else { 13. };
        let n = list.limit.min(len);
        // Between two songs there is their transition.
        let step = h + if mix { mixer::GAP } else { 0. };
        let area = row(ui, step * n as f32);
        // Only rows in view are laid out, so three thousand cost the same as twenty.
        let first = ((ui.clip.top() - area.top()) / step).floor().max(0.) as usize;
        let last = (((ui.clip.bottom() - area.top()) / step).ceil().max(0.) as usize).min(n);
        for i in first..last {
            let src = list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
            let Some(t) = ts.get(src) else { continue };
            let b = sub(area, 0., step * i as f32, w, if flat { h } else { h - 2. });
            let id = ui.make_id(("row", list.limit, i, &t.uri));
            // A song added through Fourify can be taken out of any playlist, one of Spotify only of the listener's own.
            let source = list.own.and_then(|l| {
                let own = l.owner == "You";
                l.uids.get(src).filter(|x| !x.is_empty() && (own || playlist_extras::is_extra(x))).map(|x| (list.uri.to_owned(), x.clone()))
            });
            // A finger pulls the song to the right to queue it.
            let (x, queued) = if choosing { (0., false) } else { phone::pull(ui, id.with("pull"), b) };
            let b = b.translate(vec2(x, 0.));
            let mid = |x: f32, w: f32| sub(b, x, 0., w, b.height());
            if queued {
                self.queue_song(ui.ctx, t, false)
            }
            self.v.right_targets.push((b, Menu::track(t.clone(), source.clone())));
            let name = if t.title.is_empty() {
                tr("Untitled")
            } else {
                item_title(&t.uri, &t.title)
            };
            let (r, _) = hit(ui, id, b, name);
            let menu_open = matches!(&self.v.menu, Some(Menu::Song(song, _)) if song.uri == t.uri);
            let inside = r.hovered || self.over(ui, b) || menu_open;
            let hover = ui.ctx.animate_bool(id.with("inside"), inside, Tuning::SNAP);
            let on = self.current(&t.uri);
            let pickable = offline::can_download(t);
            let picked = choosing && pickable && self.v.selected_tracks.contains(&t.uri);
            if flat {
                let base = Color::white(0.1 * hover);
                ui.painter().fill(b, 4., base.lerp(accent_color().fade(0.2), if picked { 1. } else { 0. }));
            } else {
                let base = Color::white((0.075 * hover).max(if on { 0.06 } else { 0. }));
                ui.painter().fill(b, 10., base.lerp(accent_color().fade(0.16), if picked { 1. } else { 0. }));
            }
            let index = mid(0., 42.);
            if choosing && pickable {
                let c = index.center();
                if picked {
                    ui.painter().icon(c, 19., Icon::CheckCircle, accent_color());
                } else {
                    let ring = Rect::from_center_size(c, Vec2::splat(18.));
                    ui.painter().stroke(ring, Corner::Capsule, 1.6, WHITE.fade(0.4 + 0.35 * hover));
                }
            } else if hover > 0.01 {
                let glyph = if self.audio.is_playing() && self.is_here(list.uri, t, i) { Icon::Pause } else { Icon::Play };
                ui.painter().icon(index.center(), 15., glyph, WHITE.fade(hover));
            }
            if on && hover < 0.99 && !(choosing && pickable) {
                let old = ui.opacity;
                ui.opacity *= 1. - hover;
                bars(ui, index.center(), 15., self.audio.is_playing());
                ui.opacity = old;
            } else if hover < 0.99 && !(choosing && pickable) {
                center(ui, index, &(i + 1).to_string(), if flat { 14.5 } else { 13. }, Weight::Regular, muted_color().fade(1. - hover));
            }
            if list.art {
                let z = if flat { 40. } else { (h * 0.74).floor() };
                self.cover(ui, sub(b, 46., (b.height() - z) * 0.5, z, z), &t.art, false, Icon::Music);
            }
            let artists = !t.artist_names.is_empty();
            let y = b.height() * 0.5;
            let title = sub(b, text_x, if artists { y - 20. } else { y - 11. }, title_w, 22.);
            let (size, weight) = if flat { (14.5, Weight::Regular) } else { (15., Weight::Semibold) };
            text(ui, title, name, size, weight, if on { accent_color() } else { WHITE });
            let (mut on_artist, mut on_album) = (false, false);
            if artists {
                let mut artists_x = text_x;
                if self.downloads.has_track(&t.uri) {
                    let mut p = ui.painter();
                    download_glyph(
                        &mut p,
                        vec2(b.left() + artists_x + 7., b.top() + y + 9.),
                        7.,
                        if flat { SPOTIFY_GREEN } else { faint_color() },
                        if flat { text_color() } else { ink_color() },
                    );
                    artists_x += 20.;
                }
                if t.explicit {
                    artists_x += explicit_badge(ui, sub(b, artists_x, y, 17., 18.));
                }
                let artists_w = (title_w - (artists_x - text_x)).max(10.);
                on_artist = self.artist_line(ui, id.with("by"), sub(b, artists_x, y, artists_w, 18.), t, small);
            }
            if let Some(tempo) = self.tempo(&t.uri).filter(|_| tempo_w > 0.).cloned() {
                text(ui, mid(tempo_x, 60.), &format!("{:.0}", tempo.bpm), 12.5, Weight::Regular, MUTED);
                mixer::key_chip(ui, mid(tempo_x + 76., 60.), &tempo)
            }
            // The player passes over what it cannot play.
            let later = (i + 1..n).filter(|_| mix && t.is_playable()).filter_map(|n| ts.get(list.order.map_or(n, |o| o[n])));
            if let Some(next) = later.into_iter().find(|t| t.is_playable() && !self.track_blocked(t)) {
                self.transition_chip(ui, id.with("transition"), sub(area, if flat { 46. } else { 42. }, step * i as f32 + h, w - 46., mixer::GAP), list.uri, [t, next])
            }
            if let Some(al) = t.album.as_ref().filter(|_| album) {
                let a = mid(album_x, date_x - album_x - 14.);
                let (open, menu) = link_text_ex(ui, id.with("album"), a, &al.name, small, Weight::Regular, MUTED);
                on_album = menu;
                if open && !al.uri.is_empty() {
                    self.open(ui.ctx, &al.uri)
                }
            }
            if added {
                let when = format_added_at(&t.added_at);
                if !when.is_empty() {
                    text(ui, mid(date_x, DATE_W), &when, small, Weight::Regular, MUTED);
                }
            }
            if let Some(n) = t.playcount.filter(|_| plays) {
                right(ui, mid(plays_x, 92.), &format_count(n), small, Weight::Regular, MUTED);
            }
            self.heart(ui, id.with("like"), sub(b, time_x - 34., y - 17., 34., 34.), t, phone::shown(hover));
            let time = if t.duration_ms == 0 {
                "–".into()
            } else if flat && mix {
                format_ms(t.duration_ms.saturating_add(500))
            } else {
                format_ms(t.duration_ms)
            };
            right(ui, mid(time_x, 50.), &time, small, Weight::Regular, MUTED);
            let old = ui.opacity;
            ui.opacity *= phone::shown(hover);
            let dots = icon(ui, id.with("dots"), sub(b, w - 38., y - 17., 34., 34.), Icon::Ellipsis, tr("Song options"), false);
            ui.opacity = old;
            if dots || on_album || r.secondary_clicked && !on_artist {
                self.popup(ui.ctx, Menu::track(t.clone(), source))
            } else if r.clicked() {
                let mods = ui.ctx.input.modifiers;
                if choosing {
                    if pickable {
                        self.click_track_row_selection(ui, &list, i, mods.shift);
                    }
                } else if (mods.command || mods.ctrl || mods.shift) && pickable {
                    self.click_track_row_selection(ui, &list, i, mods.shift);
                    ui.ctx.request_repaint();
                } else if self.track_blocked(t) {
                    ui.ctx.toast(Some(Icon::Warning), tr("This artist is blocked."))
                } else {
                    if let Route::Search(q) = &self.route {
                        let q = q.clone();
                        self.extra.remember(&q);
                        self.remember_history(recent_item_from_track(t));
                    }
                    let ordered: Vec<Track>;
                    let play_ts: &[Track] = if let Some(o) = list.order {
                        ordered = o.iter().filter_map(|&j| ts.get(j).cloned()).collect();
                        &ordered
                    } else {
                        ts
                    };
                    self.play_index(list.name, list.uri, play_ts, i, ui.ctx.time)
                }
            }
        }
    }
    pub fn files(&mut self, ui: &mut Ui, ts: &[Track]) {
        ui.spacing = 0.;
        let tab = self.v.files_tab.min(1);
        page_title(ui, if tab == 1 { tr("Downloads") } else { tr("Local files") });
        let labels = [tr("Local files"), tr("Downloads")];
        let mut current = tab as usize;
        if ui.add(Segmented::new(&mut current, &labels).width(ui.available_width().min(280.))).changed() {
            self.v.files_tab = current.min(1) as u8;
        }
        ui.space(14.);
        if self.v.files_tab == 1 {
            self.downloads_page(ui);
            return;
        }
        // Folders and files of older versions, which are scanned where they are.
        let folders = self.prefs.local_folders.clone();
        let files = self.prefs.local_files.len();
        let scanned = !folders.is_empty() || files > 0;
        let adding = if self.v.importing { tr("Adding…") } else { tr("Add songs") };
        if !scanned && ts.is_empty() {
            let hint = if cfg!(target_os = "android") {
                tr("Choose songs on your phone: MP3, M4A, AAC, FLAC, Ogg, WAV")
            } else {
                tr("Choose songs on your computer or drop them here: MP3, M4A, AAC, FLAC, Ogg, WAV")
            };
            if state(ui, Icon::Music, tr("No songs yet"), hint, Some((adding, Icon::Plus))) && !self.v.importing && self.can_pick(ui.ctx) {
                self.jobs.pick_songs()
            }
            return;
        }
        let a = row(ui, 36.);
        let add = button_width(ui, adding, 14., 51., 126.);
        let label = if self.v.scanning { tr("Scanning…") } else { tr("Rescan") };
        // Only the songs of folders need looking at again.
        let rescan = if scanned { button_width(ui, label, 14., 51., 118.) } else { 0. };
        // The filter needs its 120 points more than this button its words.
        let words = a.width() >= add + rescan + 144.;
        let rescan = if words || !scanned { rescan } else { 36. };
        if pill(ui, "add-songs", sub(a, 0., 0., add, 36.), adding, Some(Icon::Plus), false) && !self.v.importing && self.can_pick(ui.ctx) {
            self.jobs.pick_songs()
        }
        if scanned {
            let b = sub(a, add + 8., 0., rescan, 36.);
            if if words { pill(ui, "rescan", b, label, Some(Icon::Repeat), false) } else { icon(ui, "rescan", b, Icon::Repeat, label, false) } {
                self.scan()
            }
        }
        let gap = if scanned { 24. } else { 16. };
        let w = (a.width() - add - rescan - gap).clamp(120., 320.);
        self.v.editing |= ui.in_rect("local-filter", sub(a, a.width() - w, 0., w, 36.), |ui| ui.add(TextEdit::new(&mut self.v.local_filter).search().hint(tr("Filter")).width(w)).focused);
        ui.space(10.);
        let note = tr("Songs you add are copied into Fourify, so they keep playing when the original is moved or deleted. Add them to any playlist from their menu.");
        ui.styled_text(note, TextStyle::new(13.).wrap(ui.available_width()), muted_color());
        ui.space(12.);
        if scanned {
            section_title(ui, tr("Folders added before"));
            ui.space(6.);
            for (i, path) in folders.iter().enumerate() {
                let a = row(ui, 36.);
                let (_, h) = hit(ui, ("folder", i), a, path);
                ui.painter().fill(a, 10., Color::white(0.05 * h));
                ui.painter().icon(vec2(a.left() + 14., a.center().y), 17., Icon::Folder, muted_color());
                text(ui, sub(a, 34., 0., a.width() - 76., 36.), path, 14., Weight::Regular, muted_color().lerp(WHITE, h));
                if !self.v.scanning && icon(ui, ("remove", i), sub(a, a.width() - 34., 1., 34., 34.), Icon::Close, tr("Remove folder"), false) {
                    self.forget(vec![path.clone()])
                }
            }
            if files > 0 {
                let a = row(ui, 36.);
                let label = tf("Separate files: {count}", &[("count", &files.to_string())]);
                ui.painter().icon(vec2(a.left() + 14., a.center().y), 17., Icon::Music, muted_color());
                text(ui, sub(a, 34., 0., a.width() - 76., 36.), &label, 14., Weight::Regular, muted_color());
                if !self.v.scanning && icon(ui, "remove-files", sub(a, a.width() - 34., 1., 34., 34.), Icon::Close, tr("Remove these files from the list"), false) {
                    self.forget(self.prefs.local_files.clone())
                }
            }
            ui.space(14.);
        }
        let q = self.v.local_filter.trim().to_lowercase();
        let filter: Vec<Track> = if q.is_empty() {
            vec![]
        } else {
            ts.iter().filter(|t| t.title.to_lowercase().contains(&q) || t.artist_names.to_lowercase().contains(&q)).cloned().collect()
        };
        let songs = if q.is_empty() { ts } else { &filter };
        if songs.is_empty() {
            let (title, hint) = if q.is_empty() {
                (tr("No songs yet"), tr("Choose songs on your computer or drop them here: MP3, M4A, AAC, FLAC, Ogg, WAV"))
            } else {
                (tr("No songs match the filter"), tr("Try part of a title or an artist"))
            };
            state(ui, Icon::Music, title, hint, None);
        } else {
            self.rows(ui, Rows { name: tr("Local files"), uri: LOCAL, tracks: songs, order: None, own: None, limit: usize::MAX, art: ui.available_width() >= pages::TIGHT })
        }
    }
    fn downloads_page(&mut self, ui: &mut Ui) {
        ui.spacing = 0.;
        let songs = self.downloads.track_count();
        let lists = self.downloads.playlists.len();
        let mut playlists: Vec<OfflinePlaylist> = self.downloads.playlists.values().cloned().collect();
        playlists.sort_by_cached_key(|p| p.title.to_lowercase());
        let mut tracks = self.downloads.standalone_tracks();
        for t in &mut tracks {
            if t.title == t.uri {
                if let Some(found) = self.pages.values().find_map(|p| match &**p {
                    Page::List(l) => l.tracks.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Album(a) => a.tracks.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Files(ts) => ts.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Show(_, ts) => ts.iter().find(|x| x.uri == t.uri).cloned(),
                    Page::Track(x) if x.uri == t.uri => Some(x.clone()),
                    _ => None,
                }) {
                    *t = found;
                } else if let Some(now) = self.audio.now_playing.as_ref().filter(|x| x.uri == t.uri) {
                    *t = now.clone();
                }
            }
        }
        if lists == 0 && songs == 0 {
            state(ui, Icon::Download, tr("No downloaded music yet"), tr("Download tracks, playlists or albums to listen offline"), None);
            return;
        }
        let a = row(ui, 72.);
        let gap = 10.;
        let w = ((a.width() - gap) * 0.5).max(100.);
        for (n, (count, label, icon)) in [
            (songs, tr("Downloaded songs"), Icon::Download),
            (lists, tr("Downloaded playlists"), Icon::MusicQueue),
        ]
        .into_iter()
        .enumerate()
        {
            let c = sub(a, n as f32 * (w + gap), 0., w, 72.);
            ui.painter().fill(c, 14., Color::white(0.055));
            ui.painter().icon(vec2(c.left() + 24., c.center().y), 22., icon, accent_color());
            text(ui, sub(c, 46., 13., c.width() - 56., 26.), &count.to_string(), 24., Weight::Bold, WHITE);
            text(ui, sub(c, 46., 40., c.width() - 56., 18.), label, 12.5, Weight::Regular, MUTED);
        }
        ui.space(18.);
        if !playlists.is_empty() {
            section_title(ui, tr("Playlists and albums"));
            ui.space(8.);
            for (n, p) in playlists.iter().enumerate() {
                let b = row(ui, 56.);
                let (r, h) = hit(ui, ("dl-list", n, &p.uri), b, &p.title);
                ui.painter().fill(b, 10., Color::white(0.055 * h));
                let art = Rect::from_center_size(vec2(b.left() + 28., b.center().y), Vec2::splat(42.));
                self.cover(ui, art, &p.art, false, if p.uri == LIKED { Icon::Heart } else { Icon::Music });
                text(ui, sub(b, 60., 8., b.width() - 120., 22.), &p.title, 15., Weight::Medium, WHITE);
                let kind = if p.uri == LIKED {
                    tr("Liked Songs")
                } else if p.kind == OfflineKind::Album {
                    tr("Album")
                } else {
                    tr("Playlist")
                };
                let count = i18n::tn("{count} song", "{count} songs", p.tracks.len() as u64);
                text(ui, sub(b, 60., 29., b.width() - 120., 18.), &format!("{kind} · {count}"), 12.5, Weight::Regular, MUTED);
                let remove = sub(b, b.width() - 42., (b.height() - 34.) * 0.5, 34., 34.);
                if icon(ui, ("dl-remove-list", n, &p.uri), remove, Icon::Trash, tr("Remove download"), false) {
                    self.remove_download(ui.ctx, &p.uri);
                } else if r.clicked() {
                    if let Some(route) = Route::link(&p.uri) {
                        self.go(route)
                    } else {
                        self.open(ui.ctx, &p.uri)
                    }
                }
            }
            ui.space(12.);
        }
        if !tracks.is_empty() {
            section_title(ui, tr("Songs"));
            ui.space(8.);
            self.rows(ui, Rows { name: tr("Downloads"), uri: "rustify:downloads", tracks: &tracks, order: None, own: None, limit: usize::MAX, art: ui.available_width() >= pages::TIGHT });
        }
    }
    /// Takes the songs in `gone` from the list, except for what another entry still covers. The
    /// entries themselves go once that is saved, so a failed attempt can be repeated.
    fn forget(&mut self, gone: Vec<String>) {
        let jobs = self.jobs.clone();
        self.v.scanning = true;
        let keep: Vec<_> = self.prefs.local_folders.iter().chain(&self.prefs.local_files).filter(|p| !gone.contains(p)).cloned().collect();
        tokio::task::spawn_blocking(move || {
            let done = local_files::change_registry(|files| {
                let any = |list: &[String], f: &local_files::LocalFile| list.iter().any(|p| local_files::within(&f.path, p.as_ref()));
                files.retain(|f| !any(&gone, f) || any(&keep, f));
                Ok(())
            });
            jobs.send(match done {
                Ok(()) => Event::Forgotten(gone),
                Err(_) => Event::Scanned(false),
            })
        });
    }
    pub fn settings(&mut self, ui: &mut Ui) {
        page_title(ui, tr("Settings"));
        let search = row(ui, 44.);
        let r = ui.in_rect("settings-search", sub(search, 0., 2., search.width(), 38.), |ui| {
            let a = ui.available();
            ui.add(TextEdit::new(&mut self.v.settings_query).search().hint(tr("Search settings")).width(a.width()))
        });
        ui.ctx.access_label(r.id, tr("Search settings"));
        self.v.editing |= r.focused;
        let q = self.v.settings_query.trim().to_lowercase();
        let searching = !q.is_empty();
        if searching {
            SETTINGS_FOUND.set(0);
        }
        let note = |ui: &mut Ui, s: &str| {
            if !searching {
                ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
            }
        };
        ui.space(4.);
        if let Some(b) = self.setting(ui, tr("Language")) {
            let current = self.extra.language.unwrap_or_else(i18n::current);
            let mut selected = current.index();
            let names: Vec<&str> = Language::ALL.iter().map(|l| l.native_name()).collect();
            let picked = ui.in_rect("language", b, |ui| {
                ComboBox::new(&mut selected, &names)
                    .width(b.width())
                    .max_height(220.)
                    .show(ui)
            });
            if picked {
                let next = Language::from_index(selected);
                if next != current {
                    self.extra.language = Some(next);
                    i18n::set(next);
                    self.v.lang_at = ui.ctx.time.max(0.001);
                    self.save();
                    crate::tray::refresh_language();
                    // Spotify's own titles are in the old language.
                    self.pages.retain(|r, _| matches!(r, Route::Profile | Route::Library(_)));
                    self.loading.clear();
                    self.errors.clear();
                    self.reload(Route::library());
                    ui.ctx.request_repaint();
                }
            }
        }
        if !searching {
            ui.space(8.);
            let a = row(ui, 94.);
            surface(ui, a, 23., 0.);
            // The words need the room on a phone.
            let tight = !css::spotify() && a.width() < 420.;
            let exit = button_width(ui, tr("Sign out"), 14., if tight { 24. } else { 32. }, if tight { 80. } else { 118. });
            if let Some(p) = self.pages.get(&Route::Profile).cloned() {
                if let Page::Profile(user) = p.as_ref() {
                    let face = if tight { sub(a, 14., 23., 48., 48.) } else { sub(a, 15., 14., 66., 66.) };
                    self.cover(ui, face, &user.avatar, true, Icon::User);
                    let left = if tight { 74. } else { 98. };
                    let wide = a.width() - exit - left - if tight { 24. } else { 39. };
                    let status = if self.v.plan.is_empty() {
                        tr("Signed in with Spotify").into()
                    } else {
                        format!("Spotify {}, {}", self.v.plan, self.v.market)
                    };
                    if let Some(me) = own_profile(user) {
                        // The page of the profile tells who follows the listener and whom they follow.
                        self.ensure(&me);
                        let mut open = hit(ui, "me-face", face, tr("Open profile")).0.clicked();
                        open |= link_text_ex(ui, "me-name", sub(a, left, 10., wide, 32.), &user.display_name, if tight { 19. } else { 22. }, Weight::Bold, WHITE).0;
                        text(ui, sub(a, left, 42., wide, 21.), &status, 13.5, Weight::Regular, MUTED);
                        let line = match self.pages.get(&me).map(AsRef::as_ref) {
                            Some(Page::User(u)) => follow_counts(u.followers, u.following),
                            _ => tr("Open profile").into(),
                        };
                        open |= link_text_ex(ui, "me-counts", sub(a, left, 63., wide, 21.), &line, 13.5, Weight::Regular, MUTED).0;
                        if open {
                            self.go(me)
                        }
                    } else {
                        text(ui, sub(a, left, 14., wide, 36.), &user.display_name, 22., Weight::Bold, WHITE);
                        text(ui, sub(a, left, 49., wide, 25.), &status, 14., Weight::Regular, MUTED)
                    }
                }
            } else {
                text(
                    ui,
                    a.shrink(18.),
                    tr("Spotify account"),
                    19.,
                    Weight::Semibold,
                    WHITE,
                )
            }
            if pill(
                ui,
                "exit",
                sub(a, a.width() - if tight { 14. } else { 19. } - exit, 28., exit, 38.),
                tr("Sign out"),
                None,
                false,
            ) {
                self.popup(ui.ctx, Menu::Logout)
            }
        }
        if !searching { group(ui, tr("Playback")); }
        if let Some(a) = self.setting(ui, tr("Volume")) {
            self.volume(ui, a);
        }
        if let Some(b) = self.setting(ui, tr("Audio output")) {
            if pill(ui, "output", b, tr("Choose device"), Some(Icon::Devices), false) {
                self.v.pane = Pane::AudioOutput;
                self.jobs.outputs()
            }
        }
        let labels: Vec<&str> = AudioQuality::ALL.iter().map(|q| tr(q.label())).collect();
        if let Some(b) = self.setting(ui, tr("Streaming quality")) {
            let mut quality = self.extra.audio_quality.index();
            let picked = ui.in_rect("streaming-quality", b, |ui| {
                ComboBox::new(&mut quality, &labels)
                    .width(b.width())
                    .max_height(260.)
                    .show(ui)
            });
            if picked {
                let next = AudioQuality::from_index(quality);
                if next != self.extra.audio_quality {
                    self.extra.audio_quality = next;
                    rustify_core::spclient::set_audio_quality(next);
                    self.save();
                    if self.remote_target().is_none() && self.audio.now_playing.is_some() {
                        self.player.reload_audio();
                    }
                }
            }
        }
        note(ui, tr(self.extra.audio_quality.detail()));
        if !searching {
            let format = &self.audio.format_label;
            let target = playback::stream_name(format)
                .filter(|_| self.audio.now_playing.is_some())
                .map(|name| (name.to_owned(), playback::stream_badge(format)));
            if self.v.stream_note != target {
                self.v.stream_note_prev = self.v.stream_note.take();
                self.v.stream_note = target;
                self.v.stream_note_at = ui.ctx.time.max(0.001);
            }
            let t = if self.extra.reduce || self.v.stream_note_at <= 0. {
                1.
            } else {
                ((ui.ctx.time - self.v.stream_note_at) / 0.18).clamp(0., 1.) as f32
            };
            if t < 1. {
                ui.ctx.request_repaint()
            }
            let ease = t * t * (3. - 2. * t);
            // Both notes share one slot, so "Downloads" never moves when the line changes.
            let fallback = tr("Auto picks the best quality available. Lossless prefers FLAC and falls back to 320 kbps; requires Spotify Premium.");
            let fallback_layout = ui.layout_text(fallback, &TextStyle::new(14.).wrap(ui.available_width()));
            let a = row(ui, fallback_layout.size.y.max(28.));
            let draw_note = |ui: &mut Ui, note: &Option<(String, Option<&'static str>)>, alpha: f32| {
                if alpha <= 0.002 {
                    return;
                }
                match note {
                    None => {
                        let y = (a.center().y - fallback_layout.size.y * 0.5).round();
                        ui.painter().text(vec2(a.left().round(), y), &fallback_layout, muted_color().fade(alpha));
                    }
                    Some((name, badge)) => {
                        let line = tf("Currently playing: {format}", &[("format", name)]);
                        let l = ui.layout_text(&line, &TextStyle::new(14.));
                        let y = (a.center().y - l.size.y * 0.5).round();
                        ui.painter().text(vec2(a.left().round(), y), &l, muted_color().fade(alpha));
                        if let Some(badge) = badge {
                            let bl = ui.layout_text(badge, &TextStyle::new(11.5).weight(Weight::Semibold));
                            let badge_w = bl.size.x + 22.;
                            let bx = (a.left() + l.size.x + 10.).min((a.right() - badge_w).max(a.left()));
                            let b = rect(bx, a.center().y - 11., badge_w, 22.);
                            let ground = if css::spotify() { Color::hex(0x3b82f6) } else { Color::white(0.14) };
                            ui.painter().fill(b, Corner::Capsule, ground.fade(alpha));
                            ui.painter().text(
                                vec2((b.center().x - bl.size.x * 0.5).round(), (b.center().y - bl.size.y * 0.5).round()),
                                &bl,
                                WHITE.fade(alpha),
                            );
                        }
                    }
                }
            };
            if self.v.stream_note_at > 0. && t < 1. {
                draw_note(ui, &self.v.stream_note_prev, 1. - ease);
            }
            draw_note(ui, &self.v.stream_note, if self.v.stream_note_at > 0. { ease } else { 1. });
        }
        if !searching { group(ui, tr("Downloads")); }
        if let Some(b) = self.setting(ui, tr("Download quality")) {
            let mut quality = self.extra.download_quality.index();
            let picked = ui.in_rect("download-quality", b, |ui| {
                ComboBox::new(&mut quality, &labels)
                    .width(b.width())
                    .max_height(260.)
                    .show(ui)
            });
            if picked {
                self.extra.download_quality = AudioQuality::from_index(quality);
                self.save();
            }
        }
        note(ui, tr(self.extra.download_quality.detail()));
        if let Some(a) = self.setting(ui, tr("Download folder")) {
            // Android has one folder for them.
            if !cfg!(target_os = "android") && pill(ui, "download-folder", a, tr("Change…"), Some(Icon::Folder), false) {
                self.pick_download_folder(ui.ctx, None);
            }
        }
        if !searching {
            let folder = if cfg!(target_os = "android") {
                offline::PHONE_FOLDER.to_owned()
            } else {
                self.download_dir().display().to_string()
            };
            let a = row(ui, 24.);
            let l = clamp(ui, &folder, 12.5, Weight::Regular, a.width(), 1);
            ui.painter().text(vec2(a.left(), a.center().y - l.size.y * 0.5), &l, MUTED);
            if let Some(exp) = self.v.export.as_ref() {
                let (done, total, current, canceling) =
                    (exp.done, exp.total, exp.current.clone(), exp.canceling);
                let label = if canceling {
                    tr("Canceling…").to_string()
                } else if total > 0 {
                    tf(
                        "Downloading {done} of {total}",
                        &[("done", &done.to_string()), ("total", &total.to_string())],
                    )
                } else {
                    tr("Downloading…").to_string()
                };
                let a = row(ui, 32.);
                text(ui, sub(a, 0., 0., a.width() - 92., 32.), &label, 13., Weight::Medium, WHITE);
                if outline(ui, "cancel-export", sub(a, a.width() - 84., 0., 84., 30.), tr("Cancel")) {
                    self.cancel_export(ui.ctx);
                }
                if !current.is_empty() {
                    let a = row(ui, 20.);
                    let l = clamp(ui, &current, 12., Weight::Regular, a.width(), 1);
                    ui.painter().text(vec2(a.left(), a.center().y - l.size.y * 0.5), &l, MUTED);
                }
                ui.ctx.request_repaint_after(Duration::from_millis(33));
            }
        }
        if !searching || settings_hit_any(&q, &["Equalizer", "Bass", "Treble", "Preset", "EQ"]) {
            if searching {
                settings_mark();
            }
            self.equalizer(ui);
        }
        let enabled = ui.enabled;
        if self.audio.context_uri == rustify_core::dj::URI {
            note(ui, tr("DJ controls the order of this set. Your playback settings return when you play something else."));
            ui.enabled = false;
        }
        let mut mode = match self.audio.repeat {
            RepeatMode::Off => 0,
            RepeatMode::Context => 1,
            RepeatMode::Track => 2,
        };
        if let Some(b) = self.setting(ui, tr("Repeat")) {
            let repeat_labels = [tr("Off"), tr("All"), tr("One")];
            if ui
                .in_rect("rep", b, |ui| {
                    ui.add(Segmented::new(&mut mode, &repeat_labels).width(b.width()))
                })
                .changed()
            {
                self.set_repeat_active(
                    [RepeatMode::Off, RepeatMode::Context, RepeatMode::Track][mode],
                )
            }
        }
        if self.setting_switch(ui, tr("Shuffle"), self.audio.shuffle) {
            self.toggle_shuffle_active()
        }
        if self.setting_switch(ui, tr("Auto-advance"), self.audio.auto_advance) {
            self.player.set_auto_advance(!self.audio.auto_advance)
        }
        ui.enabled = enabled;
        // A phone has no media keys, and its notification stays on (`Desk::windows`).
        let keys = !cfg!(target_os = "android");
        if keys && self.setting_switch(ui, tr("Media keys"), !self.extra.no_keys) {
            self.extra.no_keys ^= true;
            self.save()
        }
        if keys && !self.extra.no_keys {
            note(
                ui,
                if self.media.is_some() && !self.v.media_error {
                    tr("Media session ready")
                } else {
                    tr("Media session unavailable. Toggle to retry.")
                },
            )
        }
        if cfg!(windows) {
            if self.setting_switch(ui, tr("Shortcuts in other windows"), self.extra.hotkeys) {
                self.extra.hotkeys ^= true;
                self.save()
            }
            if self.extra.hotkeys {
                let taken = self.hotkeys.as_ref().map(|h| h.taken.join(", ")).filter(|keys| !keys.is_empty());
                match taken {
                    Some(keys) => note(ui, &tf("Used by another program: {keys}", &[("keys", &keys)])),
                    None => note(ui, tr("Ctrl+Alt+Shift with Space plays or pauses, with ← and → changes the track, with ↑ and ↓ the volume")),
                }
            }
            if self.setting_switch(ui, tr("New releases from artists you follow"), !self.extra.no_release_alerts) {
                self.extra.no_release_alerts ^= true;
                self.save()
            }
            if !self.extra.no_release_alerts {
                note(ui, tr("A Windows notification when an artist you follow puts out a song or an album. Fourify looks twice a day, also from the tray."))
            }
        }
        if !searching { group(ui, tr("Appearance")); }
        if settings_hit_any(&q, &["Appearance", "Themes", "skin", "Spotify", "Liquid Glass", "interface", "Color themes"]) {
            if searching {
                settings_mark();
            }
            let size = control_width(ui);
            let b = setting_row(ui, tr("Version of the interface and themes"), size);
            if pill(ui, "themes", b, tr("Themes"), Some(Icon::Palette), false) {
                self.visit(Route::Themes)
            }
        }
        if !css::spotify() {
            self.glass_settings(ui)
        }
        // These two are on the page with the themes.
        if searching {
            self.theme_backdrop(ui);
            self.color_settings(ui, &q);
            self.own_style(ui, &q)
        }
        if !searching || settings_hit_any(&q, &["Zoom level", "zoom", "scale"]) {
            if searching {
                settings_mark();
            }
            self.zoom_level(ui);
        }
        if !css::spotify() && self.setting_switch(ui, tr("Blurred artwork"), !self.extra.plain) {
            self.extra.plain ^= true;
            self.save()
        }
        if let Some(b) = self.setting(ui, tr("Artwork quality")) {
            let mut quality = self.extra.artwork as usize;
            let labels = ArtworkQuality::ALL.map(|q| tr(q.label()));
            if ui.in_rect("artwork-quality", b, |ui| ui.add(Segmented::new(&mut quality, &labels).width(b.width()))).changed() {
                self.set_artwork(ui.ctx, ArtworkQuality::ALL[quality])
            }
        }
        note(
            ui,
            match self.extra.artwork {
                ArtworkQuality::Low => tr("Loads the smallest covers. Saves traffic and memory, but looks soft."),
                ArtworkQuality::Default => tr("Loads covers as large as they are shown."),
                ArtworkQuality::Highest => tr("Loads the original of large covers, up to 700 KB each."),
            },
        );
        if let Some(b) = self.setting(ui, tr("Frame rate limit")) {
            let mut limit = match self.extra.fps_limit {
                FpsLimit::Fps60 => 0,
                FpsLimit::Fps90 => 1,
                FpsLimit::Adaptive => 2,
            };
            let fps_labels = [tr("60 fps"), tr("90 fps"), tr("Adaptive")];
            if ui
                .in_rect("fps-limit", b, |ui| {
                    ui.add(Segmented::new(&mut limit, &fps_labels).width(b.width()))
                })
                .changed()
            {
                self.extra.fps_limit = match limit {
                    0 => FpsLimit::Fps60,
                    1 => FpsLimit::Fps90,
                    _ => FpsLimit::Adaptive,
                };
                self.save();
            }
        }
        note(ui, tr("Adaptive follows the display refresh rate."));
        if self.setting_switch(ui, tr("Energy saver, 30 fps"), self.extra.eco) {
            self.extra.eco ^= true;
            self.save()
        }
        if self.setting_switch(ui, tr("Reduce motion"), self.extra.reduce) {
            self.extra.reduce ^= true;
            self.save()
        }
        if self.setting_switch(ui, tr("Library as covers only"), self.extra.compact) {
            let next = !self.extra.compact;
            self.fold_library(next)
        }
        self.menu_settings(ui, &q);
        #[cfg(windows)]
        {
            if !searching { group(ui, tr("Startup and window behavior")); }
            self.startup_setting(ui);
            if self.setting_switch(ui, tr("Open Spotify links in Fourify"), !self.extra.no_spotify_links) {
                self.extra.no_spotify_links ^= true;
                self.save();
                crate::setup::sync_spotify_links(!self.extra.no_spotify_links)
            }
            note(
                ui,
                if self.extra.no_spotify_links {
                    tr("Spotify links from a browser or Discord open the Spotify app.")
                } else {
                    tr("Spotify links from a browser or Discord open their page here, not in the Spotify app.")
                },
            );
        }
        // A phone has no close button and no tray.
        if !cfg!(target_os = "android") {
            #[cfg(not(windows))]
            if !searching { group(ui, tr("Window")); }
            let minimize = self.extra.close_behavior == CloseBehavior::MinimizeToTray;
            if self.setting_switch(ui, tr("Close button should minimize the Fourify window"), minimize) {
                self.extra.close_behavior = if minimize { CloseBehavior::Quit } else { CloseBehavior::MinimizeToTray };
                self.save();
            }
            note(
                ui,
                match (tray::enabled(), minimize) {
                    (false, _) => tr("This desktop has no tray, so closing the window quits Fourify."),
                    (true, true) => tr("Fourify keeps playing and waits in the tray."),
                    (true, false) => tr("Closing the window quits Fourify."),
                },
            );
        }
        if !searching { group(ui, tr("Lyrics")); }
        if let Some(b) = self.setting(ui, tr("Text size")) {
            let lyric_sizes = [tr("Small"), tr("Normal"), tr("Large")];
            if ui
                .in_rect("text-size", b, |ui| {
                    ui.add(
                        Segmented::new(&mut self.extra.lyric_size, &lyric_sizes)
                            .width(b.width()),
                    )
                })
                .changed()
            {
                self.save()
            }
        }
        if let Some(b) = self.setting(ui, tr("Highlight")) {
            let mut mode = self.extra.lyric_mode as usize;
            let modes = LyricMode::ALL.map(|(_, label)| tr(label));
            if ui.in_rect("lyric-mode", b, |ui| ui.add(Segmented::new(&mut mode, &modes).width(b.width()))).changed() {
                self.extra.lyric_mode = LyricMode::ALL[mode].0;
                self.save()
            }
        }
        if let Some(b) = self.setting(ui, tr("Timing adjustment")) {
            if icon(
                ui,
                "earlier",
                sub(b, 0., 0., 34., 34.),
                Icon::Minus,
                tr("Delay by 100 ms"),
                false,
            ) {
                self.extra.offset = (self.extra.offset - 100).max(-5000);
                self.save()
            }
            if icon(
                ui,
                "later",
                sub(b, b.width() - 34., 0., 34., 34.),
                Icon::Plus,
                tr("Advance by 100 ms"),
                false,
            ) {
                self.extra.offset = (self.extra.offset + 100).min(5000);
                self.save()
            }
            if pill(
                ui,
                "offset-reset",
                b.shrink2(vec2(42., 0.)),
                &format!("{:+} ms", self.extra.offset),
                None,
                false,
            ) {
                self.extra.offset = 0;
                self.save()
            }
        }
        if !searching { group(ui, tr("Discord Rich Presence")); }
        if self.setting_switch(ui, tr("Share listening activity"), self.extra.discord) {
            self.extra.discord ^= true;
            self.discord_changed();
        }
        // On a phone Discord shows the Spotify card only, see `DESKTOP_DISCORD`.
        if self.extra.discord && DESKTOP_DISCORD {
            if let Some(b) = self.setting(ui, tr("Show in Discord as")) {
                let mut source = self.extra.discord_source as usize;
                if ui.in_rect("discord-source", b, |ui| ui.add(Segmented::new(&mut source, &["Fourify", "Spotify"]).width(b.width()))).changed() {
                    self.extra.discord_source = [DiscordSource::Own, DiscordSource::Spotify][source];
                    self.discord_changed();
                }
            }
        }
        let own_status;
        note(
            ui,
            if self.extra.own_presence() {
                let accounts;
                let status = match &self.presence {
                    Some(_) if self.v.last_presence.is_none() => tr("Ready to share when you play music."),
                    Some(p) if p.accounts() >= 2 => {
                        accounts = tf(
                            "Discord shows your listening activity on {count} accounts.",
                            &[("count", &p.accounts().to_string())],
                        );
                        &accounts
                    }
                    Some(p) if p.connected() => tr("Discord accepted your listening activity."),
                    _ => tr("Waiting for the Discord desktop app."),
                };
                let button = tr("Others see a Play on Spotify button on your card; Discord hides it from your own profile.");
                own_status = format!("{status} {button}");
                &own_status
            } else if !self.extra.discord {
                tr("Sharing is off.")
            } else {
                tr("Discord shows your usual Spotify activity. Link Spotify in Discord under Connections and turn on showing it as your status there.")
            },
        );
        if self.extra.fill_presence() {
            note(ui, tr("Spotify can’t show songs of YouTube Music or files of this computer, so Fourify shows them on its own card."));
        }
        lastfm_settings(ui, &q);
        sync_settings(ui, &q);
        if !searching { group(ui, tr("Storage")); }
        if let Some(a) = self.setting(ui, tr("Cache limit after restart")) {
            let limits = [128, 256, 512, 1024, 2048];
            let mut i = limits
                .iter()
                .position(|v| *v == self.prefs.audio_cache_limit_mb)
                .unwrap_or(2);
            if ui
                .in_rect("limit", a, |ui| {
                    ui.add(Segmented::new(&mut i, &["128", "256", "512", "1G", "2G"]).width(a.width()))
                })
                .changed()
            {
                self.prefs.audio_cache_limit_mb = limits[i];
                self.save()
            }
        }
        if !searching || settings_hit_any(&q, &["Clear cache", "cache", "storage"]) {
            if searching {
                settings_mark();
            }
            ui.horizontal(|ui| {
                let size = (self.v.cache_bytes.unwrap_or(0) / 1048576).to_string();
                if action(
                    ui,
                    &tf("Clear cache, {size} MB", &[("size", &size)]),
                    Icon::Trash,
                    false,
                ) {
                    self.popup(ui.ctx, Menu::Clear)
                }
            });
        }
        if !searching { group(ui, tr("Proxy")); }
        if !searching || settings_hit_any(&q, &["Proxy type", "proxy", "Apply and reconnect"]) {
            if searching {
                settings_mark();
            }
            let size = control_width(ui);
            let a = setting_row(ui, tr("Proxy type"), size);
            self.v.proxy.mode(ui, a);
            self.v.proxy.fields(ui);
            self.v.editing |= self.v.proxy.typing;
            if self.v.proxy.ready() && action(ui, tr("Apply and reconnect"), Icon::Check, true) {
                self.v.reconnect = self.v.proxy.apply(ui.ctx)
            }
        }
        // A phone has no keyboard for shortcuts.
        let mut actions: Vec<_> = shortcuts::Action::all().filter(|_| !cfg!(target_os = "android")).collect();
        if !searching && !actions.is_empty() { group(ui, tr("Keyboard")); }
        if searching {
            actions.retain(|a| settings_hit_any(&q, &[a.label(), &self.extra.shortcuts.label(*a), "Keyboard", "Keyboard shortcuts"]));
        }
        if !actions.is_empty() {
            if searching {
                settings_mark();
            }
            self.shortcut_lines(ui, &actions)
        }
        if !searching { group(ui, tr("About Fourify")); }
        if !searching || settings_hit_any(&q, &["About Fourify", "debug", "update", "license", "version", "bug"]) {
            if searching {
                settings_mark();
            }
            // Only the versions: of this build, of yt-dlp, and of an update.
            let id = env!("RUSTIFY_BUILD");
            let version = if id.is_empty() { format!("Fourify {}", updater::CURRENT_VERSION) } else { format!("Fourify {} · {id}", updater::CURRENT_VERSION) };
            let u = row(ui, 42.);
            text(ui, sub(u, 0., 0., u.width() - 200., 42.), &version, 14., Weight::Medium, MUTED);
            if pill(ui, "copy-debug-info", sub(u, u.width() - 176., 2., 176., 38.), tr("Copy debug info"), Some(Icon::Copy), false) {
                self.v.copy_debug_info = true
            }
            if youtube::PLAYS {
                if let youtube::ytdlp::Status::Ready(v) = youtube::ytdlp::status() {
                    let u = row(ui, 30.);
                    text(ui, u, &format!("yt-dlp {v}"), 14., Weight::Medium, MUTED);
                }
            }
            let u = row(ui, 42.);
            let checking = self.updater.checking();
            let spinning = checking && !self.extra.reduce;
            if spinning {
                sized_spinner(ui, u.min + vec2(10., 21.), 0.9, 8.);
            }
            let x = if spinning { 26. } else { 0. };
            text(
                ui,
                sub(u, x, 0., u.width() - 180. - x, 42.),
                &self.updater.summary(),
                14.,
                Weight::Medium,
                MUTED,
            );
            if pill(
                ui,
                "check-update",
                sub(u, u.width() - 176., 2., 176., 38.),
                tr("Check for updates"),
                Some(Icon::Download),
                false,
            ) && !checking
            {
                self.updater.check_now();
            }
        }
        if searching && SETTINGS_FOUND.get() == 0 {
            let a = row(ui, 132.);
            ui.painter().icon(vec2(a.center().x, a.top() + 30.), 26., Icon::Search, muted_color());
            center(ui, sub(a, 0., 58., a.width(), 26.), tr("No settings found"), 17., Weight::Semibold, WHITE);
            center(ui, sub(a, 0., 86., a.width(), 22.), tr("Try another word or phrase"), 13., Weight::Regular, MUTED);
        }
    }
    /// The interface size: a line of stops, and above three of them how much fits a page then.
    fn zoom_level(&mut self, ui: &mut Ui) {
        let now = self.extra.zoom.clamp(-ZOOM_STEPS, ZOOM_STEPS);
        let w = ui.available_width();
        let [larger, smaller, usual] = [shortcuts::Action::Larger, shortcuts::Action::Smaller, shortcuts::Action::UsualSize].map(|a| self.extra.shortcuts.caps(a).join(" "));
        let keys = [("larger", larger.as_str()), ("smaller", &smaller), ("usual", &usual)];
        // A phone has no keys for it.
        let hint = if !cfg!(target_os = "android") && keys.iter().all(|k| !k.1.is_empty()) { tf("{larger} and {smaller} change it anywhere, {usual} goes back to 100%.", &keys) } else { String::new() };
        let hint = ui.layout_text(&hint, &TextStyle::new(13.).wrap(w - 122.));
        let a = row(ui, hint.size.y + 224.);
        ui.painter().fill(a, 13., Color::white(0.044));
        text(ui, sub(a, 15., 12., w - 122., 22.), tr("Zoom level"), 15., Weight::Medium, WHITE);
        ui.painter().text(vec2(a.left() + 15., a.top() + 36.), &hint, MUTED);
        let mut to = None;
        if ui.add_enabled(now != 0, |ui| pill(ui, "zoom-reset", sub(a, w - 92., 12., 78., 34.), tr("Reset"), None, false)) {
            to = Some(0)
        }
        ui.ctx.access_label(ui.make_id("zoom-reset"), tr("Reset zoom level"));
        // Next to a side panel in the smallest window the pictures shrink, so the outer ones stay inside.
        let k = if w < 380. { 0.75 } else { 1. };
        let step = ((w - 30.) / 7.).min((w - 30. - 84. * k) / 6.);
        let x = |n: i8| a.center().x + n as f32 * step;
        let color = |h: f32, t: f32| muted_color().lerp(WHITE, h).lerp(accent_color(), t);
        let top = a.top() + hint.size.y + 56.;
        for (n, raw_name, (cols, lines, tall), covers) in [(-3, "Dense", (3, 3, 4.), 6), (0, "Default", (2, 2, 7.), 4), (3, "Spacious", (2, 2, 13.), 3)] {
            let name = tr(raw_name);
            let b = rect(x(n) - 42. * k, top + 66. * (1. - k), 84. * k, 66. * k).snap(ui.ctx.pixels_per_point);
            let zoom_name = tf("{name} zoom", &[("name", name)]);
            let (r, h, t) = choice(ui, raw_name, sub(b, 0., 0., b.width(), b.height() + 26.), &zoom_name, n == now);
            let c = color(h, t);
            let mut p = ui.painter();
            p.fill(b, 9., Color::black(0.2));
            p.stroke(b, 9., 1., c.fade(0.45 + 0.55 * t));
            let c = c.fade(0.5 + 0.5 * t);
            let mut tile = |x: f32, y: f32, w: f32, h: f32| p.fill(sub(b, x * k, y * k, w * k, h * k), 2. * k, c);
            let wide = 72. / cols as f32;
            for i in 0..cols * lines {
                tile(7. + (i % cols) as f32 * wide, 7. + (i / cols) as f32 * (tall + 2.), wide - 2., tall)
            }
            let (z, y) = (72. / covers as f32, 7. + lines as f32 * (tall + 2.));
            for i in 0..covers * ((61. - y) / z).round() as i32 {
                tile(7. + (i % covers) as f32 * z, y + (i / covers) as f32 * z, z - 2., z - 2.)
            }
            center(ui, rect(x(n) - 42., b.bottom() + 4., 84., 22.), name, 13., Weight::Medium, WHITE.lerp(accent_color(), t));
            if r.clicked() {
                to = Some(n)
            }
        }
        for n in -ZOOM_STEPS..=ZOOM_STEPS {
            let name = format!("{:.0}%", zoom(n) * 100.);
            let b = rect(x(n) - step * 0.5, top + 104., step, 50.);
            let (r, h, t) = choice(ui, ("zoom", n), b, &name, n == now);
            // Only its place goes to whole pixels: rounding the size too would make it oval.
            let dot = Rect::from_min_size(rect(x(n) - 8., b.top() + 7., 16., 16.).snap(ui.ctx.pixels_per_point).min, vec2(16., 16.));
            let mut p = ui.painter();
            if n < ZOOM_STEPS {
                p.fill(rect(dot.right() + 4., dot.center().y - 1., step - 24., 2.), 1., Color::white(0.14))
            }
            p.stroke(dot, Corner::Capsule, 1.5, color(h, t));
            p.fill(dot.shrink(8. - 4. * t), Corner::Capsule, accent_color().fade(t));
            ui.focus_ring(r.id, dot, Corner::Capsule);
            center(ui, sub(b, 0., 28., step, 20.), &name, 12.5, Weight::Medium, color(h, t));
            // One Tab stop for all of them: the chosen one.
            if n == now {
                ui.focusable(r.id)
            } else if r.focused {
                ui.ctx.set_focus(Some(ui.make_id(("zoom", now))))
            }
            if r.clicked() {
                to = Some(n)
            } else if r.focused {
                let by = ui.ctx.input.take_key(Key::Right) as i8 - ui.ctx.input.take_key(Key::Left) as i8;
                to = to.or((by != 0).then_some((n + by).clamp(-ZOOM_STEPS, ZOOM_STEPS)))
            }
        }
        if let Some(n) = to.filter(|n| *n != now) {
            self.rescale(ui.ctx, if n == 0 { 0 } else { n - now })
        }
    }
    #[cfg(windows)]
    fn startup_setting(&mut self, ui: &mut Ui) {
        use crate::autostart::Mode;
        let modes = [Mode::Off, Mode::Normal, Mode::Minimized];
        let labels = [tr("No"), tr("Yes"), tr("Minimized")];
        let Some(b) = self.setting_with(ui, tr("Launch Fourify on Windows startup"), 158.) else { return };
        // Refresh external changes without querying the registry every frame.
        let current = match self.startup {
            Some((at, mode)) if at.elapsed() < Duration::from_secs(1) => mode,
            _ => {
                let mode = Mode::current().unwrap_or_default();
                self.startup = Some((Instant::now(), mode));
                mode
            }
        };
        let mut selected = current as usize;
        let picked = ui.in_rect("windows-startup", b, |ui| {
            ComboBox::new(&mut selected, &labels)
                .width(b.width())
                .show(ui)
        });
        let next = modes.get(selected).copied().unwrap_or(current);
        if picked && next != current {
            if next.apply().is_err() {
                ui.ctx.toast(
                    Some(Icon::Warning),
                    tr("Couldn’t change Windows startup settings."),
                );
            }
            self.startup = None;
        }
    }
    /// Which places the menu on the left has. Each one opens from here, in the menu or not.
    fn menu_settings(&mut self, ui: &mut Ui, q: &str) {
        let searching = !q.is_empty();
        // The Spotify look keeps its search field and has Liked Songs in the library. A phone has
        // Search in its tabs, and the other places in the line on top.
        let phone = phone::on();
        let places: Vec<_> = self
            .places()
            .into_iter()
            .filter(|(_, label, _)| OPTIONAL_PLACES.contains(label) && !(css::spotify() && matches!(*label, "Search" | "Liked Songs")) && !(phone && *label == "Search"))
            .collect();
        if !searching {
            group(ui, tr("Menu"));
            let note = if phone {
                tr("Turned off, a place leaves the line at the top and opens from here.")
            } else {
                tr("Turned off, a place leaves the menu on the left and opens from here.")
            };
            ui.styled_text(note, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
        let open = button_width(ui, tr("Open"), 14., 32., 64.);
        for (_, label, route) in places {
            if searching {
                if !settings_hit_any(q, &[label, "Menu"]) {
                    continue;
                }
                settings_mark();
            }
            let b = setting_row(ui, tr(label), open + 12. + 52.);
            if pill(ui, ("open-place", label), sub(b, 0., 0., open, 34.), tr("Open"), None, false) {
                self.visit(route)
            }
            let mut shown = self.place_shown(label);
            let r = ui.in_rect(("menu-place", label), sub(b, b.width() - 52., 3., 52., 32.), |ui| ui.add(Toggle::new(&mut shown).scale(0.86).tint(accent_color())));
            ui.ctx.access_label(r.id, &tf("Show {name} in the menu", &[("name", tr(label))]));
            if r.changed() {
                set_shown(&mut self.extra.hidden_places, label, shown);
                self.save()
            }
        }
    }
    pub fn setting(&self, ui: &mut Ui, label: &str) -> Option<Rect> {
        let size = control_width(ui);
        self.setting_with(ui, label, size)
    }
    /// A line with a control of width `size` at its end. A label without enough room wraps. `None`
    /// when the search hides the line: its control must not be there for the keyboard either.
    fn setting_with(&self, ui: &mut Ui, label: &str, size: f32) -> Option<Rect> {
        let query = self.v.settings_query.trim();
        if !query.is_empty() {
            if !settings_hit(query, label) {
                return None;
            }
            settings_mark();
        }
        Some(setting_row(ui, label, size))
    }
    /// The glass. The window itself shows what a change does.
    fn glass_settings(&mut self, ui: &mut Ui) {
        let before = self.extra.glass;
        let mut done = false;
        if let Some(b) = self.setting(ui, tr("Glass")) {
            let w = (b.width() - 8.) / 3.;
            for (n, (label, preset)) in glass::GlassStyle::PRESETS.into_iter().enumerate() {
                // How round the corners are is a matter of its own.
                let preset = glass::GlassStyle { round: before.round, ..preset };
                if chip(ui, label, sub(b, n as f32 * (w + 4.), 1., w, 32.), tr(label), 12.5, before == preset) {
                    self.extra.glass = preset;
                    done = true
                }
            }
        }
        // Whoever looks for the glass finds all of it.
        let query = self.v.settings_query.trim().to_string();
        let all = !query.is_empty() && settings_hit(&query, tr("Glass"));
        for (label, field, usual) in glass::GlassStyle::SLIDERS {
            let row = if all { Some(setting_row(ui, tr(label), control_width(ui))) } else { self.setting(ui, tr(label)) };
            let Some(b) = row else { continue };
            let set = *field(&mut self.extra.glass);
            let mut value = set.map_or_else(|| usual(&ui.ctx.theme).round(), f32::from);
            let r = ui.in_rect(label, sub(b, 0., 1., b.width() - 74., 32.), |ui| {
                ui.add(Slider::new(&mut value, 0.0..=100.0).step(1.).scale(0.59).width(ui.available_width()).tint(accent_color()).track_color(Color::white(0.18)))
            });
            ui.ctx.access_label(r.id, tr(label));
            right(ui, sub(b, b.width() - 70., 0., 40., 34.), &format!("{value:.0}%"), 13., Weight::Medium, MUTED);
            if r.changed() {
                *field(&mut self.extra.glass) = Some(value as u8)
            }
            // A drag is written down when it ends.
            done |= r.released || r.changed() && !r.held;
            if set.is_some() && icon(ui, (label, "reset"), sub(b, b.width() - 28., 3., 28., 28.), Icon::Undo, tr("Reset"), false) {
                *field(&mut self.extra.glass) = None;
                done = true
            }
        }
        if before != self.extra.glass {
            ui.ctx.request_repaint()
        }
        if done {
            self.save()
        }
    }
    pub fn color_settings(&mut self, ui: &mut Ui, query: &str) {
        let searching = !query.trim().is_empty();
        let base = css::base_active();
        let spotify = css::spotify();
        let text = base.text.unwrap_or(GLASS_TEXT);
        let muted = base.muted.unwrap_or(GLASS_MUTED);
        let ink = base.ink.unwrap_or(GLASS_INK);
        let accent = base.accent.unwrap_or_else(css::cover);
        let icons = base.icon_color.unwrap_or(muted);
        let background = base.bg_top.unwrap_or(if spotify { Color::BLACK } else { GLASS_GROUND.0 });
        let panels = base.panel.or(base.surface_bg).unwrap_or(Color::hex(0x3a3a40));
        let buttons = base
            .button_bg
            .unwrap_or(if spotify { Color::hex(0x2a2a2a) } else { Color::hex(0x47474d) });
        let button_text = base.button_color.unwrap_or(text);
        let (active_buttons, _, active_button_text) = active_button(&base);
        let play_button = base.play_bg.unwrap_or(if spotify { Color::hex(0x1ed760) } else { text });
        let play_icon = base.play_color.unwrap_or(ink);
        let names = [
            "Accent", "Text", "Muted text", "Icons", "Background", "Panels and cards",
            "Buttons", "Button text", "Active buttons", "Active button text",
            "Play button", "Play icon",
        ];
        let all = !searching || settings_hit_any(query, &["Element colors", "colors", "color", "palette"]);
        let any = all || names.iter().any(|name| settings_hit(query, tr(name)));
        if searching && !any {
            return;
        }
        let mut changed = false;
        let mut draw_rows = |ui: &mut Ui, colors: &mut crate::css::ThemeColors, all: bool, changed: &mut bool| {
            macro_rules! row {
                ($key:expr, $field:ident, $fallback:expr) => {
                    if all || settings_hit(query, tr($key)) {
                        *changed |= color_row(ui, $key, tr($key), &mut colors.$field, $fallback);
                    }
                };
            }
            row!("Accent", accent, accent);
            row!("Text", text, text);
            row!("Muted text", muted, muted);
            row!("Icons", icons, icons);
            row!("Background", background, background);
            row!("Panels and cards", panels, panels);
            row!("Buttons", buttons, buttons);
            row!("Button text", button_text, button_text);
            row!("Active buttons", active_buttons, active_buttons);
            row!("Active button text", active_button_text, active_button_text);
            row!("Play button", play_button, play_button);
            row!("Play icon", play_icon, play_icon);
            if !colors.is_empty() && action(ui, tr("Reset colors"), Icon::Undo, false) {
                *colors = Default::default();
                *changed = true;
            }
        };
        if searching {
            settings_mark();
            group(ui, tr("Element colors"));
            draw_rows(ui, &mut self.extra.colors, all, &mut changed);
        } else {
            ui.space(10.);
            Collapsing::new(tr("Element colors")).show(ui, |ui| {
                para(
                    ui,
                    tr("Pick colors for interface elements. They apply to Spotify and Liquid Glass; reset a color to return to the current version's default."),
                );
                draw_rows(ui, &mut self.extra.colors, true, &mut changed);
            });
        }
        if changed {
            css::set_colors(self.extra.colors);
            self.save();
            ui.ctx.request_repaint();
        }
    }
    pub fn setting_switch(&self, ui: &mut Ui, label: &str, mut value: bool) -> bool {
        let Some(a) = self.setting_with(ui, label, 52.) else { return false };
        let r = ui.in_rect(label, sub(a, 0., 3., 52., 32.), |ui| ui.add(Toggle::new(&mut value).scale(0.86).tint(accent_color())));
        ui.ctx.access_label(r.id, label);
        r.changed()
    }
}
/// One line of the places. `label` is not translated yet.
fn place(ui: &mut Ui, a: Rect, i: Icon, label: &'static str, on: bool) -> bool {
    place_moved(ui, a, Some(i), label, on, (true, 0., 1.))
}
/// [`place`], with whether it can be pressed, how far its name has gone to the left, and how much of
/// that can still be seen. Without an icon it is a quiet heading.
fn place_moved(ui: &mut Ui, a: Rect, i: Option<Icon>, label: &'static str, on: bool, (live, gone, shown): (bool, f32, f32)) -> bool {
    let id = ui.make_id(label);
    let (clicked, h, down) = if live {
        let (r, h) = hit(ui, label, a, tr(label));
        (r.clicked(), h, press(ui, &r))
    } else {
        // The light of the pointer goes out, it does not vanish.
        let [h, down] = [("hover", Tuning::SNAP), ("down", Tuning::PRESS)].map(|(key, tuning)| ui.ctx.animate_bool(id.with(key), false, tuning));
        (false, h, down)
    };
    let t = ui.ctx.animate_bool(id.with("on"), on, Tuning::SNAP).clamp(0., 1.);
    ui.painter().fill(a.shrink(down * 2.), 10., Color::white(0.06 * h * (1. - t)));
    if shown > 0.001 {
        let (opacity, mask) = (ui.opacity, ui.mask);
        if gone > 0. {
            ui.opacity = opacity * shown;
            ui.mask = ui.painter().add_mask(a, 12., false, rust_glass::paint::Feather { left: 12., ..Default::default() })
        }
        let b = a.translate(vec2(-gone, 0.));
        let (x, rest) = match i {
            Some(i) => {
                ui.painter().icon(vec2(b.left() + 22., b.center().y), 19. - down * 2., i, place_color(i, h, t));
                (44., muted_color().lerp(text_color(), 0.3))
            }
            None => (12., faint_color()),
        };
        text(ui, sub(b, x, 0., b.width() - x - 8., b.height()), tr(label), 14.5, Weight::Semibold, rest.lerp(text_color(), h.max(t)));
        (ui.opacity, ui.mask) = (opacity, mask)
    }
    clicked
}
/// A magnifier that becomes a cross as `t` goes from 0 to 1: its handle grows into one stroke, and
/// its ring is pressed flat into the other. `on` tells which of the two it is for a press.
pub fn search_cross(ui: &mut Ui, a: Rect, t: f32, on: bool) -> bool {
    let label = tr(if on { "Cancel search" } else { "Search in Library" });
    let (r, h) = hit(ui, "search", a, label);
    let down = press(ui, &r);
    let theme = css::active();
    let ground = theme.icon_hover_bg.map_or(Color::white(h * 0.115), |c| c.fade((h * 0.6).min(1.)));
    let color = theme.icon_color.unwrap_or(muted_color()).lerp(text_color(), h);
    let mut p = ui.painter();
    p.fill(a.shrink(down * 2.), Corner::Capsule, ground);
    // Both are drawn on the grid of the icons, 24 wide.
    let scale = a.width() * 0.56 / 24.;
    let at = |x: f32, y: f32| a.center() + vec2(x - 12., y - 12.) * scale;
    let (m, width) = (smoothstep(0.08, 0.92, t), 1.9 * scale);
    let (from, to) = (lerp(15.3, 6., m), lerp(20., 18., m));
    p.line(at(from, from), at(to, to), width, color);
    let (mid, long, short) = (lerp(10.5, 12., m), lerp(6.5, 6. * std::f32::consts::SQRT_2, m), 6.5 * (1. - m));
    if m <= 0. {
        p.arc(at(mid, mid), long * scale, width, 0., std::f32::consts::TAU, color, color)
    } else if short < 0.05 {
        p.line(at(18., 6.), at(6., 18.), width, color)
    } else {
        let point = |n: usize| {
            let (sin, cos) = (n as f32 / 32. * std::f32::consts::TAU).sin_cos();
            let (x, y) = (cos * long * std::f32::consts::FRAC_1_SQRT_2, sin * short * std::f32::consts::FRAC_1_SQRT_2);
            at(mid + x + y, mid - x + y)
        };
        for n in 0..32 {
            p.line(point(n), point(n + 1), width, color)
        }
    }
    drop(p);
    // Not while it is on its way, the pointer is somewhere else by then.
    if r.hovered && !(0.01..0.99).contains(&t) {
        tooltip(ui.ctx, r.id, r.rect, label)
    }
    r.clicked()
}
fn place_color(i: Icon, hover: f32, on: f32) -> Color {
    match i {
        Icon::Heart if css::spotify() => PINK,
        _ if css::spotify() => muted_color().lerp(WHITE, hover).lerp(accent_color(), on),
        _ => muted_color().lerp(text_color(), hover.max(on).max(0.3)),
    }
}
/// Width of the control in most settings lines. Three choices next to each other need the lower
/// limit. The label wraps then.
fn control_width(ui: &Ui) -> f32 {
    (ui.available_width() * 0.47).clamp(190., 266.)
}
/// A settings line with a control of `size` points at its end.
fn setting_row(ui: &mut Ui, label: &str, size: f32) -> Rect {
    let w = ui.available_width();
    let l = ui.layout_text(label, &TextStyle::new(15.).weight(Weight::Medium).wrap(w - size - 35.));
    let a = row(ui, (l.size.y + 24.).max(48.).round());
    let mut p = ui.painter();
    let theme = css::active();
    let bg = theme.surface_bg.unwrap_or_else(|| Color::white(0.044));
    let fg = theme.text.unwrap_or(GLASS_TEXT);
    p.fill(a, 13., bg.fade(theme.surface_opacity.unwrap_or(1.0)));
    p.text(vec2(a.left() + 15., (a.center().y - l.size.y * 0.5).round()), &l, fg);
    drop(p);
    sub(a, w - size - 14., (a.height() * 0.5 - 17.).round(), size, 34.)
}

/// A settings row with a hex label, color swatch and per-color reset.
fn color_row(ui: &mut Ui, key: &'static str, label: &str, value: &mut Option<u32>, fallback: Color) -> bool {
    let control = setting_row(ui, label, 168.);
    let mut swatch = value.map(Color::hex).unwrap_or(fallback);
    let before = *value;
    let hex = value.map(|v| format!("#{v:06X}")).unwrap_or_else(|| tr("Default").to_string());
    let l = ui.layout_text(&hex, &TextStyle::new(12.).weight(Weight::Medium));
    ui.painter().text(
        vec2(control.left(), (control.center().y - l.size.y * 0.5).round()),
        &l,
        muted_color(),
    );
    let pick = rect(control.left() + 68., control.top() + 2., 46., 30.);
    let changed = ui
        .in_rect(("color-pick", key), pick, |ui| ui.add(ColorPicker::new(&mut swatch)))
        .changed();
    if changed {
        *value = Some(swatch.to_hex() & 0xffffff);
    }
    if value.is_some() {
        let reset = rect(control.right() - 28., control.top() + 3., 28., 28.);
        if icon(ui, ("color-reset", key), reset, Icon::Undo, tr("Reset"), false) {
            *value = None;
            return true;
        }
    }
    *value != before || changed
}

/// One of several choices. Returns how far it is pointed at, and how far it is chosen.
fn choice(ui: &mut Ui, key: impl std::hash::Hash, a: Rect, label: &str, on: bool) -> (Response, f32, f32) {
    let id = ui.make_id(key);
    let r = ui.interact(id, a, Sense::Click);
    if let Some(n) = ui.access(id, rust_glass::accessibility::Role::RadioButton, a) {
        n.label(label).toggled(on);
    }
    if r.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    let h = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
    let t = ui.ctx.animate_bool(id.with("on"), on, Tuning::SNAP);
    (r, h, t.clamp(0., 1.))
}

fn group(ui: &mut Ui, s: &str) {
    ui.space(14.);
    section_title(ui, s)
}

/// Last.fm, which keeps a list of the songs one hears.
fn lastfm_settings(ui: &mut Ui, q: &str) {
    use crate::lastfm::{self, Link};
    // A build without the key has nothing to show here.
    if !rustify_core::lastfm::available() {
        return;
    }
    let searching = !q.is_empty();
    if searching {
        if !settings_hit_any(q, &["Last.fm", "scrobble", "Scrobble to Last.fm"]) {
            return;
        }
        settings_mark()
    } else {
        group(ui, "Last.fm")
    }
    let note = |ui: &mut Ui, s: &str| {
        if !searching {
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    };
    let s = lastfm::status();
    match &s.link {
        Link::Off | Link::Failed => {
            // Not the Connect of Spotify, with its own word.
            let connect = tr("Connect|account");
            let w = button_width(ui, connect, 14., 32., 64.);
            let b = setting_row(ui, tr("Scrobble to Last.fm"), w);
            if pill(ui, "lastfm-connect", sub(b, 0., 0., w, 34.), connect, None, false) {
                lastfm::connect()
            }
            note(
                ui,
                if s.link == Link::Failed {
                    tr("Couldn’t reach Last.fm. Try again in a moment.")
                } else if s.revoked {
                    tr("Last.fm no longer accepts Fourify. Connect again to go on.")
                } else {
                    tr("Songs you hear in Fourify are added to your Last.fm profile.")
                },
            )
        }
        Link::Asking | Link::Waiting(_) => {
            let waiting = matches!(s.link, Link::Waiting(_));
            let open = if waiting { button_width(ui, tr("Open page"), 14., 32., 64.) } else { 0. };
            let cancel = button_width(ui, tr("Cancel"), 14., 32., 64.);
            let gap = if waiting { 8. } else { 0. };
            let b = setting_row(ui, tr("Scrobble to Last.fm"), open + gap + cancel);
            if waiting && pill(ui, "lastfm-open", sub(b, 0., 0., open, 34.), tr("Open page"), None, false) {
                lastfm::open_again()
            }
            if pill(ui, "lastfm-cancel", sub(b, open + gap, 0., cancel, 34.), tr("Cancel"), None, false) {
                lastfm::cancel()
            }
            note(
                ui,
                if waiting {
                    tr("Allow Fourify on the Last.fm page that opened in your browser. This page updates on its own.")
                } else {
                    tr("Asking Last.fm…")
                },
            )
        }
        Link::On(name) => {
            let w = button_width(ui, tr("Disconnect"), 14., 32., 64.);
            let b = setting_row(ui, &tf("Connected to Last.fm as {name}", &[("name", name)]), w);
            if pill(ui, "lastfm-disconnect", sub(b, 0., 0., w, 34.), tr("Disconnect"), None, false) {
                lastfm::disconnect()
            }
            let rule = tr("A song is added once you hear half of it, or 4 minutes of a longer one. Podcasts aren’t added.");
            let text = match s.waiting {
                0 => rule.to_owned(),
                n => format!("{rule} {}", tf("Songs waiting to be sent: {count}", &[("count", &n.to_string())])),
            };
            note(ui, &text)
        }
    }
}

/// When the stats sync last went through: the time, and the day too when it was not today.
fn synced_at(ms: u64) -> String {
    let local = ms as i64 + i64::from(stats::utc_offset()) * 60_000;
    let (day, min) = (local.div_euclid(stats::DAY), local.rem_euclid(stats::DAY) / 60_000);
    let time = format!("{:02}:{:02}", min / 60, min % 60);
    if day == stats::today() {
        return time;
    }
    let (y, m, d) = model::civil_from_days(day);
    format!("{d:02}.{m:02}.{y} {time}")
}

/// The stats sync between the devices of the account (see [`crate::sync`]).
fn sync_settings(ui: &mut Ui, q: &str) {
    use crate::sync::{self, Phase};
    let searching = !q.is_empty();
    if searching {
        if !settings_hit_any(q, &["Stats sync", "sync", "devices"]) {
            return;
        }
        settings_mark()
    } else {
        group(ui, tr("Stats sync"))
    }
    let note = |ui: &mut Ui, s: &str| {
        if !searching {
            ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
        }
    };
    let s = sync::status();
    // Every device takes part: there is no turning it off. One taken out on another device
    // joins again from here.
    if s.phase == Phase::Removed {
        let again = tr("Join again");
        let w = button_width(ui, again, 14., 32., 64.);
        let b = setting_row(ui, tr("This device was removed from sync on another device."), w);
        if pill(ui, "sync-join", sub(b, 0., 0., w, 34.), again, None, false) {
            sync::join_again()
        }
        return;
    }
    let synced;
    note(
        ui,
        match s.phase {
            Phase::Unready => tr("The sync server isn’t set up yet. Fourify will try again later."),
            Phase::Unreachable => tr("Couldn’t reach the sync server. Fourify will try again later."),
            Phase::Spotify => tr("Spotify didn’t confirm this account to the sync server. Fourify will try again later."),
            Phase::Full => tr("Your account already has 8 devices in sync. Remove one from another device."),
            _ if s.synced > 0 => {
                synced = tf("Last synced at {time}.", &[("time", &synced_at(s.synced))]);
                &synced
            }
            _ => tr("Syncing…"),
        },
    );
    for d in &s.devices {
        let name = tr(sync::kind_name(&d.kind));
        if d.here {
            setting_row(ui, &format!("{name} · {}", tr("This device")), 0.);
            continue;
        }
        let remove = tr("Remove");
        let w = button_width(ui, remove, 14., 32., 64.);
        let b = setting_row(ui, name, w);
        if pill(ui, ("sync-remove", &d.id), sub(b, 0., 0., w, 34.), remove, None, false) {
            sync::remove(&d.id)
        }
        if !d.shares {
            note(ui, tr("Its plays come here once Fourify opens on it."))
        }
    }
    note(ui, tr("Your plays are encrypted before they leave this device, so only your devices can read them. A new device gets the plays of another once Fourify opens there."))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places_leave_the_menu_and_come_back_once() {
        let mut hidden = Vec::new();
        set_shown(&mut hidden, "Stats", false);
        set_shown(&mut hidden, "Stats", false);
        set_shown(&mut hidden, "Song quiz", false);
        assert_eq!(hidden, ["Stats", "Song quiz"]);
        set_shown(&mut hidden, "Stats", true);
        assert_eq!(hidden, ["Song quiz"]);
        assert!(!OPTIONAL_PLACES.iter().any(|p| ["Home", "Library", "Settings"].contains(p)), "these always stay");
    }
    #[test]
    fn the_account_card_leads_to_the_own_profile_and_counts_its_people() {
        let user = |name: &str| actions::UserProfile { username: name.into(), ..Default::default() };
        assert_eq!(own_profile(&user("toji")), Some(Route::User("spotify:user:toji".into())));
        assert_eq!(own_profile(&user("")), None, "the profile is not known yet");
        assert_eq!(follow_counts(6, 5), "6 followers • 5 following");
        assert_eq!(follow_counts(1, 1), "1 follower • 1 following");
    }
    #[test]
    fn library_lines_say_each_thing_once_and_hide_generated_names() {
        let line = |kind, subtitle: &str| item_line(&LibraryItem { kind, subtitle: subtitle.into(), ..Default::default() });
        assert_eq!(line(LibraryKind::Artist, "Artist"), "Artist");
        assert_eq!(line(LibraryKind::Playlist, "31abcdefghijklmnopqrstuvw0xy"), "Playlist");
        assert_eq!(line(LibraryKind::Playlist, "Loop Collective"), "Playlist, Loop Collective");
        assert_eq!(line(LibraryKind::Album, "Vera Lund"), "Album, Vera Lund");
        let counted = |kind| item_line(&LibraryItem { kind, count: Some(4), ..Default::default() });
        assert_eq!(counted(LibraryKind::LikedSongs), "4 songs");
        assert_eq!(counted(LibraryKind::Folder), "Folder");
    }
    #[test]
    fn filters_by_kind_and_text_and_keeps_pins_on_top() {
        let item = |name: &str, kind, pinned| LibraryItem { name: name.into(), uri: name.into(), kind, pinned, ..Default::default() };
        let all = [item("Ochre", LibraryKind::Album, false), item("Road", LibraryKind::Playlist, false), item("Дорога", LibraryKind::Playlist, true)];
        let names = |kind, q| filter(all.iter(), kind, q, LibrarySort::Recents).into_iter().map(|i| i.name).collect::<Vec<_>>();
        assert_eq!(names(None, ""), ["Дорога", "Ochre", "Road"], "without dates the order stays as it came");
        assert_eq!(names(Some(0), ""), ["Дорога", "Road"]);
        assert_eq!(names(None, " дОРо "), ["Дорога"]);
        assert!(names(Some(2), "").is_empty());
        let vera = LibraryItem { subtitle: "Artist".into(), ..item("Vera", LibraryKind::Artist, false) };
        assert!(filter([vera].iter(), None, "artist", LibrarySort::Name).is_empty(), "every artist is an Artist");
        let twice = [item("Road", LibraryKind::Playlist, false), item("Road", LibraryKind::Playlist, false)];
        assert_eq!(filter(twice.iter(), None, "road", LibrarySort::Name).len(), 1, "a list and its folder both have it");
    }
    #[test]
    fn sorts_the_library_four_ways() {
        let item = |name: &str, kind, by: &str, added: &str, played: &str| LibraryItem { name: name.into(), kind, subtitle: by.into(), added_at: added.into(), played_at: played.into(), ..Default::default() };
        let all = [
            item("Mix", LibraryKind::Playlist, "You", "2026-01-05T00:00:00Z", ""),
            item("Trips", LibraryKind::Folder, "", "", ""),
            item("ember", LibraryKind::Album, "Vera Lund", "2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z"),
            item("Night Ferry", LibraryKind::Artist, "Artist", "2026-01-09T00:00:00Z", ""),
            item("Liked Songs", LibraryKind::LikedSongs, "", "", ""),
            item("Coast", LibraryKind::Playlist, "31abcdefghijklmnopqrstuvw0xy", "2026-01-03T00:00:00Z", "2025-12-01T00:00:00Z"),
        ];
        let names = |sort| filter(all.iter(), None, "", sort).into_iter().map(|i| i.name).collect::<Vec<_>>();
        assert_eq!(names(LibrarySort::Recents), ["Liked Songs", "ember", "Night Ferry", "Mix", "Coast", "Trips"]);
        assert_eq!(names(LibrarySort::Added), ["Liked Songs", "Night Ferry", "Mix", "Coast", "ember", "Trips"]);
        assert_eq!(names(LibrarySort::Name), ["Coast", "ember", "Liked Songs", "Mix", "Night Ferry", "Trips"]);
        assert_eq!(names(LibrarySort::Creator), ["Liked Songs", "Mix", "Night Ferry", "ember", "Coast", "Trips"], "a generated name is no creator");
    }
}
