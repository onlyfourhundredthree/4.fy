//! Both versions of the interface on every kind of window, as PNGs in `LAB_OUT`.
//!
//! Nothing is played: the song in the player is put there. Two runs over the same code give the
//! same pictures, so those of the version that a change should leave alone can be compared byte by
//! byte. `LOOKS` names what is drawn, such as `glass-phone,theme`, and `LOOKS_PLAIN` draws the glass
//! as the slowest GPUs do. `LOOKS_STILL` reduces motion, and `LOOKS_THEME` puts on a theme from the
//! gallery of the fixture or from the themes folder below `LOCALAPPDATA`.
use super::*;
use rust_glass::{headless::Headless, input::Event as E};
use rustify_player::{UpcomingItem, UpcomingSource};

struct Demo(Desk, ImageId, Arc<PlayerState>, bool);
impl App for Demo {
    fn zoom(&self) -> f32 {
        1.
    }
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        self.0.tick(ctx);
        (self.0.audio, self.0.v.bar_old) = (self.2.clone(), None);
        if self.3 {
            ctx.quality = rust_glass::Quality::Plain
        }
        self.0.shell(ctx, self.1);
        // As in the window, where its controls share the line on top with the page.
        if !phone::on() && !self.0.v.fullscreen {
            chrome::strip(ctx, false, true);
        }
    }
}
struct First(ImageId, bool);
impl App for First {
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        if self.1 {
            ctx.quality = rust_glass::Quality::Plain
        }
        background(ctx, self.0, DUSK);
        skin::choose(ctx);
    }
}

/// The second song of an album, stopped in the middle, and what follows it.
fn song() -> PlayerState {
    let all = fixture::all_tracks();
    PlayerState {
        now_playing: Some(all[1].clone()),
        context_uri: "spotify:album:water".into(),
        context_label: "Long Way Down to Water".into(),
        context_len: 10,
        context_index: 1,
        paused: true,
        position_ms: 74_000,
        duration_ms: all[1].duration_ms,
        volume: 0.6,
        shuffle: true,
        format_label: "FLAC 16-bit".into(),
        stream_format: Some(16),
        upcoming: Arc::new((2..12).map(|i| UpcomingItem { source: UpcomingSource::Context(i), track: all[i * 3].clone() }).collect()),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
async fn looks() {
    assert!(fixture::active(), "set RUSTIFY_FIXTURE, or this test would sign in for real");
    std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
    let out = PathBuf::from(std::env::var_os("LAB_OUT").expect("LAB_OUT names a folder"));
    std::fs::create_dir_all(&out).unwrap();
    let only = std::env::var("LOOKS").unwrap_or_default();
    let wanted = |name: &str| only.is_empty() || only.split(',').any(|o| o.split('+').all(|o| name.contains(o)));
    let (plain, theme) = (std::env::var_os("LOOKS_PLAIN").is_some(), std::env::var("LOOKS_THEME").ok());
    i18n::set(i18n::Language::Turkish);
    for (tag, skin) in [("glass", Skin::Glass), ("island", Skin::Island), ("spotify", Skin::Spotify)] {
        for (size, w, h, ppp) in [("desk", 1440, 900, 1.), ("small", 760, 560, 1.), ("wide", 1904, 1026, 1.), ("phone", 720, 1600, 2.)] {
            let name = |s: &str| format!("{tag}-{size}-{s}");
            let screens = [
                "first", "home", "list", "listdown", "album", "artist", "search", "browse", "library", "community", "stage", "lyrics", "stagelist", "queue", "played", "sidelyrics", "narrowpanel", "devices", "output", "details", "reopened", "themes", "themesdown", "thememenu", "themename", "theme",
                "settings", "settings-sound", "settings-look", "settings-accounts", "settings-keys", "settings-about", "settings-search", "menu", "under", "weekly", "week", "more", "pace", "find", "findnone", "check", "checkbad", "checking",
            ];
            if !screens.iter().any(|s| wanted(&name(s))) {
                continue;
            }
            let mut host = Headless::new(w, h, ppp).expect("a GPU");
            host.ctx.theme.dark = true;
            host.ctx.theme.accent = ACCENT;
            host.ctx.theme.body_size = 15.;
            add_fonts(&mut host.ctx);
            css::set_skin(skin);
            Look::of(skin, &Default::default()).apply(&mut host.ctx);
            css::apply_to_context(&mut host.ctx, ACCENT);
            let glow = glow(&mut host.ctx);
            let save = |host: &Headless, name: &str| image::RgbaImage::from_raw(w, h, host.pixels()).expect("a full frame").save(out.join(format!("{name}.png"))).expect("a writable folder");
            if wanted(&name("first")) {
                host.settle(&mut First(glow, plain), 1.);
                save(&host, &name("first"))
            }
            let mut desk = Desk::new(AuthSession::from_default().await.expect("fixture session"));
            desk.extra.skin = Some(skin);
            desk.extra.reduce = std::env::var_os("LOOKS_STILL").is_some();
            desk.look = Look::of(skin, &Default::default());
            desk.extra.language = Some(i18n::Language::Turkish);
            i18n::set(i18n::Language::Turkish);
            (desk.updater, desk.news, desk.v.restore) = (Default::default(), None, None);
            let mut app = Demo(desk, glow, Arc::new(song()), plain);
            // Until pages and covers have arrived and motion has settled.
            let settle = |host: &mut Headless, app: &mut Demo| {
                let start = Instant::now();
                loop {
                    for _ in 0..3 {
                        host.step(app, 1. / 60., &[]);
                    }
                    std::thread::sleep(Duration::from_millis(15));
                    if start.elapsed().as_millis() > 500 && app.0.loading.is_empty() && app.0.art.idle() {
                        break;
                    }
                    assert!(start.elapsed().as_secs() < 25, "still loading: {:?}", app.0.loading.keys());
                }
                host.settle(app, 2.5)
            };
            settle(&mut host, &mut app);
            if let Some(id) = &theme {
                app.0.go(Route::Themes);
                settle(&mut host, &mut app);
                app.0.use_theme_named(&mut host.ctx, id);
            }
            for s in screens.into_iter().skip(1).filter(|s| wanted(&name(s))) {
                app.0.extra.side_width = 0.;
                let v = &mut app.0.v;
                (v.expanded, v.pane, v.queue_tab, v.menu, v.stage.mode) = (false, Pane::None, 0, None, 0);
                let mut scroll = 0.;
                let route = match s {
                    "list" | "find" | "findnone" => Route::item("spotify:playlist:m_road"),
                    "listdown" => {
                        scroll = 520.;
                        Route::item("spotify:playlist:m_road")
                    }
                    "album" => Route::item("spotify:album:arcade"),
                    "weekly" => Route::item("spotify:playlist:37i9dQZEVXcFixture"),
                    "week" => Route::item("fourify:weekly:37i9dQZEVXcFixture:2026-12-21"),
                    "artist" => Route::item("spotify:artist:vera"),
                    "search" => Route::Search("vera".into()),
                    "browse" => Route::Search(String::new()),
                    "library" => Route::library(),
                    "community" => {
                        community::put(Some(community::demo()), false);
                        app.0.v.stats.tab = insights::Tab::Community;
                        Route::Stats
                    }
                    "themes" | "thememenu" | "themename" => Route::Themes,
                    "themesdown" => {
                        scroll = 700.;
                        Route::Themes
                    }
                    "theme" => Route::Theme(themes::official(skin).into()),
                    _ if s.starts_with("settings") => {
                        use settings::Tab;
                        app.0.v.settings_query = if s == "settings-search" { "kalite" } else { "" }.into();
                        app.0.v.settings_tab = match s {
                            "settings-sound" => Tab::Sound,
                            "settings-look" => Tab::Appearance,
                            "settings-accounts" => Tab::Accounts,
                            "settings-keys" => Tab::Keyboard,
                            "settings-about" => Tab::About,
                            _ => Tab::General,
                        };
                        Route::Settings
                    }
                    "check" | "checkbad" | "checking" => {
                        use check::{tests::report, Check};
                        use rustify_core::reach::Reason;
                        (app.0.v.settings_tab, app.0.v.settings_query) = Default::default();
                        app.0.v.check = match s {
                            "check" => Check::Done(report(&[("spclient.wg.spotify.com", Reason::Filtered)])),
                            "checkbad" => Check::Done(report(&[("clienttoken.spotify.com", Reason::Silent), ("i.scdn.co", Reason::Sunk)])),
                            _ => Check::Running(true),
                        };
                        Route::Settings
                    }
                    _ => Route::home(),
                };
                app.0.go(route);
                match s {
                    "stage" | "lyrics" | "stagelist" => {
                        app.0.v.expanded = true;
                        app.0.v.stage.mode = ["stage", "lyrics", "stagelist"].iter().position(|n| *n == s).unwrap()
                    }
                    // On a phone the menu is in the big player.
                    "more" | "pace" => app.0.v.expanded = size == "phone",
                    "find" => app.0.find_words("spotify:playlist:m_road", "an"),
                    "findnone" => app.0.find_words("spotify:playlist:m_road", "zzz"),
                    "queue" => app.0.v.pane = Pane::Queue,
                    "played" => (app.0.v.pane, app.0.v.queue_tab) = (Pane::Queue, 1),
                    "sidelyrics" => app.0.v.pane = Pane::Lyrics,
                    "narrowpanel" => (app.0.v.pane, app.0.extra.side_width) = (Pane::Queue, 1.),
                    "devices" => app.0.v.pane = Pane::Connect,
                    "output" => app.0.v.pane = Pane::AudioOutput,
                    "details" => app.0.v.pane = Pane::Details,
                    // As after a start, when this is what was open the last time.
                    "reopened" => {
                        app.0.v.past.clear();
                        app.0.extra.left = Left { page: Some(Route::item("spotify:playlist:m_road")), pane: Pane::Lyrics, ..Default::default() };
                        app.0.open_as_left()
                    }
                    _ => (),
                }
                settle(&mut host, &mut app);
                let mid = vec2(w as f32, h as f32) / ppp * 0.5;
                host.step(&mut app, 1. / 60., &[E::PointerMoved(mid)]);
                // Back to the beginning, since a page remembers where it was.
                host.step(&mut app, 1. / 60., &[E::Scroll(vec2(0., 50_000.))]);
                host.settle(&mut app, 1.);
                if scroll > 0. {
                    host.step(&mut app, 1. / 60., &[E::Scroll(vec2(0., -scroll))]);
                }
                match s {
                    "more" | "pace" => {
                        app.0.v.more_pace = s == "pace";
                        host.ctx.set_popup(Desk::more_id(), true)
                    }
                    "menu" => host.step(&mut app, 1. / 60., &[E::SecondaryDown]),
                    // The page scrolls there by itself.
                    "check" | "checkbad" | "checking" => app.0.v.check_new = true,
                    // Of a theme that the folder below `LOCALAPPDATA` may have.
                    "thememenu" => app.0.popup(&mut host.ctx, menus::Menu::ThemeFile("my-colors".into())),
                    "themename" => app.0.popup(&mut host.ctx, menus::Menu::ThemeName(themes::Naming::Colors, tr("My colors").into())),
                    _ => (),
                }
                // The pointer rests on the player, where the island grows.
                let away = if s == "under" { E::PointerMoved(vec2(w as f32 / ppp * 0.5 - 90., h as f32 / ppp - 40.)) } else { E::PointerLeft };
                host.step(&mut app, 1. / 60., &[away]);
                settle(&mut host, &mut app);
                save(&host, &name(s));
                host.ctx.set_popup(Desk::more_id(), false)
            }
        }
    }
    i18n::set(i18n::Language::English)
}
