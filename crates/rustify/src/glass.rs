//! What the listener changes about the glass in the settings.
use super::*;

const MOST_BLUR: f32 = 56.;
/// Corner radius of the panels. The most is half of the player's height, so its ends are round.
const ROUND: (f32, f32) = (4., 42.);

/// The one glass there is: clear, with an even hairline for an edge and a soft shadow. It still bends
/// what lies behind its rim, but nothing glows, glitters or breaks into colors.
const THICK: Material = Material {
    refraction: 26.,
    depth: 20.,
    outer_refraction: 0.,
    dispersion: 0.,
    dark_range: (0.15, 0.34),
    saturation: 1.35,
    rim: 0.34,
    rim_width: 0.7,
    rim_base: 0.6,
    dark_edge: 0.,
    light_spill: 0.,
    inner_glow: 0.,
    inner_shadow: 0.,
    shadow: 0.2,
    shadow_radius: 26.,
    shadow_y: 8.,
    shadow_tint: 0.,
    ..Material::THICK
};
/// The same for controls.
const REGULAR: Material = Material { refraction: 14., depth: 12., shadow: 0.1, shadow_radius: 12., shadow_y: 4., ..THICK };

/// The glass of the version that is shown, for panels and for controls. The Spotify version paints
/// it flat.
pub fn materials() -> (Material, Material) {
    if css::spotify() { (Material::THICK, Material::REGULAR) } else { (THICK, REGULAR) }
}

/// Everything is in percent. `None` is what the interface, or the listener's own style, says.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GlassStyle {
    pub clear: Option<u8>,
    pub blur: Option<u8>,
    /// How much the edge bends and shines. 50 is as usual.
    pub bend: Option<u8>,
    pub shine: Option<u8>,
    pub round: Option<u8>,
}
/// Name, field, and the percentage while the field is empty.
type Slot = (&'static str, fn(&mut GlassStyle) -> &mut Option<u8>, fn(&Theme) -> f32);

impl GlassStyle {
    pub const PRESETS: [(&'static str, Self); 3] = [
        ("Clear|glass", Self { clear: Some(100), blur: Some(20), bend: Some(75), shine: Some(65), round: None }),
        ("Default|glass", Self { clear: None, blur: None, bend: None, shine: None, round: None }),
        ("Tinted|glass", Self { clear: Some(15), blur: Some(80), bend: Some(35), shine: Some(40), round: None }),
    ];
    pub const SLIDERS: [Slot; 5] = [
        ("Transparency", |g| &mut g.clear, |t| (1. - t.glass_tint) * 100.),
        ("Blur", |g| &mut g.blur, |t| t.thick.blur / MOST_BLUR * 100.),
        ("Refraction", |g| &mut g.bend, |_| css::active().refraction.unwrap_or(1.) * 50.),
        ("Edge highlights", |g| &mut g.shine, |_| css::active().edge_light.unwrap_or(1.) * 50.),
        ("Rounded corners", |g| &mut g.round, |_| ((css::active().radius.unwrap_or(Look::default().radius) - ROUND.0) / (ROUND.1 - ROUND.0)).max(0.) * 100.),
    ];
    pub fn radius(&self) -> Option<f32> {
        self.round.map(|p| ROUND.0 + part(p) * (ROUND.1 - ROUND.0))
    }
    /// Comes after the listener's own style, so that the sliders work with one too.
    pub fn apply(&self, ctx: &mut Context) {
        let theme = &mut ctx.theme;
        if let Some(p) = self.clear {
            theme.glass_tint = 1. - part(p)
        }
        if let Some(p) = self.blur {
            theme.thick.blur = part(p) * MOST_BLUR;
            theme.regular.blur = theme.thick.blur * 0.75
        }
        let own = css::active();
        let [bend, shine] = [(self.bend, own.refraction), (self.shine, own.edge_light)].map(|(p, own)| p.map(|p| part(p) * 2.).or(own).unwrap_or(1.));
        let (thick, regular) = materials();
        for (m, usual) in [(&mut theme.thick, thick), (&mut theme.regular, regular)] {
            m.refraction = usual.refraction * bend;
            m.outer_refraction = usual.outer_refraction * bend;
            m.dispersion = usual.dispersion * bend;
            m.rim = usual.rim * shine;
            m.rim_base = usual.rim_base * shine;
            m.light_spill = usual.light_spill * shine;
            m.inner_glow = usual.inner_glow * shine
        }
    }
}
fn part(percent: u8) -> f32 {
    percent.min(100) as f32 / 100.
}

#[test]
fn untouched_glass_is_the_usual_one() {
    let mut ctx = Context::default();
    Look::default().apply(&mut ctx);
    let before = ctx.theme.clone();
    GlassStyle::default().apply(&mut ctx);
    assert_eq!(ctx.theme, before);
    let (_, clear) = GlassStyle::PRESETS[0];
    clear.apply(&mut ctx);
    assert_eq!(ctx.theme.glass_tint, 0.);
    assert!(ctx.theme.thick.blur < before.thick.blur && ctx.theme.thick.refraction > before.thick.refraction);
    // What was changed is taken back again, also when the program did not start in between.
    GlassStyle::default().apply(&mut ctx);
    assert_eq!(ctx.theme.thick.refraction, before.thick.refraction);
    assert_eq!(GlassStyle { round: Some(255), ..clear }.radius(), Some(ROUND.1));
    let saved = serde_json::to_string(&clear).unwrap();
    assert_eq!(serde_json::from_str::<GlassStyle>(&saved).unwrap(), clear);
}
