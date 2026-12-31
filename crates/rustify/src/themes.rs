//! Themes: style sheets in a folder of the listener's, which its page looks after, and those that people
//! share in the `themes` folder of the repository. A theme changes the shape and the colors of the
//! interface, of one version of it or of whichever is shown. See the `AGENTS.md` there.
use super::*;
use settings::{setting_row, switch_row};
use crate::{css::CustomTheme, pages::TEXT};
use rust_glass::context::HostCommand;
use std::{io::Read, path::Path, rc::Rc, time::SystemTime};

/// The branch that the Themes workflow fills: all shared themes in one file, and their pictures.
const BRANCH: &str = "https://raw.githubusercontent.com/onlyfourhundredthree/4.fy/theme-gallery/";
const GALLERY: &str = "themes.json";
const AVATARS: &str = "https://avatars.githubusercontent.com/";
/// Where GitHub lets anybody propose a new file.
const SHARE: &str = "https://github.com/onlyfourhundredthree/4.fy/new/main/themes";
/// What people hand to an assistant that makes a theme with them, for everyone.
const GUIDE: &str = include_str!("../../../themes/AGENTS.md");
/// The same for a small change of their own.
const STYLE_GUIDE: &str = include_str!("../../../themes/CUSTOM_CSS.md");
const MOST_BYTES: u64 = 64 << 10;
const MOST_THEMES: usize = 500;
/// Seconds until the gallery is loaded again, and until that is tried again after it failed.
const FRESH: f64 = 900.;
const RETRY: f64 = 30.;
/// The least width of a version of the interface, and that of a theme.
const CARD: f32 = 300.;
const SMALL: f32 = 226.;
/// The listener's own style is in the folder of the themes and lies over all of them.
const OWN_STYLE: &str = "custom";
/// A phone has no editor for a style sheet, and does not show the folder either.
const HAS_FILES: bool = !cfg!(target_os = "android");
/// Height of a picture for its width.
pub const SHAPE: f32 = 0.625;

/// The versions of the interface are themes too. They come with the app, and their files say in numbers
/// what [`Look::usual`] is.
const OFFICIAL: [(&str, Skin, &str); 3] = [
    ("liquid-glass", Skin::Glass, include_str!("../../../themes/liquid-glass.css")),
    ("floating-island", Skin::Island, include_str!("../../../themes/floating-island.css")),
    ("spotify", Skin::Spotify, include_str!("../../../themes/spotify.css")),
];
pub fn official(skin: Skin) -> &'static str {
    OFFICIAL.iter().find(|o| o.1 == skin).map_or("", |o| o.0)
}
fn is_official(id: &str) -> bool {
    OFFICIAL.iter().any(|o| o.0 == id)
}
/// The color themes that came with Fourify once, and the [`fingerprint`] of their files.
const PALETTES: [(&str, u64); 11] = [
    ("catppuccin-mocha", 0x2aa48513df5c2407),
    ("deep-sea", 0x6496a7e4dad97f68),
    ("dracula", 0xa82a0c5460d3936f),
    ("ember", 0x58821638f3e053f9),
    ("everforest", 0x2e8de255d3f1202a),
    ("gruvbox", 0x049dc05a7ff42389),
    ("nord", 0x7d0bc43048d01a14),
    ("rose-pine", 0x1b2c97c47372375d),
    ("sakura", 0x7a9283d1e7df3697),
    ("tokyo-night", 0x11166b6f8f2827bc),
    ("true-black", 0x7986f42505125521),
];
/// The start of the SHA-256 of a file, by which one is known that nobody has changed.
fn fingerprint(css: &str) -> u64 {
    let all = ring::digest::digest(&ring::digest::SHA256, css.trim().as_bytes());
    all.as_ref()[..8].iter().fold(0, |n, b| n << 8 | *b as u64)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Theme {
    /// The name of its file.
    pub id: String,
    pub name: String,
    pub author: String,
    pub about: String,
    pub version: String,
    /// The version of Fourify it was made for, when it uses something new.
    pub needs: String,
    /// The version of the interface it is made for. Without one it goes with all of them.
    pub base: Option<Skin>,
    pub css: String,
    pub colors: CustomTheme,
    pub facts: Facts,
}
/// What only the gallery knows about a theme.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Facts {
    /// The picture of the author on GitHub. Empty when nobody there has that name.
    avatar: String,
    /// Days, such as 2026-12-25.
    created: String,
    changed: String,
    /// The app in this theme.
    pictures: Vec<String>,
}
impl Facts {
    /// With full addresses. What leads elsewhere is left out.
    fn placed(mut self) -> Self {
        self.avatar = address(&self.avatar).unwrap_or_default();
        self.pictures = self.pictures.iter().filter_map(|p| address(p)).take(8).collect();
        self
    }
}
fn address(path: &str) -> Option<String> {
    #[cfg(feature = "lab")]
    if lab::fixture::active() {
        return Some(format!("fixture:{path}"));
    }
    if path.starts_with(AVATARS) {
        return Some(path.into());
    }
    let plain = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./?".contains(&b));
    (plain && !path.is_empty() && !path.starts_with('/') && !path.contains("..")).then(|| format!("{BRANCH}{path}"))
}

impl Theme {
    pub fn read(id: &str, css: &str) -> Self {
        let head = css.split("/*").skip(1).filter_map(|c| c.split("*/").next()).find(|c| c.contains("@name")).unwrap_or("");
        let say = |key: &str, most: usize| -> String {
            let line = head.lines().find_map(|l| {
                let rest = l.trim_start_matches(|c: char| c.is_whitespace() || c == '*').strip_prefix('@')?.strip_prefix(key)?;
                rest.strip_prefix(char::is_whitespace)
            });
            line.unwrap_or("").trim().chars().filter(|c| !c.is_control()).take(most).collect()
        };
        let name = say("name", 32);
        Self {
            id: id.into(),
            name: if name.is_empty() { id.into() } else { name },
            author: say("author", 40),
            about: say("description", 300),
            version: say("version", 16),
            needs: say("needs", 16),
            base: match say("base", 16).to_lowercase().as_str() {
                "glass" => Some(Skin::Glass),
                "island" => Some(Skin::Island),
                "spotify" => Some(Skin::Spotify),
                _ => None,
            },

            css: css.into(),
            colors: css::parse_css_with_stats(css).0,
            facts: Facts::default(),
        }
    }
    /// Its name as it is shown. Those of the app are in the language of the listener.
    fn title(&self) -> &str {
        if is_official(&self.id) { tr(&self.name) } else { &self.name }
    }
    /// A new theme says "me" until its author puts a name there.
    fn is_unsigned(&self) -> bool {
        matches!(self.author.as_str(), "" | "me")
    }
    /// Whether this version of Fourify has all it needs. A preview counts as the version it leads to.
    fn fits(&self) -> bool {
        let current = updater::CURRENT_VERSION.split('-').next().unwrap_or("");
        self.needs.is_empty() || !updater::version_newer(&self.needs, current)
    }
    /// Pairs of its colors that are hard to tell apart, with their contrast and what it should be.
    fn pale(&self) -> Vec<(&'static str, f32, f32)> {
        let mut out: Vec<(&'static str, f32, f32)> = Vec::new();
        let on = |ground: Color, c: Color| ground.lerp(Color { a: 1., ..c }, c.a);
        for (skin, _) in Skin::ALL.into_iter().filter(|s| self.base.is_none_or(|b| b == s.0)) {
            let t = css::resolve_in(self.colors, skin);
            let top = t.bg_top.unwrap_or(GLASS_GROUND.0);
            let panel = t.panel.map_or(top, |c| on(top, c));
            let mut grounds = vec![top, panel, on(panel, t.surface_bg.unwrap_or(Color::white(0.1)))];
            if skin != Skin::Spotify {
                grounds.push(t.bg_bottom.unwrap_or(top))
            }
            let least = |c: Color| grounds.iter().map(|g| contrast(on(*g, c), *g)).fold(f32::MAX, f32::min);
            let text = t.text.unwrap_or(GLASS_TEXT);
            let button = on(panel, t.button_bg.unwrap_or(Color::white(0.13)));
            let (main, _, words) = active_button(&t);
            let main = on(panel, main);
            let play = on(panel, t.play_bg.unwrap_or(text));
            for (what, ratio, need) in [
                ("Text", least(text), 4.5),
                ("Muted text", least(t.muted.unwrap_or(GLASS_MUTED)), 3.),
                ("Accent", least(t.accent.unwrap_or(accent_of(CALM))), 3.),
                ("Icons", least(t.icon_color.or(t.muted).unwrap_or(GLASS_MUTED)), 3.),
                ("Button text", contrast(t.button_color.unwrap_or(text), button), 3.),
                ("Active button text", contrast(words, main), 3.),
                ("Play icon", contrast(t.play_color.or(t.ink).unwrap_or(GLASS_INK), play), 3.),
            ] {
                if ratio < need && out.iter().all(|o| o.0 != what) {
                    out.push((what, ratio, need))
                }
            }
        }
        out
    }
}

fn luminance(c: Color) -> f32 {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
/// From 1 to 21, as the accessibility guidelines for the web count it.
fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn folder() -> PathBuf {
    user_data::data_dir().join("themes")
}
fn file(id: &str) -> PathBuf {
    folder().join(format!("{id}.css"))
}
/// The gallery as it was the last time, for a start without a network.
fn copy_of_gallery() -> PathBuf {
    user_data::data_dir().join("theme-gallery.json")
}
/// Whether a name from the gallery may become a file name.
fn is_id(id: &str) -> bool {
    (2..=40).contains(&id.len()) && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
/// A name for a file made of any text.
fn slug(s: &str) -> String {
    let plain = |c: char| match c {
        'ç' => 'c',
        'ğ' => 'g',
        'ı' | '\u{307}' => 'i',
        'ö' => 'o',
        'ş' => 's',
        'ü' => 'u',
        c if c.is_ascii_alphanumeric() => c,
        _ => '-',
    };
    // A capital İ becomes an i and a dot of its own.
    let words: String = s.to_lowercase().replace("i\u{307}", "i").chars().map(plain).collect();
    let id = words.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let id: String = id.chars().take(36).collect();
    if is_id(&id) { id } else { "my-theme".into() }
}
/// `id`, or `id` with a number when there is such a file already.
fn free(id: &str) -> String {
    let mut names = std::iter::once(id.to_owned()).chain((2..).map(|n| format!("{id}-{n}")));
    names.find(|id| !file(id).exists() && !is_official(id) && id != OWN_STYLE).unwrap_or_default()
}type Stamp = (SystemTime, u64);
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= MOST_BYTES)?;
    Some((meta.modified().ok()?, meta.len()))
}
fn text_of(path: &Path) -> Option<String> {
    stamp(path)?;
    let css = String::from_utf8_lossy(&std::fs::read(path).ok()?).replace("\r\n", "\n");
    (!css.trim().is_empty()).then(|| css.trim_start_matches('\u{feff}').to_owned())
}
/// The theme in the listener's folder. `None` also while an editor writes it.
fn open(id: &str) -> Option<Theme> {
    Some(Theme::read(id, &text_of(&file(id))?))
}
/// Where a theme goes that was taken out of the folder. Nothing is deleted there.
fn removed() -> PathBuf {
    folder().join("removed")
}
fn files(folder: &Path) -> Vec<(String, Stamp)> {
    let names = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let css = names.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("css")));
    let mut all: Vec<_> = css.filter_map(|p| Some((p.file_stem()?.to_str()?.to_owned(), stamp(&p)?))).filter(|f| f.0 != OWN_STYLE).collect();
    all.sort();
    all.truncate(MOST_THEMES);
    all
}
/// The gallery in the form [`GALLERY`] has. What is not right about a theme leaves only that one out.
fn gallery(bytes: &[u8]) -> Option<Vec<Rc<Theme>>> {
    #[derive(serde::Deserialize)]
    struct Entry {
        id: String,
        css: String,
        #[serde(flatten)]
        facts: Facts,
    }
    #[derive(serde::Deserialize)]
    struct Index {
        format: u32,
        themes: Vec<Entry>,
    }
    let index: Index = serde_json::from_slice(bytes).ok().filter(|i: &Index| i.format == 1)?;
    let good = index.themes.into_iter().filter(|t| is_id(&t.id) && t.css.len() as u64 <= MOST_BYTES);
    let read = |t: Entry| Rc::new(Theme { facts: t.facts.placed(), ..Theme::read(&t.id, &t.css) });
    Some(good.take(MOST_THEMES).map(read).collect())
}
/// Brings what an older version of Fourify left into the order of this one. There the listener's own
/// style lay beside the folder, and color themes went with every theme. Those that came with the app
/// move aside, and the colors of the one that was chosen become colors of the elements. One that the
/// listener wrote stays on as a theme. Until the settings are saved this happens at every start, and
/// always ends the same.
pub fn settle(extra: &mut Extras) {
    settle_in(&user_data::data_dir(), extra)
}
fn settle_in(data: &Path, extra: &mut Extras) {
    let folder = data.join("themes");
    let aside = folder.join("removed").join("colors");
    let (old, new) = (data.join("custom.css"), folder.join(format!("{OWN_STYLE}.css")));
    if old.is_file() && !new.exists() && std::fs::create_dir_all(&folder).is_ok() {
        let _ = std::fs::rename(old, new);
    }
    for (id, original) in PALETTES {
        let path = folder.join(format!("{id}.css"));
        // The listener may have made something else of it, which stays.
        if text_of(&path).is_some_and(|css| fingerprint(&css) == original) && std::fs::create_dir_all(&aside).is_ok() {
            let _ = std::fs::rename(&path, aside.join(format!("{id}.css")));
        }
    }
    let palette = |id: &str| text_of(&aside.join(format!("{id}.css"))).or_else(|| text_of(&folder.join(format!("{id}.css"))));
    for (id, _) in files(&folder) {
        let path = folder.join(format!("{id}.css"));
        if let Some(css) = text_of(&path).and_then(|css| whole(&css, palette)) {
            let _ = user_data::write_settings(&path, css.as_bytes());
        }
    }
    let Some(id) = extra.theme.take().filter(|id| is_id(id)) else { return };
    if extra.custom.is_none() && folder.join(format!("{id}.css")).is_file() {
        extra.custom = Some(id)
    } else if let Some(css) = palette(&id) {
        let mut colors = css::ThemeColors::of(&css::parse_css_with_stats(&css).0);
        // It was only seen when the listener asked for it, and one of the elements always is.
        colors.background = colors.background.filter(|_| extra.theme_background);
        extra.colors = extra.colors.or(colors)
    }
}
/// A theme that named a color theme after `@colors`, with the rules of that one in it.
fn whole(css: &str, palette: impl Fn(&str) -> Option<String>) -> Option<String> {
    let (head, rest) = css.split_once("*/").filter(|(head, _)| head.contains("@name"))?;
    let line = head.lines().find(|l| l.contains("@colors "))?;
    let colors = palette(line.split("@colors ").nth(1)?.trim())?;
    let head: String = head.lines().filter(|l| *l != line).map(|l| format!("{l}\n")).collect();
    Some(format!("{} */\n{}\n\n{}", head.trim_end_matches([' ', '\n']).to_owned() + "\n", rules(&colors), rest.trim_start()))
}
/// All that the file of a theme changes.
fn outfit(custom: Option<&str>) -> CustomTheme {
    custom.and_then(open).map_or_else(Default::default, |t| t.colors)
}
fn fetch() -> Option<Vec<u8>> {
    #[cfg(feature = "lab")]
    if lab::fixture::active() {
        return Some(shelf_of_the_repository());
    }
    if cfg!(test) {
        return None;
    }
    download()
}
fn download() -> Option<Vec<u8>> {
    let answer = updater::http_client(20).ok()?.get(format!("{BRANCH}{GALLERY}")).send().ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    answer.take(8 << 20).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}
/// What the workflow would publish now.
#[cfg(any(test, feature = "lab"))]
fn shelf_of_the_repository() -> Vec<u8> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
    let paths = std::fs::read_dir(folder).expect("the themes of the repository").flatten().map(|e| e.path());
    let mut themes: Vec<_> = paths
        .filter(|p| p.extension().is_some_and(|e| e == "css"))
        .map(|p| (p.file_stem().unwrap().to_str().unwrap().to_owned(), std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n")))
        .collect();
    themes.sort();
    // The lab has the pictures it took itself, if it did.
    let taken = |id: &str| -> Vec<String> {
        let folder = std::env::var_os("RUSTIFY_FIXTURE").map(|f| PathBuf::from(f).join("art/pictures").join(id));
        let names = (1..=8).map(|n| format!("{n}.jpg")).take_while(|n| folder.as_ref().is_some_and(|f| f.join(n).is_file()));
        names.map(|n| format!("pictures/{id}/{n}")).collect()
    };
    let themes: Vec<_> = themes
        .into_iter()
        .map(|(id, css)| serde_json::json!({ "pictures": taken(&id), "id": id, "css": css, "avatar": "avatar.jpg", "created": "2026-12-24", "changed": "2026-12-25" }))
        .collect();
    serde_json::json!({ "format": 1, "themes": themes }).to_string().into_bytes()
}

/// Shows the chosen theme before there is a [`Desk`].
pub fn start(custom: Option<&str>) {
    css::set_theme(outfit(custom), false)
}
#[derive(Clone, Copy, PartialEq)]
enum Load {
    Not,
    Running,
    Done,
    Failed,
}
pub struct Themes {
    official: Vec<Rc<Theme>>,
    /// What is in the listener's folder, and what was taken out of it.
    mine: Vec<Rc<Theme>>,
    removed: Vec<Rc<Theme>>,
    shared: Vec<Rc<Theme>>,
    /// What [`files`] said when those were read, and when that was asked.
    files: [Vec<(String, Stamp)>; 2],
    looked: f64,
    load: Load,
    loaded: f64,
    rx: Option<mpsc::Receiver<Option<Vec<u8>>>>,
    /// The file that is shown, how often it was missing, and when that was asked.
    shown: Option<Option<Stamp>>,
    missing: u32,
    checked: f64,
    /// The theme with a page of its own, which of its pictures is large, the one before that, and
    /// when it changed.
    view: (String, usize, usize, f64),
}
impl Default for Themes {
    fn default() -> Self {
        let never = f64::NEG_INFINITY;
        Self {
            official: OFFICIAL.iter().map(|(id, _, css)| Rc::new(Theme::read(id, &css.replace("\r\n", "\n")))).collect(),
            mine: Vec::new(),
            removed: Vec::new(),
            shared: Vec::new(),
            files: Default::default(),
            looked: never,
            load: Load::Not,
            loaded: never,
            rx: None,
            shown: None,
            missing: 0,
            checked: never,
            view: (String::new(), 0, 0, never),
        }
    }
}impl Themes {
    /// Looks at the folder once a second, and at the gallery now and then.
    fn refresh(&mut self, now: f64) {
        if now - self.looked > 1. {
            self.looked = now;
            let now = [folder(), removed()].map(|f| files(&f));
            if now != self.files {
                let read = |folder: PathBuf, files: &[(String, Stamp)]| {
                    let there = files.iter().filter(|(id, _)| !is_official(id));
                    let mut all: Vec<_> = there.filter_map(|(id, _)| Some(Rc::new(Theme::read(id, &text_of(&folder.join(format!("{id}.css")))?)))).collect();
                    all.sort_by_key(|t| t.name.to_lowercase());
                    all
                };
                (self.mine, self.removed) = (read(folder(), &now[0]), read(removed(), &now[1]));
                self.files = now
            }
        }
        if self.load == Load::Not {
            let copy = std::fs::read(copy_of_gallery()).ok().and_then(|b| gallery(&b));
            self.fill(copy.unwrap_or_default())
        }
        if let Some(answer) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.rx = None;
            self.load = Load::Failed;
            if let Some((bytes, shelf)) = answer.and_then(|b| gallery(&b).map(|t| (b, t))) {
                let _ = user_data::write_settings(&copy_of_gallery(), &bytes);
                self.fill(shelf);
                self.load = Load::Done
            }
        }
        let wait = match self.load {
            Load::Not => 0.,
            Load::Running => return,
            Load::Done => FRESH,
            Load::Failed => RETRY,
        };
        if now - self.loaded > wait {
            self.load_again(now)
        }
    }
    /// What the gallery says about the official themes are only pictures and dates.
    fn fill(&mut self, all: Vec<Rc<Theme>>) {
        let (official, shared): (Vec<_>, _) = all.into_iter().partition(|t| is_official(&t.id));
        for theme in &mut self.official {
            if let Some(new) = official.iter().find(|t| t.id == theme.id) {
                *theme = Rc::new(Theme { facts: new.facts.clone(), ..(**theme).clone() })
            }
        }
        self.shared = shared
    }
    fn load_again(&mut self, now: f64) {
        let (tx, rx) = mpsc::channel();
        (self.load, self.loaded, self.rx) = (Load::Running, now, Some(rx));
        std::thread::spawn(move || tx.send(fetch()));
    }
    fn mine(&self, id: &str) -> Option<&Rc<Theme>> {
        self.mine.iter().find(|t| t.id == id)
    }
    fn shared(&self, id: &str) -> Option<&Rc<Theme>> {
        self.shared.iter().find(|t| t.id == id)
    }
    /// The one in the folder goes before the one in the gallery.
    fn find(&self, id: &str) -> Option<&Rc<Theme>> {
        self.official.iter().find(|t| t.id == id).or(self.mine(id)).or(self.shared(id))
    }
    /// What others made and the listener does not have. The color themes of older versions of the
    /// gallery are not among them.
    fn others(&self) -> Vec<Rc<Theme>> {
        self.shared.iter().filter(|t| self.mine(&t.id).is_none() && !PALETTES.contains(&(t.id.as_str(), fingerprint(&t.css)))).cloned().collect()
    }
    fn state(&self, theme: &Theme, on: bool) -> State {
        let (fixed, shared) = (is_official(&theme.id), self.shared(&theme.id));
        let here = fixed || self.mine(&theme.id).is_some();
        State {
            on,
            here,
            fixed,
            own: here && !fixed && shared.is_none(),
            old: here && shared.is_some_and(|s| s.fits() && updater::version_newer(&s.version, &theme.version)),
            ahead: !here && !theme.fits(),
        }
    }
    fn facts(&self, theme: &Theme) -> Facts {
        self.shared(&theme.id).map_or_else(|| theme.facts.clone(), |t| t.facts.clone())
    }
}

/// What was asked for with a theme.
#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    Open,
    Use,
    Leave,
    Update,
    Edit,
    Rename,
    Copy,
    Show,
    Share,
    Remove,
    Restore,
}
/// What a name is asked for.
#[derive(Clone, PartialEq)]
pub enum Naming {
    /// A theme to write by hand.
    New,
    /// The colors of the elements as a theme.
    Colors,
    /// The file of a theme with another name.
    Rename(String),
}
/// How a card stands to the listener's folder.
#[derive(Clone, Copy, Default)]
struct State {
    on: bool,
    here: bool,
    /// Part of the app.
    fixed: bool,
    /// Nobody else has it.
    own: bool,
    /// The gallery has a newer one.
    old: bool,
    /// This version of Fourify cannot show it yet.
    ahead: bool,
}

/// What the drawn windows show: the song that plays, as the real one does.
pub struct Scene<'a> {
    /// The blurred cover, which lies behind the glass.
    pub wall: Option<ImageId>,
    /// The color of the cover.
    pub color: Color,
    /// Draws a cover with these corners. 0 is the one of the song, 1 to 4 are from the library.
    pub art: &'a mut dyn FnMut(&mut Ui, Rect, f32, usize),
}
/// Corner radius of a drawn window.
fn window_corner(w: f32) -> f32 {
    (w * 0.045).clamp(6., 14.)
}
/// The app as a small window, in the colors and shapes of a theme.
pub fn window(ui: &mut Ui, a: Rect, own: CustomTheme, skin: Skin, scene: Scene) {
    let (t, flat) = (css::resolve_in(own, skin), skin == Skin::Spotify);
    // Counted in points of a window that is 340 wide.
    let k = a.width() / 340.;
    let tall = a.height() / k;
    let at = |x: f32, y: f32, w: f32, h: f32| sub(a, x * k, y * k, w * k, h * k);
    let corner = window_corner(a.width());
    let text = t.text.unwrap_or(GLASS_TEXT);
    let accent = t.accent.unwrap_or_else(|| accent_of(scene.color.to_hex()));
    let round = |usual: f32, most: f32| t.radius.map_or(usual, |r| (r * 0.5).min(most)) * k;
    let small = |w: f32| t.cover_radius.map_or(w * 0.1, |r| (r * w / 155.).min(w * 0.5) * 1.6).max(1.5) * k;
    if skin == Skin::Island {
        return island_window(ui, a, &t, scene);
    }
    let mut p = ui.painter();
    if flat {
        let ground = t.bg_top.unwrap_or(Color::BLACK);
        let panel = t.panel.unwrap_or(Color::hex(0x121212));
        p.fill(a, corner, ground);
        p.fill(at(8., 8., 74., tall - 50.), round(5., 14.), panel);
        let page = at(88., 8., 244., tall - 50.);
        p.fill(page, round(5., 14.), panel);
        // The head of a page has the color of its cover there.
        let head = scene.color.lerp(Color::BLACK, 0.42);
        p.gradient(page, round(5., 14.), head, head.fade(0.), vec2(0., 1.35))
    } else {
        match (t.bg_top, scene.wall) {
            (Some(top), _) => {
                p.gradient(a, corner, top, t.bg_bottom.unwrap_or(top), vec2(0.25, 1.));
                if let Some(glow) = t.bg_glow.filter(|c| c.a > 0.) {
                    let inside = p.add_mask(a, corner, false, Default::default());
                    p.with_mask(inside, |p| p.shadow(at(180., -54., 136., 108.), Corner::Capsule, 88. * k, glow))
                }
            }
            (None, Some(wall)) => {
                p.image(a, corner, wall, rect(0.03, 0.06, 0.94, 0.88), Color::WHITE);
                p.gradient(a, corner, GLASS_VEIL.fade(0.4), GLASS_VEIL.fade(0.66), vec2(0., 1.))
            }
            (None, None) => p.gradient(a, corner, scene.color.lerp(GLASS_VEIL, 0.4), scene.color.lerp(GLASS_VEIL, 0.86), vec2(0.2, 1.)),
        }
        let panel = t.panel.or(t.surface_bg).unwrap_or(Color::white(0.09));
        for (b, r) in [(at(8., 8., 74., tall - 54.), round(10., 18.)), (at(8., tall - 40., 324., 32.), round(10., 16.))] {
            p.fill(b, r, panel);
            p.stroke(b, r, 1., Color::white(0.08))
        }
    }
    let line = |p: &mut rust_glass::paint::Painter, x: f32, y: f32, w: f32, h: f32, c: Color| p.fill(at(x, y, w, h), Corner::Capsule, c);
    for (n, w) in [34., 26., 36., 28.].into_iter().enumerate() {
        line(&mut p, 37., 23.5 + n as f32 * 23., w, 4., text.fade(0.4))
    }
    line(&mut p, 166., 29., 98., 9., text);
    line(&mut p, 166., 45., 58., 5., text.fade(0.48));
    let play = at(166., 58., 16., 16.);
    p.gradient(play, Corner::Capsule, t.play_bg.unwrap_or(text), t.play_bg_bottom.or(t.play_bg).unwrap_or(text), vec2(0., 1.));
    for (n, w) in [120., 96., 132., 108.].into_iter().enumerate() {
        let y = 91. + n as f32 * 17.;
        if y < tall - 60. {
            // The second song is the one that plays.
            line(&mut p, 100., y, w, 5., if n == 1 { accent } else { text.fade(0.34) });
            line(&mut p, 298., y, 20., 5., text.fade(0.2))
        }
    }
    line(&mut p, 42., tall - 27., 44., 5., text);
    line(&mut p, 165., tall - 33., 10., 10., text);
    line(&mut p, 120., tall - 18., 100., 3., text.fade(0.25));
    line(&mut p, 120., tall - 18., 38., 3., text);
    drop(p);
    for n in 0..4 {
        (scene.art)(ui, at(16., 18. + n as f32 * 23., 15., 15.), small(15.), n + 1)
    }
    (scene.art)(ui, at(100., 20., 54., 54.), small(54.), 0);
    (scene.art)(ui, at(16., tall - 34., 20., 20.), small(20.), 0);
    ui.painter().stroke(a, corner, 1., Color::white(0.11))
}
/// The same for the version with the floating island, which has everything somewhere else.
fn island_window(ui: &mut Ui, a: Rect, t: &CustomTheme, scene: Scene) {
    let k = a.width() / 340.;
    let tall = a.height() / k;
    let at = |x: f32, y: f32, w: f32, h: f32| sub(a, x * k, y * k, w * k, h * k);
    let corner = window_corner(a.width());
    let (text, muted) = (t.text.unwrap_or(GLASS_TEXT), t.muted.unwrap_or(GLASS_MUTED));
    let (top, bottom) = (t.bg_top.unwrap_or(GLASS_GROUND.0), t.bg_bottom.unwrap_or(GLASS_GROUND.1));
    let accent = t.accent.unwrap_or_else(|| accent_of(scene.color.to_hex()));
    let light = island::light_of(accent);
    let panel = t.panel.or(t.surface_bg).unwrap_or(Color::white(0.09));
    let round = |w: f32, h: f32| (t.cover_radius.unwrap_or(18.) * w / 155. * 1.3).min(h * 0.5) * k;
    let island = at(98., tall - 43., 144., 29.);
    let mut p = ui.painter();
    p.gradient(a, corner, top, bottom, vec2(0.25, 1.));
    let inside = p.add_mask(a, corner, false, Default::default());
    p.with_mask(inside, |p| p.shadow(island.expand2(vec2(8. * k, 0.)), Corner::Capsule, 58. * k, t.bg_glow.filter(|c| c.a > 0.).unwrap_or(light.fade(0.5))));
    let rail = at(10., 32., 28., tall - 62.);
    p.fill(rail, Corner::Capsule, panel);
    p.stroke(rail, Corner::Capsule, 1., Color::white(0.08));
    let line = |p: &mut rust_glass::paint::Painter, x: f32, y: f32, w: f32, h: f32, c: Color| p.fill(at(x, y, w, h), Corner::Capsule, c);
    for (x, w, c) in [(54., 26., text), (88., 24., muted.fade(0.7)), (120., 22., muted.fade(0.7))] {
        line(&mut p, x, 13., w, 4.5, c)
    }
    line(&mut p, 244., 9.5, 62., 11.5, panel);
    line(&mut p, 314., 9.5, 11.5, 11.5, text.fade(0.5));
    line(&mut p, 54., 34., 104., 9., text);
    drop(p);
    let covers = (((tall - 62. - 8.) / 23.) as usize).min(4);
    for n in 0..covers {
        let y = 32. + (tall - 62. - covers as f32 * 23.) * 0.5 + 3. + n as f32 * 23.;
        (scene.art)(ui, at(15.5, y, 17., 17.), round(17., 17.).max(4. * k), n + 1)
    }
    for (n, art) in [0, 2, 3].into_iter().enumerate() {
        (scene.art)(ui, at(54. + n as f32 * 92.5, 52., 86.5, 46.), round(86.5, 46.), art)
    }
    for (n, art) in [4, 1, 0, 3, 2].into_iter().enumerate() {
        let y = 110.;
        let h = (tall - y - 6.).min(48.);
        if h > 20. {
            (scene.art)(ui, at(54. + n as f32 * 55.5, y, 49., 49f32.min(h)), round(49., 49.), art)
        }
    }
    let mut p = ui.painter();
    // The page dissolves there.
    p.with_mask(inside, |p| p.gradient(at(0., tall - 100., 340., 100.), 0., bottom.fade(0.), bottom.fade(0.9), vec2(0., 1.)));
    p.with_mask(inside, |p| p.shadow(island.expand2(vec2(8. * k, 0.)), Corner::Capsule, 44. * k, light.fade(0.42)));
    island::ring(&mut p, island.expand(3.2 * k), (29. * 0.5 + 3.2) * k, island::Ring { line: 1.7 * k, done: 0.42, from: light, to: accent, shine: 3. * k });
    p.fill(island, Corner::Capsule, bottom.lerp(Color::WHITE, 0.13));
    p.stroke(island, Corner::Capsule, 1., Color::white(0.12));
    line(&mut p, 128., tall - 34., 36., 4.5, text);
    line(&mut p, 128., tall - 26., 24., 3.5, muted.fade(0.7));
    let play = at(177., tall - 36.5, 16., 16.);
    p.gradient(play, Corner::Capsule, t.play_bg.unwrap_or(text), t.play_bg_bottom.or(t.play_bg).unwrap_or(text), vec2(0., 1.));
    for x in [205., 215., 225.] {
        line(&mut p, x, tall - 31., 5., 5., muted.fade(0.8))
    }
    drop(p);
    (scene.art)(ui, at(103., tall - 38., 19., 19.), 9.5 * k, 0);
    ui.painter().stroke(a, corner, 1., Color::white(0.11))
}
/// The line around a chosen window, and around the one below the pointer.
pub fn ring(ui: &mut Ui, a: Rect, on: f32, hover: f32) {
    ui.painter().stroke(a.expand(4.), window_corner(a.width()) + 4., 2., text_color().fade(on.max(0.35 * hover)))
}
/// Whether something is the chosen one: a round that fills and gets a check mark.
pub fn tick(ui: &mut Ui, mid: Vec2, on: f32) {
    let mut p = ui.painter();
    p.stroke(Rect::from_center_size(mid, Vec2::splat(18.5)), Corner::Capsule, 1.5, text_color().fade(0.36 * (1. - on)));
    if on > 0.01 {
        p.fill(Rect::from_center_size(mid, Vec2::splat(21. * on)), Corner::Capsule, text_color());
        p.icon(mid, 13. * on, Icon::Check, ink_color())
    }
}

/// Buttons one after the other, in as many lines as they need. With `main` the first one is what the
/// place is for. Returns the one that was pressed.
fn buttons(ui: &mut Ui, key: &str, main: bool, all: &[(&'static str, Icon)]) -> Option<usize> {
    let widths: Vec<f32> = all.iter().map(|(label, _)| button_width(ui, tr(label), 14., 51., 0.)).collect();
    let places = flow(&widths, 8., ui.available_width());
    let lines = places.last().map_or(0, |p| p.1 + 1) as f32;
    let a = row(ui, lines * 44. - 8.);
    let mut pressed = None;
    for (n, (label, i)) in all.iter().enumerate() {
        let (x, line) = places[n];
        if pill(ui, (key, label), sub(a, x, line as f32 * 44., widths[n].min(a.width()), 36.), tr(label), Some(*i), main && n == 0) {
            pressed = Some(n)
        }
    }
    pressed
}

fn encoded(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            out += &format!("%{b:02X}")
        }
    }
    out
}
/// The page on GitHub that proposes this theme. `None` when it does not fit into a link.
fn proposal(theme: &Theme) -> Option<String> {
    let message = encoded(&format!("Theme: {}", theme.name));
    let url = format!("{SHARE}?filename={}.css&message={message}&value={}", slug(&theme.id), encoded(&theme.css));
    (url.len() < 7500).then_some(url)
}

/// The rules of a style sheet without the comment in front of them.
fn rules(css: &str) -> &str {
    css.split_once("*/").filter(|(head, _)| head.contains("@name")).map_or(css, |(_, rest)| rest).trim()
}
/// The examples of the guide: a theme for one version of the interface, and one for all of them.
#[cfg(test)]
fn example(n: usize) -> &'static str {
    GUIDE.split("```css").nth(n + 1).and_then(|s| s.split("```").next()).unwrap_or("")
}
/// A name that fits into the line of a comment.
fn tidy(name: &str) -> String {
    let name: String = name.replace("*/", "").chars().filter(|c| !c.is_control()).collect();
    name.trim().chars().take(32).collect::<String>().trim_end().to_owned()
}
/// A new theme begins with what is shown: the theme that is on, and over it the colors that the
/// listener gave to elements.
fn copy_of(theme: Option<&Theme>, name: &str, colors: css::ThemeColors) -> String {
    let base = match theme.and_then(|t| t.base) {
        Some(Skin::Glass) => " * @base glass\n",
        Some(Skin::Island) => " * @base island\n",
        Some(Skin::Spotify) => " * @base spotify\n",
        None => "",
    };
    let mut parts = Vec::from_iter(theme.map(|t| rules(&t.css).to_owned()));
    if !colors.is_empty() {
        parts.push(colors.rules())
    }
    format!("/**\n * @name {}\n * @author me\n * @description \n * @version 1.0.0\n{base} */\n{}\n", tidy(name), parts.join("\n\n"))
}
/// The same style sheet with another `@name`.
fn renamed(css: &str, name: &str) -> String {
    let (name, head) = (tidy(name), css.find("*/").unwrap_or(0));
    let Some(at) = css[..head].find("@name") else {
        return format!("/**\n * @name {name}\n */\n{css}");
    };
    let end = css[at..head].find('\n').map_or(head, |n| at + n);
    format!("{}@name {name}{}{}", &css[..at], if end == head { " " } else { "" }, &css[end..])
}
/// A place on this computer, for an assistant. It has no use for the name of the account.
fn told(path: &Path) -> String {
    let path = path.display().to_string();
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    path.strip_prefix(&home).filter(|_| !home.is_empty()).map_or(path.clone(), |rest| format!("~{rest}"))
}
/// The guide for a theme, and where the file goes on this computer.
fn guide() -> String {
    format!("{}\n\nThe themes folder on this computer is `{}`.\n", GUIDE.trim(), told(&folder()))
}
/// The guide for a small change: the variables, the place of the file, and what is in it now.
fn style_guide() -> String {
    let variables = GUIDE.split_once("## All variables").map_or("", |(_, rest)| rest.split("\n## ").next().unwrap_or(""));
    let path = css::default_css_path();
    let now = std::fs::read_to_string(&path).ok().filter(|css| css::parse_css_with_stats(css).1 > 0 && css.len() < 16 << 10);
    let now = now.map_or("It is empty so far.".to_owned(), |css| format!("This is in it now, and stays unless I say otherwise:\n\n```css\n{}\n```", css.trim()));
    format!("{}\n\n## All variables{}\n\n## The file on this computer\n\nIt is `{}`. {now}\n\nWhat I would like to change: ", STYLE_GUIDE.trim(), variables.trim_end(), told(&path))
}

impl Desk {
    /// Follows the file of the chosen theme, so that it can be written while the app shows it.
    pub fn themes_tick(&mut self, ctx: &mut Context) {
        css::tick(ctx);
        if ctx.time - self.themes.checked < 0.5 {
            return;
        }
        self.themes.checked = ctx.time;
        let id = self.extra.custom.clone();
        let now = id.as_deref().and_then(|id| stamp(&file(id)));
        if let Some(id) = id.filter(|_| now.is_none()) {
            // Some editors take the file away for a moment when they save it.
            self.themes.missing += 1;
            if self.themes.missing > 4 {
                self.leave_theme(ctx, &id)
            }
            return;
        }
        self.themes.missing = 0;
        if self.themes.shown != Some(now) {
            // Its author may try the other version.
            let base = self.extra.custom.as_deref().and_then(open).and_then(|t| t.base);
            if let Some(skin) = base.filter(|b| self.extra.skin != Some(*b) && !self.editing_mix()) {
                self.show_skin(ctx, skin)
            }
            self.dress(ctx);
            self.themes.shown = Some(now)
        }
    }
    /// Shows the chosen theme as its file is now.
    fn dress(&mut self, ctx: &mut Context) {
        (self.themes.shown, self.themes.missing) = (None, 0);
        css::set_theme(outfit(self.extra.custom.as_deref()), true);
        ctx.request_repaint()
    }
    /// Whether this is the version of the interface that is shown, or the theme over it.
    fn wears(&self, theme: &Theme) -> bool {
        if is_official(&theme.id) {
            theme.base == Some(self.extra.skin.unwrap_or_default())
        } else {
            self.extra.custom.as_ref() == Some(&theme.id)
        }
    }
    /// Puts on a theme that is in the folder, or a version of the interface. A theme for all of them
    /// stays on when the version changes.
    fn use_theme(&mut self, ctx: &mut Context, theme: &Theme) {
        let skin = theme.base.unwrap_or(self.extra.skin.unwrap_or_default());
        let other = css::skin() != skin;
        if other && self.editing_mix() {
            return self.request_mix_action(mixer::MixAction::UseTheme(theme.id.clone()), ctx);
        }
        if !is_official(&theme.id) {
            self.extra.custom = Some(theme.id.clone())
        } else if self.extra.custom.as_deref().and_then(open).is_none_or(|t| t.base.is_some_and(|b| b != skin)) {
            self.extra.custom = None
        }
        if other || self.extra.skin != Some(skin) {
            self.show_skin(ctx, skin)
        }
        self.dress(ctx);
        self.save()
    }
    pub fn use_theme_named(&mut self, ctx: &mut Context, id: &str) {
        if let Some(theme) = self.themes.find(id).cloned() {
            self.theme_act(ctx, &theme, Act::Use)
        }
    }
    /// Goes on without this one.
    fn leave_theme(&mut self, ctx: &mut Context, id: &str) {
        if self.extra.custom.as_deref() == Some(id) {
            self.extra.custom = None
        }
        self.dress(ctx);
        self.save()
    }
    fn no_room(&self, ctx: &mut Context) {
        ctx.toast(Some(Icon::Warning), tr("Couldn’t write to the themes folder"))
    }
    /// Writes a theme into the listener's folder. What it replaces is kept.
    fn keep_theme(&mut self, ctx: &mut Context, theme: &Theme) -> bool {
        let done = self.put_away(&theme.id).and_then(|_| Ok(std::fs::create_dir_all(folder())?)).is_ok()
            && user_data::write_settings(&file(&theme.id), theme.css.as_bytes()).is_ok();
        self.themes.looked = f64::NEG_INFINITY;
        if !done {
            self.no_room(ctx)
        }
        done
    }
    /// Takes a theme out of the folder. Its file only moves to the folder below that, from where the
    /// page brings it back.
    fn put_away(&mut self, id: &str) -> std::io::Result<()> {
        let path = file(id);
        if !path.exists() {
            return Ok(());
        }
        self.themes.looked = f64::NEG_INFINITY;
        let removed = removed();
        std::fs::create_dir_all(&removed)?;
        let mut names = std::iter::once(format!("{id}.css")).chain((2..).map(|n| format!("{id}-{n}.css"))).map(|n| removed.join(n));
        std::fs::rename(path, names.find(|to| !to.exists()).unwrap_or_default())
    }
    /// Brings back a theme that was removed, without putting it on.
    fn restore_theme(&mut self, ctx: &mut Context, theme: &Theme) {
        self.themes.looked = f64::NEG_INFINITY;
        if std::fs::rename(removed().join(format!("{}.css", theme.id)), file(&free(&theme.id))).is_err() {
            self.no_room(ctx)
        }
    }
    /// Another name for a theme. Its file gets that name too, when it has letters for one.
    fn rename_theme(&mut self, ctx: &mut Context, id: &str, name: &str) {
        let Some(css) = text_of(&file(id)) else { return };
        let to = slug(name);
        let to = if to == id || to == "my-theme" { id.to_owned() } else { free(&to) };
        let moved = to == id || std::fs::rename(file(id), file(&to)).is_ok();
        if !moved || user_data::write_settings(&file(&to), renamed(&css, name).as_bytes()).is_err() {
            return self.no_room(ctx);
        }
        self.themes.looked = f64::NEG_INFINITY;
        if self.extra.custom.as_deref() == Some(id) {
            self.extra.custom = Some(to);
            self.dress(ctx);
            self.save()
        }
    }
    /// Takes a style sheet from anywhere, such as one dropped on the window.
    pub fn add_theme(&mut self, ctx: &mut Context, path: &Path) {
        let css = stamp(path).and_then(|_| std::fs::read(path).ok()).map(|b| String::from_utf8_lossy(&b).replace("\r\n", "\n"));
        let Some(css) = css.filter(|css| css::parse_css_with_stats(css).1 > 0) else {
            ctx.toast(Some(Icon::Warning), tr("This file is no theme for Fourify"));
            return;
        };
        let id = slug(&path.file_stem().unwrap_or_default().to_string_lossy());
        let id = if is_official(&id) || open(&id).is_some_and(|t| t.css != css) { free(&id) } else { id };
        let theme = Theme::read(&id, &css);
        if open(&id).is_some() || self.keep_theme(ctx, &theme) {
            self.use_theme(ctx, &theme);
            self.visit(Route::Themes)
        }
    }
    /// Does what a name was asked for.
    pub fn name_theme(&mut self, ctx: &mut Context, naming: &Naming, name: &str) {
        match naming {
            Naming::Rename(id) => self.rename_theme(ctx, id, name),
            Naming::New | Naming::Colors => self.new_theme(ctx, name, *naming == Naming::New),
        }
    }
    /// Writes a theme of what is shown and puts it on. One to go on writing names every size there is,
    /// and opens in the editor. The colors of the elements are in it now and no longer lie over it.
    fn new_theme(&mut self, ctx: &mut Context, name: &str, write: bool) {
        let worn = self.extra.custom.as_deref().and_then(open);
        let skin = self.extra.skin.unwrap_or_default();
        let plain = self.themes.find(official(skin)).filter(|_| write).map(|t| (**t).clone());
        let css = copy_of(worn.or(plain).as_ref(), name, self.extra.colors);
        let theme = Theme::read(&free(&slug(name)), &css);
        if !self.keep_theme(ctx, &theme) {
            return;
        }
        let colors = std::mem::take(&mut self.extra.colors);
        css::set_colors(self.extra.colors);
        if colors.background.is_some() {
            // It was seen, and that of a theme only is when it is wanted.
            self.extra.theme_background = true;
            css::set_backdrop(true, false)
        }
        self.use_theme(ctx, &theme);
        if write && HAS_FILES && !cfg!(test) {
            css::open_file(&file(&theme.id))
        }
    }
    /// The same theme once more, to change it.
    fn copy_theme(&mut self, ctx: &mut Context, theme: &Theme) {
        let name = tf("{name} copy", &[("name", &theme.title().chars().take(26).collect::<String>())]);
        let copy = Theme::read(&free(&slug(&name)), &renamed(&theme.css, &name));
        self.keep_theme(ctx, &copy);
    }
    fn share_theme(&mut self, ctx: &mut Context, theme: &Theme) {
        // GitHub may ask to sign in or to make a fork first, and forget the text on the way.
        ctx.copy_text(theme.css.clone());
        ctx.toast(Some(Icon::Copy), tr("Theme copied. If the page is empty, paste it there."));
        ctx.host_commands.push(HostCommand::OpenUrl(proposal(theme).unwrap_or_else(|| SHARE.into())))
    }

    /// The versions of the interface, the listener's folder, and what goes over all of it.
    pub fn themes_page(&mut self, ui: &mut Ui) {
        self.look_at_themes(ui.ctx);
        ui.spacing = 0.;
        page_title(ui, tr("Themes"));
        ui.space(14.);
        section_title(ui, tr("Appearance"));
        ui.space(8.);
        let looks = self.themes.official.clone();
        let mut act = self.theme_cards(ui, &looks, CARD);
        ui.space(34.);
        act = self.my_themes(ui).or(act);
        let others = self.themes.others();
        if !others.is_empty() {
            ui.space(34.);
            section_title(ui, tr("From other people"));
            ui.space(8.);
            act = self.theme_cards(ui, &others, SMALL).or(act)
        }
        if let Some((theme, act)) = act {
            self.theme_act(ui.ctx, &theme, act)
        }
        ui.space(34.);
        self.customize(ui);
        ui.space(12.)
    }
    /// The folder of the listener: a card for every file in it, and what was taken out.
    fn my_themes(&mut self, ui: &mut Ui) -> Option<(Rc<Theme>, Act)> {
        let mut act = None;
        section_title(ui, tr("My themes"));
        ui.space(4.);
        let w = ui.available_width().min(TEXT);
        ui.vertical(w, |ui| {
            para(ui, tr(if HAS_FILES {
                "Every theme is a CSS file in your themes folder. Press one to put it on, and once more to take it off. Drop a CSS file on the window to add it here."
            } else {
                "Press a theme to put it on, and once more to take it off."
            }))
        });
        ui.space(14.);
        let tools: &[(&'static str, Icon)] = &[("New theme", Icon::Plus), ("Open folder", Icon::Folder), ("Copy guide for an AI", Icon::Sparkles)];
        match buttons(ui, "folder", false, if HAS_FILES { tools } else { &tools[..1] }) {
            Some(0) => self.ask_name(ui.ctx, Naming::New),
            Some(1) => {
                let _ = std::fs::create_dir_all(folder());
                css::show_folder(&folder())
            }
            Some(_) => copied(ui.ctx, guide()),
            None => (),
        }
        let mine = self.themes.mine.clone();
        if !mine.is_empty() {
            ui.space(18.);
            act = self.theme_cards(ui, &mine, SMALL)
        }
        if let Some(worn) = mine.iter().find(|t| self.wears(t)) {
            faults(ui, worn)
        }
        let removed = self.themes.removed.clone();
        if !removed.is_empty() {
            ui.space(16.);
            Collapsing::new(tr("Removed|themes")).show(ui, |ui| {
                ui.spacing = 0.;
                let w = ui.available_width().min(TEXT);
                let label = tr("Put back");
                let wide = button_width(ui, label, 14., 51., 0.);
                for theme in &removed {
                    let a = row(ui, 46.);
                    text(ui, sub(a, 0., 0., w - wide - 12., 46.), &theme.name, 14.5, Weight::Medium, WHITE);
                    if pill(ui, ("restore", &theme.id), sub(a, w - wide, 5., wide, 36.), label, Some(Icon::Undo), false) {
                        act = Some((theme.clone(), Act::Restore))
                    }
                }
            })
        }
        act
    }
    /// What the listener changes without writing a theme. It goes with every theme.
    fn customize(&mut self, ui: &mut Ui) {
        section_title(ui, tr("Customize your theme"));
        ui.space(4.);
        let w = ui.available_width().min(TEXT);
        ui.vertical(w, |ui| {
            para(ui, tr("Pick a color for any part of the interface. Your colors lie over every theme until you reset them, or save them as a theme of their own."))
        });
        ui.space(14.);
        self.color_settings(ui);
        if !self.extra.colors.is_empty() {
            ui.space(14.);
            match buttons(ui, "colors", true, &[("Save as a theme", Icon::Palette), ("Reset colors", Icon::Undo)]) {
                Some(0) => self.ask_name(ui.ctx, Naming::Colors),
                Some(_) => {
                    self.extra.colors = Default::default();
                    css::set_colors(self.extra.colors);
                    self.save();
                    ui.ctx.request_repaint()
                }
                None => (),
            }
        }
        ui.space(18.);
        ui.vertical(w, |ui| {
            ui.spacing = 8.;
            self.theme_backdrop(ui);
            self.own_style(ui)
        })
    }
    /// A color for each kind of element.
    fn color_settings(&mut self, ui: &mut Ui) {
        let base = css::base_active();
        let spotify = css::spotify();
        let text = base.text.unwrap_or(GLASS_TEXT);
        let muted = base.muted.unwrap_or(GLASS_MUTED);
        let (active_buttons, _, active_button_text) = active_button(&base);
        let colors = &mut self.extra.colors;
        let mut list = [
            ("Accent", &mut colors.accent, base.accent.unwrap_or_else(css::cover)),
            ("Text", &mut colors.text, text),
            ("Muted text", &mut colors.muted, muted),
            ("Icons", &mut colors.icons, base.icon_color.unwrap_or(muted)),
            ("Background", &mut colors.background, base.bg_top.unwrap_or(if spotify { Color::BLACK } else { GLASS_GROUND.0 })),
            ("Panels and cards", &mut colors.panels, base.panel.or(base.surface_bg).unwrap_or(Color::hex(0x3a3a40))),
            ("Buttons", &mut colors.buttons, base.button_bg.unwrap_or(Color::hex(if spotify { 0x2a2a2a } else { 0x47474d }))),
            ("Button text", &mut colors.button_text, base.button_color.unwrap_or(text)),
            ("Active buttons", &mut colors.active_buttons, active_buttons),
            ("Active button text", &mut colors.active_button_text, active_button_text),
            ("Play button", &mut colors.play_button, base.play_bg.unwrap_or(if spotify { Color::hex(0x1ed760) } else { text })),
            ("Play icon", &mut colors.play_icon, base.play_color.or(base.ink).unwrap_or(GLASS_INK)),
        ];
        let mut changed = false;
        let cols = ((ui.available_width() + 10.) / 220.).floor().clamp(1., 4.) as usize;
        for (n, a) in cells(ui, list.len(), cols, vec2(10., 10.), 54.) {
            let (key, value, usual) = &mut list[n];
            changed |= color_cell(ui, a, key, value, *usual)
        }
        if changed {
            css::set_colors(self.extra.colors);
            self.save();
            ui.ctx.request_repaint();
        }
    }
    fn ask_name(&mut self, ctx: &mut Context, naming: Naming) {
        let name = match &naming {
            Naming::Rename(id) => self.themes.mine(id).map(|t| t.name.clone()).unwrap_or_default(),
            Naming::New => tr("My theme").to_owned(),
            Naming::Colors => tr("My colors").to_owned(),
        };
        self.popup(ctx, menus::Menu::ThemeName(naming, name))
    }
    fn look_at_themes(&mut self, ctx: &mut Context) {
        self.themes.refresh(ctx.time);
        if self.themes.load == Load::Running {
            ctx.request_repaint_after(Duration::from_millis(100))
        }
    }
    /// What lies behind the glass: the cover of the song, or the background of the theme.
    fn backdrop_choice(&mut self, ui: &mut Ui, b: Rect) {
        let mut choice = self.extra.theme_background as usize;
        let labels = [tr("From the music"), tr("From the theme")];
        if ui.in_rect("theme-backdrop", b, |ui| ui.add(Segmented::new(&mut choice, &labels).width(b.width()))).changed() {
            self.extra.theme_background = choice == 1;
            css::set_backdrop(choice == 1, true);
            self.save();
            ui.ctx.request_repaint()
        }
    }
    /// The same as a line of the settings.
    fn theme_backdrop(&mut self, ui: &mut Ui) {
        if css::skin() == Skin::Glass {
            let size = (ui.available_width() * 0.47).clamp(190., 266.);
            let b = setting_row(ui, tr("Background of the window"), size);
            self.backdrop_choice(ui, b)
        }
    }
    /// The app in a theme, with the song that plays.
    fn theme_window(&mut self, ui: &mut Ui, a: Rect, colors: CustomTheme, skin: Skin) {
        let song = self.audio.now_playing.as_ref().map(|t| (t.art.clone(), t.color)).filter(|s| !s.0.sources.is_empty());
        let shelf: Vec<ImageSet> = self.library().iter().map(|i| &i.art).filter(|a| !a.sources.is_empty()).take(5).cloned().collect();
        let song = song.or_else(|| shelf.last().map(|a| (a.clone(), None)));
        let color = song.as_ref().and_then(|(art, color)| color.or_else(|| self.art.color(art))).unwrap_or(CALM);
        let scene = Scene {
            wall: self.art.wall(),
            color: glow_color(color),
            art: &mut |ui, b, corner, n| {
                let art = if n == 0 { song.as_ref().map(|s| &s.0) } else { shelf.get(n - 1) };
                match art {
                    Some(art) => self.photo_of(ui, b, corner, art, false, |ui| ui.painter().fill(b, corner, Color::white(0.14))),
                    None => ui.painter().fill(b, corner, Color::white(0.14)),
                }
            },
        };
        window(ui, a, colors, skin, scene)
    }
    /// Themes as windows next to each other that are at least `least` wide. On a phone the chosen one is
    /// large, and the others are lines.
    fn theme_cards(&mut self, ui: &mut Ui, themes: &[Rc<Theme>], least: f32) -> Option<(Rc<Theme>, Act)> {
        let w = ui.available_width();
        let tall = |w: f32| ((w - 8.) * SHAPE).round() + 4. + 62.;
        let mut act = None;
        if w < 560. {
            for (n, theme) in themes.iter().enumerate() {
                let large = self.wears(theme);
                if n > 0 {
                    ui.space(10.)
                }
                let a = row(ui, if large { tall(w) } else { 76. });
                if let Some(what) = self.theme_card(ui, a, theme, large).filter(|_| a.intersects(&ui.clip)) {
                    act = Some((theme.clone(), what))
                }
            }
            return act;
        }
        let gap = if least < CARD { 20. } else { 24. };
        let cols = ((w + gap) / (least + gap)).floor().max(2.) as usize;
        let cell = (w + gap) / cols as f32 - gap;
        for (n, a) in cells(ui, themes.len(), cols, vec2(gap, 16.), tall(cell)) {
            if let Some(what) = self.theme_card(ui, a, &themes[n], true) {
                act = Some((themes[n].clone(), what))
            }
        }
        act
    }
    /// What can be done with a theme of the folder, as a menu. A line after a gap starts a new group.
    pub fn theme_tools(&self, id: &str) -> Vec<(&'static str, Icon, Act, bool)> {
        let Some(theme) = self.themes.mine(id) else { return Vec::new() };
        let state = self.themes.state(theme, self.wears(theme));
        let mut tools = vec![if state.on { ("Take off", Icon::Close, Act::Leave, false) } else { ("Use theme", Icon::Check, Act::Use, false) }];
        if state.old {
            tools.push(("Update", Icon::Download, Act::Update, false))
        }
        if HAS_FILES {
            tools.push(("Edit theme", Icon::Sliders, Act::Edit, true))
        }
        tools.push(("Rename", Icon::Pencil, Act::Rename, !HAS_FILES));
        tools.push(("Duplicate", Icon::Copy, Act::Copy, false));
        if HAS_FILES {
            tools.push(("Show in folder", Icon::Folder, Act::Show, false))
        }
        tools.push(("About this theme", Icon::TrackDetails, Act::Open, true));
        if state.own {
            tools.push(("Suggest for everyone", Icon::Share, Act::Share, false))
        }
        tools.push(("Remove theme", Icon::Trash, Act::Remove, true));
        tools
    }
    pub fn theme_tool(&mut self, ctx: &mut Context, id: &str, act: Act) {
        if let Some(theme) = self.themes.mine(id).cloned() {
            self.theme_act(ctx, &theme, act)
        }
    }
    fn theme_act(&mut self, ctx: &mut Context, theme: &Theme, act: Act) {
        match act {
            Act::Open => self.go(Route::Theme(theme.id.clone())),
            Act::Use => {
                if self.themes.state(theme, false).here || self.keep_theme(ctx, theme) {
                    self.use_theme(ctx, theme)
                }
            }
            Act::Leave => self.leave_theme(ctx, &theme.id),
            Act::Update => {
                if let Some(new) = self.themes.shared(&theme.id).cloned() {
                    if self.keep_theme(ctx, &new) && self.wears(&new) {
                        self.use_theme(ctx, &new)
                    }
                }
            }
            Act::Edit => css::open_file(&file(&theme.id)),
            Act::Rename => self.ask_name(ctx, Naming::Rename(theme.id.clone())),
            Act::Copy => self.copy_theme(ctx, theme),
            Act::Show => css::show_folder(&file(&theme.id)),
            Act::Share => self.share_theme(ctx, theme),
            Act::Remove => {
                if self.wears(theme) {
                    self.leave_theme(ctx, &theme.id)
                }
                match self.put_away(&theme.id) {
                    Ok(()) => ctx.toast(Some(Icon::Trash), &tf("“{name}” was removed", &[("name", &theme.name)])),
                    Err(_) => self.no_room(ctx),
                }
            }
            Act::Restore => self.restore_theme(ctx, theme),
        }
    }
    /// A theme as the app in a small window, with its name. A press puts it on. The right button and
    /// the dots lead to what else can be done: a menu for a file of the listener's, a page for others.
    fn theme_card(&mut self, ui: &mut Ui, a: Rect, theme: &Theme, large: bool) -> Option<Act> {
        let (state, facts) = (self.themes.state(theme, self.wears(theme)), self.themes.facts(theme));
        let skin = theme.base.unwrap_or(self.extra.skin.unwrap_or_default());
        let mine = state.here && !state.fixed;
        let (r, h) = hit_line(ui, ("theme", &theme.id), a, theme.title());
        if let Some(node) = ui.ctx.access_edit(r.id) {
            node.role = rust_glass::accessibility::Role::RadioButton;
            node.toggled(state.on);
        }
        let press_does = match state {
            State { on: true, .. } if mine => Act::Leave,
            State { on: true, .. } | State { ahead: true, .. } => Act::Open,
            _ => Act::Use,
        };
        let mut act = r.clicked().then_some(press_does);
        let mut more = r.secondary_clicked;
        let t = ui.ctx.animate_bool(r.id.with("on"), state.on, Tuning::SNAP).clamp(0., 1.);
        let down = press(ui, &r);
        let opacity = ui.opacity;
        if state.ahead {
            ui.opacity *= 0.45
        }
        let pic = if large {
            sub(a, 4., 4., a.width() - 8., ((a.width() - 8.) * SHAPE).round())
        } else {
            ui.painter().fill(a, 12., Color::white(0.055 + 0.04 * h));
            sub(a, 10., 8., 96., 60.)
        };
        let shown = pic.shrink(1.5 * down);
        // The gallery has pictures of what other people made.
        match facts.pictures.first().filter(|_| !state.own && !state.fixed) {
            Some(url) => {
                let corner = window_corner(shown.width());
                self.photo(ui, shown, corner, url, false, |ui| ui.painter().fill(shown, corner, Color::white(0.06)));
                ui.painter().stroke(shown, corner, 1., Color::white(0.11))
            }
            None => self.theme_window(ui, shown, theme.colors, skin),
        }
        if large {
            ring(ui, shown, t, h)
        }
        let line = if large { sub(a, 6., pic.height() + 17., a.width() - 12., 42.) } else { sub(a, 118., 17., a.width() - 130., 42.) };
        let dots = sub(line, line.width() - 32., 5., 32., 32.);
        let words = if mine {
            // Its menu is always in sight.
            more |= icon(ui, ("more", &theme.id), dots, Icon::Ellipsis, &format!("{}: {}", tr("More options"), theme.title()), false);
            line.width() - 40.
        } else {
            tick(ui, vec2(line.right() - 11., line.center().y), t);
            // The way to its page. Where fingers press there is no pointer to bring it.
            let near = self.over(ui, a) || ui.ctx.shows_focus(r.id) || ui.ctx.shows_focus(ui.make_id(("more", &theme.id)));
            let near = near && !phone::touch() || state.on && phone::touch();
            let near = ui.ctx.animate_bool(ui.make_id(("near", &theme.id)), near, Tuning::SNAP).clamp(0., 1.);
            if near > 0.01 {
                let old = ui.opacity;
                ui.opacity *= near;
                more |= icon(ui, ("more", &theme.id), dots.translate(vec2(-26., 0.)), Icon::Ellipsis, tr("About this theme"), false);
                ui.opacity = old
            }
            line.width() - if large { 66. } else { 28. }
        };
        if more && mine {
            self.popup(ui.ctx, menus::Menu::ThemeFile(theme.id.clone()))
        } else if more {
            act = Some(Act::Open)
        }
        text(ui, sub(line, 0., 0., words, 21.), theme.title(), 15.5, Weight::Bold, WHITE);
        let below = sub(line, 0., 21., words, 20.);
        let wrong = if mine { fault(theme) } else { None };
        if let Some(what) = wrong {
            ui.painter().icon(vec2(below.left() + 7., below.center().y), 14., Icon::Warning, Color::ORANGE);
            text(ui, sub(below, 19., 0., words - 19., 20.), &what, 13., Weight::Regular, MUTED)
        } else if state.fixed {
            text(ui, below, skin::note(skin), 13., Weight::Regular, MUTED)
        } else if mine {
            let s = match theme.base {
                _ if state.on => tr("In use").to_owned(),
                _ if state.old => tr("There is a newer version").to_owned(),
                Some(base) => tf("For {look}", &[("look", Skin::ALL.iter().find(|s| s.0 == base).map_or("", |s| tr(s.1)))]),
                None => tr("Goes with every look").to_owned(),
            };
            text(ui, below, &s, 13., if state.on { Weight::Semibold } else { Weight::Regular }, muted_color().lerp(accent_color(), t))
        } else {
            self.theme_author(ui, below, theme, state, &facts, 13.);
        }
        ui.opacity = opacity;
        act
    }
    /// Who made a theme, in one line. Returns how wide that is.
    fn theme_author(&mut self, ui: &mut Ui, a: Rect, theme: &Theme, state: State, facts: &Facts, size: f32) -> f32 {
        let other = if state.ahead {
            Some(tf("Needs Fourify {version}", &[("version", &theme.needs)]))
        } else if theme.is_unsigned() {
            Some(tr("Your own theme").to_owned())
        } else {
            None
        };
        if let Some(s) = other {
            text(ui, a, &s, size, Weight::Regular, MUTED);
            return ui.ctx.measure(&s, size, Weight::Regular).x.min(a.width());
        }
        let by = tr("By|theme");
        let mut x = ui.ctx.measure(by, size, Weight::Regular).x + 6.;
        text(ui, sub(a, 0., 0., x, a.height()), by, size, Weight::Regular, MUTED);
        if !facts.avatar.is_empty() {
            let side = (size + 4.5).round();
            self.cover(ui, sub(a, x, ((a.height() - side) * 0.5).round(), side, side), &photo_of(facts), true, Icon::User);
            x += side + 6.
        }
        text(ui, sub(a, x, 0., a.width() - x, a.height()), &theme.author, size, Weight::Medium, muted_color().lerp(text_color(), 0.5));
        (x + ui.ctx.measure(&theme.author, size, Weight::Medium).x).min(a.width())
    }
    /// One theme: the app in it, and next to that who made it, what can be done with it and its days.
    pub fn theme_page(&mut self, ui: &mut Ui, id: &str) {
        self.look_at_themes(ui.ctx);
        ui.spacing = 0.;
        let Some(theme) = self.themes.find(id).cloned() else {
            // The gallery may still be on its way after a start.
            if self.themes.load == Load::Running {
                let a = row(ui, 200.);
                return spinner(ui, a.center(), 1.);
            }
            if crate::ui_kit::state(ui, Icon::Palette, tr("This theme is no longer there"), "", Some((tr("Themes"), Icon::Palette))) {
                self.go(Route::Themes)
            }
            return;
        };
        let (state, facts) = (self.themes.state(&theme, self.wears(&theme)), self.themes.facts(&theme));
        let (a, full) = (ui.available(), ui.available_width());
        if full < 840. {
            self.theme_name(ui, &theme, state, &facts);
            ui.space(14.);
            self.theme_pictures(ui, &theme, &facts, state.own);
            ui.space(18.);
            let w = full.min(TEXT);
            ui.vertical(w, |ui| {
                ui.spacing = 0.;
                self.theme_words(ui, &theme, state, &facts)
            });
            return ui.space(12.);
        }
        let most = (ui.ctx.screen.height() * 0.62).max(260.) / SHAPE;
        let w = ((full - 44.) * 0.6).min(most).round();
        ui.space(8.);
        let a = a.translate(vec2(0., 8.));
        let (_, left) = ui.in_rect_sized("pictures", sub(a, 0., 0., w, a.height()), |ui| {
            ui.spacing = 0.;
            self.theme_pictures(ui, &theme, &facts, state.own)
        });
        let words = (full - w - 44.).min(460.);
        let (_, right) = ui.in_rect_sized("words", sub(a, w + 44., 0., words, a.height()), |ui| {
            ui.spacing = 0.;
            self.theme_name(ui, &theme, state, &facts);
            ui.space(16.);
            self.theme_words(ui, &theme, state, &facts)
        });
        row(ui, left.y.max(right.y) + 12.);
    }
    /// The name of a theme, and its author with a way to their page on GitHub.
    fn theme_name(&mut self, ui: &mut Ui, theme: &Theme, state: State, facts: &Facts) {
        let w = ui.available_width();
        let size = fit_title(ui, theme.title(), w, &[34., 29., 24.]);
        let a = row(ui, (size * 1.26).round());
        mark_heading(ui, a, theme.title());
        text(ui, a, theme.title(), size, Weight::Bold, WHITE);
        ui.space(8.);
        let a = row(ui, 30.);
        if theme.is_unsigned() {
            return text(ui, a, tr("Your own theme"), 14.5, Weight::Regular, MUTED);
        }
        let known = !facts.avatar.is_empty();
        let x = if known { 40. } else { 0. };
        let name = ui.ctx.measure(&theme.author, 14.5, Weight::Semibold).x + 2.;
        let name = name.min(a.width() - x - if state.fixed { 120. } else { 0. });
        let mut h = 0.;
        if known {
            let (r, over) = hit_line(ui, "author", sub(a, 0., 0., x + name, 30.), &theme.author);
            h = over;
            self.cover(ui, sub(a, 0., 0., 30., 30.), &photo_of(facts), true, Icon::User);
            if r.clicked() {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(format!("https://github.com/{}", theme.author)))
            }
        }
        text(ui, sub(a, x, 0., name, 30.), &theme.author, 14.5, Weight::Semibold, text_color().lerp(accent_color(), h));
        if state.fixed {
            official_mark(ui, a.min + vec2(x + name + 12., 3.))
        }
    }
    /// What a theme is like, its buttons, and what else there is to know about it.
    fn theme_words(&mut self, ui: &mut Ui, theme: &Theme, state: State, facts: &Facts) {
        if !theme.about.is_empty() {
            para(ui, &theme.about);
            ui.space(18.)
        }
        if state.on {
            let a = row(ui, 26.);
            tick(ui, vec2(a.left() + 11., a.center().y), 1.);
            text(ui, sub(a, 32., 0., a.width() - 32., 26.), tr("In use"), 14.5, Weight::Semibold, WHITE);
            ui.space(16.)
        }
        let mut tools: Vec<(&'static str, Icon, Act)> = Vec::new();
        if !state.on && !state.ahead {
            tools.push(("Use theme", Icon::Check, Act::Use))
        }
        if state.old {
            tools.push(("Update", Icon::Download, Act::Update))
        }
        if state.own {
            tools.push(("Suggest for everyone", Icon::Share, Act::Share));
        }
        if state.here && !state.fixed {
            if HAS_FILES {
                tools.push(("Edit theme", Icon::Sliders, Act::Edit))
            }
            tools.push(("Remove theme", Icon::Trash, Act::Remove))
        }
        let labels: Vec<_> = tools.iter().map(|(label, i, _)| (*label, *i)).collect();
        if !labels.is_empty() {
            if let Some(n) = buttons(ui, "theme", !state.on && !state.ahead, &labels) {
                let act = tools[n].2;
                self.theme_act(ui.ctx, theme, act);
                if state.own && matches!(act, Act::Remove) {
                    self.go(Route::Themes)
                }
            }
            ui.space(18.)
        }
        if state.own {
            faults(ui, theme);
            ui.space(12.)
        }
        // A background of the theme is only seen when it is wanted.
        if state.on && theme.colors.has_custom_bg() && css::skin() == Skin::Glass {
            self.theme_backdrop(ui);
            ui.space(14.)
        }
        let mut lines: Vec<(&str, String)> = vec![(tr("Created|theme"), pages::day(&facts.created, true))];
        if facts.changed != facts.created {
            lines.push((tr("Changed|theme"), pages::day(&facts.changed, true)))
        }
        lines.push((tr("Version|theme"), theme.version.clone()));
        if state.ahead {
            lines.push(("Fourify", theme.needs.clone()))
        }

        lines.retain(|(_, s)| !s.is_empty());
        for (n, (what, s)) in lines.iter().enumerate() {
            let a = row(ui, 38.);
            if n > 0 {
                ui.painter().fill(sub(a, 0., 0., a.width(), 1.), 0., Color::white(0.08))
            }
            text(ui, sub(a, 0., 0., a.width() * 0.5, 38.), what, 14., Weight::Regular, MUTED);
            right(ui, sub(a, a.width() * 0.5, 0., a.width() * 0.5, 38.), s, 14., Weight::Medium, WHITE)
        }
    }
    /// One picture large, and all of them in a line below it.
    fn theme_pictures(&mut self, ui: &mut Ui, theme: &Theme, facts: &Facts, own: bool) {
        let all: &[String] = if own { &[] } else { &facts.pictures };
        let full = ui.available_width();
        if all.is_empty() {
            let w = full.min(640.);
            let a = row(ui, (w * SHAPE).round());
            let skin = theme.base.or(self.extra.skin).unwrap_or_default();
            return self.theme_window(ui, sub(a, 0., 0., w, a.height()), theme.colors, skin);
        }
        if self.themes.view.0 != theme.id {
            self.themes.view = (theme.id.clone(), 0, 0, f64::NEG_INFINITY)
        }
        let (at, before, since) = (self.themes.view.1.min(all.len() - 1), self.themes.view.2.min(all.len() - 1), self.themes.view.3);
        let w = full.min((ui.ctx.screen.height() * 0.6).max(220.) / SHAPE);
        let a = row(ui, w * SHAPE);
        let a = sub(a, 0., 0., w, a.height());
        let (r, _) = hit(ui, "picture", a, tr("Next picture"));
        let t = if ui.ctx.theme.reduce_motion { 1. } else { ((ui.ctx.time - since) * 5.).clamp(0., 1.) as f32 };
        let opacity = ui.opacity;
        if t < 1. {
            self.photo(ui, a, 14., &all[before], true, |_| ());
            ui.ctx.request_repaint()
        }
        ui.opacity = opacity * t;
        self.photo(ui, a, 14., &all[at], true, |ui| ui.painter().fill(a, 14., Color::white(0.06)));
        ui.opacity = opacity;
        ui.painter().stroke(a, 14., 1., Color::white(0.11));
        let mut to = r.clicked().then_some((at + 1) % all.len());
        ui.space(12.);
        let gap = 10.;
        let small = ((w + gap) / all.len() as f32 - gap).min(150.);
        let line = row(ui, small * SHAPE);
        for (n, url) in all.iter().enumerate() {
            let b = sub(line, n as f32 * (small + gap), 0., small, line.height());
            let (r, h) = hit(ui, ("small", n), b, &format!("{} {}", tr("Picture"), n + 1));
            let t = ui.ctx.animate_bool(r.id.with("on"), n == at, Tuning::SNAP).clamp(0., 1.);
            self.photo(ui, b, 6., url, false, |ui| ui.painter().fill(b, 6., Color::white(0.06)));
            let mut p = ui.painter();
            p.fill(b, 6., Color::black(0.4 * (1. - t) * (1. - h)));
            p.stroke(b.expand(2.5), 8.5, 2., text_color().fade(t));
            drop(p);
            if r.clicked() {
                to = Some(n)
            }
        }
        if let Some(n) = to.filter(|n| *n != at) {
            self.themes.view = (theme.id.clone(), n, at, ui.ctx.time)
        }
    }
    /// The style sheet that lies over every theme.
    fn own_style(&mut self, ui: &mut Ui) {
        if switch_row(ui, tr("Custom CSS (hot-reload)"), self.extra.custom_css) {
            self.extra.custom_css ^= true;
            self.save();
        }
        if self.extra.custom_css {
            let css_path = css::default_css_path();
            para(ui, tr("For small changes of your own. While it is on, this file lies over every theme, so a theme can look different from how it was made."));
            para(ui, &tf("CSS file: {path}", &[("path", &css_path.display().to_string())]));
            match buttons(ui, "own-style", false, &[("Open file", Icon::Pencil), ("Open folder", Icon::Folder), ("Copy guide for an AI", Icon::Sparkles)]) {
                Some(0) => css::open_file(&css_path),
                Some(1) => css::open_folder(&css_path),
                Some(_) => copied(ui.ctx, style_guide()),
                None => (),
            }
        }
    }
}
/// One of the colors on the page of the themes: the color itself, what it is for, and at the end the
/// way back to the usual one.
fn color_cell(ui: &mut Ui, a: Rect, key: &'static str, value: &mut Option<u32>, usual: Color) -> bool {
    let theme = css::active();
    ui.painter().fill(a, 13., theme.surface_bg.unwrap_or(Color::white(0.044)).fade(theme.surface_opacity.unwrap_or(1.)));
    let (set, before) = (value.is_some(), *value);
    let mut color = value.map_or(usual, Color::hex);
    if ui.in_rect(("color-pick", key), sub(a, 11., 12., 46., 30.), |ui| ui.add(ColorPicker::new(&mut color))).changed() {
        *value = Some(color.to_hex() & 0xffffff)
    }
    let w = a.width() - 68. - if set { 40. } else { 10. };
    let name = tr(key);
    // A long name in a narrow cell gets smaller, not shorter.
    let size = fit_title(ui, name, w, &[14., 13., 12.]);
    text(ui, sub(a, 68., 8., w, 20.), name, size, Weight::Medium, text_color());
    let below = value.map_or_else(|| tr("Default").to_string(), |v| format!("#{v:06X}"));
    text(ui, sub(a, 68., 27., w, 18.), &below, 12., Weight::Regular, muted_color());
    if set && icon(ui, ("color-reset", key), sub(a, a.width() - 37., 13., 28., 28.), Icon::Undo, &format!("{}: {name}", tr("Reset")), false) {
        *value = None
    }
    *value != before
}
fn copied(ctx: &mut Context, guide: String) {
    ctx.copy_text(guide);
    ctx.toast(Some(Icon::Copy), tr("Guide copied, paste it into your assistant"))
}
fn photo_of(facts: &Facts) -> ImageSet {
    ImageSet { sources: vec![ImageSource { url: facts.avatar.clone(), width: None, height: None }] }
}
/// Marks what comes from the makers of Fourify, beside a name.
fn official_mark(ui: &mut Ui, at: Vec2) {
    let s = tr("Official");
    let a = rect(at.x, at.y, ui.ctx.measure(s, 12., Weight::Semibold).x + 34., 24.);
    ui.painter().fill(a, Corner::Capsule, Color::white(0.1));
    ui.painter().icon(vec2(a.left() + 15., a.center().y), 14., Icon::VerifiedBadge, accent_color());
    text(ui, sub(a, 25., 0., a.width() - 30., 24.), s, 12., Weight::Semibold, WHITE)
}
/// What is wrong with a theme in a few words, for its card.
fn fault(theme: &Theme) -> Option<String> {
    let lost = css::unknown(&theme.css).len();
    if lost > 0 {
        return Some(i18n::tn("{count} line without effect", "{count} lines without effect", lost as u64));
    }
    let pale = theme.pale();
    pale.first().map(|(what, ..)| tf("Hard to read: {what}", &[("what", tr(what))]))
}
/// What is wrong with a theme, and which of its colors are hard to read.
fn faults(ui: &mut Ui, theme: &Theme) {
    let lost = css::unknown(&theme.css);
    if !lost.is_empty() {
        ui.space(8.);
        let some = lost.iter().take(4).map(|s| s.chars().take(60).collect::<String>()).collect::<Vec<_>>().join("; ");
        warn(ui, &tf("Without effect in “{name}”: {lines}", &[("name", &theme.name), ("lines", &some)]))
    }
    let pale = theme.pale();
    if !pale.is_empty() {
        ui.space(8.);
        let what = pale.iter().map(|(what, ..)| tr(what)).collect::<Vec<_>>().join(", ");
        warn(ui, &tf("Hard to read in “{name}”: {what}", &[("name", &theme.name), ("what", &what)]))
    }
}
fn warn(ui: &mut Ui, s: &str) {
    let l = ui.layout_text(s, &TextStyle::new(14.).wrap(ui.available_width() - 26.));
    let a = row(ui, l.size.y.max(20.));
    ui.painter().icon(vec2(a.left() + 8., a.top() + 10.), 16., Icon::Warning, Color::ORANGE);
    ui.painter().text(vec2(a.left() + 26., a.top()), &l, text_color())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelf() -> Vec<Rc<Theme>> {
        gallery(&shelf_of_the_repository()).expect("a gallery")
    }

    #[test]
    fn every_shared_theme_is_fit_for_the_gallery() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        let files = std::fs::read_dir(folder).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "css")).count();
        let all = shelf();
        assert_eq!(all.len(), files, "file names have 2 to 40 small letters, digits and hyphens");
        let mut names = HashSet::new();
        let mut wrong = Vec::new();
        for t in &all {
            let colors = t.colors;
            let mut say = |what: String| wrong.push(format!("themes/{}.css: {what}", t.id));
            if !t.css.contains("@name") || !names.insert(t.name.to_lowercase()) {
                say("needs an @name that no other theme has".into())
            }
            for (key, value) in [("@author", &t.author), ("@description", &t.about)] {
                if value.is_empty() || value == "me" {
                    say(format!("needs an {key}"))
                }
            }
            let name = |c: char| c.is_ascii_alphanumeric() || c == '-';
            if t.author.len() > 39 || !t.author.chars().all(name) {
                say(format!("@author is a user name on GitHub, which {:?} is not", t.author))
            }
            let numbers: Vec<_> = t.version.split('.').collect();
            if numbers.len() != 3 || numbers.iter().any(|n| n.parse::<u32>().is_err()) {
                say("needs an @version such as 1.0.0".into())
            }
            if !t.fits() {
                say(format!("@needs {} is newer than this Fourify", t.needs))
            }
            if t.css.len() > 16 << 10 {
                say("is larger than 16 KB".into())
            }
            if t.css.contains("url(") || t.css.contains("@import") {
                say("may not load anything".into())
            }
            for line in css::unknown(&t.css) {
                say(format!("has no effect: {line}"))
            }
            if t.css.contains("@base") != t.base.is_some() {
                say("@base is glass, island or spotify".into())
            }

            if [colors.bg_top, colors.bg_bottom].into_iter().flatten().any(|c| luminance(c) > 0.12 || c.a < 1.) {
                say("needs a dark background without transparency".into())
            }
            for (what, ratio, need) in t.pale() {
                say(format!("{what} is hard to read, {ratio:.1}:1 instead of {need}:1"))
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }
    /// Their files are what a new theme starts from, so the numbers have to be true.
    #[test]
    fn the_official_themes_say_what_the_app_does() {
        for (id, skin, css) in OFFICIAL {
            let (t, usual) = (Theme::read(id, css), Look::usual(skin));
            let c = t.colors;
            assert!(t.base == Some(skin) && css::ThemeColors::of(&c).is_empty() && is_id(id) && official(skin) == id);
            let says = [c.radius, c.gap, c.library_width, c.row_height, c.cover_size, c.cover_space].map(Option::unwrap);
            assert_eq!(says, [usual.radius, usual.gap, usual.side, usual.row, usual.card, usual.space], "{id}");
            if skin == Skin::Glass {
                assert_eq!((c.blur, c.glass_tint, c.refraction, c.edge_light), (Some(usual.blur), Some(usual.tint), Some(1.), Some(1.)));
            }
            assert_eq!(Skin::ALL.iter().find(|s| s.0 == skin).unwrap().1, t.name);
        }
        let listed = Themes::default().official;
        assert!(listed.len() == Skin::ALL.len() && listed.iter().all(|t| !t.author.is_empty() && !t.about.is_empty()));
    }
    #[test]
    fn a_size_that_goes_too_far_is_cut() {
        let far = Theme::read("x", ":root { --radius: 90px; --gap: 0; --row-height: 40px }");
        assert_eq!((far.colors.radius, far.colors.gap, far.colors.row_height), (Some(42.), Some(4.), Some(40.)));
        assert_eq!(css::unknown(&far.css).len(), 2, "and its author hears about it");
        assert_eq!(fault(&far).as_deref(), Some("2 lines without effect"));
        let pale = Theme::read("x", ":root { --bg-color: #101010; --text: #333333 }");
        assert!(fault(&pale).unwrap().starts_with("Hard to read: "));
    }
    /// The folder of an older version, with a color theme on that came with Fourify or that the listener
    /// wrote.
    #[test]
    fn an_older_folder_is_put_in_order() {
        let data = std::env::temp_dir().join(format!("rustify-settle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let folder = data.join("themes");
        std::fs::create_dir_all(&folder).unwrap();
        let nord = r#"/**
 * @name Nord
 * @author onlyfourhundredthree
 * @description Cold blues of the far north, after the Nord palette. Calm and clear.
 * @version 1.0.0
 */
:root {
  --bg-top: #2e3440;
  --bg-bottom: #242933;
  --bg-glow: rgba(136, 192, 208, 0.16);

  --accent: #88c0d0;
  --text: #eceff4;
  --muted: #b8c2d3;
  --faint: #8b97ab;
  --ink: #2e3440;

  --surface-bg: rgba(76, 86, 106, 0.45);
  --surface-border: rgba(216, 222, 233, 0.08);

  --button-active-bg: #88c0d0;
  --button-active-color: #2e3440;
  --play-bg: #88c0d0;
  --play-color: #2e3440;
}
"#;
        let write = |name: &str, css: &str| std::fs::write(folder.join(name), css).unwrap();
        write("nord.css", nord);
        // The listener has changed these two, or made one of their own with such a name.
        write("dracula.css", &nord.replace("#88c0d0", "#ff79c6"));
        write("ember.css", ":root { --accent: #ff8800 }");
        write("mine.css", "/**\n * @name Mine\n * @base glass\n * @colors nord\n */\n:root { --radius: 4px; --accent: #ff0000 }\n");
        std::fs::write(data.join("custom.css"), ":root { --text: #eeeeee }").unwrap();
        let old = || Extras { theme: Some("nord".into()), theme_background: true, ..Default::default() };
        // It is done before the window opens and once more with the settings of the listener.
        let mut results = Vec::new();
        for _ in 0..2 {
            let mut extra = old();
            settle_in(&data, &mut extra);
            assert!(extra.theme.is_none() && extra.custom.is_none());
            results.push(extra.colors)
        }
        assert_eq!(results[0], results[1]);
        assert_eq!((results[0].accent, results[0].background, results[0].panels), (Some(0x88c0d0), Some(0x2e3440), Some(0x3c4353)));
        assert!(folder.join("removed/colors/nord.css").is_file() && !folder.join("nord.css").exists());
        assert!(folder.join("custom.css").is_file() && !data.join("custom.css").exists());
        assert_eq!(files(&folder).iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["dracula", "ember", "mine"], "what is changed stays, and one's own style is no theme");
        let mine = Theme::read("mine", &std::fs::read_to_string(folder.join("mine.css")).unwrap());
        assert_eq!((mine.base, mine.colors.radius, mine.colors.accent, mine.colors.bg_top), (Some(Skin::Glass), Some(4.), Some(Color::hex(0xff0000)), Some(Color::hex(0x2e3440))));
        assert!(!mine.css.contains("@colors") && css::unknown(&mine.css).is_empty(), "{}", mine.css);
        // One that the listener wrote is a theme now. What was chosen for an element stays.
        let mut extra = Extras { theme: Some("mine".into()), ..Default::default() };
        settle_in(&data, &mut extra);
        assert!(extra.custom.as_deref() == Some("mine") && extra.colors.is_empty());
        let mut extra = Extras { theme_background: false, colors: css::ThemeColors { accent: Some(1), ..Default::default() }, ..old() };
        settle_in(&data, &mut extra);
        assert_eq!((extra.colors.accent, extra.colors.background, extra.colors.panels), (Some(1), None, Some(0x3c4353)));
        // An older gallery still has them, and a new one may have another of that name.
        let mut all = Themes::default();
        all.fill(["nord", "dracula"].map(|id| Rc::new(Theme::read(id, nord))).to_vec());
        assert_eq!(all.others().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["dracula"]);
        let _ = std::fs::remove_dir_all(&data);
    }
    /// Assistants and people only know what the guide says.
    #[test]
    fn the_guide_names_every_variable_and_no_other() {
        let is_name = |c: char| c.is_ascii_lowercase() || c == '-';
        let names = |s: &str| -> Vec<String> { s.split("--").skip(1).map(|r| format!("--{}", r.split(|c| !is_name(c)).next().unwrap())).filter(|n| n.len() > 3).collect() };
        // Commands have options that look the same.
        let text: String = GUIDE.lines().filter(|l| !l.starts_with("git ") && !l.starts_with("gh ")).collect::<Vec<_>>().join("\n");
        let known: HashSet<String> = names(&text).into_iter().collect();
        let source = include_str!("css.rs");
        let arms = source.lines().map(str::trim).filter(|l| l.starts_with("\"--") && l.ends_with("=> {"));
        let mut count = 0;
        for arm in arms {
            assert!(names(arm).iter().any(|n| known.contains(n)), "the guide says nothing about {arm}");
            count += 1
        }
        assert!(count > 25, "the arms of apply_var are not where they were");
        for (name, _, least, most) in css::SIZES {
            assert!(text.contains(&format!("| `{name}` | {least} to {most}")), "the guide says something else about {name}")
        }
        for name in known.iter().filter(|n| *n != "--pink") {
            let works = ["#123456", "0.5", "12px", "40px", "250px"].iter().any(|v| css::parse_css_with_stats(&format!(":root {{ {name}: {v} }}")).1 > 0);
            assert!(works, "{name} is in the guide and has no effect")
        }
        for (n, (id, name)) in [("night-drive", "Night Drive"), ("neon-rain", "Neon Rain")].into_iter().enumerate() {
            let theme = Theme::read(id, example(n));
            assert!(css::unknown(&theme.css).is_empty() && theme.pale().is_empty(), "{:?}", theme.pale());
            assert_eq!((theme.name.as_str(), theme.version.as_str(), theme.base.is_some()), (name, "1.0.0", n == 0));
        }
        // The short one has the same tables, and no steps that lead to GitHub.
        let short = style_guide();
        assert!(short.contains("| `--accent` |") && short.contains("| `--radius` |") && short.contains("custom.css") && !short.contains("gh pr create"));
        assert!(guide().contains("gh pr create"));
    }
    #[test]
    fn a_new_theme_begins_with_what_is_shown() {
        let glass = Theme::read("liquid-glass", OFFICIAL[0].2);
        let read = |css: &str| Theme::read("my-theme", css);
        let plain = read(&copy_of(Some(&glass), "Mine */ all", Default::default()));
        assert_eq!((plain.base, plain.colors, plain.author.as_str(), plain.name.as_str()), (glass.base, glass.colors, "me", "Mine  all"));
        // The colors of the elements are over it, as they were on the window.
        let all = css::ThemeColors { background: Some(0x101820), buttons: Some(0x203040), play_icon: Some(0x05060a), text: Some(0xf0f0f0), ..Default::default() };
        // A file has colors in whole steps, and the one under the pointer is between two of them.
        let written = |mut t: CustomTheme| {
            t.button_hover_bg = t.button_hover_bg.map(|c| Color::hex(c.to_hex() & 0xffffff));
            t
        };
        let own = read(&copy_of(Some(&glass), "Mine", all));
        assert_eq!(own.colors, written(all.to_theme().over(glass.colors)));
        assert!(css::unknown(&own.css).is_empty() && own.css.matches("@name").count() == 1, "{}", own.css);
        let colors = read(&copy_of(None, "Mine", all));
        assert_eq!((colors.base, colors.colors), (None, written(all.to_theme())), "they go with every version");
        assert_eq!(css::ThemeColors::of(&colors.colors), all);
    }
    #[test]
    fn a_theme_gets_another_name() {
        let css = "/**\n * @name Old\n * @author me\n */\n:root { --gap: 9px }\n";
        assert_eq!(renamed(css, " New one "), css.replace("Old", "New one"));
        assert_eq!(renamed("/** @name Old */\n:root{}", "New"), "/** @name New */\n:root{}");
        let bare = renamed(":root { --gap: 9px }", "New");
        let theme = Theme::read("x", &bare);
        assert_eq!((theme.name.as_str(), theme.colors.gap), ("New", Some(9.)));
        assert_eq!(Theme::read("x", &renamed(&bare, "Newer")).name, "Newer");
    }
    #[test]
    fn names_from_outside_stay_in_the_folder() {
        for bad in ["", "a", "../evil", "a/b", "A", "nul.css", "-x", "a b"] {
            assert!(!is_id(bad), "{bad}")
        }
        assert_eq!(slug("Night Drive (2)"), "night-drive-2");
        assert_eq!(slug("..\\..\\x y"), "x-y");
        assert_eq!(slug("Ночь"), "my-theme");
        assert_eq!(slug("İğde Çiçeği"), "igde-cicegi");
        let index = br##"{"format":1,"more":2,"themes":[{"id":"../up","css":":root{--text:#fff}"},{"id":"good","css":":root{--text:#fff}","x":1}]}"##;
        assert_eq!(gallery(index).unwrap().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["good"]);
        assert!(gallery(b"{\"format\":2,\"themes\":[]}").is_none() && gallery(b"<html>").is_none());
    }
    #[test]
    fn a_theme_comes_with_its_pictures_and_its_author() {
        if std::env::var_os("RUSTIFY_FIXTURE").is_some() {
            return;
        }
        let index = br##"{"format":1,"themes":[{"id":"good","css":":root{--text:#fff}",
            "avatar":"https://avatars.githubusercontent.com/u/1?v=4&s=96","created":"2026-12-25","changed":"2026-12-26",
            "pictures":["pictures/good/1.jpg?12ab","https://example.com/x.jpg","../up.jpg","/up.jpg"]},
            {"id":"other","css":":root{--text:#fff}","avatar":"https://example.com/me.png"},
            {"id":"spotify","css":":root{--radius:0}","pictures":["pictures/spotify/1.jpg?0a1b"]}]}"##;
        let themes = gallery(index).unwrap();
        let facts = &themes[0].facts;
        assert_eq!((facts.pictures.as_slice(), facts.created.as_str()), ([format!("{BRANCH}pictures/good/1.jpg?12ab")].as_slice(), "2026-12-25"));
        assert!(facts.avatar.starts_with(AVATARS) && themes[1].facts == Facts::default());
        // An official theme takes its pictures from there, and nothing else.
        let mut all = Themes::default();
        all.fill(themes);
        let spotify = all.find("spotify").unwrap();
        assert_eq!((spotify.facts.pictures.len(), spotify.colors.radius), (1, Some(8.)));
        assert_eq!((all.official.len(), all.others().len()), (Skin::ALL.len(), 2));
    }
    #[test]
    fn a_theme_is_proposed_with_its_text() {
        for t in shelf() {
            let url = proposal(&t).expect("short enough");
            assert!(url.starts_with(&format!("{SHARE}?filename={}.css&message=Theme%3A%20", t.id)) && url.contains("&value=%2F%2A%2A%0A") && !url.contains([' ', '#', '\n']));
        }
        assert!(proposal(&Theme { css: "x".repeat(9000), ..Default::default() }).is_none());
    }
    #[test]
    #[ignore = "loads the gallery from GitHub"]
    fn the_published_gallery_can_be_read() {
        let themes = gallery(&download().expect("an answer")).expect("a gallery");
        assert!(themes.len() >= 2 && themes.iter().all(|t| t.fits() && t.colors != CustomTheme::default()));
        assert!(themes.iter().all(|t| !t.facts.pictures.is_empty() && !t.facts.avatar.is_empty()));
    }
    #[test]
    fn a_theme_says_what_it_needs() {
        let of = |needs: &str| Theme { needs: needs.into(), ..Default::default() }.fits();
        let current = updater::CURRENT_VERSION.split('-').next().unwrap();
        assert!(of("") && of("0.1.0") && of(current) && !of("99.0.0"));
    }
}
