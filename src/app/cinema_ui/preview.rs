use super::*;
use std::sync::atomic::AtomicBool;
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
                self.error = crate::t("Для кадра нужен FFmpeg").into();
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
            response.on_hover_text(crate::t("Первый кадр отрывка"));
        } else {
            ui.painter().rect_filled(r, 8, p.card);
            let state = if self.waiting() {
                crate::t("Загружаю кадр…")
            } else {
                crate::t("Кадр недоступен")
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
        w::label(ui, p, crate::t("Начало"), w::T_HINT, true);
        let width = (ui.available_width() - 78.).clamp(95., 600.);
        ui.spacing_mut().slider_width = width;
        let mut start = *a;
        let slider = egui::Slider::new(&mut start, 0.0..=(total - length).max(0.0))
            .show_value(false)
            .step_by(0.1);
        if crate::w::number(ui,slider)
            .on_hover_text(crate::t("Сдвинуть отрывок, сохранив его длину"))
            .changed()
        {
            *a = start.min((total - length).max(0.0));
            *b = (*a + length).min(total);
        }
        w::label(ui, p, crate::app::media_duration(total), w::T_HINT, true);
    });
}

#[derive(Default)]
pub(super) struct Sample {
    visible: bool,
    choice: Option<(usize, Option<f64>)>,
    at: f64,
    job: Option<Job<Arc<crate::live::SessionDir>>>,
    player: Option<crate::player::Player>,
    texture: Option<egui::TextureHandle>,
    temp: Option<Arc<crate::live::SessionDir>>,
    error: String,
}

impl Sample {
    fn clear(&mut self) {
        self.job = None;
        self.player = None;
        self.texture = None;
        self.temp = None;
        self.error.clear();
    }

    pub(super) fn finish_frame(&mut self) {
        if !std::mem::take(&mut self.visible) && self.choice.is_some() {
            *self = Self::default();
        }
    }

    fn start(&mut self, ctx: &egui::Context, eng: &Engine, offer: &Offer, voice: usize) {
        self.clear();
        // Keep cancellation and progress independent from downloads and exports.
        let mut engine = eng.clone();
        let stop = Arc::new(AtomicBool::new(false));
        engine.stop = stop.clone();
        engine.tx = crossbeam_channel::unbounded().0;
        let (tx, rx) = crossbeam_channel::bounded(1);
        let offer = offer.clone();
        let at = self.at;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if tx.send(players::sample(&engine, &offer, voice, at)).is_ok() {
                ctx.request_repaint();
            }
        });
        self.job = Some(Job { rx, stop });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        eng: &Engine,
        offer: &Offer,
        selection: Selection,
    ) {
        let duration = offer.duration;
        if !duration.is_finite() || duration < 0.5 {
            return;
        }
        self.visible = true;
        let choice = (selection.voice, selection.range.map(|v| v.0));
        let max = (duration - 15.).max(0.);
        if self.choice != Some(choice) {
            self.clear();
            if self.choice.is_none_or(|old| old.1 != choice.1) {
                self.at = choice.1.unwrap_or((duration * 0.1).min(90.)).clamp(0., max);
            }
            self.choice = Some(choice);
        }
        let length = duration.min(15.);
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Предпросмотр", Kind::Soft)
                .on_hover_text(crate::t("Загрузить только короткий фрагмент с выбранной озвучкой"))
                .clicked()
            {
                self.start(ui.ctx(), eng, offer, selection.voice);
            }
            ui.label(crate::t("С"));
            if crate::w::number(ui,w::time_field(&mut self.at, 1).range(0.0..=max))
                .changed()
            {
                self.clear();
            }
            ui.spacing_mut().slider_width = ui.available_width().clamp(95., 320.);
            if crate::w::number(ui,
                    egui::Slider::new(&mut self.at, 0.0..=max)
                        .step_by(0.1)
                        .show_value(false),
                )
                .changed()
            {
                self.clear();
            }
            w::label(
                ui,
                p,
                crate::tf!("{} с · без добавления в библиотеку", length.ceil() as u32),
                w::T_HINT,
                true,
            );
        });
        if let Some(result) = Job::take(&mut self.job) {
            match result {
                Err(e) => self.error = e,
                Ok(dir) => {
                    let mut player = crate::player::Player::default();
                    player.path = dir.0.join("sample.mkv").to_string_lossy().into_owned();
                    player.size = if offer.width > 0 && offer.height > 0 {
                        (offer.width, offer.height)
                    } else {
                        (1280, 720)
                    };
                    player.play(0., length);
                    self.temp = Some(dir);
                    self.player = Some(player);
                }
            }
        }
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(crate::t("Готовлю фрагмент…"));
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                    self.clear();
                }
            });
        }
        if !self.error.is_empty() {
            warning(ui, p, &self.error);
        }
        let Some(player) = self.player.as_mut() else {
            return;
        };
        if let Some(frame) = player.poll() {
            let image = egui::ColorImage::from_rgb([frame.w, frame.h], &frame.rgb);
            if let Some(texture) = &mut self.texture {
                texture.set(image, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "cinema-sample",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        if player.playing {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        if let Some(e) = &player.play_error {
            warning(ui, p, e);
        }
        if let Some(texture) = &self.texture {
            let size = texture.size_vec2();
            let scale = (ui.available_width().min(620.) / size.x).min(320. / size.y);
            ui.image((texture.id(), size * scale));
        }
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            if w::button(
                ui,
                p,
                if player.playing {
                    "Пауза"
                } else if player.ended {
                    "Повторить"
                } else {
                    "Продолжить"
                },
                Kind::Soft,
            )
            .clicked()
            {
                if player.playing {
                    player.stop();
                } else {
                    player.play(if player.ended { 0. } else { player.pos }, length);
                }
            }
            ui.label(fmt_offset(self.at + player.pos));
            if let Some(voice) = offer.voices.get(selection.voice) {
                ui.label(voice);
            }
            close = w::button(ui, p, "Закрыть", Kind::Ghost).clicked();
        });
        if close {
            self.clear();
        }
    }
}
