//! The Community tab of the Stats page: how many people use Fourify now, and which artists they
//! listen to. Everyone sees the same counts, which the site makes of what each Fourify tells it
//! ([`crate::pulse`]); who it is, nobody can see.
use super::*;
use insights::{bar_line, PART};
use serde::Deserialize;
use std::sync::Mutex;

const SERVER: &str = "https://jam.4cord.com/api/pulse";
/// The counts are asked for again after this while they are on show. The site keeps them as long.
const EVERY: Duration = Duration::from_secs(60);
/// Lines of the list of artists.
const TOP: usize = 20;

/// The counts, as the site gives them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Crowd {
    /// Those that have Fourify open, and those of them that listen to music.
    pub open: u64,
    pub playing: u64,
    /// Those that had it open today, and in the last 7 and 30 days.
    pub today: u64,
    pub week: u64,
    pub month: u64,
    pub artists: Vec<Artist>,
    /// On what those of the last 30 days had it open.
    pub kinds: Vec<Kind>,
}
/// An artist who is listened to now, by how many.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Artist {
    pub name: String,
    /// The page of the artist, if it is known.
    pub link: String,
    pub count: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Kind {
    pub kind: String,
    pub count: u64,
}
impl Crowd {
    /// Only what can be shown: names of some length, and links to artists of Spotify.
    fn cleaned(mut self) -> Self {
        for a in &mut self.artists {
            a.name = a.name.chars().filter(|c| !c.is_control()).take(100).collect();
            if !artist_link(&a.link) {
                a.link.clear()
            }
        }
        self.artists.retain(|a| a.count > 0 && !a.name.trim().is_empty());
        self.artists.truncate(TOP);
        self.kinds.retain(|k| k.count > 0 && kind_name(&k.kind).is_some());
        self
    }
}
/// Whether this is the address of an artist of Spotify.
pub(crate) fn artist_link(uri: &str) -> bool {
    uri.strip_prefix("spotify:artist:").is_some_and(|id| id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}
fn kind_name(kind: &str) -> Option<(&'static str, Icon)> {
    Some(match kind {
        "windows" => ("Windows", Icon::Desktop),
        "android" => ("Android", Icon::Smartphone),
        "macos" => ("macOS", Icon::Desktop),
        "linux" => ("Linux", Icon::Desktop),
        "ios" => ("iOS", Icon::Smartphone),
        _ => return None,
    })
}

/// The counts that were read last.
struct Seen {
    crowd: Option<Arc<Crowd>>,
    asked: Option<Instant>,
    asking: bool,
    failed: bool,
}
static SEEN: Mutex<Seen> = Mutex::new(Seen { crowd: None, asked: None, asking: false, failed: false });

fn seen() -> std::sync::MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}
fn load() -> Option<Crowd> {
    let http = crate::updater::http_client(20).ok()?;
    let answer = http.get(SERVER).send().ok().filter(|r| r.status().is_success())?;
    answer.json::<Crowd>().ok().map(Crowd::cleaned)
}
/// The counts, which are read again when they are old, and whether that failed last time.
fn look() -> (Option<Arc<Crowd>>, bool) {
    let mut s = seen();
    if !cfg!(test) && !s.asking && s.asked.is_none_or(|t| t.elapsed() >= EVERY) {
        (s.asking, s.asked) = (true, Some(Instant::now()));
        let asked = std::thread::Builder::new().name("Community".into()).spawn(|| {
            let got = load();
            let mut s = seen();
            (s.asking, s.failed) = (false, got.is_none());
            if let Some(c) = got {
                s.crowd = Some(Arc::new(c))
            }
            drop(s);
            tray::wake()
        });
        if asked.is_err() {
            (s.asking, s.failed) = (false, true)
        }
    }
    (s.crowd.clone(), s.failed && !s.asking)
}
/// Shows these counts, for pictures of the page.
#[cfg(all(test, feature = "lab"))]
pub(crate) fn put(crowd: Option<Crowd>, failed: bool) {
    let mut s = seen();
    (s.crowd, s.failed) = (crowd.map(|c| Arc::new(c.cleaned())), failed)
}
/// A day on which a few dozen people listen.
#[cfg(all(test, feature = "lab"))]
pub(crate) fn demo() -> Crowd {
    let artist = |name: &str, link: bool, count| Artist { name: name.into(), link: if link { format!("spotify:artist:{}", "0".repeat(22)) } else { String::new() }, count };
    Crowd {
        open: 37,
        playing: 25,
        today: 64,
        week: 210,
        month: 1_284,
        artists: vec![artist("Tarkan", true, 9), artist("Sezen Aksu", true, 7), artist("Duman", true, 5), artist("An artist with a name much too long to fit in one line of this page on a phone", false, 3), artist("Ada", false, 1)],
        kinds: vec![Kind { kind: "windows".into(), count: 1_001 }, Kind { kind: "android".into(), count: 283 }],
    }
}

fn people(n: u64) -> String {
    i18n::tn("{count} person", "{count} people", n)
}

impl Desk {
    pub(crate) fn stats_community(&mut self, ui: &mut Ui) {
        let (crowd, failed) = look();
        ui.ctx.request_repaint_after(EVERY);
        let Some(c) = crowd else {
            if !failed {
                return stats::stats_wait(ui);
            }
            if state(ui, Icon::Connect, tr("Couldn’t load the community stats"), tr("Check your connection."), Some((tr("Try again"), Icon::Repeat))) {
                seen().asked = None
            }
            return;
        };
        let last = |n: u64| tf("Last {count} days", &[("count", &n.to_string())]);
        let tiles = [(c.open, tr("Online now").to_owned()), (c.playing, tr("Listening to music").into()), (c.today, tr("Today").into()), (c.week, last(7)), (c.month, last(30))];
        let tile = |ui: &mut Ui, b: Rect, (n, label): &(u64, String)| stats::tile(ui, b, 14., &format_count(*n), label);
        if ui.available_width() < 620. {
            // What is now, and below it what was.
            for (n, b) in cells(ui, 2, 2, vec2(12., 12.), 92.) {
                tile(ui, b, &tiles[n])
            }
            ui.space(12.);
            for (n, b) in cells(ui, 3, 3, vec2(12., 12.), 92.) {
                tile(ui, b, &tiles[n + 2])
            }
        } else {
            for (n, b) in cells(ui, 5, 5, vec2(12., 12.), 92.) {
                tile(ui, b, &tiles[n])
            }
        }
        ui.space(30.);
        let high = |lines: usize| 40. + lines.max(1) as f32 * PART;
        let (artists, kinds) = (high(c.artists.len()), high(c.kinds.len()));
        if ui.available_width() >= insights::WIDE {
            let a = row(ui, artists.max(kinds));
            let w = (a.width() - 48.) * 0.5;
            self.community_artists(ui, sub(a, 0., 0., w, a.height()), &c);
            community_kinds(ui, sub(a, w + 48., 0., w, a.height()), &c)
        } else {
            let a = row(ui, artists);
            self.community_artists(ui, a, &c);
            ui.space(30.);
            let a = row(ui, kinds);
            community_kinds(ui, a, &c)
        }
    }
    /// The artists listened to now. One with a page on Spotify opens it.
    fn community_artists(&mut self, ui: &mut Ui, a: Rect, c: &Crowd) {
        part_title(ui, a, tr("What people listen to now"));
        if c.artists.is_empty() {
            return text(ui, sub(a, 0., 40., a.width(), 22.), tr("Nobody is listening right now"), 14., Weight::Regular, MUTED);
        }
        let most = c.artists.iter().map(|x| x.count).max().unwrap_or(1);
        for (n, artist) in c.artists.iter().enumerate() {
            let b = sub(a, 0., 40. + n as f32 * PART, a.width(), PART);
            if let Some(route) = Route::link(&artist.link) {
                let (hit, h) = hit_line(ui, ("community", n), b, &artist.name);
                ui.painter().fill(sub(b, -8., -5., b.width() + 16., PART), 10., Color::white(0.07 * h));
                if hit.clicked() {
                    self.go(route)
                }
            }
            center(ui, sub(b, -4., 4., 28., 22.), &(n + 1).to_string(), 14., Weight::Bold, MUTED);
            bar_line(ui, b, &artist.name, &people(artist.count), artist.count as f32 / most as f32)
        }
    }
}
fn part_title(ui: &mut Ui, a: Rect, title: &str) {
    let head = sub(a, 0., 0., a.width(), 32.);
    mark_heading(ui, head, title);
    text(ui, head, title, section_size(), Weight::Bold, WHITE)
}
/// What those of the last 30 days had Fourify open on.
fn community_kinds(ui: &mut Ui, a: Rect, c: &Crowd) {
    part_title(ui, a, tr("Devices"));
    let all = c.kinds.iter().map(|k| k.count).sum::<u64>().max(1);
    for (n, (k, (name, icon))) in c.kinds.iter().filter_map(|k| Some((k, kind_name(&k.kind)?))).enumerate() {
        let b = sub(a, 0., 40. + n as f32 * PART, a.width(), PART);
        ui.painter().icon(vec2(b.left() + 10., b.top() + 15.), 18., icon, muted_color());
        bar_line(ui, b, name, &people(k.count), k.count as f32 / all as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counts_of_the_site_are_read_and_cleaned() {
        let json = r#"{"open":5,"playing":4,"today":5,"week":6,"month":7,
            "artists":[{"name":"Sezen\n Aksu","link":"spotify:artist:0000000000000000000007","count":3},{"name":"Ada","link":"https://example.com","count":1},{"name":" ","link":"","count":1},{"name":"None","link":"","count":0}],
            "kinds":[{"kind":"windows","count":6},{"kind":"toaster","count":1}],"more":1}"#;
        let c = serde_json::from_str::<Crowd>(json).unwrap().cleaned();
        assert_eq!((c.open, c.playing, c.today, c.week, c.month), (5, 4, 5, 6, 7));
        let artists: Vec<_> = c.artists.iter().map(|a| (a.name.as_str(), a.link.as_str(), a.count)).collect();
        assert_eq!(artists, [("Sezen Aksu", "spotify:artist:0000000000000000000007", 3), ("Ada", "", 1)]);
        assert_eq!(c.kinds, [Kind { kind: "windows".into(), count: 6 }]);
        let many = Crowd { artists: vec![Artist { name: "x".repeat(300), link: String::new(), count: 1 }; 50], ..Default::default() }.cleaned();
        assert_eq!((many.artists.len(), many.artists[0].name.len()), (TOP, 100));
        // A site that is newer, or of another kind, breaks nothing.
        assert_eq!(serde_json::from_str::<Crowd>("{}").unwrap(), Crowd::default());
    }

    #[test]
    fn only_artists_of_spotify_are_linked() {
        assert!(artist_link("spotify:artist:0TnOYISbd1XYRBk9myaseg"));
        for bad in ["", "spotify:artist:", "spotify:artist:0TnOYISbd1XYRBk9myase", "spotify:track:0TnOYISbd1XYRBk9myaseg", "ytm:artist:UC1", "spotify:artist:0TnOYISbd1XYRBk9myas:g"] {
            assert!(!artist_link(bad), "{bad}");
        }
    }
}
