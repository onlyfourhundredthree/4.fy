//! The choice between the versions of the interface on the first start, and what puts one on.
use super::*;
use rust_glass::{accessibility::Role, text::TextAlign};

/// A cover in a few shapes for the pictures of the first start, when there is no song yet.
fn dusk(ui: &mut Ui, a: Rect, corner: f32) {
    let sea = a.top() + a.height() * 0.58;
    let sun = Rect::from_center_size(vec2(a.left() + a.width() * 0.6, sea - a.height() * 0.13), Vec2::splat(a.width() * 0.34));
    let mut p = ui.painter();
    let inside = p.add_mask(a, corner, false, Default::default());
    p.with_mask(inside, |p| {
        p.gradient(Rect { min: a.min, max: vec2(a.right(), sea) }, 0., Color::hex(0x2a2f5c), Color::hex(0xf0a06e), vec2(0., 1.));
        p.fill(sun, Corner::Capsule, Color::hex(0xfceccd));
        p.gradient(Rect { min: vec2(a.left(), sea), max: a.max }, 0., Color::hex(0xc4603f), Color::hex(0x1d2448), vec2(0., 1.))
    })
}
/// The pictures that all versions are shown with there.
fn sample(ui: &mut Ui, a: Rect, corner: f32, n: usize) {
    const COLORS: [(u32, u32); 4] = [(0x1f5f66, 0xe7a35c), (0x2b4f86, 0x9db7d6), (0x2f8a78, 0xf0e3cf), (0xd9542f, 0xf6c445)];
    match n.checked_sub(1).and_then(|n| COLORS.get(n)) {
        Some((top, bottom)) => ui.painter().gradient(a, corner, Color::hex(*top), Color::hex(*bottom), vec2(0.3, 1.)),
        None => dusk(ui, a, corner),
    }
}
/// What a version is like, in a few words.
pub fn note(skin: Skin) -> &'static str {
    match skin {
        Skin::Glass => tr("The color of the cover, plain glass"),
        Skin::Island => tr("A glowing island on a dark ground"),
        Skin::Spotify => tr("Like the desktop app, the lightest one"),
    }
}
/// The first thing a new listener sees. All versions are there as small windows, and nothing happens
/// before the button below them is pressed.
pub fn choose(ctx: &mut Context) -> Option<Skin> {
    let s = ctx.screen;
    // Side by side, or one below the other on a phone.
    let tall = s.width() < 600.;
    let id = Id::new("first-look");
    let mut on: Skin = ctx.try_get(id).unwrap_or_default();
    let mut done = false;
    region(ctx, "choose-skin", s, |ui| {
        let (title, words) = (tr("How should Fourify look?"), tr("You can switch at any time on the Themes page."));
        let side = if tall { 24. } else { 40. };
        let room = s.width() - 2. * side;
        let sizes: &[f32] = if tall { &[27., 24., 21.] } else if s.height() < 620. { &[32., 27.] } else { &[42., 34., 27.] };
        let size = fit_title(ui, title, room, sizes);
        let words = ui.layout_text(words, &TextStyle::new(if tall { 14. } else { 15. }).wrap(room.min(420.)).align(TextAlign::Center));
        // Little is left between the parts of a low window.
        let gap = ((s.height() - 430.) * 0.12).clamp(12., 44.);
        let (line, below, button_h) = ((size * 1.24).round(), if tall { 56. } else { 60. }, 46.);
        let rest = line + 6. + words.size.y + gap + button_h + gap;
        let free = s.height() - 24. - rest;
        let shape = themes::SHAPE;
        // On a phone the words are next to the window, otherwise below it.
        let (count, apart) = (Skin::ALL.len() as f32, if tall { 18. } else if room < 900. { 20. } else { 32. });
        let w = if tall {
            ((free - (count - 1.) * apart) / count / shape).min(room * 0.54).min(260.)
        } else {
            ((free - below) / shape).min((room - (count - 1.) * apart) / count).min(400.)
        };
        let w = w.max(120.).round();
        let h = (w * shape).round();
        let all = rest + if tall { count * h + (count - 1.) * apart } else { h + below };
        let mut y = s.top() + ((s.height() - all) * 0.5).max(12.);
        let a = rect(s.left() + side, y, room, line);
        mark_heading(ui, a, title);
        center(ui, a, title, size, Weight::Bold, WHITE);
        y += line + 6.;
        let b = rect(s.center().x - words.size.x.max(room.min(420.)) * 0.5, y, room.min(420.), words.size.y);
        if let Some(n) = ui.access(ui.make_id("note"), Role::Label, b) {
            n.label(tr("You can switch at any time on the Themes page."));
        }
        ui.painter().text(b.min, &words, muted_color());
        y += words.size.y + gap;
        let left = if tall { s.left() + side } else { (s.center().x - (count * w + (count - 1.) * apart) * 0.5).round() };
        for (n, (skin, name)) in Skin::ALL.into_iter().rev().enumerate() {
            let name = tr(name);
            let a = if tall { rect(left, y + n as f32 * (h + apart), room, h) } else { rect(left + n as f32 * (w + apart), y, w, h + below) };
            let pic = sub(a, 0., 0., w, h);
            let (r, over) = hit_line(ui, ("skin", n), a, name);
            if let Some(node) = ui.ctx.access_edit(r.id) {
                node.label = format!("{name}. {}", note(skin));
                node.role = Role::RadioButton;
                node.toggled(on == skin);
            }
            let t = ui.ctx.animate_bool(r.id.with("on"), on == skin, Tuning::SNAP).clamp(0., 1.);
            let scene = themes::Scene { wall: None, color: Color::hex(DUSK), art: &mut sample };
            themes::window(ui, pic, Default::default(), skin, scene);
            themes::ring(ui, pic, t, over);
            if tall {
                let (x, wide) = (pic.right() + 18., a.right() - pic.right() - 18.);
                let words = clamp(ui, note(skin), 13., Weight::Regular, wide, 3);
                let top = (pic.center().y - (words.size.y + 24.) * 0.5).round();
                text(ui, rect(x, top, wide - 28., 21.), name, 15.5, Weight::Bold, WHITE);
                ui.painter().text(vec2(x, top + 24.), &words, muted_color());
                themes::tick(ui, vec2(a.right() - 11., top + 10.5), t)
            } else {
                let b = rect(pic.left(), pic.bottom() + 17., w, 22.);
                center(ui, b, name, 17., Weight::Bold, WHITE);
                center(ui, b.translate(vec2(0., 24.)), note(skin), 13.5, Weight::Regular, MUTED)
            }
            if r.clicked() {
                on = skin
            }
        }
        y += all - rest + gap;
        let wide = if tall { room } else { button_width(ui, tr("Continue"), 15., 56., 148.) };
        let b = Rect::from_center_size(vec2(s.center().x, y + button_h * 0.5), vec2(wide, button_h));
        done = button(ui, "continue", b, tr("Continue"), None, 15., Tone::Main, true)
    });
    ctx.set(id, on);
    done.then_some(on)
}
/// Remembers the choice of somebody who has not signed in yet. Afterwards [`Desk::save`] does.
pub fn store(skin: Skin) {
    store_to(&user_data::data_dir().join("interface.json"), skin)
}

fn store_to(path: &std::path::Path, skin: Skin) {
    let old = user_data::read_settings(path);
    let mut all = old.as_ref().and_then(|b| serde_json::from_slice::<serde_json::Map<_, _>>(b).ok()).unwrap_or_else(|| {
        // What cannot be read is kept, like [`Desk::new`] does.
        if old.is_some() {
            let _ = std::fs::copy(path, path.with_extension("json.bak"));
        }
        Default::default()
    });
    all.insert("skin".into(), serde_json::json!(skin));
    let _ = user_data::write_settings(path, serde_json::Value::Object(all).to_string().as_bytes());
}

impl Desk {
    /// The version as it comes, without a theme of somebody else.
    pub fn set_skin(&mut self, ctx: &mut Context, skin: Skin) {
        self.use_theme_named(ctx, themes::official(skin))
    }
    pub fn show_skin(&mut self, ctx: &mut Context, skin: Skin) {
        self.extra.skin = Some(skin);
        css::set_skin(skin);
        self.look = Look::of(skin, &self.extra.glass);
        self.look.apply(ctx);
        // Only one of the two keeps blurred covers.
        self.art.clear(ctx);
        ctx.close_popups();
        ctx.request_repaint()
    }
}

#[test]
fn a_choice_before_signing_in_keeps_the_other_settings() {
    let dir = std::env::temp_dir().join(format!("rustify-skin-test-{}", std::process::id()));
    let path = dir.join("interface.json");
    let _ = std::fs::remove_dir_all(&dir);
    let read = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();

    store_to(&path, Skin::Glass);
    assert_eq!(read(), serde_json::json!({ "skin": Skin::Glass }));
    std::fs::write(&path, r#"{ "zoom": 1, "of a later version": [2] }"#).unwrap();
    store_to(&path, Skin::Spotify);
    assert_eq!(read(), serde_json::json!({ "skin": Skin::Spotify, "zoom": 1, "of a later version": [2] }));
    let extra: Extras = serde_json::from_value(read()).unwrap();
    assert_eq!((extra.skin, extra.zoom, extra.lyric_size), (Some(Skin::Spotify), 1, 1));
    assert_eq!(serde_json::from_str::<Extras>("{}").unwrap().skin, None, "older settings ask once");

    std::fs::write(&path, "{ damaged").unwrap();
    store_to(&path, Skin::Glass);
    assert_eq!(std::fs::read(path.with_extension("json.bak")).unwrap(), b"{ damaged");
    let _ = std::fs::remove_dir_all(&dir);
}
