use super::*;

impl EditorUi {
    pub(in crate::editor_ui) fn studio_voice(&mut self, ui: &mut Ui, p: &Pal) {
        self.animate_controls(ui, p, Target::Sound);
        if !disclosure(
            ui,
            p,
            crate::t("Разделить аудио"),
            &mut self.studio.open_sound,
            self.e.studio.mix.is_some(),
        ) {
            return;
        }
        w::wrap(
            ui,
            p,
            crate::t("Модель отделяет голос от остального звука. Вместе с музыкой могут пропасть игровые звуки. Возможны искажения речи."),
            w::T_HINT,
            true,
        );
        let (from, to) = self.scope(ui, p, Task::Voice);
        let sample_from = self.player.now_pos().clamp(from, (to - 0.1).max(from));
        let sample_to = (sample_from + 5.).min(to);
        let reason = self.audio_unavailable();
        if let Some(reason) = reason {
            w::wrap(ui, p, reason, w::T_HINT, true);
        } else {
            self.first_tip(ui, p, "voice", crate::t("Поставь курсор на речь и нажми «Проба до 5 с». Проба не меняет клип."));
        }
        model_note(ui, p, Model::Voice);
        let ready = self.studio_progress(ui, p, Task::Voice, true) && reason.is_none();
        let track = self.e.audio_track.unwrap_or(0);
        let sample = self
            .studio
            .sample
            .as_ref()
            .is_some_and(|s| s.audio_track == track);
        ui.horizontal_wrapped(|ui| {
            if btn_if(
                ui,
                p,
                crate::t("Проба до 5 с"),
                Kind::Soft,
                ready && sample_to - sample_from >= 0.1,
            )
            .on_hover_text(crate::t("Обработать несколько секунд от курсора без изменения проекта"))
            .clicked()
            {
                self.studio_start(Task::Voice, true, move |e, work| {
                    stems::separate(e, sample_from, sample_to, work)
                        .map(|m| Outcome::Voice(m, true))
                });
            }
            if btn_if(ui, p, "Разделить", Kind::Accent, ready && to > from).clicked() {
                let gains = self
                    .studio
                    .sample
                    .as_ref()
                    .filter(|s| s.audio_track == track)
                    .map(|m| (m.voice, m.bed));
                self.studio_start(Task::Voice, true, move |e, work| {
                    let mut mix = stems::separate(e, from, to, work)?;
                    if let Some((voice, bed)) = gains {
                        mix.voice = voice;
                        mix.bed = bed;
                    }
                    Ok(Outcome::Voice(mix, false))
                });
            }
        });
        let Some(mix) = (if sample {
            self.studio.sample.as_ref()
        } else {
            self.e.studio.mix.as_ref()
        }) else {
            return;
        };
        let at = self.player.now_pos();
        let mut mix = mix.clone();
        let title = if sample {
            crate::t("Проба")
        } else {
            crate::t("В клипе")
        };
        w::label(
            ui,
            p,
            format!("{title} · {} – {}", t_fmt(mix.from), t_fmt(mix.to)),
            w::T_HINT,
            false,
        );
        let mut remove = false;
        if mix.audio_track != track {
            w::wrap(
                ui,
                p,
                crate::t("Голос выделен на другой озвучке. Выбери её или повтори разделение."),
                w::T_HINT,
                true,
            );
        } else if !mix.available() {
            w::wrap(
                ui,
                p,
                crate::t("Файл голоса недоступен. Повтори разделение."),
                w::T_HINT,
                true,
            );
        } else {
            if !sample {
                w::check(ui, p, &mut mix.enabled, "Применить к клипу");
            }
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, "Оставить голос", Kind::Soft)
                    .on_hover_text(crate::t("Убрать музыку и остальной фон"))
                    .clicked()
                {
                    mix.voice = 1.;
                    mix.bed = 0.;
                }
                if w::button(ui, p, "Приглушить музыку", Kind::Soft).clicked() {
                    mix.voice = 1.;
                    mix.bed = 0.25;
                }
                if w::button(ui, p, "Сохранить больше фона", Kind::Soft).clicked()
                {
                    mix.voice = 1.;
                    mix.bed = 0.7;
                }
            });
            for (name, gain) in [(crate::t("Голос"), &mut mix.voice), (crate::t("Музыка и фон"), &mut mix.bed)]
            {
                let mut percent = *gain * 100.;
                if number(ui, p, name, &mut percent, 0., 200., 1., " %") {
                    *gain = percent / 100.;
                }
            }
            let start = if !sample && at >= mix.from && at <= mix.to - 0.1 {
                at
            } else {
                mix.from
            };
            ui.horizontal_wrapped(|ui| {
                for (title, wet) in [(crate::t("Оригинал"), false), (crate::t("Результат"), true)] {
                    if btn_if(ui, p, title, Kind::Soft, reason.is_none()).clicked() {
                        self.listen_mix(mix.clone(), start, wet);
                    }
                }
                if self.audition_active() && w::button(ui, p, "Стоп", Kind::Soft).clicked() {
                    self.audio_ab = None;
                }
            });
        }
        let clear = if sample {
            crate::t("Закрыть пробу")
        } else {
            crate::t("Вернуть исходный звук")
        };
        if w::button(ui, p, clear, Kind::Ghost).clicked() {
            remove = true;
            self.audio_ab = None;
        }
        let current = if sample {
            &mut self.studio.sample
        } else {
            &mut self.e.studio.mix
        };
        *current = (!remove).then_some(mix);
    }
    fn listen_mix(&mut self, mut mix: stems::Mix, from: f64, wet: bool) {
        if self.watching() {
            self.toggle_play();
        }
        crate::censor::stop_audition();
        self.audio_ab = None;
        let duration = (mix.to - from).min(5.);
        if duration < 0.1 {
            self.say(crate::t("Выбери участок длиннее 0,1 с."));
            return;
        }
        mix.enabled = true;
        let filter = if wet {
            match mix
                .validate(&self.e)
                .and_then(|_| mix.filter(from, from + duration))
            {
                Ok(filter) => filter,
                Err(reason) => {
                    self.say(reason);
                    return;
                }
            }
        } else {
            None
        };
        let audio = crate::audio::Audio::edited(
            &self.e.path,
            from,
            duration,
            Arc::new(std::sync::atomic::AtomicU32::new(1f32.to_bits())),
            1.,
            filter,
            self.e.audio_track,
        );
        audio.open_gate();
        self.audio_ab = Some(audio);
    }
}
