//! Platform colors live inside the publishing sheet, never in the app theme.
use super::*;

fn palette(p: &Pal, site: Platform) -> Pal {
    let youtube = site == Platform::YouTube;
    let paper = if youtube {
        entry::YOUTUBE_RED
    } else {
        Color32::BLACK
    };
    let ink = if youtube {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let highlight = if youtube {
        Color32::BLACK
    } else {
        entry::TIKTOK_CYAN
    };
    let wash = |opacity| w::lerp(paper, Color32::WHITE, opacity);
    Pal {
        glass_tint: Some(paper),
        dark: if p.glass { p.dark } else { !youtube },
        bg: paper,
        card: paper,
        field: wash(if youtube { 0.21 } else { 0.105 }),
        soft: wash(if youtube { 0.19 } else { 0.12 }),
        soft_hover: wash(if youtube { 0.31 } else { 0.21 }),
        border: w::lerp(paper, ink, 0.28),
        text: ink,
        muted: if youtube {
            ink
        } else {
            Color32::from_gray(211)
        },
        accent: highlight,
        accent_hover: if youtube {
            Color32::from_gray(16)
        } else {
            Color32::WHITE
        },
        on_accent: if youtube {
            Color32::WHITE
        } else {
            Color32::BLACK
        },
        sel: highlight,
        danger: if youtube {
            ink
        } else {
            Color32::from_rgb(255, 116, 144)
        },
        ok: highlight,
        ..*p
    }
}

fn controls(ui: &mut Ui, p: &Pal) {
    let v = ui.visuals_mut();
    v.dark_mode = p.text == Color32::WHITE;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.field;
    v.window_fill = p.field;
    v.window_stroke = Stroke::new(1., p.border);
    v.selection.bg_fill = w::lerp(p.field, p.accent, 0.27);
    v.selection.stroke = Stroke::new(1., p.text);
    v.text_cursor.stroke.color = p.text;
    let widgets = &mut v.widgets;
    for (state, bg) in [
        (&mut widgets.noninteractive, p.card),
        (&mut widgets.inactive, p.soft),
        (&mut widgets.hovered, p.soft_hover),
        (&mut widgets.active, p.soft_hover),
        (&mut widgets.open, p.soft_hover),
    ] {
        state.fg_stroke.color = p.text;
        state.bg_fill = bg;
        state.weak_bg_fill = bg;
        state.bg_stroke = Stroke::NONE;
    }
    if p.card == entry::YOUTUBE_RED {
        widgets.inactive.bg_stroke = Stroke::new(1., p.border);
    }
    widgets.hovered.bg_stroke = Stroke::new(1., p.border);
    widgets.active.bg_stroke = Stroke::new(1.5, p.accent);
}

pub(super) fn outline(ui: &Ui, p: &Pal, resp: &egui::Response) {
    if p.card != entry::YOUTUBE_RED || p.glass {
        return;
    }
    let ink = if resp.has_focus() {
        p.text
    } else if resp.hovered() {
        p.text.gamma_multiply(0.58)
    } else {
        p.text.gamma_multiply(0.28)
    };
    ui.painter()
        .rect_stroke(resp.rect, 8, Stroke::new(1., ink), egui::StrokeKind::Inside);
}

pub(super) fn group<R>(
    ui: &mut Ui,
    parent: &Pal,
    site: Platform,
    padding: i8,
    contents: impl FnOnce(&mut Ui, &Pal) -> R,
) -> egui::InnerResponse<R> {
    let p = palette(parent, site);
    let frame = egui::Frame::new()
        .fill(p.card)
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(padding, 8));
    let out = w::tinted_group(ui, parent, &p, frame, |ui| {
        ui.spacing_mut().item_spacing.y = if ui.clip_rect().height() < 560. {
            3.
        } else {
            4.
        };
        controls(ui, &p);
        contents(ui, &p)
    });
    let r = out.response.rect;
    if site == Platform::TikTok && ui.is_rect_visible(r) && r.is_positive() {
        let moving = w::motion(ui);
        let dt = ui.input(|i| i.stable_dt.min(0.06));
        let phase = ui.data_mut(|d| {
            let time = d.get_temp_mut_or_default::<f32>(out.response.id.with("edge-phase"));
            if moving {
                *time = (*time + dt * 0.92) % std::f32::consts::TAU;
            }
            *time
        });
        if moving {
            ui.ctx().request_repaint_after(Duration::from_millis(32));
        }
        rim(ui.painter(), r, phase);
    }
    out
}

/// One continuous antialiased edge. The two color transitions glide around
/// the corners without moving the label, clipping a highlight or flashing.
fn rim(paint: &egui::Painter, rect: Rect, phase: f32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let frame = rect.shrink(1.15);
    let radius = 12.85_f32.min(frame.height() * 0.5).min(frame.width() * 0.5);
    let inner = frame.shrink(radius);
    let mut mesh = egui::Mesh::default();
    let aa = 0.8 / paint.ctx().pixels_per_point();
    let mut push = |center: egui::Pos2, normal: Vec2| {
        let uv = (center - frame.center()) / (frame.size() * 0.5);
        let angle = uv.y.atan2(uv.x);
        let drift = (angle - phase).cos();
        let mix = (0.5 + 0.82 * (uv.x - 0.31 * uv.y + 0.55 * drift)).clamp(0., 1.);
        let band = w::lerp(
            entry::TIKTOK_CYAN,
            entry::TIKTOK_PINK,
            mix * mix * (3. - 2. * mix),
        );
        let tint = w::lerp(band, Color32::WHITE, 0.37 * drift.max(0.).powi(12));
        let idx = mesh.vertices.len() as u32;
        for (x, a) in [(-0.75 - aa, 0.), (-0.75, 1.), (0.75, 1.), (0.75 + aa, 0.)] {
            mesh.colored_vertex(center + normal * x, tint.gamma_multiply(a));
        }
        if idx >= 4 {
            for j in idx..idx + 3 {
                mesh.add_triangle(j - 4, j - 3, j);
                mesh.add_triangle(j - 3, j + 1, j);
            }
        }
    };
    let corners = [
        inner.left_top(),
        inner.right_top(),
        inner.right_bottom(),
        inner.left_bottom(),
    ];
    for (i, &at) in corners.iter().enumerate() {
        let start = PI + i as f32 * FRAC_PI_2;
        for j in 0..=10 {
            let n = Vec2::angled(start + j as f32 * FRAC_PI_2 / 10.);
            push(at + n * radius, n);
        }
        let end = corners[(i + 1) % 4];
        let normal = Vec2::angled(start + FRAC_PI_2);
        let segments = ((end - at).length() / 13.).ceil().max(12.) as usize;
        for j in 1..=segments {
            push(
                at + (end - at) * (j as f32 / segments as f32) + normal * radius,
                normal,
            );
        }
    }
    paint.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn platform_identity_is_independent_of_theme() {
        for name in [
            "light",
            "dark",
            "oled",
            "ny",
            "ny_dark",
            "glass_dark",
            "glass_light",
        ] {
            let p = w::palette(name);
            for (site, color) in [
                (Platform::YouTube, entry::YOUTUBE_RED),
                (Platform::TikTok, Color32::BLACK),
            ] {
                let ink = palette(&p, site);
                assert_eq!(ink.card, color);
                assert_eq!(ink.glass_tint, Some(color));
                assert_eq!(ink.glass, p.glass);
                assert_eq!(p.glass_tint, None);
            }
        }
    }
}
