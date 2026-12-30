//! A single focus target for excluding and restoring a source interval.
use super::*;

fn precision(seconds: f64) -> usize {
    let ms = (seconds * 1000.).round() as u64;
    if ms.is_multiple_of(1000) {
        0
    } else if ms.is_multiple_of(100) {
        1
    } else if ms.is_multiple_of(10) {
        2
    } else {
        3
    }
}

pub(super) struct Button {
    pub(super) width: f32,
    restore: bool,
    name: String,
    text: String,
}

fn slot(ui: &Ui, cut: &str, restore: &str, pad: f32) -> f32 {
    let width = |s: &str| {
        ui.painter().layout_no_wrap(s.into(), w::fb(w::T_TEXT), Color32::WHITE).size().x
    };
    (16. + 7. + width(cut).max(width(restore)) + 2. * pad).ceil()
}

// Keep the row count stable while playback crosses the start or end of a cut.
pub(super) fn full_width(ui: &Ui, span: f64) -> f32 {
    let sample = w::time_label(8.888, precision(span).max(1));
    slot(ui, &format!("{} · {sample}", crate::t("Вырезать кусок")), crate::t("Вернуть кусок"), w::PAD_X)
}

impl Button {
    pub(super) fn new(
        ui: &Ui, span: f64, range: &edit::Range, restore: bool, room: f32, with_labels: f32,
    ) -> Self {
        let duration = range.t1 - range.t0;
        let time = w::time_label(duration, precision(duration));
        let sample = w::time_label(8.888, precision(span).max(1));
        let full = crate::t("Вырезать кусок");
        let undo = crate::t("Вернуть кусок");
        let short = crate::t("Убрать");
        let back = crate::t("Вернуть");
        let full_w = full_width(ui, span);
        let short_w = slot(ui, &format!("{short} {sample}"), back, 9.);
        let name = if restore {
            undo.to_owned()
        } else {
            format!("{full} · {time}")
        };
        // A shorter, still explicit cut command can save the last label in
        // the row. At smaller sizes keep the duration and full tooltips.
        let room = if with_labels >= short_w { room.min(with_labels) } else { room };
        let (width, text) = if full_w <= room {
            (full_w, name.clone())
        } else if short_w <= room {
            (
                short_w,
                if restore {
                    back.to_owned()
                } else {
                    format!("{short} {time}")
                },
            )
        } else {
            (
                slot(ui, &sample, back, 6.),
                if restore { back.to_owned() } else { time },
            )
        };
        Self {
            width,
            restore,
            name,
            text,
        }
    }

    pub(super) fn show(self, ui: &mut Ui, p: &Pal) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(vec2(self.width, w::CTL_H), Sense::click());
        w::paint_named_button_frame(ui, p, r, &resp, &self.name, Kind::Soft, true);
        if ui.is_rect_visible(r) {
            let center = w::painted_rect(ui, p, &resp, r).center();
            let fg = if p.glass {
                p.text
            } else {
                w::legible_ink(p.text, p.soft)
            };
            let ink = if p.glass {
                fg
            } else {
                w::accent_glyph_between(p, fg, p.soft, p.soft_hover, p.soft, false)
            };
            let line = ui.painter().layout_no_wrap(self.text, w::fb(w::T_TEXT), fg);
            let at = center - vec2((line.mesh_bounds.width() + 7.) * 0.5, 0.);
            let hot = resp.enabled() && (resp.hovered() || resp.has_focus());
            if self.restore {
                w::icon_hover_for(ui, at, '\u{e08a}', 17., ink, resp.id, hot);
            } else {
                let phase = w::symbol_phase(ui, resp.id.with("cut_interval"), hot);
                interval_mark(ui.painter(), at, ink, phase);
            }
            let x = center.x + 11.5 - line.mesh_bounds.center().x;
            let y = w::label_top(ui.painter(), &line, center.y);
            ui.painter().galley(pos2(x, y), line, fg);
        }
        resp
    }
}

// Two trim stops around the part that will be removed. Close them together on hover.
fn interval_mark(paint: &egui::Painter, center: Pos2, ink: Color32, phase: f32) {
    let stroke = Stroke::new(1.45, ink);
    let edge = 6.7 - 1.15 * phase;
    for sign in [-1., 1.] {
        let at = center + vec2(sign * edge, 0.);
        let lip = vec2(-sign * 2.15, 0.);
        let half = vec2(0., 5.85);
        paint.add(egui::Shape::line(
            vec![at - half + lip, at - half, at + half, at + half + lip],
            stroke,
        ));
    }
    let half = vec2(3. - 0.6 * phase, 0.);
    paint.line_segment([center - half, center + half], stroke);
}
