use super::*;
use rust_glass::geometry::lerp;
use rustify_player::{EqConfig, EqEffect, Spectrum, BASIC, PRO_FREQ};
use serde::{Deserialize, Serialize};

const DETAIL: [usize; 6] = [0, 2, 4, 6, 9, 10];
/// How close to its point a press takes hold of a band.
const GRAB: f32 = 16.;

/// Accepts the numeric effect index written by current builds, effect names,
/// and the legacy boolean `eq_underwater`/`underwater` field where `true`
/// meant the old wavy underwater effect.
pub(crate) fn deserialize_effect_index<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct EffectVisitor;
    impl<'de> serde::de::Visitor<'de> for EffectVisitor {
        type Value = u8;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an effect index, effect name or legacy boolean")
        }
        fn visit_bool<E>(self, v: bool) -> Result<u8, E> {
            Ok(if v {
                EqEffect::UnderwaterWave.index() as u8
            } else {
                0
            })
        }
        fn visit_u64<E>(self, v: u64) -> Result<u8, E> {
            Ok(v.min(255) as u8)
        }
        fn visit_i64<E>(self, v: i64) -> Result<u8, E> {
            Ok(v.clamp(0, 255) as u8)
        }
        fn visit_str<E>(self, v: &str) -> Result<u8, E> {
            let idx = EqEffect::ALL
                .iter()
                .find(|e| {
                    e.label().eq_ignore_ascii_case(v) || format!("{e:?}").eq_ignore_ascii_case(v)
                })
                .map_or(0, |e| e.index() as u8);
            Ok(idx)
        }
    }
    deserializer.deserialize_any(EffectVisitor)
}

#[test]
fn the_curve_stays_between_its_points() {
    let g = rect(0., 0., 300., 100.);
    let points = [vec2(25., 80.), vec2(75., 20.), vec2(125., 20.), vec2(175., 60.), vec2(225., 10.), vec2(275., 50.)];
    let line = through(&points, g);
    assert_eq!((line[0], line[line.len() - 1]), (vec2(0., 80.), vec2(300., 50.)));
    assert!(points.iter().all(|p| line.contains(p)) && line.windows(2).all(|l| l[0].x < l[1].x));
    for p in points.windows(2) {
        let (low, high) = (p[0].y.min(p[1].y) - 0.01, p[0].y.max(p[1].y) + 0.01);
        assert!(line.iter().filter(|l| l.x >= p[0].x && l.x <= p[1].x).all(|l| (low..=high).contains(&l.y)), "{p:?}");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_curve_survives_mode_changes() {
        let mut e: Extras = serde_json::from_str(
            r#"{"eq_enabled":true,"eq_preset":22,"eq_gains":[1,4.5,4.5,2,0.5,0]}"#,
        )
        .unwrap();
        e.validate_eq();
        let cfg = e.eq_config();
        assert_eq!(
            cfg.gains,
            [0., 1., 0., 4.5, 0., 4.5, 0., 2., 0.5, 0., 0., 0.]
        );
        assert!(cfg.enabled && cfg.preamp.is_none());
        e.eq_pro = true;
        assert_eq!(cfg, e.eq_config());
        e.eq_detail[0] = 3.;
        e.eq_pro = false;
        assert_eq!(cfg, e.eq_config());
        e.eq_pro = true;
        assert_eq!(e.eq_config().gains[0], 3.);
    }

    #[test]
    fn effects_survive_presets_and_output_switches() {
        let mut e = Extras::default();
        e.eq_enabled = true;
        assert_eq!(e.eq_config().effect, EqEffect::None);
        e.eq_effect = EqEffect::Underwater.index() as u8;
        assert_eq!(e.eq_config().effect, EqEffect::Underwater);
        e.preset(2);
        assert_eq!(e.eq_config().effect, EqEffect::Underwater);
        let speakers = e.profile();
        e.switch_eq_output(Some("Headphones".into()));
        e.eq_effect = EqEffect::Reverb.index() as u8;
        let headphones = e.profile();
        e.switch_eq_output(None);
        assert_eq!(e.profile(), speakers);
        assert_eq!(e.eq_config().effect, EqEffect::Underwater);
        e.switch_eq_output(Some("Headphones".into()));
        assert_eq!(e.profile(), headphones);
        assert_eq!(e.eq_config().effect, EqEffect::Reverb);
        let mut e: Extras = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        e.validate_eq();
        assert_eq!(e.eq_config().effect, EqEffect::Reverb);
        e.switch_eq_output(None);
        assert_eq!(e.eq_config().effect, EqEffect::Underwater);
    }

    #[test]
    fn legacy_underwater_flag_migrates_to_wave() {
        let e: Extras = serde_json::from_str(r#"{"eq_underwater":true}"#).unwrap();
        assert_eq!(e.eq_effect, EqEffect::UnderwaterWave.index() as u8);
        let e: Extras = serde_json::from_str(r#"{"eq_underwater":false}"#).unwrap();
        assert_eq!(e.eq_effect, 0);
        let p: Profile = serde_json::from_str(
            r#"{"curve":{},"enabled":true,"preset":0,"name":null,"underwater":true}"#,
        )
        .unwrap();
        assert_eq!(p.effect, EqEffect::UnderwaterWave.index() as u8);
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"eq_effect\":0"));
        assert!(!json.contains("eq_underwater"));
    }

    #[test]
    fn output_profiles_and_named_curves_persist_independently() {
        let mut e = Extras::default();
        e.eq_enabled = true;
        e.preset(2);
        let speakers = e.profile();
        e.switch_eq_output(Some("Headphones".into()));
        e.eq_pro = true;
        e.eq_preamp = Some(-2.);
        e.eq_detail[1] = 5.;
        e.eq_saved.push(("Mine".into(), e.profile().curve));
        e.preset(EQ_CUSTOM);
        let headphones = e.profile();
        e.switch_eq_output(None);
        assert_eq!(e.profile(), speakers);
        let mut e: Extras = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        e.switch_eq_output(Some("Headphones".into()));
        assert_eq!(e.profile(), headphones);
        e.preset(0);
        assert_eq!(e.eq_config().gains, [0.; 12]);
        e.preset(EQ_CUSTOM);
        assert_eq!(e.profile(), headphones);
    }
}
const ALL: [usize; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const LABELS: [&str; 12] = [
    "30", "60", "95", "150", "250", "400", "630", "1k", "2.4k", "4.8k", "8k", "15k",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curve {
    basic: [f32; 6],
    detail: [f32; 6],
    pro: bool,
    manual: Option<f32>,
}
impl Curve {
    fn clean(mut self) -> Self {
        for v in self.basic.iter_mut().chain(self.detail.iter_mut()) {
            *v = if v.is_finite() {
                v.clamp(-EQ_MAX_DB, EQ_MAX_DB)
            } else {
                0.
            };
        }
        self.manual = self
            .manual
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-18., 6.));
        self
    }
    fn config(self, enabled: bool) -> EqConfig {
        let mut cfg = EqConfig::basic(enabled, self.basic);
        cfg.preamp = self.manual;
        if self.pro {
            for (i, v) in DETAIL.into_iter().zip(self.detail) {
                cfg.gains[i] = v;
            }
        }
        cfg
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    curve: Curve,
    enabled: bool,
    preset: usize,
    name: Option<String>,
    #[serde(
        default,
        alias = "underwater",
        deserialize_with = "deserialize_effect_index"
    )]
    effect: u8,
}
impl Extras {
    fn profile(&self) -> Profile {
        Profile {
            curve: Curve {
                basic: self.eq_gains,
                detail: self.eq_detail,
                pro: self.eq_pro,
                manual: self.eq_preamp,
            },
            enabled: self.eq_enabled,
            preset: self.eq_preset,
            name: self.eq_name.clone(),
            effect: self.eq_effect,
        }
    }
    fn set_curve(&mut self, c: Curve) {
        let c = c.clean();
        self.eq_gains = c.basic;
        self.eq_detail = c.detail;
        self.eq_pro = c.pro;
        self.eq_preamp = c.manual;
        self.edited();
    }
    fn restore_profile(&mut self, p: Profile) {
        self.set_curve(p.curve);
        self.eq_enabled = p.enabled;
        self.eq_preset = p.preset.min(EQ_CUSTOM);
        self.eq_effect = EqEffect::from_index(p.effect as usize).index() as u8;
        self.eq_name = p.name.filter(|n| {
            self.eq_saved
                .iter()
                .any(|(name, c)| name == n && *c == p.curve)
        });
    }
    pub fn eq_config(&self) -> EqConfig {
        let mut cfg = self.profile().curve.config(self.eq_enabled);
        cfg.effect = EqEffect::from_index(self.eq_effect as usize);
        cfg
    }
    pub fn validate_eq(&mut self) {
        self.restore_profile(self.profile());
    }
    pub fn switch_eq_output(&mut self, id: Option<String>) {
        if self.output == id {
            return;
        }
        self.eq_devices
            .insert(self.output.clone().unwrap_or_default(), self.profile());
        self.output = id;
        // A new output starts with the current sound, then remembers its own edits.
        if let Some(p) = self
            .eq_devices
            .remove(self.output.as_deref().unwrap_or_default())
        {
            self.restore_profile(p)
        }
    }
    fn edited(&mut self) {
        self.eq_name = None;
        self.eq_preset = EQ_CUSTOM;
    }
    fn preset(&mut self, i: usize) {
        if let Some(&(_, basic)) = EQ_PRESETS.get(i) {
            self.set_curve(Curve {
                basic,
                pro: self.eq_pro,
                ..Default::default()
            });
            self.eq_preset = i;
        } else if let Some((name, c)) = self.eq_saved.get(i - EQ_CUSTOM).cloned() {
            self.set_curve(c);
            self.eq_name = Some(name);
        }
    }
}

#[derive(Default)]
pub struct Editor {
    response: bool,
    measured: Option<(EqConfig, u32, Vec<f32>)>,
    /// Point of the response under inspection, from 0 to 256.
    inspected: Option<usize>,
    spectrum: Option<Spectrum>,
    pub levels: Vec<f32>,
    sampled: f64,
    undo: Option<Profile>,
    dragging: bool,
    naming: bool,
    typing: bool,
    name: String,
    deleting: Option<String>,
    last_press: Option<usize>,
    ignore_drag: Option<usize>,
    /// How far from the middle of its point a band is held.
    grab: f32,
    manual: Option<f32>,
    redo: bool,
}
fn effect_hint(e: EqEffect) -> &'static str {
    match e {
        EqEffect::None => tr("Optional sound effect"),
        EqEffect::Underwater => tr("Steady muffled low-pass, deep underwater tone"),
        EqEffect::UnderwaterWave => tr("Muffled low-pass with slow underwater drift"),
        EqEffect::LoFi => tr("Band-limited, crunchy lo-fi texture"),
        EqEffect::Telephone => tr("Narrow band and saturation like a phone call"),
        EqEffect::Echo => tr("Slapback echo with soft feedback"),
        EqEffect::Chorus => tr("Shimmering modulated stereo delay"),
        EqEffect::Reverb => tr("Cavernous reverb tail"),
    }
}
fn signed(v: f32) -> String {
    let v = (v * 10.).round() / 10.;
    if v == 0. { "0".into() } else { format!("{v:+}").replace('-', "−") }
}

impl Desk {
    pub fn equalizer(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let w = width - 32.;
        let narrow = w < 560.;
        let name_row = self.v.eq.naming || self.v.eq.deleting.is_some();
        let manual = self.extra.eq_preamp.is_some();
        let spectrum = !self.extra.eq_no_spectrum;
        let remote = spectrum && self.remote_target().is_some();
        // A narrow card needs a line for the output, and one for the slider while there is one. Next
        // to a side panel in the smallest window it is `tiny`: the row of presets breaks as well.
        let tiny = w < 380.;
        let (second, tools) = if tiny { (36., 40.) } else if narrow { (20., 0.) } else { (0., 0.) };
        let low = second + tools;
        let top = low + if name_row { 48. } else { 0. };
        let view = top + if tiny && remote { 24. } else { 0. };
        let trim = if narrow && manual { 38. } else { 0. };
        let card = ui.allocate(vec2(width, 446. + view + trim));
        if !card.intersects(&ui.clip) {
            return;
        }
        let line = |y: f32, h: f32| sub(card, 16., y, w, h);
        let before = self.extra.profile();
        let mut persist = false;
        let mut held = false;
        surface(ui, card, 23., 0.);

        let head = line(12., 36.);
        let title_label = tr("Equalizer");
        let title = ui.ctx.measure(title_label, 20., Weight::Bold).x;
        text(ui, head, title_label, 20., Weight::Bold, WHITE);
        let device = match &self.extra.output {
            None => tr("System default"),
            Some(id) => self.v.outputs.as_ref().and_then(|list| list.iter().find(|(k, _)| k == id)).map_or(tr("Selected output"), |(_, v)| v.as_str()),
        };
        let b = if tiny { sub(card, 16., 48., w - 164., 36.) } else if narrow { line(44., 20.) } else { sub(head, title + 14., 1., w - title - 246., 36.) };
        if !narrow {
            if let Some(icon_pos) = (b.left() >= head.left()).then_some(vec2(b.left() + 8., b.center().y)) {
                ui.painter().icon(icon_pos, 16., Icon::Devices, muted_color());
            }
        }
        let device_text = if !narrow { sub(b, if b.width() > 24. { 22. } else { 0. }, 0., (b.width() - 22.).max(0.), b.height()) } else { b };
        text(ui, device_text, device, 13., Weight::Medium, MUTED);
        let r = ui.interact(ui.make_id("profile-hint"), b, Sense::Hover);
        if r.hovered {
            tooltip(ui.ctx, r.id, b, tr("Settings are remembered for each output"))
        }
        let mut mode = self.extra.eq_pro as usize;
        let a = if tiny { sub(head, w - 154., 37., 154., 36.) } else { sub(head, w - 220., 1., 154., 36.) };
        let mode_labels = [tr("Basic"), tr("Pro")];
        if ui.in_rect("eq-mode", a, |ui| ui.add(Segmented::new(&mut mode, &mode_labels).width(154.))).changed() {
            self.extra.eq_pro = mode == 1;
            self.extra.eq_name = None;
        }
        switch(ui, "eq-switch", sub(head, w - 52., 0., 52., 36.), &mut self.extra.eq_enabled, tr("Equalizer"));

        let b = line(56. + second, 36.);
        let menu_w = if tiny { w } else { (w - 200.).min(256.) };
        let saved = self.extra.eq_name.as_ref().and_then(|name| self.extra.eq_saved.iter().position(|(n, _)| n == name));
        let mut selected = match saved {
            Some(k) => EQ_CUSTOM + k,
            None if self.extra.eq_preset < EQ_CUSTOM => self.extra.eq_preset,
            None => EQ_CUSTOM + self.extra.eq_saved.len(),
        };
        let mut fits = |s: &str, room: f32| ui.ctx.measure(s, 14., Weight::Semibold).x <= menu_w - room;
        let short_names: Vec<_> = self
            .extra
            .eq_saved
            .iter()
            .map(|(name, _)| {
                let mut short = name.clone();
                if !fits(name, 53.) {
                    while !short.is_empty() && !fits(&short, 69.) {
                        short.pop();
                    }
                    short.push('…');
                }
                short
            })
            .collect();
        let mut options: Vec<_> = EQ_PRESETS.iter().map(|p| tr(p.0)).collect();
        options.extend(short_names.iter().map(String::as_str));
        if selected == options.len() {
            options.push(tr("Custom"));
        }
        if picker(ui, "eq-presets", sub(b, 0., 0., menu_w, 36.), &mut selected, &options) {
            self.extra.preset(selected);
            self.v.eq.naming = false;
            self.v.eq.deleting = None;
        }
        let b = if tiny { b.translate(vec2(0., tools)) } else { sub(b, menu_w + 8., 0., w - menu_w - 8., 36.) };
        let add_label = tr("Save as preset");
        if icon(ui, "eq-add", sub(b, 0., 0., 36., 36.), Icon::Plus, add_label, self.v.eq.naming) {
            self.v.eq.naming = !self.v.eq.naming;
            self.v.eq.name.clear();
            self.v.eq.deleting = None;
        }
        let mut left_end = 36.;
        if let Some(name) = &self.extra.eq_name {
            if icon(ui, "eq-delete", sub(b, 38., 0., 36., 36.), Icon::Trash, tr("Delete saved preset"), false) {
                self.v.eq.deleting = Some(name.clone());
                self.v.eq.naming = false;
            }
            left_end = 76.;
        }
        let reset_label = tr("Reset");
        let reset_full = (ui.ctx.measure(reset_label, 14., Weight::Semibold).x + 40.).max(68.);
        let compact_controls = b.width() - left_end < reset_full + 42.;
        let reset_w = if compact_controls { 35. } else { reset_full.min((b.width() - left_end - 42.).max(35.)) };
        let reset_x = (b.width() - reset_w).max(0.);
        let undo_x = (reset_x - 6. - 35.).max(left_end);
        let swapping = self.v.eq.undo.is_some() && undo_button(ui, sub(b, undo_x, 0., 35., 35.), self.v.eq.redo);
        if swapping {
            if let Some(previous) = self.v.eq.undo.take() {
                self.extra.restore_profile(previous);
            }
            self.v.eq.naming = false;
            self.v.eq.deleting = None;
        }
        let reset_clicked = if compact_controls {
            icon(ui, "eq-reset", sub(b, reset_x, 0., 35., 35.), Icon::Repeat, tr("Reset to flat"), false)
        } else {
            pill(ui, "eq-reset", sub(b, reset_x, 1., reset_w, 34.), reset_label, None, false)
        };
        if reset_clicked {
            self.extra.preset(0);
        }
        if name_row {
            persist |= self.preset_editor(ui, line(101. + low, 40.));
        }

        let on = ui.ctx.animate_bool(ui.make_id("eq-brightness"), self.extra.eq_enabled, Tuning::SMOOTH);
        let mut cfg = self.extra.eq_config();
        if self.chart(ui, line(100. + top, 208.), &mut cfg, 0.48 + 0.52 * on, &mut held) {
            self.extra.eq_gains = BASIC.map(|i| cfg.gains[i]);
            if self.extra.eq_pro {
                self.extra.eq_detail = DETAIL.map(|i| cfg.gains[i]);
            }
            self.extra.edited();
        }

        let b = line(312. + view, 30.);
        let spectrum_label = tr("Spectrum");
        let spectrum_w = (ui.ctx.measure(spectrum_label, 13., Weight::Semibold).x + 34.).max(80.);
        let response_label = if self.v.eq.response { tr("Edit bands") } else { tr("Response") };
        let response_w = (ui.ctx.measure(response_label, 13., Weight::Semibold).x + 34.).max(79.);
        let spectrum_x = w - spectrum_w;
        let response_x = spectrum_x - 5. - response_w;
        let hint = if tiny { line(308. + top, 30.) } else { sub(b, 0., 0., (response_x - 8.).max(0.), 30.) };
        if remote {
            if link_text_ex(ui, "eq-connect", hint, tr("Play on Fourify to see the spectrum"), 12.5, Weight::Regular, WHITE).0 {
                self.connect.refresh();
                self.v.pane = Pane::Connect;
            }
        } else if !tiny {
            let hint_text = if self.v.eq.response {
                tr("Frequency response   ·   Includes preamp gain")
            } else if narrow && !manual {
                tr("Automatic gain compensation")
            } else if narrow {
                tr("Adjust gain in 0.5 dB steps")
            } else if self.extra.eq_pro {
                tr("12 bands   ·   Drag to adjust   ·   Double-click to reset   ·   Arrow keys for fine tuning")
            } else {
                tr("6 bands   ·   Drag to adjust   ·   Double-click to reset")
            };
            text(ui, hint, hint_text, 12.5, Weight::Regular, MUTED);
        }
        if chip(ui, "eq-response", sub(b, response_x, 0., response_w, 30.), response_label, 13., self.v.eq.response) {
            self.v.eq.response ^= true;
            self.v.eq.levels.clear();
            ui.ctx.request_repaint();
        }
        if chip(ui, "eq-spectrum", sub(b, spectrum_x, 0., spectrum_w, 30.), spectrum_label, 13., spectrum) {
            self.extra.eq_no_spectrum = spectrum;
            self.v.eq.levels.clear();
            persist = true;
        }

        let b = line(352. + view, 36.);
        let mut auto = !manual;
        let amp = self.player.equalizer().preamp_db();
        let auto_label = tr("Auto preamp");
        let x = 72. + ui.ctx.measure(auto_label, 14., Weight::Semibold).x;
        text(ui, sub(b, 60., 0., x - 60., 36.), auto_label, 14., Weight::Semibold, WHITE);
        if switch(ui, "auto-preamp", sub(b, 0., 0., x - 8., 36.), &mut auto, auto_label) {
            if auto {
                self.v.eq.manual = self.extra.eq_preamp;
            }
            self.extra.eq_preamp = (!auto).then(|| self.v.eq.manual.unwrap_or((amp * 2.).round() * 0.5));
            self.extra.edited();
        }
        let mut value = self.extra.eq_preamp.unwrap_or(amp);
        text(ui, sub(b, x, 0., 68., 36.), &format!("{} dB", signed(value)), 14., Weight::Medium, WHITE);
        if manual {
            let a = if narrow { sub(b, 0., 38., w, 32.) } else { sub(b, x + 68., 2., (w - x - 174.).min(320.), 32.) };
            let r = ui.in_rect("eq-trim", a, |ui| {
                ui.add(Slider::new(&mut value, -18.0..=6.).width(a.width()).scale(0.59).step(0.5).tint(WHITE).track_color(Color::white(0.18)))
            });
            ui.ctx.access_label(r.id, tr("Preamp"));
            held |= r.held;
            if r.changed() {
                self.extra.eq_preamp = Some(value);
                self.extra.edited();
            }
        }
        // The switch says it too where there is no room.
        if self.extra.eq_enabled || !tiny {
            right(
                ui,
                sub(b, w - 98., 0., 98., 36.),
                if self.extra.eq_enabled { tr("Limiter on") } else { tr("Equalizer off") },
                13.,
                Weight::Medium,
                MUTED,
            );
        }

        let b = line(392. + view + trim, 36.);
        text(ui, sub(b, 0., 0., 52., 36.), tr("Effect"), 14., Weight::Semibold, WHITE);
        let mut effect = EqEffect::from_index(self.extra.eq_effect as usize).index();
        let effect_names: Vec<&str> = EqEffect::ALL.iter().map(|e| tr(e.label())).collect();
        if picker(ui, "eq-effect", sub(b, 60., 0., 172., 36.), &mut effect, &effect_names) {
            self.extra.eq_effect = effect as u8;
        }
        let fx = EqEffect::ALL.get(effect).copied().unwrap_or(EqEffect::None);
        let fx_color = if fx != EqEffect::None && self.extra.eq_enabled { accent_color() } else { MUTED };
        text(ui, sub(b, 244., 0., if tiny { 0. } else { (w - 244.).max(0.) }, 36.), effect_hint(fx), 12.5, Weight::Regular, fx_color);

        if before != self.extra.profile() {
            if !self.v.eq.dragging {
                self.v.eq.undo = Some(before);
                self.v.eq.redo = swapping && !self.v.eq.redo;
            }
            self.player.equalizer().configure(self.extra.eq_config());
            persist |= !held;
            ui.ctx.request_repaint();
        }
        persist |= self.v.eq.dragging && !held;
        self.v.eq.dragging = held;
        if persist {
            self.save()
        }
    }

    fn preset_editor(&mut self, ui: &mut Ui, a: Rect) -> bool {
        let w = a.width();
        let close = icon(
            ui,
            "eq-cancel",
            sub(a, w - 36., 1., 36., 36.),
            Icon::Close,
            tr("Cancel"),
            false,
        );
        if close {
            self.v.eq.naming = false;
            self.v.eq.deleting = None;
        } else if let Some(n) = self.v.eq.deleting.clone() {
            let question = tf("Delete “{name}”?", &[("name", &n)]);
            text(
                ui,
                sub(a, 0., 0., w - 144., 38.),
                &question,
                14.,
                Weight::Medium,
                WHITE,
            );
            if pill(
                ui,
                "confirm-delete",
                sub(a, w - 138., 1., 94., 36.),
                tr("Delete"),
                None,
                false,
            ) {
                self.extra.eq_saved.retain(|(name, _)| name != &n);
                if self.extra.eq_name.as_ref() == Some(&n) {
                    self.extra.eq_name = None;
                }
                self.v.eq.deleting = None;
                return true;
            }
        } else if self.v.eq.naming {
            let r = ui.in_rect("eq-name", sub(a, 0., 0., w - 156., 40.), |ui| {
                ui.add(
                    TextEdit::new(&mut self.v.eq.name)
                        .hint(tr("Preset name"))
                        .width(w - 156.),
                )
            });
            self.v.editing |= r.focused;
            // Enter takes the focus from the field before it gets here.
            let typing = std::mem::replace(&mut self.v.eq.typing, r.focused);
            let name = self.v.eq.name.trim();
            let exists = self
                .extra
                .eq_saved
                .iter()
                .position(|(n, _)| n.eq_ignore_ascii_case(name));
            let clicked = pill(
                ui,
                "eq-save",
                sub(a, w - 148., 1., 104., 36.),
                if exists.is_some() { tr("Replace") } else { tr("Save") },
                Some(Icon::Check),
                true,
            );
            if clicked || (typing && exists.is_none() && ui.ctx.input.take_key(Key::Enter)) {
                if name.is_empty()
                    || name.chars().count() > 24
                    || name.chars().any(char::is_control)
                {
                    ui.ctx
                        .toast(Some(Icon::Warning), tr("Enter a name of 1–24 characters"));
                } else if EQ_PRESETS.iter().any(|(s, _)| s.eq_ignore_ascii_case(name))
                    || name.eq_ignore_ascii_case("custom")
                {
                    ui.ctx
                        .toast(Some(Icon::Warning), tr("Choose a different preset name"));
                } else {
                    let entry = (name.to_owned(), self.extra.profile().curve);
                    if let Some(i) = exists {
                        self.extra.eq_saved[i] = entry
                    } else {
                        self.extra.eq_saved.push(entry)
                    }
                    self.extra.eq_name = Some(name.to_owned());
                    self.extra.eq_preset = EQ_CUSTOM;
                    self.v.eq.naming = false;
                    ui.ctx.toast(Some(Icon::Check), tr("Preset saved"));
                    return true;
                }
            }
        }
        false
    }

    /// White is what you set, violet is what plays.
    fn chart(&mut self, ui: &mut Ui, a: Rect, cfg: &mut EqConfig, dim: f32, held: &mut bool) -> bool {
        let indices: &[usize] = if self.extra.eq_pro { &ALL } else { &BASIC };
        let graph = sub(a, 32., 24., a.width() - 32., 156.);
        self.live_bars(ui, graph, indices);
        for (label, y) in [("dB", graph.top() - 24.), ("Hz", graph.bottom() + 6.)] {
            text(ui, rect(a.left(), y, 32., 20.), label, 12., Weight::Medium, MUTED);
        }
        if self.v.eq.response {
            let rate = self.player.equalizer().sample_rate();
            if !matches!(&self.v.eq.measured, Some((c, hz, _)) if c == cfg && *hz == rate) {
                let freqs: Vec<_> = (0..=256).map(|k| log_hz(k as f32 / 256.)).collect();
                let mut values = vec![0.; freqs.len()];
                cfg.response_db(rate as f32, &freqs, &mut values);
                self.v.eq.measured = Some((*cfg, rate, values));
            }
            if let Some((_, _, values)) = &self.v.eq.measured {
                response_plot(ui, graph, values, dim, &mut self.v.eq.inspected);
            }
            return false;
        }
        let scale = grid(ui, graph, EQ_MAX_DB);
        let (dx, mid) = (graph.width() / indices.len() as f32, graph.center().y);
        let mut changed = false;
        let mut points = Vec::with_capacity(indices.len());
        for (k, &i) in indices.iter().enumerate() {
            let x = graph.left() + (k as f32 + 0.5) * dx;
            let id = ui.make_id(("eq-point", i));
            let hit = Rect::from_center_size(vec2(x, mid), vec2(dx - 1., graph.height() + 24.));
            let r = ui.interact(id, hit, Sense::Drag);
            ui.focusable(id);
            let mut v = cfg.gains[i];
            if r.pressed {
                self.v.eq.ignore_drag =
                    (r.double_clicked && self.v.eq.last_press == Some(i)).then_some(i);
                self.v.eq.last_press = Some(i);
                // Taken by its point it does not jump, elsewhere the point comes to the hand.
                let off = r.pointer.map_or(0., |p| p.y - (mid - v * scale));
                self.v.eq.grab = if off.abs() <= GRAB { off } else { 0. };
            }
            let mut step = 0.5;
            if r.secondary_clicked || (r.held && self.v.eq.ignore_drag == Some(i)) {
                v = 0.;
            } else if (r.held || r.pressed) && (r.pressed || r.delta != Vec2::ZERO) {
                if let Some(pointer) = r.pointer {
                    v = (mid - pointer.y + self.v.eq.grab) / scale;
                    step = 0.1;
                    // Zero is easy to hit.
                    if v.abs() < 0.2 {
                        v = 0.
                    }
                }
            }
            if r.focused {
                if ui.ctx.input.take_key(Key::Up) || ui.ctx.input.take_key(Key::Right) {
                    v += 0.5;
                }
                if ui.ctx.input.take_key(Key::Down) || ui.ctx.input.take_key(Key::Left) {
                    v -= 0.5;
                }
                if ui.ctx.input.take_key(Key::Delete) {
                    v = 0.;
                }
            }
            if let Some(number) = ui.ctx.take_access_number(id) {
                v = number as f32;
            }
            if v != cfg.gains[i] {
                v = (v.clamp(-EQ_MAX_DB, EQ_MAX_DB) / step).round() / (1f32 / step).round();
                changed |= v != cfg.gains[i];
                cfg.gains[i] = v;
            }
            if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Slider, hit) {
                let label = tf("{rate} Hz equalizer", &[("rate", &PRO_FREQ[i].to_string())]);
                n.label(label).numeric(v as f64, -6., 6., Some(0.5));
            }
            *held |= r.held;
            if r.hovered || r.held {
                ui.ctx.cursor = rust_glass::context::Cursor::Grab;
            }
            let hot = ui.ctx.animate_bool(id.with("hover"), r.hovered || r.held, Tuning::SNAP);
            let down = press(ui, &r);
            let value_id = id.with("db");
            if r.held || self.extra.reduce {
                ui.ctx.set(value_id, rust_glass::animation::Spring::new(v));
            }
            let gain = ui.ctx.animate(value_id, v, Tuning::new(0.26, 0.95)).clamp(-EQ_MAX_DB, EQ_MAX_DB);
            points.push((vec2(x, mid - gain * scale), hot, down));
            ui.focus_ring(id, Rect::from_center_size(vec2(x, mid - gain * scale), Vec2::splat(20.)), 10.);
            // Too narrow for a number each: one at a time, and every other frequency.
            let tight = dx < 34.;
            if !tight {
                let size = if dx < 43. { 11.5 } else { 12.5 };
                center(ui, rect(x - 24., graph.top() - 24., 48., 20.), &signed(v), size, Weight::Semibold, if v == 0. || !self.extra.eq_enabled { MUTED } else { WHITE });
            } else if r.hovered || r.held {
                readout(ui, graph, x, PRO_FREQ[i], v);
            }
            if !tight || k % 2 == 0 {
                center(ui, rect(x - 24., graph.bottom() + 6., 48., 20.), LABELS[i], 12., Weight::Medium, muted_color().lerp(WHITE, hot));
            }
        }
        for (at, hot, _) in &points {
            ui.painter().fill(rect(at.x - 0.5, graph.top() + 6., 1., graph.height() - 12.), 0., Color::white(0.05 + 0.13 * hot));
        }
        let line: Vec<_> = points.iter().map(|p| p.0).collect();
        shape(ui, graph, &through(&line, graph), dim);
        for (at, hot, down) in points {
            let size = 13. + 4. * hot - 2. * down;
            let mut p = ui.painter();
            p.fill(Rect::from_center_size(at, Vec2::splat(size + 12.)), Corner::Capsule, accent_color().fade(0.28 * hot));
            let dot = Rect::from_center_size(at, Vec2::splat(size));
            p.shadow(dot, Corner::Capsule, 5., Color::black(0.4 * dim));
            // Opaque also when off, or the line would show through.
            let off = Color::hex(if css::spotify() { 0x8a8796 } else { 0x8e8e93 });
            p.fill(dot, Corner::Capsule, off.lerp(WHITE, (dim - 0.48) / 0.52));
        }
        changed
    }

    /// Five spectrum samples per band, faint behind the curve.
    fn live_bars(&mut self, ui: &mut Ui, graph: Rect, indices: &[usize]) {
        // Connect reports remote playback progress but supplies no audio samples.
        if self.extra.eq_no_spectrum || self.remote_target().is_some() || !graph.intersects(&ui.clip) {
            return;
        }
        let live = self.audio.is_playing();
        let awake = ui.ctx.animate_bool(ui.make_id("eq-awake"), live, Tuning::SNAP);
        let bars = indices.len() * 5;
        let fresh = self.v.eq.levels.len() != bars;
        self.v.eq.levels.resize(bars, 0.);
        if live {
            let period = if self.extra.eco || self.extra.reduce { 0.085 } else { 0.033 };
            let t = ui.ctx.time;
            if t - self.v.eq.sampled >= period || fresh {
                let edges: Vec<_> = (0..=bars)
                    .map(|k| {
                        if self.v.eq.response {
                            log_hz(k as f32 / bars as f32)
                        } else {
                            frequency(indices, k as f32 / 5. - 0.5)
                        }
                    })
                    .collect();
                self.v.eq.spectrum.get_or_insert_with(Default::default).read(self.player.equalizer(), &edges, &mut self.v.eq.levels);
                self.v.eq.sampled = t;
            }
            ui.ctx.request_repaint_after(Duration::from_secs_f64((period - (t - self.v.eq.sampled)).max(0.001)));
        }
        let pitch = graph.width() / bars as f32;
        let width = (pitch * 0.62).min(10.);
        let floor = graph.bottom() - 6.;
        let range = graph.height() - 12.;
        for (i, v) in self.v.eq.levels.iter().enumerate() {
            let target = if live { *v } else { 0. };
            let level = if self.extra.reduce { target } else {
                ui.ctx.animate(ui.make_id(("spectrum", bars, i)), target, Tuning::new(0.14, 1.)) * awake
            }.clamp(0., 1.);
            let height = (level * range).max(1.5);
            let x = graph.left() + (i as f32 + 0.5) * pitch;
            ui.painter().gradient(rect(x - width * 0.5, floor - height, width, height),
                Corner::Capsule, Color::white(0.05 + 0.2 * level),
                Color::white(0.04), vec2(0., 1.));
        }
    }
}
/// A switch that also takes clicks on the rest of `a`: alone it is only 27 high.
fn switch(ui: &mut Ui, key: &str, a: Rect, on: &mut bool, label: &str) -> bool {
    let before = *on;
    let line = ui.interact(ui.make_id((key, "line")), a, Sense::Click);
    if line.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer
    }
    *on ^= line.clicked();
    let r = ui.in_rect(key, sub(a, 0., 4.5, 52., 27.5), |ui| ui.add(Toggle::new(on).scale(0.86).tint(accent_color())));
    ui.ctx.access_label(r.id, label);
    before != *on
}
fn picker(ui: &mut Ui, key: &str, a: Rect, selected: &mut usize, options: &[&str]) -> bool {
    let most = (ui.ctx.screen.height() * 0.48).min(368.);
    ui.in_rect(key, a, |ui| ComboBox::new(selected, options).width(a.width()).max_height(most).show(ui))
}
fn undo_button(ui: &mut Ui, a: Rect, redo: bool) -> bool {
    let label = if redo { tr("Redo") } else { tr("Undo") };
    let (r, hot) = hit(ui, "eq-undo", a, label);
    let scale = (1. - 0.1 * press(ui, &r)) * if redo { -1. } else { 1. };
    let point = |x: f32, y: f32| a.center() + vec2(x * scale, y);
    let c = muted_color().lerp(WHITE, hot);
    let mut p = ui.painter();
    p.fill(a, Corner::Capsule, Color::white(0.1 * hot));
    for (x, y) in [(-3., -8.), (-3., 0.), (2., -4.)] {
        p.line(point(-7., -4.), point(x, y), 1.9, c);
    }
    let mut prev = point(2., -4.);
    for i in 1..=12 {
        let t = std::f32::consts::PI * i as f32 / 12.;
        let next = point(2. + 5. * t.sin(), 1. - 5. * t.cos());
        p.line(prev, next, 1.9, c);
        prev = next;
    }
    p.line(prev, point(-4., 6.), 1.9, c);
    if r.hovered {
        tooltip(ui.ctx, r.id, a, label)
    }
    r.clicked()
}
fn log_hz(t: f32) -> f32 {
    20. * 1000f32.powf(t)
}
/// Lines from `-span` to `span` decibels. Returns the points per decibel; a thumb at either end
/// stays inside of `g`.
fn grid(ui: &mut Ui, g: Rect, span: f32) -> f32 {
    let scale = (g.height() * 0.5 - 6.) / span;
    for i in -2..=2 {
        let v = i as f32 * span / 2.;
        let y = g.center().y - v * scale;
        let opacity = match i { -2 => 0.24, 0 => 0.17, _ => 0.065 };
        ui.painter().fill(rect(g.left(), y.round(), g.width(), 1.), 0., Color::white(opacity));
        if i % 2 == 0 {
            text(ui, rect(g.left() - 32., y - 10., 32., 20.), &signed(v), 12., Weight::Medium, MUTED);
        }
    }
    scale
}
/// A smooth line through `points`, which goes on level to both edges of `g`. Between two of them it
/// never leaves their range, so nothing seems louder than it was set.
fn through(points: &[Vec2], g: Rect) -> Vec<Vec2> {
    let slope: Vec<f32> = points.windows(2).map(|p| (p[1].y - p[0].y) / (p[1].x - p[0].x)).collect();
    let tangent = |i: usize| match (i.checked_sub(1).map(|i| slope[i]), slope.get(i)) {
        (Some(a), Some(&b)) if a * b > 0. => 2. * a * b / (a + b),
        _ => 0.,
    };
    let mut out = vec![vec2(g.left(), points[0].y)];
    for (i, p) in points.windows(2).enumerate() {
        let (a, b, w) = (p[0], p[1], p[1].x - p[0].x);
        let steps = (w / 4.).ceil().max(1.) as usize;
        for n in 0..steps {
            let t = n as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            let y = a.y * (2. * t3 - 3. * t2 + 1.) + b.y * (3. * t2 - 2. * t3) + w * (tangent(i) * (t3 - 2. * t2 + t) + tangent(i + 1) * (t3 - t2));
            out.push(vec2(a.x + w * t, y))
        }
    }
    out.extend(points.last());
    out.push(vec2(g.right(), points[points.len() - 1].y));
    out
}
/// The line and the light below it.
fn shape(ui: &mut Ui, g: Rect, line: &[Vec2], dim: f32) {
    let off = Color::hex(if css::spotify() { 0x6c697a } else { 0x77777c });
    let color = off.lerp(accent_color(), ((dim - 0.48) / 0.52).clamp(0., 1.));
    let step = 2f32.max(1. / ui.ctx.pixels_per_point);
    let mut p = ui.painter();
    let (mut x, mut n) = (g.left(), 0);
    while x < g.right() - 0.01 {
        let w = step.min(g.right() - x);
        while n + 2 < line.len() && line[n + 1].x < x + w * 0.5 {
            n += 1
        }
        let (a, b) = (line[n], line[n + 1]);
        let t = ((x + w * 0.5 - a.x) / (b.x - a.x).max(0.001)).clamp(0., 1.);
        let y = lerp(a.y, b.y, t);
        p.gradient(rect(x, y, w, (g.bottom() - y).max(0.)), 0., color.fade(0.34 * dim), color.fade(0.02), vec2(0., 1.));
        x += w
    }
    // Opaque also when off: the round ends of see-through segments would show as beads.
    for l in line.windows(2) {
        p.line(l[0], l[1], 2.5, color);
    }
}
fn response_plot(ui: &mut Ui, g: Rect, values: &[f32], dim: f32, inspected: &mut Option<usize>) {
    let scale = grid(ui, g, (values.iter().map(|v| v.abs()).fold(6., f32::max) / 6.).ceil() * 6.);
    for f in [20., 50., 100., 200., 500., 1000., 2000., 5000., 10000., 20000.] {
        if f > 10000. && g.width() < 420. {
            break;
        }
        let x = g.left() + (f / 20f32).log10() / 3. * g.width();
        let label = if f >= 1000. { format!("{}k", f / 1000.) } else { f.to_string() };
        let label_x = if g.left() + 8. <= g.right() - 12. {
            x.clamp(g.left() + 8., g.right() - 12.)
        } else {
            g.center().x
        };
        center(ui, rect(label_x - 20., g.bottom() + 6., 40., 20.), &label, 12., Weight::Medium, MUTED);
    }
    let point = |i: usize| vec2(g.left() + g.width() * i as f32 / 256., g.center().y - values[i] * scale);
    shape(ui, g, &(0..values.len()).map(point).collect::<Vec<_>>(), dim);
    let id = ui.make_id("eq-inspect");
    let r = ui.interact(id, g, Sense::Hover);
    ui.focusable(id);
    let mut i = inspected.unwrap_or(145);
    if let Some(pos) = r.pointer.filter(|_| r.hovered) {
        i = (((pos.x - g.left()) / g.width()).clamp(0., 1.) * 256.).round() as usize;
    }
    let before = i;
    if r.focused {
        i = (i + 4 * ui.ctx.input.take_key(Key::Right) as usize).min(256);
        i = i.saturating_sub(4 * ui.ctx.input.take_key(Key::Left) as usize);
    }
    if let Some(hz) = ui.ctx.take_access_number(id) {
        i = ((hz.clamp(20., 20000.) / 20.).log10() / 3. * 256.).round() as usize;
    }
    *inspected = Some(i);
    let hz = log_hz(i as f32 / 256.);
    if let Some(n) = ui.access(id, rust_glass::accessibility::Role::Slider, g) {
        n.label(tr("Frequency response")).numeric(hz as f64, 20., 20000., None).value(level(hz, values[i]));
    }
    let read_at = id.with("readout");
    if i != before {
        ui.ctx.set(read_at, ui.ctx.time);
    }
    let adjusting = r.focused && ui.ctx.try_get::<f64>(read_at).is_some_and(|at| ui.ctx.time - at < 1.);
    if adjusting {
        ui.ctx.request_repaint_after(Duration::from_millis(100));
    }
    if r.hovered || adjusting {
        let v = point(i);
        let dot = Rect::from_center_size(v, Vec2::splat(8.));
        ui.painter().fill(rect(v.x - 0.5, g.top(), 1., g.height()), 0., Color::white(0.36));
        ui.painter().fill(dot, Corner::Capsule, WHITE);
        readout(ui, g, v.x, hz, values[i]);
    } else {
        center(
            ui,
            rect(g.left(), g.top() - 24., g.width(), 20.),
            tr("Hover to inspect gain"),
            12.,
            Weight::Medium,
            MUTED,
        );
    }
}
fn level(hz: f32, db: f32) -> String {
    format!("{hz:.0} Hz, {} dB", signed(db))
}
fn readout(ui: &mut Ui, g: Rect, x: f32, hz: f32, db: f32) {
    let x = if g.left() + 70. <= g.right() - 70. {
        x.clamp(g.left() + 70., g.right() - 70.)
    } else {
        g.center().x
    };
    center(ui, rect(x - 70., g.top() - 24., 140., 20.), &level(hz, db), 12.5, Weight::Semibold, WHITE);
}
fn frequency(indices: &[usize], x: f32) -> f32 {
    let i = (x.floor().max(0.) as usize).min(indices.len() - 2);
    let a = PRO_FREQ[indices[i]];
    let b = PRO_FREQ[indices[i + 1]];
    (a * (b / a).powf(x - i as f32)).clamp(16., 22000.)
}
