//! The current download and the whole job have different denominators.
//! Use the same numbers, units and order in both the dialog and the footer.
use super::{Download, Progress};
use crate::w::{self, Pal};
use egui::{Color32, Painter, Rect, Sense, Ui, pos2, vec2};

struct Caption {
    done: Option<String>,
    status: Option<String>,
    percent: Option<String>,
    emphasize_done: bool,
}

// The application fits the workspace to very small screens. Keep the counter
// and its stop target legible even when the rest of the window shrinks.
fn scale(paint: &Painter) -> f32 {
    (0.96 / paint.pixels_per_point()).clamp(1., 2.4)
}

fn font(paint: &Painter, strong: bool) -> egui::FontId {
    let size = w::T_HINT * scale(paint);
    if strong { w::fb(size) } else { w::f(size) }
}

fn measure(paint: &Painter, text: &str, strong: bool) -> f32 {
    paint
        .layout_no_wrap(text.into(), font(paint, strong), Color32::WHITE)
        .size()
        .x
        .ceil()
}

impl Caption {
    fn new(data: Option<Download>, fraction: Option<f64>) -> Self {
        if let Some(data) = data {
            let (done, status) = data.labels();
            let emphasize_done = done.is_some()
                && data.remaining.is_none()
                && !data.complete
                && data.fraction.is_none_or(|f| f < 0.9999);
            Self {
                done,
                status: Some(status),
                percent: data.percent(),
                emphasize_done,
            }
        } else {
            Self {
                done: None,
                status: None,
                percent: fraction.map(|f| format!("{:.0}%", f.clamp(0., 1.) * 100.)),
                emphasize_done: false,
            }
        }
    }

    fn width(&self, paint: &Painter) -> f32 {
        let s = scale(paint);
        self.done
            .as_ref()
            .map_or(0., |t| measure(paint, t, self.emphasize_done) + 20. * s)
            + self
                .status
                .as_ref()
                .map_or(0., |t| measure(paint, t, !self.emphasize_done))
            + self
                .percent
                .as_ref()
                .map_or(0., |t| measure(paint, t, true) + 12. * s)
    }
}

fn label(paint: &Painter, area: Rect, text: &str, strong: bool, right: bool, color: Color32) -> f32 {
    if area.width() < 1. {
        return 0.;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font(paint, strong), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(area.width());
    let line = paint.layout_job(job);
    let width = line.size().x;
    let x = if right { area.right() - width } else { area.left() };
    let y = w::label_top(paint, &line, area.center().y);
    paint.galley(pos2(x, y), line, color);
    width.ceil()
}

fn paint_caption(paint: &Painter, p: &Pal, area: Rect, title: &str, info: &Caption, stacked: bool) {
    let s = scale(paint);
    // At fractional DPI the last glyph can extend beyond its advance.
    // Reserve a physical pixel on either side inside the row's clip.
    let inset = (1. / paint.pixels_per_point()).min(area.width() * 0.25);
    let area = area.shrink2(vec2(inset, 0.));
    let mut row = area;
    if stacked {
        row.max.y = area.top() + 18. * s;
    }
    if let Some(percent) = &info.percent {
        row.max.x -= label(paint, row, percent, true, true, p.text) + 12. * s;
    }
    if stacked {
        label(paint, row, title, false, false, p.text);
        row = area;
        row.min.y = area.bottom() - 18. * s;
    }
    let prominent = info.emphasize_done;
    let tint = |strong| if strong { p.text } else { p.muted };
    if let Some(status) = &info.status {
        let (done, needed) = match &info.done {
            Some(t) => (Some(t), measure(paint, t, prominent) + 20. * s),
            None => (None, 0.),
        };
        let spare = if stacked { 0. } else { 96. * s };
        let both = row.width() >= measure(paint, status, !prominent) + needed + spare;
        if both || !prominent {
            row.max.x -= label(paint, row, status, !prominent, true, tint(!prominent));
        }
        if let Some(done) = done.filter(|_| both || prominent) {
            if stacked {
                label(paint, row, done, prominent, !both, tint(prominent));
            } else {
                if both {
                    paint.circle_filled(pos2(row.right() - 10. * s, row.center().y), 1.25 * s, p.muted);
                    row.max.x -= 20. * s;
                }
                row.max.x -= label(paint, row, done, prominent, true, tint(prominent));
            }
        }
        row.max.x -= 16. * s;
    }
    if !stacked {
        label(paint, row, title, false, false, p.muted);
    }
}

fn bar(ui: &Ui, p: &Pal, paint: &Painter, area: Rect, fraction: Option<f64>) {
    let s = scale(paint);
    if area.width() < 4. * s {
        return;
    }
    let rail = Rect::from_center_size(area.center(), vec2(area.width(), 6. * s));
    paint.rect_filled(rail, 3. * s, p.soft_hover);
    let mut fill = rail;
    match fraction {
        Some(f) if f <= 0. => return,
        Some(f) if f < 1. => {
            fill.max.x = rail.left() + (rail.width() * f as f32).clamp(s, rail.width() - 2. * s)
        }
        Some(_) => (),
        None => {
            let offset = if w::motion(ui) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(32));
                0.5 - 0.5 * (ui.input(|i| i.time) as f32 * 3.2).cos()
            } else {
                0.5
            };
            fill.min.x += rail.width() * 0.76 * offset;
            fill.max.x = fill.min.x + rail.width() * 0.24;
        }
    }
    paint.rect_filled(fill, 3. * s, w::mark(p));
}

#[derive(Clone, Copy)]
enum Placement {
    Panel,
    Collapsed,
    Footer { snow: bool },
}

fn paint_row(
    ui: &mut Ui,
    p: &Pal,
    title: &str,
    data: Option<Download>,
    fraction: Option<f64>,
    width: f32,
    placement: Placement,
) -> bool {
    let paint = ui.painter();
    let s = scale(paint);
    let caption = Caption::new(data, fraction);
    let needed = measure(paint, title, false) + caption.width(paint) + 24. * s;
    let inline = matches!(placement, Placement::Footer { .. }) && width >= 650. * s;
    let rail_width = (width * 0.16).clamp(98. * s, 148. * s);
    let space = width - if inline { rail_width + 16. * s } else { 0. };
    let stacked = !inline && data.is_some() && (space < 565. * s || needed > space);
    let text_height = if stacked { 40. * s } else { 20. * s };
    let height = if inline {
        w::CTL_H * s
    } else {
        text_height + 12. * s
    };
    let opens = matches!(placement, Placement::Collapsed);
    let sense = if opens { Sense::click() } else { Sense::hover() };
    let (area, response) = ui.allocate_exact_size(vec2(width.max(1.), height), sense);
    let clicked = opens && response.clicked();
    let paint = if matches!(placement, Placement::Footer { snow: true }) {
        w::winter::status_painter(ui, area, p.bg)
    } else {
        ui.painter().clone()
    };
    let mut header = area;
    let mut track = area;
    if inline {
        header.max.x = area.left() + space;
        track.min.x = area.right() - rail_width;
    } else {
        header.max.y = area.top() + text_height;
        track.min.y = area.bottom() - 6. * s;
    }
    paint_caption(&paint, p, header, title, &caption, stacked);
    bar(ui, p, &paint, track, fraction);
    let description = match data {
        Some(d) => format!("{title} · {}", d.detail()),
        None => format!("{title} · {}", caption.percent.unwrap_or_default()),
    };
    if opens && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let role = if opens {
        egui::Role::Button
    } else {
        egui::Role::Label
    };
    response.widget_info(|| egui::WidgetInfo::labeled(role, true, &description));
    if data.is_some_and(|d| d.remaining.into_iter().chain(d.received).any(|n| n.estimated)) {
        let explanation = crate::t("≈ означает примерный объём. Он уточняется по ходу скачивания.");
        response.on_hover_text(if needed > space {
            format!("{description}\n{explanation}")
        } else {
            explanation.to_owned()
        });
    } else if needed > space {
        response.on_hover_text(description);
    }
    clicked
}

pub(crate) fn panel(ui: &mut Ui, p: &Pal, step: &Progress) {
    let fraction = match step.download {
        Some(d) => d.fraction,
        None => Some(step.overall as f64),
    };
    paint_row(
        ui,
        p,
        &step.label,
        step.download,
        fraction,
        ui.available_width(),
        Placement::Panel,
    );
}

fn action(stopping: bool) -> &'static str {
    if stopping {
        "Останавливаю…"
    } else {
        "Стоп"
    }
}

fn button(ui: &mut Ui, p: &Pal, key: &str, stopping: bool) -> egui::Response {
    let s = scale(ui.painter());
    let stop = key == "Стоп";
    let kind = if stop { w::Kind::Danger } else { w::Kind::Soft };
    if s == 1. {
        w::button_dim(ui, p, key, kind, !stopping, false)
    } else {
        ui.add_enabled_ui(!stopping, |ui| {
            let size = vec2(w::button_width(ui, key), w::CTL_H) * s;
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            w::paint_named_button_frame(ui, p, rect, &response, key, kind, !stopping);
            let ink = if stopping {
                p.muted
            } else if stop {
                p.danger
            } else {
                p.text
            };
            let text = crate::t(key);
            let group = measure(ui.painter(), text, true) + if stop { 17. * s } else { 0. };
            let mut slot = rect;
            slot.min.x = rect.center().x - group / 2.;
            if stop {
                let icon =
                    Rect::from_center_size(pos2(slot.left() + 5. * s, rect.center().y), vec2(10., 10.) * s);
                ui.painter().rect_stroke(
                    icon,
                    2. * s,
                    egui::Stroke::new(1.5 * s, ink),
                    egui::StrokeKind::Inside,
                );
                slot.min.x += 17. * s;
            }
            label(ui.painter(), slot, text, true, false, ink);
            response
        })
        .inner
    }
}

pub(crate) fn cancel(ui: &mut Ui, p: &Pal, stopping: bool) -> bool {
    let response = button(ui, p, action(stopping), stopping);
    !stopping
        && response
            .on_hover_text(crate::t("Остановить скачивание"))
            .clicked()
}

fn space_beside(ui: &Ui, key: &str) -> f32 {
    let s = scale(ui.painter());
    (ui.available_width() - w::button_width(ui, key) * s - ui.spacing().item_spacing.x * s - 1.).max(1.)
}

pub(crate) fn collapsed(ui: &mut Ui, p: &Pal, title: &str, data: Download) -> bool {
    ui.horizontal(|ui| {
        let width = space_beside(ui, "Развернуть");
        let open = paint_row(
            ui,
            p,
            title,
            Some(data),
            data.fraction,
            width,
            Placement::Collapsed,
        );
        button(ui, p, "Развернуть", false).clicked() || open
    })
    .inner
}

pub(crate) fn footer(ui: &mut Ui, p: &Pal, title: &str, data: Download, stopping: bool, snow: bool) -> bool {
    let width = space_beside(ui, action(stopping));
    paint_row(
        ui,
        p,
        title,
        Some(data),
        data.fraction,
        width,
        Placement::Footer { snow },
    );
    cancel(ui, p, stopping)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::{self, Language},
        transfer::Amount,
    };
    use egui::{Context, RawInput, Shape};

    fn labels(s: &Shape, out: &mut Vec<(String, Rect, bool)>) {
        match s {
            Shape::Text(t) => out.push((
                t.galley.job.text.clone(),
                t.visual_bounding_rect(),
                t.galley.elided,
            )),
            Shape::Vec(group) => group.iter().for_each(|s| labels(s, out)),
            _ => {}
        }
    }

    #[test]
    fn footer_and_dialog_keep_remaining_mb_and_gb_legible_at_minimum_width() {
        for data in [
            Download::bytes(18_000_000, Some(Amount::exact(90_000_000)), None, false),
            Download::bytes(782_500_000, Amount::estimate(3_912_500_000.), None, false),
            Download::bytes(3_087_500_000, Amount::estimate(15_437_500_000.), None, false),
        ] {
            check_minimum_width(data);
        }
    }

    fn check_minimum_width(data: Download) {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        for language in [Language::Ru, Language::En] {
            i18n::set(language);
            for (width, scale, theme) in [
                (1050., 0.49, "dark"),
                (504., 1., "dark"),
                (504., 1.25, "light"),
                (724., 1.5, "ny_dark"),
                (980., 1.25, "glass_dark"),
                (1324., 1., "dark"),
            ] {
                let p = w::palette(theme);
                w::apply_style(&ctx, &p);
                let main = data.labels().1;
                let stage = Progress::downloading(crate::t("Скачиваю полную запись…"), data, 0.05, 0.88);
                for (dialog, stopping, minimized) in [
                    (false, false, false),
                    (false, true, false),
                    (true, false, false),
                    (false, false, true),
                ] {
                    let size = vec2(width, 260.);
                    let mut raw = RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    raw.viewports
                        .entry(egui::ViewportId::ROOT)
                        .or_default()
                        .native_pixels_per_point = Some(scale);
                    let mut out = ctx.run_ui(raw, |ui| {
                        if dialog {
                            panel(ui, &p, &stage);
                        } else if minimized {
                            collapsed(ui, &p, &stage.label, data);
                        } else {
                            ui.horizontal(|ui| {
                                footer(ui, &p, &stage.label, data, stopping, theme == "ny_dark");
                            });
                        }
                    });
                    out.textures_delta.clear();
                    let mut lines = vec![];
                    for shape in &out.shapes {
                        labels(&shape.shape, &mut lines);
                    }
                    for target in [&main[..], "20%"] {
                        let (_, rect, elided) = lines
                            .iter()
                            .find(|(t, _, _)| t == target)
                            .unwrap_or_else(|| panic!("{language:?} {width} {theme} {lines:?}"));
                        assert!(
                            !elided && rect.left() >= -1. && rect.right() <= width + 1.,
                            "{language:?} {width} {theme} {lines:?}"
                        );
                        for (other, area, _) in &lines {
                            if other != target {
                                assert!(
                                    !rect.shrink(1.).intersects(*area),
                                    "{language:?} {width} {theme} {lines:?}"
                                );
                            }
                        }
                    }
                    if !dialog {
                        let action = crate::t(if minimized {
                            "Развернуть"
                        } else if stopping {
                            "Останавливаю…"
                        } else {
                            "Стоп"
                        });
                        assert!(
                            lines.iter().any(|(t, rect, elided)| t == action
                                && !elided
                                && rect.right() <= width + 1.),
                            "{language:?} {width} {theme} {lines:?}"
                        );
                    }
                }
            }
        }
        i18n::set(Language::Ru);
    }
}
