use super::*;
use players::Thumbnail;

#[derive(Default)]
pub(super) struct Preview {
    at: Option<u64>,
    pending: Option<std::time::Instant>,
    frame: Option<egui::TextureHandle>,
    job: Option<Job<(Thumbnail, egui::ColorImage)>>,
    source: Option<Thumbnail>,
    error: String,
}

impl Preview {
    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some() || self.job.is_some()
    }
    pub(super) fn show(&mut self, ui: &mut Ui, p: &Pal, offer: &Offer, pos: f64, w: f32) {
        let key = pos.to_bits();
        if self.at != Some(key) {
            self.at = Some(key);
            self.job = None;
            self.frame = None;
            self.error.clear();
            self.pending = Some(std::time::Instant::now() + Duration::from_millis(250));
        }
        if let Some(deadline) = self.pending {
            let delay = deadline.saturating_duration_since(std::time::Instant::now());
            if !delay.is_zero() {
                ui.ctx().request_repaint_after(delay);
            } else if crate::ff::ffmpeg().is_none() {
                self.pending = None;
                self.error = "Для кадра нужен FFmpeg".into();
            } else {
                // За целый жест создаётся один запрос, когда ползунок остановится.
                self.pending = None;
                if let Some(request) = offer.thumbnail(pos, self.source.as_ref()) {
                    self.job = Some(Job::run(ui.ctx(), move |stop| request.decode(stop)));
                }
            }
        }
        if let Some(result) = Job::take(&mut self.job) {
            match result {
                Ok((source, frame)) => {
                    self.source = Some(source);
                    self.frame = Some(ui.ctx().load_texture(
                        "movie-start",
                        frame,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                Err(e) => self.error = e,
            }
        }
        let (r, response) = ui.allocate_exact_size(vec2(w, w * 9. / 16.), Sense::hover());
        if let Some(img) = self.frame.as_ref() {
            egui::Image::new((img.id(), r.size()))
                .corner_radius(8)
                .paint_at(ui, r);
            let time = fmt_offset(pos);
            let galley = ui
                .painter()
                .layout_no_wrap(time, w::fb(w::T_HINT), Color32::WHITE);
            let label = Rect::from_min_size(
                r.left_bottom() + vec2(8., -27.),
                galley.size() + vec2(12., 5.),
            );
            ui.painter()
                .rect_filled(label, 5, Color32::from_black_alpha(170));
            ui.painter()
                .galley(label.min + vec2(6., 2.), galley, Color32::WHITE);
            response.on_hover_text("Первый кадр отрывка");
        } else {
            ui.painter().rect_filled(r, 8, p.card);
            let state = if self.waiting() {
                "Загружаю кадр…"
            } else {
                "Кадр недоступен"
            };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                state,
                w::f(w::T_TEXT),
                p.muted,
            );
            if !self.error.is_empty() {
                response.on_hover_text(&self.error);
            }
        }
    }
}

pub(super) fn scrub(ui: &mut Ui, p: &Pal, times: &mut (f64, f64), total: f64) {
    if total < 0.5 {
        return;
    }
    let (a, b) = times;
    let length = (*b - *a).clamp(0.5, total);
    ui.horizontal(|ui| {
        w::label(ui, p, "Начало", w::T_HINT, true);
        let width = (ui.available_width() - 78.).clamp(95., 600.);
        ui.spacing_mut().slider_width = width;
        let mut start = *a;
        let slider = egui::Slider::new(&mut start, 0.0..=(total - length).max(0.0))
            .show_value(false)
            .step_by(0.1);
        if ui
            .add(slider)
            .on_hover_text("Сдвинуть отрывок, сохранив его длину")
            .changed()
        {
            *a = start.min((total - length).max(0.0));
            *b = (*a + length).min(total);
        }
        w::label(ui, p, fmt_len(total.round()), w::T_HINT, true);
    });
}
