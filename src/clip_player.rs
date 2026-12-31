//! Shared local playback for review and the rendered batch preview.
//! Does not touch the editor transport, source gain or export settings.
use crate::{
    player::Player,
    w::{self, Kind, Pal},
};
use egui::{Color32, Context, Rect, Sense, TextureHandle, TextureOptions, Ui, vec2};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;

struct Media {
    path: String,
    size: (u32, u32),
    duration: f64,
    audio: bool,
}
struct Probe {
    stop: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<Media>>,
}
impl Drop for Probe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Sound {
    level: f32,
    last: f32,
}
impl Default for Sound {
    fn default() -> Self {
        Self {
            level: 0.,
            last: 0.5,
        }
    }
}
impl Sound {
    fn set(&mut self, value: f32) {
        self.level = value.clamp(0., 1.);
        if self.level > 0. {
            self.last = self.level;
        }
    }
    fn toggle(&mut self) {
        self.set(if self.level == 0. { self.last } else { 0. });
    }
}

#[derive(Default)]
pub(crate) struct Preview {
    player: Player,
    probe: Option<Probe>,
    texture: Option<TextureHandle>,
    duration: f64,
    audio: bool,
    sound: Sound,
    error: String,
    paused: bool,
    scrubbing: Option<bool>,
}

/// Consume held-key repeats too, but act once per physical keypress.
pub(crate) fn key(ui: &Ui, wanted: egui::Key) -> bool {
    if !ui.is_enabled() || ui.ctx().text_edit_focused() || !ui.input(|i| i.focused) {
        return false;
    }
    ui.input_mut(|input| {
        let pressed = input.events.iter().any(|e| {
            matches!(e,
            egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
            if *key == wanted && modifiers.is_none())
        });
        input.consume_key(egui::Modifiers::NONE, wanted);
        pressed
    })
}

fn stamp(time: f64) -> String {
    let n = time.max(0.).floor() as u64;
    if n < 3600 {
        format!("{}:{:02}", n / 60, n % 60)
    } else {
        format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    }
}

impl Preview {
    pub(crate) fn load(&mut self, ctx: &Context, files: Vec<String>) {
        *self = Self {
            sound: self.sound,
            ..Default::default()
        };
        let (send, result) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        self.probe = Some(Probe {
            stop: stop.clone(),
            result,
        });
        let ctx = ctx.clone();
        let launch = std::thread::Builder::new()
            .name("preview-info".into())
            .spawn(move || {
                let item = files.into_iter().find_map(|path| {
                    if stop.load(Ordering::Acquire) || !std::path::Path::new(&path).is_file() {
                        return None;
                    }
                    let (duration, size, voices) = crate::ff::editor_info_tracked(&path, &stop);
                    if duration <= 0. || !duration.is_finite() || size.0 == 0 || size.1 == 0 {
                        return None;
                    }
                    Some(Media {
                        path,
                        size,
                        duration,
                        audio: !voices.is_empty(),
                    })
                });
                if !stop.load(Ordering::Acquire) {
                    let _ = send.send(item);
                    ctx.request_repaint();
                }
            });
        if let Err(e) = launch {
            self.probe = None;
            self.error = e.to_string();
        }
    }

    pub(crate) fn stop(&mut self) {
        *self = Self {
            sound: self.sound,
            ..Default::default()
        };
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(probe) = self.probe.as_ref() {
            match probe.result.try_recv() {
                Ok(Some(item)) => {
                    self.probe = None;
                    self.duration = item.duration;
                    self.audio = item.audio;
                    self.player.set_volume(self.sound.level);
                    // Avoid decoding the first frame twice on autoplay.
                    self.player.path = item.path;
                    self.player.size = item.size;
                    if self.paused || !ctx.input(|i| i.focused) {
                        self.paused = true;
                        self.player.seek(0.);
                    } else {
                        self.player.play(0., self.duration);
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.probe = None;
                    self.error =
                        crate::t("Видео недоступно. Проверь исходный файл и FFmpeg.").into();
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        if self.player.playing && !ctx.input(|i| i.focused) {
            self.toggle();
        }
        if let Some(frame) = self.player.poll() {
            let image = egui::ColorImage::from_rgb([frame.w, frame.h], &frame.rgb);
            if let Some(tex) = &mut self.texture {
                tex.set(image, TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("local_preview", image, TextureOptions::LINEAR));
            }
        }
        if let Some(reason) = self.player.play_error.take() {
            self.error = reason;
        }
        if self.player.ended && self.texture.is_none() && self.error.is_empty() {
            self.error = crate::t("Не удалось прочитать кадр видео.").to_owned();
        }
        if self.player.playing || self.player.pending_frame() {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.probe.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    pub(crate) fn toggle(&mut self) {
        if self.probe.is_some() {
            self.paused = !self.paused;
            return;
        }
        if self.duration <= 0. || self.scrubbing.is_some() {
            return;
        }
        if self.player.playing {
            let time = self.player.now_pos();
            self.player.stop();
            if self.texture.is_none() {
                self.player.seek(time);
            } else {
                self.player.pos = time;
            }
            self.paused = true;
        } else {
            let time = if self.player.ended || self.player.pos >= self.duration - 0.02 {
                0.
            } else {
                self.player.pos
            };
            self.error.clear();
            self.paused = false;
            self.player.play(time, self.duration);
        }
    }

    fn transport(&mut self, ui: &mut Ui, p: &Pal) {
        ui.spacing_mut().item_spacing.x = 6.;
        let playing = self.player.playing;
        let at = if self.player.ended && self.texture.is_some() {
            self.duration
        } else {
            self.player.now_pos()
        };
        let action = if playing {
            "Пауза"
        } else {
            "Смотреть"
        };
        if w::button_dim(ui, p, action, Kind::Soft, self.duration > 0., true).clicked() {
            self.toggle();
        }
        let wide = ui.available_width() >= 350.;
        let time = format!("{} / {}", stamp(at), stamp(self.duration));
        let clock_width = if wide {
            if self.duration < 3600. { 96. } else { 126. }
        } else {
            0.
        };
        let volume_width = if wide { 94. } else { 64. };
        let seek_width = (ui.available_width()
            - clock_width
            - volume_width
            - w::CTL_H
            - 4.
            - if wide { 18. } else { 12. })
        .max(34.);
        let mut pos = at;
        ui.spacing_mut().slider_width = seek_width;
        let seek = ui
            .add_enabled_ui(self.duration > 0., |ui| {
                w::number(
                    ui,
                    egui::Slider::new(&mut pos, 0.0..=self.duration.max(0.01))
                        .show_value(false)
                        .smart_aim(false)
                        .trailing_fill(true),
                )
            })
            .inner
            .on_hover_text(&time);
        if seek.drag_started() || seek.changed() {
            self.scrubbing.get_or_insert(self.player.playing);
            self.player
                .seek(pos.min((self.duration - 1. / 30.).max(0.)));
        }
        if let Some(resume) = self.scrubbing
            && !seek.dragged()
        {
            self.scrubbing = None;
            if resume && ui.input(|i| i.focused) {
                self.player.play(self.player.pos, self.duration);
            }
        }
        if wide {
            let (r, _) = ui.allocate_exact_size(vec2(clock_width, w::CTL_H), Sense::hover());
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                &time,
                w::f(w::T_HINT),
                p.muted,
            );
        }
        let muted = self.sound.level == 0. || !self.audio;
        let hint = if !self.audio {
            crate::t("Звук недоступен")
        } else {
            crate::t("Громкость предпросмотра")
        };
        // The icon indicates current state, the tooltip describes the action.
        let icon = if muted {
            "Убрать звук"
        } else {
            "Вернуть звук"
        };
        let label = if !self.audio {
            hint
        } else if muted {
            crate::t("Включить звук предпросмотра")
        } else {
            crate::t("Выключить звук предпросмотра")
        };
        let (r, response) = ui
            .add_enabled_ui(self.audio, |ui| {
                ui.allocate_exact_size(vec2(w::CTL_H + 4., w::CTL_H), Sense::click())
            })
            .inner;
        if response.hovered() && self.audio {
            ui.painter().rect_filled(r, 8., p.soft_hover);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                r,
                8.,
                egui::Stroke::new(1., p.accent),
                egui::StrokeKind::Inside,
            );
        }
        w::icon(
            ui,
            r.center(),
            w::icon_for(icon).unwrap_or_default(),
            18.,
            if muted { p.muted } else { p.text },
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), label)
        });
        if response.on_hover_text(label).on_disabled_hover_text(hint).clicked() {
            self.sound.toggle();
            self.player.set_preview_volume(self.sound.level, true);
        }
        let mut level = if self.audio { self.sound.level } else { 0. };
        ui.spacing_mut().slider_width = volume_width;
        ui.visuals_mut().widgets.inactive.bg_fill = w::audio_slider_rail(p);
        let volume = ui
            .add_enabled_ui(self.audio, |ui| {
                w::number(
                    ui,
                    egui::Slider::new(&mut level, 0.0..=1.0)
                        .show_value(false)
                        .step_by(0.01)
                        .trailing_fill(true),
                )
            })
            .inner
            .on_hover_text(format!("{hint} · {:.0}%\n{}", level * 100.,
                crate::t("На звук в готовом видео не влияет.")))
            .on_disabled_hover_text(hint);
        if volume.changed() || volume.drag_stopped() {
            self.sound.set(level);
            self.player.set_preview_volume(level, !volume.dragged());
        }
    }

    pub(crate) fn title_tip(response: egui::Response, p: &Pal, title: &str) {
        response.on_hover_ui(|ui| {
            ui.label(title);
            if p.festive {
                w::wrap(ui, p, crate::t("Снег виден только в приложении. В готовом видео его не будет."), w::T_HINT, true);
            }
        });
    }

    /// The caller reserves its header/footer. The given height includes the volume rail.
    pub(crate) fn ui(&mut self, ui: &mut Ui, p: &Pal, height: f32) {
        self.poll(ui.ctx());
        let h = (height - w::CTL_H - ui.spacing().item_spacing.y).max(54.);
        let (rect, hit) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
        let canvas = ui.painter_at(rect);
        canvas.rect_filled(rect, 9., Color32::from_rgb(10, 10, 12));
        if let Some(texture) = self.texture.as_ref() {
            let size = texture.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let image = Rect::from_center_size(rect.center(), size * scale);
            let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
            canvas.image(texture.id(), image, uv, Color32::WHITE);
            if !self.player.playing && self.scrubbing.is_none() {
                canvas.circle_filled(rect.center(), 22., Color32::from_black_alpha(172));
                w::icon(
                    ui,
                    rect.center(),
                    w::icon_for("Смотреть").unwrap_or_default(),
                    22.,
                    Color32::WHITE,
                );
            }
        } else {
            let hint = if self.error.is_empty() {
                crate::t("Открываю видео…")
            } else {
                self.error.as_str()
            };
            let text = canvas.layout(
                hint.to_owned(),
                w::f(w::T_TEXT),
                Color32::LIGHT_GRAY,
                (rect.width() - 24.).max(32.),
            );
            canvas.galley(rect.center() - text.size() * 0.5, text, Color32::WHITE);
        }
        if hit.clicked() {
            self.toggle();
        }
        ui.horizontal(|ui| self.transport(ui, p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_is_silent_and_does_not_share_the_last_session_gain() {
        let mut a = Sound::default();
        assert_eq!(a.level, 0.);
        a.toggle();
        assert_eq!(a.level, 0.5);
        a.set(0.2);
        a.toggle();
        assert_eq!(a.level, 0.);
        a.toggle();
        assert_eq!(a.level, 0.2);
        assert_eq!(Sound::default().level, 0.);
        assert_eq!(stamp(60.), "1:00");
        assert_eq!(stamp(3599.8), "59:59");
        assert_eq!(stamp(3600.), "1:00:00");
    }
}
