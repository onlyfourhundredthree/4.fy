use super::*;
use rust_glass::{paint::Painter, widgets::press::PressEffect};
use std::{borrow::Cow, hash::Hash};
pub const WHITE: Color = Color::hex(0xfaf9ff);
pub const MUTED: Color = Color::hex(0xb9b7cb);
pub const FAINT: Color = Color::hex(0x9896af);
pub const ACCENT: Color = Color::hex(0xc0adff);
pub const INK: Color = Color::hex(0x1b1033);
pub const PINK: Color = Color::hex(0xff83ac);
/// The glass version while no style says otherwise. [`WHITE`], [`MUTED`], [`FAINT`] and [`INK`] stand
/// for these where text is drawn, and [`ACCENT`] for the color of the song, see [`css::set_cover`].
pub const GLASS_TEXT: Color = Color::hex(0xffffff);
pub const GLASS_MUTED: Color = Color::hex(0xbdbbbc);
pub const GLASS_FAINT: Color = Color::hex(0x9b999b);
pub const GLASS_INK: Color = Color::hex(0x141416);
/// Its background where there is no cover, from top to bottom, and the veil over a cover.
pub const GLASS_GROUND: (Color, Color) = (Color::hex(0x26272d), Color::hex(0x0d0d10));
pub const GLASS_VEIL: Color = Color::hex(0x0c0c10);
/// Stands in for the color of a cover while there is none.
pub const CALM: u32 = 0x4a6a96;
/// The light behind what is there before any song: the first start, signing in and the installer.
pub const DUSK: u32 = 0xc46a42;
pub const SPOTIFY_GREEN: Color = Color::hex(0x1ed760);
/// Buttons that delete or end something.
pub const DANGER: Color = Color::hex(0xff3b48);
pub const UV: Rect = rect(0., 0., 1., 1.);
pub fn accent_color() -> Color {
    css::active().accent.unwrap_or_else(css::cover)
}
pub fn text_color() -> Color {
    css::active().text.unwrap_or(GLASS_TEXT)
}
pub fn muted_color() -> Color {
    css::active().muted.unwrap_or(GLASS_MUTED)
}
pub fn faint_color() -> Color {
    css::active().faint.unwrap_or(GLASS_FAINT)
}
pub fn ink_color() -> Color {
    css::active().ink.unwrap_or(GLASS_INK)
}
/// What went wrong, and what cannot be undone.
pub fn warn_color() -> Color {
    if css::spotify() { PINK } else { Color::hex(0xff9086) }
}
/// What was downloaded has this color.
pub fn done_color() -> Color {
    if css::spotify() { SPOTIFY_GREEN } else { accent_color() }
}
/// A light shade of the color of a cover, for what should stand out on the glass.
pub fn accent_of(color: u32) -> Color {
    let (hue, sat, _) = Color::hex(color).to_hsv();
    // A cover without colors has no hue to go by.
    if sat < 0.07 { Color::hex(0xe4e4e8) } else { Color::from_hsv(hue, (sat * 0.8).clamp(0.24, 0.42), 1.) }
}
/// Sizes and glass of the layout, in points. The lab build changes them while the app runs.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "lab", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "lab", serde(default))]
pub struct Look {
    /// Blur radius of glass.
    pub blur: f32,
    /// How milky glass is, from 0 to 1.
    pub tint: f32,
    /// Brightest the artwork behind text may get, from 0 to 255. 54 keeps grey text at 4.5:1,
    /// also on a tile.
    pub light: f32,
    /// Corner radius of panels.
    pub radius: f32,
    /// Space around and between panels.
    pub gap: f32,
    /// Width of the library and of the inspector.
    pub side: f32,
    /// Height of a track row.
    pub row: f32,
    /// Width of a cover in a shelf.
    pub card: f32,
    /// Space between covers.
    pub space: f32,
}
impl Default for Look {
    fn default() -> Self {
        Self { blur: 28., tint: 0.22, light: 54., radius: 20., gap: 12., side: 304., row: 52., card: 155., space: 18. }
    }
}
impl Look {
    /// A version without any theme.
    pub fn usual(skin: Skin) -> Self {
        match skin {
            Skin::Glass => Self::default(),
            Skin::Island => Self { radius: 28., gap: 18., side: 340., row: 56., card: 180., space: 20., ..Self::default() },
            Skin::Spotify => Self { radius: 8., gap: 8., side: 320., row: 50., space: 20., ..Self::default() },
        }
    }
    /// With the sizes of the theme, and what the listener changed about the glass over them.
    pub fn of(skin: Skin, glass: &glass::GlassStyle) -> Self {
        let (t, usual) = (css::active(), Self::usual(skin));
        let round = glass.radius().filter(|_| skin != Skin::Spotify);
        Self {
            radius: round.or(t.radius).unwrap_or(usual.radius),
            gap: t.gap.unwrap_or(usual.gap),
            side: t.library_width.unwrap_or(usual.side),
            row: t.row_height.unwrap_or(usual.row),
            card: t.cover_size.unwrap_or(usual.card),
            space: t.cover_space.unwrap_or(usual.space),
            ..usual
        }
    }
    pub fn apply(&self, ctx: &mut Context) {
        (ctx.theme.thick, ctx.theme.regular) = glass::materials();
        ctx.theme.thick.blur = self.blur;
        ctx.theme.regular.blur = self.blur * 0.75;
        ctx.theme.glass_tint = self.tint;
        ctx.theme.flat = css::spotify().then_some(Color::hex(0x282828));
    }
}
pub fn glow(ctx: &mut Context) -> ImageId {
    let mut pixels = Vec::with_capacity(256 * 256 * 4);
    for i in 0..65536 {
        let x = (i % 256) as f32 / 127.5 - 1.;
        let y = (i / 256) as f32 / 127.5 - 1.;
        let a = (1. - x * x - y * y).max(0.).powi(3);
        pixels.extend_from_slice(&[255, 255, 255, (255. * a) as u8])
    }
    ctx.add_image(256, 256, pixels)
}
pub fn background(ctx: &mut Context, g: ImageId, color: u32) {
    background_bleed(ctx, g, glow_color(color), 0.);
}
/// The glow of a background for a color of a cover, which may be dull.
pub fn glow_color(color: u32) -> Color {
    let (hue, sat, _) = Color::hex(color).to_hsv();
    Color::from_hsv(hue, sat.max(0.52), 0.84)
}
pub fn background_bleed(ctx: &mut Context, g: ImageId, c: Color, bleed: f32) {
    let s = ctx.screen;
    let (w, h) = (s.width(), s.height());
    let theme = css::active();
    let top = theme.bg_top.unwrap_or(GLASS_GROUND.0);
    let bottom = theme.bg_bottom.unwrap_or(GLASS_GROUND.1);
    let glow_col = theme.bg_glow.unwrap_or_else(|| c.fade(0.3));
    let mut p = ctx.background();
    p.gradient(s.expand(bleed), 0., top, bottom, vec2(0.25, 1.));
    // The island version has its light around the player.
    if glow_col.a > 0.001 && !css::island() {
        p.image(
            Rect::from_center_size(vec2(w * 0.68, h * 0.04), vec2(w * 1.7, h * 1.6)),
            0.,
            g,
            UV,
            glow_col,
        );
    }
}
pub fn welcome_panel(id: impl Hash, screen: Rect, t: f32, offset: f32) -> Panel {
    // A phone is narrower than the card.
    let area = Rect::from_center_size(
        screen.center() + vec2(0., offset + 15. * (1. - t)),
        vec2(534f32.min(screen.width() - 24.), 422.),
    );
    Panel::new(id, area).corner(36.).padding(29.).presence(t)
}

pub fn welcome_header(ui: &mut Ui, title: &str, subtitle: &str, t: f32, busy: bool) {
    let a = ui.available();
    let w = a.width();
    let area = sub(a, 0., 0., w, 58.);
    let time = (ui.ctx.time % 3600.) as f32;
    let moving = !ui.ctx.theme.reduce_motion;
    if moving && ui.ctx.input.focused {
        ui.ctx.request_repaint_after(Duration::from_millis(if ui.ctx.quality_in_effect().at_most_low() {
            66
        } else {
            33
        }));
    }
    let mut p = ui.painter();
    for i in -19i32..=19 {
        let n = i.abs() as f32;
        if n <= 2. {
            continue; // The Fourify mark stands there.
        }
        // Stagger the peaks on each side without moving the mark.
        let level = if moving {
            let phase = time * 6. + i as f32 * 0.18;
            let wave = (phase - n * 0.72).sin();
            let beat = (phase * 1.91 + n * 1.53).sin();
            (0.53 + 0.29 * wave + 0.18 * beat).powi(2)
        } else {
            (n * 0.74).sin().powi(2) * 0.68
        };
        let (x, height, alpha) = (
            i.signum() as f32 * (24. + 10. * n),
            (5. + level * if busy { 35. } else { 29. }) * (0.25 + 0.75 * t),
            (20. - n) * (0.026 + 0.015 * level),
        );
        let bar = Rect::from_center_size(area.center() + vec2(x, 0.), vec2(4., height));
        p.gradient(
            bar,
            Corner::Capsule,
            accent_color().fade(alpha),
            accent_color().fade(alpha),
            vec2(0.2, 1.),
        );
    }
    drop(p);
    fourify_mark(ui, area.center(), 58.);
    center(ui, sub(a, 0., 66., w, 38.), title, 30., Weight::Bold, WHITE);
    center(ui, sub(a, 0., 105., w, 24.), subtitle, 14., Weight::Medium, MUTED);
}

/// The logo in `assets/fourify_logo_256.png`, built into the program.
pub const LOGO_PNG: &[u8] = include_bytes!("../../../assets/fourify_logo_256.png");

/// The Fourify logo, `size` points wide, from [`LOGO_PNG`]. It is uploaded once and kept as long as
/// something draws it.
pub fn fourify_mark(ui: &mut Ui, center: Vec2, size: f32) {
    let key = Id::new("fourify-logo");
    let logo = match ui.ctx.try_get::<ImageId>(key) {
        Some(id) => id,
        None => {
            let Ok(img) = image::load_from_memory(LOGO_PNG) else { return };
            let img = img.into_rgba8();
            let id = ui.ctx.add_image(img.width(), img.height(), img.into_raw());
            ui.ctx.set(key, id);
            id
        }
    };
    ui.painter().image(Rect::from_center_size(center, vec2(size, size)), 0., logo, UV, Color::WHITE);
}

pub fn row(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate(vec2(ui.available_width(), h))
}
pub fn sub(a: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
    rect(a.left() + x, a.top() + y, w, h)
}
fn themed_text_color(c: Color) -> Color {
    match c {
        WHITE => text_color(),
        MUTED => muted_color(),
        FAINT => faint_color(),
        ACCENT => accent_color(),
        INK => ink_color(),
        c => c,
    }
}
pub fn text(ui: &mut Ui, a: Rect, s: &str, size: f32, weight: Weight, c: Color) {
    draw_text(ui, a, s, size, weight, themed_text_color(c), false)
}
pub fn center(ui: &mut Ui, a: Rect, s: &str, size: f32, weight: Weight, c: Color) {
    draw_text(ui, a, s, size, weight, themed_text_color(c), true)
}
/// `s` cut to `w` with an ellipsis, or nothing when it fits as it is.
pub fn fitted(ui: &mut Ui, s: &str, style: &TextStyle, w: f32) -> Option<std::rc::Rc<String>> {
    if ui.layout_text(s, style).size.x <= w + 0.05 {
        return None;
    }
    let id = Id::new(("fit", s, style.size.to_bits(), style.weight, w.to_bits()));
    Some(ui
        .ctx
        .try_get::<std::rc::Rc<String>>(id)
        .unwrap_or_else(|| {
            let (mut low, mut high) = (0, s.chars().count());
            while low < high {
                let n = (low + high).div_ceil(2);
                let t = format!("{}…", s.chars().take(n).collect::<String>());
                if ui.layout_text(&t, style).size.x <= w.floor() {
                    low = n
                } else {
                    high = n - 1
                }
            }
            let t = std::rc::Rc::new(format!("{}…", s.chars().take(low).collect::<String>()));
            ui.ctx.set(id, t.clone());
            t
        }))
}
/// A line of text in just this color. [`text`] and [`center`] take that of the theme for ours.
pub fn draw_text(ui: &mut Ui, a: Rect, s: &str, size: f32, weight: Weight, c: Color, mid: bool) {
    if s.is_empty() || a.width() < 4. || !a.intersects(&ui.clip) {
        return;
    }
    let style = TextStyle::new(size).weight(weight);
    let s = s.lines().next().unwrap_or("");
    let short = fitted(ui, s, &style, a.width());
    let l = ui.layout_text(short.as_ref().map_or(s, |t| t.as_str()), &style);
    let x = if mid {
        a.center().x - l.size.x * 0.5
    } else {
        a.left()
    };
    ui.painter().text(
        vec2(x.round(), (a.center().y - l.size.y * 0.5).round()),
        &l,
        c,
    )
}
/// Draws clickable text that highlights and underlines on hover.
pub fn link_text_ex(
    ui: &mut Ui,
    key: impl Hash,
    a: Rect,
    label: &str,
    size: f32,
    weight: Weight,
    base: Color,
) -> (bool, bool) {
    if label.is_empty() || a.width() < 2. {
        return (false, false);
    }
    let w = ui.ctx.measure(label, size, weight).x.min(a.width());
    if w < 2. {
        return (false, false);
    }
    let b = rect(a.left(), a.top(), w, a.height());
    let (r, h) = hit(ui, key, b, label);
    let base = themed_text_color(base);
    let accent = accent_color();
    let c = base.lerp(accent, h);
    draw_text(ui, b, label, size, weight, c, false);
    if h > 0.01 {
        let y = a.center().y + size * 0.52 + 1.;
        ui.painter().line(
            vec2(b.left(), y),
            vec2(b.right(), y),
            1.25,
            accent.fade(h.min(1.)),
        );
    }
    (r.clicked(), r.secondary_clicked)
}

pub struct ArtistHit {
    pub artist: ArtistRef,
    pub secondary: bool,
}

/// Renders a comma-separated artist line with individual hoverable links.
/// Returns the activated artist and whether it was a secondary (right) click.
pub fn artist_links(
    ui: &mut Ui,
    id: Id,
    a: Rect,
    artists: &[ArtistRef],
    fallback: &str,
    size: f32,
    weight: Weight,
    base: Color,
    targets: &mut Vec<(Rect, ArtistRef)>,
) -> Option<ArtistHit> {
    if artists.is_empty() {
        text(ui, a, i18n::label(fallback), size, weight, base);
        return None;
    }
    let base = themed_text_color(base);
    let mut clicked = None;
    let mut x = a.left();
    let style = TextStyle::new(size).weight(weight);
    let sep_w = ui.ctx.measure(", ", size, weight).x;
    for (i, ar) in artists.iter().enumerate() {
        if i > 0 {
            if a.right() - x < sep_w + 2. {
                break;
            }
            let l = ui.layout_text(", ", &style);
            let y = (a.center().y - l.size.y * 0.5).round();
            ui.painter().text(vec2(x.round(), y), &l, base);
            x += sep_w;
        }
        let max_w = a.right() - x;
        if max_w < 2. {
            break;
        }
        let w = ui.ctx.measure(&ar.name, size, weight).x;
        let b = rect(x, a.top(), w.min(max_w), a.height());
        let clickable = ar.uri.starts_with("spotify:") && !local_files::is_local_uri(&ar.uri);
        if clickable {
            targets.push((b, ar.clone()));
            let (left, right) =
                link_text_ex(ui, id.with(("artist", i)), b, &ar.name, size, weight, base);
            if left || right {
                clicked = Some(ArtistHit {
                    artist: ar.clone(),
                    secondary: right,
                });
            }
        } else {
            draw_text(ui, b, &ar.name, size, weight, base, false);
        }
        x += w;
        if w > max_w + 0.5 {
            break;
        }
    }
    clicked
}

/// Verified seal with a transparent check cutout, mint-green as in Spotify or in the accent.
pub fn verified_badge(ui: &mut Ui, center: Vec2, size: f32) {
    let color = if css::spotify() { Color::hex(0xc5f0c9) } else { accent_color() };
    ui.painter().icon(center, size, Icon::VerifiedBadge, color);
}

/// The seal of a profile, blue with a white check.
pub fn profile_badge(ui: &mut Ui, center: Vec2, size: f32) {
    let mut p = ui.painter();
    p.fill(Rect::from_center_size(center, Vec2::splat(size * 0.62)), Corner::Capsule, Color::WHITE);
    p.icon(center, size, Icon::VerifiedBadge, Color::hex(0x0d72ea));
}

/// Draws the explicit-content badge at the start of `a` and returns the
/// horizontal offset for the following text.
pub fn explicit_badge(ui: &mut Ui, a: Rect) -> f32 {
    let badge = rect(a.left(), a.center().y - 9., 19., 18.);
    ui.painter().fill(badge, 5.5, Color::white(0.26));
    center(ui, badge, "E", 12.5, Weight::Bold, WHITE);
    24.
}

#[derive(Clone)]
pub struct BioWord {
    pub text: String,
    pub uri: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub semibold: bool,
}

pub struct BioLayout {
    pub words: Vec<BioWord>,
    pub height: f32,
    pub line_h: f32,
}

/// Parses Spotify biography HTML into paragraphs of inline text/link segments.
pub fn parse_bio_blocks(html: &str) -> Vec<Vec<(String, Option<String>)>> {
    let mut runs: Vec<(String, Option<String>)> = Vec::new();
    let mut link: Option<String> = None;
    let mut i = 0usize;
    let mut plain = String::new();
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with("<a ") || rest.starts_with("<a>") {
            if !plain.is_empty() {
                runs.push((decode_entities(&plain), link.take()));
                plain.clear();
            }
            let Some(end) = rest.find('>') else {
                break;
            };
            let tag = &rest[..end];
            let href = tag.find("href=\"").and_then(|p| {
                let after = &tag[p + 6..];
                after.find('"').map(|e| after[..e].to_string())
            });
            link = href;
            i += end + 1;
        } else if rest.starts_with("</a>") {
            if !plain.is_empty() {
                runs.push((decode_entities(&plain), link.take()));
                plain.clear();
            }
            link = None;
            i += 4;
        } else if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                i += end + 1;
            } else {
                break;
            }
        } else {
            let next = rest.find('<').unwrap_or(rest.len());
            plain.push_str(&rest[..next]);
            i += next;
        }
    }
    if !plain.is_empty() {
        runs.push((decode_entities(&plain), link));
    } else if let Some(u) = link {
        // Nothing after an unclosed link tag.
        let _ = u;
    }
    let mut blocks: Vec<Vec<(String, Option<String>)>> = Vec::new();
    let mut cur: Vec<(String, Option<String>)> = Vec::new();
    for (text, uri) in runs {
        let mut parts = text.split('\n').peekable();
        while let Some(part) = parts.next() {
            let clean = part.trim_end_matches('\r');
            if !clean.is_empty() {
                if let Some(last) = cur.last_mut().filter(|(_, u)| *u == uri) {
                    last.0.push_str(clean);
                } else {
                    cur.push((clean.to_string(), uri.clone()));
                }
            }
            if parts.peek().is_some() && !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    blocks
}

/// Lays out biography HTML with bold clickable inline links.
pub fn bio_layout(ui: &mut Ui, html: &str, width: f32) -> BioLayout {
    let size = 14.;
    let line_h = size * 1.42;
    let para_gap = size * 0.62;
    let space_w = ui.ctx.measure(" ", size, Weight::Regular).x.max(3.2);
    let blocks = parse_bio_blocks(html);
    let mut words = Vec::new();
    let mut y = 0f32;
    let mut first_block = true;
    let width = width.max(40.);
    for block in blocks {
        if !first_block {
            y += para_gap;
        }
        first_block = false;
        let mut tokens: Vec<(String, Option<String>, bool)> = Vec::new();
        let mut space = false;
        for (text, uri) in &block {
            let mut word = String::new();
            for ch in text.chars() {
                if ch.is_whitespace() {
                    if !word.is_empty() {
                        tokens.push((std::mem::take(&mut word), uri.clone(), space));
                    }
                    space = true;
                } else {
                    word.push(ch);
                }
            }
            if !word.is_empty() {
                tokens.push((word, uri.clone(), space));
                space = false;
            }
        }
        let mut x = 0f32;
        let mut line_has = false;
        for (word, uri, space_before) in tokens {
            let semibold = uri.is_some();
            let weight = if semibold {
                Weight::Semibold
            } else {
                Weight::Regular
            };
            let ww = ui.ctx.measure(&word, size, weight).x;
            let sp = if space_before && line_has {
                space_w
            } else {
                0.
            };
            if line_has && x + sp + ww > width {
                y += line_h;
                x = 0.;
            } else if line_has {
                x += sp;
            }
            words.push(BioWord {
                text: word,
                uri: uri.filter(|u| u.starts_with("spotify:") || u.starts_with("http")),
                x,
                y,
                width: ww,
                semibold,
            });
            x += ww;
            line_has = true;
        }
        if line_has {
            y += line_h;
        }
    }
    BioLayout {
        words,
        height: y.max(line_h),
        line_h,
    }
}

/// Draws a biography layout at `origin`. Returns a clicked link URI, if any.
pub fn draw_bio(
    ui: &mut Ui,
    id: Id,
    origin: Vec2,
    layout: &BioLayout,
    base: Color,
) -> Option<String> {
    let size = 14.;
    let mut clicked = None;
    for (i, w) in layout.words.iter().enumerate() {
        let style = TextStyle::new(size).weight(if w.semibold {
            Weight::Semibold
        } else {
            Weight::Regular
        });
        let l = ui.layout_text(&w.text, &style);
        let pos = vec2((origin.x + w.x).round(), (origin.y + w.y).round());
        if let Some(uri) = &w.uri {
            let a = rect(
                origin.x + w.x,
                origin.y + w.y,
                w.width.max(2.),
                layout.line_h,
            );
            let (r, h) = hit(ui, id.with(("bio-link", i)), a, &w.text);
            let c = text_color().lerp(accent_color(), h);
            ui.painter().text(pos, &l, c);
            if h > 0.01 {
                let y = origin.y + w.y + size * 1.16;
                ui.painter().line(
                    vec2(a.left(), y),
                    vec2(a.left() + a.width(), y),
                    1.2,
                    accent_color().fade(h.min(1.)),
                );
            }
            if r.clicked() {
                clicked = Some(uri.clone());
            }
        } else {
            ui.painter().text(pos, &l, base);
        }
    }
    clicked
}

/// Tells screen readers that the text in `a` is a title, so that they can jump to it.
pub fn mark_heading(ui: &mut Ui, a: Rect, s: &str) {
    let id = ui.make_id(("heading", s));
    if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Heading, a) {
        n.label(s);
    }
}
pub fn heading(ui: &mut Ui, s: &str) {
    let a = row(ui, 35.);
    mark_heading(ui, a, s);
    text(ui, a, s, 22., Weight::Bold, WHITE)
}
pub fn para(ui: &mut Ui, s: &str) {
    if !s.is_empty() {
        ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
    }
}
pub fn hit(ui: &mut Ui, key: impl Hash, a: Rect, label: &str) -> (Response, f32) {
    let id = ui.make_id(key);
    let r = ui.interact(id, a, Sense::Click);
    if r.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    ui.focusable(id);
    if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Button, a) {
        n.label(label);
    }
    let t = ui
        .ctx
        .animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
    ui.focus_ring(id, a, 12.);
    if r.clicked() {
        ui.ctx.set(Id::new("pressed-button"), (ui.ctx.frame, a));
    }
    (r, t)
}
/// What was pressed in this frame, for a menu to grow from.
pub fn pressed_button(ctx: &mut Context) -> Option<Rect> {
    let (frame, a): (u64, Rect) = ctx.try_get(Id::new("pressed-button"))?;
    (frame == ctx.frame).then_some(a)
}
/// [`hit`] for a line of a list, which also shows that the keyboard is on it.
pub fn hit_line(ui: &mut Ui, key: impl Hash, a: Rect, label: &str) -> (Response, f32) {
    let (r, h) = hit(ui, key, a, label);
    let on = ui.ctx.shows_focus(r.id);
    (r, if on { 1. } else { h })
}
pub fn press(ui: &mut Ui, r: &Response) -> f32 {
    ui.ctx
        .animate_bool(r.id.with("down"), r.held, Tuning::PRESS)
}
pub fn surface(ui: &mut Ui, a: Rect, r: f32, t: f32) {
    let theme = css::active();
    let op = theme.surface_opacity.unwrap_or(1.0);
    let top = theme
        .surface_bg
        .unwrap_or_else(|| Color::white(0.105 + t * 0.082))
        .fade(op);
    let bottom = theme
        .surface_bg_bottom
        .or(theme.surface_bg)
        .unwrap_or_else(|| Color::white(0.05 + t * 0.07))
        .fade(op);
    let border = theme
        .surface_border
        .unwrap_or_else(|| Color::white(0.105 + t * 0.10))
        .fade(op);
    let mut p = ui.painter();
    p.gradient(a, r, top, bottom, vec2(0.4, 1.));
    p.stroke(a, r, 1., border)
}
/// The three states of Spotify's round download button.
#[derive(Clone, Copy)]
pub enum DownloadButton {
    Idle,
    Active { done: usize, total: usize, canceling: bool },
    Done,
}
impl DownloadButton {
    /// Screen reader label and hover hint.
    pub fn labels(self) -> (String, String) {
        match self {
            Self::Idle => (tr("Download").to_string(), tr("Download").to_string()),
            Self::Active { canceling: true, .. } => (tr("Canceling…").to_string(), tr("Canceling…").to_string()),
            Self::Active { done, total, canceling: false } => {
                let status = if total > 0 {
                    tf(
                        "Downloading {done} of {total}",
                        &[("done", &done.to_string()), ("total", &total.to_string())],
                    )
                } else {
                    tr("Downloading…").to_string()
                };
                (status, tr("Cancel download").to_string())
            }
            Self::Done => (tr("Downloaded").to_string(), tr("Remove download").to_string()),
        }
    }
}
/// Track and progress arc of a download ring, spinning while the total is unknown.
pub fn download_ring(p: &mut Painter<'_>, center: Vec2, radius: f32, width: f32, progress: f32, total: usize, spin: f32, canceling: bool) {
    let tau = std::f32::consts::TAU;
    let track = Color::white(0.3);
    p.arc(center, radius, width, 0., tau, track, track);
    let (start, sweep) = if total > 0 {
        let cap = width / (radius - width * 0.5);
        (-std::f32::consts::FRAC_PI_2, (progress * tau).min(tau - cap * 0.35))
    } else {
        (spin, tau * 0.24)
    };
    if sweep > 0.002 {
        let color = done_color().fade(if canceling { 0.45 } else { 1. });
        p.arc(center, radius, width, start, sweep, color.lerp(Color::WHITE, 0.12), color);
    }
}
/// Solid download circle with a down arrow, centered at `center`.
pub fn download_glyph(p: &mut Painter<'_>, center: Vec2, radius: f32, fill: Color, arrow: Color) {
    let (cx, cy) = (center.x, center.y);
    p.fill(
        Rect::from_center_size(center, Vec2::splat(radius * 2.)),
        Corner::Capsule,
        fill,
    );
    let top = cy - radius * 0.42;
    let bottom = cy + radius * 0.40;
    let (dx, dy, width) = (radius * 0.34, radius * 0.34, radius * 0.194);
    p.line(vec2(cx, top), vec2(cx, bottom), width, arrow);
    p.line(vec2(cx - dx, bottom - dy), vec2(cx, bottom), width, arrow);
    p.line(vec2(cx + dx, bottom - dy), vec2(cx, bottom), width, arrow);
}

/// Draws Spotify's round download button in `a`. Returns whether it was pressed.
pub fn download_button(ui: &mut Ui, key: impl Hash, a: Rect, state: DownloadButton) -> bool {
    let (label, tip) = state.labels();
    let id = ui.make_id(key);
    let r = ui.interact(id, a, Sense::Click);
    if r.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    ui.focusable(id);
    if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Button, a) {
        n.label(&label);
    }
    let h = ui.ctx.animate_bool(id.with("hover"), r.hovered, Tuning::SNAP);
    let d = press(ui, &r);
    ui.focus_ring(id, a, 12.);
    if r.hovered {
        tooltip(ui.ctx, r.id, r.rect, &tip);
    }
    let progress = match state {
        DownloadButton::Active { done, total, .. } if total > 0 => {
            ui.ctx
                .animate(id.with("progress"), (done as f32 / total as f32).clamp(0., 1.), Tuning::SMOOTH)
                .clamp(0., 1.)
        }
        _ => 0.,
    };
    if matches!(state, DownloadButton::Active { .. }) {
        ui.ctx.request_repaint_after(Duration::from_millis(33));
    }
    let side = a.width().min(a.height());
    let scale = 1. - 0.08 * d;
    let mid = a.center();
    let spin = ui.ctx.time as f32 * 2.4;
    let ink = text_color();
    let mut p = ui.painter();
    match state {
        DownloadButton::Idle => {
            p.icon(mid, side * 0.62 * scale, Icon::DownloadCircle, muted_color().lerp(ink, h));
        }
        DownloadButton::Active { total, canceling, .. } => {
            download_ring(&mut p, mid, side * 0.275 * scale, side * 0.052, progress, total, spin, canceling);
            let square = side * 0.14 * scale;
            p.fill(Rect::from_center_size(mid, Vec2::splat(square)), 1.5, ink.fade(if canceling { 0.65 } else { 1. }));
        }
        DownloadButton::Done => {
            let radius = side * 0.30 * scale;
            download_glyph(&mut p, mid, radius, done_color().lerp(Color::WHITE, 0.12 * h), ink);
        }
    }
    r.clicked()
}
pub fn icon(ui: &mut Ui, key: impl Hash, a: Rect, i: Icon, label: &str, on: bool) -> bool {
    let (r, h) = hit(ui, key, a, label);
    let gel = PressEffect::update(ui.ctx, &r, ui.enabled as u8 as f32);
    let t = ui.ctx.animate_bool(r.id.with("on"), on, Tuning::SMOOTH);
    let b = gel.rect;
    let acc = accent_color();
    let txt = text_color();
    let mut muted = muted_color();
    let theme = css::active();
    if let Some(c) = theme.icon_color {
        muted = c;
    }
    let c = if i == Icon::Heart && css::spotify() { PINK } else { acc };
    let mode = matches!(i, Icon::Shuffle | Icon::Repeat | Icon::RepeatOne) || !css::spotify() && matches!(i, Icon::PlusCircle | Icon::CheckCircle);
    let mut p = ui.painter();
    if css::spotify() {
        if mode {
            let dot = Rect::from_center_size(vec2(a.center().x, a.bottom() - 2.), vec2(4., 4.));
            p.fill(dot, Corner::Capsule, acc.fade(t))
        }
    } else if mode {
        // On, its color says it. A round of its own is only there for the pointer.
        p.fill(b, Corner::Capsule, theme.icon_hover_bg.unwrap_or(Color::white(0.1)).fade(h))
    } else if let Some(hbg) = theme.icon_hover_bg {
        p.fill(b, Corner::Capsule, hbg.fade((h * 0.6 + t * 0.55).min(1.0)));
    } else {
        p.fill(b, Corner::Capsule, Color::white(h * 0.115 + t * 0.065));
    }
    let side = a.width().min(a.height());
    let size = match i {
        Icon::TrackDetails
        | Icon::Lyrics
        | Icon::MusicQueue
        | Icon::Connect
        | Icon::ArrowsOut
        | Icon::ArrowsIn => {
            if a.width() >= 37. {
                22.
            } else {
                20.
            }
        }
        Icon::Volume | Icon::VolumeLow | Icon::VolumeX => 22.,
        Icon::Ellipsis => side * 0.72,
        _ if mode => side.min(40.) * 0.63,
        _ => side * 0.56,
    };
    touch_light(&mut p, &gel, Corner::Capsule, 0.16);
    p.icon(b.center(), size * gel.scale, i, muted.lerp(txt, h).lerp(c, t));
    if r.hovered && !label.is_empty() {
        tooltip(ui.ctx, r.id, r.rect, label)
    }
    r.clicked()
}
pub fn play(ui: &mut Ui, key: impl Hash, a: Rect, on: bool, loading: bool) -> bool {
    play_in(ui, key, a, on, loading, false)
}
/// The play button. `plain` is the one of the player, which Spotify keeps white.
pub fn play_in(ui: &mut Ui, key: impl Hash, a: Rect, on: bool, loading: bool, plain: bool) -> bool {
    let (r, h) = hit(ui, key, a, if on { tr("Pause") } else { tr("Play") });
    let gel = PressEffect::update(ui.ctx, &r, ui.enabled as u8 as f32);
    let t = ui.ctx.animate_bool(r.id.with("play"), on, Tuning::PRESS);
    let b = gel.rect.expand(1.2 * h);
    let theme = css::active();
    let op = theme.button_opacity.unwrap_or(1.0);
    let top = theme
        .play_bg
        .or(theme.button_active_bg)
        .unwrap_or_else(text_color)
        .fade(op);
    let bottom = theme
        .play_bg_bottom
        .or(theme.play_bg)
        .or(theme.button_active_bg_bottom)
        .or(theme.button_active_bg)
        .unwrap_or_else(text_color)
        .fade(op);
    let fg = theme
        .play_color
        .or(theme.button_active_color)
        .unwrap_or_else(ink_color)
        .fade(op);
    let (top, bottom, fg) = if plain && css::spotify() { (text_color(), text_color(), ink_color()) } else { (top, bottom, fg) };
    let mut p = ui.painter();
    if css::spotify() {
        p.shadow(b, Corner::Capsule, 12., Color::black(0.28 * op))
    }
    p.gradient(b, Corner::Capsule, top, bottom, vec2(0.25, 1.));
    if !loading {
        let icon = a.width().min(a.height()) * 0.55 * gel.scale;
        for (i, k) in [(Icon::Pause, t), (Icon::Play, 1. - t)] {
            if k > 0.01 {
                p.icon(
                    b.center(),
                    icon * (0.6 + k * 0.4),
                    i,
                    fg.fade(k.min(1.)),
                )
            }
        }
    } else {
        ui.in_rect(r.id.with("wait"), a.shrink(a.width() * 0.24), |ui| {
            ui.add(Spinner::new().size(a.width() * 0.52).color(fg));
        });
    }
    r.clicked()
}
/// Width of a button that says `s`, with `pad` for its ends and icon. Translations are often
/// longer than the English text, so `least` is only what the button takes at the minimum.
pub fn button_width(ui: &mut Ui, s: &str, size: f32, pad: f32, least: f32) -> f32 {
    (ui.ctx.measure(s, size, Weight::Semibold).x + pad).max(least)
}
/// What a button is for, which decides its color.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    /// What a page or a dialog is there for.
    Main,
    /// Something that cannot be taken back.
    Danger,
}
/// How round a button of this height is.
pub fn button_corner(h: f32) -> Corner {
    css::active().button_radius.map_or(Corner::Capsule, |r| Corner::Radius(r.min(h * 0.5)))
}
/// What a chosen button is filled with, from top to bottom, and its words.
pub fn active_button(theme: &css::CustomTheme) -> (Color, Color, Color) {
    match theme.button_active_bg {
        Some(top) => (top, theme.button_active_bg_bottom.unwrap_or(top), theme.button_active_color.unwrap_or(WHITE)),
        None => {
            let text = theme.text.unwrap_or(GLASS_TEXT);
            (text, theme.button_active_bg_bottom.unwrap_or(text), theme.button_active_color.or(theme.ink).unwrap_or(GLASS_INK))
        }
    }
}
/// The surface of a button: a light fill, over the page and on glass alike. It swells under the
/// finger, stretches after it and lights up where it is touched. `on` is how much of its color it
/// has. Returns where it is now and the color of its words.
pub fn bezel(ui: &mut Ui, r: &Response, tone: Tone, on: f32) -> (PressEffect, Color) {
    let gel = PressEffect::update(ui.ctx, r, ui.enabled as u8 as f32);
    let (theme, on) = (css::active(), on.clamp(0., 1.));
    let op = theme.button_opacity.unwrap_or(1.);
    let (top, bottom, words) = match tone {
        Tone::Danger => (DANGER, DANGER, WHITE),
        Tone::Main => active_button(&theme),
    };
    let own = theme.button_bg.is_some();
    let corner = button_corner(gel.rect.height());
    let lit = 0.35 * gel.hover + 0.55 * gel.amount.clamp(0., 1.);
    let hover = |c: Color| theme.button_hover_bg.map_or(c.lerp(Color::white(c.a), 0.12 * lit), |to| c.lerp(to, lit.min(1.)));
    let rest = theme.button_bg.unwrap_or(Color::white(0.11 + 0.09 * lit));
    let below = theme.button_bg_bottom.or(theme.button_bg).unwrap_or(rest);
    let (rest, below) = if own { (hover(rest), hover(below)) } else { (rest, below) };
    let color = |c: Color| c.lerp(WHITE, 0.14 * lit);
    let mut p = ui.painter();
    p.gradient(gel.rect, corner, rest.lerp(color(top), on).fade(op), below.lerp(color(bottom), on).fade(op), vec2(0., 1.));
    if let Some(line) = theme.button_border.filter(|c| c.a > 0.) {
        p.stroke(gel.rect, corner, 1., line.fade(op * (1. - on)))
    }
    touch_light(&mut p, &gel, corner, 0.2);
    (gel, theme.button_color.unwrap_or(text_color()).lerp(words, on).fade(op))
}
/// The light under the finger on a button that is not glass.
pub fn touch_light(p: &mut Painter<'_>, gel: &PressEffect, corner: Corner, strength: f32) {
    if let Some((at, k)) = gel.glow {
        let h = gel.rect.height();
        let inside = p.add_mask(gel.rect, corner, false, Default::default());
        p.with_mask(inside, |p| p.shadow(Rect::from_center_size(at, Vec2::splat(h * 0.7)), Corner::Capsule, h * 0.42, Color::white(strength * k)))
    }
}
/// The words of a button, with an icon in front of them. They grow together with its surface, and
/// are cut to the size it has at rest.
pub fn button_words(ui: &mut Ui, a: Rect, gel: &PressEffect, s: &str, i: Option<Icon>, size: f32, weight: Weight, c: Color) {
    let style = TextStyle::new(size).weight(weight);
    let (side, gap) = if i.is_some() { (18., 6.) } else { (0., 0.) };
    let short = fitted(ui, s, &style, a.width() - 16. - side - gap);
    let l = ui.layout_text(short.as_ref().map_or(s, |t| t.as_str()), &style);
    let (mid, k) = (gel.rect.center(), gel.scale);
    let left = mid.x - (l.size.x + side + gap) * k * 0.5;
    let mut p = ui.painter();
    if let Some(i) = i {
        p.icon(vec2(left + side * k * 0.5, mid.y), side * k, i, c)
    }
    let words = vec2(left + (side + gap + l.size.x * 0.5) * k, mid.y);
    p.text_centered(Rect::from_center_size(words, l.size), &l, c, k)
}
/// How far `on` has come in. What is there from the start does not fade in.
fn turned(ui: &mut Ui, id: Id, on: bool) -> f32 {
    if ui.ctx.try_get::<Spring>(id).is_none() {
        ui.ctx.set(id, Spring::new(on as u8 as f32))
    }
    ui.ctx.animate_bool(id, on, Tuning::SNAP).clamp(0., 1.)
}
/// A button with words of `size` in the color of its `tone`.
pub fn button(ui: &mut Ui, key: impl Hash, a: Rect, s: &str, i: Option<Icon>, size: f32, tone: Tone, on: bool) -> bool {
    let (r, _) = hit(ui, key, a, s);
    let t = turned(ui, r.id.with("sel"), on);
    let (gel, c) = bezel(ui, &r, tone, t);
    button_words(ui, a, &gel, s, i, size, Weight::Semibold, c);
    r.clicked()
}
pub fn pill(ui: &mut Ui, key: impl Hash, a: Rect, s: &str, i: Option<Icon>, on: bool) -> bool {
    button(ui, key, a, s, i, 14., Tone::Main, on)
}
/// Height of the button that follows, and the size of its words.
const FOLLOW: (f32, f32) = (28.8, 12.6);
/// Width of [`follow_button`] once it is still.
pub fn follow_width(ui: &mut Ui, on: bool) -> f32 {
    ui.ctx.measure(if on { tr("Following|done") } else { tr("Follow") }, FOLLOW.1, Weight::Bold).x + FOLLOW.0
}
/// The outlined button Spotify follows people and podcasts with. `at` is its left end, or its right
/// end with `ends` set. Returns its width and whether it was pressed.
pub fn follow_button(ui: &mut Ui, key: impl Hash, at: Vec2, ends: bool, on: bool) -> (f32, bool) {
    let id = ui.make_id(&key);
    let t = ui.ctx.animate_bool(id.with("followed"), on, Tuning::SNAP).clamp(0., 1.);
    let (no, yes) = (follow_width(ui, false), follow_width(ui, true));
    let w = no + (yes - no) * t;
    let a = rect(if ends { at.x - w } else { at.x }, at.y - FOLLOW.0 * 0.5, w, FOLLOW.0);
    let (r, h) = hit(ui, key, a, if on { tr("Following|done") } else { tr("Follow") });
    let (gel, color) = if css::spotify() {
        let gel = PressEffect::update(ui.ctx, &r, 1.);
        ui.painter().stroke(gel.rect, button_corner(gel.rect.height()), 1., muted_color().fade(0.66).lerp(text_color(), h));
        (gel, text_color())
    } else {
        bezel(ui, &r, Tone::Main, 0.)
    };
    // Wider than the button, so that the words are not cut while it grows.
    let words = Rect::from_center_size(a.center(), vec2(no.max(yes) + 16., FOLLOW.0));
    // One goes before the other comes.
    for (s, k) in [(tr("Follow"), 1. - 2. * t), (tr("Following|done"), 2. * t - 1.)] {
        if k > 0.01 {
            button_words(ui, words, &gel, s, None, FOLLOW.1, Weight::Bold, color.fade(k))
        }
    }
    (w, r.clicked())
}
/// A button that is only an outline.
pub fn outline(ui: &mut Ui, key: impl Hash, a: Rect, s: &str) -> bool {
    if !css::spotify() {
        return pill(ui, key, a, s, None, false);
    }
    let (r, h) = hit(ui, key, a, s);
    let gel = PressEffect::update(ui.ctx, &r, 1.);
    ui.painter().stroke(gel.rect, button_corner(gel.rect.height()), 1., muted_color().lerp(text_color(), h));
    button_words(ui, a, &gel, s, None, 14., Weight::Bold, text_color());
    r.clicked()
}
pub fn action(ui: &mut Ui, label: &str, i: Icon, primary: bool) -> bool {
    let w = ui.ctx.measure(label, 14., Weight::Semibold).x + 51.;
    let a = ui.allocate(vec2(w, 36.));
    pill(ui, label, a, label, Some(i), primary)
}
/// Right-aligned text, for columns of numbers.
pub fn right(ui: &mut Ui, a: Rect, s: &str, size: f32, weight: Weight, c: Color) {
    let w = ui.ctx.measure(s, size, weight).x.min(a.width());
    text(ui, rect(a.right() - w - 0.5, a.top(), w + 1., a.height()), s, size, weight, c)
}

/// Five bars mark the current track; they move while it plays.
pub fn bars(ui: &mut Ui, mid: Vec2, size: f32, playing: bool) {
    // Low quality is the energy saver, or a GPU that cannot keep up.
    let moving = playing && !ui.ctx.theme.reduce_motion && !ui.ctx.quality_in_effect().at_most_low();
    if moving {
        ui.ctx.request_repaint_after(Duration::from_millis(66));
    }
    let time = (ui.ctx.time % 3600.) as f32;
    let mut p = ui.painter();
    for (i, rest) in [0.35, 0.73, 1., 0.62, 0.34].into_iter().enumerate() {
        let k = if moving { rest * (0.62 + 0.38 * (time * 5.2 + i as f32 * 1.7).sin()) } else { rest * 0.8 };
        let b = Rect::from_center_size(mid + vec2((i as f32 - 2.) * size * 0.2, 0.), vec2(size * 0.12, size * k));
        p.fill(b, Corner::Capsule, accent_color());
    }
}

/// A centered message with its action right below it.
pub fn state(ui: &mut Ui, i: Icon, title: &str, detail: &str, action: Option<(&str, Icon)>) -> bool {
    let a = row(ui, if action.is_some() { 226. } else { 164. });
    ui.painter().icon(vec2(a.center().x, a.top() + 56.), 34., i, muted_color());
    center(ui, sub(a, 0., 86., a.width(), 28.), title, 18., Weight::Semibold, text_color());
    center(ui, sub(a, 0., 114., a.width(), 24.), detail, 14., Weight::Regular, muted_color());
    action.is_some_and(|(label, i)| {
        let w = ui.ctx.measure(label, 14., Weight::Semibold).x + 58.;
        pill(ui, label, Rect::from_center_size(vec2(a.center().x, a.top() + 176.), vec2(w, 38.)), label, Some(i), true)
    })
}

/// Placeholder in the shape of a page that is on its way.
pub fn skeleton(ui: &mut Ui, head: f32, line: f32) {
    let k = if ui.ctx.theme.reduce_motion { 1. } else { 0.78 + 0.22 * ((ui.ctx.time * 3.4) as f32).sin() };
    ui.ctx.request_repaint_after(Duration::from_millis(66));
    let c = Color::white(0.085 * k);
    if head > 0. {
        let a = row(ui, head);
        let mut p = ui.painter();
        p.fill(sub(a, 0., 0., head, head), head * 0.14, c);
        p.fill(sub(a, head + 24., head * 0.2, a.width() * 0.36, 28.), 9., c);
        p.fill(sub(a, head + 24., head * 0.2 + 42., a.width() * 0.22, 14.), 6., c);
        ui.space(14.);
    }
    for i in 0..9 {
        let a = row(ui, line - ui.spacing);
        let z = a.height() - 8.;
        let mut p = ui.painter();
        p.fill(sub(a, 40., 4., z, z), z * 0.18, c);
        p.fill(sub(a, 54. + z, a.height() * 0.5 - 13., a.width() * (0.2 + 0.05 * (i % 4) as f32), 11.), 5., c);
        p.fill(sub(a, 54. + z, a.height() * 0.5 + 4., a.width() * 0.13, 9.), 4., c);
    }
}

/// Rectangles of a grid with `n` cells. Those out of view are left out.
pub fn cells(ui: &mut Ui, n: usize, cols: usize, gap: Vec2, h: f32) -> Vec<(usize, Rect)> {
    let lines = n.div_ceil(cols);
    let a = row(ui, (lines as f32 * (h + gap.y) - gap.y).max(0.));
    let w = (a.width() + gap.x) / cols as f32 - gap.x;
    let line = |y: f32| ((y - a.top()) / (h + gap.y)).max(0.);
    let (first, last) = (line(ui.clip.top()).floor() as usize, line(ui.clip.bottom()).ceil() as usize);
    (first * cols..(last * cols).min(n))
        .map(|i| (i, sub(a, (i % cols) as f32 * (w + gap.x), (i / cols) as f32 * (h + gap.y), w, h)))
        .filter(|(_, b)| b.intersects(&ui.clip))
        .collect()
}

/// Where items of these widths go in lines no wider than `w`: x, and the number of the line.
pub fn flow(widths: &[f32], gap: f32, w: f32) -> Vec<(f32, usize)> {
    let (mut x, mut line) = (0., 0);
    let mut out = Vec::with_capacity(widths.len());
    for a in widths {
        if x > 0. && x + a > w + 0.5 {
            (x, line) = (0., line + 1)
        }
        out.push((x, line));
        x += a + gap
    }
    out
}

/// Wrapped text, cut to `lines`.
pub fn clamp(ui: &mut Ui, s: &str, size: f32, weight: Weight, w: f32, lines: usize) -> std::rc::Rc<rust_glass::text::TextLayout> {
    let style = TextStyle::new(size).weight(weight).wrap(w);
    let whole = ui.layout_text(s, &style);
    let max = ui.layout_text("A", &style).size.y * (lines as f32 + 0.5);
    if whole.size.y <= max {
        return whole;
    }
    let (mut low, mut high) = (0, s.chars().count());
    while low < high {
        let n = (low + high).div_ceil(2);
        if ui.layout_text(&ellipsize(s, n), &style).size.y <= max { low = n } else { high = n - 1 }
    }
    ui.layout_text(&ellipsize(s, low), &style)
}

/// A message that is alone on its page does not stick to the top edge.
pub fn lower(ui: &mut Ui) {
    let h = ui.ctx.screen.height();
    ui.space((h * 0.16 / 4.).round() * 4.)
}

pub fn page_title(ui: &mut Ui, s: &str) {
    if css::spotify() {
        let a = row(ui, 40.);
        mark_heading(ui, a, s);
        return text(ui, a, s, 27., Weight::Bold, WHITE);
    }
    let a = row(ui, if phone::on() { 42. } else { 50. });
    mark_heading(ui, a, s);
    let size = fit_title(ui, s, a.width(), if phone::on() { &[30., 26., 22.] } else { &[38., 32., 26.] });
    text(ui, a, s, size, Weight::Bold, WHITE)
}
/// The first of `sizes`, from the largest on, at which a title fits into `w`. The last one if none
/// does.
pub fn fit_title(ui: &mut Ui, s: &str, w: f32, sizes: &[f32]) -> f32 {
    sizes.iter().copied().find(|size| ui.ctx.measure(s, *size, Weight::Bold).x <= w).unwrap_or(sizes[sizes.len() - 1])
}

/// Text size of a section title.
pub fn section_size() -> f32 {
    if css::spotify() { 21.5 } else if css::island() { 22. } else { 21. }
}
pub fn section_title(ui: &mut Ui, s: &str) {
    let a = row(ui, 32.);
    mark_heading(ui, a, s);
    text(ui, a, s, section_size(), Weight::Bold, WHITE)
}

/// A small choice in a line of choices. The chosen one is filled.
pub fn chip(ui: &mut Ui, key: impl Hash, a: Rect, s: &str, size: f32, on: bool) -> bool {
    let (r, h) = hit(ui, key, a, s);
    let gel = PressEffect::update(ui.ctx, &r, ui.enabled as u8 as f32);
    let t = turned(ui, r.id.with("sel"), on);
    let corner = button_corner(gel.rect.height());
    let mut p = ui.painter();
    let rest = if css::spotify() { 0.1 } else { 0.085 };
    p.fill(gel.rect, corner, Color::white(rest + 0.07 * h).lerp(text_color(), t));
    touch_light(&mut p, &gel, corner, 0.2 * (1. - t));
    button_words(ui, a.expand2(vec2(4., 0.)), &gel, s, None, size, Weight::Semibold, text_color().lerp(ink_color(), t));
    r.clicked()
}

/// Width of [`plain_button`].
pub fn plain_width(ui: &mut Ui, s: &str) -> f32 {
    ui.ctx.measure(s, 14., Weight::Semibold).x + 26.
}
/// An icon and words without a surface, from the left end of `a` on. A light fill comes up around
/// them under the pointer.
pub fn plain_button(ui: &mut Ui, key: impl Hash, a: Rect, i: Icon, s: &str, on: bool) -> bool {
    let (r, h) = hit(ui, key, a.expand2(vec2(9., 0.)), s);
    let gel = PressEffect::update(ui.ctx, &r, 1.);
    let t = turned(ui, r.id.with("on"), on);
    let c = text_color().lerp(accent_color(), t);
    ui.painter().fill(gel.rect, button_corner(gel.rect.height()), Color::white(0.085 * h));
    ui.painter().icon(vec2(a.left() + 9., a.center().y), 17. * gel.scale, i, c);
    draw_text(ui, sub(a, 25., 0., a.width() - 25., a.height()), s, 14., Weight::Semibold, c, false);
    r.clicked()
}
/// Width of [`plain_choice`] while it says `s`.
pub fn choice_width(ui: &mut Ui, s: &str) -> f32 {
    ui.ctx.measure(s, 14., Weight::Semibold).x + 24.
}
/// The chosen one of `options` as plain words, which open a menu with all of them. Returns whether
/// another one was taken.
pub fn plain_choice(ui: &mut Ui, key: impl Hash, a: Rect, options: &[&str], chosen: &mut usize) -> bool {
    let now = *chosen;
    let label = options.get(now).copied().unwrap_or_default();
    let (r, h) = hit(ui, key, a.expand2(vec2(9., 0.)), label);
    let id = r.id.with("menu");
    let gel = PressEffect::update(ui.ctx, &r, 1.);
    let open = ui.ctx.popup_open(id);
    if let Some(n) = ui.access(r.id, rust_glass::accessibility::Role::ComboBox, r.rect) {
        n.label(label).expanded(open);
    }
    ui.painter().fill(gel.rect, button_corner(gel.rect.height()), Color::white(0.085 * h.max(open as u8 as f32)));
    draw_text(ui, sub(a, 0., 0., a.width() - 20., a.height()), label, 14., Weight::Semibold, text_color(), false);
    ui.painter().icon(vec2(a.right() - 7., a.center().y), 14., Icon::ChevronsUpDown, muted_color());
    if r.clicked() {
        ui.ctx.toggle_popup(id)
    }
    let mut picked = None;
    rust_glass::widgets::popup::popup(ui.ctx, id, a.expand2(vec2(9., 0.)), a.width().max(208.), |ui| {
        for (n, s) in options.iter().enumerate() {
            if ui.add(MenuItem::new(s).checked(n == now)).clicked() {
                picked = Some(n)
            }
        }
    });
    if let Some(n) = picked {
        ui.ctx.set_popup(id, false);
        *chosen = n
    }
    *chosen != now
}
/// Choices in one line that moves sideways when it is too long. They begin `margin` from the edges
/// of `a` and run up to them. Returns the one that was pressed.
pub fn chip_line(ui: &mut Ui, key: &'static str, a: Rect, margin: f32, labels: &[&str], size: f32, on: Option<usize>) -> Option<usize> {
    use rust_glass::widgets::scroll::{scroll_offset, scroll_to};
    const GAP: f32 = 6.;
    let pad = a.height() - 6.;
    let widths: Vec<f32> = labels.iter().map(|l| ui.ctx.measure(l, size, Weight::Semibold).x + pad).collect();
    let all = widths.iter().map(|w| w + GAP).sum::<f32>() - GAP + 2. * margin;
    let mut picked = None;
    ui.in_rect(key, a, |ui| {
        let most = (all - a.width()).max(0.);
        // The chosen one comes into sight when it is another one than before.
        let last = ui.make_id("shown");
        if ui.ctx.try_get::<Option<usize>>(last) != Some(on) {
            ui.ctx.set(last, on);
            if let Some(n) = on {
                let left: f32 = widths[..n].iter().map(|w| w + GAP).sum::<f32>() + margin;
                let (now, room) = (scroll_offset(ui, "line").x, a.width() - 2. * margin - 24.);
                if left - margin < now || left + widths[n] > now + room {
                    scroll_to(ui, "line", vec2((left - (a.width() - widths[n]) * 0.5).clamp(0., most), 0.))
                }
            }
        }
        // A wheel has only up and down. A finger that goes down there moves the page.
        if most > 0.5 && !phone::touch() {
            let id = ui.make_id("wheel");
            let turned = ui.scroll_wheel(id, a, false, true).y;
            if turned != 0. {
                let x = scroll_offset(ui, "line").x;
                scroll_to(ui, "line", vec2((x - turned).clamp(0., most), 0.))
            }
        }
        ScrollArea::horizontal().id("line").width(a.width()).height(a.height()).fade_sides(margin + 14., margin + 14.).show(ui, |ui| {
            ui.spacing = 0.;
            let line = ui.allocate(vec2(all.max(a.width()), a.height()));
            let mut x = margin;
            for (n, (label, w)) in labels.iter().zip(&widths).enumerate() {
                let b = sub(line, x, 0., *w, a.height());
                x += w + GAP;
                if b.intersects(&ui.clip) && chip(ui, (key, *label), b, label, size, on == Some(n)) {
                    picked = Some(n)
                }
            }
        })
    });
    picked
}

/// A tooltip to the right of `a`. Above it would cover the neighbor in the rail.
pub fn beside(ui: &mut Ui, id: Id, a: Rect, label: &str) {
    let half = (ui.ctx.measure(label, 12., Weight::Medium).x + 22.) * 0.5;
    let mid = vec2(a.right() + 12. + half, a.center().y + 22.);
    tooltip(ui.ctx, id, Rect::from_center_size(mid, Vec2::ZERO), label)
}

/// Corner radius of a square cover. Spotify prints labels into the corners of its own covers,
/// so it has to stay small.
pub fn cover_radius(width: f32) -> f32 {
    if let Some(r) = css::active().cover_radius {
        // It is meant for a cover in a shelf.
        return (r * (width / 155.).clamp(0.6, 1.6)).min(width * 0.5);
    }
    if css::spotify() {
        return if width > 90. { 6. } else { 4. };
    }
    (width * 0.05).clamp(6., 20.)
}
/// Colors of a cover that is not there yet.
fn placeholder(fallback: Icon) -> (u32, u32) {
    match fallback {
        Icon::Heart if css::spotify() => (0x6439ed, 0xe7beff),
        _ if css::spotify() => (0x333333, 0x282828),
        // The liked songs have the color of the song that plays.
        Icon::Heart => {
            let c = accent_color();
            (c.lerp(Color::BLACK, 0.12).to_hex() & 0xffffff, c.lerp(Color::BLACK, 0.55).to_hex() & 0xffffff)
        }
        _ => (0x3a3a40, 0x26262b),
    }
}
pub fn folder_art(ui: &mut Ui, a: Rect) {
    ui.painter().fill(a, cover_radius(a.width()), Color::white(0.1));
    let color = if css::spotify() { accent_color() } else { muted_color() };
    ui.painter().icon(a.center(), a.width() * 0.44, Icon::Folder, color)
}
pub fn spinner(ui: &mut Ui, mid: Vec2, alpha: f32) {
    let tick = (ui.ctx.time * 12.) as usize;
    let mut p = ui.painter();
    for i in 0..12 {
        let a = i as f32 * std::f32::consts::TAU / 12.;
        let d = vec2(a.sin(), -a.cos());
        p.line(
            mid + d * 9.,
            mid + d * 16.,
            3.5,
            Color::white(alpha * (1. - ((tick + 12 - i) % 12) as f32 * 0.073)),
        )
    }
    ui.ctx.request_repaint_after(Duration::from_millis(75));
}
pub fn sized_spinner(ui: &mut Ui, mid: Vec2, alpha: f32, radius: f32) {
    let tick = (ui.ctx.time * 12.) as usize;
    let mut p = ui.painter();
    for i in 0..12 {
        let a = i as f32 * std::f32::consts::TAU / 12.;
        let d = vec2(a.sin(), -a.cos());
        p.line(
            mid + d * (radius * 0.5625),
            mid + d * radius,
            3.5 * radius / 16.,
            Color::white(alpha * (1. - ((tick + 12 - i) % 12) as f32 * 0.073)),
        )
    }
    ui.ctx.request_repaint_after(Duration::from_millis(75));
}
/// Luma that all but the brightest twentieth of an RGBA picture stays below.
fn brightest(rgba: &[u8]) -> f32 {
    let mut luma: Vec<f32> = rgba.chunks_exact(4).map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).collect();
    luma.sort_by(f32::total_cmp);
    luma.get(luma.len() * 19 / 20).copied().unwrap_or(0.)
}
struct ImageEntry {
    id: ImageId,
    /// The smaller copy that `id` took the place of, until the next picture arrives.
    before: Option<ImageId>,
    bytes: usize,
    avg: u32,
    born: f64,
    loaded: f64,
    seen: u64,
    aspect: f32,
    blur: ImageId,
    light: f32,
    /// Loaded for another artwork quality, and not asked for since.
    old: bool,
}
// Base RGBA surfaces, before GPU mipmaps, which add a third. Keep the memory
// cache small; older covers reload quickly from the on-disk cover cache, and
// what is on screen is never trimmed.
/// What the covers may take on the GPU, as [`gpu_bytes`] counts it. The memory of the GPU is as
/// much memory of the process to Windows, which keeps room to put it aside.
const ART_BUDGET: usize = 32 * 1024 * 1024;
const MAX_ART_IMAGES: usize = 64;
const MAX_PENDING_ART: usize = 16;
/// Covers are kept no larger than this until one is shown larger. A power of two, because older
/// GPUs round textures with mipmaps up to one: 640 pixels take as much memory as 1024.
pub const COVER_PX: u32 = 512;

/// Image, when it appeared, its aspect, and what it comes in over with its aspect.
pub type Picture = (ImageId, f64, f32, Option<(ImageId, f32)>);

/// A picture made ready for the GPU off the UI thread.
pub struct Cover {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    /// The smaller levels of `rgba` from [`rust_glass::mip_levels`]. The UI thread makes those
    /// that are missing.
    pub mips: Vec<Vec<u8>>,
    /// Average color as 0xRRGGBB.
    pub avg: u32,
    /// The blurred square behind the player, and its smaller levels.
    pub backdrop: Vec<u8>,
    pub backdrop_mips: Vec<Vec<u8>>,
}
impl From<(u32, u32, Vec<u8>, u32, Vec<u8>)> for Cover {
    fn from((w, h, rgba, avg, backdrop): (u32, u32, Vec<u8>, u32, Vec<u8>)) -> Self {
        Self { w, h, rgba, mips: Vec::new(), avg, backdrop, backdrop_mips: Vec::new() }
    }
}

/// About what a picture of `w` by `h` pixels takes on the GPU: with the smaller levels that keep
/// it smooth, and rows of 256 bytes at least, as Direct3D lays them out. That is 1.3 to 2.4 times
/// its pixels, as measured on an RTX 4060; the 80 pixels of a backdrop take 59 KB, not 25.
fn gpu_bytes(w: u32, h: u32) -> usize {
    let levels = 32 - w.max(h).max(1).leading_zeros();
    (0..levels).map(|m| ((w >> m).max(1) as usize * 4).next_multiple_of(256) * (h >> m).max(1) as usize).sum()
}
/// Wider covers than this cast a shadow in the glass version.
const LIFTED: f32 = 240.;
/// Covers fade in within one second divided by this.
const COVER_FADE: f64 = 5.5;
/// How long one file of a cover takes to replace another.
const COVER_SWAP: f64 = 1.5 / COVER_FADE;
/// How much there is of the old and the new file after `age` seconds. The old one goes once the new
/// one covers it, and not at once: two smooth edges are harder than one, and would jump back.
fn swap_fade(age: f64) -> (f32, f32) {
    let t = age * COVER_FADE;
    (((1.5 - t) * 2.).clamp(0., 1.) as f32, t.clamp(0., 1.) as f32)
}
/// The part of a picture that fills a cover.
fn fill_uv(aspect: f32, a: Rect) -> Rect {
    let (aspect, target) = (aspect.max(0.01), (a.width() / a.height().max(1.)).max(0.01));
    if aspect > target {
        let w = target / aspect;
        rect((1. - w) * 0.5, 0., w, 1.)
    } else {
        let h = aspect / target;
        rect(0., (1. - h) * 0.5, 1., h)
    }
}

#[derive(Default)]
pub struct Art {
    images: HashMap<String, ImageEntry>,
    /// The glow of the background and the [`accent_of`] a cover: from which color to which, and since
    /// when.
    glow: Option<(Color, Color, f64)>,
    accent: Option<(Color, Color, f64)>,
    bytes: usize,
    pending: HashSet<String>,
    /// URLs already shown (or loaded from disk) in this session: their
    /// re-insertion must not fade from a placeholder again.
    known: HashSet<u64>,
    /// Pictures that were shown larger than [`COVER_PX`], and are loaded in full since.
    full: HashSet<String>,
    /// When, and whether the server said that there is no such picture.
    failed: HashMap<String, (f64, bool)>,
    wall: Option<ImageId>,
    previous: Option<ImageId>,
    since: f64,
    /// The wallpaper went with [`Self::release`], and the next one comes without a fade.
    back: bool,
}
fn url_hash(url: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
/// Every address a picture may be loaded under.
fn urls(art: &ImageSet) -> impl Iterator<Item = Cow<'_, str>> {
    art.sources.iter().map(|s| Cow::Borrowed(s.url.as_str())).chain(art.best_url().map(Cow::Owned))
}
impl Art {
    /// The file for a cover whose longer side is `side` points.
    fn source(&self, art: &ImageSet, side: f32, ppp: f32, quality: ArtworkQuality, now: f64) -> Option<String> {
        let px = side * ppp;
        match quality {
            // At least 1, so that a source of unknown size does not pass for the smallest.
            ArtworkQuality::Low => art.pick((px / 2.5).ceil().max(1.) as u32),
            ArtworkQuality::Highest if side > 230. => art
                .best_url()
                .filter(|u| self.failed.get(u).is_none_or(|(t, gone)| !gone && now - t > 60.))
                .or_else(|| art.pick(u32::MAX)),
            ArtworkQuality::Highest if side > 90. => art.pick(u32::MAX),
            // A picture drawn at nearly its own size turns soft, so it has to be a bit larger.
            _ => art.pick((px * 1.3).max(80.) as u32),
        }
    }

    fn reserve(&mut self, url: &str, now: f64, avatar: bool) -> bool {
        !url.is_empty()
            && self.pending.len() < MAX_PENDING_ART + usize::from(avatar)
            && !self.images.contains_key(url)
            && !self.pending.contains(url)
            && self.failed.get(url).is_none_or(|(t, _)| now - t > 60.)
            && self.pending.insert(url.to_owned())
    }

    pub fn preload_avatar(&mut self, ctx: &Context, jobs: &Jobs, art: &ImageSet, quality: ArtworkQuality) {
        // 30 is how large `Desk::me` draws it.
        let url = self.source(art, 30., ctx.pixels_per_point, quality, ctx.time);
        if let Some(url) = url.filter(|url| self.reserve(url, ctx.time, true)) {
            jobs.image(url, true, false);
        }
    }

    fn request(&mut self, ctx: &Context, jobs: &Jobs, url: String) {
        if self.reserve(&url, ctx.time, false) {
            let full = self.full.contains(&url);
            jobs.image(url, false, full);
        }
    }

    /// Image, time it appeared and aspect of a cover whose longer side is `side` points. Until the
    /// right file is there, the largest loaded one stands in. Then the right one comes in over it,
    /// and that is the last of what this returns. What was never gone appeared at minus infinity.
    pub fn picture(&mut self, ctx: &Context, jobs: &Jobs, art: &ImageSet, side: f32, quality: ArtworkQuality) -> Option<Picture> {
        let url = self.source(art, side, ctx.pixels_per_point, quality, ctx.time)?;
        // As in `source`, a picture has to be a bit larger than it is drawn.
        let failed = self.failed.get(&url).is_some_and(|(t, _)| ctx.time - t <= 60.);
        if side * ctx.pixels_per_point * 1.3 > COVER_PX as f32 && !failed && !self.full.contains(&url) && !self.pending.contains(&url) {
            self.full.insert(url.clone());
            if self.images.contains_key(&url) && self.pending.insert(url.clone()) {
                jobs.image(url.clone(), false, true)
            }
        }
        let other = urls(art).filter(|u| *u != url).filter_map(|u| Some((self.images.get(&*u)?.bytes, u))).max_by_key(|x| x.0).map(|x| x.1);
        let shown = other.is_some();
        let fresh = self.images.get(&url).is_some_and(|e| ctx.time - e.loaded < COVER_SWAP);
        let before = self.images.get(&url).and_then(|e| Some((e.before?, e.aspect)));
        let under = before.filter(|_| fresh).or_else(|| {
            let e = self.images.get_mut(&**other.as_ref().filter(|_| fresh)?)?;
            e.seen = ctx.frame;
            Some((e.id, e.aspect))
        });
        let e = if let Some(e) = self.images.get_mut(&url) {
            e.old = false;
            if shown || before.is_some() {
                e.born = if fresh { e.loaded } else { f64::NEG_INFINITY };
            }
            e
        } else {
            // A file that is not listed is large and may be missing: the listed one covers the wait.
            if !shown && art.sources.iter().all(|s| s.url != url) {
                self.request(ctx, jobs, art.pick(u32::MAX)?)
            }
            self.request(ctx, jobs, url);
            let e = self.images.get_mut(&*other?)?;
            e.born = f64::NEG_INFINITY;
            e
        };
        e.seen = ctx.frame;
        Some((e.id, e.born, e.aspect, under))
    }
    /// A picture that was drawn before, if it is still there, with its aspect.
    fn at_hand(&mut self, ctx: &Context, id: ImageId) -> Option<(ImageId, f32)> {
        let e = self.images.values_mut().find(|e| e.id == id)?;
        e.seen = ctx.frame;
        Some((e.id, e.aspect))
    }

    pub fn idle(&self) -> bool {
        self.pending.is_empty()
    }
    pub fn clear(&mut self, ctx: &mut Context) {
        for (_, e) in self.images.drain() {
            ctx.remove_image(e.id);
            ctx.remove_image(e.blur);
            if let Some(id) = e.before {
                ctx.remove_image(id)
            }
        }
        *self = Self::default();
    }
    /// Removes every picture while the window is hidden, to free the memory of the GPU. What was
    /// shown before is known still: when it is loaded again, from the disk mostly, it does not fade
    /// in from a placeholder, nor the wallpaper.
    pub fn release(&mut self, ctx: &mut Context) {
        for (_, e) in self.images.drain() {
            for id in [Some(e.id), Some(e.blur), e.before].into_iter().flatten() {
                ctx.remove_image(id)
            }
        }
        self.bytes = 0;
        (self.wall, self.previous, self.back) = (None, None, true);
    }
    pub fn trim(&mut self, ctx: &mut Context) {
        let now = ctx.time;
        for e in self.images.values_mut().filter(|e| now - e.loaded >= COVER_SWAP) {
            if let Some(id) = e.before.take() {
                e.born = f64::NEG_INFINITY;
                ctx.remove_image(id)
            }
        }
        loop {
            let full = self.bytes > ART_BUDGET || self.images.len() > MAX_ART_IMAGES;
            let Some(key) = self
                .images
                .iter()
                .filter(|(_, e)| {
                    (full || e.old)
                        && ctx.frame.saturating_sub(e.seen) > 1
                        && Some(e.blur) != self.wall
                        && Some(e.blur) != self.previous
                })
                .min_by_key(|(_, e)| e.seen)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            let e = self.images.remove(&key).unwrap();
            self.bytes -= e.bytes;
            for id in [Some(e.id), Some(e.blur), e.before].into_iter().flatten() {
                ctx.remove_image(id)
            }
        }
    }
    /// A picture whose smaller levels the UI thread makes, for tests.
    #[cfg(test)]
    pub fn insert(
        &mut self,
        ctx: &mut Context,
        u: String,
        data: Result<(u32, u32, Vec<u8>, u32, Vec<u8>), bool>,
    ) {
        self.insert_with(ctx, u, data.map(Cover::from), false);
    }

    pub fn insert_with(
        &mut self,
        ctx: &mut Context,
        u: String,
        data: Result<Cover, bool>,
        cached: bool,
    ) {
        self.pending.remove(&u);
        let Cover { w, h, rgba: bytes, mips, avg, backdrop, backdrop_mips } = match data {
            Ok(data) => data,
            Err(gone) => {
                self.full.remove(&u);
                self.failed.retain(|_, (t, gone)| *gone || ctx.time - *t <= 60.);
                self.failed.insert(u, (ctx.time, gone));
                return ctx.request_repaint();
            }
        };
        // Nothing there is blurred, and one pixel stands in for the backdrop.
        let (backdrop, backdrop_mips) = if css::spotify() { (vec![0; 4], Vec::new()) } else { (backdrop, backdrop_mips) };
        let edge = (backdrop.len() as f32 / 4.).sqrt() as u32;
        let size = gpu_bytes(w, h) + gpu_bytes(edge, edge);
        self.failed.remove(&u);
        if let Some(e) = self.images.get_mut(&u) {
            // The same picture in full. Its backdrop may be the wallpaper right now, and stays.
            if size > e.bytes {
                let full = ctx.add_image_with_mips(w, h, bytes, mips);
                if let Some(id) = e.before.replace(std::mem::replace(&mut e.id, full)) {
                    ctx.remove_image(id)
                }
                self.bytes += size - e.bytes;
                e.bytes = size;
                e.loaded = ctx.time;
                e.born = f64::NEG_INFINITY;
                self.trim(ctx);
                ctx.request_repaint()
            }
            return;
        }
        if self.known.len() > 8192 {
            self.known.clear();
        }
        let seen_before = !self.known.insert(url_hash(&u));
        let born = if cached || seen_before {
            f64::NEG_INFINITY
        } else {
            ctx.time
        };
        let light = brightest(&backdrop);
        self.bytes += size;
        self.images.insert(
            u,
            ImageEntry {
                bytes: size,
                blur: ctx.add_image_with_mips(edge, edge, backdrop, backdrop_mips),
                id: ctx.add_image_with_mips(w, h, bytes, mips),
                before: None,
                avg,
                born,
                loaded: ctx.time,
                seen: ctx.frame,
                aspect: w as f32 / h as f32,
                light,
                old: false,
            },
        );
        self.trim(ctx);
        ctx.request_repaint()
    }
    /// `light` is the brightest the picture may get behind text, from 0 to 255, and `song` the color
    /// of what plays.
    pub fn wallpaper(&mut self, ctx: &mut Context, art: Option<&ImageSet>, g: ImageId, color: u32, song: u32, light: f32) {
        let id = art.and_then(|art| {
            urls(art).find_map(|u| {
                self.images.get_mut(&*u).map(|e| {
                    e.seen = ctx.frame;
                    e.blur
                })
            })
        });
        let next = if art.is_none() {
            None
        } else {
            id.or(self.wall)
        };
        if next != self.wall {
            self.previous = self.wall;
            self.wall = next;
            self.since = if std::mem::take(&mut self.back) { f64::NEG_INFINITY } else { ctx.time }
        }
        let t = if ctx.theme.reduce_motion {
            1.
        } else {
            ((ctx.time - self.since) * 2.1).clamp(0., 1.) as f32
        };
        if t < 1. {
            ctx.request_repaint()
        } else {
            self.previous = None
        }
        // The colors change as slowly as the picture changes.
        let (now, still) = (ctx.time, ctx.theme.reduce_motion);
        let shown = |(from, to, since): (Color, Color, f64)| {
            let t = if still { 1. } else { ((now - since) * 2.1).clamp(0., 1.) as f32 };
            (from.lerp(to, t * t * (3. - 2. * t)), t < 1.)
        };
        let mut follow = |change: &mut Option<(Color, Color, f64)>, to: Color| {
            let mut c = change.unwrap_or((to, to, f64::NEG_INFINITY));
            if c.1 != to {
                c = (shown(c).0, to, now)
            }
            *change = Some(c);
            let (color, moves) = shown(c);
            if moves {
                ctx.request_repaint()
            }
            color
        };
        let glow = follow(&mut self.glow, glow_color(color));
        css::set_cover(follow(&mut self.accent, accent_of(song)));
        let theme = css::active();
        let wall_alpha = theme.wallpaper_alpha();
        if theme.has_custom_bg()
            || self.wall.is_none()
            || (self.previous.is_none() && t < 1.)
            || wall_alpha < 0.999
        {
            background_bleed(ctx, g, glow, 0.)
        }
        let s = ctx.screen;
        let mut p = ctx.background();
        let uv = rect(0.03, 0.06, 0.94, 0.88);
        if wall_alpha > 0.001 {
            if let Some(old) = self.previous {
                p.image(
                    s,
                    0.,
                    old,
                    uv,
                    Color::white((if self.wall.is_none() { 1. - t } else { 1. }) * wall_alpha),
                )
            }
            if let Some(new) = self.wall {
                p.image(
                    s,
                    0.,
                    new,
                    uv,
                    Color::white(t * t * (3. - 2. * t) * wall_alpha),
                )
            }
            if self.wall.is_some() || self.previous.is_some() {
                let ov = theme.bg_overlay_opacity.unwrap_or(1.);
                p.gradient(
                    s,
                    0.,
                    GLASS_VEIL.fade(0.5 * wall_alpha * ov),
                    GLASS_VEIL.fade(0.76 * wall_alpha * ov),
                    vec2(0., 1.),
                );
                drop(p);
                // Bright covers get a second veil, as strong as grey text needs, that moves with the crossfade.
                let bright = self.images.values().filter(|e| Some(e.blur) == self.wall).map(|e| e.light).fold(0., f32::max);
                let bright = ctx.animate(Id::new("wall-light"), bright, Tuning::SMOOTH);
                let veil = |kept: f32| GLASS_VEIL.fade((1. - light / (bright * kept).max(1.)).clamp(0., 1.) * wall_alpha * ov);
                ctx.background().gradient(s, 0., veil(0.5), veil(0.24), vec2(0., 1.))
            }
        }
    }
    /// Mini player may reuse an image already present in the ordinary cover
    /// cache. A cache miss is deliberately a fallback, not an extra request.
    pub(crate) fn cached_mini_cover(&mut self, ui: &mut Ui, a: Rect, art: &ImageSet) -> bool {
        let Some(source) = art.sources.iter().filter(|s| self.images.contains_key(&s.url))
            .max_by_key(|s| s.width.or(s.height).unwrap_or(0)) else {
            return false;
        };
        let Some(entry) = self.images.get_mut(&source.url) else {
            return false;
        };
        entry.seen = ui.ctx.frame;
        let ratio = entry.aspect.max(0.01);
        let target = (a.width() / a.height().max(1.)).max(0.01);
        let uv = if ratio > target {
            let w = target / ratio;
            rect((1. - w) * 0.5, 0., w, 1.)
        } else {
            let h = ratio / target;
            rect(0., (1. - h) * 0.5, 1., h)
        };
        ui.painter().image(a, 0., entry.id, uv, WHITE);
        true
    }
    /// Blurred backdrop of a cover already in the cache, for the mini player's glass.
    pub(crate) fn mini_backdrop(&mut self, ctx: &Context, art: &ImageSet) -> Option<ImageId> {
        let source = art.sources.iter().filter(|s| self.images.contains_key(&s.url))
            .max_by_key(|s| s.width.or(s.height).unwrap_or(0))?;
        let entry = self.images.get_mut(&source.url)?;
        entry.seen = ctx.frame;
        Some(entry.blur)
    }
    /// The blurred cover behind the glass. The Spotify version has none.
    pub fn wall(&self) -> Option<ImageId> {
        self.wall
    }
    pub fn color(&self, art: &ImageSet) -> Option<u32> {
        urls(art).find_map(|u| self.images.get(&*u).map(|i| i.avg))
    }
}
impl Desk {
    /// Covers on screen stay until they have arrived in the new quality.
    pub fn set_artwork(&mut self, ctx: &mut Context, quality: ArtworkQuality) {
        self.extra.artwork = quality;
        self.art.images.values_mut().for_each(|e| e.old = true);
        self.art.trim(ctx);
        self.save();
        ctx.request_repaint()
    }

    pub fn cover(&mut self, ui: &mut Ui, a: Rect, art: &ImageSet, round: bool, fallback: Icon) {
        self.cover_ex(ui, a, art, round, fallback, false, 1., 0., None)
    }
    /// [`Self::cover`] over a picture that was there before, until the time next to it.
    pub fn cover_over(&mut self, ui: &mut Ui, a: Rect, art: &ImageSet, round: bool, fallback: Icon, stand: Option<(ImageId, f64)>) {
        self.cover_ex(ui, a, art, round, fallback, false, 1., 0., stand)
    }

    /// Cover art drawn without UV cropping (used for flip/squash transitions)
    /// with an optional darkening shade.
    pub fn cover_squashed(
        &mut self,
        ui: &mut Ui,
        a: Rect,
        art: &ImageSet,
        round: bool,
        fallback: Icon,
        alpha_mul: f32,
        shade: f32,
    ) {
        self.cover_ex(ui, a, art, round, fallback, true, alpha_mul, shade, None)
    }

    /// Fits the whole image inside `area` preserving its real aspect ratio,
    /// with sharp square corners and no shadow (black letterbox bars show
    /// around it). Used by the artist gallery.
    pub fn cover_plain(&mut self, ui: &mut Ui, area: Rect, art: &ImageSet, fallback: Icon) {
        if !ui.clip.intersects(&area) || area.width() < 2. || area.height() < 2. {
            return;
        }
        let loaded = self.art.picture(ui.ctx, &self.jobs, art, area.width().max(area.height()), self.extra.artwork);
        let alpha = if ui.ctx.theme.reduce_motion {
            1.
        } else {
            loaded.map_or(0., |(_, born, ..)| {
                ((ui.ctx.time - born) * COVER_FADE).clamp(0., 1.) as f32
            })
        };
        if loaded.is_some_and(|l| alpha < 1. || l.3.is_some()) {
            ui.ctx.request_repaint();
        }
        let now = ui.ctx.time;
        let mut p = ui.painter();
        match loaded {
            Some((id, born, aspect, under)) => {
                let aspect = aspect.max(0.01);
                let target = area.width() / area.height();
                let size = if aspect > target {
                    vec2(area.width(), area.width() / aspect)
                } else {
                    vec2(area.height() * aspect, area.height())
                };
                let r = Rect::from_center_size(area.center(), size);
                let whole = rect(0., 0., 1., 1.);
                if let Some((under, _)) = under {
                    p.image(r, 0., under, whole, WHITE.fade(swap_fade(now - born).0))
                }
                p.image(r, 0., id, whole, WHITE.fade(alpha))
            }
            None => {
                p.icon(
                    area.center(),
                    area.height().min(200.) * 0.4,
                    fallback,
                    WHITE.fade(0.8),
                );
            }
        }
    }

    /// A picture that is not a cover and fills `a`. What `below` draws is seen until it is there.
    /// With `large` it is as sharp as its file, which takes a lot more memory.
    pub fn photo(&mut self, ui: &mut Ui, a: Rect, corner: f32, url: &str, large: bool, below: impl FnOnce(&mut Ui)) {
        self.photo_of(ui, a, corner, &ImageSet { sources: vec![ImageSource { url: url.into(), width: None, height: None }] }, large, below)
    }
    /// The same for a picture that there is in several sizes.
    pub fn photo_of(&mut self, ui: &mut Ui, a: Rect, corner: f32, art: &ImageSet, large: bool, below: impl FnOnce(&mut Ui)) {
        if !ui.clip.intersects(&a) || a.width() < 1. {
            return;
        }
        let most = COVER_PX as f32 / 1.3 / ui.ctx.pixels_per_point;
        let side = if large { a.width() } else { a.width().min(most) };
        let loaded = self.art.picture(ui.ctx, &self.jobs, art, side, ArtworkQuality::Default);
        let t = match loaded {
            Some(_) if ui.ctx.theme.reduce_motion => 1.,
            Some((_, born, ..)) => ((ui.ctx.time - born) * COVER_FADE).clamp(0., 1.) as f32,
            None => 0.,
        };
        let under = loaded.and_then(|l| l.3);
        if t < 1. && under.is_none() {
            below(ui)
        }
        let Some((id, born, aspect, _)) = loaded else { return };
        if t < 1. || under.is_some() {
            ui.ctx.request_repaint()
        }
        let old = swap_fade(ui.ctx.time - born).0;
        let mut p = ui.painter();
        if let Some((id, aspect)) = under {
            p.image(a, corner, id, fill_uv(aspect, a), WHITE.fade(old))
        }
        p.image(a, corner, id, fill_uv(aspect, a), WHITE.fade(t))
    }

    fn cover_ex(
        &mut self,
        ui: &mut Ui,
        a: Rect,
        art: &ImageSet,
        round: bool,
        fallback: Icon,
        full_uv: bool,
        alpha_mul: f32,
        shade: f32,
        stand: Option<(ImageId, f64)>,
    ) {
        if !ui.clip.intersects(&a) || a.width() < 0.5 || a.height() < 0.5 {
            return;
        }
        let corner = if round {
            Corner::Capsule
        } else {
            Corner::Radius(cover_radius(a.width()))
        };
        let big = a.width() > 90.;
        let loaded = self.art.picture(ui.ctx, &self.jobs, art, a.width().max(a.height()), self.extra.artwork);
        let (mut born, mut under) = (loaded.map(|l| l.1), loaded.and_then(|l| l.3));
        // Until a page has its own picture, the one that flew there stays.
        let stand = stand.filter(|s| born.is_none_or(|b| ui.ctx.time - b.max(s.1) < COVER_SWAP));
        match stand.and_then(|s| Some((self.art.at_hand(ui.ctx, s.0)?, s.1))) {
            Some((old, until)) if loaded.is_none_or(|l| l.0 != old.0) => {
                under = Some(old);
                born = born.map(|b| b.max(until))
            }
            Some(_) if under.is_none() => born = Some(f64::NEG_INFINITY),
            _ => {}
        }
        let instant = born.is_some_and(|b| b == f64::NEG_INFINITY);
        let alpha = (if ui.ctx.theme.reduce_motion || instant {
            1.
        } else {
            born.map_or(0., |b| ((ui.ctx.time - b) * COVER_FADE).clamp(0., 1.) as f32)
        }) * alpha_mul;
        let old = born.map_or(1., |b| swap_fade(ui.ctx.time - b).0) * alpha_mul.min(1.);
        if loaded.is_some() && alpha_mul >= 1. && !instant && (alpha < 1. || under.is_some()) {
            ui.ctx.request_repaint()
        }
        let mut p = ui.painter();
        // Covers lie on the page of the glass version. Only one that stands alone is lifted.
        if big && shade < 0.05 && (css::spotify() || a.width() > LIFTED) {
            p.shadow(a, corner, 19., Color::black(0.38))
        }
        let uv = |aspect: f32| if full_uv { rect(0., 0., 1., 1.) } else { fill_uv(aspect, a) };
        if let Some((id, aspect)) = under {
            p.image(a, corner, id, uv(aspect), WHITE.fade(old))
        } else if loaded.is_none() || (!instant && alpha < 1.) {
            let (hi, lo) = placeholder(fallback);
            p.gradient(a, corner, Color::hex(hi), Color::hex(lo), vec2(0.65, 1.));
            p.icon(
                a.center(),
                (a.width().min(a.height()) * 0.44).max(4.),
                fallback,
                WHITE.fade((1. - alpha).max(0.)),
            )
        }
        if let Some((id, _, aspect, _)) = loaded {
            p.image(a, corner, id, uv(aspect), WHITE.fade(alpha.min(1.)))
        }
        if shade > 0.001 {
            p.fill(a, corner, Color::black(shade));
        }
    }

    /// Floating artwork used by shared-element page transitions. Prefers the
    /// largest already loaded source so the card never flashes its fallback.
    /// `side` is how large it gets, and `round` goes from 0, a square cover, to 1, a circle.
    /// Returns the picture it shows.
    pub fn morph_cover(&mut self, ui: &mut Ui, a: Rect, side: f32, art: &ImageSet, round: f32, fallback: Icon) -> Option<ImageId> {
        if !ui.clip.intersects(&a) || a.width() < 0.5 {
            return None;
        }
        let square = cover_radius(a.width());
        // A square one has the corners that covers have at rest.
        let corner = if round < 0.001 { Corner::Radius(square) } else { Corner::Circular(square + (a.width() * 0.5 - square) * round) };
        let loaded = self.art.picture(ui.ctx, &self.jobs, art, side, self.extra.artwork);
        let now = ui.ctx.time;
        if loaded.is_some_and(|l| l.3.is_some()) {
            ui.ctx.request_repaint()
        }
        let mut p = ui.painter();
        if a.width() > if css::spotify() { 90. } else { LIFTED } {
            p.shadow(a, corner, 19., Color::black(0.38));
        }
        if let Some((id, born, aspect, under)) = loaded {
            let mut alpha = 1.;
            if let Some((id, aspect)) = under {
                let (old, new) = swap_fade(now - born);
                p.image(a, corner, id, fill_uv(aspect, a), WHITE.fade(old));
                alpha = new
            }
            p.image(a, corner, id, fill_uv(aspect, a), WHITE.fade(alpha))
        } else {
            let (hi, lo) = placeholder(fallback);
            p.gradient(a, corner, Color::hex(hi), Color::hex(lo), vec2(0.65, 1.));
            p.icon(
                a.center(),
                (a.width().min(a.height()) * 0.44).max(4.),
                fallback,
                WHITE,
            );
        }
        loaded.map(|l| l.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_that_do_not_fit_go_to_the_next_line() {
        assert_eq!(flow(&[60., 60., 60.], 4., 188.), [(0., 0), (64., 0), (128., 0)]);
        assert_eq!(flow(&[60., 60., 60.], 4., 187.), [(0., 0), (64., 0), (0., 1)]);
        // One that never fits still gets a line and does not leave an empty one above it.
        assert_eq!(flow(&[300., 60.], 4., 188.), [(0., 0), (0., 1)]);
        assert_eq!(flow(&[], 4., 188.), []);
    }
    #[test]
    fn profile_photo_has_one_extra_slot_and_is_deduplicated() {
        let mut art = Art::default();
        for i in 0..MAX_PENDING_ART {
            assert!(art.reserve(&i.to_string(), 0., false));
        }
        assert!(!art.reserve("cover", 0., false));
        assert!(art.reserve("avatar", 0., true));
        assert!(!art.reserve("other", 0., true));
        art.pending.clear();
        assert!(art.reserve("avatar", 0., true));
        assert!(!art.reserve("avatar", 0., false));
        assert!(!art.reserve("avatar", 0., true));
        let mut ctx = Context::new();
        art.insert(&mut ctx, "avatar".into(), Ok((1, 1, vec![0; 4], 0, vec![0; 80 * 80 * 4])));
        assert!(!art.reserve("avatar", 1., true));
    }

    const ALBUM: &str = "https://i.scdn.co/image/ab67616d0000";
    const HASH: &str = "2c5b24ecfa39523a75c993c4";
    fn listed(sizes: &[(&str, Option<u32>)]) -> ImageSet {
        ImageSet { sources: sizes.iter().map(|(size, width)| ImageSource { url: format!("{ALBUM}{size}{HASH}"), width: *width, height: *width }).collect() }
    }
    fn album() -> ImageSet {
        listed(&[("1e02", Some(300)), ("4851", Some(64)), ("b273", Some(640))])
    }
    fn pixels() -> (u32, u32, Vec<u8>, u32, Vec<u8>) {
        (1, 1, vec![0; 4], 7, vec![0; 80 * 80 * 4])
    }

    #[test]
    fn artwork_source_follows_quality_and_scale() {
        use ArtworkQuality::*;
        let art = Art::default();
        let pick = |set: &ImageSet, side, ppp, q| art.source(set, side, ppp, q, 0.).unwrap()[ALBUM.len()..][..4].to_owned();
        for (side, ppp, low, default, highest) in [
            (38., 1., "4851", "1e02", "1e02"),
            (38., 2., "4851", "1e02", "1e02"),
            (64., 2.5, "4851", "1e02", "1e02"),
            (132., 1., "4851", "1e02", "b273"),
            (168., 1., "1e02", "1e02", "b273"),
            (168., 1.5, "1e02", "b273", "b273"),
            (168., 2., "1e02", "b273", "b273"),
            (230., 1., "1e02", "1e02", "b273"),
            (272., 1., "1e02", "b273", "82c1"),
            (460., 1.5, "1e02", "b273", "82c1"),
            (460., 2., "b273", "b273", "82c1"),
        ] {
            for (q, want) in [(Low, low), (Default, default), (Highest, highest)] {
                assert_eq!(pick(&album(), side, ppp, q), want, "{side} pt at {ppp}, {q:?}");
            }
        }
        // Without a width a source is only taken when there is no other.
        let some = listed(&[("4851", None), ("1e02", Some(300)), ("b273", Some(0))]);
        let none = listed(&[("4851", None), ("b273", None)]);
        for q in ArtworkQuality::ALL {
            assert_eq!(pick(&some, 38., 1., q), "1e02");
            assert_eq!(pick(&some, 200., 1., q), "1e02");
            assert_eq!(pick(&none, 38., 1., q), "b273");
        }
        assert!(art.source(&ImageSet::default(), 38., 1., Highest, 0.).is_none());
    }

    #[test]
    fn cached_or_reloaded_artwork_does_not_fade_from_placeholder() {
        let (mut ctx, mut art) = (Context::new(), Art::default());
        art.insert_with(&mut ctx, "disk".into(), Ok(pixels().into()), true);
        assert_eq!(art.images["disk"].born, f64::NEG_INFINITY);
        art.insert(&mut ctx, "net".into(), Ok(pixels()));
        assert!(art.images["net"].born.is_finite());
        art.images.remove("net");
        art.insert(&mut ctx, "net".into(), Ok(pixels()));
        assert_eq!(art.images["net"].born, f64::NEG_INFINITY);
        art.clear(&mut ctx);
        assert!(art.known.is_empty());
    }

    #[test]
    fn artwork_let_go_while_hidden_comes_back_without_a_fade() {
        let (mut ctx, mut art) = (Context::new(), Art::default());
        art.insert(&mut ctx, "net".into(), Ok(pixels()));
        assert!(art.images["net"].born.is_finite());
        art.wall = Some(art.images["net"].blur);
        art.release(&mut ctx);
        assert!(art.images.is_empty() && art.bytes == 0 && art.wall.is_none() && art.back);
        art.insert(&mut ctx, "net".into(), Ok(pixels()));
        assert_eq!(art.images["net"].born, f64::NEG_INFINITY);
        assert_eq!(art.bytes, art.images["net"].bytes);
    }

    #[test]
    fn missing_best_artwork_is_not_asked_for_again() {
        let (mut ctx, mut art, set) = (Context::new(), Art::default(), album());
        let (best, listed) = (set.best_url().unwrap(), set.pick(640).unwrap());
        let source = |art: &Art, now| art.source(&set, 460., 1., ArtworkQuality::Highest, now).unwrap();
        art.insert(&mut ctx, best.clone(), Err(false));
        assert_eq!((source(&art, 1.), source(&art, 61.)), (listed.clone(), best.clone()));
        art.insert(&mut ctx, best.clone(), Err(true));
        ctx.time = 1000.;
        art.insert(&mut ctx, "other".into(), Err(false));
        assert_eq!(source(&art, 1e6), listed);
        // Colour and backdrop find a picture that is only there under its best address.
        assert_eq!(art.color(&set), None);
        art.insert(&mut ctx, best, Ok(pixels()));
        assert_eq!(art.color(&set), Some(7));
    }

    #[tokio::test]
    async fn listed_artwork_covers_the_wait_for_the_best() {
        // No permits, so nothing reaches the network.
        let jobs = Jobs {
            api: ApiClient::new(""),
            user: String::new(),
            tx: mpsc::channel().0,
            limit: Arc::new(tokio::sync::Semaphore::new(0)),
            tracks: Default::default(),
            show_sort: Default::default(),
        };
        let (mut ctx, mut art, set) = (Context::new(), Art::default(), album());
        let (small, large, best) = (set.pick(300).unwrap(), set.pick(640).unwrap(), set.best_url().unwrap());
        let highest = ArtworkQuality::Highest;
        assert!(art.picture(&ctx, &jobs, &set, 38., highest).is_none());
        assert_eq!(art.pending, HashSet::from([small.clone()]));
        assert!(art.picture(&ctx, &jobs, &set, 460., highest).is_none());
        assert_eq!(art.pending, HashSet::from([small.clone(), large.clone(), best.clone()]));
        // The first one there fades in, the next comes in over it.
        art.insert(&mut ctx, large.clone(), Ok(pixels()));
        assert_eq!(art.picture(&ctx, &jobs, &set, 460., highest).unwrap().0, art.images[&large].id);
        art.insert(&mut ctx, best.clone(), Ok(pixels()));
        let (id, born, _, under) = art.picture(&ctx, &jobs, &set, 460., highest).unwrap();
        assert_eq!((id, born, under), (art.images[&best].id, ctx.time, Some((art.images[&large].id, 1.))));
        ctx.time += 1.;
        let (id, born, _, under) = art.picture(&ctx, &jobs, &set, 460., highest).unwrap();
        assert_eq!((id, born, under), (art.images[&best].id, f64::NEG_INFINITY, None));
        // After a change to Low the old picture stays until the small one is there.
        art.images.values_mut().for_each(|e| e.old = true);
        for _ in 0..3 {
            ctx.frame += 1;
            art.trim(&mut ctx);
            assert!(art.picture(&ctx, &jobs, &set, 38., ArtworkQuality::Low).is_some());
        }
        let low = set.pick(1).unwrap();
        art.insert(&mut ctx, low.clone(), Ok(pixels()));
        ctx.time += 1.;
        for _ in 0..3 {
            ctx.frame += 1;
            art.trim(&mut ctx);
            assert_eq!(art.picture(&ctx, &jobs, &set, 38., ArtworkQuality::Low).unwrap().0, art.images[&low].id);
        }
        assert_eq!(art.images.len(), 1);
    }

    #[test]
    fn artwork_of_another_quality_goes_once_it_is_out_of_sight() {
        let (mut ctx, mut art) = (Context::new(), Art::default());
        ctx.frame = 5;
        for key in ["visible", "scrolled away"] {
            art.insert(&mut ctx, key.into(), Ok(pixels()));
        }
        art.images.values_mut().for_each(|e| e.old = true);
        art.images.get_mut("scrolled away").unwrap().seen = 2;
        art.trim(&mut ctx);
        assert_eq!(art.images.keys().collect::<Vec<_>>(), ["visible"]);
        ctx.frame += 2;
        art.trim(&mut ctx);
        assert!(art.images.is_empty() && art.bytes == 0);
    }

    #[tokio::test]
    async fn a_cover_is_loaded_in_full_once_it_is_shown_large() {
        let jobs = Jobs { api: ApiClient::new(""), user: String::new(), tx: mpsc::channel().0, limit: Arc::new(tokio::sync::Semaphore::new(0)), tracks: Default::default(), show_sort: Default::default() };
        let (mut ctx, mut art, set) = (Context::new(), Art::default(), listed(&[("b273", Some(640))]));
        let url = set.pick(640).unwrap();
        let (quality, side) = (ArtworkQuality::Default, COVER_PX as f32);
        let picture = |px: usize| (px as u32, px as u32, vec![0; px * px * 4], 7, vec![0; 80 * 80 * 4]);
        assert!(art.picture(&ctx, &jobs, &set, 200., quality).is_none());
        art.insert(&mut ctx, url.clone(), Ok(picture(8)));
        assert!(art.picture(&ctx, &jobs, &set, 200., quality).is_some() && art.pending.is_empty());
        let small = art.picture(&ctx, &jobs, &set, side, quality).unwrap().0;
        assert_eq!(art.pending, HashSet::from([url.clone()]), "the small one is shown while the large one loads");
        art.insert(&mut ctx, url.clone(), Ok(picture(16)));
        let (large, born, _, under) = art.picture(&ctx, &jobs, &set, side, quality).unwrap();
        assert!(large != small && art.pending.is_empty(), "asked for only once");
        assert_eq!((born, under), (ctx.time, Some((small, 1.))), "it comes in over the small one");
        ctx.time += 1.;
        art.trim(&mut ctx);
        let (id, born, _, under) = art.picture(&ctx, &jobs, &set, side, quality).unwrap();
        assert_eq!((id, born, under, art.images[&url].before), (large, f64::NEG_INFINITY, None, None));
        assert_eq!((art.images.len(), art.bytes), (1, gpu_bytes(16, 16) + gpu_bytes(80, 80)));
        // Shown large while the small one was still on its way: asked for again once that is there.
        let mut art = Art::default();
        assert!(art.picture(&ctx, &jobs, &set, 200., quality).is_none() && art.picture(&ctx, &jobs, &set, side, quality).is_none());
        art.insert(&mut ctx, url.clone(), Ok(picture(8)));
        art.picture(&ctx, &jobs, &set, side, quality);
        assert_eq!(art.pending, HashSet::from([url.clone()]));
        // A failure leaves the small one, and another try for later.
        art.insert(&mut ctx, url.clone(), Err(false));
        assert!(art.picture(&ctx, &jobs, &set, side, quality).is_some() && art.pending.is_empty());
        ctx.time += 61.;
        art.picture(&ctx, &jobs, &set, side, quality);
        assert_eq!(art.pending, HashSet::from([url]));
    }

    #[test]
    fn the_budget_counts_what_the_gpu_takes() {
        // As an RTX 4060 placed them: the backdrop, a cover of the default size and a full one.
        for (side, measured) in [(80, 60_416), (512, 1_399_808), (640, 2_354_176)] {
            let counted = gpu_bytes(side, side) as f64;
            assert!((counted / measured as f64 - 1.).abs() < 0.1, "{side}: {counted} counted, {measured} measured");
        }
        assert_eq!(gpu_bytes(1, 1), 256);
        assert!(gpu_bytes(80, 80) > 2 * 80 * 80 * 4, "a backdrop takes twice its pixels");
    }

    #[test]
    fn artwork_trim_keeps_visible_and_wallpaper() {
        let mut ctx = Context::new();
        let mut art = Art::default();
        for key in ["wall", "old", "visible"] {
            let image = (1, 1, vec![0; 4], 0, vec![0; 80 * 80 * 4]);
            art.insert(&mut ctx, key.into(), Ok(image));
        }
        art.wall = Some(art.images["wall"].blur);
        ctx.frame += 3;
        art.images.get_mut("visible").unwrap().seen = ctx.frame - 1;
        art.images.get_mut("old").unwrap().bytes += ART_BUDGET;
        art.bytes += ART_BUDGET;
        art.trim(&mut ctx);
        assert_eq!(art.images.len(), 2);
        assert!(!art.images.contains_key("old"));
        assert_eq!(art.bytes, (gpu_bytes(1, 1) + gpu_bytes(80, 80)) * 2);
        art.clear(&mut ctx);
        assert_eq!(art.bytes, 0);
        assert!(art.images.is_empty() && art.wall.is_none());
    }

    #[test]
    fn brightness_ignores_a_few_bright_pixels() {
        let mut rgba = vec![40u8; 100 * 4];
        rgba[..4 * 4].fill(255);
        assert!((brightest(&rgba) - 40.).abs() < 0.5);
        rgba[..10 * 4].fill(255);
        assert!(brightest(&rgba) > 250.);
        assert_eq!(brightest(&[]), 0.);
    }

    #[test]
    fn parses_bio_links_paragraphs_and_entities() {
        let html = "Hello &#34;world&#34;.\n\nWith <a href=\"spotify:artist:a1\" data-name=\"A\">Artist One</a> and more.\n\nEnd.";
        let blocks = parse_bio_blocks(html);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0][0].0, "Hello \"world\".");
        assert_eq!(blocks[1].len(), 3);
        assert_eq!(blocks[1][0].0, "With ");
        assert_eq!(
            blocks[1][1],
            (
                "Artist One".to_string(),
                Some("spotify:artist:a1".to_string())
            )
        );
        assert_eq!(blocks[1][2].0, " and more.");
        assert_eq!(blocks[2][0].0, "End.");
    }
}
