//! Text layout. Text uses the interface font of the platform, shaped by
//! cosmic-text. Layouts are cached, so laying out the same text every frame
//! is cheap.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use cosmic_text::{
    Align as CtAlign, Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FontSystem, Metrics, Shaping,
    SwashCache, SwashContent, Weight as CtWeight, Wrap, fontdb,
};

use crate::geometry::{Vec2, vec2};
use crate::icon::Icon;

pub(crate) const ATLAS_SIZE: u32 = 2048;
/// The glyph atlas grows to this size before it is ever cleared.
pub(crate) const MAX_ATLAS_SIZE: u32 = 4096;
pub(crate) const SPRITE_ATLAS_SIZE: u32 = 1024;

/// `text` with a stand-in for each character that no font draws: control characters but tab and
/// line breaks, and the noncharacters of Unicode. cosmic-text looks for those in every font it
/// may fall back to, each time the text is shaped. A stand-in has as many bytes, so offsets into
/// the text stay the same, and draws a space or nothing.
fn drawable(text: &str) -> Cow<'_, str> {
    let stand_in = |c: char| match c {
        '\t' | '\n' | '\r' => None,
        '\0'..='\u{1f}' | '\u{7f}' => Some(' '),
        '\u{80}'..='\u{9f}' => Some('\u{a0}'),
        // The word joiner and a tag space draw nothing.
        '\u{fdd0}'..='\u{fdef}' => Some('\u{2060}'),
        c if (c as u32) & 0xfffe == 0xfffe => Some(if c.len_utf8() == 3 { '\u{2060}' } else { '\u{e0020}' }),
        _ => None,
    };
    if !text.chars().any(|c| stand_in(c).is_some()) {
        return Cow::Borrowed(text);
    }
    let drawn: String = text.chars().map(|c| stand_in(c).unwrap_or(c)).collect();
    debug_assert_eq!(drawn.len(), text.len());
    Cow::Owned(drawn)
}

/// Where a letter that the font lacks is looked for on Windows: the lists of cosmic-text, the
/// scripts they miss and a few fonts that cover much. After those cosmic-text tries every font,
/// and for a letter that none has it opened all of them, hundreds of megabytes, and shaped the
/// word with each one again whenever it was laid out. The fonts of the system are not tried
/// there any more, only those an app adds itself.
#[cfg(windows)]
struct Fallbacks {
    /// Every family of the system.
    forbidden: Vec<&'static str>,
}

#[cfg(windows)]
impl Fallbacks {
    /// Tried for every script after its own list, in this order.
    const COMMON: &[&str] = &[
        "Segoe UI",
        "Segoe UI Emoji",
        "Segoe UI Symbol",
        "Segoe UI Historic",
        "Cambria Math",
        "Arial Unicode MS",
        "Ebrima",
        "Nirmala UI",
        "Gadugi",
        "Microsoft YaHei UI",
        "Yu Gothic UI",
        "MS Gothic",
        "Malgun Gothic",
    ];

    fn new(db: &fontdb::Database) -> Self {
        let mut forbidden: Vec<&'static str> =
            db.faces().flat_map(|f| f.families.iter().map(|(name, _)| interned(name))).collect();
        forbidden.sort_unstable();
        forbidden.dedup();
        Self { forbidden }
    }

    /// What the lists of cosmic-text miss. Its locale here is always `en-US`, for which it gives
    /// Han the Chinese font.
    fn script(script: unicode_script::Script) -> Option<&'static [&'static str]> {
        use unicode_script::Script;
        Some(match script {
            // The rare characters beyond the first plane are in the fonts of their own.
            Script::Han => &["Microsoft YaHei UI", "SimSun-ExtB", "SimSun-ExtG", "MingLiU-ExtB", "Microsoft JhengHei UI"],
            Script::Hiragana | Script::Katakana => &["Yu Gothic", "Yu Gothic UI", "MS Gothic", "Meiryo"],
            Script::Bopomofo => &["Microsoft JhengHei UI"],
            Script::Nko => &["Ebrima"],
            Script::Syriac => &["Estrangelo Edessa", "Segoe UI Historic"],
            Script::Tai_Le => &["Microsoft Tai Le"],
            Script::New_Tai_Lue => &["Microsoft New Tai Lue"],
            Script::Phags_Pa => &["Microsoft PhagsPa"],
            Script::Ol_Chiki | Script::Sora_Sompeng => &["Nirmala UI"],
            Script::Osage => &["Gadugi"],
            Script::Buginese => &["Leelawadee UI"],
            _ => return None,
        })
    }
}

#[cfg(windows)]
impl cosmic_text::Fallback for Fallbacks {
    fn common_fallback(&self) -> &[&'static str] {
        Self::COMMON
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &self.forbidden
    }

    fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str] {
        Self::script(script)
            .unwrap_or_else(|| cosmic_text::Fallback::script_fallback(&cosmic_text::PlatformFallback, script, locale))
    }
}

/// The same name for the same family, so that a new [`TextEngine`] does not keep its own copy.
#[cfg(windows)]
fn interned(name: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::{LazyLock, Mutex};
    static NAMES: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = names.get(name) {
        return n;
    }
    let n: &'static str = Box::leak(name.into());
    names.insert(n);
    n
}

fn is_cyrillic(c: char) -> bool {
    matches!(
        c as u32,
        0x0400..=0x052F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F | 0x1E030..=0x1E08F
    )
}

/// Font weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Weight {
    /// 400.
    #[default]
    Regular,
    /// 500.
    Medium,
    /// 600.
    Semibold,
    /// 700.
    Bold,
    /// 900, for very large titles.
    Black,
}

impl Weight {
    fn value(self) -> u16 {
        match self {
            Weight::Regular => 400,
            Weight::Medium => 500,
            Weight::Semibold => 600,
            Weight::Bold => 700,
            Weight::Black => 900,
        }
    }
}

/// Horizontal alignment of wrapped lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    /// Lines start at the left edge.
    #[default]
    Left,
    /// Lines are centered.
    Center,
    /// Lines end at the right edge.
    Right,
}

/// How text is set: size, weight, font and wrapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Font size in points.
    pub size: f32,
    /// Font weight.
    pub weight: Weight,
    /// Use the monospace font.
    pub mono: bool,
    /// Wrap lines at this width in points. `None` keeps one line.
    pub wrap: Option<f32>,
    /// Alignment of wrapped lines.
    pub align: TextAlign,
    /// Distance between lines, as a multiple of the usual one.
    pub leading: f32,
}

impl TextStyle {
    /// Creates a regular, unwrapped style of `size` points.
    pub fn new(size: f32) -> Self {
        Self { size, weight: Weight::Regular, mono: false, wrap: None, align: TextAlign::Left, leading: 1.0 }
    }
    /// Sets the weight.
    pub fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self
    }
    /// Uses the monospace font.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
    /// Wraps lines at `width` points.
    pub fn wrap(mut self, width: f32) -> Self {
        self.wrap = Some(width);
        self
    }
    /// Sets the alignment of wrapped lines.
    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }
    /// Moves lines apart by a multiple of their usual distance.
    pub fn leading(mut self, leading: f32) -> Self {
        self.leading = leading;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Glyph {
    /// UTF-8 start of the shaped cluster, including preceding source lines.
    pub start: usize,
    /// Pen position in points, relative to the layout origin. `y` is the baseline.
    pub pos: Vec2,
    font: fontdb::ID,
    glyph: u16,
    weight: CtWeight,
    flags: CacheKeyFlags,
}

/// What letters that are shaped together take of a line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cell {
    /// Byte range in the source text.
    pub start: usize,
    pub end: usize,
    pub left: f32,
    pub right: f32,
    /// Read from right to left.
    pub rtl: bool,
}

impl Cell {
    /// Where the caret is before the letters and after them.
    fn edges(&self) -> (f32, f32) {
        if self.rtl { (self.right, self.left) } else { (self.left, self.right) }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub top: f32,
    pub height: f32,
    /// Byte range in the source text.
    pub start: usize,
    pub end: usize,
    /// In the order of the bytes, which text in two directions does not have on the screen.
    pub cells: Vec<Cell>,
    /// The paragraph starts on the right.
    pub rtl: bool,
}

impl Line {
    fn empty(top: f32, height: f32, at: usize) -> Self {
        Self { top, height, start: at, end: at, cells: Vec::new(), rtl: false }
    }
    /// Where the caret before byte `index` is.
    fn caret(&self, index: usize) -> f32 {
        match self.cells.iter().rev().find(|c| c.start <= index) {
            Some(c) if index >= c.end => c.edges().1,
            Some(c) => c.edges().0,
            None => self.cells.first().map_or(0.0, |c| c.edges().0),
        }
    }
}

/// Text that has been shaped and laid out. Paint it with
/// [`Painter::text`](crate::Painter::text).
#[derive(Clone, Debug)]
pub struct TextLayout {
    /// Size of the laid out text in points.
    pub size: Vec2,
    /// Font size it was laid out at.
    pub font_size: f32,
    pub(crate) glyphs: Vec<Glyph>,
    pub(crate) lines: Vec<Line>,
}

impl TextLayout {
    /// Returns the caret before byte `index` as `(x, top, height)`.
    pub fn caret(&self, index: usize) -> (f32, f32, f32) {
        for (i, l) in self.lines.iter().enumerate() {
            let last = i + 1 == self.lines.len();
            if index <= l.end || last {
                let next_starts_here = !last && self.lines[i + 1].start == index && index == l.end;
                if next_starts_here {
                    continue;
                }
                return (l.caret(index), l.top, l.height);
            }
        }
        (0.0, 0.0, self.font_size * 1.3)
    }

    /// Left and right end of what lies between two bytes, on the line the first of them is on.
    pub fn span(&self, start: usize, end: usize) -> Option<(f32, f32)> {
        let line = self.lines.iter().find(|l| l.start <= start && start < l.end)?;
        let cells = line.cells.iter().filter(|c| (start..end).contains(&c.start));
        cells.fold(None, |found, c| {
            let (a, b) = found.unwrap_or((f32::MAX, f32::MIN));
            Some((a.min(c.left), b.max(c.right)))
        })
    }

    /// What lies between two bytes as (left, right, top, height). A line with text in two directions
    /// can have several pieces.
    pub(crate) fn pieces(&self, start: usize, end: usize) -> Vec<(f32, f32, f32, f32)> {
        let mut out: Vec<(f32, f32, f32, f32)> = Vec::new();
        for l in &self.lines {
            let from = out.len();
            let mut cells: Vec<&Cell> = l.cells.iter().filter(|c| c.start < end && start < c.end).collect();
            cells.sort_by(|a, b| a.left.total_cmp(&b.left));
            for c in cells {
                match out[from..].last_mut() {
                    Some(p) if c.left <= p.1 + 0.5 => p.1 = p.1.max(c.right),
                    _ => out.push((c.left, c.right, l.top, l.height)),
                }
            }
        }
        out
    }

    /// Whether the paragraph around byte `index` starts on the right.
    pub(crate) fn rtl(&self, index: usize) -> bool {
        self.lines.iter().rev().find(|l| l.start <= index).is_some_and(|l| l.rtl)
    }

    /// Returns the byte index closest to `point`.
    pub fn hit(&self, point: Vec2) -> usize {
        let p = point;
        let Some(line) = self.lines.iter().find(|l| p.y < l.top + l.height).or(self.lines.last()) else {
            return 0;
        };
        let distance = |c: &Cell| (c.left - p.x).max(p.x - c.right).max(0.0);
        let Some(c) = line.cells.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))) else {
            return line.start;
        };
        let (before, after) = c.edges();
        if (before - p.x).abs() <= (after - p.x).abs() { c.start } else { c.end }
    }
}

/// Where a rasterized glyph lives in its atlas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AtlasEntry {
    pub uv: [f32; 4],
    pub offset: Vec2,
    pub size: Vec2,
    pub color: bool,
}

pub(crate) struct AtlasUpload {
    pub color: bool,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

struct Shelf {
    size: u32,
    x: u32,
    y: u32,
    row: u32,
}

impl Shelf {
    fn new(size: u32) -> Self {
        Self { size, x: 1, y: 1, row: 0 }
    }
    fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.x + w + 1 > self.size {
            self.x = 1;
            self.y += self.row + 1;
            self.row = 0;
        }
        if self.y + h + 1 > self.size || w + 2 > self.size {
            return None;
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.row = self.row.max(h);
        Some(at)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Glyph(CacheKey),
    Icon(Icon, u32),
}

/// Lays out text and keeps the fonts. Reach it through
/// [`Context::text`](crate::Context::text).
pub struct TextEngine {
    pub(crate) fonts: FontSystem,
    /// The fonts of the system while they are still being read, see [`Self::ready`].
    loading: Option<std::thread::JoinHandle<fontdb::Database>>,
    swash: SwashCache,
    buffer: Buffer,
    /// Layouts by key, with the frame and time they were last used.
    layouts: HashMap<u64, (Rc<TextLayout>, u64, f64)>,
    retention: f64,
    time: f64,
    atlas: HashMap<Key, Option<AtlasEntry>>,
    shelf: Shelf,
    sprite_shelf: Shelf,
    pub(crate) uploads: Vec<AtlasUpload>,
    /// Family name of the interface font. Change it after
    /// [`TextEngine::add_font`] to use your own font.
    pub sans: String,
    /// Family name for Cyrillic runs of the interface font. Empty lets the
    /// platform fallback cover them.
    pub sans_cyrillic: String,
    /// Family name of the display font for big titles (falls back to `sans`).
    pub title: String,
    /// Family name for Cyrillic runs of the display font.
    pub title_cyrillic: String,
    /// Family name of the monospace font.
    pub mono: String,
    frame: u64,
    full: bool,
    ppp: f32,
    /// Width and height of the glyph atlas in pixels.
    pub(crate) atlas_size: u32,
    /// The atlases were emptied since the renderer last uploaded, so what it
    /// shows from the last frame is no longer valid.
    pub(crate) atlas_reset: bool,
    grown: bool,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    /// Reads the system fonts and picks the interface font of the platform.
    ///
    /// The fonts are read on a thread of their own, which takes from 25 ms to a few hundred
    /// while the window and the GPU are set up. Whatever needs them first waits for the rest.
    /// [`Self::sans`], [`Self::title`] and [`Self::mono`] are empty until then, and those still
    /// empty get the fonts of the platform.
    pub fn new() -> Self {
        let read = || {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            // fontdb does not know where Android keeps them.
            #[cfg(target_os = "android")]
            db.load_fonts_dir("/system/fonts");
            db
        };
        let (now, loading) = match std::thread::Builder::new().name("fonts".into()).spawn(read) {
            Ok(h) => (None, Some(h)),
            Err(_) => (Some(read()), None),
        };
        let mut t = Self {
            fonts: FontSystem::new_with_locale_and_db("en-US".into(), fontdb::Database::new()),
            loading,
            swash: SwashCache::new(),
            buffer: Buffer::new_empty(Metrics::new(16.0, 20.0)),
            layouts: HashMap::new(),
            atlas: HashMap::new(),
            shelf: Shelf::new(ATLAS_SIZE),
            sprite_shelf: Shelf::new(SPRITE_ATLAS_SIZE),
            uploads: Vec::new(),
            title: String::new(),
            sans: String::new(),
            sans_cyrillic: String::new(),
            title_cyrillic: String::new(),
            mono: String::new(),
            frame: 0,
            full: false,
            ppp: 1.0,
            retention: 30.0,
            time: 0.0,
            atlas_size: ATLAS_SIZE,
            atlas_reset: false,
            grown: false,
        };
        if let Some(db) = now {
            t.install(db)
        }
        t
    }

    /// Waits until the fonts of the system are read, if they are not yet.
    fn ready(&mut self) {
        if let Some(h) = self.loading.take() {
            // Without them the fonts the app adds still work.
            let db = h.join().unwrap_or_else(|_| fontdb::Database::new());
            self.install(db)
        }
    }

    fn install(&mut self, db: fontdb::Database) {
        let has =
            |db: &fontdb::Database, name: &str| db.faces().any(|f| f.families.iter().any(|x| x.0 == name));
        let pick =
            |db: &fontdb::Database, names: &[&str]| names.iter().find(|n| has(db, n)).map(|n| n.to_string());
        if self.sans.is_empty() {
            // The platform's own interface font, so text matches other native apps.
            self.sans = pick(
                &db,
                &[
                    "SF Pro Text",
                    ".SF NS",
                    "Inter",
                    "Segoe UI Variable",
                    "Segoe UI",
                    "Cantarell",
                    "Noto Sans",
                    "DejaVu Sans",
                    "Arial",
                    // Android.
                    "Roboto",
                ],
            )
            .unwrap_or_else(|| "sans-serif".into());
        }
        if self.title.is_empty() {
            self.title = self.sans.clone();
        }
        if self.mono.is_empty() {
            self.mono = pick(
                &db,
                &["SF Mono", "Cascadia Mono", "Consolas", "JetBrains Mono", "Menlo", "DejaVu Sans Mono"],
            )
            .unwrap_or_else(|| "monospace".into());
        }
        #[cfg(windows)]
        let fallbacks = Fallbacks::new(&db);
        #[cfg(not(windows))]
        let fallbacks = cosmic_text::PlatformFallback;
        self.fonts = FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, fallbacks);
        self.layouts.clear();
    }

    /// Adds a font file. Its family becomes available by name.
    pub fn add_font(&mut self, bytes: Vec<u8>) {
        self.ready();
        self.fonts.db_mut().load_font_data(bytes);
        self.layouts.clear();
    }

    /// Keeps layouts that are not drawn for at least `keep`. A layout is
    /// dropped only when both this time and 240 frames have passed since it
    /// was last used. The default is 30 seconds.
    pub fn set_retention(&mut self, keep: std::time::Duration) {
        self.retention = keep.as_secs_f64();
    }

    /// Number of laid out texts in the cache.
    pub fn cached_layouts(&self) -> usize {
        self.layouts.len()
    }

    pub(crate) fn begin_frame(&mut self, ppp: f32, time: f64) {
        self.frame += 1;
        self.time = time;
        if ppp != self.ppp {
            self.ppp = ppp;
            self.layouts.clear();
            self.full = true;
        }
        if self.full {
            // Start over with an empty atlas; visible glyphs are rasterized again
            // during this frame.
            self.full = false;
            self.atlas.clear();
            self.shelf = Shelf::new(self.atlas_size);
            self.sprite_shelf = Shelf::new(SPRITE_ATLAS_SIZE);
            self.uploads.clear();
            self.atlas_reset = true;
        }
        if self.frame.is_multiple_of(240) {
            let (f, now, keep) = (self.frame, self.time, self.retention);
            // A budget keeps text that changes all the time, such as a clock,
            // from filling memory while the time limit has not passed.
            let keep = if self.layouts.len() > 20_000 { 0.0 } else { keep };
            self.layouts.retain(|_, v| f - v.1 < 240 || now - v.2 < keep);
        }
    }

    /// Lays out `text` in `style`. Results are cached.
    pub fn layout(&mut self, text: &str, style: &TextStyle) -> Rc<TextLayout> {
        let st = style;
        let mut h = std::hash::DefaultHasher::new();
        text.hash(&mut h);
        st.size.to_bits().hash(&mut h);
        st.weight.hash(&mut h);
        st.mono.hash(&mut h);
        st.wrap.map(f32::to_bits).hash(&mut h);
        st.align.hash(&mut h);
        st.leading.to_bits().hash(&mut h);
        let key = h.finish();
        if let Some((l, used, at)) = self.layouts.get_mut(&key) {
            (*used, *at) = (self.frame, self.time);
            return l.clone();
        }
        let l = Rc::new(self.shape(text, st));
        self.layouts.insert(key, (l.clone(), self.frame, self.time));
        l
    }

    fn shape(&mut self, text: &str, st: &TextStyle) -> TextLayout {
        self.ready();
        let drawn = drawable(text);
        let text: &str = &drawn;
        let ppp = self.ppp;
        let px = st.size * ppp;
        let line_h = (px * 1.28 * st.leading).round();
        let display = !st.mono
            && st.size >= 19.0
            && matches!(st.weight, Weight::Bold | Weight::Black)
            && !self.title.is_empty();
        let family = if st.mono {
            self.mono.clone()
        } else if display {
            self.title.clone()
        } else {
            self.sans.clone()
        };
        let weight = match st.weight {
            Weight::Medium => 400,
            Weight::Semibold => 700,
            Weight::Black if display => 800,
            Weight::Black => 700,
            w => w.value(),
        };
        let mut attrs = Attrs::new().family(Family::Name(&family)).weight(CtWeight(weight));
        if display && st.weight == Weight::Black {
            // Spotify's large display headings use tighter tracking.
            attrs = attrs.letter_spacing(-0.04);
        }
        let cyrillic = if st.mono {
            ""
        } else if display {
            &self.title_cyrillic
        } else {
            &self.sans_cyrillic
        };
        let has_cyrillic = !cyrillic.is_empty() && text.chars().any(is_cyrillic);
        let align = match st.align {
            TextAlign::Left => None,
            TextAlign::Center => Some(CtAlign::Center),
            TextAlign::Right => Some(CtAlign::Right),
        };
        let b = &mut self.buffer;
        b.set_metrics(Metrics::new(px, line_h));
        b.set_wrap(if st.wrap.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        b.set_size(st.wrap.map(|w| w * ppp), None);
        if has_cyrillic {
            let cyrillic_attrs = attrs.clone().family(Family::Name(cyrillic));
            let mut spans = Vec::new();
            let mut start = 0;
            let mut cyrillic_run = None;
            for (i, c) in text.char_indices() {
                let cyr = is_cyrillic(c);
                if cyrillic_run.is_some_and(|run| run != cyr) {
                    let run_attrs = if cyrillic_run == Some(true) { cyrillic_attrs.clone() } else { attrs.clone() };
                    spans.push((&text[start..i], run_attrs));
                    start = i;
                }
                cyrillic_run = Some(cyr);
            }
            if let Some(run) = cyrillic_run {
                let run_attrs = if run { cyrillic_attrs } else { attrs.clone() };
                spans.push((&text[start..], run_attrs));
            }
            b.set_rich_text(spans, &attrs, Shaping::Advanced, align);
        } else {
            b.set_text(text, &attrs, Shaping::Advanced, align);
        }
        b.shape_until_scroll(&mut self.fonts, false);

        // Byte offset of each source line in the full text.
        let mut line_start = vec![0usize];
        for (i, c) in text.char_indices() {
            if c == '\n' {
                line_start.push(i + 1);
            }
        }
        let mut glyphs = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        let mut width = 0f32;
        let mut last_line = None;
        for run in b.layout_runs() {
            last_line = Some(run.line_i);
            let base = line_start.get(run.line_i).copied().unwrap_or(0);
            let mut cells: Vec<Cell> = Vec::with_capacity(run.glyphs.len());
            let (mut start, mut end) = (usize::MAX, 0);
            for g in run.glyphs {
                glyphs.push(Glyph {
                    start: base + g.start,
                    pos: vec2(
                        (g.x + g.font_size * g.x_offset) / ppp,
                        (run.line_y + g.y - g.font_size * g.y_offset) / ppp,
                    ),
                    font: g.font_id,
                    glyph: g.glyph_id,
                    weight: g.font_weight,
                    flags: g.cache_key_flags,
                });
                let (left, right) = (g.x / ppp, (g.x + g.w) / ppp);
                match cells.last_mut() {
                    // An accent is a glyph of its own above its letter.
                    Some(c) if c.start == base + g.start => {
                        c.end = c.end.max(base + g.end);
                        (c.left, c.right) = (c.left.min(left), c.right.max(right));
                    }
                    _ => cells.push(Cell { start: base + g.start, end: base + g.end, left, right, rtl: g.level.is_rtl() }),
                }
                start = start.min(base + g.start);
                end = end.max(base + g.end);
            }
            let last_x = run.glyphs.last().map_or(0.0, |g| (g.x + g.w) / ppp);
            if start == usize::MAX {
                start = base;
                end = base;
            }
            cells.sort_by_key(|c| c.start);
            width = width.max(last_x - run.glyphs.first().map_or(0.0, |g| g.x / ppp).min(0.0));
            lines.push(Line { top: run.line_top / ppp, height: run.line_height / ppp, start, end, cells, rtl: run.rtl });
        }
        // cosmic-text lays out the empty line after a final newline itself;
        // add it only when it did not.
        if text.ends_with('\n') && last_line.is_none_or(|i| i + 1 < line_start.len()) {
            let top = lines.last().map_or(0.0, |l| l.top + l.height);
            lines.push(Line::empty(top, line_h / ppp, text.len()));
        }
        if lines.is_empty() {
            lines.push(Line::empty(0.0, line_h / ppp, 0));
        }
        if let (Some(w), true) = (st.wrap, st.align != TextAlign::Left) {
            width = w;
        }
        let height = lines.last().map_or(line_h / ppp, |l| l.top + l.height);
        TextLayout { size: vec2(width, height), font_size: st.size, glyphs, lines }
    }

    /// Rasterize (or fetch) a glyph drawn at pixel position `pos`. Returns the
    /// entry plus the integer pixel origin.
    pub(crate) fn glyph(&mut self, g: &Glyph, px: f32, pos: Vec2) -> Option<(AtlasEntry, Vec2)> {
        let (key, x, y) = CacheKey::new(g.font, g.glyph, px, (pos.x, pos.y), g.weight, g.flags);
        let k = Key::Glyph(key);
        let origin = vec2(x as f32, y as f32);
        if let Some(e) = self.atlas.get(&k) {
            return e.map(|e| (e, origin));
        }
        self.ready();
        let entry = self.swash.get_image_uncached(&mut self.fonts, key).and_then(|img| {
            let p = img.placement;
            if p.width == 0 || p.height == 0 {
                return None;
            }
            let color = matches!(img.content, SwashContent::Color);
            let data = match img.content {
                SwashContent::SubpixelMask => img.data.as_chunks::<4>().0.iter().map(|c| c[1]).collect(),
                _ => img.data,
            };
            self.insert(color, p.width, p.height, &data, vec2(p.left as f32, -p.top as f32))
        });
        self.atlas.insert(k, entry);
        entry.map(|e| (e, origin))
    }

    /// Icon rasterized at `px` by `px` pixels.
    pub(crate) fn icon(&mut self, icon: Icon, px: u32) -> Option<AtlasEntry> {
        let k = Key::Icon(icon, px);
        if let Some(e) = self.atlas.get(&k) {
            return *e;
        }
        let (data, w, h) = icon.rasterize(px);
        let entry = self.insert(false, w, h, &data, Vec2::ZERO);
        self.atlas.insert(k, entry);
        entry
    }

    fn insert(&mut self, color: bool, w: u32, h: u32, data: &[u8], offset: Vec2) -> Option<AtlasEntry> {
        let mut place = if color { self.sprite_shelf.allocate(w, h) } else { self.shelf.allocate(w, h) };
        if place.is_none() && !color && self.atlas_size < MAX_ATLAS_SIZE {
            self.grow_atlas();
            place = self.shelf.allocate(w, h);
        }
        let size = if color { SPRITE_ATLAS_SIZE } else { self.atlas_size } as f32;
        let Some((x, y)) = place else {
            self.full = true;
            return None;
        };
        // Shelf leaves a one-texel gutter. On a repack the GPU texture still
        // contains the old pixels there. Clear the shared gutter as part of
        // this upload so linear filtering never samples a previous neighbor.
        let channels = if color { 4 } else { 1 };
        let row = w as usize * channels;
        let stride = row + 2 * channels;
        let mut padded = vec![0; stride * (h as usize + 2)];
        for (src, dst) in data.chunks_exact(row).zip(padded[stride..].chunks_exact_mut(stride)) {
            dst[channels..channels + row].copy_from_slice(src);
        }
        self.uploads.push(AtlasUpload {
            color, x: x - 1, y: y - 1, w: w + 2, h: h + 2, data: padded,
        });
        Some(AtlasEntry {
            uv: [x as f32 / size, y as f32 / size, (x + w) as f32 / size, (y + h) as f32 / size],
            offset,
            size: vec2(w as f32, h as f32),
            color,
        })
    }

    /// Doubles the glyph atlas instead of emptying it. Glyphs keep their
    /// pixels in the top left quarter; the renderer copies them over.
    fn grow_atlas(&mut self) {
        self.grown = true;
        self.atlas_size *= 2;
        self.shelf.size = self.atlas_size;
        for e in self.atlas.values_mut().flatten() {
            if !e.color {
                e.uv = e.uv.map(|v| v * 0.5);
            }
        }
    }

    /// The atlas grew during this frame.
    pub(crate) fn take_grown(&mut self) -> bool {
        std::mem::take(&mut self.grown)
    }

    /// The atlas overflowed during this frame; it is rebuilt on the next one.
    pub(crate) fn needs_rebuild(&self) -> bool {
        self.full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn icon_edges_survive_atlas_reuse() {
        use crate::prelude::*;
        struct Buttons(bool);
        impl App for Buttons {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                if self.0 {
                    ctx.text.insert(false, 128, 24, &[255; 128 * 24], Vec2::ZERO);
                    return;
                }
                for (i, glyph) in [Icon::Play, Icon::Pause, Icon::ChevronLeft].into_iter().enumerate() {
                    let at = vec2(20.25 + 40. * i as f32, 20.25);
                    ctx.background().icon(at, 18.7, glyph, Color::WHITE);
                }
            }
        }
        let mut host = crate::headless::Headless::new(120, 40, 1.).unwrap();
        host.ctx.clear_color = Color::black(1.);
        host.step(&mut Buttons(false), 0.016, &[]);
        let clean = host.pixels();
        host.ctx.text.full = true;
        host.step(&mut Buttons(true), 0.016, &[]);
        host.ctx.text.full = true;
        host.step(&mut Buttons(false), 0.016, &[]);
        let changed = host.pixels().iter().zip(&clean).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 0, "neighbor pixels leaked into the filtered icon");
    }

    #[test]
    fn what_no_font_draws_gets_a_stand_in_of_the_same_length() {
        assert!(matches!(drawable("Hello\tworld\r\n¿Qué? 夜 🔥"), Cow::Borrowed(_)));
        for (text, drawn) in [
            ("a\0b\u{1f}c\u{7f}", "a b c "),
            ("a\u{85}b", "a\u{a0}b"),
            ("\u{fdd0}\u{ffff}x\u{1fffe}", "\u{2060}\u{2060}x\u{e0020}"),
            ("line\nnext\ttab", "line\nnext\ttab"),
        ] {
            assert_eq!(drawable(text), drawn);
            assert_eq!(drawable(text).len(), text.len(), "{text:?}");
        }
        // The offsets still point into the text as it was given.
        let mut t = TextEngine::new();
        let l = t.layout("a\u{1}b", &TextStyle::new(16.0));
        assert!(l.caret(2).0 > l.caret(1).0);
    }

    #[test]
    fn the_fonts_of_the_system_are_read_meanwhile() {
        let mut t = TextEngine::new();
        assert!(t.loading.is_some());
        t.sans = "Own".into();
        t.ready();
        assert!(t.loading.is_none());
        assert_eq!((t.sans.as_str(), t.title.as_str()), ("Own", "Own"));
        assert!(!t.mono.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_letter_no_font_has_does_not_open_every_font() {
        let mut t = TextEngine::new();
        t.ready();
        let opened = |t: &TextEngine| {
            t.fonts.db().faces().filter(|f| matches!(f.source, fontdb::Source::SharedFile(..))).count()
        };
        for text in ["\u{e000}", "\u{f0000}", "\u{30000}x", "Hi \u{1fa70}"] {
            t.layout(text, &TextStyle::new(16.0));
        }
        let faces = t.fonts.db().faces().count();
        assert!(opened(&t) < 30, "{} of {faces} fonts opened", opened(&t));
        // N'Ko had no list of its own.
        let has = |name: &str| t.fonts.db().faces().any(|f| f.families.iter().any(|x| x.0 == name));
        if has("Ebrima") {
            let l = t.layout("ߒߞߏ", &TextStyle::new(16.0));
            assert!(l.glyphs.iter().all(|g| g.glyph != 0), "N'Ko is drawn with Ebrima");
        }
    }

    #[test]
    fn caret_and_hit_agree() {
        let mut t = TextEngine::new();
        let l = t.layout("Hello glass", &TextStyle::new(16.0));
        for i in 0..=11 {
            let (x, top, h) = l.caret(i);
            assert_eq!(l.hit(vec2(x, top + h * 0.5)), i);
        }
    }

    #[test]
    fn a_span_covers_its_bytes_and_stays_on_the_line() {
        let mut t = TextEngine::new();
        let l = t.layout("Hello glass\nab", &TextStyle::new(16.0));
        let (a, b) = l.span(6, 11).unwrap();
        assert_eq!((a, b), (l.caret(6).0, l.caret(11).0));
        assert_eq!(l.span(6, 14), l.span(6, 11));
        assert_eq!(l.span(12, 13).unwrap().0, 0.0);
        assert_eq!(l.span(14, 15), None);
        // From right to left the first letter is on the right.
        let l = t.layout("שלום", &TextStyle::new(16.0));
        assert!(l.span(0, 2).unwrap().0 > l.span(2, 4).unwrap().0);
    }

    #[test]
    fn the_caret_follows_the_direction_of_the_text() {
        let mut t = TextEngine::new();
        let l = t.layout("\u{5d0}", &TextStyle::new(16.0));
        assert!(l.rtl(0) && l.caret(0).0 > l.caret(2).0, "one letter starts on its right");
        let l = t.layout("\u{5e9}\u{5dc}\u{5d5}\u{5dd}", &TextStyle::new(16.0));
        for i in [0, 2, 4, 6, 8] {
            let (x, top, h) = l.caret(i);
            assert_eq!(l.hit(vec2(x, top + h * 0.5)), i);
            assert!(i == 0 || x < l.caret(i - 2).0);
        }
        assert_eq!(l.hit(vec2(-9.0, 1.0)), 8, "the text ends on the left");

        // Latin letters around it keep their order, so what is selected can be in two pieces.
        let l = t.layout("ab \u{5d0}\u{5d1} cd", &TextStyle::new(16.0));
        assert!(!l.rtl(0));
        assert_eq!(l.pieces(0, l.lines[0].end).len(), 1);
        assert_eq!(l.pieces(0, 5).len(), 2, "the first Hebrew letter is not next to the Latin ones");
        let (left, right) = l.span(3, 5).unwrap();
        assert_eq!(l.hit(vec2(right - 0.5, 1.0)), 3);
        assert_eq!(l.hit(vec2(left + 0.5, 1.0)), 5);
    }

    #[test]
    fn multi_line_offsets() {
        let mut t = TextEngine::new();
        let l = t.layout("ab\ncd", &TextStyle::new(16.0));
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.caret(3).1, l.lines[1].top);
        assert_eq!(l.hit(vec2(0.0, l.lines[1].top + 1.0)), 3);
    }

    #[test]
    fn caret_after_a_final_newline_sits_on_the_next_line() {
        let mut t = TextEngine::new();
        let l = t.layout("ab\n", &TextStyle::new(16.0));
        assert_eq!(l.lines.len(), 2);
        let typed = t.layout("ab\nc", &TextStyle::new(16.0));
        assert_eq!(l.caret(3).1, typed.caret(3).1);
        assert_eq!(l.size.y, typed.size.y);
    }

    #[test]
    fn layout_is_cached() {
        let mut t = TextEngine::new();
        let a = t.layout("same", &TextStyle::new(14.0));
        let b = t.layout("same", &TextStyle::new(14.0));
        assert!(Rc::ptr_eq(&a, &b));
    }
}
