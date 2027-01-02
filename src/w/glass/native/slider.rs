//! A common visual for egui sliders. Native geometry still decides pointer,
//! keyboard, rounding, numeric entry and the exact handle position.
use super::*;
use egui::layers::ShapeIdx;

#[derive(Clone, Copy)]
pub(super) struct Ink {
    dot: Color32,
    rest: Color32,
    progress: Color32,
}

impl Ink {
    pub(super) fn new(p: &Pal) -> Self {
        if p.glass {
            // The glass accent comes from the wallpaper. Keep its refraction
            // visible under both segments, even on a white or black wall.
            return Self {
                dot: p.text,
                rest: p.text.gamma_multiply(if p.dark { 0.70 } else { 0.74 }),
                progress: p.text.gamma_multiply(0.94),
            };
        }
        let surfaces = [p.bg, p.card, p.field, p.side].map(relative_luminance);
        let visible = |color| {
            let l = relative_luminance(color);
            surfaces
                .iter()
                .all(|&b| (l.max(b) + 0.05) >= 3.1 * (l.min(b) + 0.05))
        };
        let adjust = |base| {
            (0..=32)
                .map(|i| lerp(base, p.text, i as f32 / 32.))
                .find(|&c| visible(c))
                .unwrap_or(p.text)
        };
        let rest = adjust(p.card);
        let mut progress = adjust(p.accent);
        if progress
            .r()
            .abs_diff(rest.r())
            .max(progress.g().abs_diff(rest.g()))
            .max(progress.b().abs_diff(rest.b()))
            < 24
        {
            progress = lerp(progress, p.text, 0.45);
        }
        Self {
            dot: p.text,
            rest,
            progress,
        }
    }
}

pub(super) fn paint(
    ui: &Ui,
    response: &Response,
    parts: &[(ShapeIdx, Rect)],
    glass: Option<&Pal>,
    fraction: f32,
) -> Option<ShapeIdx> {
    // The full rail comes first. An optional trailing fill can be the
    // exact same size at the end of the range, so match by index.
    let &(track, bar) = parts
        .iter()
        .find(|(_, r)| r.height() < 12. && r.width() >= 18.)?;
    let &(marker, knob) = parts.iter().find(|(_, r)| {
        r.height() >= 12. && r.width() < 1.25 * r.height() && bar.expand(3.).contains(r.center())
    })?;
    let ink = ui
        .ctx()
        .data(|d| d.get_temp::<Ink>(scope().with("slider")))
        .unwrap_or_else(|| {
            Ink::new(&crate::w::palette(if ui.visuals().dark_mode {
                "dark"
            } else {
                "light"
            }))
        });
    let painter = ui.painter();
    let center = knob.center();
    let rail = Rect::from_center_size(bar.center(), vec2(bar.width() - 8., 4.));
    let at = center.x.clamp(rail.left(), rail.right());
    let from = if fraction >= 1. {
        rail.left()
    } else {
        (at - (bar.width() - knob.width()).max(0.) * fraction.max(0.)).max(rail.left())
    };
    let mut layers = Vec::with_capacity(4);
    if let Some(p) = glass {
        layers.push(Face::Field(0.).shape(painter, p, rail, 2., Optical::default()));
    }
    for (rect, color) in [
        (rail.with_min_x(at), ink.rest),
        (rail.with_max_x(from), ink.rest),
        (rail.with_max_x(at).with_min_x(from), ink.progress),
    ] {
        if rect.is_positive() {
            layers.push(Shape::rect_filled(rect, 2., color));
        }
    }
    painter.set(track, Shape::Vec(layers));
    for &(idx, r) in parts {
        if idx != track && r.height() < 12. && bar.expand(0.5).contains_rect(r) {
            painter.set(idx, Shape::Noop);
        }
    }
    // The public response includes the adjacent number input. Hovering or
    // tabbing into that field must not animate or focus the slider.
    let handle = ui
        .ctx()
        .read_response(response.id)
        .filter(|r| r.enabled() && r.rect.contains(bar.center()));
    let hot = handle
        .as_ref()
        .is_some_and(|r| r.hovered() || r.is_pointer_button_down_on());
    let radius = 6. + glide(ui, response.id.with("slider-size"), f32::from(hot), 0.105);
    painter.set(marker, Shape::circle_filled(center, radius, ink.dot));
    if handle.as_ref().is_some_and(|r| r.has_focus() && !hot) {
        painter.circle_stroke(center, radius + 3., Stroke::new(1.4, ink.dot));
    }
    Some(marker)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rail_contrast_survives_custom_accents_and_refracted_backgrounds() {
        for theme in [
            "light",
            "dark",
            "oled",
            "ny",
            "ny_dark",
            "glass_light",
            "glass_dark",
        ] {
            for accent in ["", "ffffff", "000000", "f0b232", "5865f2"] {
                let p = palette_with(theme, accent, "");
                let ink = Ink::new(&p);
                for color in [ink.dot, ink.progress, ink.rest] {
                    if p.glass {
                        for surface in room_bounds(p.dark) {
                            for under in room_bounds(p.dark) {
                                let c = color.r() as u16
                                    + under.r() as u16 * (255 - color.a() as u16) / 255;
                                assert!(
                                    contrast_ratio(Color32::from_gray(c as u8), surface) >= 3.,
                                    "{theme}"
                                );
                            }
                        }
                    } else {
                        for surface in [p.bg, p.card, p.field, p.side] {
                            assert!(contrast_ratio(color, surface) >= 3., "{theme} {accent}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn focused_glass_slider_never_marks_the_adjacent_number_as_focused() {
        let ctx = egui::Context::default();
        let p = palette_with("glass_dark", "", "");
        apply_style(&ctx, &p);
        let frame = || {
            let mut rail = None;
            let mut out = ctx.run_ui(egui::RawInput { focused:true, ..Default::default() }, |ui| {
                let mut value = 42;
                let response = number(ui, egui::Slider::new(&mut value, 0..=100));
                let child = ui.ctx().read_response(response.id).unwrap();
                assert!(child.rect.right() < response.rect.right());
                rail = Some((response.id, child.rect));
            });
            out.textures_delta.clear();
            (rail.unwrap(), out.shapes)
        };
        let ((slider, _), _) = frame();
        ctx.memory_mut(|memory| memory.request_focus(slider));
        let ((_, rail), shapes) = frame();
        assert!(shapes.iter().any(|s| matches!(&s.shape, Shape::Circle(c)
            if rail.contains(c.center) && c.stroke == Stroke::new(1.4, p.text))));
        assert!(!shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r)
            if r.rect.center().x > rail.right() && r.stroke == Stroke::new(1.45, p.text))));
    }

    #[test]
    fn seek_preserves_native_hit_box_and_exact_time_with_a_single_solid_dot() {
        for theme in ["light", "dark", "glass_dark", "glass_light"] {
            let ctx = egui::Context::default();
            let mut p = palette_with(theme, "", "");
            p.glass_wall = Wall::Black;
            apply_style(&ctx, &p);
            let frame = |custom: bool, hover: Option<Pos2>| {
                let mut hit = None;
                let input = egui::RawInput {
                    focused: true,
                    events: hover.into_iter().map(egui::Event::PointerMoved).collect(),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    ui.style_mut().animation_time = 0.;
                    ui.spacing_mut().slider_width = 28.;
                    let mut pos = 1.234567;
                    let slider = egui::Slider::new(&mut pos, 0.0..=3.0)
                        .show_value(false)
                        .step_by(0.001)
                        .trailing_fill(true)
                        .clamping(egui::SliderClamping::Edits);
                    let resp = if custom {
                        number(ui, slider)
                    } else {
                        ui.add(slider)
                    };
                    assert!(!resp.changed());
                    assert_eq!(pos, 1.234567);
                    hit = Some((resp.id, resp.rect));
                });
                out.textures_delta.clear();
                if custom {
                    let dots: Vec<_> = out
                        .shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            Shape::Circle(c) if c.fill == p.text => Some(c),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(dots.len(), 1, "{theme}");
                    assert_eq!(dots[0].stroke, Stroke::NONE);
                    assert_eq!(dots[0].radius, if hover.is_some() { 7. } else { 6. });
                }
                hit.unwrap()
            };
            let native = frame(false, None);
            assert_eq!(frame(true, None), native);
            assert_eq!(frame(true, Some(native.1.center())), native);
        }
    }
}
