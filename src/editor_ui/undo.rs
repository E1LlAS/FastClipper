//! История изменений проекта и удаление выбранных объектов.
use super::*;

impl EditorUi {
    /// Запоминает шаг, если клип изменился с прошлого раза.
    pub(super) fn commit_step(&mut self) {
        self.e.save_scene();
        let s = stamp(&self.e);
        self.commit_stamp(s);
    }

    /// То же с готовым отпечатком клипа s.
    fn commit_stamp(&mut self, s: String) {
        self.dirty = false;
        if s == self.hist_stamp {
            return;
        }
        self.track_selection.clear(); // Indexed objects must never survive changes to edit history.
        let old = std::mem::replace(&mut self.hist_base, self.e.clone());
        self.undo.push(old);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.hist_stamp = s;
        self.saved_ok = false;
    }

    /// Раз в кадр. Пока кнопка мыши зажата или человек печатает в поле, шаг не запоминается:
    /// перетаскивание и набор текста попадают в историю целиком, одним шагом.
    pub(super) fn track_history(&mut self, ui: &Ui) {
        self.e.save_scene();
        // отпечаток считается один раз за кадр: по нему же кнопка «Отменить» узнаёт, есть ли что отменять
        let s = stamp(&self.e);
        self.dirty = s != self.hist_stamp;
        if !self.dirty || ui.input(|i| i.pointer.any_down()) || ui.ctx().text_edit_focused() {
            return;
        }
        // колесо мыши: пока его крутят, шаг не запоминается, иначе каждый щелчок занял бы место в истории
        let now = ui.input(|i| i.time);
        if now < self.hist_hold {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(
                (self.hist_hold - now).max(0.01),
            ));
            return;
        }
        self.commit_stamp(s);
    }

    pub(super) fn undo_step(&mut self) {
        if !self.asset_snapshot_ready() {
            return;
        }
        self.commit_step();
        let Some(prev) = self.undo.pop() else {
            self.say(crate::t("Отменять пока нечего."));
            return;
        };
        self.redo.push(self.e.clone());
        self.restore(prev);
        self.say(crate::t("Действие отменено. Для повтора нажми «Вернуть»."));
    }

    pub(super) fn redo_step(&mut self) {
        if !self.asset_snapshot_ready() {
            return;
        }
        self.commit_step();
        let Some(next) = self.redo.pop() else {
            self.say(crate::t("Возвращать нечего."));
            return;
        };
        self.undo.push(self.e.clone());
        self.restore(next);
        self.say(crate::t("Вернул отменённое действие."));
    }

    /// Ставит клип из истории и обновляет всё, что от него зависит: размытие, фоновое видео, громкость.
    pub(super) fn restore(&mut self, mut s: Edit) {
        self.track_selection.clear();
        censor::stop_audition();
        let stock_was = self.e.stock.clone();
        let chat_selection = if self.tool == CHAT_TOOL && s.path == self.e.path {
            self.chat_layer().filter(|&i| s.texts.get(i).is_some_and(|t| t.chat.is_some()))
                .or_else(|| match s.layer {
                    Some(Layer::Text(i)) if s.texts.get(i).is_some_and(|t| t.chat.is_some()) => Some(i),
                    _ => None,
                })
        } else {None};
        self.chat.finish_edit();
        self.chat.new_group = false;
        s.layer = chat_selection.map(Layer::Text);
        self.blur_drag = None;
        self.text_input.clear();
        s.active = s.active.min(s.rects.len().saturating_sub(1));
        self.cancel_recognition();
        self.censor_words = None;
        if self.e.path != s.path {
            self.chat = self.clip.as_ref().map(|c|super::chat::Panel::for_source(c,&s)).unwrap_or_default();
            self.stop_player();
            self.cam_job = None;
            self.motion_job = None;
            self.trim_job = None;
            self.auto_blur = Default::default();
            self.studio = Default::default();
            self.cancel_pause_search();
            self.player.open(&s.path, s.size);
            self.frame_img = None;
            self.frame_raw = None;
            self.frame_tex = None;
            self.frame_blurs.clear();
            self.timeline_zoom = 1.;
            self.timeline_start = 0.;
            self.voices = if s.reel.is_some() {
                vec![]
            } else {
                crate::ff::restored_voices(&s.path)
            };
            self.player.seek(s.a);
        }
        self.e = s;
        self.previews.reset();
        self.clear_stock_frame();
        self.apply_voice();
        self.censor_matches = None;
        // после отмены шага аудио могло смениться или пропасть, а выбранного куска может уже не быть
        self.music_audio = None;
        self.banner_previews.clear();
        self.time_sel = None;
        self.sub_sel = None;
        self.grab = None;
        self.bn_hold = None;
        self.last_hold_end = None;
        self.time_sel = None;
        self.scrub = None;
        self.track_drag = None;
        self.line_drag = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        if self.e.stock != stock_was
            && let Some(st) = self.e.stock.clone() {
            self.pick_stock(&st);
            }
        if self.need_blur() {
            self.make_blur();
        }
        self.player.set_speed(self.e.speed);
        self.player.set_volume(self.e.volume);
        self.player.sound_edits(self.e.a, &self.e.ranges);
        self.hist_base = self.e.clone();
        self.hist_stamp = stamp(&self.e);
        self.dirty = false;
        self.saved_ok = false;
    }

    /// Убирает то, что сейчас выбрано: надпись, баннер или фразу субтитров.
    pub(super) fn delete_selected(&mut self) {
        match self.time_sel.take() {
            Some(TimeSel::Range(i)) => {
                self.line_drag = None;
                if i < self.e.ranges.len() {
                    self.e.ranges.remove(i);
                }
                return;
            }
            Some(TimeSel::Music) => {
                self.line_drag = None;
                self.e.music = None;
                self.music_audio = None;
                return;
            }
            None => {}
        }
        // начатое перетаскивание помнит номер слоя: после удаления он указал бы на соседний
        self.blur_drag = None;
        self.line_drag = None;
        self.out_drag = None;
        self.foot_drag = None;
        match self.e.layer {
            Some(Layer::Text(i)) if i < self.e.texts.len() => {
                self.remove_track(VideoTrack::Text(i));
                self.e.texts.remove(i);
                self.text_input.clear();
                self.e.layer = None;
            }
            Some(Layer::Blur(i)) if i < self.e.blurs.len() => {
                self.remove_track(VideoTrack::Blur(i));
                self.e.blurs.remove(i);
                self.e.layer = None;
            }
            Some(Layer::Banner(i)) if i < self.e.banners.len() => {
                self.remove_track(VideoTrack::Banner(i));
                self.e.banners.remove(i);
                self.e.layer = None;
            }
            _ => {
                if let Some(i) = self.sub_sel.filter(|i| *i < self.e.subs.len() && self.tool == 2) {
                    self.e.subs.remove(i);
                    if self.e.subs.is_empty() { self.clear_translation(); }
                    self.sub_sel = None;
                }
            }
        }
    }
}
