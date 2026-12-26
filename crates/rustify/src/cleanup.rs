//! The cleaner of a playlist: the same song twice, songs that no longer play, and other versions
//! of a song that is there already. One press takes off what is ticked.
use super::*;

/// Why a row could go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// The very same song is higher up.
    Again,
    /// It cannot be played: gone from Spotify or this country, or a file that is not there.
    Gone,
    /// Another version of a song higher up: remastered, a single, from a film.
    Version,
}
impl Why {
    const ALL: [Why; 3] = [Why::Again, Why::Gone, Why::Version];
    fn title(self) -> &'static str {
        match self {
            Why::Again => tr("Duplicate songs"),
            Why::Gone => tr("Unavailable songs"),
            Why::Version => tr("Other versions"),
        }
    }
    /// Sure ones are ticked from the start. A version may have been wanted.
    fn ticked(self) -> bool {
        self != Why::Version
    }
}

/// A row of a playlist that could go, and the row it repeats.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub row: usize,
    pub why: Why,
    pub of: Option<usize>,
}

/// Words in brackets or after a dash that make a song another version of itself.
const SAME_WORDS: [&str; 9] = ["feat", "ft", "with", "from", "mono", "stereo", "single", "explicit", "clean"];
const SAME_STARTS: [&str; 9] = ["remaster", "versi", "edit", "deluxe", "bonus", "anniversary", "expanded", "radio", "rerecord"];
/// And words that make it a song of its own.
const OWN_WORDS: [&str; 16] = [
    "live", "mix", "acoustic", "instrumental", "sped", "slowed", "cover", "karaoke", "demo", "unplugged", "reprise", "nightcore", "acapella",
    "cappella", "orchestral", "extended",
];

/// Words in brackets or after a dash that say no more than which release this is.
fn release_words(part: &str) -> bool {
    let words: Vec<&str> = part.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let same = words.iter().any(|w| SAME_WORDS.contains(w) || SAME_STARTS.iter().any(|s| w.starts_with(s)));
    let own = words.iter().any(|w| OWN_WORDS.contains(w) || w.starts_with("remix"));
    same && !own
}

/// The name of a song without what only tells its release, in plain lowercase letters.
pub fn song_key(title: &str) -> String {
    let lower = title.to_lowercase();
    let mut parts = lower.split(" - ");
    let mut kept = parts.next().unwrap_or_default().to_string();
    for part in parts {
        if !release_words(part) {
            kept.push(' ');
            kept.push_str(part)
        }
    }
    let mut out = String::new();
    let mut rest = kept.as_str();
    while let Some(open) = rest.find(['(', '[']) {
        out.push_str(&rest[..open]);
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open + 1..].find(close) else {
            rest = &rest[open + 1..];
            continue;
        };
        let inner = &rest[open + 1..open + 1 + len];
        if !release_words(inner) {
            out.push(' ');
            out.push_str(inner)
        }
        rest = &rest[open + len + 2..];
    }
    out.push_str(rest);
    out.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn artist_key(t: &Track) -> String {
    let name = t.artists.first().map_or_else(|| t.artist_names.split(',').next().unwrap_or_default(), |a| a.name.as_str());
    name.trim().to_lowercase()
}

/// Versions of a song are about as long. Songs of the same name and artist that are not, such
/// as an "Intro" of every album, are songs of their own.
fn about_as_long(a: u64, b: u64) -> bool {
    a == 0 || b == 0 || a.abs_diff(b) <= 30_000
}

/// What could go from a playlist, in its order. The first of the same song stays.
pub fn find(tracks: &[Track], uids: &[String]) -> Vec<Found> {
    if uids.len() != tracks.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut songs: HashMap<&str, usize> = HashMap::new();
    let mut names: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        if uids[i].is_empty() {
            continue;
        }
        if !t.playable {
            out.push(Found { row: i, why: Why::Gone, of: None });
            continue;
        }
        if let Some(&first) = songs.get(t.uri.as_str()) {
            out.push(Found { row: i, why: Why::Again, of: Some(first) });
            continue;
        }
        songs.insert(&t.uri, i);
        if t.uri.starts_with("spotify:episode:") {
            continue;
        }
        let key = (song_key(&t.title), artist_key(t));
        if key.0.is_empty() || key.1.is_empty() {
            continue;
        }
        let rows = names.entry(key).or_default();
        match rows.iter().copied().find(|&j| about_as_long(tracks[j].duration_ms, t.duration_ms)) {
            Some(first) => out.push(Found { row: i, why: Why::Version, of: Some(first) }),
            None => rows.push(i),
        }
    }
    out
}

/// The cleaner while it is open.
#[derive(Clone, Default)]
pub struct Modal {
    pub uri: String,
    pub name: String,
    pub opened: f64,
    pub closing: Option<f64>,
    /// What was found in the playlist and whether it is ticked, once it is there.
    pub found: Option<Vec<(Found, bool)>>,
    /// The page it was found in. Another one, after a change, is looked through again.
    pub of: usize,
}

impl Desk {
    pub fn open_cleanup(&mut self, ctx: &mut Context, uri: String, name: String) {
        self.ensure(&Route::item(&uri));
        self.v.cleanup = Some(Modal { uri, name, opened: ctx.time, ..Default::default() });
        ctx.request_repaint();
    }

    /// Takes these rows off `list`: those of Spotify in one change, those Fourify keeps itself.
    fn clean(&mut self, ctx: &mut Context, list: String, uids: Vec<String>) {
        let (extras, spotify): (Vec<String>, Vec<String>) = uids.into_iter().partition(|u| playlist_extras::is_extra(u));
        if !extras.is_empty() {
            let (j, list) = (self.jobs.clone(), list.clone());
            tokio::task::spawn_blocking(move || {
                let done = extras.iter().try_for_each(|u| playlist_extras::remove(&list, u).map(drop));
                j.send(Event::Extras(list, done.map(|_| tr("Playlist cleaned up")).map_err(|_| ())))
            });
        }
        if !spotify.is_empty() {
            self.change(ctx, changes::Change::Clean(list, spotify))
        }
    }

    pub fn cleanup_modal(&mut self, ctx: &mut Context) {
        let Some(mut m) = self.v.cleanup.take() else {
            return;
        };
        let reduce = self.extra.reduce;
        let now = ctx.time;
        let closing = m.closing.is_some();
        let t = if reduce {
            if closing { 0. } else { 1. }
        } else if let Some(closed) = m.closing {
            (1. - stage::phase(now, closed, 0.20)).clamp(0., 1.)
        } else {
            stage::phase(now, m.opened, 0.24)
        };
        if closing && t <= 0.001 {
            return;
        }
        if t < 1. {
            ctx.request_repaint();
        }
        let key = Route::item(&m.uri);
        let page = self.pages.get(&key).cloned();
        let list = match page.as_deref() {
            Some(Page::List(l)) => Some(l),
            _ => None,
        };
        if let (Some(l), Some(p)) = (list, page.as_ref()) {
            let of = Arc::as_ptr(p) as usize;
            if m.found.is_none() || m.of != of {
                m.found = Some(find(&l.tracks, &l.uids).into_iter().map(|f| { let on = f.why.ticked(); (f, on) }).collect());
                m.of = of;
            }
        }
        let loading = self.loading.contains_key(&key);
        let screen = ctx.screen;
        let w = (screen.width() - 80.).clamp(480., 640.);
        let h = (screen.height() - 110.).clamp(420., 660.);
        let area = Rect::from_center_size(screen.center(), vec2(w, h));
        let block = ctx.layer(Id::new("cleanup-scrim"), Order::Modal);
        ctx.interact(Id::new("cleanup-block"), screen, screen, block, Sense::Click);
        {
            let mut p = ctx.painter(block, screen);
            if !reduce && t > 0.01 {
                p.blur(screen, 0., 16. * t);
            }
            p.fill(screen, 0., Color::black(0.44 * t));
        }
        let outside = !closing && ctx.pressed_outside(area);
        let escape = ctx.input.take_key(Key::Escape);
        let mut close = outside || escape;
        let mut retry = false;
        let mut remove: Option<Vec<String>> = None;
        let panel_rect = area.scale_from_center(1. - 0.05 * (1. - t), 1. - 0.05 * (1. - t));
        ctx.clear_focus_list();
        Panel::new(("cleanup-modal", m.opened.to_bits()), panel_rect)
            .presence(t)
            .order(Order::Popup)
            .padding(24.)
            .corner(30.)
            .show(ctx, |ui| {
                ui.opacity = t;
                let full = ui.available();
                let head = row(ui, 38.);
                text(ui, sub(head, 0., 0., head.width() - 48., 38.), tr("Clean up playlist"), 23., Weight::Bold, WHITE);
                if icon(ui, "cleanup-close", sub(head, head.width() - 38., 0., 38., 38.), Icon::Close, tr("Close"), false) {
                    close = true;
                }
                let name = row(ui, 24.);
                text(ui, name, &m.name, 14.5, Weight::Medium, MUTED);
                ui.space(8.);
                let (Some(l), Some(found)) = (list, m.found.as_mut()) else {
                    if loading || self.errors.get(&key).is_none() {
                        spinner(ui, full.center() + vec2(0., 30.), 1.);
                    } else {
                        let a = row(ui, 56.);
                        center(ui, a, tr("Couldn’t load the playlist"), 17., Weight::Semibold, WHITE);
                        let r = row(ui, 44.);
                        retry = pill(ui, "cleanup-retry", Rect::from_center_size(r.center(), vec2(112., 36.)), tr("Retry"), Some(Icon::Repeat), false);
                    }
                    return;
                };
                if found.is_empty() {
                    let a = row(ui, (ui.available_height() - 60.).max(120.));
                    ui.painter().icon(a.center() - vec2(0., 34.), 44., Icon::CheckCircle, accent_color());
                    center(ui, sub(a, 0., a.height() * 0.5, a.width(), 30.), tr("Nothing to clean up"), 18., Weight::Bold, WHITE);
                    center(ui, sub(a, 0., a.height() * 0.5 + 30., a.width(), 24.), tr("No duplicates, unavailable songs or other versions."), 13.5, Weight::Regular, MUTED);
                    let r = row(ui, 44.);
                    close |= button(ui, "cleanup-done", Rect::from_center_size(r.center(), vec2(112., 38.)), tr("Close"), None, 14., Tone::Main, true);
                    return;
                }
                let list_h = (ui.available_height() - 62.).max(120.);
                ScrollArea::new().id("cleanup-list").height(list_h).fade(8., 20.).show(ui, |ui| {
                    ui.spacing = 0.;
                    for why in Why::ALL {
                        let rows: Vec<usize> = (0..found.len()).filter(|&n| found[n].0.why == why).collect();
                        if rows.is_empty() {
                            continue;
                        }
                        ui.space(6.);
                        let gh = row(ui, 30.);
                        let all = rows.iter().all(|&n| found[n].1);
                        let label = format!("{} · {}", why.title(), rows.len());
                        text(ui, sub(gh, 4., 0., gh.width() - 150., 30.), &label, 13., Weight::Bold, accent_color());
                        let toggle = if all { tr("Untick all") } else { tr("Tick all") };
                        let tw = button_width(ui, toggle, 12.5, 26., 70.);
                        if button(ui, ("cleanup-all", why as u8), sub(gh, gh.width() - tw, 2., tw, 26.), toggle, None, 12.5, Tone::Main, false) {
                            for &n in &rows {
                                found[n].1 = !all
                            }
                        }
                        for n in rows {
                            let (f, on) = found[n].clone();
                            let Some(t) = l.tracks.get(f.row) else { continue };
                            let b = row(ui, 52.);
                            // A long list asks only for the covers in sight.
                            if !ui.clip.intersects(&b) {
                                continue;
                            }
                            let name = item_title(&t.uri, &t.title);
                            let (r, hover) = hit(ui, ("cleanup-row", f.row), b, name);
                            ui.painter().fill(b, 12., Color::white(0.075 * hover).lerp(accent_color().fade(0.12), on as u8 as f32));
                            let c = vec2(b.left() + 20., b.center().y);
                            if on {
                                ui.painter().icon(c, 20., Icon::CheckCircle, accent_color())
                            } else {
                                ui.painter().stroke(Rect::from_center_size(c, Vec2::splat(18.)), Corner::Capsule, 1.6, WHITE.fade(0.4 + 0.35 * hover))
                            }
                            self.cover(ui, sub(b, 40., 7., 38., 38.), &t.art, false, Icon::Music);
                            let what = match (f.why, f.of.and_then(|j| l.tracks.get(j).map(|k| (j, k)))) {
                                (Why::Gone, _) => tr("Can’t be played").to_string(),
                                (Why::Again, Some((j, _))) => tf("Also at {n}", &[("n", &(j + 1).to_string())]),
                                (Why::Version, Some((j, k))) => tf("Version of {title} ({n})", &[("title", item_title(&k.uri, &k.title)), ("n", &(j + 1).to_string())]),
                                _ => String::new(),
                            };
                            let tx = 88.;
                            let tw = b.width() - tx - 64.;
                            text(ui, sub(b, tx, 7., tw, 20.), &format!("{}. {name}", f.row + 1), 14.5, Weight::Semibold, WHITE);
                            let sub_line = if t.artist_names.is_empty() { what } else if what.is_empty() { t.artist_names.clone() } else { format!("{} · {what}", t.artist_names) };
                            text(ui, sub(b, tx, 27., tw, 18.), &sub_line, 12.5, Weight::Regular, MUTED);
                            let d = format_ms(t.duration_ms);
                            let dw = ui.ctx.measure(&d, 12.5, Weight::Regular).x;
                            text(ui, sub(b, b.width() - 14. - dw, 0., dw + 2., 52.), &d, 12.5, Weight::Regular, MUTED);
                            if r.clicked() {
                                found[n].1 = !on
                            }
                        }
                    }
                    ui.space(6.);
                });
                ui.space(14.);
                let bar = row(ui, 40.);
                let count = found.iter().filter(|(_, on)| *on).count();
                let go = i18n::tn("Remove {count} song", "Remove {count} songs", count as u64);
                let gw = button_width(ui, &go, 14., 36., 150.);
                let cancel = tr("Cancel");
                let cw = button_width(ui, cancel, 14., 32., 90.);
                if button(ui, "cleanup-cancel", sub(bar, bar.width() - gw - 10. - cw, 1., cw, 38.), cancel, None, 14., Tone::Main, false) {
                    close = true
                }
                let old = ui.enabled;
                ui.enabled = old && count > 0;
                if button(ui, "cleanup-go", sub(bar, bar.width() - gw, 1., gw, 38.), &go, Some(Icon::Trash), 14., Tone::Danger, true) && count > 0 {
                    remove = Some(found.iter().filter(|(_, on)| *on).filter_map(|(f, _)| l.uids.get(f.row).cloned()).collect());
                }
                ui.enabled = old;
            });
        if retry {
            self.reload(key);
        }
        if let Some(uids) = remove {
            self.clean(ctx, m.uri.clone(), uids);
            close = true;
        }
        if close && !closing {
            m.closing = Some(now);
        }
        self.v.cleanup = Some(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(uri: &str, title: &str, artist: &str, seconds: u64) -> Track {
        Track {
            uri: uri.into(),
            title: title.into(),
            artists: vec![ArtistRef { uri: String::new(), name: artist.into() }],
            artist_names: artist.into(),
            duration_ms: seconds * 1000,
            playable: true,
            ..Default::default()
        }
    }
    fn uids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("u{i}")).collect()
    }

    #[test]
    fn names_lose_only_what_tells_their_release() {
        assert_eq!(song_key("Here Comes the Sun - Remastered 2009"), "here comes the sun");
        assert_eq!(song_key("Love Story (Taylor’s Version)"), "love story");
        assert_eq!(song_key("Song [Deluxe Edition] (feat. Someone)"), "song");
        assert_eq!(song_key("Let It Go - From \"Frozen\""), "let it go");
        assert_eq!(song_key("Song - Radio Edit"), "song");
        // A song of its own.
        assert_eq!(song_key("Song - Live at Wembley"), "song live at wembley");
        assert_eq!(song_key("Song (Remix)"), "song remix");
        assert_eq!(song_key("Song (Acoustic Version)"), "song acoustic version");
        assert_eq!(song_key("Song (Without You)"), "song without you");
        assert_eq!(song_key("Señorita"), "señorita");
        assert_eq!(song_key("Broken (bracket"), "broken bracket");
    }

    #[test]
    fn the_first_stays_and_the_rest_is_found() {
        let mut gone = song("spotify:track:g", "Gone", "Band", 200);
        gone.playable = false;
        let tracks = vec![
            song("spotify:track:a", "Here Comes the Sun", "The Beatles", 185),
            song("spotify:track:b", "Other", "Band", 200),
            song("spotify:track:a", "Here Comes the Sun", "The Beatles", 185),
            song("spotify:track:c", "Here Comes the Sun - Remastered 2009", "The Beatles", 186),
            gone,
            song("spotify:track:d", "Here Comes the Sun - Live", "The Beatles", 240),
            song("spotify:track:e", "Here Comes the Sun", "Someone Else", 185),
        ];
        let found = find(&tracks, &uids(tracks.len()));
        assert_eq!(
            found,
            [
                Found { row: 2, why: Why::Again, of: Some(0) },
                Found { row: 3, why: Why::Version, of: Some(0) },
                Found { row: 4, why: Why::Gone, of: None },
            ]
        );
    }

    #[test]
    fn songs_of_the_same_name_but_another_length_are_their_own() {
        let tracks = vec![song("spotify:track:a", "Intro", "Band", 60), song("spotify:track:b", "Intro", "Band", 150), song("spotify:track:c", "Intro", "Band", 75)];
        let found = find(&tracks, &uids(3));
        assert_eq!(found, [Found { row: 2, why: Why::Version, of: Some(0) }]);
    }

    #[test]
    fn a_grey_first_does_not_make_the_next_a_version() {
        let mut first = song("spotify:track:a", "Song", "Band", 200);
        first.playable = false;
        let tracks = vec![first, song("spotify:track:b", "Song - Remastered", "Band", 201)];
        assert_eq!(find(&tracks, &uids(2)), [Found { row: 0, why: Why::Gone, of: None }]);
    }

    #[test]
    fn rows_that_cannot_be_named_are_left_alone() {
        let tracks = vec![song("spotify:track:a", "Song", "Band", 200), song("spotify:track:a", "Song", "Band", 200)];
        assert!(find(&tracks, &uids(1)).is_empty(), "rows without their ids cannot be taken off");
        let mut ids = uids(2);
        ids[1].clear();
        assert!(find(&tracks, &ids).is_empty());
    }
}
