use super::{fit_text, fmt_len};
use crate::w::{self, Pal};
use egui::{Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui, vec2};

pub(super) fn grid(
    ui: &mut Ui,
    id: Id,
    count: usize,
    h: f32,
    mut item: impl FnMut(&mut Ui, usize, Rect),
) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), h.max(40.)), Sense::hover());
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    inner.set_clip_rect(area.intersect(ui.clip_rect()));
    let cols = ((area.width() - 4.) / 249.).floor().max(2.) as usize;
    let width = ((area.width() - 18.) / cols as f32).floor();
    let height = (width - 14.) * 9. / 16. + 64.;

    inner.spacing_mut().item_spacing.y = 9.;
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(&mut inner, height, count.div_ceil(cols), |ui, range| {
            for row in range {
                let (line, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                for col in 0..cols {
                    let i = row * cols + col;
                    if i >= count {
                        break;
                    }
                    let rect = Rect::from_min_size(
                        line.min + vec2(width * col as f32, 0.),
                        vec2(width - 6., height),
                    );

                    if ui.is_rect_visible(rect) {
                        item(ui, i, rect);
                    }
                }
            }
        });
}

pub(super) struct Card<'a> {
    pub id: Id,
    pub title: &'a str,
    pub meta: &'a str,
    pub score: Option<(String, Color32)>,
    pub duration: f64,
    pub selected: bool,
    pub cover: Option<&'a egui::TextureHandle>,
}

impl Card<'_> {
    pub fn draw(self, ui: &mut Ui, p: &Pal, rect: Rect) -> egui::Response {
        let Self {
            id,
            title,
            meta,
            score,
            duration,
            selected,
            cover,
        } = self;
        let resp = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), selected, title)
        });
        let k = w::glide(ui, resp.id.with("lift"), f32::from(resp.hovered()), 0.19);
        let down = w::press_depth(ui, &resp);
        let pick = w::glide(ui, resp.id.with("pick"), f32::from(selected), 0.15);
        let paint = ui.painter_at(rect);
        if p.glass && !p.glass_opaque {
            w::paint_control_surface(&paint, rect, p, 13);
            if selected || k > 0. {
                paint.rect_stroke(
                    rect.shrink(0.8),
                    12,
                    Stroke::new(1.3, p.text.gamma_multiply((0.3 * k).max(pick * 0.86))),
                    StrokeKind::Inside,
                );
            }
        } else if pick > 0. || k > 0. {
            paint.rect_filled(rect, 12, p.soft_hover.gamma_multiply(k * (1. - pick)));
            paint.rect_filled(rect, 12, p.sel.gamma_multiply(pick));
        }
        let media = Rect::from_min_size(
            rect.min + vec2(4., 4.),
            vec2(rect.width() - 8., rect.height() - 64.),
        )
        .shrink2(vec2(2. * down, 1.125 * down))
        .translate(vec2(0., -2. * k));
        paint.rect_filled(media, 9, p.field);
        if let Some(t) = cover {
            let s = t.size_vec2();
            let fit = Rect::from_center_size(
                media.center(),
                s * (media.width() / s.x).min(media.height() / s.y),
            );
            egui::Image::new((t.id(), fit.size()))
                .corner_radius(9)
                .paint_at(ui, fit);
        } else {
            w::icon(ui, media.center(), '\u{e792}', 28., p.muted);
        }
        if k > 0. {
            paint.circle_filled(
                media.center(),
                18. + 3. * k,
                Color32::from_black_alpha((172. * k) as u8),
            );
            w::icon(
                ui,
                media.center(),
                '\u{e3d0}',
                20.,
                Color32::WHITE.gamma_multiply(k),
            );
        }
        if pick > 0. || resp.has_focus() {
            paint.rect_stroke(
                media,
                9,
                Stroke::new(
                    2.,
                    p.accent
                        .gamma_multiply(if resp.has_focus() { 1. } else { pick }),
                ),
                StrokeKind::Inside,
            );
            if pick > 0. {
                let at = media.min + vec2(18., 18.);
                paint.circle_filled(at, 11. * w::ease_out(pick), p.accent);
                w::icon(
                    ui,
                    at,
                    '\u{e182}',
                    15. * pick.max(0.4),
                    p.on_accent.gamma_multiply(pick),
                );
            }
        }
        let label = paint.layout_no_wrap(fmt_len(duration.round()), w::fb(12.), Color32::WHITE);
        let badge = Rect::from_min_max(
            media.max - label.size() - vec2(18., 12.),
            media.max - vec2(6., 6.),
        );
        paint.rect_filled(badge, 5, Color32::from_black_alpha(198));
        paint.galley(badge.min + vec2(6., 3.), label, Color32::WHITE);
        let at = rect.left_bottom() + vec2(8., -43.);

        paint.text(
            at,
            Align2::LEFT_CENTER,
            fit_text(&paint, title, w::fb(15.), media.width() - 9., false),
            w::fb(15.),
            p.text,
        );
        let right = if score.is_some() { 64. } else { 9. };
        paint.text(
            at + vec2(0., 22.),
            Align2::LEFT_CENTER,
            fit_text(&paint, meta, w::f(13.), media.width() - right, false),
            w::f(13.),
            p.muted,
        );
        if let Some((text, ink)) = score {
            paint.text(
                rect.right_bottom() + vec2(-8., -21.),
                Align2::RIGHT_CENTER,
                text,
                w::fb(13.),
                ink,
            );
        }
        resp
    }
}
