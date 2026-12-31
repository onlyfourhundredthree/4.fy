//! Scripted walks through the app: fixtures in, PNGs out. `LAB_OUT` names the folder.
//!
//! Widgets are found by their accessible name, so the scripts survive changes of layout, and
//! a control that loses its name fails them.
use super::*;
use crate::menus::Menu;
use rustify_player::{EqBlend, FilterBlend, VolumeBlend};
use fixture::{BAD_EMPTY, BAD_ENDLESS, BAD_FIELDS, BAD_HUGE, BAD_OFFLINE};
use rust_glass::{accessibility::{Node, Role}, headless::Headless, input::{Event as E, Modifiers}};

const NORMAL: (u32, u32) = (1340, 844);
const SMALL: (u32, u32) = (760, 540);
const WIDE: (u32, u32) = (1904, 1026);

/// The app, its glow, and the most zoom its window has room for.
struct Demo(Desk, ImageId, f32);
impl App for Demo {
    fn zoom(&self) -> f32 {
        zoom(self.0.extra.zoom).min(self.2)
    }
    fn update(&mut self, ctx: &mut Context, info: &FrameInfo) {
        self.0.tick(ctx);
        self.0.shell(ctx, self.1);
        self.0.copy_debug_info(ctx, None, info);
    }
}
struct Walk {
    host: Headless,
    app: Demo,
    size: (u32, u32),
    out: PathBuf,
}
fn list(id: &str) -> Route {
    Route::item(&format!("spotify:playlist:{id}"))
}
impl Walk {
    async fn new(size: (u32, u32)) -> Self {
        Self::scaled(size, 1.).await
    }
    /// Walks count in points, so the interface is a little smaller there than in the app. This
    /// one is drawn with as many pixels per point as asked for.
    async fn scaled(size: (u32, u32), ppp: f32) -> Self {
        std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
        assert!(fixture::active(), "set RUSTIFY_FIXTURE, or this test would sign in for real");
        let mut host = Headless::new(size.0, size.1, ppp).expect("a GPU");
        // The same look as `Fourify::setup`.
        host.ctx.theme.dark = true;
        host.ctx.theme.accent = ACCENT;
        host.ctx.theme.body_size = 15.;
        host.ctx.theme.scroll_bars = false;
        host.ctx.set_accessibility(true);
        let mut desk = Desk::new(AuthSession::from_default().await.expect("fixture session"));
        desk.v.restore = None;
        desk.news = None;
        desk.player.set_volume(0.);
        let glow = glow(&mut host.ctx);
        let out = PathBuf::from(std::env::var("LAB_OUT").unwrap_or("target/ui-lab/shots".into()));
        std::fs::create_dir_all(&out).expect("output folder");
        let mut walk = Self { host, app: Demo(desk, glow, f32::MAX), size, out };
        walk.events(&[E::Focus(true)]);
        walk.wait().await;
        walk
    }
    /// A window with the second song of an album paused at 1:14.
    async fn playing(size: (u32, u32)) -> Self {
        let mut w = Self::new(size).await;
        w.play("water", 1, 74_000, true).await;
        w
    }
    fn desk(&mut self) -> &mut Desk {
        &mut self.app.0
    }
    fn desk_ref(&self) -> &Desk {
        &self.app.0
    }
    fn events(&mut self, events: &[E]) {
        self.host.step(&mut self.app, 1. / 60., events);
    }
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.events(&[]);
        }
    }
    /// Steps until pages and covers have arrived and motion has settled.
    async fn wait(&mut self) {
        let start = Instant::now();
        loop {
            self.frames(3);
            tokio::time::sleep(Duration::from_millis(15)).await;
            let d = &self.app.0;
            let loading = d.loading.keys().any(|r| r.uri() != BAD_ENDLESS);
            if start.elapsed().as_millis() > 450 && !loading && d.art.idle() && !d.audio.audio_loading {
                break;
            }
            assert!(start.elapsed().as_secs() < 20, "still loading: {:?}", d.loading.keys());
        }
        self.host.settle(&mut self.app, 1.2);
    }
    async fn go(&mut self, r: Route) {
        self.app.0.go(r);
        self.wait().await;
    }
    /// Plays a fixture album and freezes it at `ms`, so the seek line is the same on every run.
    async fn play(&mut self, album: &str, index: usize, ms: u64, paused: bool) {
        let r = Route::item(&format!("spotify:album:{album}"));
        self.app.0.ensure(&r);
        self.wait().await;
        let page = self.app.0.pages[&r].clone();
        let (label, uri, tracks) = page.playback().expect("a playable page");
        self.app.0.start(label, uri, tracks, index);
        self.wait().await;
        self.app.0.player.seek_ms(ms);
        self.wait().await;
        assert!(self.app.0.audio.now_playing.is_some(), "playback did not start: {:?}", self.app.0.audio.error);
        if paused {
            self.app.0.player.send(PlayerCommand::SetPaused(true));
            self.wait().await;
        }
    }
    fn node(&self, label: &str) -> Option<&Node> {
        self.host.ctx.access_nodes().iter().rev().find(|n| n.label == label && n.role != Role::Heading && self.host.ctx.screen.contains(n.rect.center()))
    }
    /// Center of the topmost widget with this accessible name. The player is drawn after the page.
    fn find(&self, label: &str) -> Option<Vec2> {
        self.node(label).map(|n| n.rect.center())
    }
    /// Center of the uppermost widget with this name.
    fn top(&self, label: &str) -> Vec2 {
        let all = self.host.ctx.access_nodes().iter().filter(|n| n.label == label && n.role != Role::Heading);
        all.map(|n| n.rect.center()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or_else(|| panic!("no widget named {label:?}"))
    }
    fn at(&mut self, p: Vec2) {
        self.events(&[E::PointerMoved(p)]);
    }
    fn press(&mut self, p: Vec2) {
        self.at(p);
        self.events(&[E::PointerDown]);
        self.events(&[E::PointerUp]);
    }
    fn right_press(&mut self, p: Vec2) {
        self.at(p);
        self.events(&[E::SecondaryDown]);
        self.frames(2);
    }
    fn click(&mut self, label: &str) {
        let p = self.find(label).unwrap_or_else(|| panic!("no widget named {label:?}"));
        self.press(p);
    }
    fn key(&mut self, key: Key, command: bool, shift: bool) {
        self.events(&[E::Modifiers(Modifiers { ctrl: command, command, shift, ..Default::default() }), E::Key(key)]);
        self.events(&[E::Modifiers(Modifiers::default())]);
    }
    fn tap(&mut self, key: Key) {
        self.key(key, false, false)
    }
    /// Drags the edge of the library by `dx`, bit by bit like a hand does.
    async fn pull(&mut self, dx: f32) {
        let p = self.find("Library width").expect("an edge to drag");
        self.at(p);
        self.events(&[E::PointerDown]);
        for n in 1..=12 {
            self.at(p + vec2(dx * n as f32 / 12., 0.))
        }
        self.events(&[E::PointerUp]);
        self.wait().await;
    }
    /// The width of the page, as the line above it.
    fn page(&self) -> Rect {
        let [_, back, _, me, _] = self.app.0.v.floating;
        Rect { min: back.min, max: me.max }
    }
    /// Names in the library column, in reading order.
    fn shelf(&mut self) -> Vec<String> {
        let names: HashSet<String> = self.desk().library().iter().map(|i| i.name.clone()).collect();
        let (edge, player) = (self.desk().v.library_edge, self.desk().v.floating[0]);
        let mut out: Vec<_> = self.host.ctx.access_nodes().iter().filter(|n| n.rect.right() <= edge.right() && !player.contains(n.rect.center()) && names.contains(&n.label)).map(|n| (n.rect.top() as i32, n.rect.left() as i32, n.label.clone())).collect();
        out.sort();
        out.dedup();
        out.into_iter().map(|n| n.2).collect()
    }
    /// Scrolls the page until the control is `y` below the top of the window.
    async fn scroll_to(&mut self, label: &str, y: f32) {
        // At the edge of the page, where no slider takes the wheel.
        let at = self.page().left() + 2.;
        self.at(vec2(at, 200.));
        // What is far below is not drawn yet.
        for _ in 0..20 {
            if self.host.ctx.access_nodes().iter().any(|n| n.label == label) {
                break;
            }
            self.events(&[E::Scroll(vec2(0., -300.))]);
            self.frames(30);
        }
        let nodes = self.host.ctx.access_nodes();
        let top = nodes.iter().rev().find(|n| n.label == label).unwrap_or_else(|| panic!("no widget named {label:?}")).rect.top();
        self.events(&[E::Scroll(vec2(0., y - top))]);
        self.wait().await;
        self.at(Vec2::ZERO);
        self.wait().await;
    }
    /// Scrolls the page back to its beginning.
    async fn scroll_up(&mut self) {
        let edge = self.page().left() + 2.;
        self.at(vec2(edge, 200.));
        self.events(&[E::Scroll(vec2(0., 50_000.))]);
        self.wait().await;
        self.at(Vec2::ZERO);
        self.wait().await;
    }
    /// Name of what the keyboard is on.
    fn on(&self) -> String {
        let id = self.host.ctx.key_focus();
        self.host.ctx.access_nodes().iter().rev().find(|n| Some(n.id) == id).map(|n| n.label.clone()).unwrap_or_default()
    }
    fn text(&mut self, s: &str) {
        self.events(&[E::Text(s.into())]);
    }
    fn uri(&mut self) -> String {
        self.desk().route.uri().to_owned()
    }
    fn save(&self, name: &str) {
        let image = image::RgbaImage::from_raw(self.size.0, self.size.1, self.host.pixels()).expect("a full frame");
        image.save(self.out.join(format!("{name}.png"))).expect("a writable folder");
    }
    /// Named rows that start left of `x` and react to the pointer at both their top and bottom
    /// edge, so a row that is cut off, or lies under the player, does not count.
    fn seen(&mut self, labels: &HashSet<String>, x: f32) -> usize {
        let nodes = self.host.ctx.access_nodes();
        let rows: HashMap<i32, Rect> = nodes
            .iter()
            .filter(|n| labels.contains(&n.label) && n.rect.left() < x && n.rect.height() > 30.)
            .map(|n| (n.rect.top() as i32, n.rect))
            .collect();
        let player = self.app.0.v.floating[0];
        rows.into_values()
            .filter(|r| !r.intersects(&player))
            .filter(|r| {
                [r.top() + 3., r.bottom() - 3.].into_iter().all(|y| {
                    self.at(vec2(r.left() + 20., y));
                    self.frames(2);
                    self.host.ctx.cursor == rust_glass::context::Cursor::Pointer
                })
            })
            .count()
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn every_page() {
    let mut w = Walk::new(NORMAL).await;
    w.save("00-idle");
    w.play("water", 1, 74_000, true).await;
    for (name, route) in [
        ("01-home", Route::home()),
        ("02-playlist", list("m_road")),
        ("03-album", Route::item("spotify:album:water")),
        ("04-artist", Route::item("spotify:artist:juno")),
        ("05-library", Route::library()),
        ("06-search", Route::Search("ода".into())),
        ("07-no-results", Route::Search("zzzz".into())),
        ("08-error", Route::item(BAD_OFFLINE)),
        ("09-loading", Route::item(BAD_ENDLESS)),
        ("10-empty", Route::item(BAD_EMPTY)),
        ("11-broken", Route::item(BAD_FIELDS)),
        ("12-show", Route::item("spotify:show:pod_city")),
        ("13-episode", Route::item("spotify:episode:pod_city0")),
        ("14-song", Route::item("spotify:track:arcade1")),
        ("15-browse", Route::Search(String::new())),
        ("16-recents", Route::Recents(0)),
        ("17-folder", Route::Library("spotify:user:mira:folder:trips".into())),
        ("18-listener", Route::User("spotify:user:loop".into())),
        ("19-files", Route::Files),
        ("20-settings", Route::Settings),
        ("21-no-category", Route::Home("audiobooks".into())),
    ] {
        w.go(route).await;
        w.save(name);
        let mut ids = HashSet::new();
        let twice = w.host.ctx.access_nodes().iter().find(|n| !ids.insert(n.id)).map(|n| n.label.clone());
        assert!(twice.is_none(), "{name}: two widgets share the state of {twice:?}");
    }
    w.go(Route::home()).await;
    for (name, pane) in [("22-queue", Pane::Queue), ("23-lyrics", Pane::Lyrics), ("24-details", Pane::Details), ("25-devices", Pane::Connect), ("26-output", Pane::AudioOutput)] {
        w.desk().v.pane = pane;
        w.wait().await;
        w.save(name);
    }
    w.desk().v.pane = Pane::None;
    w.play("harbor", 1, 74_000, true).await;
    w.save("27-light-cover");
    // Everything that can be pressed has a name for a screen reader.
    let nameless: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.role.clickable() && n.label.is_empty()).map(|n| n.rect).collect();
    assert!(nameless.is_empty(), "controls without a name at {nameless:?}");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn every_size() {
    let titles: HashSet<String> = fixture::all_tracks().into_iter().map(|t| t.title).collect();
    for (size, tag, rows) in [(SMALL, "small", 2), ((1000, 640), "medium", 4), (NORMAL, "normal", 9), (WIDE, "wide", 13), ((2560, 1400), "huge", 21)] {
        let mut w = Walk::playing(size).await;
        w.save(&format!("30-{tag}-home"));
        w.go(list("m_road")).await;
        let seen = w.seen(&titles, f32::MAX);
        assert!(seen >= rows, "{tag}: {seen} tracks are in view, {rows} have to be");
        w.at(Vec2::ZERO);
        w.save(&format!("31-{tag}-playlist"));
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        w.save(&format!("32-{tag}-queue"));
        // Somebody else's playlist has the most buttons in its head.
        w.go(list("m_rain")).await;
        let more = w.node("More options").expect("the menu of the page").rect;
        assert!(more.right() <= size.0 as f32 - w.desk().look.side - w.desk().look.gap, "{tag}: the menu of the page is under the queue");
        w.save(&format!("39-{tag}-someones-playlist"));
        w.desk().v.pane = Pane::None;
        w.go(Route::item("spotify:artist:juno")).await;
        w.save(&format!("33-{tag}-artist"));
        w.go(Route::Search("vera".into())).await;
        w.save(&format!("34-{tag}-search"));
        w.go(Route::Settings).await;
        w.save(&format!("35-{tag}-settings"));
        w.desk().expand_player();
        w.wait().await;
        w.save(&format!("36-{tag}-stage"));
        w.tap(Key::Char('l'));
        w.wait().await;
        w.save(&format!("37-{tag}-stage-lyrics"));
        w.tap(Key::F(11));
        w.wait().await;
        w.save(&format!("38-{tag}-full-screen"));
        w.tap(Key::Escape);
        w.tap(Key::Escape);
        w.wait().await;
        assert!(!w.desk().v.expanded && !w.desk().v.fullscreen);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn songs_are_mixed() {
    for (skin, size, tag) in [(Skin::Spotify, NORMAL, "sp"), (Skin::Glass, NORMAL, "glass"), (Skin::Spotify, SMALL, "sp-small"), (Skin::Glass, SMALL, "glass-small")] {
        let mut w = Walk::playing(size).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().extra.mixes.remove("spotify:playlist:m_road");
        w.go(list("m_road")).await;
        w.click("Mix");
        w.wait().await;
        w.save(&format!("mix-40-{tag}-list"));
        if size == SMALL {
            w.at(vec2(size.0 as f32 * 0.6, 200.));
            w.events(&[E::Scroll(vec2(0., -240.))]);
            w.wait().await;
        }
        let first = w.top("Transition: Auto");
        w.press(first);
        w.wait().await;
        w.save(&format!("mix-41-{tag}-editor"));
        let current = |w: &mut Walk| w.desk().mixer.editor.as_ref().and_then(|e| e.draft);
        assert_eq!(current(&mut w), None);
        if size == SMALL {
            w.tap(Key::Escape);
            w.wait().await;
            w.desk().toggle_mix("spotify:playlist:m_road");
            w.wait().await;
            continue;
        }
        // The same word names an equalizer further down.
        let rise = w.top("Rise");
        w.press(rise);
        w.wait().await;
        let t = current(&mut w).unwrap_or_else(|| panic!("{tag}: a draft transition"));
        assert_eq!((t.volume, t.eq, t.filter, t.shift), (VolumeBlend::Overlap, EqBlend::BassSwap, FilterBlend::None, [0, 0]));
        w.click("Save");
        w.wait().await;
        let stored = |w: &mut Walk| w.desk().extra.mixes.get("spotify:playlist:m_road").and_then(|m| m.pairs.values().next().copied());
        assert_eq!(stored(&mut w).map(|t| (t.volume, t.eq, t.filter)), Some((VolumeBlend::Overlap, EqBlend::BassSwap, FilterBlend::None)), "{tag}");
        w.save(&format!("mix-43-{tag}-rise"));
        // The first song leaves four beats earlier, moved by keys instead of the hand.
        let song = match &w.desk().pages[&list("m_road")].playback().unwrap().2[0] {
            t => t.title.clone(),
        };
        let nodes = w.host.ctx.access_nodes();
        let lane = nodes
            .iter()
            .find(|n| n.role == rust_glass::accessibility::Role::Slider && n.label == song)
            .or_else(|| nodes.iter().find(|n| n.role == rust_glass::accessibility::Role::Slider && n.rect.height() > 40.))
            .expect("a waveform")
            .rect;
        // Beside the card: in the middle of it a press takes the curve of the volume.
        let lane = vec2(lane.left() + 20., lane.center().y);
        let before = w.desk().mixer.editor.as_ref().unwrap().songs.clone();
        let prior = w.desk().planned(before.each_ref(), Some(&t)).unwrap();
        // The wave follows the hand, and one undo takes that back.
        w.at(lane);
        w.events(&[E::PointerDown]);
        for n in 1..=8 {
            w.at(lane + vec2(n as f32 * 6., 0.));
        }
        w.events(&[E::PointerUp]);
        w.wait().await;
        let start = current(&mut w).and_then(|t| t.start_ms[0]);
        assert!(start.is_some_and(|ms| ms < prior.leave_ms), "{start:?} after {}", prior.leave_ms);
        w.key(Key::Char('z'), true, false);
        w.wait().await;
        assert_eq!(current(&mut w), Some(t));
        // The buttons between the two waves are above them.
        w.at(Vec2::ZERO);
        w.wait().await;
        w.click("Stop transition preview");
        w.wait().await;
        w.click("Play transition preview");
        w.wait().await;
        w.click("Length in bars");
        w.wait().await;
        w.click("4 bars");
        w.wait().await;
        assert_eq!(current(&mut w).map(|t| t.bars), Some(4));
        w.key(Key::Char('z'), true, false);
        w.wait().await;
        assert_eq!(current(&mut w), Some(t));
        w.press(lane);
        for _ in 0..4 {
            w.tap(Key::Left)
        }
        w.wait().await;
        let moved = current(&mut w).unwrap();
        let edited = w.desk().planned(before.each_ref(), Some(&moved)).unwrap();
        let grid = w.desk().grid(&before[0].uri).unwrap();
        let expected = if prior.bars > 0 {
            grid.beats.iter().rev().filter(|b| u64::from(b.0) < prior.leave_ms).nth(3).unwrap().0 as u64
        } else { prior.leave_ms - 4000 };
        assert_eq!(edited.leave_ms, expected);
        assert_eq!(edited.enter_ms, prior.enter_ms);
        assert_eq!(stored(&mut w), Some(t));
        // What the player opens takes the place of the editor, after a question.
        w.click("Queue");
        w.wait().await;
        assert!(w.desk().v.pane == Pane::None && w.desk().mixer.confirm.is_some());
        w.save(&format!("mix-44-{tag}-question"));
        w.click("Keep editing");
        w.wait().await;
        assert_eq!(current(&mut w), Some(moved));
        w.click("Save");
        w.wait().await;
        w.save(&format!("mix-42-{tag}-custom"));
        let nameless: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.role.clickable() && n.label.is_empty()).map(|n| n.rect).collect();
        assert!(nameless.is_empty(), "{tag}: controls without a name at {nameless:?}");
        w.tap(Key::Escape);
        w.wait().await;
        assert!(w.find("Transition: Custom").is_some() && w.desk().route == list("m_road"), "{tag}: only the panel closes");
        let custom = w.top("Transition: Custom");
        w.press(custom);
        w.wait().await;
        let auto = w.top("Auto");
        w.press(auto);
        w.wait().await;
        w.click("Save");
        w.wait().await;
        assert_eq!(w.desk().extra.mixes.get("spotify:playlist:m_road").and_then(|m| m.pairs.values().next().copied()), None, "{tag}: nothing is kept for an automatic transition");
        w.tap(Key::Escape);
        w.wait().await;
        assert!(w.find("Transition: Auto").is_some());
        w.desk().toggle_mix("spotify:playlist:m_road");
        w.wait().await;
        assert!(w.find("Transition: Auto").is_none());
    }
}
/// The whole way: a list with Mix on, the tempos, the plan, and the player that follows it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_mix_plays_through() {
    let mut w = Walk::new(NORMAL).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.desk().extra.reduce = true;
    let route = list("m_road");
    w.go(route.clone()).await;
    let page = w.desk().pages[&route].clone();
    let (label, uri, tracks) = page.playback().expect("a playable page");
    w.desk().extra.mixes.remove(uri);
    w.desk().toggle_mix(uri);
    let short = rustify_core::mix::Transition { bars: 2, ..Default::default() };
    w.desk().extra.mixes.get_mut(uri).unwrap().pairs.insert(format!("{} {}", tracks[0].uri, tracks[1].uri), short);
    w.desk().start(label, uri, tracks, 0);
    w.wait().await;
    let (_, songs, blend) = w.desk().mixer.sent.clone().expect("the player knows how the first song ends");
    assert_eq!(songs, [tracks[0].uri.clone(), tracks[1].uri.clone()]);
    assert!(blend.length_ms > 3_000 && blend.length_ms < 4_500, "{blend:?}");
    w.desk().player.seek_ms(blend.leave_ms - 3_000);
    let (start, mut mixed) = (Instant::now(), false);
    loop {
        w.frames(1);
        tokio::time::sleep(Duration::from_millis(10)).await;
        let a = w.desk().local.clone();
        mixed |= a.mixing;
        assert!(!a.audio_loading || !mixed, "the next song has to be there already");
        if a.now_playing.as_ref().is_some_and(|t| t.uri == tracks[1].uri) {
            assert!(mixed, "the songs were never heard together");
            // The incoming song becomes current as soon as it starts over the outgoing tail.
            assert!(a.position_ms.abs_diff(blend.enter_ms) < 400, "at {} instead of {}", a.position_ms, blend.enter_ms);
            break;
        }
        assert!(start.elapsed().as_secs() < 15, "still at {} of the first song, blend {blend:?}", a.position_ms);
    }
    // The bar has switched to B, yet the editor for A -> B must still change
    // the sounding overlap. A separate preview would pause the main clock.
    let before = w.desk().local.clone();
    w.press(w.top("Transition: Custom"));
    w.frames(2);
    w.click("Fade");
    assert_ne!(blend.eq, EqBlend::None);
    for (expected, discard) in [(EqBlend::None, false), (blend.eq, true)] {
        if discard {
            w.tap(Key::Escape);
            w.frames(2);
            w.click("Discard");
        }
        loop {
            w.frames(1);
            let a = w.desk().local.clone();
            assert!(start.elapsed().as_secs() < 15 && a.mixing && a.is_playing() && a.mix_preview.is_none(), "lost the live mix while setting {expected:?}");
            assert_eq!(a.playback_generation, before.playback_generation);
            assert_eq!(a.finished_serial, before.finished_serial);
            if a.mixing_from.as_ref().is_some_and(|(from, b)| from == &tracks[0].uri && b.eq == expected)
                && a.position_ms > before.position_ms {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if !discard {
            w.save("mix-50-playing");
        }
    }
    assert_eq!(w.desk().chosen(uri, &tracks[0].uri, &tracks[1].uri), Some(short));
    w.wait().await;
    let next = w.desk().mixer.sent.clone().expect("and how the second one does").1;
    assert_eq!(next, [tracks[1].uri.clone(), tracks[2].uri.clone()]);
    // Whoever wants to fall asleep at the end of a song gets to hear that.
    w.desk().v.sleep = Some(SleepTimer::EndOfTrack { uri: tracks[1].uri.clone() });
    w.wait().await;
    assert!(w.desk().mixer.sent.is_none());
    w.desk().v.sleep = None;
    w.desk().player.set_repeat(RepeatMode::Context);
    w.desk().start(label, uri, tracks, tracks.len() - 1);
    w.wait().await;
    assert_eq!(w.desk().local.repeat, RepeatMode::Context);
    assert_eq!(w.desk().local.duration_ms, tracks.last().unwrap().duration_ms);
    assert!(w.desk().mixer.sent.is_none(), "repeat does not invent a transition back to the first row");
    w.desk().player.set_repeat(RepeatMode::Off);
    w.desk().toggle_mix(uri);
}
/// The choice of the first start, on its own.
struct Choice(Option<Skin>);
impl App for Choice {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let all = ctx.screen;
        ctx.background().fill(all, 0., Color::hex(0x15131f));
        self.0 = self.0.or(skin::choose(ctx));
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn spotify_version() {
    let mut w = Walk::playing(NORMAL).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    for (name, route) in [
        ("01-home", Route::home()),
        ("02-playlist", list("m_road")),
        ("03-album", Route::item("spotify:album:water")),
        ("04-artist", Route::item("spotify:artist:juno")),
        ("05-library", Route::library()),
        ("06-search", Route::Search("ода".into())),
        ("07-liked", Route::item(LIKED)),
        ("08-error", Route::item(BAD_OFFLINE)),
        ("10-empty", Route::item(BAD_EMPTY)),
        ("11-broken", Route::item(BAD_FIELDS)),
        ("12-show", Route::item("spotify:show:pod_city")),
        ("13-episode", Route::item("spotify:episode:pod_city0")),
        ("15-browse", Route::Search(String::new())),
        ("16-recents", Route::Recents(0)),
        ("18-listener", Route::User("spotify:user:loop".into())),
        ("20-settings", Route::Settings),
    ] {
        w.go(route).await;
        w.save(&format!("sp-{name}"));
        let mut ids = HashSet::new();
        let twice = w.host.ctx.access_nodes().iter().find(|n| !ids.insert(n.id)).map(|n| n.label.clone());
        assert!(twice.is_none(), "{name}: two widgets share the state of {twice:?}");
    }
    w.go(list("m_road")).await;
    for (name, pane) in [("22-queue", Pane::Queue), ("23-lyrics", Pane::Lyrics), ("24-details", Pane::Details), ("25-devices", Pane::Connect), ("26-output", Pane::AudioOutput)] {
        w.desk().v.pane = pane;
        w.wait().await;
        w.save(&format!("sp-{name}"));
    }
    let nameless: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.role.clickable() && n.label.is_empty()).map(|n| n.rect).collect();
    assert!(nameless.is_empty(), "controls without a name at {nameless:?}");
    // The lyrics are beside the page, so another page leaves them open.
    w.desk().v.pane = Pane::Lyrics;
    w.go(Route::home()).await;
    assert!(w.desk().v.pane == Pane::Lyrics);
    w.desk().v.pane = Pane::None;
    // And back, with everything that belongs to the glass.
    w.app.0.set_skin(&mut w.host.ctx, Skin::Glass);
    w.wait().await;
    assert!(w.host.ctx.theme.flat.is_none() && w.desk().look == Look::default());
    w.save("sp-29-back-to-glass");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn spotify_sidebar() {
    // Pixels and points of a maximized window on a 2560 by 1440 screen.
    let mut w = Walk::scaled((2560, 1440), 1.112).await;
    w.host.ctx.theme.scroll_bars = true;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.play("water", 1, 74_000, true).await;
    w.go(list("m_road")).await;
    w.desk().v.pane = Pane::Details;
    w.wait().await;
    w.save("sb-1-song");
    assert!(w.find("Share").is_none(), "the buttons wait for the pointer");
    let art = w.node("Show album art").or(w.node("About the artist")).expect("the artist").rect.center();
    w.at(art);
    w.frames(40);
    w.save("sb-2-song-hover");
    for name in ["Share", "Song options", "Close panel", "Open queue", "Show all"] {
        assert!(w.find(name).is_some(), "{name} is missing");
    }
    w.events(&[E::Scroll(vec2(0., -2000.))]);
    w.wait().await;
    w.save("sb-3-song-end");
    // The panel fades from one view to the next.
    w.click("Open queue");
    w.frames(5);
    w.save("sb-4-switch");
    w.wait().await;
    w.save("sb-5-queue");
    let row = w.desk().audio.upcoming[1].track.title.clone();
    let row = w.find(&row).map(|p| vec2(2100., p.y)).unwrap_or(vec2(2100., 420.));
    w.at(row);
    w.frames(40);
    w.save("sb-6-queue-hover");
    w.click("Recently played");
    w.wait().await;
    w.save("sb-7-played");
    // Songs that played are made up. A pause does not list one again.
    for (song, playing) in [(0, true), (1, false), (1, true), (1, true), (0, true)] {
        let now_playing = Some(w.desk().audio.upcoming[song].track.clone());
        let before = w.desk().audio.clone();
        w.desk().audio = Arc::new(PlayerState { now_playing, playing, paused: false, ..(*before).clone() });
        w.desk().remember_played();
        w.desk().audio = before;
    }
    let titles: Vec<_> = w.desk().extra.played.iter().map(|p| p.title.clone()).collect();
    let next: Vec<_> = w.desk().audio.upcoming.iter().map(|u| u.track.title.clone()).collect();
    assert_eq!(titles[..3], [&*next[0], &*next[1], &*next[0]]);
    w.wait().await;
    w.save("sb-7-played-here");
    // The tabs lead from there to the lyrics, and back.
    w.click("Lyrics");
    w.wait().await;
    assert!(w.desk().v.pane == Pane::Lyrics && w.find("Recently played").is_none());
    w.save("sb-9-lyrics");
    w.click("Queue");
    w.wait().await;
    assert!(w.desk().v.pane == Pane::Queue);
}
/// Lyrics with held and quick words, a pause, and lines that not everybody can read.
fn sung_page() -> Page {
    let line = |start_ms: u64, words: &str, cues: &[(usize, u64, u64)]| lyrics::LyricLine {
        start_ms,
        words: words.into(),
        syllables: cues.iter().map(|&(start, from, until)| lyrics::Syllable { start, start_ms: from, end_ms: Some(until) }).collect(),
        ..Default::default()
    };
    let lines = vec![
        line(6_000, "Every lamp along the harbour", &[(0, 6_000, 6_300), (6, 6_300, 7_500), (11, 7_600, 7_900), (17, 7_900, 8_050), (21, 8_050, 9_200)]),
        line(10_000, "春が来た　山に来た", &[(0, 10_000, 10_800), (3, 10_800, 11_000), (6, 11_000, 11_400), (9, 11_400, 12_000), (15, 12_600, 13_200), (18, 13_200, 13_400), (21, 13_400, 13_800), (24, 13_800, 14_600)]),
        line(15_000, "東京の大きい空を見上げて、もう一度だけ歌いたいと思った夜のこと", &[]),
        line(21_000, "꽃피는 산골", &[(0, 21_000, 21_600), (10, 21_700, 22_800)]),
        line(32_000, "And start again from two", &[]),
    ];
    Page::Lyrics(lyrics::Lyrics { sync_type: "SYLLABLE_SYNCED".into(), lines, provider_display_name: Some("Fourify fixtures".into()), ..Default::default() })
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lyrics_are_sung() {
    for (skin, tag) in [(Skin::Spotify, "flat"), (Skin::Glass, "glass")] {
        let mut w = Walk::scaled((1700, 1060), 1.25).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.play("water", 1, 0, true).await;
        let uri = w.desk().audio.now_playing.as_ref().unwrap().uri.clone();
        w.desk().pages.insert(Route::Lyrics(uri.clone()), Arc::new(sung_page()));
        w.desk().extra.lyric_mode = LyricMode::Fill;
        w.desk().v.pane = if skin == Skin::Spotify { Pane::Lyrics } else { Pane::None };
        w.desk().v.expanded = skin == Skin::Glass;
        w.desk().v.stage.mode = 1;
        w.wait().await;
        w.wait().await;
        for (n, ms) in [2_500, 6_900, 8_600, 10_500, 12_900, 17_600, 22_100, 26_500, 33_000].into_iter().enumerate() {
            w.desk().player.seek_ms(ms);
            w.wait().await;
            w.save(&format!("ly-{tag}-{}-{ms}", n + 1));
        }
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn podcast_order_can_be_chosen() {
    for (skin, size, tag) in [
        (Skin::Spotify, NORMAL, "spotify"),
        (Skin::Glass, NORMAL, "glass"),
        (Skin::Spotify, SMALL, "spotify-small"),
        (Skin::Glass, SMALL, "glass-small"),
    ] {
        let mut w = Walk::new(size).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.desk().extra.show_sort.clear();
        if let Ok(mut sorts) = w.desk().jobs.show_sort.lock() {
            sorts.clear();
        }
        let route = Route::item("spotify:show:pod_city");
        w.go(route.clone()).await;
        let names = |w: &mut Walk| match w.desk().pages.get(&route).map(|p| &**p) {
            Some(Page::Show(s, _)) => s.episodes.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
            _ => panic!("no show page"),
        };
        let oldest = names(&mut w);
        assert_eq!(oldest.len(), 6);
        assert_eq!(w.desk().episode_sort_for(route.uri()), EpisodeSort::Oldest);
        assert!(w.node("Oldest first").is_some(), "{tag}: no order control");
        w.save(&format!("podcast-01-{tag}-oldest"));
        w.click("Oldest first");
        w.wait().await;
        w.save(&format!("podcast-01-{tag}-menu"));
        w.click("Newest first");
        w.wait().await;
        let newest: Vec<_> = oldest.iter().rev().cloned().collect();
        assert_eq!(names(&mut w), newest);
        assert_eq!(w.desk().extra.show_sort.get(route.uri()), Some(&EpisodeSort::Newest));
        assert!(w.node("Newest first").is_some(), "{tag}: the chosen order is not shown");
        w.save(&format!("podcast-02-{tag}-newest"));
        // A fresh load of the page keeps the chosen order.
        w.go(Route::home()).await;
        w.desk().pages.remove(&route);
        w.go(route.clone()).await;
        assert_eq!(names(&mut w), newest);
        w.click("Newest first");
        w.wait().await;
        w.click("Oldest first");
        w.wait().await;
        assert_eq!(names(&mut w), oldest);
        assert_eq!(w.desk().episode_sort_for(route.uri()), EpisodeSort::Oldest);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn spotify_version_at_every_size() {
    let titles: HashSet<String> = fixture::all_tracks().into_iter().map(|t| t.title).collect();
    for (size, tag, rows) in [(SMALL, "small", 1), ((1000, 640), "medium", 2), (WIDE, "wide", 7), ((2560, 1400), "huge", 14)] {
        let mut w = Walk::playing(size).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
        w.wait().await;
        w.save(&format!("sp-30-{tag}-home"));
        w.go(list("m_rain")).await;
        w.save(&format!("sp-31-{tag}-playlist"));
        let seen = w.seen(&titles, f32::MAX);
        assert!(seen >= rows, "{tag}: {seen} tracks are in view, {rows} have to be");
        w.at(Vec2::ZERO);
        w.desk().v.pane = Pane::Details;
        w.wait().await;
        w.save(&format!("sp-32-{tag}-now-playing"));
        // The buttons in the head of the page stand next to one another, not on top of each other.
        let nodes: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.role.clickable()).map(|n| (n.label.clone(), n.rect)).collect();
        let first = nodes.iter().filter(|n| n.0 == "Shuffle").map(|n| n.1).min_by(|a, b| a.top().total_cmp(&b.top())).expect("a button to shuffle");
        let line: Vec<_> = nodes.iter().filter(|(_, r)| (first.left()..first.left() + 400.).contains(&r.left()) && (first.top()..first.bottom()).contains(&r.center().y) && r.height() < 60.).collect();
        for (n, a) in line.iter().enumerate() {
            for b in &line[n + 1..] {
                assert!(a.1.right() <= b.1.left() + 1. || b.1.right() <= a.1.left() + 1., "{tag}: {a:?} and {b:?}");
            }
        }
        w.desk().v.pane = Pane::Lyrics;
        w.wait().await;
        w.save(&format!("sp-33-{tag}-lyrics"));
        w.desk().v.pane = Pane::None;
        w.go(Route::Settings).await;
        w.save(&format!("sp-34-{tag}-settings"));
        w.desk().expand_player();
        w.wait().await;
        w.save(&format!("sp-35-{tag}-stage"));
        w.tap(Key::Char('l'));
        w.wait().await;
        w.save(&format!("sp-36-{tag}-stage-lyrics"));
        let screen = w.host.ctx.screen;
        let outside: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.role.clickable() && !screen.expand(1.).contains(n.rect.max) && n.rect.top() < screen.bottom() && n.rect.right() > screen.right() + 1.).map(|n| n.label.clone()).collect();
        assert!(outside.is_empty(), "{tag}: {outside:?} are cut off");
    }
}
/// The song closes to a strip at the edge of the window, looks out of it under the pointer, comes
/// back with a press, and is as wide as it is pulled.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_song_closes_to_a_strip() {
    let mut w = Walk::scaled((2560, 1440), 1.112).await;
    w.host.ctx.theme.scroll_bars = true;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.play("water", 1, 74_000, true).await;
    w.go(list("m_road")).await;
    let screen = w.host.ctx.screen;
    let show = "Show Now Playing view";
    let strip = w.node(show).expect("the strip").rect;
    assert!((strip.width() - sidebar::STRIP).abs() < 0.5 && strip.right() == screen.right(), "{strip:?}");
    assert!(w.find("Song details").is_none(), "the bar has no button for it");
    w.save("np-1-strip");
    w.at(strip.center());
    w.frames(60);
    let peek = w.node(show).unwrap().rect;
    assert!((peek.width() - sidebar::PEEK).abs() < 0.5, "{peek:?}");
    w.save("np-2-peek");
    w.events(&[E::PointerDown]);
    w.events(&[E::PointerUp]);
    w.frames(5);
    assert!(w.desk().v.pane == Pane::Details);
    w.save("np-3-opening");
    w.frames(40);
    w.save("np-4-open");
    assert!(w.find(show).is_none());
    let edge = w.node("Panel width").expect("an edge to pull").rect.center();
    let usual = w.desk().side_width();
    w.at(edge);
    w.events(&[E::PointerDown]);
    w.at(edge + vec2(60., 0.));
    w.frames(3);
    assert!((w.desk().side_width() - (usual - 60.)).abs() < 1.5, "it follows the pointer: {}", w.desk().side_width());
    w.at(edge + vec2(300., 0.));
    w.frames(3);
    w.events(&[E::PointerUp]);
    w.wait().await;
    w.save("np-5-narrow");
    assert!(w.desk().side_width() > 250. && w.desk().side_width() < 254.);
    w.desk().v.pane = Pane::Queue;
    w.wait().await;
    w.save("np-6-narrow-queue");
    w.desk().v.pane = Pane::Connect;
    w.wait().await;
    w.save("np-7-narrow-devices");
    w.desk().v.pane = Pane::Details;
    w.wait().await;
    w.click("Close panel");
    w.frames(1);
    assert!(w.desk().v.pane == Pane::None && w.find(show).is_some(), "it is gone at once");
    // Without a song there is nothing to show.
    w.desk().extra.side_width = 0.;
    w.click("More controls");
    w.wait().await;
    assert!(w.find("Song details").is_none() && w.find("Devices").is_some());
    w.save("np-8-menu");
}
/// The page keeps its smallest width next to a wide library and the open panel.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_page_keeps_its_width_between_two_panels() {
    for width in [1140, 1200, 1340] {
        let mut w = Walk::playing((width, 844)).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
        w.desk().extra.library_width = 700.;
        w.desk().v.library_open = true;
        w.desk().v.pane = Pane::Details;
        w.wait().await;
        let library = w.desk().v.library_edge;
        let panel = w.node("Panel width").expect("the edge of the panel").rect;
        w.save(&format!("np-9-{width}-between"));
        assert!(!w.desk().v.rail && library.left() >= 279.);
        assert!((panel.left() - library.right() - shell::PAGE_MIN).abs() < 1.5, "{width}: {library:?} {panel:?}");
    }
}
/// The Spotify bar shows the tempo and key right after the song, and leaves no gap without one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn spotify_bar_tempo() {
    for (size, fits) in [(NORMAL, true), (SMALL, true), ((520, 480), false)] {
        let tag = format!("{}x{}", size.0, size.1);
        let mut w = Walk::playing(size).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
        w.wait().await;
        let song = w.desk().audio.now_playing.clone().expect("a song");
        let tempo = w.desk().tempo(&song.uri).cloned().expect("the bar asked for the tempo");
        let label = format!("{:.0} BPM, {} {}", tempo.bpm, tr("Key"), tempo.key);
        let screen = w.host.ctx.screen;
        let on_bar = |r: Rect| r.top() >= screen.bottom() - 81. && r.bottom() <= screen.bottom() + 1.;
        let node = |s: &str| w.host.ctx.access_nodes().iter().rev().find(|n| n.label == s && on_bar(n.rect)).map(|n| n.rect);
        let tempo_a = node(&label);
        if !fits {
            assert!(tempo_a.is_none(), "{tag}: no room for the tempo: {tempo_a:?}");
            assert!(node(&song.title).is_some(), "{tag}: the song is still there");
            w.save(&format!("sp-bar-{tag}-narrow"));
            continue;
        }
        let tempo_a = tempo_a.unwrap_or_else(|| panic!("{tag}: the bar shows {label:?}"));
        let title_a = node(&song.title).unwrap_or_else(|| panic!("{tag}: the song title"));
        let seek = node("Seek").unwrap_or_else(|| panic!("{tag}: the seek line"));
        assert!((tempo_a.left() - title_a.right() - 16.).abs() < 1., "{tag}: tempo follows the text: {title_a:?} {tempo_a:?}");
        assert!(on_bar(tempo_a), "{tag}: tempo lies in the bar: {tempo_a:?}");
        assert!(tempo_a.right() < seek.left(), "{tag}: the timeline stays clear: {tempo_a:?} {seek:?}");
        let heart = ["Add to Liked Songs", "Remove from Liked Songs"].into_iter().find_map(node);
        if size == NORMAL {
            let heart = heart.unwrap_or_else(|| panic!("{tag}: the like button fits after the tempo"));
            assert!((heart.left() - tempo_a.right() - 8.).abs() < 1., "{tag}: {heart:?} follows {tempo_a:?}");
        } else {
            assert!(heart.is_none(), "{tag}: the like button gives way in a small window");
        }
        w.save(&format!("sp-bar-{tag}"));
    }
    let mut w = Walk::playing(SMALL).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.wait().await;
    let song = w.desk().audio.now_playing.clone().expect("a song");
    let tempo = w.desk().tempo(&song.uri).cloned().expect("tempo");
    let label = format!("{:.0} BPM, {} {}", tempo.bpm, tr("Key"), tempo.key);
    play_sound(&mut w, "water").await;
    w.wait().await;
    let screen = w.host.ctx.screen;
    let in_bar = |n: &&Node| n.rect.top() >= screen.bottom() - 81. && n.rect.bottom() <= screen.bottom() + 1.;
    assert!(w.host.ctx.access_nodes().iter().all(|n| n.label != label || !in_bar(&n)), "a local file has no tempo");
    assert!(w.host.ctx.access_nodes().iter().any(|n| n.label == song.title && in_bar(&n)), "the local song is still on the bar");
    w.save("sp-bar-local");
}

#[test]
#[ignore = "needs a GPU"]
fn the_first_start_asks_for_a_version() {
    for (size, tag) in [(SMALL, "small"), (NORMAL, "normal")] {
        let mut host = Headless::new(size.0, size.1, 1.).expect("a GPU");
        host.ctx.theme.dark = true;
        host.ctx.set_accessibility(true);
        let mut app = Choice(None);
        host.settle(&mut app, 0.5);
        let image = image::RgbaImage::from_raw(size.0, size.1, host.pixels()).expect("a full frame");
        let out = PathBuf::from(std::env::var("LAB_OUT").unwrap_or("target/ui-lab/shots".into()));
        image.save(out.join(format!("sp-00-{tag}-choice.png"))).expect("a writable folder");
        let named = |role, start: &str| host.ctx.access_nodes().iter().find(|n| n.role == role && n.label.starts_with(start)).map(|n| n.rect);
        assert!(named(Role::Heading, "How should").is_some() && named(Role::Label, "You can switch").is_some());
        let (card, go) = (named(Role::RadioButton, "Spotify. ").expect("a card"), named(Role::Button, "Continue").expect("a button"));
        assert!([card, go].iter().all(|a| host.ctx.screen.contains(a.min) && host.ctx.screen.contains(a.max)), "{tag}: {card:?} {go:?}");
        for (a, then) in [(card, None), (go, Some(Skin::Spotify))] {
            for e in [E::PointerMoved(a.center()), E::PointerDown, E::PointerUp] {
                host.step(&mut app, 1. / 60., &[e]);
            }
            host.step(&mut app, 1. / 60., &[]);
            assert_eq!(app.0, then, "only the button goes on");
        }
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn search_answers_twice() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(list("m_rain")).await;
    w.desk().extra.local_recent = vec![recent_item_from_track(&fixture::all_tracks()[0])];
    w.click("Search");
    w.wait().await;
    assert!(w.desk().v.search_history_open);
    w.save("40-recent-searches");
    // Typing searches Spotify a moment later, and leaves the library as it is.
    let shelf = w.shelf();
    w.text("ve");
    w.frames(4);
    assert!(!w.desk().v.search_history_open, "a query replaces the recent searches");
    assert_eq!(w.uri(), "spotify:playlist:m_rain");
    w.text("ra");
    w.wait().await;
    assert_eq!(w.desk().route, Route::Search("vera".into()));
    assert_eq!(w.shelf(), shelf);
    w.save("41-typed");
    // What is opened from the library ends the search.
    let p = w.host.ctx.access_nodes().iter().find(|n| n.label == shelf[1] && n.rect.left() < 320.).expect("an entry of the library").rect.center();
    w.press(p);
    w.wait().await;
    assert!(w.desk().v.query.is_empty() && !matches!(w.desk().route, Route::Search(_)));
    w.go(Route::item("spotify:artist:vera")).await;
    // Ctrl+K keeps the page until something is typed, and Esc on the results returns to it.
    w.key(Key::Char('k'), true, false);
    w.wait().await;
    assert_eq!(w.uri(), "spotify:artist:vera");
    w.text("ода");
    w.wait().await;
    w.click("Tracks");
    w.wait().await;
    w.save("42-only-songs");
    assert!(w.find("Artists").is_some_and(|p| p.x > 320.), "found kinds stay in reach");
    w.click("All");
    w.key(Key::Char('k'), true, false);
    w.tap(Key::Escape);
    w.wait().await;
    assert_eq!(w.uri(), "spotify:artist:vera");
    // A pasted link opens at once.
    w.click("Search");
    w.text("https://open.spotify.com/album/oda?si=x");
    w.wait().await;
    assert_eq!(w.uri(), "spotify:album:oda");
    assert!(w.desk().v.query.is_empty() && !w.desk().v.searching);
    // The field is there in the smallest window too.
    let mut w = Walk::playing(SMALL).await;
    w.key(Key::Char('k'), true, false);
    w.text("ода");
    w.wait().await;
    assert_eq!(w.desk().route, Route::Search("ода".into()), "the field keeps the focus while results change");
    w.save("43-small-search");
    // Esc returns to the page, and then closes other things again.
    w.tap(Key::Escape);
    w.wait().await;
    assert!(!matches!(w.desk().route, Route::Search(_)) && !w.desk().v.searching);
    w.tap(Key::Char('q'));
    w.wait().await;
    w.tap(Key::Escape);
    assert!(w.desk().v.pane == Pane::None, "Esc closes the queue after a search");
    // The shortcut leaves the big player, which hides the field.
    w.go(Route::Search("vera".into())).await;
    w.desk().expand_player();
    w.wait().await;
    w.key(Key::Char('k'), true, false);
    w.wait().await;
    assert!(!w.desk().v.expanded && w.desk().v.searching);
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_keyboard_stays_in_an_open_menu() {
    let mut w = Walk::playing(SMALL).await;
    w.go(list("m_rain")).await;
    let from = w.node("Next").expect("a player").id;
    w.host.ctx.focus_with_keys(from);
    w.frames(1);
    // More artists than fit, all of one name.
    let mut song = fixture::all_tracks()[0].clone();
    let artist = |n: usize| ArtistRef { uri: format!("spotify:artist:{n}"), name: "Same Name".into(), ..Default::default() };
    song.artists = (0..30).map(artist).collect();
    song.artists.push(ArtistRef { uri: "spotify:artist:vera".into(), name: "Same Name".into(), ..Default::default() });
    w.app.0.popup(&mut w.host.ctx, menus::Menu::track(song.clone(), None));
    w.wait().await;
    let mut seen = HashSet::new();
    for _ in 0..40 {
        w.tap(Key::Tab);
        let name = w.on();
        assert!(!["", "Next", "Previous", "Search"].contains(&name.as_str()), "Tab left the menu for {name:?}");
        seen.insert(name);
    }
    assert!(seen.contains("Go to artist") && seen.contains("Sleep timer"), "{seen:?}");
    w.tap(Key::Escape);
    w.wait().await;
    assert!(w.desk().v.menu.is_none() && w.host.ctx.key_focus() == Some(from), "back to {:?}", w.on());

    w.app.0.popup(&mut w.host.ctx, menus::Menu::track(song, None));
    w.wait().await;
    // The pointer often lies on the menu. It has a say only when it moves.
    let resting = w.find("Play next").expect("a menu");
    w.at(resting);
    for _ in 0..40 {
        if w.on() != "Go to artist" {
            w.tap(Key::Down);
        }
    }
    w.tap(Key::Enter);
    w.wait().await;
    w.save("57-artists");
    for n in 0..31 {
        w.tap(Key::Down);
        w.frames(20);
        assert_eq!(w.on(), "Same Name", "line {n}");
        let id = w.host.ctx.key_focus();
        let line = w.host.ctx.access_nodes().iter().find(|n| Some(n.id) == id).unwrap().rect;
        assert!(line.top() > 0. && line.bottom() < w.size.1 as f32, "line {n} is at {line:?}");
    }
    w.save("57-last-artist");
    w.tap(Key::Enter);
    w.wait().await;
    assert_eq!(w.uri(), "spotify:artist:vera", "the line that was chosen, not the first of that name");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn recent_searches_without_a_mouse() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(list("m_rain")).await;
    let songs: Vec<_> = fixture::all_tracks()[..12].iter().map(recent_item_from_track).collect();
    w.desk().extra.local_recent = songs;
    w.key(Key::Char('k'), true, false);
    w.wait().await;
    assert!(w.desk().v.search_history_open);
    let names: Vec<String> = w.desk().history_items().iter().map(|i| i.title.clone()).collect();
    for name in &names {
        w.tap(Key::Down);
        w.frames(20);
        assert_eq!(&w.on(), name);
    }
    w.save("44-recent-with-keys");
    for _ in &names {
        w.tap(Key::Up);
        w.frames(20);
    }
    assert!(w.desk().v.search_history_open && w.desk().v.searching, "back in the field");
    // Tab goes the same way, and past the button that removes one.
    w.tap(Key::Tab);
    assert_eq!(w.on(), names[0]);
    w.tap(Key::Tab);
    assert_eq!(w.on(), "Remove from recent searches");
    w.tap(Key::Enter);
    w.wait().await;
    assert!(w.desk().v.search_history_open && w.desk().v.searching);
    assert!(!w.desk().history_items().iter().any(|i| i.title == names[0]));
    w.tap(Key::Down);
    w.tap(Key::Escape);
    w.wait().await;
    assert!(!w.desk().v.search_history_open);
    w.key(Key::Char('k'), true, false);
    w.wait().await;
    w.tap(Key::Down);
    w.tap(Key::Enter);
    w.wait().await;
    assert!(!w.desk().v.search_history_open && w.uri() != "spotify:playlist:m_rain", "Enter opens it: {}", w.uri());
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn pointer_and_menus() {
    let mut w = Walk::playing(NORMAL).await;
    w.at(vec2(500., 164.));
    w.wait().await;
    w.save("50-hover-entry");
    w.at(vec2(600., 340.));
    w.wait().await;
    w.save("51-hover-tile");
    w.go(list("m_rain")).await;
    w.at(vec2(600., 382.));
    w.wait().await;
    w.save("52-hover-row");
    // A row under the player does not react to a pointer that is over the player.
    let bar = w.desk().v.floating[0];
    w.at(vec2(bar.left() + 300., bar.top() + 6.));
    w.wait().await;
    w.save("53-pointer-over-player");
    // The menu closes on Esc and keeps the panel open behind it.
    w.desk().v.pane = Pane::Details;
    w.wait().await;
    w.click("More controls");
    w.wait().await;
    w.save("54-player-menu");
    w.tap(Key::Escape);
    w.wait().await;
    assert!(w.desk().v.pane == Pane::Details && w.find("Audio output").is_none());
    w.click("More controls");
    w.wait().await;
    w.click("Devices");
    w.wait().await;
    assert!(w.desk().v.pane == Pane::Connect);
    w.tap(Key::Escape);
    w.wait().await;
    assert!(w.desk().v.pane == Pane::None);
    // Three thousand rows.
    w.go(Route::item(BAD_HUGE)).await;
    w.at(vec2(800., 500.));
    w.events(&[E::Scroll(vec2(0., -90_000.))]);
    w.wait().await;
    w.save("55-three-thousand");
    // With a menu open, a press on the player reaches the player and not the row behind it.
    let bar = w.desk().v.floating[0];
    w.right_press(vec2(800., 300.));
    assert!(matches!(w.desk().v.menu, Some(menus::Menu::Song(..))));
    w.wait().await;
    w.right_press(vec2(bar.left() + 330., bar.center().y));
    w.wait().await;
    assert!(w.desk().v.menu.is_none(), "the menu of a hidden row opened");
    // A playlist in a folder has the menu it has in the column, not the short one of a card.
    w.go(Route::Library("spotify:user:mira:folder:trips".into())).await;
    let tile = w.host.ctx.access_nodes().iter().find(|n| n.rect.left() > 320. && n.rect.height() > 150.).expect("a playlist in the folder").rect.center();
    w.right_press(tile);
    assert!(matches!(w.desk().v.menu, Some(menus::Menu::Library(_))));
    // It grows from under the pointer, and flows back there without being in the way.
    for n in 0..4 {
        w.frames(3);
        w.save(&format!("58-folder-menu-{n}"));
    }
    w.wait().await;
    w.save("58-folder-menu");
    w.tap(Key::Escape);
    for n in 4..7 {
        w.frames(3);
        w.save(&format!("58-folder-menu-{n}"));
    }
    w.wait().await;
    assert!(w.desk().v.menu.is_none());
    // The three dots in a row and in the head of a page: the menu covers the button it came from.
    w.go(list("m_rain")).await;
    let dots: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.label == "More options" || n.label == "Song options").map(|n| n.rect).collect();
    let head = *dots.first().expect("three dots in the head");
    w.press(head.center());
    for n in 0..4 {
        w.frames(3);
        w.save(&format!("58-head-menu-{n}"));
    }
    w.wait().await;
    w.save("58-head-menu");
    assert_eq!(w.desk().v.menu_anchor, Some(head));
    // Its submenu comes out of the line, and a choice lets both flow back.
    w.tap(Key::Escape);
    w.wait().await;
    // The big player: a press on the cover plays or pauses, and the song has its menu there.
    w.click("Expand player");
    w.wait().await;
    let art = w.host.ctx.access_nodes().iter().filter(|n| n.label == "Play" || n.label == "Pause").max_by(|a, b| a.rect.height().total_cmp(&b.rect.height())).expect("the cover").rect.center();
    let playing = w.desk().audio.is_playing();
    w.press(art);
    w.wait().await;
    assert_ne!(w.desk().audio.is_playing(), playing);
    w.press(art);
    w.wait().await;
    w.right_press(art);
    w.wait().await;
    assert!(matches!(w.desk().v.menu, Some(menus::Menu::Song(..))));
    w.save("59-song-menu");
    w.tap(Key::Escape);
    w.wait().await;
    w.click("More controls");
    w.wait().await;
    w.click("Song options");
    w.wait().await;
    assert!(matches!(w.desk().v.menu, Some(menus::Menu::Song(..))), "the same menu without a mouse");
    w.tap(Key::Escape);
    w.wait().await;
    w.tap(Key::Escape);
    w.wait().await;
    w.go(Route::item(BAD_HUGE)).await;
    // The library folds to covers and back, and remembers it.
    w.click("Library width");
    w.wait().await;
    assert!(w.desk().extra.compact && w.desk().v.rail);
    w.save("56-rail");
    w.go(Route::library()).await;
    w.save("56-rail-library");
    w.click("Library width");
    w.wait().await;
    assert!(!w.desk().extra.compact && !w.desk().v.rail);
    // The DJ button is in the player, so its panel opens upwards and stays on screen.
    for i in 0..4 {
        let p = w.desk().dj.anchor.center();
        w.press(p);
        w.frames(3);
        assert_eq!(w.desk().dj.open, i % 2 == 0, "rapid DJ press {i}");
    }
    w.desk().open_dj();
    for n in 0..4 {
        w.frames(5);
        w.save(&format!("57-dj-opens-{n}"));
    }
    w.wait().await;
    let (b, bar) = (w.desk().dj.bounds, w.desk().v.floating[0]);
    assert!(b.top() >= 0. && b.bottom() <= bar.top() && b.left() >= 0. && b.right() <= 1340., "{b:?}");
    w.save("57-dj");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_library_resizes() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(list("m_rain")).await;
    let usual = w.desk().look.side;
    w.at(w.find("Library width").expect("an edge to drag"));
    w.wait().await;
    w.save("64-library-edge");
    assert!(w.host.ctx.cursor == rust_glass::context::Cursor::ResizeHorizontal);
    w.pull(140.).await;
    assert_eq!(w.desk().extra.library_width, usual + 140., "it follows the pointer");
    w.save("65-library-wider");
    w.pull(1200.).await;
    assert_eq!(w.page().width(), 420., "and leaves the page its share");
    w.pull(-1200.).await;
    assert!(w.desk().extra.compact && w.desk().v.rail, "far to the left it folds to covers");
    w.pull(60.).await;
    assert!(w.desk().extra.compact, "a nudge is not enough to open it");
    w.pull(160.).await;
    assert!(!w.desk().extra.compact && w.desk().extra.library_width == 280.);
    // Folded there is nothing but covers. A press on the edge opens it as wide as it was.
    w.desk().extra.library_width = 360.;
    w.wait().await;
    w.click("Library width");
    w.wait().await;
    assert!(w.desk().v.rail && ["Search in Library", "Playlists", "Podcasts"].iter().all(|n| w.find(n).is_none()));
    w.at(w.find("Library width").expect("an edge to press"));
    w.wait().await;
    w.save("66-library-folded");
    w.click("Library width");
    w.wait().await;
    assert!(!w.desk().v.rail && w.desk().extra.library_width == 360.);
    // The same without a mouse.
    w.desk().extra.library_width = 280.;
    w.wait().await;
    let edge = w.node("Library width").expect("an edge").id;
    w.host.ctx.set_focus(Some(edge));
    for (key, compact, width) in [(Key::Right, false, 300.), (Key::Left, false, 280.), (Key::Left, true, 280.), (Key::Right, false, 280.)] {
        w.tap(key);
        w.frames(2);
        assert_eq!((w.desk().extra.compact, w.desk().extra.library_width), (compact, width), "{key:?}");
    }
    // With a side panel the page still keeps its share.
    let mut w = Walk::playing((1100, 700)).await;
    w.desk().v.pane = Pane::Queue;
    w.desk().extra.library_width = 420.;
    w.wait().await;
    w.pull(200.).await;
    assert!(w.page().width() >= 420., "{:?}", w.page());
    w.save("66-library-and-queue");
    // A small window folds it by itself. It opens there too, but that is not what a wide one remembers.
    let mut w = Walk::playing(SMALL).await;
    w.desk().extra.library_width = 450.;
    assert!(w.desk().v.rail);
    w.click("Library width");
    w.wait().await;
    assert!(!w.desk().v.rail && w.find("Profile and settings").is_some() && w.page().width() >= 420.);
    assert_eq!(w.desk().extra.library_width, 450.);
    w.save("67-small-library");
    w.tap(Key::Char('q'));
    w.wait().await;
    assert!(w.desk().v.rail && w.find("Library width").is_none(), "the queue takes the room, so there is nothing to drag");
    w.tap(Key::Char('q'));
    w.wait().await;
    w.click("Library width");
    w.wait().await;
    assert!(w.desk().v.rail && !w.desk().extra.compact);
    // A tile that never has room for it keeps the way to Settings and back above the page.
    let mut w = Walk::playing((632, 900)).await;
    assert!(w.find("Library width").is_none());
    w.click("Profile and settings");
    w.wait().await;
    assert_eq!(w.desk().route, Route::Settings);
    w.save("67-narrow-tile");
    w.click("Back");
    w.wait().await;
    assert_eq!(w.desk().route, Route::home());
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_library_sorts_and_searches() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(list("m_rain")).await;
    let pins = ["Liked Songs", "Your Episodes", "Дорога домой"];
    let lower = |names: &[String]| names.iter().map(|n| n.to_lowercase()).collect::<Vec<_>>();
    let recent = w.shelf();
    assert_eq!(&recent[..5], [pins[0], pins[1], pins[2], "Long Way Down to Water", "Rain on the window"], "what plays comes first, then what played last");
    w.click("Sort and view");
    w.wait().await;
    w.save("68-library-menu");
    w.click("Alphabetical");
    w.wait().await;
    let names = w.shelf();
    assert_eq!(names[..3], pins, "pins stay on top");
    assert!(lower(&names[3..]).is_sorted(), "{names:?}");
    w.click("Creator");
    w.wait().await;
    assert_eq!(&w.shelf()[3..5], ["Kitchen radio", "Новый плейлист"], "your own come first");
    w.click("Recently added");
    w.wait().await;
    assert_ne!(w.shelf(), recent);
    // The menu stays open, so views can be compared.
    for (n, view) in ["Compact list", "Compact grid", "Default grid", "Default list"].into_iter().enumerate() {
        w.click(view);
        w.wait().await;
        assert_eq!(w.shelf()[..3], pins, "{view}");
        w.save(&format!("68-library-view-{n}"));
    }
    w.click("Recents");
    w.tap(Key::Escape);
    w.wait().await;
    assert!(w.find("Alphabetical").is_none() && w.shelf() == recent);
    // Covers alone are walked with four arrows, and wrap to more in a line when there is room.
    w.desk().extra.library_view = LibraryView::CompactGrid;
    w.desk().extra.library_width = 520.;
    w.wait().await;
    w.save("69-wide-compact-grid");
    let top = w.host.ctx.access_nodes().iter().find(|n| n.label == pins[1] && n.rect.left() < 320.).expect("the first cover").id;
    w.host.ctx.set_focus(Some(top));
    for (key, at) in [(Key::Right, 1), (Key::Down, 7), (Key::Left, 6), (Key::Up, 0)] {
        w.tap(key);
        w.frames(2);
        assert_eq!(w.desk().v.shelf_row, at, "{key:?}");
    }
    w.desk().extra.library_view = LibraryView::Grid;
    w.wait().await;
    w.save("69-wide-grid");
    // The search of the library leaves the page alone, and stays while its matches are opened.
    w.desk().extra.library_view = LibraryView::List;
    w.desk().extra.library_width = 0.;
    w.wait().await;
    w.click("Search in Library");
    w.wait().await;
    w.text("vera");
    w.wait().await;
    assert_eq!(w.uri(), "spotify:playlist:m_rain", "it does not search Spotify");
    assert_eq!(w.shelf(), ["Liked Songs", "Long Way Down to Water", "Vera Lund"], "names and creators match");
    w.save("69-library-search");
    let p = w.host.ctx.access_nodes().iter().find(|n| n.label == "Vera Lund" && n.rect.right() < 320.).expect("a match").rect.center();
    w.press(p);
    w.wait().await;
    assert_eq!((w.uri().as_str(), w.shelf().len()), ("spotify:artist:vera", 3));
    // Folded there is no field, so nothing may stay filtered by it.
    w.click("Library width");
    w.wait().await;
    assert!(w.desk().found(false).is_some_and(|f| f.len() > 10));
    w.click("Library width");
    w.wait().await;
    // Closed and opened again it starts empty.
    w.click("Cancel search");
    w.wait().await;
    w.click("Search in Library");
    w.wait().await;
    // Playing an entry moves it to the front of Recents.
    w.tap(Key::Escape);
    w.wait().await;
    assert!(!w.desk().v.library_search && w.shelf() == recent, "Esc shows everything again");
    w.play("mikro", 0, 1_000, false).await;
    assert_eq!(w.shelf()[3], "Études for Small Rooms");
    // Spotify learns that later, so a load in between must not undo it. A like brings one, for example.
    w.desk().reload(Route::library());
    w.wait().await;
    assert_eq!(w.shelf()[3], "Études for Small Rooms");
    // On its page nothing moves away from under the pointer. The next visit has it in front.
    let tiles = |w: &Walk| {
        let mut at: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.rect.left() > 330. && n.rect.height() > 150.).map(|n| (n.rect.top() as i32, n.rect.left() as i32, n.label.clone())).collect();
        at.sort();
        at.into_iter().map(|n| n.2).collect::<Vec<_>>()
    };
    w.go(Route::library()).await;
    let before = tiles(&w);
    assert_eq!(before[3], "Études for Small Rooms");
    w.save("69-library-page");
    w.play("water", 0, 1_000, false).await;
    assert_eq!((w.shelf()[3].as_str(), tiles(&w)), ("Long Way Down to Water", before), "the column moves, the page does not");
    w.go(list("m_rain")).await;
    w.go(Route::library()).await;
    assert_eq!(tiles(&w)[3], "Long Way Down to Water");
    // What was just saved is the latest of all, before Spotify has answered.
    let new = LibraryItem { uri: "spotify:album:lime".into(), name: "LOOP 04".into(), kind: LibraryKind::Album, ..Default::default() };
    w.app.0.change(&mut w.host.ctx, crate::changes::Change::Save(new, true));
    w.events(&[]);
    assert_eq!(w.shelf()[3], "LOOP 04");
    w.wait().await;
    // Lists in folders are found, and only once.
    w.click("Search in Library");
    w.text("rain");
    w.wait().await;
    assert_eq!(w.shelf().iter().filter(|n| *n == "Rain on the window").count(), 1);
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn zoom_by_keys() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(list("m_rain")).await;
    for (key, scale) in [('+', 1.1), ('=', 1.2), ('+', 1.3), ('+', 1.3)] {
        w.key(Key::Char(key), true, key == '+');
        w.frames(2);
        assert_eq!(w.host.ctx.pixels_per_point, scale);
    }
    w.wait().await;
    w.save("76-zoom-in");
    // It works while something is typed, and types nothing.
    w.key(Key::Char('0'), true, false);
    w.wait().await;
    assert_eq!(w.host.ctx.pixels_per_point, 1.);
    w.click("Search");
    for _ in 0..4 {
        w.key(Key::Char('-'), true, false);
    }
    w.frames(2);
    assert_eq!((w.host.ctx.pixels_per_point, w.desk().v.query.as_str()), (0.7, ""), "and stops at the smallest size");
    w.tap(Key::Escape);
    w.wait().await;
    w.save("77-zoom-out");
    // What an older version saved is as small as it gets, and one press leads away from it.
    w.desk().extra.zoom = -5;
    w.frames(2);
    assert_eq!(w.host.ctx.pixels_per_point, 0.7);
    w.key(Key::Char('+'), true, true);
    w.frames(2);
    assert_eq!(w.host.ctx.pixels_per_point, 0.8);
    // Another step would leave less than the smallest window.
    let mut w = Walk::playing((900, 640)).await;
    for scale in [1.1, 1.1] {
        w.key(Key::Char('+'), true, true);
        w.frames(2);
        assert_eq!(w.host.ctx.pixels_per_point, scale);
    }
    assert!(w.host.ctx.screen.width() >= MIN_SIZE.0 && w.host.ctx.screen.height() >= MIN_SIZE.1);
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn keyboard_alone() {
    let mut w = Walk::playing(NORMAL).await;
    // Past the buttons and the kinds to the list, which is one stop.
    let names: HashSet<String> = w.desk().library().iter().map(|i| i.name.clone()).collect();
    let mut stops = 0;
    while !names.contains(&w.on()) {
        w.tap(Key::Tab);
        w.frames(1);
        stops += 1;
        assert!(stops < 40, "Tab never gets to the list");
    }
    for _ in 0..16 {
        w.tap(Key::Down);
        w.frames(2);
    }
    w.wait().await;
    w.save("60-list-by-key");
    w.tap(Key::Enter);
    w.wait().await;
    assert!(w.uri().starts_with("spotify:"), "Enter opens the entry");
    for _ in 0..6 {
        w.tap(Key::Tab);
    }
    w.wait().await;
    w.save("61-tab-in-page");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_in_the_history_pauses() {
    let mut w = Walk::new(NORMAL).await;
    w.play("water", 1, 74_000, false).await;
    w.go(Route::Recents(0)).await;
    w.save("62-recents-playing");
    // The song is there three times. The pointer wakes only the one below it.
    let song = |w: &Walk, n: usize| w.host.ctx.access_nodes().iter().filter(|n| n.label == "Long Way Down to Water" && n.rect.left() > 320. && n.rect.height() > 50.).nth(n).expect("the song and its album").rect;
    let last = song(&w, 0);
    w.at(vec2(last.right() - 28., last.center().y));
    w.wait().await;
    w.save("63-recents-hover");
    let list = w.desk().audio.context_uri.clone();
    w.press(vec2(last.right() - 28., last.center().y));
    w.wait().await;
    let audio = w.desk().audio.clone();
    assert!(audio.paused && audio.context_uri == list, "the button says Pause");
    w.press(vec2(last.right() - 28., last.center().y));
    w.wait().await;
    assert!(w.desk().audio.is_playing() && w.desk().audio.context_uri == list && w.desk().audio.position_ms > 70_000);
}
/// Fast and out-of-order input. Nothing here waits for motion or loading to finish.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn impatient() {
    let mut w = Walk::new(NORMAL).await;
    w.play("water", 0, 1_000, false).await;
    for n in 0..6 {
        w.click("Next");
        if n == 3 {
            w.frames(5);
            w.save("70-cover-turns");
        }
    }
    w.wait().await;
    assert_eq!(w.desk().audio.now_playing.as_ref().map(|t| t.uri.as_str()), Some("spotify:track:water6"), "six presses, six songs");
    // Panels, faster than they open.
    for key in ['q', 'l', 'q', 'q', 'l', 'l', 'q'] {
        w.tap(Key::Char(key));
    }
    assert!(w.desk().v.pane == Pane::Queue, "the last key wins");
    w.wait().await;
    w.tap(Key::Escape);
    assert!(w.desk().v.pane == Pane::None);
    // Pages, before the previous one has loaded.
    for r in ["spotify:album:oda", "spotify:artist:teo", "spotify:playlist:m_gym"] {
        w.desk().go(Route::item(r));
        w.frames(1);
    }
    w.desk().history_back();
    w.frames(1);
    w.desk().history_back();
    w.desk().history_forward();
    w.wait().await;
    assert_eq!(w.uri(), "spotify:artist:teo");
    // The cover flies from the card to the head, there and back, also when interrupted.
    w.go(Route::home()).await;
    w.click("Daily Mix 3");
    w.frames(6);
    w.save("71-cover-flies");
    w.desk().history_back();
    w.frames(4);
    w.save("72-cover-returns");
    w.desk().history_forward();
    w.wait().await;
    w.save("73-cover-landed");
    assert!(w.desk().v.cover_morph.is_none(), "the flight ends");
    // An artist is square in the top grid and a circle on the page.
    w.go(Route::home()).await;
    let tile = w.host.ctx.access_nodes().iter().find(|n| n.label == "Juno Vale" && n.rect.left() > 320.).expect("an artist in the grid").rect.center();
    w.press(tile);
    w.frames(5);
    w.save("75-artist-flies");
    w.wait().await;
    // A query typed letter by letter, replaced and submitted before any answer.
    w.key(Key::Char('k'), true, false);
    for s in ["н", "о", "ч", "ь"] {
        w.text(s);
    }
    w.key(Key::Char('a'), true, false);
    w.text("glass");
    w.tap(Key::Enter);
    assert_eq!(w.desk().route, Route::Search("glass".into()), "at once, not after the pause in typing");
    w.wait().await;
    assert_eq!(w.desk().route, Route::Search("glass".into()));
    // The big player in and out.
    for _ in 0..3 {
        w.tap(Key::F(11));
        w.frames(4);
    }
    for _ in 0..3 {
        w.tap(Key::Escape);
    }
    w.wait().await;
    assert!(!w.desk().v.expanded);
    w.save("74-after-all");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn tuner_changes_the_layout_while_it_runs() {
    let mut w = Walk::playing(NORMAL).await;
    assert!(w.find("Glass blur").is_none(), "closed until asked for");
    w.key(Key::Char('t'), true, true);
    w.wait().await;
    w.save("80-tuner");
    let row = w.find("Row height").expect("a named slider");
    w.at(row);
    w.events(&[E::PointerDown]);
    w.at(row + vec2(60., 0.));
    w.events(&[E::PointerUp]);
    w.wait().await;
    assert!(w.desk().look.row > Look::default().row);
    w.click("Reset");
    w.frames(2);
    assert_eq!(w.desk().look, Look::default());
    // The far ends of the sliders still give a usable window.
    w.key(Key::Char('t'), true, true);
    w.desk().look = Look { side: 240., gap: 28., row: 64., card: 260., radius: 40., ..Default::default() };
    w.go(list("m_rain")).await;
    w.save("81-loose");
    w.desk().look = Look { side: 420., gap: 4., row: 38., card: 120., radius: 8., ..Default::default() };
    w.go(Route::home()).await;
    w.save("82-tight");
}
/// The profile header darkens from the first scroll and shows no gaps around the sticky bar.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn profile_looks_the_same_at_every_size() {
    for size in [(1800, 1000), NORMAL, (1100, 800), (900, 760)] {
        let mut w = Walk::playing(size).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
        w.go(Route::User("spotify:user:loop".into())).await;
        let tag = format!("profile-{}", size.0);
        w.save(&tag);
        // The colored part ends below the picture and above the buttons.
        let (_, art) = w.desk().v.hero_current.clone().expect("a picture");
        let button = w.node("Follow").expect("a button to follow").rect;
        assert!(button.top() > art.bottom() + 22., "{size:?}: {art:?} {button:?}");
        assert_eq!(art.left(), button.left(), "{size:?}");
        w.at(button.center());
        w.frames(30);
        w.save(&format!("{tag}-hover"));
        w.press(button.center());
        w.frames(4);
        w.save(&format!("{tag}-press"));
        w.wait().await;
        // Longer words, and a profile that is followed.
        i18n::set(i18n::Language::Russian);
        let route = w.desk().route.clone();
        let Some(Page::User(mut p)) = w.desk().pages.get(&route).map(|p| (**p).clone()) else { panic!("no profile") };
        p.is_following = true;
        p.following = 1;
        w.desk().pages.insert(route, Arc::new(Page::User(p)));
        w.wait().await;
        w.save(&format!("{tag}-followed"));
        assert!(w.find("Уже подписаны").is_some());
        i18n::set(i18n::Language::English);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn spotify_library_header() {
    let mut w = Walk::playing(NORMAL).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.desk().extra.library_width = 360.;
    w.at(vec2(900., 500.));
    w.wait().await;
    w.save("lib-0-rest");
    let title = w.find("Collapse Your Library").expect("the name of the library");
    w.at(title + vec2(0., 300.));
    for n in 1..=4 {
        w.frames(5);
        w.save(&format!("lib-1-near-{n}"));
    }
    w.at(title);
    w.frames(40);
    w.save("lib-2-fold-hover");
    w.click("Create");
    w.frames(40);
    w.save("lib-3-create");
    w.tap(Key::Escape);
    w.wait().await;
    w.click("Sort and view");
    w.wait().await;
    w.save("lib-4-sort");
    w.tap(Key::Escape);
    w.wait().await;
    w.click("Expand Your Library");
    w.wait().await;
    assert_eq!(w.desk().route, Route::library());
    w.save("lib-5-whole");
    w.click("Collapse Your Library");
    w.wait().await;
    assert!(w.desk().v.rail);
    w.at(vec2(900., 500.));
    w.frames(40);
    w.save("lib-6-rail");
    let open = w.find("Open library").expect("the way back");
    w.at(open);
    w.frames(40);
    w.save("lib-7-rail-hover");
    w.press(open);
    w.wait().await;
    assert!(!w.desk().v.rail);
    i18n::set(i18n::Language::Russian);
    w.at(title);
    w.wait().await;
    w.save("lib-8-russian");
    w.desk().extra.library_width = 320.;
    w.wait().await;
    w.save("lib-8-russian-320");
    i18n::set(i18n::Language::English);
    // In the narrowest column the words give way to the icons.
    w.desk().extra.library_width = 280.;
    w.at(title);
    w.wait().await;
    w.save("lib-8-narrow");
    assert!(w.find("Create playlist or folder").is_some() || w.find("Create").is_some());
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn profile_header_covers_the_page() {
    let mut w = Walk::playing(NORMAL).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.go(Route::User("spotify:user:mira".into())).await;
    w.save("prof-0-top");
    w.at(vec2(900., 500.));
    for (n, y) in [18., 32., 31., 30., 30.].into_iter().enumerate() {
        w.events(&[E::Scroll(vec2(0., -y))]);
        w.wait().await;
        w.save(&format!("prof-{}-scroll", n + 1));
    }
    assert!(w.desk().v.page_scroll > 100., "scrolled: {}", w.desk().v.page_scroll);
}
/// Two lines timed to overlap are drawn and animated together as two voices.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn two_voices_are_sung_together() {
    let mut w = Walk::playing(NORMAL).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    let uri = w.desk().audio.now_playing.as_ref().unwrap().uri.clone();
    let line = |start_ms: u64, end_ms: u64, words: &str| lyrics::LyricLine {
        start_ms,
        end_ms: Some(end_ms),
        words: words.into(),
        ..Default::default()
    };
    let page = lyrics::Lyrics {
        sync_type: "LINE_SYNCED".into(),
        lines: vec![
            line(6_000, 10_000, "I will follow the river"),
            line(7_500, 11_500, "Follow the river home"),
            line(12_000, 15_000, "And the lights are calling"),
        ],
        provider_display_name: Some("Fourify fixtures".into()),
        ..Default::default()
    };
    w.desk().pages.insert(Route::Lyrics(uri.clone()), Arc::new(Page::Lyrics(page)));
    w.desk().extra.lyric_mode = LyricMode::Fill;
    w.desk().v.pane = Pane::Lyrics;
    for (n, ms) in [6_500, 8_000, 9_500, 11_000, 12_500].into_iter().enumerate() {
        w.desk().player.seek_ms(ms);
        w.wait().await;
        w.save(&format!("duet-{n}-{ms}"));
    }
}
/// What people see on Full HD, QHD and 4K without scaling, in a full screen window.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn every_monitor() {
    for (size, tag) in [((1920, 1080), "full-hd"), ((2560, 1440), "qhd"), ((3840, 2160), "4k")] {
        let mut w = Walk::scaled(size, USUAL * display_scale(size.1 as f32)).await;
        w.play("water", 1, 74_000, true).await;
        w.go(Route::home()).await;
        w.save(&format!("78-{tag}-home"));
        w.go(list("m_road")).await;
        w.save(&format!("78-{tag}-playlist"));
    }
}
/// Plays noise and a few tones under the cover of an album: the songs of the fixture are silent,
/// and nothing but sound moves the bars.
async fn play_sound(w: &mut Walk, album: &str) {
    let uri = "spotify:local:sound";
    let path = local_files::registry_path().with_file_name("sound.wav");
    let (rate, len) = (44_100u32, 44_100 * 300u32);
    let mut wav = Vec::with_capacity(len as usize * 2 + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend((len * 2 + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend((len * 2).to_le_bytes());
    let (mut seed, mut low) = (1u32, 0f32);
    for n in 0..len {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = seed as f32 / u32::MAX as f32 - 0.5;
        low = low * 0.985 + noise * 0.05;
        let t = n as f64 / rate as f64;
        let tones: f64 = [(55., 0.2), (110., 0.12), (330., 0.05), (880., 0.03), (2_640., 0.012)].map(|(hz, k)| k * (t * hz * std::f64::consts::TAU).sin()).iter().sum();
        wav.extend((((low + noise * 0.03 + tones as f32) * 24_000.) as i16).to_le_bytes());
    }
    std::fs::write(&path, wav).expect("a profile to write to");
    let r = Route::item(&format!("spotify:album:{album}"));
    w.desk().ensure(&r);
    w.wait().await;
    let page = w.desk().pages[&r].clone();
    let mut track = page.playback().expect("a playable page").2[1].clone();
    (track.uri, track.duration_ms) = (uri.into(), len as u64 * 1000 / rate as u64);
    let file = local_files::LocalFile { uri: uri.into(), path, title: track.title.clone(), artist: String::new(), album: String::new(), duration_ms: track.duration_ms, playable: true, disk: None };
    local_files::save_registry(&[file]).expect("a profile to write to");
    w.desk().start("Sound", uri, &[track], 0);
    w.wait().await;
    assert!(w.desk().audio.is_playing(), "{:?}", w.desk().audio.error);
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn player_bar_columns() {
    struct Bar(Desk, ImageId, f32);
    impl App for Bar {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.1, 0x8056fa);
            let small = self.2 < playback::SMALL_BAR;
            let a = rect(8., 8., self.2, if small { 104. } else { 84. });
            Panel::new("bar", a).padding(0.).show(ctx, |ui| self.0.player_bar(ui, a, small));
        }
    }
    let Walk { mut host, app: Demo(desk, glow, _), out, .. } = Walk::new((1060, 540)).await;
    let mut bar = Bar(desk, glow, 0.);
    for (case, title, second) in [
        ("artists", "8 миля", "VILLIAN"),
        ("long", "8 миля — a very long title with a featured artist and a remix", "The very long second artist name"),
    ] {
        Arc::make_mut(&mut bar.0.audio).now_playing = Some(Track {
            uri: "spotify:track:fixture".into(), title: title.into(), explicit: true,
            artist_names: "E madk1d".into(),
            artists: ["E madk1d", second].into_iter().map(|name| ArtistRef {
                name: name.into(), uri: format!("spotify:artist:{name}"),
            }).collect(),
            ..Default::default()
        });
        for width in [340, 400, 639, 640, 736, 859, 860, 1040] {
            bar.2 = width as f32;
            host.step(&mut bar, 0.05, &[]);
            let find = |s: &str| host.ctx.access_nodes().iter().find(|n| n.label == s).map(|n| n.rect);
            let heart = find("Add to Liked Songs");
            if width == 340 {
                assert!(heart.is_none());
                continue;
            }
            let heart = heart.expect("heart");
            assert!(heart.right() < find(if width < 640 { "Previous" } else { "Shuffle" }).unwrap().left());
            for label in [title, "E madk1d", second] {
                if let Some(column) = find(label) {
                    assert!(column.right() + 7. <= heart.left(), "{width}: {label}");
                }
            }
            if width == 1040 && case == "artists" {
                assert!((heart.left() - find(second).unwrap().right() - 8.).abs() < 1.);
            }
            let image = image::RgbaImage::from_raw(1060, 540, host.pixels()).unwrap();
            image::imageops::crop_imm(&image, 0, 0, width + 16, 120).to_image()
                .save(out.join(format!("bar-{case}-{width}.png"))).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn equalizer() {
    let band = |w: &Walk, hz: u32| w.node(&format!("{hz} Hz equalizer")).expect("a band").rect;
    let mut w = Walk::new(NORMAL).await;
    play_sound(&mut w, "water").await;
    w.go(Route::Settings).await;
    w.scroll_to("Equalizer", 110.).await;
    let rest = vec2(330., 40.);
    w.at(rest);
    w.wait().await;
    w.save("90-equalizer-off");
    assert!(w.desk().v.eq.levels.iter().any(|v| *v > 0.3), "the bars move at volume 0");
    w.click("Equalizer");
    w.click("Flat");
    w.wait().await;
    w.click("Bass Booster");
    w.at(rest);
    w.wait().await;
    assert!(w.desk().extra.eq_enabled && w.desk().extra.eq_gains[0] > 0.);
    w.save("91-equalizer-basic");
    // One band by hand: drag, arrows, double click, undo.
    let a = band(&w, 1000);
    w.at(a.center());
    w.wait().await;
    w.save("92-equalizer-hover");
    w.events(&[E::PointerDown]);
    w.at(vec2(a.center().x, a.top() + 30.));
    w.wait().await;
    w.save("93-equalizer-drag");
    w.events(&[E::PointerUp]);
    let gain = w.desk().extra.eq_gains[3];
    assert!(gain > 3., "{gain}");
    // Taken by its point, off its middle, a band stays where it is until the hand moves.
    let mid = a.center().y;
    let at = vec2(a.center().x + 5., mid - gain * (a.height() - 24. - 12.) * 0.5 / 6. + 7.);
    w.at(at);
    w.events(&[E::PointerDown]);
    w.frames(3);
    assert_eq!(w.desk().extra.eq_gains[3], gain);
    w.at(at + vec2(0., 12.));
    w.events(&[E::PointerUp]);
    w.frames(3);
    let moved = w.desk().extra.eq_gains[3];
    assert!((gain - moved - 1.).abs() < 0.25, "12 points are about one decibel: {gain} {moved}");
    w.wait().await;
    let gain = moved;
    let id = w.node("1000 Hz equalizer").expect("a band").id;
    w.host.ctx.set_focus(Some(id));
    w.tap(Key::Down);
    assert!((w.desk().extra.eq_gains[3] - gain).abs() <= 0.51 && w.desk().extra.eq_gains[3] < gain);
    w.wait().await;
    w.press(a.center() + vec2(0., 30.));
    w.press(a.center() + vec2(0., 30.));
    w.frames(2);
    assert_eq!(w.desk().extra.eq_gains[3], 0., "a double click resets");
    w.click("Undo");
    w.frames(2);
    assert_ne!(w.desk().extra.eq_gains[3], 0.);
    // Pro, with the preamp by hand and a name.
    w.click("Pro");
    w.wait().await;
    for (hz, dy) in [(30, -50.), (95, 24.), (250, -14.), (630, 40.), (4800, -36.), (8000, 60.)] {
        let p = band(&w, hz).center() + vec2(0., dy);
        w.press(p);
        w.frames(2);
    }
    w.click("Auto preamp");
    w.at(rest);
    w.wait().await;
    w.save("94-equalizer-pro");
    w.click("Equalizer");
    w.wait().await;
    w.save("94-equalizer-pro-off");
    w.click("Equalizer");
    w.click("Save as preset");
    w.wait().await;
    w.click("Preset name");
    w.text("Kitchen");
    w.wait().await;
    w.save("95-equalizer-naming");
    w.tap(Key::Enter);
    w.wait().await;
    assert_eq!(w.desk().extra.eq_name.as_deref(), Some("Kitchen"));
    // The response, by pointer and by key.
    w.click("Response");
    w.wait().await;
    let line = w.node("Frequency response").expect("the response").clone();
    w.at(line.rect.center() + vec2(-40., 0.));
    w.wait().await;
    w.save("96-equalizer-response");
    w.click("Equalizer");
    w.wait().await;
    w.save("96-equalizer-response-off");
    w.click("Equalizer");
    w.at(rest);
    w.click("Edit bands");
    w.frames(2);
    w.click("Response");
    w.frames(2);
    w.tap(Key::Tab);
    let mut presses = 0;
    while !w.host.ctx.shows_focus(line.id) {
        w.tap(Key::Tab);
        w.frames(1);
        presses += 1;
        assert!(presses < 80, "Tab never gets to the response");
    }
    w.wait().await;
    let before = w.node("Frequency response").and_then(|n| n.value.clone());
    w.tap(Key::Left);
    w.frames(2);
    assert_ne!(w.node("Frequency response").and_then(|n| n.value.clone()), before);
    w.save("97-equalizer-response-by-key");
    // Paused, the bars rest.
    w.click("Edit bands");
    w.desk().player.send(PlayerCommand::SetPaused(true));
    w.at(rest);
    w.wait().await;
    w.save("98-equalizer-paused");
    // The hardest backdrop there is.
    play_sound(&mut w, "harbor").await;
    w.save("99-equalizer-light-cover");
}
/// The smallest window, and the narrowest card with everything it can hold.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn equalizer_in_small_windows() {
    let mut w = Walk::new(SMALL).await;
    play_sound(&mut w, "harbor").await;
    let extra = &mut w.desk().extra;
    (extra.eq_enabled, extra.eq_preamp, extra.eq_gains) = (true, Some(-3.5), [4.5, -2.5, 0., 1.5, -6., 6.]);
    (extra.eq_preset, extra.eq_effect) = (EQ_CUSTOM, 2);
    w.go(Route::Settings).await;
    w.scroll_to("Equalizer", 60.).await;
    w.save("9a-equalizer-small");
    for (width, tag) in [(856, "narrow"), (760, "narrowest")] {
        let mut w = Walk::new((width, 900)).await;
        play_sound(&mut w, "harbor").await;
        let extra = &mut w.desk().extra;
        (extra.eq_enabled, extra.eq_pro, extra.eq_preamp, extra.eq_gains) = (true, true, Some(-3.5), [4.5, -2.5, 0., 1.5, -5.5, 6.]);
        (extra.eq_detail, extra.eq_preset, extra.eq_effect) = ([-1.5, 3.5, -4.5, 2.5, -3.5, 5.5], EQ_CUSTOM, 2);
        w.desk().v.pane = Pane::Queue;
        w.go(Route::Settings).await;
        w.scroll_to("Equalizer", 60.).await;
        w.click("Save as preset");
        w.frames(2);
        w.click("Preset name");
        w.text("A name of 24 letters, ok");
        w.tap(Key::Enter);
        w.wait().await;
        w.save(&format!("9b-equalizer-{tag}"));
        w.click("Response");
        w.at(vec2(300., 300.));
        w.wait().await;
        w.save(&format!("9c-equalizer-{tag}-response"));
        w.click("Edit bands");
        // Another device plays: there are no samples to show, so there is a way to get them.
        w.desk().player.send(PlayerCommand::SetPaused(true));
        w.wait().await;
        let device = crate::connect::DeviceView { id: "tv".into(), name: "Living room".into(), is_active: true, ..Default::default() };
        let cluster = crate::connect::ClusterView { active_device_id: "tv".into(), devices: vec![device], ..Default::default() };
        w.desk().v.connect = crate::connect::ConnectState { enabled: true, connected: true, cluster: Some(cluster), ..Default::default() };
        w.wait().await;
        w.save(&format!("9d-equalizer-{tag}-remote"));
        w.click("Play on Fourify to see the spectrum");
        assert!(w.desk().v.pane == Pane::Connect);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn zoom_in_settings() {
    let scale = |w: &Walk| w.host.ctx.pixels_per_point;
    let mut w = Walk::playing(NORMAL).await;
    w.go(Route::Settings).await;
    w.scroll_to("100%", 420.).await;
    for (label, expected) in [("120%", 1.2), ("70%", 0.7), ("Spacious zoom", 1.3), ("Dense zoom", 0.7), ("Default zoom", 1.), ("90%", 0.9)] {
        w.scroll_to("100%", 300.).await;
        w.click(label);
        w.wait().await;
        assert_eq!(scale(&w), expected, "{label}");
    }
    w.click("Reset zoom level");
    w.wait().await;
    assert_eq!((scale(&w), w.desk().extra.zoom), (1., 0));
    // One Tab stop, and the arrows move on from there. The focus follows the choice.
    let stop = |w: &Walk, label: &str| w.host.ctx.access_nodes().iter().find(|n| n.label == label).expect("a stop").id;
    let id = stop(&w, "100%");
    w.host.ctx.set_focus(Some(id));
    for (key, expected) in [(Key::Right, 1.1), (Key::Right, 1.2), (Key::Left, 1.1), (Key::Left, 1.), (Key::Left, 0.9)] {
        w.tap(key);
        w.frames(3);
        assert_eq!(scale(&w), expected, "{key:?}");
    }
    w.tap(Key::Tab);
    w.key(Key::Tab, false, true);
    w.wait().await;
    let id = stop(&w, "90%");
    assert!(w.host.ctx.shows_focus(id), "Tab returns to the chosen stop");
    w.save("78-zoom-focus");
    // A step the window has no room for changes nothing and says why.
    let mut w = Walk::playing(SMALL).await;
    w.go(Route::Settings).await;
    w.scroll_to("100%", 300.).await;
    w.click("130%");
    w.frames(20);
    assert_eq!((scale(&w), w.desk().extra.zoom), (1., 0));
    w.save("79-zoom-no-room");
    // The same when the window became too small after the choice.
    let mut w = Walk::playing(SMALL).await;
    w.app.2 = 1.;
    w.desk().extra.zoom = 3;
    w.go(Route::Settings).await;
    w.scroll_to("100%", 300.).await;
    w.click("120%");
    w.frames(20);
    assert_eq!((scale(&w), w.desk().extra.zoom), (1., 2));
    w.save("79-zoom-shrunk-window");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn settings_at_every_size() {
    const CLOSE: &str = "Close button should minimize the Fourify window";
    for (size, tag) in [(SMALL, "small"), (NORMAL, "normal"), (WIDE, "wide"), ((2560, 1400), "huge")] {
        let mut w = Walk::playing(size).await;
        w.go(Route::Settings).await;
        w.save(&format!("90-{tag}-settings"));
        for (pane, zoom, also) in [(Pane::None, 0, ""), (Pane::Queue, 0, "-queue"), (Pane::None, 3, "-130")] {
            // The smallest window has no room to zoom in.
            if size == SMALL && zoom > 0 {
                continue;
            }
            w.desk().v.pane = pane;
            w.desk().extra.zoom = zoom;
            w.wait().await;
            w.scroll_to("100%", 260.).await;
            let (a, page) = (w.node("100%").expect("the usual size").rect, w.page());
            assert!((a.center().x - page.center().x).abs() <= 1., "{tag}{also}: the settings are not in the middle of the page");
            assert!(a.width() >= 30. && a.height() >= 30.);
            let first = w.node("Dense zoom").expect("a picture").rect;
            assert!(first.left() >= page.left(), "{tag}{also}: the pictures leave the page");
            w.save(&format!("91-{tag}{also}-zoom"));
            w.scroll_to(CLOSE, 200.).await;
            w.save(&format!("92-{tag}{also}-window"));
        }
    }
    let mut w = Walk::playing(NORMAL).await;
    w.go(Route::Settings).await;
    w.scroll_to(CLOSE, 300.).await;
    let before = w.desk().extra.close_behavior;
    w.click(CLOSE);
    w.wait().await;
    assert_ne!(w.desk().extra.close_behavior, before);
    w.save("93-window-switched");
    w.scroll_to("Check for updates", 500.).await;
    w.save("94-shortcuts");
}
/// Never applies what it enters: that would write to the profile.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn proxy_in_settings() {
    const APPLY: &str = "Apply and reconnect";
    for (size, tag) in [(SMALL, "small"), (NORMAL, "normal")] {
        let mut w = Walk::playing(size).await;
        w.go(Route::Settings).await;
        w.scroll_to("Auto", 160.).await;
        w.save(&format!("97-{tag}-proxy-auto"));
        w.click("Auto");
        w.wait().await;
        w.save(&format!("97-{tag}-proxy-types"));
        w.click("SOCKS5");
        w.wait().await;
        w.save(&format!("97-{tag}-proxy-empty"));
        assert!(w.find(APPLY).is_none(), "there is no address yet");
        let volume = w.desk().audio.volume;
        w.click("Host");
        w.tap(Key::Char('m'));
        w.text("m.example.com");
        w.wait().await;
        assert_eq!(w.desk().audio.volume, volume, "M is a letter here");
        for (label, text) in [("Port", "1080"), ("Username", "listener"), ("Password", "secret")] {
            w.click(label);
            w.text(text);
            w.wait().await;
        }
        assert_eq!(w.node("Host").and_then(|n| n.value.clone()).as_deref(), Some("m.example.com"));
        assert!(w.find(APPLY).is_some());
        w.save(&format!("97-{tag}-proxy-filled"));
        // SOCKS4 has no login. What was typed there comes back with SOCKS5.
        w.click("SOCKS5");
        w.wait().await;
        w.click("SOCKS4");
        w.wait().await;
        assert!(w.find("Username").is_none());
        w.save(&format!("97-{tag}-proxy-socks4"));
        w.click("SOCKS4");
        w.wait().await;
        w.click("SOCKS5");
        w.wait().await;
        assert_eq!(w.node("Username").and_then(|n| n.value.clone()).as_deref(), Some("listener"));
        assert!(!w.desk().v.reconnect);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn playback_shortcuts() {
    let mut w = Walk::playing(NORMAL).await;
    let near = |w: &mut Walk, ms: u64| {
        let at = w.desk().audio.position_ms;
        assert!(at.abs_diff(ms) < 200, "{at} instead of {ms}")
    };
    let start = w.desk().audio.position_ms;
    // Faster than the player reports where it is.
    for _ in 0..3 {
        w.key(Key::Right, false, true);
    }
    w.wait().await;
    near(&mut w, start + 15_000);
    w.key(Key::Left, false, true);
    w.wait().await;
    near(&mut w, start + 10_000);
    // A seek by other means in between counts.
    w.key(Key::Right, false, true);
    let line = w.node("Seek").expect("the seek line").rect;
    w.press(vec2(line.center().x, line.center().y));
    w.frames(4);
    tokio::time::sleep(Duration::from_millis(80)).await;
    w.frames(2);
    let middle = w.desk().audio.position_ms;
    w.key(Key::Right, false, true);
    w.wait().await;
    near(&mut w, middle + 5000);
    // In the big player and in full screen, and never out of the song.
    w.desk().expand_player();
    w.wait().await;
    let song = w.desk().audio.now_playing.clone().map(|t| t.uri);
    for _ in 0..60 {
        w.key(Key::Right, false, true);
    }
    w.wait().await;
    let end = w.desk().audio.duration_ms;
    near(&mut w, end - 1000);
    w.tap(Key::F(11));
    w.wait().await;
    for _ in 0..60 {
        w.key(Key::Left, false, true);
    }
    w.wait().await;
    near(&mut w, 0);
    assert_eq!(w.desk().audio.now_playing.clone().map(|t| t.uri), song);
    w.key(Key::Char('s'), true, false);
    w.wait().await;
    assert!(w.desk().audio.shuffle, "Ctrl S in full screen");
    w.tap(Key::Escape);
    w.tap(Key::Escape);
    w.wait().await;
    for mode in [RepeatMode::Context, RepeatMode::Track, RepeatMode::Off] {
        w.key(Key::Char('r'), true, false);
        w.wait().await;
        assert_eq!(w.desk().audio.repeat, mode);
    }
    // A text field keeps its keys.
    w.click("Search");
    w.text("ve");
    w.frames(3);
    let at = w.desk().audio.position_ms;
    w.key(Key::Char('s'), true, false);
    w.key(Key::Char('r'), true, false);
    w.key(Key::Left, false, true);
    w.key(Key::Right, false, true);
    w.wait().await;
    let audio = w.desk().audio.clone();
    assert!(audio.shuffle && audio.repeat == RepeatMode::Off && audio.position_ms == at);
    assert_eq!(w.desk().v.query, "ve");
    w.tap(Key::Escape);
    w.wait().await;
    // A focused slider keeps its plain arrows.
    let volume = w.node("Volume").expect("the volume").id;
    w.host.ctx.set_focus(Some(volume));
    w.tap(Key::Right);
    w.wait().await;
    assert!(w.desk().audio.volume > 0. && w.desk().audio.position_ms == at);
    w.desk().player.set_volume(0.);
    let page = w.desk().route.clone();
    w.go(list("m_rain")).await;
    for (key, route) in [(Key::Left, page), (Key::Right, list("m_rain"))] {
        w.events(&[E::Modifiers(Modifiers { alt: true, ..Default::default() }), E::Key(key)]);
        w.events(&[E::Modifiers(Modifiers::default())]);
        w.wait().await;
        assert_eq!(w.desk().route, route, "{key:?}");
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn covers_and_debug_info_in_settings() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(Route::Settings).await;
    w.scroll_to("Blurred artwork", 200.).await;
    for quality in [ArtworkQuality::Low, ArtworkQuality::Highest, ArtworkQuality::Default] {
        w.click(quality.label());
        w.wait().await;
        assert_eq!(w.desk().extra.artwork, quality);
        assert!(w.desk().art.idle(), "covers have arrived again");
        w.save(&format!("95-covers-{}", quality.label().to_lowercase()));
    }
    w.scroll_to("Copy debug info", 420.).await;
    w.host.ctx.host_commands.clear();
    w.click("Copy debug info");
    w.frames(12);
    w.save("96-debug-info");
    let copied: Vec<_> = w.host.ctx.host_commands.iter().filter_map(|c| if let rust_glass::context::HostCommand::Copy(s) = c { Some(s.clone()) } else { None }).collect();
    let [text] = &copied[..] else { panic!("copied {} times", copied.len()) };
    assert!(text.starts_with(&format!("**Fourify** {}", debug_info::build())) && text.contains("- RAM: ") && !text.contains("Mira"), "{text}");
}

/// The search is above every page, the player keeps its buttons in place, and the glass can be
/// changed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn glass_layout() {
    const RIGHT: [&str; 4] = ["Spotify DJ", "Lyrics", "Queue", "More controls"];
    for (size, tag) in [(SMALL, "small"), ((1000, 640), "medium"), (NORMAL, "normal"), (WIDE, "wide")] {
        let mut w = Walk::playing(size).await;
        w.save(&format!("85-{tag}-home"));
        let places = |w: &Walk| {
            let bar = w.app.0.v.floating[0];
            RIGHT.map(|name| w.host.ctx.access_nodes().iter().find(|n| n.label == name && bar.contains(n.rect.center())).unwrap_or_else(|| panic!("{tag}: no {name:?}")).rect)
        };
        let before = places(&w);
        assert!(before.is_sorted_by(|a, b| a.right() <= b.left() + 1.), "{tag}: {before:?}");
        assert!(before.iter().all(|r| w.app.0.v.floating[0].contains(r.center())), "{tag}: {before:?}");
        for (route, name) in [(Route::home(), "home"), (Route::Recents(0), "recents"), (Route::item("spotify:artist:juno"), "artist"), (Route::Settings, "settings")] {
            w.go(route).await;
            let field = w.desk().v.search_rect;
            assert!(field.width() > 180. && w.page().contains(field.center()), "{tag} {name}: {field:?}");
        }
        w.desk().v.pane = Pane::Queue;
        w.wait().await;
        assert_eq!(places(&w), before, "{tag}: the queue moved the buttons");
        w.save(&format!("85-{tag}-queue"));
        w.desk().v.pane = Pane::None;
        w.desk().expand_player();
        w.wait().await;
        w.save(&format!("85-{tag}-stage"));
        let dj = w.desk().dj.anchor;
        assert!(dj.right() <= size.0 as f32 && dj.top() < 120., "{tag}: the DJ moves into the big player, {dj:?}");
        w.desk().v.expanded = false;
        w.wait().await;
        assert!(w.node("Mini player").is_none() && w.node("Full screen").is_none(), "{tag}: they are in the menu");
        w.click("More controls");
        w.wait().await;
        w.click("Mini player");
        assert!(w.desk().v.mini_requested);
    }

    let mut w = Walk::playing(NORMAL).await;
    for (n, name) in ["Home", "Library", "Liked Songs", "Recents", "Local files"].into_iter().enumerate() {
        let p = w.top(name);
        w.press(p);
        w.wait().await;
        assert_eq!(model::sidebar_index(&w.desk().route), Some([0, 8, 2, 3, 4][n]), "{name}");
        w.save(&format!("86-place-{n}"));
    }
    // Next to a side panel a small window has room for one button, which leads to all of them.
    let mut w2 = Walk::playing(SMALL).await;
    w2.desk().v.pane = Pane::Queue;
    w2.wait().await;
    assert!(w2.find("Themes").is_none());
    w2.click("More pages");
    w2.wait().await;
    w2.save("86-more-pages");
    w2.click("Themes");
    w2.wait().await;
    assert_eq!(w2.desk().route, Route::Themes);

    w.host.ctx.set_focus(None);
    w.go(Route::Settings).await;
    w.scroll_to("Transparency", 300.).await;
    w.save("87-glass-usual");
    let usual = w.host.ctx.theme.clone();
    for preset in ["Clear", "Tinted"] {
        w.click(preset);
        w.wait().await;
        assert_ne!(w.host.ctx.theme.glass_tint, usual.glass_tint, "{preset}");
        w.save(&format!("87-glass-{}", preset.to_lowercase()));
    }
    let round = w.find("Rounded corners").expect("a slider");
    for (dx, tag, radius) in [(-160., "square", 4.), (160., "round", 42.)] {
        w.at(round);
        w.events(&[E::PointerDown]);
        for n in 1..=8 {
            w.at(round + vec2(dx * n as f32 / 8., 0.))
        }
        w.events(&[E::PointerUp]);
        w.wait().await;
        assert_eq!(w.desk().look.radius, radius);
        w.save(&format!("87-glass-{tag}"));
    }
    w.desk().extra.glass = Default::default();
    w.frames(3);
    assert_eq!(w.host.ctx.theme, usual);
    // The search finds all of it, and one part alone.
    for (query, all) in [("glass", true), ("blur", false)] {
        w.desk().v.settings_query = query.into();
        w.wait().await;
        assert!(w.find("Blur").is_some());
        assert_eq!(w.find("Refraction").is_some(), all, "{query}");
        w.save(&format!("88-search-{query}"));
    }

    // Longer words.
    for (size, tag) in [(SMALL, "small"), (NORMAL, "normal")] {
        let mut w = Walk::playing(size).await;
        i18n::set(i18n::Language::Russian);
        w.wait().await;
        assert!(w.find("Очередь").is_some());
        w.save(&format!("88-russian-{tag}"));
        w.go(Route::Settings).await;
        w.desk().v.settings_query = tr("Glass").into();
        w.wait().await;
        w.save(&format!("88-russian-{tag}-glass"));
        i18n::set(i18n::Language::English);
    }
}

/// Covers are as large in one version as in the other, and a page that is scrolled does not run
/// into the search.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn both_versions_have_one_size() {
    let mut sizes = Vec::new();
    for (skin, tag) in [(Skin::Glass, "glass"), (Skin::Spotify, "spotify")] {
        let mut w = Walk::playing((1147, 722)).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.wait().await;
        w.save(&format!("89-size-{tag}"));
        let nodes = w.host.ctx.access_nodes();
        let of = |name: &str| nodes.iter().find(|n| n.label == name && n.rect.left() > 330.).unwrap_or_else(|| panic!("{tag}: no {name:?}")).rect;
        sizes.push((of("Daily Mix 2").width(), of("Juno Vale").height()));
        let (seek, volume, lyrics) = (w.node("Seek").unwrap().rect, w.node("Volume").expect("the volume").rect, w.node("Lyrics").unwrap().rect);
        assert!(volume.width() > 40. && lyrics.left() > seek.right(), "{tag}: {seek:?} {volume:?} {lyrics:?}");
        for n in 0..3 {
            w.at(vec2(700., 400.));
            w.events(&[E::Scroll(vec2(0., -70.))]);
            w.wait().await;
            w.save(&format!("89-size-{tag}-{n}"));
        }
    }
    assert_eq!(sizes[0], sizes[1]);
}

/// "Show all" sends the covers of a shelf to their places on the page, going back returns them, and
/// lyrics in the big player push the cover aside.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn covers_and_lyrics_move_to_their_places() {
    for (skin, tag) in [(Skin::Glass, "glass"), (Skin::Spotify, "spotify")] {
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.wait().await;
        let all = |w: &Walk, name: &str| {
            let nodes = w.host.ctx.access_nodes();
            nodes.iter().filter(|n| n.label == name && n.rect.left() > 330. && n.rect.width() > 100.).map(|n| n.rect).collect::<Vec<_>>()
        };
        let shelf = all(&w, "Daily Mix 1")[0];
        let p = w.top("Show all");
        w.press(p);
        w.at(Vec2::ZERO);
        for n in 0..5 {
            w.save(&format!("90-all-{tag}-{n}"));
            w.frames(6);
        }
        w.wait().await;
        w.save(&format!("90-all-{tag}-9"));
        let grid = all(&w, "Daily Mix 1")[0];
        assert!(grid.top() < shelf.top() && w.desk().v.flight.is_none(), "{tag}: {shelf:?} {grid:?}");
        w.desk().history_back();
        for n in 0..5 {
            w.save(&format!("91-back-{tag}-{n}"));
            w.frames(6);
        }
        w.wait().await;
        w.save(&format!("91-back-{tag}-9"));
        assert_eq!(all(&w, "Daily Mix 1"), [shelf], "{tag}: the shelf is as it was");
        w.desk().history_forward();
        w.frames(4);
        assert!(w.desk().v.flight.as_ref().is_some_and(|f| !f.back && !f.shelf.tiles.is_empty()), "{tag}");
        w.wait().await;
        assert_eq!(all(&w, "Daily Mix 1"), [grid], "{tag}");
    }
    for (size, tag) in [(NORMAL, "normal"), (SMALL, "small"), (SMALL, "narrow")] {
        let mut w = Walk::playing(size).await;
        if tag == "narrow" {
            // With no room for the cover next to the lyrics.
            w.desk().v.pane = Pane::Queue
        }
        w.desk().expand_player();
        w.wait().await;
        for (way, from) in [("in", 0), ("out", 1)] {
            assert_eq!(w.desk().v.stage.mode, from);
            // The one in the big player, not the tab of the panel.
            let p = w.host.ctx.access_nodes().iter().filter(|n| n.label == "Lyrics").map(|n| n.rect.center()).max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
            w.press(p);
            w.at(Vec2::ZERO);
            for n in 0..6 {
                w.save(&format!("92-words-{tag}-{way}-{n}"));
                w.frames(5);
            }
            w.wait().await;
            w.save(&format!("92-words-{tag}-{way}-9"));
        }
    }
}

/// Keys of an action are changed in the settings, and what is pressed then does it.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn keys_of_the_listener() {
    let mut w = Walk::playing(NORMAL).await;
    w.go(Route::Settings).await;
    w.scroll_to("Play or pause, Space", 260.).await;
    w.save("93-keys");
    let (muted, route) = (w.desk().audio.volume, w.desk().route.clone());
    w.click("Queue, Q");
    w.wait().await;
    w.save("93-keys-waiting");
    w.events(&[E::Modifiers(Modifiers { alt: true, shift: true, ..Default::default() })]);
    w.save("93-keys-held");
    w.events(&[E::Modifiers(Modifiers::default())]);
    w.tap(Key::Char('m'));
    w.wait().await;
    w.save("93-keys-taken");
    assert_eq!((w.desk().audio.volume, w.desk().v.pane), (muted, Pane::None), "only the keys change");
    assert!(w.node("Queue, M").is_some() && w.node("Mute, No keys").is_some());
    w.tap(Key::Char('q'));
    assert_eq!(w.desk().v.pane, Pane::None);
    w.tap(Key::Char('m'));
    assert_eq!((w.desk().audio.volume, w.desk().v.pane), (muted, Pane::Queue));
    w.desk().v.pane = Pane::None;
    w.wait().await;
    // Esc keeps the keys and closes nothing, a press elsewhere ends the wait too.
    w.click("Lyrics, L");
    w.frames(2);
    w.tap(Key::Escape);
    w.frames(2);
    assert!(w.desk().v.recording.is_none() && w.desk().route == route && w.node("Lyrics, L").is_some());
    w.click("Lyrics, L");
    w.press(vec2(w.page().left() + 2., 300.));
    w.tap(Key::Char('j'));
    assert!(w.node("Lyrics, L").is_some());
    w.click("Lyrics, L");
    w.frames(2);
    w.tap(Key::Backspace);
    w.wait().await;
    assert!(w.node("Lyrics, No keys").is_some());
    w.scroll_to("Default keys", 600.).await;
    w.click("Default keys");
    w.wait().await;
    assert!(w.node("Default keys").is_none() && w.node("Mute, M").is_some() && w.node("Lyrics, L").is_some());
    for size in [SMALL, WIDE] {
        let mut w = Walk::playing(size).await;
        crate::i18n::set(crate::i18n::Language::German);
        w.go(Route::Settings).await;
        w.scroll_to(&format!("{}, {}", tr("Play or pause"), tr("Space")), 200.).await;
        w.save(&format!("93-keys-{}", size.0));
        crate::i18n::set(crate::i18n::Language::English);
    }
}

/// Lines that the search hides leave nothing behind for Tab, pages have titles for screen readers,
/// a folder in a folder keeps its name, and local files open on their own tab.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn what_the_keyboard_and_screen_readers_find() {
    let mut w = Walk::new(NORMAL).await;
    let titles = |w: &Walk| -> Vec<String> { w.host.ctx.access_nodes().iter().filter(|n| n.role == Role::Heading).map(|n| n.label.clone()).collect() };
    w.go(Route::Settings).await;
    assert!(titles(&w).iter().any(|t| t == "Settings") && titles(&w).iter().any(|t| t == "Playback"), "{:?}", titles(&w));
    assert!(w.host.ctx.access_nodes().iter().any(|n| n.label == "Reduce motion"));
    for query in ["zoom", "proxy", "language", "nothing like this"] {
        w.desk().v.settings_query = query.into();
        w.wait().await;
        w.save(&format!("99-search-{}", query.split(' ').next().unwrap()));
        let nodes = w.host.ctx.access_nodes();
        let away: Vec<_> = nodes.iter().filter(|n| n.rect.left() < -1000. && n.focusable).map(|n| &n.label).collect();
        assert!(away.is_empty(), "{query}: {away:?} are out of sight");
        assert!(nodes.iter().all(|n| n.label != "Reduce motion"));
    }
    w.desk().v.settings_query.clear();

    let (outer, inner) = (Route::Library("spotify:user:mira:folder:trips".into()), Route::Library("spotify:user:mira:folder:drafts".into()));
    w.go(outer.clone()).await;
    let inside = w.desk().pages[&outer].clone();
    w.desk().pages.insert(inner.clone(), inside);
    if let Page::Library(l) = Arc::make_mut(w.desk().pages.get_mut(&outer).unwrap()) {
        l.items.push(LibraryItem { uri: inner.uri().into(), name: "Черновики".into(), kind: LibraryKind::Folder, ..Default::default() });
    }
    w.go(inner).await;
    w.save("99-folder-in-a-folder");
    assert!(titles(&w).iter().any(|t| t == "Черновики"), "{:?}", titles(&w));

    w.desk().v.files_tab = 1;
    w.desk().visit(Route::Files);
    w.wait().await;
    assert!(titles(&w).iter().any(|t| t == "Local files"), "{:?}", titles(&w));
}
/// Never goes back to Fourify's activity: that would connect to Discord.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn discord_activity_in_settings() {
    for (size, tag) in [(SMALL, "small"), (NORMAL, "normal")] {
        let mut w = Walk::playing(size).await;
        w.desk().extra.discord = true;
        w.desk().extra.discord_source = DiscordSource::Own;
        w.desk().v.own_presence = true;
        w.go(Route::Settings).await;
        w.scroll_to("Share listening activity", 200.).await;
        w.save(&format!("98-{tag}-discord-rustify"));
        w.click("Spotify");
        w.wait().await;
        assert_eq!(w.desk().extra.discord_source, DiscordSource::Spotify);
        assert!(!w.desk().v.own_presence, "a single change counts at once");
        for source in ["Fourify", "Spotify", "Fourify", "Spotify"] {
            w.click(source);
            let v = &w.desk().v;
            assert!(!v.own_presence && v.discord_due.is_some(), "more of them wait for the last one");
        }
        assert!(w.desk().presence.is_none());
        assert!(w.desk().v.fill_presence, "Fourify shows what the Spotify card cannot");
        w.save(&format!("98-{tag}-discord-spotify"));
    }
}

/// The search of the library opens in the line with its name and goes back the same way. The order
/// stays where it is, works on what was found, and the list does not move.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn library_search_opens_in_its_line() {
    for (size, ppp, width, tag) in [(NORMAL, 1., 0., "usual"), ((1500, 900), 1.25, 0., "125"), (NORMAL, 1., 420., "wide"), (SMALL, 1., 0., "low")] {
        let mut w = Walk::scaled(size, ppp).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Glass);
        w.desk().extra.library_width = width;
        if tag == "low" {
            w.desk().fold_library(false)
        }
        w.wait().await;
        let place = |w: &Walk, label: &str| {
            let edge = w.desk_ref().v.library_edge.right();
            w.host.ctx.access_nodes().iter().filter(|n| n.label == label && n.rect.right() <= edge).map(|n| n.rect).max_by(|a, b| a.top().total_cmp(&b.top()))
        };
        let still = |w: &Walk| ["Sort and view", "Create playlist or folder", "Albums"].map(|n| place(w, n));
        let (rest, name) = (still(&w), place(&w, "Library").expect("the name"));
        let start = place(&w, "Search in Library").expect("the magnifier");
        assert!(rest.iter().all(|r| r.is_some()), "{tag}: {rest:?}");
        w.press(start.center());
        // The field takes what is typed long before it is all there.
        w.frames(1);
        w.text("v");
        let mut last = start.left();
        for n in 0..36 {
            w.frames(1);
            let cross = place(&w, "Cancel search").expect("the cross").left();
            assert!(cross <= last && still(&w) == rest, "{tag} {n}: {cross} after {last}, {:?}", still(&w));
            last = cross;
            if n % 4 == 1 && n < 24 {
                w.save(&format!("94-find-{tag}-{:02}", n))
            }
        }
        w.text("era");
        w.wait().await;
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&format!("94-find-{tag}-30"));
        let field = place(&w, "Library search").expect("the field");
        let cross = place(&w, "Cancel search").unwrap();
        assert!(cross.left() < name.left() + 12. && field.left() > cross.right() && field.right() < rest[0].unwrap().left(), "{tag}: {cross:?} {field:?}");
        assert!(name.top() <= field.top() && field.bottom() <= name.bottom() && place(&w, "Library").is_none(), "{tag}: in the line, in place of the name");
        assert_eq!(w.desk().v.library_query, "vera");
        // The order works on what was found.
        w.desk().v.library_query = "r".into();
        let mut found = Vec::new();
        for sort in [LibrarySort::Name, LibrarySort::Recents] {
            w.desk().extra.library_sort = sort;
            w.frames(2);
            found.push(w.desk().found(false).unwrap().iter().map(|i| i.name.clone()).collect::<Vec<_>>())
        }
        assert!(found[0].len() > 1 && found[0].len() == found[1].len() && found[0] != found[1], "{found:?}");
        w.desk().v.library_query = "vera".into();
        w.press(rest[0].unwrap().center());
        w.wait().await;
        w.save(&format!("94-find-{tag}-31"));
        assert!(w.node("Creator").is_some() && w.desk().v.library_search, "{tag}");
        w.tap(Key::Escape);
        w.wait().await;
        assert!(w.desk().v.library_search, "Escape closes the menu first");
        w.press(cross.center());
        for n in 0..36 {
            w.frames(1);
            assert!(still(&w) == rest, "{tag} {n}");
            if n % 4 == 1 && n < 24 {
                w.save(&format!("95-back-{tag}-{:02}", n))
            }
        }
        w.wait().await;
        assert_eq!((place(&w, "Search in Library"), place(&w, "Library"), place(&w, "Library search")), (Some(start), Some(name), None), "{tag}: all as before");
        assert!(w.desk().v.library_query.is_empty() && w.host.ctx.key_focus().is_none() && w.desk().found(false).unwrap().len() > 10);
        // Turned around on the way.
        w.press(start.center());
        w.frames(6);
        w.tap(Key::Escape);
        w.wait().await;
        assert_eq!(place(&w, "Search in Library"), Some(start), "{tag}");
        assert_eq!(w.uri(), Route::home().uri(), "{tag}: the page is left alone")
    }
}
/// The same in the Spotify version, where the magnifier is on the left and stays there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn spotify_library_search_opens_in_its_line() {
    for (width, tag) in [(0., "usual"), (420., "wide"), (280., "narrow")] {
        let mut w = Walk::new(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
        w.desk().extra.library_width = width;
        w.at(Vec2::ZERO);
        w.wait().await;
        let place = |w: &Walk, label: &str| {
            let edge = w.desk_ref().v.library_edge.right();
            w.host.ctx.access_nodes().iter().find(|n| n.label == label && n.rect.right() <= edge).map(|n| n.rect)
        };
        let start = place(&w, "Search in Library").expect("the magnifier");
        let sort = place(&w, "Sort and view").expect("the order");
        w.press(start.center());
        w.frames(1);
        w.text("v");
        let mut last = 0.;
        for n in 0..36 {
            w.frames(1);
            assert_eq!(place(&w, "Cancel search"), Some(start), "{tag}: the cross stays where the magnifier was");
            let field = place(&w, "Library search").expect("the field").width();
            assert!(field >= last, "{tag} {n}: {field} after {last}");
            last = field;
            if n % 4 == 1 && n < 24 {
                w.save(&format!("96-find-{tag}-{n:02}"))
            }
        }
        w.text("era");
        w.at(Vec2::ZERO);
        w.wait().await;
        w.save(&format!("96-find-{tag}-30"));
        let (field, now) = (place(&w, "Library search").unwrap(), place(&w, "Sort and view").unwrap());
        assert!(field.left() > start.right() && field.right() < now.left() && now.right() == sort.right(), "{tag}: {field:?} {now:?}");
        assert!(w.desk().v.library_query == "vera" && w.shelf().len() >= 2);
        w.press(start.center());
        for n in 0..36 {
            w.frames(1);
            if n % 4 == 1 && n < 24 {
                w.save(&format!("97-back-{tag}-{n:02}"))
            }
        }
        w.wait().await;
        assert_eq!((place(&w, "Search in Library"), place(&w, "Sort and view"), place(&w, "Library search")), (Some(start), Some(sort), None), "{tag}: all as before");
        assert!(w.desk().v.library_query.is_empty() && w.host.ctx.key_focus().is_none());
    }
}
/// Themes are tried, removed, written and dropped on the window. All of it happens in the folder of
/// the made-up profile.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn themes_are_a_page() {
    let folder = user_data::data_dir().join("themes");
    let _ = std::fs::remove_dir_all(&folder);
    let mut w = Walk::playing((1340, 1100)).await;
    (w.desk().extra.custom, w.desk().extra.theme_background) = (None, false);
    css::set_backdrop(false, false);
    w.click("Themes");
    w.wait().await;
    w.save("63-themes-glass");
    let label = |w: &Walk, s: &str| w.host.ctx.access_nodes().iter().any(|n| n.label == s);
    assert!(w.desk().route == Route::Themes && label(&w, "Liquid Glass") && label(&w, "Spotify"));
    // The page of a theme has pictures, the author and the days. Another press on the chosen one
    // leads there.
    w.click("Liquid Glass");
    w.wait().await;
    assert!(w.desk().route == Route::Theme("liquid-glass".into()) && !label(&w, "Edit theme") && !label(&w, "Use theme"));
    w.save("63-theme-page");
    if label(&w, "Next picture") {
        w.click("Next picture");
        w.wait().await;
        w.save("63-theme-page-next");
        w.click("Picture 1");
        w.wait().await;
    }
    w.scroll_to("onlyfourhundredthree", 600.).await;
    w.save("63-theme-page-below");
    w.scroll_up().await;
    w.go(Route::Themes).await;
    // A press on another one wears it at once.
    let usual = css::active();
    let card = w.node("Spotify").unwrap().rect;
    w.at(card.center());
    w.frames(40);
    w.save("63-themes-over");
    w.click("Spotify");
    w.wait().await;
    assert!(css::spotify() && w.desk().route == Route::Themes);
    w.save("63-themes-spotify");
    assert!(!label(&w, "From the theme"), "there is no cover behind the panels");
    w.click("Liquid Glass");
    w.wait().await;
    assert!(!css::spotify() && css::active() == usual);
    // Colors for elements become a theme of their own, which goes with both versions.
    w.desk().extra.colors = css::ThemeColors { accent: Some(0x88c0d0), background: Some(0x2e3440), ..Default::default() };
    css::set_colors(w.desk().extra.colors);
    w.wait().await;
    w.scroll_to("Save as a theme", 700.).await;
    w.save("63-themes-colors");
    w.click("Save as a theme");
    w.wait().await;
    w.save("63-themes-name");
    w.click("Save");
    w.wait().await;
    let blue = css::active();
    let colors = folder.join("my-colors.css");
    assert!(colors.is_file() && w.desk().extra.custom.as_deref() == Some("my-colors") && w.desk().extra.colors.is_empty());
    assert!(blue.accent == Some(Color::hex(0x88c0d0)) && w.desk().extra.theme_background && blue.wallpaper_alpha() == 0., "it looks as before");
    w.scroll_up().await;
    w.click("Spotify");
    w.wait().await;
    assert!(css::spotify() && w.desk().extra.custom.is_some() && css::active().accent == blue.accent, "it stays on");
    w.click("Liquid Glass");
    w.wait().await;
    // The cover lies over its background unless the listener wants to see that.
    w.scroll_to("From the music", 700.).await;
    w.click("From the music");
    w.wait().await;
    assert!(!w.desk().extra.theme_background && css::active().wallpaper_alpha() == 1.);
    w.scroll_up().await;
    // Everything else is in its menu: another name, a copy, away and back.
    for (line, name) in [("Rename", "Rename theme"), ("Duplicate", "")] {
        w.click("More options: My colors");
        w.wait().await;
        w.save("63-themes-menu");
        w.click(line);
        w.wait().await;
        assert!(name.is_empty() || label(&w, "Save"), "{name} asks for it");
        if !name.is_empty() {
            w.click("Cancel");
            w.wait().await;
        }
    }
    assert!(folder.join("my-colors-copy.css").is_file() && w.desk().extra.custom.as_deref() == Some("my-colors"));
    w.app.0.name_theme(&mut w.host.ctx, &themes::Naming::Rename("my-colors".into()), "Kuzey Işığı");
    w.wait().await;
    assert!(folder.join("kuzey-isigi.css").is_file() && !colors.exists() && w.desk().extra.custom.as_deref() == Some("kuzey-isigi"));
    w.click("More options: Kuzey Işığı");
    w.wait().await;
    w.click("Remove theme");
    w.wait().await;
    assert!(folder.join("removed/kuzey-isigi.css").is_file() && w.desk().extra.custom.is_none() && css::active() == usual);
    w.scroll_to("Removed", 700.).await;
    w.click("Removed");
    w.wait().await;
    w.save("63-themes-removed");
    w.click("Put back");
    w.wait().await;
    assert!(folder.join("kuzey-isigi.css").is_file() && w.desk().extra.custom.is_none());
    // A theme to write begins with what is shown. It follows the file, and says what is wrong with it.
    w.scroll_up().await;
    w.click("Kuzey Işığı");
    w.wait().await;
    w.click("Kuzey Işığı");
    w.wait().await;
    assert!(w.desk().extra.custom.is_none(), "the second press takes it off");
    w.scroll_to("New theme", 700.).await;
    w.click("New theme");
    w.wait().await;
    w.click("Create");
    w.wait().await;
    let mine = folder.join("my-theme.css");
    let text = std::fs::read_to_string(&mine).expect("a file to write in");
    assert!(text.contains("@base glass") && text.contains("--radius: 20px"), "{text}");
    assert_eq!((w.desk().extra.custom.as_deref(), css::active()), (Some("my-theme"), usual));
    let sharp = text.replace("--radius: 20px", "--radius: 4px").replace("--button-radius: 24px", "--button-radius: 5px").replace("--cover-radius: 8px", "--cover-radius: 0px");
    let sharp = sharp.replace("--gap: 12px", "--gap: 6px").replace("--library-width: 304px", "--library-width: 260px").replace("--row-height: 52px", "--row-height: 60px").replace("--cover-size: 155px", "--cover-size: 210px");
    std::fs::write(&mine, sharp.replace("--edge-light: 1;", "--edge-light: 1;\n  --shadow: 3px;\n  --muted: #444444;")).unwrap();
    for _ in 0..3 {
        w.wait().await;
    }
    assert_eq!((w.desk().look.radius, w.desk().look.gap, w.desk().look.row, w.desk().look.card), (4., 6., 60., 210.), "the app follows the file");
    w.save("63-themes-own-faults");
    std::fs::write(&mine, &sharp).unwrap();
    for _ in 0..3 {
        w.wait().await;
    }
    w.scroll_up().await;
    w.save("63-themes-own");
    w.go(Route::Theme("my-theme".into())).await;
    assert!(label(&w, "Suggest for everyone") && label(&w, "Edit theme"));
    w.save("63-theme-page-own");
    for (name, route, pane) in [("list", list("m_rain"), Pane::Queue), ("home", Route::home(), Pane::None), ("settings", Route::Settings, Pane::None)] {
        w.go(route).await;
        w.desk().v.pane = pane;
        w.wait().await;
        w.save(&format!("63-own-{name}"));
        w.desk().v.pane = Pane::None;
    }
    // The author tries the other version.
    std::fs::write(&mine, sharp.replace("@base glass", "@base spotify")).unwrap();
    for _ in 0..3 {
        w.wait().await;
    }
    assert!(css::spotify() && w.desk().look.radius == 4.);
    w.go(list("m_rain")).await;
    w.save("63-own-spotify");
    w.go(Route::Theme("my-theme".into())).await;
    w.click("Remove theme");
    w.wait().await;
    assert!(!mine.exists() && folder.join("removed/my-theme.css").is_file(), "work of one's own is kept");
    assert!(w.desk().route == Route::Themes && w.desk().extra.custom.is_none() && w.desk().look == Look::usual(Skin::Spotify));
    // A file from anywhere. Its name may be that of a version of the interface.
    let dropped = std::env::temp_dir().join(format!("rustify-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dropped).unwrap();
    let file = dropped.join("Spotify.css");
    std::fs::write(&file, "/** @name Rainy Night */\n:root { --accent: #88aaff; --bg-top: #101828; --bg-bottom: #080c14 }").unwrap();
    {
        let Walk { app, host, .. } = &mut w;
        app.0.add_theme(&mut host.ctx, &file);
    }
    let _ = std::fs::remove_dir_all(&dropped);
    w.wait().await;
    assert!(css::active().accent == Some(Color::hex(0x88aaff)) && w.desk().extra.custom.as_deref() == Some("spotify-2"));
    w.go(Route::home()).await;
    w.click("Themes");
    w.wait().await;
    assert!(w.desk().route == Route::Themes, "the button of the bar above");
    w.save("63-themes-spotify-own");
    // The settings know the way.
    w.go(Route::Settings).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Glass);
    for (query, there) in [("skin", "Themes"), ("css", "Custom CSS (hot-reload)"), ("background of", "From the theme")] {
        w.desk().v.settings_query = query.into();
        w.wait().await;
        let page = w.page();
        assert!(w.host.ctx.access_nodes().iter().any(|n| n.label == there && n.rect.top() > page.bottom()), "{query} finds {there}");
        w.save(&format!("63-themes-in-settings-{query}"));
    }
    w.desk().v.settings_query.clear();
    // The file is gone: the usual colors come back.
    std::fs::remove_file(folder.join("spotify-2.css")).unwrap();
    w.host.settle(&mut w.app, 4.);
    assert!(w.desk().extra.custom.is_none());
    let mut w = Walk::playing(SMALL).await;
    w.click("Themes");
    w.wait().await;
    w.save("63-themes-small");
    w.scroll_to("New theme", 300.).await;
    w.save("63-themes-small-below");
    w.go(Route::Theme("spotify".into())).await;
    w.save("63-theme-page-small");
    let _ = std::fs::remove_dir_all(&folder);
    css::set_theme(Default::default(), false);
    css::set_backdrop(false, false);
}/// The pictures of the gallery: a playlist, Home, an artist and the lyrics in every theme. The Themes
/// workflow publishes them. `LAB_OUT` gets `pictures/<theme>/<number>.jpg`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn pictures_of_the_themes() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
    let files = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "css"));
    let mut themes: Vec<_> = files.map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned()).collect();
    themes.sort();
    let mut w = Walk::scaled((1280, 800), 1.15).await;
    w.play("water", 1, 74_000, true).await;
    w.go(Route::Themes).await;
    // A background is part of the theme here. Without one the cover is seen as always.
    css::set_backdrop(true, false);
    for id in &themes {
        // One for all versions is shown in the first of them.
        w.app.0.set_skin(&mut w.host.ctx, Skin::Glass);
        w.desk().extra.custom = None;
        w.app.0.use_theme_named(&mut w.host.ctx, id);
        assert!(w.desk().extra.custom.as_deref().is_none_or(|worn| worn == id));
        let views = [(list("m_rain"), Pane::None), (Route::home(), Pane::None), (Route::item("spotify:artist:juno"), Pane::Queue), (Route::home(), Pane::Lyrics)];
        for (n, (route, pane)) in views.into_iter().enumerate() {
            w.go(route).await;
            w.desk().v.pane = pane;
            w.at(Vec2::ZERO);
            w.wait().await;
            w.host.settle(&mut w.app, 1.);
            let folder = w.out.join("pictures").join(id);
            std::fs::create_dir_all(&folder).unwrap();
            let image = image::RgbaImage::from_raw(w.size.0, w.size.1, w.host.pixels()).expect("a full frame");
            let mut file = std::io::BufWriter::new(std::fs::File::create(folder.join(format!("{}.jpg", n + 1))).unwrap());
            image::DynamicImage::from(image).to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 88)).unwrap();
            w.desk().v.pane = Pane::None;
        }
    }
    css::set_theme(Default::default(), false);
    css::set_backdrop(false, false);
}
/// Songs that share a word in their names are no list to listen to: the other results of a search
/// stay out of the queue, wherever on its page the song was pressed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_song_from_the_search_comes_alone() {
    let mut w = Walk::new(NORMAL).await;
    w.go(Route::Search("vera".into())).await;
    let page = w.desk().pages[&Route::Search("vera".into())].clone();
    let Page::Search(found) = page.as_ref() else { panic!("results") };
    assert!(found.tracks.len() > 3 && page.playback().is_none());
    for filter in [0, 1] {
        w.desk().v.search_filter = filter;
        // The second song has the name of its album, which is on the page too.
        for song in [&found.tracks[0], &found.tracks[2]] {
            w.wait().await;
            let row = w.host.ctx.access_nodes().iter().find(|n| n.label.contains(&song.title) && n.rect.left() > 330. && n.rect.height() > 30.).expect("a row").rect;
            // The album in the middle of the row is a link.
            w.press(vec2(row.left() + 300., row.center().y));
            w.wait().await;
            let audio = w.desk().audio.clone();
            assert_eq!(audio.now_playing.as_ref().map(|t| &t.uri), Some(&song.uri), "filter {filter}");
            let next: Vec<_> = audio.upcoming.iter().map(|i| i.track.title.clone()).collect();
            assert!(next.is_empty() && audio.context_uri.is_empty(), "{next:?} would follow");
            assert_eq!(audio.context_label, song.title);
        }
    }
}
/// Back and forward are two halves of one button, and Home stands next to the search.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_line_above_the_page() {
    let mut w = Walk::scaled((1500, 900), 1.5).await;
    let (back, forward) = (w.node("Back").is_none(), w.node("Forward").is_none());
    assert!(back && forward, "there is nowhere to go yet");
    w.go(list("m_rain")).await;
    w.go(Route::item("spotify:artist:juno")).await;
    w.desk().history_back();
    w.wait().await;
    let [back, forward, home, field] = ["Back", "Forward", "Home", "Search"].map(|n| {
        let all = w.host.ctx.access_nodes().iter().filter(|x| x.label == n && x.rect.top() < 70.);
        all.map(|x| x.rect).max_by(|a, b| a.left().total_cmp(&b.left())).unwrap_or_else(|| panic!("no {n:?} above the page"))
    });
    assert!(back.right() == forward.left() && back.width() == forward.width(), "{back:?} {forward:?}");
    assert!(forward.right() < home.left() && home.right() < field.left() && field.left() - home.right() < 16., "{home:?} {field:?}");
    assert!(w.host.ctx.access_nodes().iter().filter(|x| x.label == "Home").count() == 1, "it left the panel");
    w.at(vec2(700., 500.));
    w.frames(30);
    w.save("62-line-rest");
    w.at(back.center());
    w.frames(30);
    w.save("62-line-back");
    w.at(forward.center());
    for n in 0..8 {
        w.frames(2);
        w.save(&format!("62-line-flows-{n}"))
    }
    w.frames(20);
    w.save("62-line-forward");
    w.at(back.center());
    w.events(&[E::PointerDown]);
    for n in 0..4 {
        w.frames(4);
        w.save(&format!("62-line-press-{n}"))
    }
    w.events(&[E::PointerUp]);
    w.wait().await;
    assert_eq!(w.uri(), Route::home().uri(), "one step back from the playlist");
    w.save("62-line-home");
    assert!(w.host.ctx.access_nodes().iter().all(|x| x.label != "Back"));
    w.press(forward.center());
    w.wait().await;
    assert_eq!(w.uri(), "spotify:playlist:m_rain");
    w.at(home.center());
    w.events(&[E::PointerDown]);
    w.frames(12);
    w.save("62-line-home-held");
    w.events(&[E::PointerUp]);
    w.wait().await;
    assert_eq!(w.uri(), Route::home().uri());
    // The narrowest page there is.
    let mut w = Walk::playing(SMALL).await;
    w.desk().v.pane = Pane::Queue;
    w.wait().await;
    w.save("62-line-small");
    let field = w.desk().v.search_rect;
    assert!(field.width() > 90., "{field:?}");
}
/// The buttons of the dialogs, at rest and under the finger. Red is for what cannot be undone.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn dialogs_have_buttons_of_their_kind() {
    for (skin, tag) in [(Skin::Glass, "glass"), (Skin::Spotify, "spotify")] {
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let edit = Menu::Edit { uri: String::new(), name: "Road trip".into(), desc: String::new(), folder: false };
        for (menu, name, sure) in [
            (Menu::Logout, "sign-out", "Sign out"),
            (Menu::Delete("spotify:playlist:m_road".into(), "Дорога домой".into()), "delete", "Delete"),
            (Menu::Clear, "clear", "Clear"),
            (edit, "create", "Create"),
        ] {
            w.at(Vec2::ZERO);
            w.app.0.popup(&mut w.host.ctx, menu);
            w.wait().await;
            w.save(&format!("59-{tag}-{name}"));
            let [cancel, sure] = ["Cancel", sure].map(|n| w.node(n).unwrap_or_else(|| panic!("{tag} {name}: no {n:?}")).rect);
            assert!((cancel.center().y - sure.center().y).abs() < 0.6 && !cancel.intersects(&sure), "{tag} {name}: side by side");
            // Held a little off the middle, which stretches it. Let go outside, nothing happens.
            w.at(sure.center());
            w.events(&[E::PointerDown]);
            w.at(sure.center() + vec2(12., 3.));
            w.frames(14);
            w.save(&format!("59-{tag}-{name}-held"));
            w.at(vec2(4., 300.));
            w.events(&[E::PointerUp]);
            w.frames(2);
            assert!(w.desk().v.menu.is_some(), "{tag} {name}: still open");
            w.press(cancel.center());
            w.wait().await;
            assert!(w.desk().v.menu.is_none(), "{tag} {name}: closed");
        }
    }
}
/// What opens above the player covers the DJ button in it, for the eye and for the pointer.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn the_dj_button_lies_below_what_is_open() {
    let mut w = Walk::playing((900, 640)).await;
    w.desk().extra.local_recent = fixture::all_tracks()[..14].iter().map(recent_item_from_track).collect();
    w.wait().await;
    let dj = w.find("Spotify DJ").expect("the DJ button");
    let bare = w.host.pixels();
    w.save("58-dj-bare");
    w.key(Key::Char('k'), true, false);
    w.wait().await;
    w.save("58-dj-covered");
    let list = w.node("Browse categories").expect("the list is open").rect;
    let at = ((dj.y as u32 * w.size.0 + dj.x as u32) * 4) as usize;
    assert!(list.top() > w.desk().v.floating[0].top(), "the list reaches over the player: {list:?} {dj:?}");
    assert!(w.host.pixels()[at..at + 3] != bare[at..at + 3]);
    w.press(dj);
    w.frames(4);
    assert!(!w.desk().dj.open, "the press belongs to the list");
    w.tap(Key::Escape);
    w.wait().await;
    // Everything the DJ can do is in the panel, which lies above the page and below no bar.
    w.press(dj);
    w.wait().await;
    w.save("58-dj-open");
    let (b, bar) = (w.desk().dj.bounds, w.desk().v.floating[0]);
    assert!(w.desk().dj.open && b.bottom() <= bar.top() && b.top() >= 0., "{b:?} {bar:?}");
    w.key(Key::Char('k'), true, false);
    w.wait().await;
    assert!(!w.desk().dj.open && w.desk().v.search_history_open, "the search takes its place");
}
/// A panel next to the page leaves what is on the page where it is, whatever the scale.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn a_panel_does_not_move_the_page() {
    for ppp in [1., 1.09, 1.1, 1.25] {
        let mut w = Walk::scaled((1500, 900), ppp).await;
        w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
        w.play("water", 1, 74_000, true).await;
        for (route, name) in [(Route::home(), "Daily Mix 1"), (list("kitchen"), "The Other Shore"), (Route::Search("water".into()), "All")] {
            w.go(route).await;
            for n in 0..20 {
                w.desk().extra.library_width = 281. + n as f32 * 0.7;
                let [closed, open] = [Pane::None, Pane::Details].map(|pane| {
                    w.desk().v.pane = pane;
                    w.frames(4);
                    let page = w.desk().v.library_edge.right();
                    let all = w.host.ctx.access_nodes().iter().filter(|n| n.label == name && n.rect.left() > page);
                    all.map(|n| n.rect.left()).reduce(f32::min).unwrap_or_else(|| panic!("no widget named {name:?}"))
                });
                assert!((closed - open).abs() < 0.05, "{name} at {ppp}, library {n}: {closed} {open}");
            }
        }
    }
}
/// The cover of a card lands where the page has it, also when the page comes late, and nothing
/// about it changes at once after that.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn covers_land_without_a_jolt() {
    for (skin, ppp) in [(Skin::Spotify, 1.), (Skin::Spotify, 1.09), (Skin::Glass, 1.), (Skin::Glass, 1.25)] {
        for name in ["Daily Mix 3", "Juno Vale"] {
            let mut w = Walk::scaled((1500, 1000), ppp).await;
            w.app.0.set_skin(&mut w.host.ctx, skin);
            w.wait().await;
            let p = w.host.ctx.access_nodes().iter().find(|n| n.label == name && n.rect.left() > 330.).expect("a card").rect.center();
            w.press(p);
            w.at(Vec2::ZERO);
            let (mut old, mut landed): (Vec<u8>, _) = (Vec::new(), 0);
            for n in 0..90 {
                w.frames(1);
                tokio::time::sleep(Duration::from_millis(12)).await;
                let v = &w.desk_ref().v;
                let Some(hero) = v.hero_current.as_ref().map(|h| h.1) else { continue };
                if let Some(to) = v.cover_morph.as_ref().map(|m| m.to) {
                    assert!((hero.min - to.min).length() < 0.01 && (hero.size() - to.size()).length() < 0.01, "{skin:?} {ppp} {name}: {hero:?} {to:?}");
                }
                let now = w.host.pixels();
                // Within the circle of an artist too.
                let a = Rect::from_center_size(hero.center() * ppp, hero.size() * ppp * 0.7);
                let (x, y) = (a.left() as usize..a.right() as usize, a.top() as usize..a.bottom() as usize);
                let width = w.size.0 as usize;
                let most = y.flat_map(|y| x.clone().map(move |x| (y * width + x) * 4)).filter(|_| !old.is_empty()).map(|i| (0..3).map(|c| now[i + c].abs_diff(old[i + c])).max().unwrap()).max();
                old = now;
                // The page is there and the cover has flown for longer than it takes.
                landed += 1;
                if landed > 18 {
                    assert!(most.unwrap_or(0) < 40, "{skin:?} {ppp} {name}, frame {n}: a jump of {most:?}")
                }
            }
            assert!(landed > 40 && w.desk().v.cover_morph.is_none(), "{skin:?} {ppp} {name}: {landed}")
        }
    }
}
/// The lyrics of the big player are in their place from the first frame to the last, at the line
/// that is sung, however the rest moves.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn lyrics_stay_while_the_player_moves() {
    for (skin, full, size) in [(Skin::Spotify, true, NORMAL), (Skin::Glass, true, NORMAL), (Skin::Glass, false, NORMAL), (Skin::Spotify, false, SMALL), (Skin::Glass, false, SMALL)] {
        let mut w = Walk::playing(size).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        if full { w.desk().full_screen() } else { w.desk().expand_player() }
        w.wait().await;
        let lines = ["It's a long wa", "A long way dow", "I count the st", "And start agai", "Your coat stil", "The kettle cli", "I leave the ha", "The road is th", "The river does"];
        let words = |w: &Walk| {
            let all = w.host.ctx.access_nodes().iter().filter_map(|n| Some((lines.iter().position(|l| n.label.starts_with(l))?, n.rect)));
            all.map(|(n, r)| (n, (r.left() * 50.).round() as i32, (r.top() * 50.).round() as i32)).collect::<Vec<_>>()
        };
        for ms in [74_000, 20_000] {
            w.desk().player.seek_ms(ms);
            w.wait().await;
            let mut seen: Vec<Vec<_>> = Vec::new();
            for part in ["open", "close", "again", "leave", "enter"] {
                match part {
                    "leave" | "enter" => w.desk().v.expanded = part == "enter",
                    _ => {
                        let mode = w.desk().v.stage.mode;
                        w.desk().show_mode(1 - mode)
                    }
                }
                for _ in 0..40 {
                    w.frames(1);
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    seen.push(words(&w))
                }
                w.wait().await;
            }
            w.desk().show_mode(0);
            w.wait().await;
            seen.retain(|v| !v.is_empty());
            assert!(seen.len() > 60 && seen.iter().all(|v| *v == seen[0]), "{skin:?} {full} {size:?} {ms}: {:?}", seen.iter().collect::<HashSet<_>>());
        }
    }
}
/// Menus come out of the button or the line they belong to and flow back into it, also after a choice.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn menus_grow_and_flow_back() {
    for (skin, tag) in [(Skin::Glass, "glass"), (Skin::Spotify, "sp")] {
        let mut w = Walk::playing(NORMAL).await;
        w.app.0.set_skin(&mut w.host.ctx, skin);
        w.go(list("m_rain")).await;
        let row = w.top("Cabin 412");
        w.at(row);
        w.wait().await;
        let dots = w.host.ctx.access_nodes().iter().find(|n| n.label == "Song options" && (n.rect.center().y - row.y).abs() < 40.).expect("three dots in the line").rect;
        w.press(dots.center());
        w.frames(5);
        w.save(&format!("menu-0-{tag}-row"));
        w.wait().await;
        assert_eq!(w.desk().v.menu_anchor, Some(dots), "{tag}");
        w.save(&format!("menu-1-{tag}-row"));
        let sub = w.find("Add to playlist").expect("a line with more behind it");
        w.at(sub);
        for n in 0..3 {
            w.frames(4);
            w.save(&format!("menu-2-{tag}-sub-{n}"));
        }
        w.wait().await;
        w.save(&format!("menu-3-{tag}-sub"));
        // Back over another line the submenu goes, and the menu stays.
        let next = w.find("Add to queue").expect("a line without more");
        w.at(next);
        w.wait().await;
        assert!(w.desk().v.menu.is_some() && w.desk().v.submenu.is_none(), "{tag}: only the submenu goes");
        let queued = |w: &mut Walk| w.desk().audio.upcoming.iter().filter(|u| matches!(u.source, rustify_player::UpcomingSource::UserQueue(_))).count();
        let before = queued(&mut w);
        w.click("Add to queue");
        w.frames(4);
        w.save(&format!("menu-4-{tag}-chosen"));
        assert!(w.desk().menu_leaves(), "{tag}: it flows back after a choice");
        // On its way out it is in nobody's way: another menu opens at once.
        w.right_press(row);
        w.frames(6);
        w.save(&format!("menu-5-{tag}-again"));
        w.wait().await;
        assert!(w.desk().v.menu.is_some() && !w.desk().menu_leaves() && w.desk().v.menu_anchor.is_none(), "{tag}: a second menu");
        assert_eq!(queued(&mut w), before + 1, "{tag}: one press adds one song");
        w.tap(Key::Escape);
        w.wait().await;
        assert!(w.desk().v.menu.is_none() && w.desk().v.menu_exit.is_none(), "{tag}: nothing is left");
    }
}
/// The editor of a transition next to the page, over it in a small window, and expanded.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn mix_editor_in_glass() {
    let mut w = Walk::playing(WIDE).await;
    w.desk().extra.mixes.remove("spotify:playlist:m_road");
    w.go(list("m_road")).await;
    w.click("Mix");
    w.wait().await;
    let chip = w.top("Transition: Auto");
    w.press(chip);
    w.frames(6);
    w.save("mixglass-0-opens");
    w.wait().await;
    w.save("mixglass-1-docked");
    w.click("Expand to fullscreen");
    for n in 0..3 {
        w.frames(5);
        w.save(&format!("mixglass-2-expands-{n}"));
    }
    w.wait().await;
    w.save("mixglass-3-full");
    assert!(w.find("Home").is_none() && w.find("Library width").is_none(), "nothing under it can be reached");
    w.click("EQ");
    w.wait().await;
    w.save("mixglass-4-menu");
    w.click("End bass swap");
    w.wait().await;
    let draft = w.desk().mixer.editor.as_ref().and_then(|e| e.draft).expect("a custom draft");
    assert_eq!(draft.eq, EqBlend::BassSwapAtEnd);
    w.click("Try out");
    w.wait().await;
    w.save("mixglass-5-effects");
    w.tap(Key::Escape);
    w.wait().await;
    assert!(w.desk().mixer.editor.as_ref().is_some_and(|e| !e.expanded));
    w.save("mixglass-6-docked-effects");
    // The mark of the song opens the big player, which waits for an answer first.
    w.desk().expand_player();
    w.wait().await;
    assert!(!w.desk().v.expanded && w.desk().mixer.confirm.is_some());
    w.click("Discard");
    w.wait().await;
    assert!(w.desk().v.expanded && w.desk().mixer.editor.is_none());
    w.save("mixglass-7-player");
    w.tap(Key::Escape);
    w.wait().await;
    // A press outside asks nothing when nothing was changed.
    let chip = w.top("Transition: Auto");
    w.press(chip);
    w.wait().await;
    w.click("Queue");
    w.wait().await;
    assert!(w.desk().v.pane == Pane::Queue && w.desk().mixer.editor.is_none());
    w.save("mixglass-8-queue");
    w.desk().extra.mix_effects = false;
    w.desk().extra.mixes.remove("spotify:playlist:m_road");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn mix_editor_visuals() {
    let mut w = Walk::new(WIDE).await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.desk().extra.mixes.remove("spotify:playlist:m_road");
    w.desk().extra.mix_effects = false;
    w.go(list("m_road")).await;
    w.click("Mix");
    w.wait().await;
    w.save("mixui-0-list");
    let chip = w.top("Transition: Auto");
    w.press(chip);
    w.wait().await;
    w.save("mixui-1-panel");
    w.click("Expand to fullscreen");
    w.wait().await;
    w.save("mixui-2-full");
    // A dropdown opens its menu and selecting a style makes the draft custom.
    w.click("EQ");
    w.wait().await;
    w.save("mixui-2-menu");
    w.click("End bass swap");
    w.wait().await;
    let draft = w.desk().mixer.editor.as_ref().and_then(|e| e.draft).expect("a custom draft");
    assert_eq!(draft.eq, EqBlend::BassSwapAtEnd);
    w.click("Undo");
    w.wait().await;
    assert_eq!(w.desk().mixer.editor.as_ref().and_then(|e| e.draft), None);
    w.click("Redo");
    w.wait().await;
    assert_eq!(w.desk().mixer.editor.as_ref().unwrap().draft, Some(draft));
    w.click("Rise");
    w.wait().await;
    let draft = w.desk().mixer.editor.as_ref().and_then(|e| e.draft).expect("a preset draft");
    assert_eq!((draft.volume, draft.eq, draft.filter), (VolumeBlend::Overlap, EqBlend::BassSwap, FilterBlend::None));
    w.click("Save");
    w.wait().await;
    let stored = w.desk().extra.mixes.get("spotify:playlist:m_road").and_then(|m| m.pairs.values().next().copied());
    assert_eq!(stored.and_then(|t| t.preset), Some(rustify_core::mix::Preset::Rise));
    // No transition disables the controls and is kept when saved.
    w.click("No transition");
    w.wait().await;
    assert_eq!(w.desk().mixer.editor.as_ref().and_then(|e| e.draft).and_then(|t| t.preset), Some(rustify_core::mix::Preset::NoTransition));
    w.click("Auto");
    w.wait().await;
    assert_eq!(w.desk().mixer.editor.as_ref().and_then(|e| e.draft), None);
    // Try out reveals the two new effect rows and remembers the choice.
    w.click("Try out");
    w.wait().await;
    assert!(w.desk().extra.mix_effects && w.find("Effects").is_some() && w.find("Looping").is_some());
    w.click("Effects");
    w.wait().await;
    w.click("Echo ½ cut end");
    w.wait().await;
    w.click("Looping");
    w.wait().await;
    w.click("2 beat loop");
    w.wait().await;
    let custom = w.desk().mixer.editor.as_ref().unwrap().draft.unwrap();
    assert_eq!(custom.effect, rustify_core::mix::FxStyle::EchoHalfCutEnd);
    assert_eq!(custom.looping, rustify_core::mix::LoopStyle::TwoBeat);
    w.click("Wave");
    w.wait().await;
    w.click("Custom");
    w.wait().await;
    assert_eq!(w.desk().mixer.editor.as_ref().unwrap().draft, Some(custom));
    w.save("mixui-3-tryout");
    w.tap(Key::Escape);
    w.wait().await;
    assert!(w.desk().mixer.editor.as_ref().is_some_and(|e| !e.expanded), "Escape leaves full screen first");
    w.tap(Key::Escape);
    w.wait().await;
    w.save("mixui-4-discard");
    w.click("Keep editing");
    w.wait().await;
    assert_eq!(w.desk().mixer.editor.as_ref().unwrap().draft, Some(custom));
    w.desk().mixer.editor.as_mut().unwrap().preset_offset = 9999.;
    w.wait().await;
    w.click("No transition");
    w.wait().await;
    assert!(w.find("Play transition preview").is_none() && w.find("Stop transition preview").is_none());
    w.tap(Key::Escape);
    w.wait().await;
    w.click("Discard");
    w.wait().await;
    assert!(w.desk().mixer.editor.is_none());
    assert_eq!(w.desk().extra.mixes["spotify:playlist:m_road"].pairs.values().next().copied(), stored);
    w.press(w.top("Transition: Rise"));
    w.wait().await;
    w.click("Auto");
    w.wait().await;
    w.app.0.set_skin(&mut w.host.ctx, Skin::Glass);
    w.wait().await;
    assert!(css::spotify() && w.desk().mixer.editor.is_some());
    w.click("Discard");
    w.wait().await;
    assert!(!css::spotify() && w.desk().mixer.editor.is_none());
    assert_eq!(w.desk().extra.mixes["spotify:playlist:m_road"].pairs.values().next().copied(), stored);
    w.app.0.set_skin(&mut w.host.ctx, Skin::Spotify);
    w.desk().extra.mix_effects = false;
    w.desk().extra.mixes.remove("spotify:playlist:m_road");
}
/// A phone in both versions: the tabs, the song above them, and the big player and the panels
/// over the whole screen. Back closes those before it leaves a page.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn phone() {
    let mut w = Walk::scaled((824, 1784), 2.).await;
    // The fonts of the app: the heavy titles of the Spotify version are not in every system font.
    crate::add_fonts(&mut w.host.ctx);
    // A release newer than this build would lie over everything.
    w.desk().updater = Default::default();
    play_sound(&mut w, "water").await;
    for (skin, tag) in [(Skin::Glass, "glass"), (Skin::Spotify, "sp")] {
        w.app.0.set_skin(&mut w.host.ctx, skin);
        let library = if skin == Skin::Spotify { "Your Library" } else { "Library" };
        for (name, route) in [
            ("01-home", Route::home()),
            ("02-playlist", list("m_road")),
            ("03-album", Route::item("spotify:album:water")),
            ("04-artist", Route::item("spotify:artist:juno")),
            ("05-library", Route::library()),
            ("06-search", Route::Search("ода".into())),
            ("07-browse", Route::Search(String::new())),
            ("08-stats", Route::Stats),
            ("09-settings", Route::Settings),
        ] {
            w.go(route).await;
            w.save(&format!("phone-{tag}-{name}"));
            // What is above and below the page is all on the screen, and every button has a name.
            let s = w.host.ctx.screen;
            for label in ["Home", "Search", library, "Expand player", "Profile and settings"] {
                let n = w.node(label).unwrap_or_else(|| panic!("{tag} {name}: no {label:?}"));
                assert!(n.rect.left() >= s.left() - 0.5 && n.rect.right() <= s.right() + 0.5, "{tag} {name}: {n:?}");
            }
            let nameless: Vec<_> = w.host.ctx.access_nodes().iter().filter(|n| n.role == Role::Button && n.label.is_empty()).map(|n| n.rect).collect();
            assert!(nameless.is_empty(), "{tag} {name}: {nameless:?}");
        }
        // The tabs lead to their pages, and Back comes back from them.
        w.go(Route::home()).await;
        w.click(library);
        w.wait().await;
        assert_eq!(w.desk().route, Route::library(), "{tag}");
        w.click("Search");
        w.wait().await;
        assert!(matches!(w.desk().route, Route::Search(_)), "{tag}");
        w.save(&format!("phone-{tag}-10-search-tab"));
        // The first press closes the recent searches below the field.
        w.events(&[E::Back]);
        w.wait().await;
        assert!(!w.desk().v.search_history_open && matches!(w.desk().route, Route::Search(_)), "{tag}");
        w.events(&[E::Back]);
        w.wait().await;
        assert_eq!(w.desk().route, Route::library(), "{tag}");
        // The song opens the big player, and Back closes what lies over it one at a time.
        w.click("Expand player");
        w.wait().await;
        assert!(w.desk().v.expanded, "{tag}");
        assert!(w.node("Home").is_none(), "{tag}: the tabs are under the player");
        w.save(&format!("phone-{tag}-11-player"));
        w.click("Queue");
        w.wait().await;
        assert_eq!(w.desk().v.pane, Pane::Queue, "{tag}");
        w.save(&format!("phone-{tag}-12-queue"));
        w.events(&[E::Back]);
        w.wait().await;
        assert!(w.desk().v.pane == Pane::None && w.desk().v.expanded, "{tag}");
        w.click("Lyrics");
        w.wait().await;
        w.save(&format!("phone-{tag}-13-player-lyrics"));
        w.desk().show_mode(0);
        w.events(&[E::Back]);
        w.wait().await;
        assert!(!w.desk().v.expanded, "{tag}");
        assert_eq!(w.desk().route, Route::library(), "{tag}: Back closed the player and stayed");
        w.desk().v.pane = Pane::Lyrics;
        w.wait().await;
        w.save(&format!("phone-{tag}-14-lyrics"));
        w.desk().v.pane = Pane::Connect;
        w.wait().await;
        w.save(&format!("phone-{tag}-15-devices"));
        w.events(&[E::Back]);
        w.wait().await;
        assert_eq!(w.desk().v.pane, Pane::None, "{tag}");
        // A long press on the song opens its menu, which Back closes.
        let song = w.find("Expand player").expect("the song");
        w.right_press(song);
        // A finger leaves no pointer over the menu, which would open what it rests on.
        w.at(vec2(200., 1.));
        w.wait().await;
        assert!(w.desk().v.menu.is_some(), "{tag}");
        w.save(&format!("phone-{tag}-16-song-menu"));
        w.events(&[E::Back]);
        w.wait().await;
        assert!(w.desk().v.menu.is_none(), "{tag}");
        assert_eq!(w.desk().route, Route::library(), "{tag}");
    }
}
