//! The concerts to come on an artist's page, under "On tour" as on Spotify's own page. Fourify has
//! no page of a concert, so a press opens Spotify's on the web.
use super::*;
use rust_glass::context::HostCommand;
use rustify_core::catalog::Concert;

/// So many concerts are shown. All of them are a press away on Spotify's page.
const SHOWN: usize = 5;
const ROW: f32 = 64.;
const TILE: f32 = 52.;

impl Desk {
    pub fn concerts(&mut self, ui: &mut Ui, a: &ArtistPage) {
        if a.concerts.is_empty() {
            return;
        }
        ui.space(24.);
        section_title(ui, tr("On tour"));
        ui.space(6.);
        for c in a.concerts.iter().take(SHOWN) {
            if let Some(url) = concert_row(ui, c, &a.name) {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(url))
            }
        }
        let id = a.uri.strip_prefix("spotify:artist:").filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric()));
        if let Some(id) = id.filter(|_| a.concerts_total as usize > SHOWN.min(a.concerts.len())) {
            ui.space(10.);
            let label = tf("Show all upcoming concerts ({count})", &[("count", &format_count(a.concerts_total))]);
            let line = row(ui, 22.);
            if link_text_ex(ui, ("concerts-all", id), line, &label, 14., Weight::Bold, MUTED).0 {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(format!("https://open.spotify.com/artist/{id}/concerts")))
            }
        }
    }
}

/// One concert: its day on a tile, its city, then what it is and where. The link of its page when
/// it is pressed.
fn concert_row(ui: &mut Ui, c: &Concert, artist: &str) -> Option<String> {
    let a = row(ui, ROW);
    let day = c.day();
    let place = if c.city.is_empty() { c.title.as_str() } else { c.city.as_str() };
    let when = day.map(|d| {
        let weekday = tr(stats::WEEKDAYS[d.weekday as usize % 7]);
        match d.time {
            Some((h, m)) => format!("{weekday} {h:02}:{m:02}"),
            None => weekday.to_owned(),
        }
    });
    // The artist's name says nothing on the artist's page; a festival's does.
    let what = Some(c.title.as_str()).filter(|t| !t.is_empty() && *t != artist && *t != place).map(str::to_owned);
    let venue = Some(c.venue.clone()).filter(|v| !v.is_empty());
    let detail = [what, when, venue].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let date = day.map(|d| format!("{} {}", d.day, stats::month(i64::from(d.month)))).unwrap_or_default();
    let label = [place, date.as_str(), detail.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    let (r, t) = hit(ui, ("concert", &c.uri), a, &label);
    if t > 0.01 {
        ui.painter().fill(a, 8., Color::white(0.07 * t))
    }
    let tile = sub(a, 6., (ROW - TILE) / 2., TILE, TILE);
    ui.painter().fill(tile, 8., Color::white(0.08));
    if let Some(d) = day {
        center(ui, sub(tile, 0., 6., TILE, 16.), &stats::short_month(i64::from(d.month)), 12., Weight::Medium, MUTED);
        center(ui, sub(tile, 0., 22., TILE, 24.), &d.day.to_string(), 20., Weight::Bold, WHITE);
    }
    let x = TILE + 20.;
    let w = (a.width() - x - 8.).max(40.);
    text(ui, sub(a, x, 11., w, 22.), place, 15., Weight::Bold, WHITE);
    text(ui, sub(a, x, 33., w, 20.), &detail, 13., Weight::Regular, MUTED);
    if r.clicked() {
        c.link()
    } else {
        None
    }
}

#[cfg(all(test, feature = "lab"))]
mod frames {
    use super::*;
    use rust_glass::headless::Headless;

    struct Demo(Desk, ImageId, ArtistPage);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.1, 0x3a5f8f);
            let a = self.2.clone();
            region(ctx, "page", rect(24., 16., ctx.screen.width() - 48., ctx.screen.height() - 32.), |ui| self.0.concerts(ui, &a));
        }
    }

    /// The concerts of an artist on tour, and of a festival without a venue.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn concert_frames() {
        assert!(crate::lab::fixture::active());
        std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
        let out = PathBuf::from(std::env::var_os("LAB_OUT").unwrap());
        let concert = |n: u32, city: &str, venue: &str, title: &str, start: &str| Concert {
            uri: format!("spotify:concert:c{n}"),
            title: title.into(),
            city: city.into(),
            venue: venue.into(),
            start: start.into(),
            festival: venue.is_empty(),
        };
        let artist = ArtistPage {
            uri: "spotify:artist:a1".into(),
            name: "Night Band".into(),
            concerts: vec![
                concert(1, "Las Vegas", "Sphere", "Night Band", "2027-01-28T20:30-08:00"),
                concert(2, "İstanbul", "Volkswagen Arena", "Night Band", "2027-02-06T21:00+03:00"),
                concert(3, "Werchter", "", "Rock Werchter 2027", "2027-07-03"),
                concert(4, "A city with a name much too long to fit in one line of this page", "A venue as long", "Night Band", "2027-08-14T19:00+02:00"),
                concert(5, "Oslo", "Spektrum", "Night Band", "2027-09-01T20:00+02:00"),
                concert(6, "Bergen", "Grieghallen", "Night Band", "2027-09-03T20:00+02:00"),
            ],
            concerts_total: 22,
            ..Default::default()
        };
        for (tag, skin, lang) in [("glass-en", Skin::Glass, Language::English), ("spotify-tr", Skin::Spotify, Language::Turkish)] {
            css::set_skin(skin);
            i18n::set(lang);
            let (w, h) = (620u32, 560u32);
            let mut host = Headless::new(w, h, 1.).unwrap();
            host.ctx.theme.dark = true;
            Look::of(skin, &Default::default()).apply(&mut host.ctx);
            let desk = Desk::new(AuthSession::from_default().await.unwrap());
            let g = glow(&mut host.ctx);
            let mut app = Demo(desk, g, artist.clone());
            for _ in 0..20 {
                host.step(&mut app, 1. / 60., &[]);
            }
            let frame = image::RgbaImage::from_raw(w, h, host.pixels()).unwrap();
            frame.save(out.join(format!("concerts-{tag}.png"))).unwrap();
        }
    }
}
