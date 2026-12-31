//! The search in the songs of a playlist. A magnifier next to its order opens a field above the
//! songs, and only those that say every typed word in their title, artists or album stay.
use super::*;
use library::Rows;
use rust_glass::geometry::smoothstep;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default)]
pub struct Find {
    /// The list it is open on.
    uri: String,
    query: String,
    /// The field takes the keyboard as soon as it is there.
    focus: bool,
    typing: bool,
    /// When it was on the screen last.
    frame: u64,
    /// Which songs of the list it found, and a number for the list and the words that it looked at.
    hits: Vec<bool>,
    of: u64,
}
impl Find {
    fn shown(&self, frame: u64) -> bool {
        self.frame + 1 >= frame
    }
    fn look(&mut self, tracks: &[Track]) {
        let mut h = DefaultHasher::new();
        self.query.hash(&mut h);
        tracks.iter().for_each(|t| t.uri.hash(&mut h));
        let of = h.finish();
        if self.of != of || self.hits.len() != tracks.len() {
            self.of = of;
            self.hits = hits(tracks, &self.query)
        }
    }
}
fn hits(tracks: &[Track], query: &str) -> Vec<bool> {
    let query = ledger::fold(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    let has = |t: &Track| {
        let song = ledger::fold(&[t.title.as_str(), &t.artist_names, t.album.as_ref().map_or("", |a| &a.name)].join("\n"));
        words.iter().all(|w| song.contains(w))
    };
    tracks.iter().map(has).collect()
}

impl Desk {
    /// Whether only some songs of the list are shown now.
    pub fn finding(&self, uri: &str) -> bool {
        self.v.find.as_ref().is_some_and(|f| f.uri == uri && !f.query.trim().is_empty())
    }
    /// The order of all songs of a list, where only some of them are shown.
    pub fn whole_order(&self, list: &Rows) -> Option<Vec<usize>> {
        self.finding(list.uri).then(|| playlist_sort_order(list.tracks, self.playlist_sort_for(list.uri, matches!(list.uri, LIKED | LIKED_SONGS_URI))))
    }
    pub fn find_button(&mut self, ui: &mut Ui, a: Rect, uri: &str) {
        let on = self.v.find.as_ref().is_some_and(|f| f.uri == uri);
        if icon(ui, "find", a, Icon::Search, tr(if on { "Cancel search" } else { "Find in this list" }), on) {
            if on {
                self.find_close(ui.ctx)
            } else {
                self.v.find = Some(Find { uri: uri.into(), focus: true, ..Default::default() })
            }
        }
    }
    /// The field, while it is open, and what it leaves of `order`.
    pub fn find_field(&mut self, ui: &mut Ui, l: &PlaylistPage, order: Vec<usize>) -> Vec<usize> {
        let mut find = self.v.find.take_if(|f| f.uri == l.uri);
        let t = ui.ctx.animate_bool(ui.make_id("find-open"), find.is_some(), Tuning::SNAP).clamp(0., 1.);
        if t > 0.001 {
            let a = row(ui, 46. * t);
            if let Some(f) = &mut find {
                let (opacity, label) = (ui.opacity, tr("Find in this list"));
                ui.opacity = opacity * smoothstep(0.3, 1., t);
                let a = sub(a, 0., 0., a.width().min(360.), 36.);
                let r = ui.in_rect("find-field", a, |ui| ui.add(TextEdit::new(&mut f.query).search().hint(label).width(a.width())));
                ui.opacity = opacity;
                ui.ctx.access_label(r.id, label);
                if !self.v.rendering_old {
                    if std::mem::take(&mut f.focus) {
                        ui.ctx.set_focus(Some(r.id));
                        ui.ctx.request_repaint()
                    }
                    (f.typing, f.frame) = (r.focused, ui.ctx.frame);
                    self.v.editing |= r.focused
                }
                if r.changed {
                    self.v.selection_anchor = None
                }
            }
        }
        let Some(mut f) = find else { return order };
        let order = if f.query.trim().is_empty() {
            order
        } else {
            f.look(&l.tracks);
            order.into_iter().filter(|&n| f.hits.get(n).copied().unwrap_or(false)).collect()
        };
        self.v.find = Some(f);
        order
    }
    /// Whether the field is on the page, and has the keyboard if that is `typing`.
    pub fn find_open(&self, frame: u64, typing: bool) -> bool {
        self.v.find.as_ref().is_some_and(|f| f.shown(frame) && (f.typing || !typing))
    }
    pub fn find_close(&mut self, ctx: &mut Context) {
        if self.v.find.take().is_some_and(|f| f.typing) {
            ctx.set_focus(None)
        }
        self.v.selection_anchor = None
    }
    #[cfg(feature = "lab")]
    pub fn find_words(&mut self, uri: &str, words: &str) {
        self.v.find = Some(Find { uri: uri.into(), query: words.into(), ..Default::default() })
    }
    /// A list that is opened anew shows all of its songs. One that is gone back to is as it was.
    pub fn find_forget(&mut self, uri: &str) {
        self.v.find.take_if(|f| f.uri == uri);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::AlbumRef;

    fn song(title: &str, artists: &str, album: &str) -> Track {
        Track { uri: format!("spotify:track:{title}"), title: title.into(), artist_names: artists.into(), album: Some(AlbumRef { name: album.into(), ..Default::default() }), ..Default::default() }
    }

    #[test]
    fn every_word_is_somewhere_in_what_a_song_says() {
        let list = [song("Işıklı Yol", "Şebnem Örnek", "Gece"), song("Yol", "Vera", "Işık"), song("Home", "Vera, Juno", "Night Drive"), Track { title: "Yolcu".into(), ..Default::default() }];
        let found = |q: &str| hits(&list, q).iter().enumerate().filter(|(_, hit)| **hit).map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(found("yol"), [0, 1, 3]);
        // Without the marks, and with capitals of another language.
        assert_eq!(found("isikli"), [0]);
        assert_eq!(found("ŞEBNEM"), [0]);
        assert_eq!(found("IŞIK"), [0, 1]);
        // Words of different places in any order.
        assert_eq!(found("  drive   vera "), [2]);
        assert_eq!(found("vera yol"), [1]);
        assert!(found("vera sebnem").is_empty());
        assert_eq!(found(" ").len(), 4)
    }

    #[test]
    fn it_looks_again_when_the_list_or_the_words_change() {
        let mut list = vec![song("Yol", "Vera", ""), song("Home", "Juno", "")];
        let mut f = Find { query: "vera".into(), ..Default::default() };
        f.look(&list);
        assert_eq!(f.hits, [true, false]);
        list.swap(0, 1);
        f.look(&list);
        assert_eq!(f.hits, [false, true]);
        list.remove(0);
        f.look(&list);
        assert_eq!(f.hits, [true]);
        f.query = "juno".into();
        f.look(&list);
        assert_eq!(f.hits, [false])
    }
}
