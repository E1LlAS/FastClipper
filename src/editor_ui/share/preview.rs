use super::*;
use super::{media::Cover, panel::Dialog};

#[derive(Default)]
pub(super) struct Preview {
    pub player: Player,
    pub cover: Option<Cover>,
    pub texture: Option<TextureHandle>,
    #[cfg(test)]
    pub(super) test_controls: Option<(Rect, Rect)>,
    frame: Option<crate::player::Frame>,
    error: Option<String>,
    saved: Option<PathBuf>,
}
fn clock(seconds: f64) -> String {
    let ticks = (seconds.max(0.) * 10.).floor() as u64;
    format!("{}:{:02}.{}", ticks / 600, (ticks / 10) % 60, ticks % 10)
}
fn seek_slider(ui: &mut Ui, value: &mut f64, duration: f64) -> egui::Response {
    let end = (duration - 0.032).max(0.001);
    // Rounding the live playback clock on every paint reports a spurious
    // change, which would call Player::seek and pause on the first frame.
    ui.add(
        egui::Slider::new(value, 0.0..=end)
            .clamping(egui::SliderClamping::Edits)
            .show_value(false)
            .step_by(0.001),
    )
}
impl Preview {
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(frame) = self.player.poll() {
            let image = ColorImage::from_rgb([frame.w, frame.h], &frame.rgb);
            match &mut self.texture {
                Some(tex) => tex.set(image, TextureOptions::LINEAR),
                None => {
                    self.texture =
                        Some(ctx.load_texture("publish-frame", image, TextureOptions::LINEAR))
                }
            }
            self.frame = Some(frame);
            self.error = None;
        }
        if self.player.playing || self.player.pending_frame() {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if let Some(message) = self.player.play_error.take() {
            self.error = Some(message)
        }
    }
    pub fn ready(&self) -> bool {
        self.frame.is_some() && self.error.is_none() && !self.player.pending_frame()
    }
    fn toggle(&mut self, media: &Media) {
        if self.player.playing {
            self.player.stop();
        } else {
            let at = self.player.now_pos();
            self.player.play(
                if self.player.ended || at >= media.duration - 0.045 {
                    0.
                } else {
                    at
                },
                media.duration,
            );
        }
    }
    fn pick(&mut self, media: &Media) {
        if let Some(frame) = &self.frame {
            self.player.stop();
            match Cover::new(
                frame.w,
                frame.h,
                &frame.rgb,
                media.clamp_ms((frame.pos * 1000.).round() as u64),
            ) {
                Ok(cover) => {
                    self.cover = Some(cover);
                    self.saved = None;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
    }
    fn player_view(&mut self, ui: &mut Ui, p: &Pal, media: &Media, height: f32) {
        let size = vec2(ui.available_width(), height);
        let (r, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, crate::t("Смотреть клип"))
        });
        let paint = ui.painter();
        paint.rect_filled(r, 10, Color32::BLACK);
        if let Some(t) = &self.texture {
            let scale = (r.width() / t.size_vec2().x).min(r.height() / t.size_vec2().y);
            let image = Rect::from_center_size(r.center(), t.size_vec2() * scale);
            egui::Image::new(t).corner_radius(8).paint_at(ui, image);
        } else {
            paint.text(
                r.center(),
                Align2::CENTER_CENTER,
                crate::t("Открываю видео…"),
                w::f(w::T_HINT),
                Color32::WHITE,
            );
        }
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.toggle(media)
        }
        let position = self.player.now_pos();
        let controls = vec2(ui.available_width(), w::CTL_H);
        let widest = clock(media.duration)
            .chars()
            .map(|ch| if ch.is_ascii_digit() { '8' } else { ch })
            .collect::<String>();
        let digits = ui
            .painter()
            .layout_no_wrap(widest, w::f(w::T_HINT), p.text)
            .size()
            .x
            .ceil()
            + 6.;
        ui.allocate_ui_with_layout(
            controls,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let (r, play) = ui.allocate_exact_size(vec2(28., 28.), Sense::click());
                let text = if self.player.playing {
                    crate::t("Пауза")
                } else {
                    crate::t("Смотреть")
                };
                play.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
                let ink = if play.hovered() || play.has_focus() {
                    p.accent
                } else {
                    p.text
                };
                if self.player.playing {
                    for x in [-4., 4.] {
                        ui.painter().rect_filled(
                            Rect::from_center_size(r.center() + vec2(x, 0.), vec2(4., 14.)),
                            1,
                            ink,
                        );
                    }
                } else {
                    ui.painter().add(egui::Shape::convex_polygon(
                        [(-4., -7.), (7., 0.), (-4., 7.)]
                            .map(|(x, y)| r.center() + vec2(x, y))
                            .to_vec(),
                        ink,
                        Stroke::NONE,
                    ));
                }
                if play
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(text)
                    .clicked()
                {
                    self.toggle(media)
                }
                let mut value = position;
                ui.spacing_mut().slider_width =
                    (ui.available_width() - ui.spacing().item_spacing.x - digits).max(28.);
                let slider = seek_slider(ui, &mut value, media.duration);
                #[cfg(test)]
                {
                    self.test_controls = Some((r, slider.rect));
                }
                if slider.changed() {
                    self.player.seek(value);
                }
                let (r, resp) = ui.allocate_exact_size(vec2(digits, w::CTL_H), Sense::hover());
                w::icon_label(
                    ui.painter(),
                    r.right_center() - vec2(4., 0.),
                    Align2::RIGHT_CENTER,
                    clock(value),
                    w::f(w::T_HINT),
                    p.text,
                );
                resp.on_hover_text(crate::tf!("Длительность {}", clock(media.duration)));
            },
        );
        if let Some(error) = self.error.as_ref() {
            ui.colored_label(p.danger, error);
        }
    }
}

#[test]
fn playback_clock_never_requests_a_seek_but_pointer_input_does() {
    use super::probe_a::{frame, press};

    let ctx = egui::Context::default();
    let mut rect = Rect::NOTHING;
    // Sub-millisecond audio clock, 30 fps video, resume and final frame.
    for now in [0., 0.000_417, 1. / 30., 1.234_567, 4.99] {
        let mut value = now;
        frame(&ctx, vec![], |ui| {
            let response = seek_slider(ui, &mut value, 5.);
            rect = response.rect;
            assert!(!response.changed(), "unexpected seek at {now}");
        });
        assert_eq!(value, now);
    }
    let mut value = 0.;
    let mut sought = false;
    press(&ctx, rect.center(), |ui| {
        sought |= seek_slider(ui, &mut value, 5.).changed();
    });
    assert!(sought && (2.3..2.7).contains(&value), "position {value}");
}

/// Center the set as a unit. In tight windows stack complete controls
/// instead of leaving an orphan at the start of the second line.
fn actions(ui: &mut Ui, buttons: &[&str], draw: impl FnOnce(&mut Ui)) {
    let width: f32 = buttons.iter().map(|s| w::button_width(ui, s)).sum::<f32>()
        + buttons.len().saturating_sub(1) as f32 * ui.spacing().item_spacing.x;
    let left = (ui.available_width() - width) * 0.5;
    if left < 0. {
        ui.vertical_centered(draw);
    } else {
        ui.horizontal(|ui| {
            if left > 0. {
                ui.add_space(left);
            }
            draw(ui);
        });
    }
}
impl Dialog {
    pub fn left(&mut self, ui: &mut Ui, p: &Pal, height: f32) {
        let options = self.export.is_some() && self.sent == 0 && !self.confirming;
        if self.media.is_none() && self.preparing.is_none()
            && let Some(export) = self.export.as_mut() {
            export.status(ui,p);
        } else {
            self.preview_column(ui,p, if options {height - 55.} else {height});
        }
        if options && let Some(export) = self.export.as_mut() {
            ui.add_space(5.);
            export.settings(ui, p);
        }
    }

    fn preview_column(&mut self, ui: &mut Ui, p: &Pal, height: f32) {
        let Some(media) = &self.media else {
            if self.preparing.is_some() {
                ui.spinner();
            } else {
                if let Some(e) = &self.problem {
                    ui.colored_label(p.danger, e);
                }
                if w::button(ui, p, "Открыть редактор", Kind::Soft).clicked() {
                    self.edit = Some(self.project.as_ref().unwrap_or(&self.clip).clone());
                    self.closed = true;
                }
            }
            return;
        };
        let height = (height - 167.).clamp(115., 530.);
        self.preview.player_view(ui, p, media, height);
        if self.confirming {
            let at = if let Some(c) = &self.preview.cover {
                crate::tf!("Обложка · {}", clock(c.ms as f64 / 1000.))
            } else {
                crate::t("Обложку выберет площадка").into()
            };
            ui.vertical_centered(|ui| {
                w::label(ui, p, at, w::T_HINT, true);
            });
            return;
        }
        let text = if self.preview.cover.is_some() {
            "Изменить обложку"
        } else {
            "Кадр на обложку"
        };
        let time = self
            .preview
            .cover
            .as_ref()
            .map(|c| clock(c.ms as f64 / 1000.));
        let labels = [text, time.as_deref().unwrap_or("")];
        actions(ui, &labels[..1 + usize::from(time.is_some())], |ui| {
            if w::button_dim(ui, p, text, Kind::Soft, self.preview.ready(), false)
                .on_hover_text(crate::t("Выбрать текущий кадр для обеих площадок"))
                .clicked()
            {
                self.preview.pick(media);
            }
            if let Some(c) = &self.preview.cover
                && quiet(ui, p, &clock(c.ms as f64 / 1000.))
                    .on_hover_text(crate::t("Показать выбранный кадр"))
                    .clicked()
            {
                self.preview.player.seek(c.ms as f64 / 1000.);
            }
        });
        if let Some(cover) = self.preview.cover.clone() {
            let save = if self.preview.saved.is_some() {
                "Показать JPG"
            } else {
                "Сохранить JPG"
            };
            actions(ui, &[save, "Снять"], |ui| {
                if let Some(file) = &self.preview.saved {
                    if quiet(ui, p, "Показать JPG").clicked() {
                        crate::app::reveal(&file.to_string_lossy());
                    }
                } else if quiet(ui, p, "Сохранить JPG")
                    .on_hover_text(crate::t("Сохранить обложку рядом с клипом"))
                    .clicked()
                {
                    match cover.save(&media.path) {
                        Ok(path) => self.preview.saved = Some(path),
                        Err(e) => self.notice = Some(e),
                    }
                }
                if quiet(ui, p, "Снять")
                    .on_hover_text(crate::t("Убрать выбранную обложку"))
                    .clicked()
                {
                    self.preview.cover = None;
                    self.preview.saved = None;
                }
            });
        }
        let edit = if self.project.is_some() {
            "К проекту"
        } else {
            "В редактор"
        };
        actions(ui, &[edit, "В папке"], |ui| {
            if quiet(ui, p, edit)
                .on_hover_text(if self.project.is_some() {
                    crate::t("Продолжить проект")
                } else {
                    crate::t("Монтаж файла")
                })
                .clicked()
            {
                self.edit = Some(self.project.as_ref().unwrap_or(&self.clip).clone());
                self.closed = true;
            }
            if quiet(ui, p, "В папке")
                .on_hover_text(crate::t("Показать видео в Проводнике"))
                .clicked()
            {
                crate::app::reveal(&media.path);
            }
        });
        ui.vertical_centered(|ui| {
            w::label(
                ui,
                p,
                crate::tf!(
                    "{} × {}  ·  {}  ·  {:.1} МБ",
                    media.size.0,
                    media.size.1,
                    clock(media.duration),
                    media.length as f64 / 1e6
                ),
                w::T_HINT,
                true,
            );
        });
    }
}
