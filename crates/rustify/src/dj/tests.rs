use super::thread::Who;
use super::*;

#[test]
fn cancel_ends_the_thinking_and_keeps_the_draft() {
    let mut panel = PanelState { draft: "Next request".into(), applying: Some((1, None)), ..Default::default() };
    panel.thread.ask(1., "Morning jazz", None, Some(false));
    panel.last_tick = 2.5;
    assert!(panel.waiting());
    panel.cancel();
    assert!(!panel.busy() && panel.thread.thinking.is_none());
    assert_eq!(panel.draft, "Next request");
    let last = panel.thread.list.last().unwrap();
    assert!(last.who == Who::Note && last.at == 2.5);
    panel.cancel();
    assert_eq!(panel.thread.list.len(), 2, "with nothing to cancel nothing is said");
}

#[cfg(feature = "lab")]
mod frames {
    use super::*;
    use rust_glass::{headless::Headless, input::Event as E};

    /// The panel above a page, with its button in a bar as the player has it.
    struct Demo(Desk, ImageId, Rect);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.1, 0x8056fa);
            let bar = self.2;
            region(ctx, "bar", bar, |ui| {
                ui.painter().fill(bar, 20., Color::white(0.06));
                for n in 0..9 {
                    let a = rect(20. + 58. * n as f32, 40., 46., 300.);
                    ui.painter().fill(a, 6., Color::from_hsv(n as f32 / 9., 0.6, 0.55))
                }
                self.0.dj_button(ui, Rect::from_center_size(bar.center(), Vec2::splat(36.)))
            });
            self.0.dj_panel(ctx);
        }
    }
    struct Shot {
        host: Headless,
        app: Demo,
        size: (u32, u32),
        tag: String,
        out: PathBuf,
    }
    impl Shot {
        async fn new(tag: &str, skin: Skin, (w, h): (u32, u32), scale: f32) -> Self {
            assert!(crate::lab::fixture::active());
            std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
            let out = PathBuf::from(std::env::var_os("LAB_OUT").unwrap());
            std::fs::create_dir_all(&out).unwrap();
            css::set_skin(skin);
            let size = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
            let mut host = Headless::new(size.0, size.1, scale).unwrap();
            host.ctx.theme.dark = true;
            host.ctx.set_accessibility(true);
            Look::of(skin, &Default::default()).apply(&mut host.ctx);
            let mut desk = Desk::new(AuthSession::from_default().await.unwrap());
            desk.dj_access = Some(true);
            let glow = glow(&mut host.ctx);
            let bar = rect(12., h as f32 - 76., w as f32 - 24., 64.);
            desk.v.floating[0] = bar;
            Self { host, app: Demo(desk, glow, bar), size, tag: tag.into(), out }
        }
        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                self.host.step(&mut self.app, 1. / 60., &[]);
            }
        }
        fn save(&mut self, name: &str) {
            let frame = image::RgbaImage::from_raw(self.size.0, self.size.1, self.host.pixels()).unwrap();
            frame.save(self.out.join(format!("dj-{}-{name}.png", self.tag))).unwrap()
        }
        fn node(&self, label: &str) -> Rect {
            let nodes = self.host.ctx.access_nodes();
            nodes.iter().find(|n| n.label == label).unwrap_or_else(|| panic!("no {label:?}")).rect
        }
        fn press(&mut self, p: Vec2) {
            for e in [E::PointerMoved(p), E::PointerDown, E::PointerUp] {
                self.host.step(&mut self.app, 1. / 60., &[e]);
            }
        }
        /// A request that is never answered takes the place of the one to the fixture.
        fn wait(&mut self) {
            let (_tx, rx) = mpsc::channel();
            std::mem::forget(_tx);
            let revision = self.app.0.audio.context_revision;
            self.app.0.dj.job = Some(Job { rx, append: false, revision, task: tokio::spawn(std::future::pending()) })
        }
        fn answer(&mut self, text: &str) {
            self.app.0.dj.job = None;
            self.app.0.dj.thread.answer(self.host.ctx.time, text)
        }
    }

    const SONG: &str = "Let’s get moving. First up, a track you used to play on repeat. Then I’ve got a few new releases with that same pulsing bass and a slower finish for the way home.";

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn talk_frames() {
        for (tag, skin, size, scale) in [
            ("glass", Skin::Glass, (520, 640), 1.5),
            ("spotify", Skin::Spotify, (520, 640), 1.5),
            ("low", Skin::Glass, (360, 540), 1.),
        ] {
            let mut s = Shot::new(tag, skin, size, scale).await;
            s.frames(3);
            s.save("closed");
            let button = s.node("Spotify DJ").center();
            s.press(button);
            assert!(s.app.0.dj.open);
            for n in 0..6 {
                s.frames(4);
                s.save(&format!("open-{n}"));
            }
            s.frames(60);
            s.save("hello");
            let before = s.app.0.dj.bounds;
            assert!(before.bottom() <= s.app.2.top() && before.top() >= 13., "{tag}: {before:?}");

            // Written, sent, and on its way from the field to the talk.
            let field = s.node("Ask DJ for music…").center();
            s.press(field);
            s.frames(20);
            s.host.step(&mut s.app, 1. / 60., &[E::Text("Late night synthwave".into())]);
            for n in 0..3 {
                s.frames(4);
                s.save(&format!("typed-{n}"));
            }
            s.frames(20);
            let send = s.node("Send request").center();
            s.press(send);
            assert!(s.app.0.dj.waiting() && s.app.0.dj.draft.is_empty());
            s.wait();
            s.host.step(&mut s.app, 0., &[E::PointerMoved(vec2(4., 4.))]);
            for n in 0..10 {
                s.frames(3);
                s.save(&format!("sent-{n}"));
            }
            assert!(s.host.ctx.access_nodes().iter().any(|n| n.label == "Cancel request"));
            for n in 0..16 {
                s.frames(9);
                s.save(&format!("thinks-{n:02}"));
            }
            assert!(s.app.0.dj.editing, "{tag}: the next request can be written at once");
            s.answer("Your set is ready.");
            for n in 0..6 {
                s.frames(7);
                s.save(&format!("answer-{n}"));
            }
            s.answer(SONG);
            for n in 0..5 {
                s.frames(12);
                s.save(&format!("song-{n}"));
            }
            s.frames(120);
            s.save("song");
            let after = s.app.0.dj.bounds;
            assert!(after.bottom() == before.bottom() && after.top() >= 13., "{tag}: {after:?}");

            // An idea goes the same way, and is stopped on the way.
            let idea = s.node("Let DJ pick").center();
            s.press(idea);
            assert!(s.app.0.dj.waiting());
            s.wait();
            for n in 0..6 {
                s.frames(4);
                s.save(&format!("idea-{n}"));
            }
            s.frames(30);
            let stop = s.node("Cancel request").center();
            s.press(stop);
            assert!(!s.app.0.dj.waiting() && s.app.0.dj.job.is_none());
            for n in 0..4 {
                s.frames(6);
                s.save(&format!("stop-{n}"));
            }
            s.frames(60);
            assert!(s.host.ctx.access_nodes().iter().any(|n| n.label == "Request canceled."));

            // The line of ideas goes to its end and back.
            let more = s.node("More requests").center();
            for n in 0..3 {
                s.press(more);
                s.frames(40);
                s.save(&format!("ideas-{n}"));
            }
            s.press(button);
            assert!(!s.app.0.dj.open);
            for n in 0..4 {
                s.frames(4);
                s.save(&format!("close-{n}"));
            }
            s.frames(60);
        }
        css::set_skin(Skin::Glass);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn talk_without_motion_and_in_other_languages() {
        let mut s = Shot::new("still", Skin::Glass, (520, 640), 1.).await;
        s.host.ctx.theme.reduce_motion = true;
        s.app.0.extra.reduce = true;
        s.app.0.open_dj();
        s.frames(2);
        assert!(s.app.0.dj.bounds.width() >= 400., "it is there at once");
        s.app.0.dj.thread.ask(s.host.ctx.time, "Late night synthwave", None, Some(false));
        s.wait();
        s.frames(40);
        s.save("thinks");
        let row = s.node("Thinking…");
        let still = s.host.pixels();
        s.frames(30);
        let later = s.host.pixels();
        for y in row.top() as u32..row.bottom() as u32 {
            let line = |x: f32| ((y * s.size.0 + x as u32) * 4) as usize;
            let range = line(row.left())..line(row.right());
            assert!(still[range.clone()] == later[range], "the ring and the words stand still");
        }
        s.app.0.dj.job = None;
        s.press(s.app.0.dj.anchor.center());
        s.frames(1);
        assert_eq!(s.host.ctx.get::<Spring>(Id::new("dj-chat").with("split")).value, 0.);

        for language in i18n::Language::ALL {
            let mut s = Shot::new(&format!("{language:?}"), Skin::Glass, (440, 600), 1.).await;
            i18n::set(language);
            s.app.0.open_dj();
            s.frames(90);
            s.save("hello");
            let now = s.host.ctx.time;
            s.app.0.dj.thread.ask(now, tr(SUGGESTIONS[0]), None, Some(false));
            s.wait();
            s.frames(200);
            s.save("thinks");
            s.answer(tr("Your set is ready."));
            s.frames(90);
            s.save("answer");
        }
        i18n::set(i18n::Language::English);
    }
}
