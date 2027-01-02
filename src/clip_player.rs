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
    changed_source: bool,
}

fn changed_source(path: &str, expected: Option<&[String]>) -> bool {
    let Some(known) = expected else { return false; };
    let Ok(actual) = crate::store::OwnedMedia::inspect(std::path::Path::new(path)) else { return true; };
    !known.contains(&actual.video_revision())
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
    pub(crate) fn enabled(self) -> bool { self.level>0. }
    pub(crate) fn controls(&mut self, ui:&mut Ui, p:&Pal, audio:bool, volume_width:f32, player:&mut Player) {
        let muted = self.level == 0. || !audio;
        let hint = if !audio {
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
        let label = if !audio {
            hint
        } else if muted {
            crate::t("Включить звук предпросмотра")
        } else {
            crate::t("Выключить звук предпросмотра")
        };
        let (r, response) = ui
            .add_enabled_ui(audio, |ui| {
                ui.allocate_exact_size(vec2(w::CTL_H + 4., w::CTL_H), Sense::click())
            })
            .inner;
        if response.hovered() && audio {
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
            if audio { p.text } else { p.muted },
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), label)
        });
        #[cfg(debug_assertions)]
        crate::selftest::usability::track(ui.ctx(),"ux-preview-volume",response.rect);
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label).on_disabled_hover_text(hint).clicked() {
            self.toggle();
            player.set_preview_volume(self.level, true);
        }
        let mut level = if audio { self.level } else { 0. };
        ui.spacing_mut().slider_width = volume_width;
        ui.visuals_mut().widgets.inactive.bg_fill = w::audio_slider_rail(p);
        let volume = ui
            .add_enabled_ui(audio, |ui| {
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
            self.set(level);
            player.set_preview_volume(level, !volume.dragged());
        }
    }
    fn toggle(&mut self) {
        self.set(if self.level == 0. { self.last } else { 0. });
    }
}

/// Ephemeral return point for the same item, never a project setting.
pub(crate) struct Bookmark {
    path: String,
    at: f64,
    paused: bool,
}

impl Bookmark {
    fn position(&self, path: &str, duration: f64) -> f64 {
        if self.path != path || !self.at.is_finite() {
            return 0.;
        }
        self.at.clamp(0., (duration - 1. / 30.).max(0.))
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
    displayed: Option<f64>,
    requested_seek: Option<f64>,
    resume: Option<Bookmark>,
    changed_source: bool,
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

pub(crate) fn stamp(time: f64) -> String {
    let n = time.max(0.).floor() as u64;
    if n < 3600 {
        format!("{}:{:02}", n / 60, n % 60)
    } else {
        format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    }
}

impl Preview {
    pub(crate) fn load(&mut self, ctx: &Context, files: Vec<String>) {
        self.load_checked(ctx, files, None);
    }

    pub(crate) fn changed_source(&self) -> bool { self.changed_source }

    pub(crate) fn load_checked(&mut self, ctx: &Context, files: Vec<String>, expected: Option<Vec<String>>) {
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
                        changed_source: changed_source(&path, expected.as_deref()),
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

    pub(crate) fn restore(&mut self, mark: Bookmark) {
        self.paused = mark.paused;
        self.resume = Some(mark);
    }

    pub(crate) fn suspend(&mut self) -> Option<Bookmark> {
        let mark = if self.probe.is_some() {
            self.resume.take().map(|mut mark| {
                mark.paused = self.paused;
                mark
            })
        } else if self.error.is_empty() && !self.player.path.is_empty() && self.duration > 0. {
            Some(Bookmark {
                path: self.player.path.clone(),
                at: self.editor_position().unwrap_or_else(|| self.current_time()),
                paused: self.paused || !self.player.playing,
            })
        } else {
            None
        };
        self.stop();
        mark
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
                    self.changed_source = item.changed_source;
                    if self.changed_source { self.resume = None; }
                    self.duration = item.duration;
                    self.audio = item.audio;
                    self.player.set_volume(self.sound.level);
                    // Avoid decoding the first frame twice on autoplay.
                    let start = self.resume.take().map_or(0., |mark| mark.position(&item.path, item.duration));
                    self.player.path = item.path;
                    self.player.size = item.size;
                    if self.paused || !ctx.input(|i| i.focused) {
                        self.paused = true;
                        self.player.seek(start);
                    } else {
                        self.player.play(start, self.duration);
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
            self.frame_displayed(frame.pos);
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
            if self.displayed.is_none() || self.requested_seek.is_some() {
                // Stopping playback cancelled the decoder for this seek.
                self.player.seek(self.requested_seek.unwrap_or(time));
            } else {
                self.player.pos = time;
            }
            self.paused = true;
        } else {
            let restart = self.player.ended || self.player.pos >= self.duration - 0.02;
            let time = if restart { 0. } else { self.player.pos };
            self.error.clear();
            self.paused = false;
            if restart {
                self.displayed = None;
                self.requested_seek = None;
            }
            self.player.play(time, self.duration);
        }
    }

    fn current_time(&self) -> f64 {
        if self.player.ended && self.texture.is_some() {
            self.duration
        } else {
            self.player.now_pos()
        }
    }

    pub(crate) fn reading_position(&self) -> Option<f64> {
        // Seeking changes Player::pos before decoding finishes. A texture from
        // the old generation must not be paired with the next scene's replies.
        self.displayed.filter(|_| {
            self.scrubbing.is_none() && self.requested_seek.is_none() && self.error.is_empty()
        })
    }

    pub(crate) fn editor_position(&self) -> Option<f64> {
        if self.probe.is_some()
            || self.player.path.is_empty()
            || self.duration <= 0.
            || !self.error.is_empty()
        {
            return None;
        }
        // A message click or a released slider commits a destination even
        // when Enter beats the decoder. A drag still in progress does not.
        if self.scrubbing.is_some() {
            self.displayed
        } else {
            self.requested_seek.or(self.displayed)
        }
    }

    fn prepare_seek(&mut self, time: f64) -> f64 {
        let target = time.clamp(0., (self.duration - 1. / 30.).max(0.));
        self.requested_seek = Some(target);
        target
    }

    fn frame_displayed(&mut self, time: f64) {
        self.displayed = Some(time);
        self.requested_seek = None;
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_pause(&mut self) {
        if self.player.playing { self.toggle(); }
    }

    pub(crate) fn jump_to_message(&mut self, time: f64) {
        if self.duration <= 0. || !time.is_finite() {
            return;
        }
        self.scrubbing = None;
        let time = self.prepare_seek(time);
        if self.player.playing {
            self.player.play(time, self.duration);
        } else {
            self.player.seek(time);
            self.paused = true;
        }
    }

    fn transport(&mut self, ui: &mut Ui, p: &Pal) {
        ui.spacing_mut().item_spacing.x = 6.;
        let playing = self.player.playing;
        let at = self.current_time();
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
            let time = self.prepare_seek(pos);
            self.player.seek(time);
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
        self.sound.controls(ui, p, self.audio, volume_width, &mut self.player);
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
    fn audit_renamed_original_recovers_chat_even_after_the_old_name_was_reused() {
        use crate::{chat_lines, store::{Clip, OwnedMedia}};
        let dir = crate::live::SessionDir::new("renamed-source").unwrap();
        let old = dir.0.join("old.mp4");
        let saved = dir.0.join("saved.mp4");
        std::fs::write(&old, b"alpha").unwrap();
        let mut card = Clip {
            id:"renamed".into(), login:"fixture".into(), source:"Эфир".into(),
            src:old.to_str().unwrap().into(), duration:7.,
            files:vec![old.to_str().unwrap().into()],
            ..Default::default()
        };
        card.rest.insert("chat_start_ms".into(), 1_700_000_000_123_i64.into());
        card.rest.insert("chat_lines".into(), serde_json::json!([
            {"at":5.5,"author":"Nick","text":"Original"}
        ]));
        card.claim_created_file(&old).unwrap();
        let original = card.video_revision().unwrap().to_owned();
        std::fs::rename(&old, &saved).unwrap();
        std::fs::write(&old, b"bravo").unwrap();
        let replacement = OwnedMedia::inspect(&old).unwrap().video_revision();
        let actual = OwnedMedia::inspect(&saved).unwrap().video_revision();
        assert_eq!(original, actual);
        // Picking a file just before or just after the scan must agree.
        let mut early = card.clone();
        early.replace_editor_source(saved.to_str().unwrap());
        assert!(chat_lines::local(&early.chat_for_media(Some(&replacement), 7.)).is_empty());
        assert_eq!(chat_lines::local(&early.chat_for_media(Some(&actual), 7.)).len(), 1);
        assert!(card.refresh_video(&replacement, 2.));
        let mut picked: Clip = serde_json::from_slice(&serde_json::to_vec(&card).unwrap()).unwrap();
        picked.replace_editor_source(saved.to_str().unwrap());
        assert!(picked.tracked_video().is_none());
        let bound = picked.chat_for_media(Some(&actual), 7.);
        assert_eq!(chat_lines::local(&bound).len(), 1);
        assert!(chat_lines::load::available(&bound));
        assert!(chat_lines::local(&card).is_empty());
        assert_eq!(card.video_revision(), Some(replacement.as_str()));
        assert_eq!(card.duration, 2.);
        assert_eq!(picked.duration, 2.);
        assert_eq!(bound.duration, 7.);
        assert!(chat_lines::local(&picked.chat_for_media(Some(&replacement), 2.)).is_empty());
        assert!(chat_lines::local(&picked.chat_for_media(None, 7.)).is_empty());
        picked.rest.remove("chat_lines");
        assert!(chat_lines::load::available(&picked.chat_for_media(Some(&actual), 7.)));
        assert!(!chat_lines::load::available(&picked.chat_for_media(Some(&replacement), 2.)));
    }

    #[test]
    fn chat_review_matches_both_receipts_through_directory_aliases_after_a_move() {
        use crate::store::{Clip, OwnedMedia};
        let dir = crate::live::SessionDir::new("chat-alias").unwrap();
        let nested = dir.0.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let alias = nested.join("..");
        let src = alias.join("clip.mp4");
        let tall = alias.join("clip_9x16.mp4");
        let note = alias.join("clip.txt");
        let saved = dir.0.join("saved.mp4");
        let mut clip = Clip {
            src: src.to_str().unwrap().into(),
            files: vec![src.to_str().unwrap().into(), tall.to_str().unwrap().into()],
            ..Default::default()
        };
        for path in [&src, &note, &tall] {
            std::fs::write(path, b"fixture").unwrap();
            clip.claim_created_file(path).unwrap();
        }
        let expected = vec![
            OwnedMedia::inspect(&src).unwrap().video_revision(),
            OwnedMedia::inspect(&tall).unwrap().video_revision(),
        ];
        assert_eq!(clip.chat_revisions().unwrap(), expected);
        std::fs::rename(&tall, &saved).unwrap();
        assert_eq!(clip.chat_revisions().unwrap(), expected);
        std::fs::write(&tall, b"replacement").unwrap();
        let keys = clip.chat_revisions().unwrap();
        assert_eq!(keys, expected);
        assert!(!changed_source(saved.to_str().unwrap(), Some(&keys)));
        assert!(changed_source(tall.to_str().unwrap(), Some(&keys)));
        assert!(changed_source(note.to_str().unwrap(), Some(&keys)));
    }

    #[test]
    fn chat_review_uses_the_open_file_and_recovers_both_original_shapes() {
        use crate::{chat_lines, store::{Clip, OwnedMedia}};
        let dir = crate::live::SessionDir::new("chat-swap").unwrap();
        let main = dir.0.join("file.mp4");
        let tall = dir.0.join("file_9x16.mp4");
        let backup = dir.0.join("backup.mp4");
        std::fs::write(&main, b"alpha").unwrap();
        std::fs::write(&tall, b"portrait").unwrap();
        let mut clip = Clip {
            id:"sample".into(), login:"fixture".into(), source:"Эфир".into(),
            src:main.to_str().unwrap().into(), duration:7.,
            files:vec![main.to_str().unwrap().into(), tall.to_str().unwrap().into()],
            ..Default::default()
        };
        clip.rest.insert("chat_start_ms".into(), 1_700_000_000_123_i64.into());
        clip.rest.insert("chat_lines".into(), serde_json::json!([
            {"at":1.5,"author":"Nick","text":"Hello"}
        ]));
        clip.claim_created_file(&main).unwrap();
        clip.claim_created_file(&tall).unwrap();
        let revisions=clip.chat_revisions().unwrap();
        let original=clip.video_revision().unwrap().to_owned();
        assert_eq!(revisions.len(),2);
        assert!(!changed_source(&clip.src,Some(&revisions)));
        assert!(!changed_source(&clip.files[1],Some(&revisions)));
        assert_eq!(chat_lines::local(&clip).len(),1);

        std::fs::rename(&main,&backup).unwrap();
        std::fs::write(&main, b"bravo").unwrap();
        let new=OwnedMedia::inspect(&main).unwrap().video_revision();
        // A review opened before the card watcher ran must also be safe.
        assert!(changed_source(&clip.src,Some(&revisions)));
        let direct=clip.chat_for_media(Some(&new), 7.);
        assert!(chat_lines::local(&direct).is_empty());
        assert!(!chat_lines::load::available(&direct));
        assert!(clip.refresh_video(&new,7.));
        assert!(chat_lines::local(&clip).is_empty());
        assert!(!chat_lines::load::available(&clip));
        assert_eq!(clip.rest["chat_lines"][0]["text"],"Hello");
        let mut clip: Clip=serde_json::from_slice(&serde_json::to_vec(&clip).unwrap()).unwrap();
        assert!(!clip.refresh_video(&new,7.));
        assert!(chat_lines::local(&clip).is_empty());
        let alternate=OwnedMedia::inspect(&tall).unwrap().video_revision();
        assert!(clip.refresh_video(&alternate,7.));
        assert!(chat_lines::load::available(&clip));
        assert_eq!(chat_lines::local(&clip).len(),1);
        std::fs::rename(&main,dir.0.join("other.mp4")).unwrap();
        std::fs::rename(&backup,&main).unwrap();
        assert_eq!(OwnedMedia::inspect(&main).unwrap().video_revision(),original);
        assert!(clip.refresh_video(&original,7.));
        assert_eq!(chat_lines::local(&clip).len(),1);
    }

    #[test]
    fn chat_review_enter_before_decode_uses_the_requested_message_for_both_views() {
        let mut viewer = Preview { duration: 30., paused: true, displayed: Some(12.25), ..Default::default() };
        viewer.player.path = "one.mp4".into();
        // The click has queued a seek, but no frame has reached poll yet.
        // Keep this deterministic without starting a decoder.
        viewer.player.pos = viewer.prepare_seek(16.1);
        assert_eq!(viewer.reading_position(), None);
        let mut clip = crate::store::Clip::default();
        crate::chat_lines::open_with_chat(&mut clip, viewer.editor_position());
        assert!(matches!(crate::chat_lines::take_chat_view(&mut clip),
            Some(crate::chat_lines::ReadFrom::At(at)) if at == 16.1));
        let mark = viewer.suspend().unwrap();
        assert_eq!(mark.position("one.mp4", 30.), 16.1);
        assert!(mark.paused);
        assert_eq!(viewer.editor_position(), None);
    }

    #[test]
    fn chat_review_enter_during_drag_keeps_the_frame_until_release() {
        let mut viewer = Preview { duration: 30., displayed: Some(12.25), ..Default::default() };
        viewer.player.path = "one.mp4".into();
        viewer.scrubbing = Some(true);
        viewer.player.pos = viewer.prepare_seek(17.);
        assert_eq!(viewer.reading_position(), None);
        assert_eq!(viewer.editor_position(), Some(12.25));
        viewer.scrubbing = None;
        assert_eq!(viewer.editor_position(), Some(17.));
        assert_eq!(viewer.reading_position(), None);
        viewer.error = "decode failed".into();
        assert_eq!(viewer.editor_position(), None);
        assert!(viewer.suspend().is_none());
    }

    #[test]
    fn chat_review_waits_for_the_frame_and_replaces_overlapping_requests() {
        let mut viewer = Preview { duration: 30., paused: true, ..Default::default() };
        viewer.player.path = "one.mp4".into();
        assert_eq!(viewer.editor_position(), None);
        viewer.frame_displayed(4.);
        viewer.prepare_seek(12.);
        viewer.prepare_seek(31.);
        assert_eq!(viewer.editor_position(), Some(30. - 1. / 30.));
        assert_eq!(viewer.reading_position(), None);
        viewer.frame_displayed(29.95);
        assert_eq!(viewer.editor_position(), Some(29.95));
        assert_eq!(viewer.reading_position(), Some(29.95));
        viewer.scrubbing = Some(false);
        viewer.player.pos = viewer.prepare_seek(1.5);
        assert_eq!(viewer.suspend().unwrap().position("one.mp4", 30.), 29.95);
        assert_eq!(viewer.editor_position(), None);
        assert_eq!(viewer.reading_position(), None);
    }

    #[test]
    fn chat_review_bookmark_keeps_the_decoded_frame_only_for_the_same_file() {
        let mut viewer = Preview { duration: 30., paused: true, displayed: Some(12.25), ..Default::default() };
        viewer.player.path = "one.mp4".into();
        viewer.player.pos = 17.;
        assert_eq!(viewer.reading_position(),Some(12.25));
        viewer.scrubbing = Some(false);
        assert!(viewer.reading_position().is_none());
        viewer.scrubbing = None;
        let mark = viewer.suspend().unwrap();
        assert!(mark.paused);
        assert_eq!(mark.position("one.mp4",30.),12.25);
        assert_eq!(mark.position("two.mp4",30.),0.);
        assert!(mark.position("one.mp4",5.) < 5.);
        assert!(viewer.reading_position().is_none());
        viewer.restore(mark);
        assert!(viewer.paused);
    }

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
