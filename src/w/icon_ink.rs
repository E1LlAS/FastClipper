//! Accent ink for ordinary UI glyphs only. The caller qualifies the real
//! backdrop(s); this module never recolors labels, status, artwork, or brands.
use egui::{Color32, Rgba};
use super::{contrast_ratio, relative_luminance};

pub(super) const NORMAL: f32 = 3.5;
pub(super) const PRIMARY: f32 = 4.5;
const SEPARATION: u8 = 22;

fn separated(a: Color32, b: Color32) -> bool {
    [a.r().abs_diff(b.r()), a.g().abs_diff(b.g()), a.b().abs_diff(b.b())]
        .into_iter().max().is_some_and(|distance| distance >= SEPARATION)
}

fn distance_sq(a: Color32, b: Color32) -> u32 {
    [a.r().abs_diff(b.r()), a.g().abs_diff(b.g()), a.b().abs_diff(b.b())]
        .into_iter().map(|d| u32::from(d).pow(2)).sum()
}

/// Solve on two neutral rays from the actual accent in linear light. This
/// keeps hue (the offsets among channels scale together), brightens Cobalt
/// against dark surfaces, and darkens Amber, Honey and Lime on light ones.
pub(super) fn fit(accent: Color32, neutral: Color32, surfaces: &[Color32], minimum: f32) -> Option<Color32> {
    let ok = |c| surfaces.iter().all(|&b| contrast_ratio(c, b) >= minimum);
    if separated(accent, neutral) && ok(accent) {
        return Some(accent);
    }
    let y = relative_luminance(accent);
    let linear = Rgba::from(accent);
    let at = |target: f32| {
        let map = |component: f32| {
            if target < y {
                component * (target / y.max(f32::EPSILON))
            } else {
                component + (1.0 - component) * ((target - y) / (1.0 - y).max(f32::EPSILON))
            }
        };
        Color32::from(Rgba::from_rgb(map(linear.r()), map(linear.g()), map(linear.b())))
    };
    let mut best = None::<(u32, Color32)>;
    let mut closest = None::<(u32, Color32)>;
    for ratio in [minimum + 0.06, minimum] {
        let upper_dark = surfaces.iter().map(|&b| (relative_luminance(b) + 0.05) / ratio - 0.05)
            .fold(1.0_f32, f32::min);
        let lower_light = surfaces.iter().map(|&b| ratio * (relative_luminance(b) + 0.05) - 0.05)
            .fold(0.0_f32, f32::max);
        for (lower, upper, near_backdrop) in [(0.0, upper_dark, upper_dark), (lower_light, 1.0, lower_light)] {
            if lower > upper { continue; }
            let nearest = y.clamp(lower, upper);
            // If e.g. a monochrome accent and its label are both white,
            // prefer the nearest recognizably separate gray on the same ray.
            for mix in [0.0, 0.30, 0.60, 1.0] {
                let c = at(nearest + (near_backdrop - nearest) * mix);
                if !ok(c) { continue; }
                let score = distance_sq(c, accent);
                if separated(c, neutral) && best.is_none_or(|(d, _)| score < d) {
                    best = Some((score, c));
                }
                if closest.is_none_or(|(d, _)| score < d) {
                    closest = Some((score, c));
                }
            }
        }
        if let Some((_, c)) = best { return Some(c); }
    }
    closest.map(|(_, c)| c)
}

/// Apply only to a functional icon's foreground, before its existing animation.
pub(super) fn resolve(accent: Color32, neutral: Color32, range: &[Color32], current: Color32, primary: bool) -> Color32 {
    let minimum = if primary { PRIMARY } else { NORMAL };
    fit(accent, neutral, range, minimum)
        .or_else(|| fit(accent, neutral, &[current], minimum))
        .unwrap_or_else(|| {
            if contrast_ratio(neutral, current) >= minimum { neutral }
            else if contrast_ratio(Color32::WHITE, current) > contrast_ratio(Color32::BLACK, current) { Color32::WHITE }
            else { Color32::BLACK }
        })
}

pub(super) fn protected(glyph: char) -> bool {
    matches!(glyph,
        // Platform marks, alert/status, stop/pause, delete/close and censorship.
        '\u{e4fc}' | '\u{e5ce}' | '\u{e398}' |
        '\u{e4e0}' | '\u{e4e2}' | '\u{e4e6}' | '\u{e46c}' | '\u{e39e}' |
        '\u{e4a6}' | '\u{e4f6}' | '\u{e4f8}' | '\u{e4fa}' | '\u{ec54}' |
        '\u{eb56}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store, w};

    #[test]
    fn icon_ink_keeps_all_presets_and_custom_tones_legible_in_every_appearance() {
        let accents = [
            ("azure","529ef4"), ("fuchsia","bb35a0"), ("indigo","1d49a7"), ("spectrum","fbbc04"),
            ("mono","ffffff"), ("scarlet","f10200"), ("honey","f7cf46"), ("lime","c5d95e"),
            ("","006d72"), ("","141418"), ("","eeeeea"), ("","ff5fc6"),
        ];
        for (id, value) in accents {
            for theme in ["dark","oled","light","glass_dark","glass_light"] {
                let cfg = store::Config { accent_preset:id.into(), accent:value.into(), ..Default::default() };
                let p = w::configured(theme, &cfg);
                let ordinary = [p.card, p.soft, p.soft_hover];
                let tinted = resolve(p.accent,p.text,&ordinary,p.soft,false);
                assert!(ordinary.iter().all(|&b| contrast_ratio(tinted,b) >= NORMAL), "{theme} {id} {value}");
                assert!(separated(tinted,p.text), "ordinary icon collapses into label {theme} {id} {value}");
                let primary = [p.accent,p.accent_hover];
                let stable = fit(p.accent,p.on_accent,&primary,PRIMARY);
                if !id.is_empty() {
                    assert!(stable.is_some(), "preset cannot keep a stable tint {theme} {id}");
                }
                // Rare custom combinations straddle the luminance at which
                // black/white must change; judge against each actual frame.
                for step in 0..=4 {
                    let surface = w::lerp(primary[0],primary[1],step as f32 / 4.0);
                    let selected = resolve(p.accent,p.on_accent,&primary,surface,true);
                    assert!(contrast_ratio(selected,surface) >= PRIMARY, "selected {theme} {id} {value} frame {step}: {primary:?} {selected:?}");
                    if let Some(ink) = stable { assert_eq!(selected, ink); }
                }
                if !id.is_empty() && id != "mono" {
                    // Direction of dominant hue must survive contrast adjustment.
                    let rgb = |c: Color32| [c.r(),c.g(),c.b()];
                    let src = rgb(p.accent);
                    let dst = rgb(tinted);
                    for j in 0..3 {
                        for k in 0..3 {
                            if src[j] > src[k] { assert!(dst[j] >= dst[k], "{theme} {id}"); }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn icon_ink_excludes_platform_status_censor_and_destructive_roles() {
        for glyph in ['\u{e4fc}', '\u{e5ce}', '\u{e398}', '\u{e4e0}', '\u{eb56}', '\u{e4a6}', '\u{e46c}'] {
            assert!(protected(glyph));
        }
        for glyph in ['\u{e248}', '\u{e0f2}', '\u{e6c8}', '\u{e74e}', '\u{e5da}', '\u{e270}', '\u{eae0}', '\u{e210}'] {
            assert!(!protected(glyph));
        }
    }

    #[test]
    fn icon_ink_does_not_recolor_label_disabled_platform_or_danger_paint() {
        let cfg = store::Config { accent_preset: "indigo".into(), accent: "1d49a7".into(), ..Default::default() };
        let p = w::configured("dark", &cfg);
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            w::button(ui, &p, "Найти ролик", w::Kind::Soft);
            w::button_dim(ui, &p, "Видео", w::Kind::Soft, false, false);
            w::button(ui, &p, "Удалить", w::Kind::Danger);
            w::button(ui, &p, "YouTube", w::Kind::Soft);
        });
        out.textures_delta.clear();
        let ink = |candidate: &str| out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == candidate =>
                t.galley.job.sections.first().map(|section| section.format.color),
            _ => None,
        }).unwrap_or_else(|| panic!("missing painted text: {candidate}"));
        let mark = |label:&str| {
            let at = out.shapes.iter().position(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.job.text == label)).unwrap();
            out.shapes[..at].iter().rev().take_while(|s| !matches!(s.shape,egui::Shape::Text(_)))
                .find_map(|s| match &s.shape {
                    egui::Shape::LineSegment{stroke,..} => Some(stroke.color),
                    // A filled pivot uses its fill as ink. A ring uses its stroke.
                    egui::Shape::Circle(c) if c.stroke.is_empty() => Some(c.fill),
                    egui::Shape::Circle(c) => Some(c.stroke.color),
                    egui::Shape::Path(p) if p.stroke.is_empty() => Some(p.fill),
                    egui::Shape::Path(p) => match &p.stroke.color {
                        egui::epaint::ColorMode::Solid(c) => Some(*c),
                        _=>None,
                    },
                    _=>None
                }).unwrap_or_else(||panic!("missing mark {label}"))
        };
        let own=mark("Найти ролик");
        assert_ne!(own, ink("Найти ролик"));
        assert_eq!(ink("Найти ролик"), p.text);
        assert!(contrast_ratio(own, p.soft) >= NORMAL);
        // A disabled painter applies opacity to the path and the label mesh.
        // LayoutJob keeps the source color for the pre-opacity contrast check.
        let rendered=out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text=="Видео"=>
                t.galley.rows.first()?.visuals.mesh.vertices.first().map(|v|v.color),
            _=>None,
        }).unwrap();
        assert_eq!(mark("Видео"), rendered);
        let disabled=ink("Видео");
        assert_eq!(disabled, w::lerp(p.card,p.text,0.61));
        assert!(contrast_ratio(disabled,p.card)>=3.0);
        assert_eq!(mark("Удалить"), ink("Удалить"));
        assert_eq!(mark("YouTube"), ink("YouTube"));
    }
}
