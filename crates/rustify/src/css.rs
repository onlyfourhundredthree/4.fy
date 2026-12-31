use crate::{
    model::Skin,
    ui_kit::{active_button, GLASS_FAINT, GLASS_GROUND, GLASS_INK, GLASS_MUTED, GLASS_TEXT},
};
use rust_glass::{prelude::*, winit::window::Window};
use rustify_core::user_data;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, SystemTime},
};

/// Panels of the Spotify version, and the cards on them.
pub const PANEL: Color = Color::hex(0x121212);
pub const CARD: Color = Color::hex(0x1f1f1f);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CustomTheme {
    pub bg_top: Option<Color>,
    pub bg_bottom: Option<Color>,
    pub bg_glow: Option<Color>,
    pub wallpaper_opacity: Option<f32>,
    pub bg_overlay_opacity: Option<f32>,

    pub accent: Option<Color>,
    pub text: Option<Color>,
    pub muted: Option<Color>,
    pub faint: Option<Color>,
    pub ink: Option<Color>,

    pub button_bg: Option<Color>,
    pub button_bg_bottom: Option<Color>,
    pub button_hover_bg: Option<Color>,
    pub button_color: Option<Color>,
    pub button_border: Option<Color>,
    pub button_opacity: Option<f32>,

    pub button_active_bg: Option<Color>,
    pub button_active_bg_bottom: Option<Color>,
    pub button_active_color: Option<Color>,
    pub play_bg: Option<Color>,
    pub play_bg_bottom: Option<Color>,
    pub play_color: Option<Color>,

    pub icon_color: Option<Color>,
    pub icon_hover_bg: Option<Color>,

    /// What the panels of the Spotify version are filled with. It follows from `surface_bg`.
    pub panel: Option<Color>,
    pub surface_bg: Option<Color>,
    pub surface_bg_bottom: Option<Color>,
    pub surface_border: Option<Color>,
    pub surface_opacity: Option<f32>,
    pub glass_tint: Option<f32>,
    pub glass_opacity: Option<f32>,
    pub blur: Option<f32>,

    pub radius: Option<f32>,
    pub button_radius: Option<f32>,
    pub cover_radius: Option<f32>,
    pub gap: Option<f32>,
    pub library_width: Option<f32>,
    pub row_height: Option<f32>,
    pub cover_size: Option<f32>,
    pub cover_space: Option<f32>,
    pub refraction: Option<f32>,
    pub edge_light: Option<f32>,
}

type Size = (&'static str, fn(&mut CustomTheme) -> &mut Option<f32>, f32, f32);
/// What a style changes about the shape of the interface, with the least and the most.
pub const SIZES: [Size; 10] = [
    ("--radius", |t| &mut t.radius, 0., 42.),
    ("--button-radius", |t| &mut t.button_radius, 0., 24.),
    ("--cover-radius", |t| &mut t.cover_radius, 0., 40.),
    ("--gap", |t| &mut t.gap, 4., 28.),
    ("--library-width", |t| &mut t.library_width, 240., 420.),
    ("--row-height", |t| &mut t.row_height, 38., 72.),
    ("--cover-size", |t| &mut t.cover_size, 110., 260.),
    ("--cover-space", |t| &mut t.cover_space, 8., 40.),
    ("--refraction", |t| &mut t.refraction, 0., 2.),
    ("--edge-light", |t| &mut t.edge_light, 0., 2.),
];

/// User-chosen colors for common interface elements, stored as `0xRRGGBB`.
/// Unset fields keep the current version's default color.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    pub accent: Option<u32>,
    pub text: Option<u32>,
    pub muted: Option<u32>,
    pub icons: Option<u32>,
    pub background: Option<u32>,
    pub panels: Option<u32>,
    pub buttons: Option<u32>,
    pub button_text: Option<u32>,
    pub active_buttons: Option<u32>,
    pub active_button_text: Option<u32>,
    pub play_button: Option<u32>,
    pub play_icon: Option<u32>,
}

impl ThemeColors {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The colors of a theme, as far as there is one for each of these elements. None of them can be
    /// seen through, so that a veil becomes what it looks like on the background.
    pub fn of(t: &CustomTheme) -> Self {
        let ground = t.bg_top.unwrap_or(Color::BLACK);
        let c = |v: Option<Color>| v.map(|c| ground.lerp(Color { a: 1., ..c }, c.a).to_hex() & 0xffffff);
        Self {
            accent: c(t.accent),
            text: c(t.text),
            muted: c(t.muted),
            icons: c(t.icon_color),
            background: c(t.bg_top),
            panels: c(t.surface_bg),
            buttons: c(t.button_bg),
            button_text: c(t.button_color),
            active_buttons: c(t.button_active_bg),
            active_button_text: c(t.button_active_color),
            play_button: c(t.play_bg),
            play_icon: c(t.play_color),
        }
    }
    /// What is not chosen here is as in `below`.
    pub fn or(self, below: Self) -> Self {
        Self {
            accent: self.accent.or(below.accent),
            text: self.text.or(below.text),
            muted: self.muted.or(below.muted),
            icons: self.icons.or(below.icons),
            background: self.background.or(below.background),
            panels: self.panels.or(below.panels),
            buttons: self.buttons.or(below.buttons),
            button_text: self.button_text.or(below.button_text),
            active_buttons: self.active_buttons.or(below.active_buttons),
            active_button_text: self.active_button_text.or(below.active_button_text),
            play_button: self.play_button.or(below.play_button),
            play_icon: self.play_icon.or(below.play_icon),
        }
    }
    /// The same as the variables of a theme.
    pub fn rules(self) -> String {
        let hover = self.buttons.map(|v| Color::hex(v).lerp(Color::WHITE, 0.16).to_hex() & 0xffffff);
        let all = [
            ("--bg-color", self.background),
            ("--accent", self.accent),
            ("--text", self.text),
            ("--muted", self.muted),
            ("--icon-color", self.icons),
            ("--surface-bg", self.panels),
            ("--button-bg", self.buttons),
            ("--button-hover-bg", hover),
            ("--button-color", self.button_text),
            ("--button-active-bg", self.active_buttons),
            ("--button-active-color", self.active_button_text),
            ("--play-bg", self.play_button),
            ("--play-color", self.play_icon),
        ];
        let lines: String = all.iter().filter_map(|(name, c)| c.map(|c| format!("  {name}: #{c:06x};\n"))).collect();
        format!(":root {{\n{lines}}}")
    }

    pub fn to_theme(self) -> CustomTheme {
        let c = |v: Option<u32>| v.map(Color::hex);
        CustomTheme {
            accent: c(self.accent),
            text: c(self.text),
            muted: c(self.muted),
            icon_color: c(self.icons),
            bg_top: c(self.background),
            bg_bottom: c(self.background),
            surface_bg: c(self.panels),
            surface_bg_bottom: c(self.panels),
            button_bg: c(self.buttons),
            button_bg_bottom: c(self.buttons),
            button_hover_bg: self.buttons.map(|v| Color::hex(v).lerp(Color::WHITE, 0.16)),
            button_color: c(self.button_text),
            button_active_bg: c(self.active_buttons),
            button_active_bg_bottom: c(self.active_buttons),
            button_active_color: c(self.active_button_text),
            play_bg: c(self.play_button),
            play_bg_bottom: c(self.play_button),
            play_color: c(self.play_icon),
            ..Default::default()
        }
    }
}

impl CustomTheme {
    /// The values of [`SIZES`].
    pub fn sizes(mut self) -> [Option<f32>; SIZES.len()] {
        SIZES.map(|(_, field, ..)| *field(&mut self))
    }

    pub fn has_custom_bg(&self) -> bool {
        self.bg_top.is_some() || self.bg_bottom.is_some()
    }
    /// How much of the blurred artwork shows. A background of one's own hides it, unless the style
    /// says how strong it is.
    pub fn wallpaper_alpha(&self) -> f32 {
        let solid = |c: Option<Color>| c.is_none_or(|c| c.a >= 0.99);
        match self.wallpaper_opacity {
            Some(op) => op.clamp(0., 1.),
            None if self.has_custom_bg() && solid(self.bg_top) && solid(self.bg_bottom) => 0.,
            None => 1.,
        }
    }
    /// Colors of the Spotify desktop app.
    fn spotify() -> Self {
        let gray = |hex| Some(Color::hex(hex));
        let (green, clear) = (Some(Color::hex(0x1ed760)), Some(Color::TRANSPARENT));
        Self {
            bg_top: gray(0),
            bg_bottom: gray(0),
            bg_glow: clear,
            accent: green,
            text: gray(0xffffff),
            muted: gray(0xb3b3b3),
            faint: gray(0x7c7c7c),
            ink: gray(0),
            button_bg: gray(0x2a2a2a),
            button_hover_bg: gray(0x3a3a3a),
            button_border: clear,
            button_active_bg: gray(0xffffff),
            button_active_color: gray(0),
            play_bg: green,
            play_color: gray(0),
            icon_hover_bg: clear,
            panel: Some(PANEL),
            surface_bg: Some(CARD),
            surface_border: clear,
            ..Default::default()
        }
    }
    /// The ground of the island version is dark and plain, also behind the glass.
    fn island() -> Self {
        Self {
            bg_top: Some(Color::hex(0x121318)),
            bg_bottom: Some(Color::hex(0x0c0d10)),
            bg_glow: Some(Color::TRANSPARENT),
            wallpaper_opacity: Some(0.),
            cover_radius: Some(18.),
            ..Default::default()
        }
    }
    /// On the way to another theme. What neither of them names stays as the usual glass has it.
    fn toward(self, to: Self, t: f32) -> Self {
        let usual = Self {
            bg_top: Some(GLASS_GROUND.0),
            bg_bottom: Some(GLASS_GROUND.1),
            accent: Some(cover()),
            text: Some(GLASS_TEXT),
            muted: Some(GLASS_MUTED),
            faint: Some(GLASS_FAINT),
            ink: Some(GLASS_INK),
            ..Default::default()
        };
        let (a, b) = (self.over(usual), to.over(usual));
        macro_rules! blend {
            ($($field:ident)*) => { Self {
                $($field: match (a.$field, b.$field) { (Some(a), Some(b)) => Some(a.lerp(b, t)), (_, b) => b },)*
                wallpaper_opacity: Some(self.wallpaper_alpha() * (1. - t) + to.wallpaper_alpha() * t),
                ..b
            } };
        }
        blend!(bg_top bg_bottom bg_glow accent text muted faint ink button_bg button_bg_bottom button_hover_bg
            button_color button_border button_active_bg button_active_bg_bottom button_active_color play_bg
            play_bg_bottom play_color icon_color icon_hover_bg panel surface_bg surface_bg_bottom surface_border)
    }
    /// These colors, and those of `base` where there are none.
    pub fn over(self, base: Self) -> Self {
        macro_rules! merge {
            ($($field:ident)*) => { Self { $($field: self.$field.or(base.$field)),* } };
        }
        merge!(bg_top bg_bottom bg_glow wallpaper_opacity bg_overlay_opacity accent text muted faint ink
            button_bg button_bg_bottom button_hover_bg button_color button_border button_opacity
            button_active_bg button_active_bg_bottom button_active_color play_bg play_bg_bottom play_color
            icon_color icon_hover_bg panel surface_bg surface_bg_bottom surface_border surface_opacity
            glass_tint glass_opacity blur radius button_radius cover_radius gap library_width row_height
            cover_size cover_space refraction edge_light)
    }
}

thread_local! {
    static ACTIVE_THEME: RefCell<CustomTheme> = RefCell::new(CustomTheme::default());
    /// What the listener's own file says, without the colors of the version below it.
    static OWN: Cell<CustomTheme> = Cell::new(CustomTheme::default());
    /// The chosen theme, below that file.
    static THEME: Cell<CustomTheme> = Cell::new(CustomTheme::default());
    /// Whether the glass version shows the background of the theme, and not the cover of the song.
    static BACKDROP: Cell<bool> = const { Cell::new(false) };
    /// What was shown when the theme changed, and how much of the way to the new one is done.
    static FADE: Cell<Option<(CustomTheme, f32)>> = const { Cell::new(None) };
    static COLORS: RefCell<ThemeColors> = RefCell::new(ThemeColors::default());
    static SKIN: Cell<Skin> = const { Cell::new(Skin::Glass) };
    /// The accent of the glass version while no style has one.
    static COVER: Cell<Option<Color>> = const { Cell::new(None) };
}

/// What stands out in the glass version when no style says so: a light shade of the color of the
/// song that plays.
pub fn cover() -> Color {
    COVER.get().unwrap_or_else(|| crate::ui_kit::accent_of(crate::ui_kit::CALM))
}
pub fn set_cover(color: Color) {
    COVER.set(Some(color))
}

pub fn active() -> CustomTheme {
    ACTIVE_THEME.with(|cell| *cell.borrow())
}

/// `own` colors over those of the version that is shown.
pub fn resolve(own: CustomTheme) -> CustomTheme {
    resolve_in(own, SKIN.get())
}

pub fn resolve_in(own: CustomTheme, skin: Skin) -> CustomTheme {
    let flat = skin == Skin::Spotify;
    let base = match skin {
        Skin::Glass => CustomTheme::default(),
        Skin::Island => CustomTheme::island(),
        Skin::Spotify => CustomTheme::spotify(),
    };
    let mut theme = own.over(base);
    if let Some(color) = own.surface_bg.filter(|_| flat) {
        // The color is that of the panels. Cards on them stay as much apart from it as usual.
        let below = theme.bg_top.unwrap_or(Color::BLACK);
        let panel = below.lerp(Color { a: 1., ..color }, color.a);
        let light = 0.2126 * panel.r + 0.7152 * panel.g + 0.0722 * panel.b > 0.5;
        let card = panel.lerp(if light { Color::BLACK } else { Color::WHITE }, 0.055);
        (theme.panel, theme.surface_bg) = (Some(panel), Some(card));
        if own.surface_bg_bottom == own.surface_bg {
            theme.surface_bg_bottom = Some(card);
        }
        let side = |t: f32| Some(panel.lerp(if light { Color::BLACK } else { Color::WHITE }, t));
        theme.button_bg = own.button_bg.or(side(0.1));
        theme.button_hover_bg = own.button_hover_bg.or(side(0.17));
    }
    theme
}

/// `own` colors over the chosen theme, whose background only shows when it is wanted: otherwise the
/// cover of the song lies over it. A background of the listener's own stays in any case.
fn over_theme(own: CustomTheme) -> CustomTheme {
    let theme = THEME.get();
    if BACKDROP.get() || skin() != Skin::Glass || own.has_custom_bg() {
        return own.over(theme);
    }
    let cover = theme.has_custom_bg().then_some(1.);
    own.over(CustomTheme { bg_glow: None, wallpaper_opacity: cover, bg_overlay_opacity: None, ..theme })
}

fn refresh_active() {
    let palette = COLORS.with(|cell| cell.borrow().to_theme());
    let theme = resolve(over_theme(palette.over(OWN.get())));
    let shown = match FADE.get() {
        Some((from, t)) => from.toward(theme, t * t * (3. - 2. * t)),
        None => theme,
    };
    ACTIVE_THEME.with(|cell| *cell.borrow_mut() = shown);
}

/// Sets the colors of a theme. With `fade` they come in slowly.
pub fn set_theme(theme: CustomTheme, fade: bool) {
    if THEME.replace(theme) != theme {
        FADE.set(fade.then(|| (active(), 0.)));
        refresh_active()
    }
}

/// Chooses between the background of the theme and the cover of the song.
pub fn set_backdrop(of_theme: bool, fade: bool) {
    if BACKDROP.replace(of_theme) != of_theme {
        FADE.set(fade.then(|| (active(), 0.)));
        refresh_active()
    }
}

/// Moves on from the theme before.
pub fn tick(ctx: &mut Context) {
    let Some((from, t)) = FADE.get() else { return };
    let t = t + ctx.dt / 0.45;
    FADE.set((t < 1. && !ctx.theme.reduce_motion).then_some((from, t)));
    refresh_active();
    ctx.request_repaint()
}

/// The active skin and custom CSS without the element-color overrides, for
/// showing the fallback color in the color settings.
pub fn base_active() -> CustomTheme {
    resolve(over_theme(OWN.get()))
}

pub fn set_active(theme: CustomTheme) {
    OWN.set(theme);
    refresh_active();
}

pub fn set_colors(colors: ThemeColors) {
    COLORS.with(|cell| *cell.borrow_mut() = colors);
    refresh_active();
}

/// The version of the interface that is drawn.
pub fn skin() -> Skin {
    SKIN.get()
}
/// Whether the Spotify version of the interface is drawn.
pub fn spotify() -> bool {
    SKIN.get() == Skin::Spotify
}
/// Whether the one with the floating island is. It is of glass, so what is only for the Spotify
/// version is not for this one either.
pub fn island() -> bool {
    SKIN.get() == Skin::Island
}

pub fn set_skin(skin: Skin) {
    if SKIN.replace(skin) != skin {
        refresh_active()
    }
}

pub fn apply_to_context(ctx: &mut Context, default_accent: Color) {
    let t = active();
    ctx.theme.accent = t.accent.unwrap_or(default_accent);
    ctx.theme.chosen = (!spotify()).then(|| active_button(&t)).map(|(fill, _, words)| (fill, words));
    ctx.theme.control_corner = t.button_radius.map_or(Corner::Capsule, Corner::Radius);
    if let Some(tint) = t.glass_tint.or(t.glass_opacity) {
        ctx.theme.glass_tint = tint.clamp(0.0, 1.0);
    }
    // Menus and dialogs of the Spotify version go with the panels of a theme.
    if t.panel.is_some_and(|c| c != PANEL) && ctx.theme.flat.is_some() {
        ctx.theme.flat = t.surface_bg.map(|c| Color { a: 1., ..c }.lerp(Color::WHITE, 0.03))
    }
    if let Some(blur) = t.blur {
        let thick = blur.max(0.0);
        ctx.theme.thick.blur = thick;
        ctx.theme.regular.blur = (thick * 0.75).max(0.0);
    }
}

/// The listener's own style. It is in the folder of the themes and is not one of them.
pub fn default_css_path() -> PathBuf {
    user_data::data_dir().join("themes").join("custom.css")
}

const TEMPLATE_CSS: &str = r#"/* Fourify Custom CSS — changes apply immediately (hot-reload)
 *
 * Examples:
 *
 * :root {
 *   --bg-top: #181825;
 *   --bg-bottom: #11111b;
 *   --bg-glow: rgba(137, 180, 250, 0.35);
 *   --wallpaper-opacity: 0.25;
 *   --accent: #cba6f7;
 *   --text-color: #cdd6f4;
 *   --muted-color: #a6adc8;
 *   --glass-opacity: 0.22;
 *   --blur: 32px;
 * }
 *
 * body {
 *   background: linear-gradient(#1e1e2e, #11111b);
 * }
 *
 * button {
 *   background-color: rgba(255, 255, 255, 0.12);
 *   color: #ffffff;
 *   border-color: rgba(255, 255, 255, 0.18);
 *   opacity: 1.0;
 * }
 *
 * button:hover {
 *   background-color: rgba(203, 166, 247, 0.28);
 * }
 *
 * button.primary {
 *   background-color: #cba6f7;
 *   color: #11111b;
 * }
 *
 * .surface {
 *   background-color: rgba(255, 255, 255, 0.08);
 *   border-color: rgba(255, 255, 255, 0.12);
 *   opacity: 1.0;
 * }
 *
 * .glass {
 *   opacity: 0.22;
 *   backdrop-filter: blur(28px);
 * }
 */
"#;

pub fn ensure_template(path: &Path) {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, TEMPLATE_CSS);
    }
}

/// Shows the folder of the listener's own style, which is made if it is not there yet.
pub fn open_folder(path: &Path) {
    ensure_template(path);
    show_folder(path)
}

/// Shows a folder, or the one that a file is in.
pub fn show_folder(path: &Path) {
    use std::process::Command;

    let parent = if path.is_dir() { Some(path) } else { path.parent() };
    let Some(parent) = parent else { return };
    #[cfg(windows)]
    {
        let mut explorer = Command::new("explorer.exe");
        if path.is_file() {
            explorer.arg(format!("/select,{}", path.display()));
        } else {
            explorer.arg(parent);
        }
        let _ = explorer.spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let mut open = Command::new("open");
        if path.is_file() {
            open.arg("-R").arg(path);
        } else {
            open.arg(parent);
        }
        launch(&mut open)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    launch(Command::new("xdg-open").arg(parent))
}

/// Starts a program and waits for it on the side. Without that it stays in the process list until
/// Fourify ends.
#[cfg(unix)]
fn launch(command: &mut std::process::Command) {
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Open a local file with the system default application.
pub fn open_file(path: &Path) {
    ensure_template(path);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show: i32,
            ) -> isize;
        }
        let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        let file: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
        }
    }
    #[cfg(target_os = "macos")]
    launch(std::process::Command::new("open").arg(path));
    #[cfg(all(unix, not(target_os = "macos")))]
    launch(std::process::Command::new("xdg-open").arg(path));
}

fn file_signature(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    Some((modified, meta.len()))
}

/// Lazily loads `custom.css` on the first enabled poll and watches it for
/// changes from a background thread. The file is never created or read while
/// the feature is disabled; a missing file simply keeps the default theme.
pub struct CssWatcher {
    path: PathBuf,
    enabled: bool,
    loaded: bool,
    started: bool,
    theme: CustomTheme,
    rx: mpsc::Receiver<CustomTheme>,
    tx: mpsc::Sender<CustomTheme>,
    window: Arc<Mutex<Option<Arc<Window>>>>,
    stop: Arc<AtomicBool>,
    watch_enabled: Arc<AtomicBool>,
}

impl CssWatcher {
    pub fn new(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            path,
            enabled: false,
            loaded: false,
            started: false,
            theme: CustomTheme::default(),
            rx,
            tx,
            window: Arc::new(Mutex::new(None)),
            stop: Arc::new(AtomicBool::new(false)),
            watch_enabled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_window(&self, w: Arc<Window>) {
        if let Ok(mut guard) = self.window.lock() {
            *guard = Some(w);
        }
    }

    pub fn clear_window(&self) {
        if let Ok(mut guard) = self.window.lock() {
            *guard = None;
        }
    }

    /// `None` when the file can't be read right now, as while another program saves it.
    fn read_theme(path: &Path) -> Option<CustomTheme> {
        let raw = std::fs::read(path).ok()?;
        Some(parse_css_with_stats(&String::from_utf8_lossy(&raw)).0)
    }

    fn ensure_watcher(&mut self, mut last_sig: Option<(SystemTime, u64)>) {
        if self.started {
            return;
        }
        self.started = true;
        let path = self.path.clone();
        let tx = self.tx.clone();
        let window = self.window.clone();
        let stop = self.stop.clone();
        let enabled = self.watch_enabled.clone();
        let _ = std::thread::Builder::new()
            .name("rustify-css-watch".into())
            .spawn(move || {
                let mut pending: Option<(SystemTime, u64)> = None;
                while !stop.load(Ordering::Relaxed) {
                    if enabled.load(Ordering::Relaxed) {
                        let sig = file_signature(&path);
                        if sig != last_sig && enabled.load(Ordering::Relaxed) {
                            if sig.is_some() && pending != sig {
                                pending = sig;
                                std::thread::sleep(Duration::from_millis(180));
                                continue;
                            }
                            pending = None;
                            let theme = if sig.is_some() {
                                // A save can truncate the file before writing it, or keep it
                                // locked. The last style stays until this one is read whole.
                                let theme = Self::read_theme(&path);
                                match theme.filter(|_| sig == file_signature(&path)) {
                                    Some(theme) => theme,
                                    None => {
                                        std::thread::sleep(Duration::from_millis(180));
                                        continue;
                                    }
                                }
                            } else {
                                CustomTheme::default()
                            };
                            last_sig = sig;
                            if tx.send(theme).is_err() {
                                break;
                            }
                            if let Ok(guard) = window.lock() {
                                if let Some(w) = guard.as_ref() {
                                    w.request_redraw();
                                }
                            }
                        } else if sig == last_sig {
                            pending = None;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(180));
                }
            });
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            self.watch_enabled.store(enabled, Ordering::Relaxed);
            if !enabled {
                self.theme = CustomTheme::default();
                self.loaded = false;
            }
            self.sync_active();
        }
    }

    pub fn poll(&mut self) -> bool {
        if self.enabled && !self.loaded {
            while self.rx.try_recv().is_ok() {}
            let sig = file_signature(&self.path);
            let theme = if sig.is_some() { Self::read_theme(&self.path) } else { Some(CustomTheme::default()) };
            self.loaded = theme.is_some();
            self.ensure_watcher(sig.filter(|_| self.loaded));
            self.theme = theme.unwrap_or(self.theme);
        }
        let mut changed = false;
        while let Ok(theme) = self.rx.try_recv() {
            if self.enabled {
                self.theme = theme;
                changed = true;
            }
        }
        self.sync_active();
        changed
    }

    pub fn sync_active(&self) {
        if self.enabled {
            set_active(self.theme);
        } else {
            set_active(CustomTheme::default());
        }
    }
}

impl Drop for CssWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

type Rule = (Vec<String>, Vec<(String, String)>);

fn rules_of(cleaned: &str) -> (HashMap<String, String>, Vec<Rule>) {
    let (mut vars, mut rules) = (HashMap::new(), Vec::new());
    for (selectors_raw, body_raw) in split_blocks(cleaned) {
        parse_css_block(selectors_raw, body_raw, &mut vars, &mut rules);
    }
    (vars, rules)
}

/// What a style says that has no effect here, for the people who write one.
pub fn unknown(input: &str) -> Vec<String> {
    let cleaned = strip_comments(input);
    let (vars, rules) = rules_of(&cleaned);
    let used: Vec<String> = cleaned
        .split("var(")
        .skip(1)
        .map(|rest| rest.split([',', ')']).next().unwrap_or("").trim().to_ascii_lowercase())
        .collect();
    let mut nothing = CustomTheme::default();
    let mut out = Vec::new();
    for (selectors, decls) in &rules {
        for (prop, raw) in decls {
            let val = resolve_vars(raw, &vars, 0);
            if prop.starts_with("--") {
                // A name of the author's own is fine when something takes its value.
                if !apply_var(&mut nothing, prop, &val) && !used.contains(prop) {
                    out.push(format!("{prop}: {raw}"))
                }
            } else if !selectors.iter().any(|sel| apply_selector_prop(&mut nothing, sel, prop, &val)) {
                out.push(format!("{} {{ {prop}: {raw} }}", selectors.join(", ")))
            }
        }
    }
    let count = |c: char| cleaned.matches(c).count();
    if count('{') != count('}') {
        out.push("{ }".into())
    }
    out
}

pub fn parse_css_with_stats(input: &str) -> (CustomTheme, usize) {
    let (vars, rules) = rules_of(&strip_comments(input));

    let mut theme = CustomTheme::default();
    let mut count = 0usize;

    for (selectors, decls) in &rules {
        for (prop, raw_val) in decls {
            let val = resolve_vars(raw_val, &vars, 0);
            if prop.starts_with("--") {
                if apply_var(&mut theme, prop, &val) {
                    count += 1;
                }
                continue;
            }
            for sel in selectors {
                if apply_selector_prop(&mut theme, sel, prop, &val) {
                    count += 1;
                }
            }
        }
    }

    (theme, count)
}

fn parse_css_block(
    selectors_raw: &str,
    body_raw: &str,
    vars: &mut HashMap<String, String>,
    rules: &mut Vec<Rule>,
) {
    let raw = selectors_raw.trim();
    if raw.starts_with('@') {
        if body_raw.contains('{') {
            for (sel, body) in split_blocks(body_raw) {
                parse_css_block(sel, body, vars, rules);
            }
        }
        return;
    }
    let selectors: Vec<String> = selectors_raw
        .split(',')
        .map(|s| normalize_selector(s))
        .filter(|s| !s.is_empty())
        .collect();
    if selectors.is_empty() {
        return;
    }
    let mut decls = Vec::new();
    for decl in split_declarations(body_raw) {
        if let Some((prop, val)) = decl.split_once(':') {
            let prop = prop.trim().to_ascii_lowercase();
            let val = val.trim().to_string();
            if prop.is_empty() || val.is_empty() {
                continue;
            }
            if prop.starts_with("--") {
                vars.insert(prop.clone(), val.clone());
            }
            decls.push((prop, val));
        }
    }
    if !decls.is_empty() {
        rules.push((selectors, decls));
    }
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn split_blocks(input: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut sel_start = 0usize;
    let mut body_start = 0usize;

    for (idx, ch) in input.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    body_start = idx + 1;
                }
                depth += 1;
            }
            '}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        let sel = &input[sel_start..body_start - 1];
                        let body = &input[body_start..idx];
                        out.push((sel, body));
                        sel_start = idx + 1;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn split_declarations(body: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut paren_depth = 0usize;
    let mut start = 0usize;

    for (idx, ch) in body.char_indices() {
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            ';' if paren_depth == 0 => {
                out.push(body[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn normalize_selector(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn resolve_vars(input: &str, vars: &HashMap<String, String>, depth: u8) -> String {
    if depth >= 8 || !input.contains("var(") {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find("var(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if let Some(end) = find_matching_paren(after) {
            let inner = &after[..end];
            let (name, fallback) = split_top_level_comma(inner);
            let key = name.trim().to_ascii_lowercase();
            if let Some(val) = vars.get(&key) {
                out.push_str(&resolve_vars(val, vars, depth + 1));
            } else if let Some(fb) = fallback {
                out.push_str(&resolve_vars(fb.trim(), vars, depth + 1));
            }
            rest = &after[end + 1..];
        } else {
            out.push_str("var(");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return (&s[..idx], Some(&s[idx + 1..])),
            _ => {}
        }
    }
    (s, None)
}

fn apply_var(t: &mut CustomTheme, name: &str, val: &str) -> bool {
    match name {
        "--bg-color" | "--background" | "--background-color" => {
            if let Some((top, bottom)) = parse_gradient(val) {
                t.bg_top = Some(top);
                t.bg_bottom = Some(bottom);
                return true;
            }
            if let Some(c) = parse_color(val) {
                t.bg_top = Some(c);
                t.bg_bottom = Some(c);
                return true;
            }
        }
        "--bg-top" | "--background-top" => {
            if let Some(c) = parse_color(val) {
                t.bg_top = Some(c);
                return true;
            }
        }
        "--bg-bottom" | "--background-bottom" => {
            if let Some(c) = parse_color(val) {
                t.bg_bottom = Some(c);
                return true;
            }
        }
        "--bg-glow" | "--glow-color" => {
            if let Some(c) = parse_color(val) {
                t.bg_glow = Some(c);
                return true;
            }
        }
        "--wallpaper-opacity" => {
            if let Some(v) = parse_opacity(val) {
                t.wallpaper_opacity = Some(v);
                return true;
            }
        }
        "--bg-overlay-opacity" => {
            if let Some(v) = parse_opacity(val) {
                t.bg_overlay_opacity = Some(v);
                return true;
            }
        }
        "--accent" | "--accent-color" => {
            if let Some(c) = parse_color(val) {
                t.accent = Some(c);
                return true;
            }
        }
        "--text" | "--text-color" | "--color" => {
            if let Some(c) = parse_color(val) {
                t.text = Some(c);
                return true;
            }
        }
        "--muted" | "--muted-color" | "--text-muted" => {
            if let Some(c) = parse_color(val) {
                t.muted = Some(c);
                return true;
            }
        }
        "--faint" | "--faint-color" => {
            if let Some(c) = parse_color(val) {
                t.faint = Some(c);
                return true;
            }
        }
        "--ink" | "--ink-color" => {
            if let Some(c) = parse_color(val) {
                t.ink = Some(c);
                return true;
            }
        }
        "--button-bg" | "--btn-bg" => {
            if let Some((top, bottom)) = parse_gradient(val) {
                t.button_bg = Some(top);
                t.button_bg_bottom = Some(bottom);
                return true;
            }
            if let Some(c) = parse_color(val) {
                t.button_bg = Some(c);
                t.button_bg_bottom = Some(c);
                return true;
            }
        }
        "--button-bg-bottom" | "--btn-bg-bottom" => {
            if let Some(c) = parse_color(val) {
                t.button_bg_bottom = Some(c);
                return true;
            }
        }
        "--button-hover" | "--button-hover-bg" | "--btn-hover-bg" => {
            if let Some(c) = parse_color(val) {
                t.button_hover_bg = Some(c);
                return true;
            }
        }
        "--button-color" | "--btn-color" => {
            if let Some(c) = parse_color(val) {
                t.button_color = Some(c);
                return true;
            }
        }
        "--button-border" | "--btn-border" => {
            if let Some(c) = parse_color(val) {
                t.button_border = Some(c);
                return true;
            }
        }
        "--button-opacity" | "--btn-opacity" => {
            if let Some(v) = parse_opacity(val) {
                t.button_opacity = Some(v);
                return true;
            }
        }
        "--button-active-bg" | "--btn-active-bg" | "--button-primary-bg" => {
            if let Some((top, bottom)) = parse_gradient(val) {
                t.button_active_bg = Some(top);
                t.button_active_bg_bottom = Some(bottom);
                return true;
            }
            if let Some(c) = parse_color(val) {
                t.button_active_bg = Some(c);
                t.button_active_bg_bottom = Some(c);
                return true;
            }
        }
        "--button-active-color" | "--btn-active-color" | "--button-primary-color" => {
            if let Some(c) = parse_color(val) {
                t.button_active_color = Some(c);
                return true;
            }
        }
        "--play-bg" => {
            if let Some((top, bottom)) = parse_gradient(val) {
                t.play_bg = Some(top);
                t.play_bg_bottom = Some(bottom);
                return true;
            }
            if let Some(c) = parse_color(val) {
                t.play_bg = Some(c);
                t.play_bg_bottom = Some(c);
                return true;
            }
        }
        "--play-color" => {
            if let Some(c) = parse_color(val) {
                t.play_color = Some(c);
                return true;
            }
        }
        "--icon-color" => {
            if let Some(c) = parse_color(val) {
                t.icon_color = Some(c);
                return true;
            }
        }
        "--icon-hover-bg" => {
            if let Some(c) = parse_color(val) {
                t.icon_hover_bg = Some(c);
                return true;
            }
        }
        "--surface-bg" | "--card-bg" => {
            if let Some((top, bottom)) = parse_gradient(val) {
                t.surface_bg = Some(top);
                t.surface_bg_bottom = Some(bottom);
                return true;
            }
            if let Some(c) = parse_color(val) {
                t.surface_bg = Some(c);
                t.surface_bg_bottom = Some(c);
                return true;
            }
        }
        "--surface-border" | "--card-border" => {
            if let Some(c) = parse_color(val) {
                t.surface_border = Some(c);
                return true;
            }
        }
        "--surface-opacity" | "--card-opacity" => {
            if let Some(v) = parse_opacity(val) {
                t.surface_opacity = Some(v);
                return true;
            }
        }
        "--glass-tint" => {
            if let Some(v) = parse_opacity(val) {
                t.glass_tint = Some(v);
                return true;
            }
        }
        "--glass-opacity" | "--panel-opacity" => {
            if let Some(v) = parse_opacity(val) {
                t.glass_opacity = Some(v);
                return true;
            }
        }
        "--blur" | "--glass-blur" => {
            if let Some(v) = parse_px(val) {
                t.blur = Some(v);
                return true;
            }
        }
        _ => {
            if let (Some((_, field, least, most)), Some(v)) = (SIZES.iter().find(|s| s.0 == name), parse_px(val)) {
                *field(t) = Some(v.clamp(*least, *most));
                // Beyond that it is cut, and the author hears about it.
                return (*least..=*most).contains(&v);
            }
        }
    }
    false
}

fn apply_selector_prop(t: &mut CustomTheme, sel: &str, prop: &str, val: &str) -> bool {
    match sel {
        ":root" | "body" | "html" | ".app" | "window" | ".background" | ".bg" => match prop {
            "background" | "background-color" | "background-image" => {
                if let Some((top, bottom)) = parse_gradient(val) {
                    t.bg_top = Some(top);
                    t.bg_bottom = Some(bottom);
                    return true;
                }
                if let Some(c) = parse_color(val) {
                    t.bg_top = Some(c);
                    t.bg_bottom = Some(c);
                    return true;
                }
            }
            "color" if sel != ".background" && sel != ".bg" => {
                if let Some(c) = parse_color(val) {
                    t.text = Some(c);
                    return true;
                }
            }
            "opacity" if sel == ".background" || sel == ".bg" => {
                if let Some(v) = parse_opacity(val) {
                    t.wallpaper_opacity = Some(v);
                    return true;
                }
            }
            _ => {}
        },
        ".wallpaper" => {
            if prop == "opacity" {
                if let Some(v) = parse_opacity(val) {
                    t.wallpaper_opacity = Some(v);
                    return true;
                }
            }
        }
        "button" | ".button" | ".btn" | ".pill" => match prop {
            "background" | "background-color" | "background-image" => {
                if let Some((top, bottom)) = parse_gradient(val) {
                    t.button_bg = Some(top);
                    t.button_bg_bottom = Some(bottom);
                    return true;
                }
                if let Some(c) = parse_color(val) {
                    t.button_bg = Some(c);
                    t.button_bg_bottom = Some(c);
                    return true;
                }
            }
            "color" => {
                if let Some(c) = parse_color(val) {
                    t.button_color = Some(c);
                    return true;
                }
            }
            "border-color" | "border" => {
                if let Some(c) = extract_border_color(val) {
                    t.button_border = Some(c);
                    return true;
                }
            }
            "opacity" => {
                if let Some(v) = parse_opacity(val) {
                    t.button_opacity = Some(v);
                    return true;
                }
            }
            _ => {}
        },
        "button:hover" | ".button:hover" | ".btn:hover" | ".pill:hover" => {
            if matches!(prop, "background" | "background-color") {
                if let Some(c) = parse_color(val) {
                    t.button_hover_bg = Some(c);
                    return true;
                }
            }
        }
        "button.primary"
        | "button.active"
        | ".button.primary"
        | ".button.active"
        | ".btn.primary"
        | ".btn.active"
        | ".pill.primary"
        | ".pill.active"
        | ".button-primary" => match prop {
            "background" | "background-color" | "background-image" => {
                if let Some((top, bottom)) = parse_gradient(val) {
                    t.button_active_bg = Some(top);
                    t.button_active_bg_bottom = Some(bottom);
                    return true;
                }
                if let Some(c) = parse_color(val) {
                    t.button_active_bg = Some(c);
                    t.button_active_bg_bottom = Some(c);
                    return true;
                }
            }
            "color" => {
                if let Some(c) = parse_color(val) {
                    t.button_active_color = Some(c);
                    return true;
                }
            }
            _ => {}
        },
        ".play" | ".play-button" | "button.play" => match prop {
            "background" | "background-color" | "background-image" => {
                if let Some((top, bottom)) = parse_gradient(val) {
                    t.play_bg = Some(top);
                    t.play_bg_bottom = Some(bottom);
                    return true;
                }
                if let Some(c) = parse_color(val) {
                    t.play_bg = Some(c);
                    t.play_bg_bottom = Some(c);
                    return true;
                }
            }
            "color" => {
                if let Some(c) = parse_color(val) {
                    t.play_color = Some(c);
                    return true;
                }
            }
            _ => {}
        },
        ".icon-button" | ".icon-btn" => {
            if prop == "color" {
                if let Some(c) = parse_color(val) {
                    t.icon_color = Some(c);
                    return true;
                }
            }
        }
        ".icon-button:hover" | ".icon-btn:hover" => {
            if matches!(prop, "background" | "background-color") {
                if let Some(c) = parse_color(val) {
                    t.icon_hover_bg = Some(c);
                    return true;
                }
            }
        }
        ".surface" | ".card" | "surface" | ".setting" => match prop {
            "background" | "background-color" | "background-image" => {
                if let Some((top, bottom)) = parse_gradient(val) {
                    t.surface_bg = Some(top);
                    t.surface_bg_bottom = Some(bottom);
                    return true;
                }
                if let Some(c) = parse_color(val) {
                    t.surface_bg = Some(c);
                    t.surface_bg_bottom = Some(c);
                    return true;
                }
            }
            "border-color" | "border" => {
                if let Some(c) = extract_border_color(val) {
                    t.surface_border = Some(c);
                    return true;
                }
            }
            "opacity" => {
                if let Some(v) = parse_opacity(val) {
                    t.surface_opacity = Some(v);
                    return true;
                }
            }
            _ => {}
        },
        ".glass" | ".panel" | "panel" | ".sidebar" | ".player" => match prop {
            "opacity" => {
                if let Some(v) = parse_opacity(val) {
                    t.glass_opacity = Some(v);
                    return true;
                }
            }
            "backdrop-filter" => {
                if let Some(v) = parse_backdrop_blur(val) {
                    t.blur = Some(v);
                    return true;
                }
            }
            _ => {}
        },
        _ => {}
    }
    false
}

fn color_at_start(s: &str) -> Option<Color> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    let is_fn = ["rgba(", "rgb(", "hsla(", "hsl("]
        .iter()
        .any(|p| lower.starts_with(p));
    let token = if is_fn {
        let open = s.find('(')?;
        let mut depth = 0usize;
        let mut end = None;
        for (i, ch) in s[open..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = Some(open + i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        &s[..end?]
    } else {
        s.split(|c: char| c.is_whitespace() || c == ',')
            .next()
            .unwrap_or(s)
    };
    parse_color(token)
}

fn extract_border_color(val: &str) -> Option<Color> {
    if let Some(c) = parse_color(val) {
        return Some(c);
    }
    let lower = val.to_ascii_lowercase();
    for prefix in ["rgba(", "rgb(", "hsla(", "hsl("] {
        if let Some(start) = lower.find(prefix) {
            let mut depth = 0usize;
            for (i, ch) in val[start..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            if let Some(c) = parse_color(&val[start..start + i + 1]) {
                                return Some(c);
                            }
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    for token in val.split_whitespace().rev() {
        if let Some(c) = parse_color(token) {
            return Some(c);
        }
    }
    None
}

fn parse_backdrop_blur(val: &str) -> Option<f32> {
    let lower = val.to_ascii_lowercase();
    let start = lower.find("blur(")?;
    let rest = &lower[start + 5..];
    let end = rest.find(')')?;
    parse_px(&rest[..end])
}

fn parse_px(val: &str) -> Option<f32> {
    let s = val.trim().to_ascii_lowercase();
    let num = s.strip_suffix("px").unwrap_or(&s).trim();
    num.parse::<f32>().ok().filter(|v| v.is_finite())
}

pub fn parse_opacity(val: &str) -> Option<f32> {
    let s = val.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok().filter(|v| v.is_finite())?;
        return Some((v / 100.0).clamp(0.0, 1.0));
    }
    let v = s.parse::<f32>().ok().filter(|v| v.is_finite())?;
    Some(v.clamp(0.0, 1.0))
}

pub fn parse_gradient(val: &str) -> Option<(Color, Color)> {
    let trimmed = val.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("linear-gradient(") || !trimmed.ends_with(')') {
        return None;
    }
    let inner = &trimmed[16..trimmed.len() - 1];
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in inner.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(inner[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(inner[start..].trim());

    let colors: Vec<Color> = parts.into_iter().filter_map(color_at_start).collect();

    if colors.len() >= 2 {
        Some((colors[0], *colors.last().unwrap()))
    } else {
        None
    }
}

pub fn parse_color(val: &str) -> Option<Color> {
    let s = val.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')) {
        return parse_rgb_fn(inner);
    }
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        return parse_rgb_fn(inner);
    }
    if let Some(inner) = lower.strip_prefix("hsla(").and_then(|v| v.strip_suffix(')')) {
        return parse_hsl_fn(inner);
    }
    if let Some(inner) = lower.strip_prefix("hsl(").and_then(|v| v.strip_suffix(')')) {
        return parse_hsl_fn(inner);
    }
    named_color(&lower)
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let bytes = hex.as_bytes();
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let byte = |hi: u8, lo: u8| -> Option<f32> {
        Some(((nibble(hi)? << 4) | nibble(lo)?) as f32 / 255.0)
    };
    match bytes.len() {
        3 => Some(Color::rgb(
            byte(bytes[0], bytes[0])?,
            byte(bytes[1], bytes[1])?,
            byte(bytes[2], bytes[2])?,
        )),
        4 => Some(Color::rgba(
            byte(bytes[0], bytes[0])?,
            byte(bytes[1], bytes[1])?,
            byte(bytes[2], bytes[2])?,
            byte(bytes[3], bytes[3])?,
        )),
        6 => Some(Color::rgb(
            byte(bytes[0], bytes[1])?,
            byte(bytes[2], bytes[3])?,
            byte(bytes[4], bytes[5])?,
        )),
        8 => Some(Color::rgba(
            byte(bytes[0], bytes[1])?,
            byte(bytes[2], bytes[3])?,
            byte(bytes[4], bytes[5])?,
            byte(bytes[6], bytes[7])?,
        )),
        _ => None,
    }
}

fn parse_rgb_channel(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = pct.trim().parse::<f32>().ok().filter(|v| v.is_finite())?;
        Some((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v = s.parse::<f32>().ok().filter(|v| v.is_finite())?;
        Some((v / 255.0).clamp(0.0, 1.0))
    }
}

fn parse_rgb_fn(inner: &str) -> Option<Color> {
    let (rgb_part, slash_alpha) = if let Some((left, right)) = inner.split_once('/') {
        (left, Some(parse_opacity(right)?))
    } else {
        (inner, None)
    };
    let parts: Vec<&str> = if rgb_part.contains(',') {
        rgb_part.split(',').map(str::trim).collect()
    } else {
        rgb_part.split_whitespace().collect()
    };
    if parts.len() < 3 {
        return None;
    }
    let r = parse_rgb_channel(parts[0])?;
    let g = parse_rgb_channel(parts[1])?;
    let b = parse_rgb_channel(parts[2])?;
    let a = if let Some(a) = slash_alpha {
        a
    } else if parts.len() >= 4 {
        parse_opacity(parts[3])?
    } else {
        1.0
    };
    Some(Color::rgba(r, g, b, a))
}

fn parse_hsl_fn(inner: &str) -> Option<Color> {
    let (hsl_part, slash_alpha) = if let Some((left, right)) = inner.split_once('/') {
        (left, Some(parse_opacity(right)?))
    } else {
        (inner, None)
    };
    let parts: Vec<&str> = if hsl_part.contains(',') {
        hsl_part.split(',').map(str::trim).collect()
    } else {
        hsl_part.split_whitespace().collect()
    };
    if parts.len() < 3 {
        return None;
    }
    let h_str = parts[0]
        .trim_end_matches("deg")
        .trim();
    let h = h_str
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())?
        .rem_euclid(360.0)
        / 360.0;
    let s = parse_opacity(parts[1])?;
    let l = parse_opacity(parts[2])?;
    let a = if let Some(a) = slash_alpha {
        a
    } else if parts.len() >= 4 {
        parse_opacity(parts[3])?
    } else {
        1.0
    };
    let (r, g, b) = hsl_to_rgb(h, s, l);
    Some(Color::rgba(r, g, b, a))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_rgb = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (
        hue_to_rgb(h + 1.0 / 3.0),
        hue_to_rgb(h),
        hue_to_rgb(h - 1.0 / 3.0),
    )
}

fn named_color(name: &str) -> Option<Color> {
    Some(match name {
        "transparent" => Color::TRANSPARENT,
        "black" => Color::BLACK,
        "white" => Color::WHITE,
        "red" => Color::hex(0xff0000),
        "green" => Color::hex(0x008000),
        "lime" => Color::hex(0x00ff00),
        "blue" => Color::hex(0x0000ff),
        "yellow" => Color::hex(0xffff00),
        "cyan" | "aqua" => Color::hex(0x00ffff),
        "magenta" | "fuchsia" => Color::hex(0xff00ff),
        "purple" => Color::hex(0x800080),
        "pink" => Color::hex(0xffc0cb),
        "orange" => Color::hex(0xffa500),
        "gray" | "grey" => Color::hex(0x808080),
        "silver" => Color::hex(0xc0c0c0),
        "navy" => Color::hex(0x000080),
        "teal" => Color::hex(0x008080),
        "indigo" => Color::hex(0x4b0082),
        "violet" => Color::hex(0xee82ee),
        "maroon" => Color::hex(0x800000),
        "olive" => Color::hex(0x808000),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes tests that read or write the process-wide active theme.
    static ACTIVE_THEME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn parses_hex_rgb_hsl_and_named_colors() {
        assert_eq!(parse_color("#ff0000"), Some(Color::rgb(1.0, 0.0, 0.0)));
        assert_eq!(parse_color("#0f0"), Some(Color::rgb(0.0, 1.0, 0.0)));
        let c4 = parse_color("#f008").unwrap();
        assert!(approx(c4.r, 1.0) && approx(c4.a, 0x88 as f32 / 255.0));
        let c8 = parse_color("#11223380").unwrap();
        assert!(approx(c8.a, 0x80 as f32 / 255.0));

        let rgba = parse_color("rgba(10, 20, 30, 0.5)").unwrap();
        assert!(approx(rgba.r, 10.0 / 255.0) && approx(rgba.a, 0.5));

        let space_rgb = parse_color("rgb(255 128 0 / 75%)").unwrap();
        assert!(approx(space_rgb.r, 1.0) && approx(space_rgb.b, 0.0) && approx(space_rgb.a, 0.75));

        let hsl = parse_color("hsl(120, 100%, 50%)").unwrap();
        assert!(approx(hsl.r, 0.0) && approx(hsl.g, 1.0) && approx(hsl.b, 0.0));

        assert_eq!(parse_color("transparent"), Some(Color::TRANSPARENT));
        assert_eq!(parse_color("white"), Some(Color::WHITE));
    }

    #[test]
    fn parses_variables_gradients_buttons_and_opacity() {
        let css = r#"
            /* Theme variables */
            :root {
                --my-accent: #cba6f7;
                --bg-glow: rgba(203, 166, 247, 0.4);
                --accent: var(--my-accent);
                --wallpaper-opacity: 30%;
            }
            body {
                background: linear-gradient(180deg, #181825, #11111b);
                color: #cdd6f4;
            }
            button {
                background-color: rgba(49, 50, 68, 0.8);
                color: #ffffff;
                border-color: 1px solid #45475a;
                opacity: 0.9;
            }
            button:hover {
                background-color: var(--missing, #585b70);
            }
            button.primary {
                background-color: var(--my-accent);
                color: #11111b;
            }
            .glass {
                opacity: 0.45;
                backdrop-filter: blur(20px);
            }
            .surface {
                opacity: 0.75;
            }
        "#;
        let (theme, count) = parse_css_with_stats(css);
        assert!(count >= 10);
        assert_eq!(theme.accent, Some(Color::hex(0xcba6f7)));
        assert_eq!(theme.bg_top, Some(Color::hex(0x181825)));
        assert_eq!(theme.bg_bottom, Some(Color::hex(0x11111b)));
        assert_eq!(theme.text, Some(Color::hex(0xcdd6f4)));
        assert_eq!(theme.wallpaper_opacity, Some(0.3));
        assert_eq!(theme.button_color, Some(Color::WHITE));
        assert_eq!(theme.button_border, Some(Color::hex(0x45475a)));
        assert_eq!(theme.button_opacity, Some(0.9));
        assert_eq!(theme.button_hover_bg, Some(Color::hex(0x585b70)));
        assert_eq!(theme.button_active_bg, Some(Color::hex(0xcba6f7)));
        assert_eq!(theme.button_active_color, Some(Color::hex(0x11111b)));
        assert_eq!(theme.glass_opacity, Some(0.45));
        assert_eq!(theme.blur, Some(20.0));
        assert_eq!(theme.surface_opacity, Some(0.75));
    }

    #[test]
    fn missing_file_is_lazy_until_opened() {
        let _active = ACTIVE_THEME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "rustify-css-lazy-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("custom.css");
        let mut watcher = CssWatcher::new(path.clone());
        assert!(!watcher.enabled);
        assert!(!watcher.watch_enabled.load(Ordering::Relaxed));
        assert!(!watcher.poll());
        assert!(!watcher.started && !watcher.loaded);
        assert!(!dir.exists());
        watcher.set_enabled(true);
        watcher.poll();
        assert!(!path.exists());
        assert_eq!(active(), CustomTheme::default());
        ensure_template(&path);
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hot_reloads_on_file_change() {
        let _active = ACTIVE_THEME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "rustify-css-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("custom.css");
        std::fs::write(&path, "body { background-color: #101010; }").unwrap();

        let mut watcher = CssWatcher::new(path.clone());
        assert!(!watcher.poll());
        assert_eq!(active(), CustomTheme::default());
        watcher.set_enabled(true);
        watcher.poll();
        assert_eq!(active().bg_top, Some(Color::hex(0x101010)));

        let tmp = dir.join("custom.css.tmp");
        std::fs::write(&tmp, "body { background-color: #203040; } button { opacity: 0.6; }")
            .unwrap();
        std::fs::rename(&tmp, &path).unwrap();

        let mut reloaded = false;
        for _ in 0..40 {
            watcher.poll();
            if active().bg_top == Some(Color::hex(0x203040)) {
                reloaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(reloaded, "expected CssWatcher to hot-reload modified CSS");
        assert_eq!(active().bg_top, Some(Color::hex(0x203040)));
        assert_eq!(active().button_opacity, Some(0.6));

        watcher.set_enabled(false);
        assert_eq!(active(), CustomTheme::default());

        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_keeps_the_last_style_until_it_can_be_read() {
        use std::{io::Write, os::windows::fs::OpenOptionsExt};
        let _active = ACTIVE_THEME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!("rustify-css-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("custom.css");
        std::fs::write(&path, "body { background-color: #101010; }").unwrap();
        let mut watcher = CssWatcher::new(path.clone());
        watcher.set_enabled(true);
        watcher.poll();

        let mut locked = std::fs::OpenOptions::new().write(true).truncate(true).share_mode(0).open(&path).unwrap();
        // Another length: both can be written within one tick of the file time.
        locked.write_all(b"body { background-color: #203040; }\n").unwrap();
        locked.sync_all().unwrap();
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(50));
            watcher.poll();
            assert_eq!(active().bg_top, Some(Color::hex(0x101010)));
        }
        drop(locked);
        let read = (0..60).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            watcher.poll();
            active().bg_top == Some(Color::hex(0x203040))
        });
        assert!(read, "it is read as soon as it can be");
        watcher.set_enabled(false);

        // The same for the first read.
        let locked = std::fs::OpenOptions::new().write(true).share_mode(0).open(&path).unwrap();
        watcher.set_enabled(true);
        watcher.poll();
        assert_eq!(active().bg_top, None);
        drop(locked);
        watcher.poll();
        assert_eq!(active().bg_top, Some(Color::hex(0x203040)));
        watcher.set_enabled(false);
        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stated_wallpaper_opacity_counts_on_any_background() {
        let solid = CustomTheme { bg_top: Some(Color::BLACK), bg_bottom: Some(Color::BLACK), ..Default::default() };
        assert_eq!(solid.wallpaper_alpha(), 0.);
        assert_eq!(CustomTheme { wallpaper_opacity: Some(0.25), ..solid }.wallpaper_alpha(), 0.25);
        assert_eq!(CustomTheme { bg_bottom: Some(Color::white(0.5)), ..solid }.wallpaper_alpha(), 1.);
        assert_eq!(CustomTheme::default().wallpaper_alpha(), 1.);
    }

    #[test]
    fn the_color_of_panels_fills_the_panels_of_the_spotify_version() {
        let _active = ACTIVE_THEME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let skin = SKIN.get();
        set_active(CustomTheme::default());
        set_skin(Skin::Spotify);
        assert_eq!((active().panel, active().surface_bg), (Some(PANEL), Some(CARD)));
        set_colors(ThemeColors { panels: Some(0x203040), ..Default::default() });
        assert_eq!(active().panel, Some(Color::hex(0x203040)));
        assert!(active().surface_bg.unwrap().r > Color::hex(0x203040).r, "cards stand out");
        assert_eq!(active().surface_bg, active().surface_bg_bottom);
        assert_eq!(base_active().panel, Some(PANEL));
        set_skin(Skin::Glass);
        assert_eq!((active().panel, active().surface_bg), (None, Some(Color::hex(0x203040))));
        set_colors(ThemeColors::default());
        set_skin(skin);
    }

    #[test]
    fn a_theme_lies_below_the_listeners_own_style_and_comes_in_slowly() {
        let _active = ACTIVE_THEME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let skin = SKIN.get();
        set_skin(Skin::Glass);
        let (red, blue) = (Color::hex(0xff0000), Color::hex(0x0000ff));
        let theme = CustomTheme { accent: Some(blue), text: Some(blue), bg_top: Some(red), ..Default::default() };
        set_active(CustomTheme { accent: Some(red), ..Default::default() });
        set_theme(theme, false);
        assert_eq!((active().accent, active().text), (Some(red), Some(blue)));
        // The cover lies over the background of a theme, until that is asked for.
        assert_eq!((active().bg_top, active().wallpaper_alpha()), (Some(red), 1.));
        set_active(CustomTheme { accent: Some(red), bg_bottom: Some(blue), ..Default::default() });
        assert_eq!(active().wallpaper_alpha(), 0., "a background of one's own is seen");
        set_active(CustomTheme { accent: Some(red), ..Default::default() });
        set_backdrop(true, false);
        assert_eq!(active().wallpaper_alpha(), 0.);

        set_theme(CustomTheme::default(), true);
        assert_eq!(active().text, Some(blue), "nothing jumps");
        assert_eq!(active().wallpaper_alpha(), 0.);
        let mut ctx = Context::default();
        ctx.dt = 0.1;
        tick(&mut ctx);
        let between = active().text.unwrap();
        assert!(between != blue && between != GLASS_TEXT);
        for _ in 0..5 {
            tick(&mut ctx)
        }
        assert_eq!((active().text, active().bg_top), (None, None));
        set_backdrop(false, false);
        set_active(CustomTheme::default());
        set_skin(skin);
    }

    #[test]
    fn what_has_no_effect_is_named() {
        let css = ":root { --mine: #fff; --text: var(--mine); --shadow: 3px; --accent: soft; }\n\
            button { color: #000; margin: 4px; } .cover { opacity: 0.5 }";
        let all = unknown(css);
        assert_eq!(all, ["--shadow: 3px", "--accent: soft", "button { margin: 4px }", ".cover { opacity: 0.5 }"]);
        assert_eq!(unknown(":root { --text: #fff; "), ["{ }"]);
        assert!(unknown(TEMPLATE_CSS).is_empty());
    }

    #[test]
    fn element_colors_override_skin_and_css_until_reset() {
        let _active = ACTIVE_THEME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let skin = SKIN.get();
        set_skin(Skin::Glass);
        set_active(CustomTheme::default());
        set_colors(ThemeColors {
            accent: Some(0x112233),
            background: Some(0x101010),
            buttons: Some(0x203040),
            ..Default::default()
        });
        assert_eq!(active().accent, Some(Color::hex(0x112233)));
        assert_eq!(active().bg_top, Some(Color::hex(0x101010)));
        assert_eq!(active().bg_bottom, Some(Color::hex(0x101010)));
        assert_eq!(active().button_bg, Some(Color::hex(0x203040)));
        assert_eq!(active().button_bg_bottom, Some(Color::hex(0x203040)));
        assert!(active().button_hover_bg.is_some());

        set_active(CustomTheme {
            accent: Some(Color::hex(0xabcdef)),
            text: Some(Color::hex(0xeeeeee)),
            ..Default::default()
        });
        assert_eq!(active().accent, Some(Color::hex(0x112233)));
        assert_eq!(active().text, Some(Color::hex(0xeeeeee)));

        set_colors(ThemeColors::default());
        assert_eq!(active().accent, Some(Color::hex(0xabcdef)));
        assert_eq!(active().button_bg, None);
        assert_eq!(active().bg_top, None);

        set_active(CustomTheme::default());
        set_skin(skin);
    }
}
