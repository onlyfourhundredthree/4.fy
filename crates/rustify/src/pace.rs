//! Songs slowed or sped up, with the room they play in: a page of the menu behind More.

use super::*;
use rustify_player::{Sound, SPEEDS};

/// As the settings keep it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Pace {
    /// 1 is a song as it was made.
    pub speed: f32,
    /// How much of the room is heard, from 0 to 1.
    pub hall: f32,
}
impl Default for Pace {
    fn default() -> Self {
        Self { speed: 1., hall: 0. }
    }
}
impl Pace {
    const PRESETS: [(&'static str, Self); 4] = [
        ("Normal", Self { speed: 1., hall: 0. }),
        ("Slowed", Self { speed: 0.85, hall: 0. }),
        ("Slowed + reverb", Self { speed: 0.85, hall: 0.45 }),
        ("Sped up", Self { speed: 1.2, hall: 0. }),
    ];
    pub fn sound(self) -> Sound {
        Sound { speed: self.speed, hall: self.hall }.clean()
    }
    /// The sliders land beside a round number by a hair.
    fn is(self, other: Self) -> bool {
        (self.speed - other.speed).abs() < 0.005 && (self.hall - other.hall).abs() < 0.005
    }
    /// Songs sound as they were made.
    pub fn usual(self) -> bool {
        self.is(Self::default())
    }
    fn speed_label(self) -> String {
        let speed = format!("{}×", (self.sound().speed * 100.).round() / 100.);
        if i18n::current() == i18n::Language::English { speed } else { speed.replace('.', ",") }
    }
    fn hall_label(self) -> String {
        stats::percent((self.sound().hall * 100.).round() as u64)
    }
    /// What the menu says about it, in a word.
    fn label(self) -> String {
        if self.is(Self { speed: 1., ..self }) && !self.usual() { tr("Reverb").into() } else { self.speed_label() }
    }
}

impl Desk {
    /// Tells the player how songs sound now. In a Jam everyone has to be at the same place of the
    /// song, which only its own speed keeps.
    pub fn settle_pace(&mut self) {
        let mut sound = self.extra.pace.sound();
        if self.jam.is_some() {
            sound.speed = 1.
        }
        if self.v.sound != sound {
            self.v.sound = sound;
            self.player.set_sound(sound)
        }
    }
    /// Why a song sounds as always whatever is chosen here.
    fn pace_note(&self) -> Option<&'static str> {
        if self.remote_target().is_some() {
            Some(tr("This is for music that plays on this device."))
        } else if self.jam.is_some() {
            Some(tr("In a Jam songs keep their speed, so that everyone hears the same."))
        } else if self.audio.now_playing.as_ref().is_some_and(|t| t.uri.starts_with("spotify:episode:")) {
            Some(tr("Podcasts always play as they are."))
        } else {
            None
        }
    }
    /// The line of the menu behind More that leads to [`Self::pace_page`].
    pub fn pace_line(&mut self, ui: &mut Ui) {
        let pace = self.extra.pace;
        let now = if pace.usual() { String::new() } else { pace.label() };
        if ui.add(MenuItem::new(tr("Speed and reverb")).icon(Icon::Wave).shortcut(&now)).clicked() {
            self.v.more_pace = true
        }
    }
    pub fn pace_page(&mut self, ui: &mut Ui) {
        if ui.add(MenuItem::new(tr("Speed and reverb")).icon(Icon::ChevronLeft)).clicked() {
            self.v.more_pace = false
        }
        if let Some(note) = self.pace_note() {
            let l = clamp(ui, note, 12.5, Weight::Regular, ui.available_width() - 24., 3);
            let a = row(ui, l.size.y + 10.);
            ui.painter().text(vec2(a.left() + 12., a.top() + 2.), &l, muted_color())
        }
        let mut pace = self.extra.pace;
        for (name, preset) in Pace::PRESETS {
            if ui.add(MenuItem::new(tr(name)).checked(pace.is(preset))).clicked() {
                pace = preset
            }
        }
        let (mut moved, mut let_go) = (false, false);
        for (key, name) in [("pace-speed", "Speed"), ("pace-hall", "Reverb")] {
            let a = row(ui, 54.);
            let now = pace;
            let (value, range, says) = if key == "pace-speed" { (&mut pace.speed, SPEEDS, now.speed_label()) } else { (&mut pace.hall, 0.0..=1.0, now.hall_label()) };
            text(ui, sub(a, 12., 4., a.width() - 80., 20.), tr(name), 13., Weight::Medium, WHITE);
            right(ui, sub(a, a.width() - 72., 4., 60., 20.), &says, 13., Weight::Medium, MUTED);
            let line = sub(a, 10., 22., a.width() - 20., 30.);
            let r = ui.in_rect(key, line, |ui| ui.add(Slider::new(value, range).tracking().step(0.05).scale(0.59).width(line.width()).tint(WHITE).track_color(Color::white(0.18))));
            ui.ctx.access_label(r.id, tr(name));
            moved |= r.held;
            let_go |= r.released
        }
        if pace != self.extra.pace {
            self.extra.pace = pace;
            self.settle_pace();
            let_go |= !moved
        }
        if let_go {
            self.save()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_from_anywhere_make_a_sound() {
        let of = |s: &str| serde_json::from_str::<Pace>(s).unwrap();
        assert_eq!(of("{}"), Pace::default());
        assert!(of("{}").usual());
        assert_eq!(of(r#"{"speed":0.85}"#), Pace { speed: 0.85, hall: 0. });
        assert_eq!(of(r#"{"speed":90,"hall":-3}"#).sound(), Sound { speed: *SPEEDS.end(), hall: 0. });
        // The settings of a version before this one, and those of one with another idea of it.
        let old: Extras = serde_json::from_str("{}").unwrap();
        assert!(old.pace.usual());
        let odd: Extras = serde_json::from_str(r#"{"pace":"fast","zoom":2}"#).unwrap();
        assert!(odd.pace.usual() && odd.zoom == 2);
    }

    #[test]
    fn the_presets_are_told_apart_and_named() {
        for (i, (_, a)) in Pace::PRESETS.into_iter().enumerate() {
            assert_eq!(Pace::PRESETS.iter().position(|(_, b)| a.is(*b)), Some(i));
            assert_eq!(Sound { speed: a.speed, hall: a.hall }, a.sound(), "within what the player takes");
        }
        // As the slider leaves it.
        assert!(Pace { speed: 0.5 + 7. * 0.05, hall: 0.45000002 }.is(Pace::PRESETS[2].1));
        // Other languages have a comma there.
        assert_eq!(Pace { speed: 0.85000002, hall: 0. }.label().replace(',', "."), "0.85×");
        assert_eq!(Pace { speed: 1.2, hall: 0.3 }.label().replace(',', "."), "1.2×");
        assert!(!Pace { speed: 1., hall: 0.3 }.usual());
    }
}
