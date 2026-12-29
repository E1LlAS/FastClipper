//! Данные распознавания речи и выбор фрагментов для звукового сигнала.
use super::*;

impl EditorUi {
    pub(super) fn cached_transcript(&self) -> Option<&[subs::Word]> {
        self.e
            .speech_origin
            .as_ref()
            .filter(|origin| origin.covers(&self.e))
            .map(|_| self.e.words.as_slice())
    }

    pub(super) fn verified_words(&self) -> &[subs::Word] {
        self.cached_transcript().unwrap_or_default()
    }

    fn censor_evidence(&self) -> Option<(&SpeechOrigin, &[subs::Word])> {
        if let Some((origin, words)) = self
            .censor_words
            .as_ref()
            .filter(|(origin, _)| origin.covers(&self.e))
        {
            Some((origin, words))
        } else {
            self.e.speech_origin.as_ref().zip(self.cached_transcript())
        }
    }

    pub(super) fn censor_transcript(&self) -> Option<&[subs::Word]> {
        self.censor_evidence().map(|(_, words)| words)
    }

    pub(super) fn restore_caption_marks(&mut self) {
        if self.e.mask_subtitles && self.e.caption_marks.is_empty() && self.censor_transcript().is_some() {
            let transcript = self
                .censor_words
                .as_ref()
                .filter(|(o, _)| o.covers(&self.e))
                .map(|(_, words)| words.as_slice());
            self.e.match_existing_beeps(transcript);
        }
    }

    pub(super) fn tag_speech_signals(&mut self, origin: &SpeechOrigin, ranges: &[edit::Range]) {
        let mut tags = std::mem::take(&mut self.e.speech_signals);
        tags.retain(|tag| self.e.ranges.iter().any(|r| tag.identifies(&self.e, r)));
        for r in ranges.iter().filter(|r| !r.cut && r.beep > 0.) {
            if !tags.iter().any(|tag| tag.identifies(&self.e, r)) {
                tags.push(SpeechSignal::new(origin, &self.e, r));
            }
        }
        self.e.speech_signals = tags;
    }

    pub(super) fn is_stale_signal(&self, r: &edit::Range) -> bool {
        let tags = &self.e.speech_signals;
        if !tags.iter().any(|tag| tag.identifies(&self.e, r)) {
            return false;
        }
        let source = SpeechOrigin::capture(&self.e);
        tags.iter()
            .any(|tag| tag.identifies(&self.e, r) && !tag.belongs_to(source.as_ref()))
    }

    pub(super) fn words_for_censor(&self) -> &[subs::Word] {
        self.censor_transcript().unwrap_or_default()
    }

    pub(super) fn visual_review_note(&self, mode: analysis_scope::VisualMode) -> Option<&'static str> {
        match &self.e.visual_coverage {
            Some(coverage) if !coverage.is_current(&self.e, mode) => Some(
                crate::t("Исходник, отрезок, раскладка или режим изменились. Прежние области сохранены, но актуальная 18+ проверка ещё не пройдена."),
            ),
            None if self.e.blurs.iter().any(|b| b.auto) => Some(
                crate::t("Прежние области сохранены. Нет подтверждения, что 18+ проверка покрыла текущий отрезок."),
            ),
            _ => None,
        }
    }

    pub(super) fn speech_note(&self) -> Option<&'static str> {
        let current = (!self.e.speech_signals.is_empty())
            .then(|| SpeechOrigin::capture(&self.e))
            .flatten();
        if self.e.speech_signals.iter().any(|tag| {
            !tag.belongs_to(current.as_ref()) && self.e.ranges.iter().any(|r| tag.identifies(&self.e, r))
        }) {
            Some(
                crate::t("Некоторые сигналы относятся к прежней озвучке. Они не удалены: проверь эти участки на текущей дорожке."),
            )
        } else if self
            .e
            .speech_origin
            .as_ref()
            .is_some_and(|o| !o.matches_track(&self.e))
        {
            Some(
                crate::t("Субтитры и уже добавленные сигналы сохранены. Они могли относиться к прежней озвучке, проверь их. Для автоматических подсказок распознай текущую дорожку."),
            )
        } else if (!self.e.words.is_empty() || self.e.speech_origin.is_some())
            && self.cached_transcript().is_none()
        {
            Some(crate::t("Нет подтверждённого распознавания для всего отрезка. Субтитры и сигналы не менялись."))
        } else {
            None
        }
    }

    pub(super) fn censor_count(&mut self) -> usize {
        if self.censor_transcript().is_none() {
            self.censor_matches = None;
            return 0;
        }
        let revision = crate::user_words::revision();
        if let Some(matches) = &self.censor_matches
            && matches.current(&self.e, revision) {
            return matches.proposed.len();
            }
        let proposed = censor::suggested(self.words_for_censor(), self.e.a, self.e.b, &self.e.ranges);
        let count = proposed.len();
        self.censor_matches = Some(CensorMatches {
            revision,
            trim: (self.e.a, self.e.b),
            occupied: self.e.ranges.iter().map(|r| (r.t0, r.t1)).collect(),
            proposed,
        });
        count
    }

    pub(super) fn select_beep(&mut self, index: usize) {
        self.time_sel = Some(TimeSel::Range(index));
        if self.tracks_expanded {
            self.tracks_sidebar_tab = 0;
            self.tracks_sidebar = true;
        }
    }

    pub(super) fn apply_suggested_beeps(&mut self) {
        if self.censor_count() == 0 {
            return;
        }
        let Some(mut found) = self.censor_matches.take() else {
            return;
        };
        let count = found.proposed.len();
        let first = self.e.ranges.len();
        let at = self.e.a + found.proposed[0].t0;
        for r in &mut found.proposed {
            r.sound = self.beep_sound;
        }
        if let Some(origin) = self.censor_evidence().map(|(origin, _)| origin.clone()) {
            self.tag_speech_signals(&origin, &found.proposed);
        }
        let transcript = self
            .censor_words
            .as_ref()
            .filter(|(o, _)| o.covers(&self.e))
            .map(|(_, words)| words.as_slice());
        self.e.add_speech_beeps(found.proposed, transcript);
        self.select_beep(first);
        self.seek_preview(at);
        self.zoom_timeline(
            (self.timeline_length() / 12.0 / self.timeline_zoom).max(1.0),
            self.timeline_position(),
            Some(0.45),
        );
        self.say(crate::tf!("Сигналов добавлено: {count}. Проверь границы на слух."));
    }

    pub(super) fn add_beep(&mut self) {
        let abs = self.player.now_pos().clamp(self.e.a, self.e.b);
        let span = self.e.span();
        let here = (abs - self.e.a).min((span - 0.1).max(0.0));
        let word = self
            .words_for_censor()
            .iter()
            .find(|w| w.t0 <= abs && abs < w.t1)
            .cloned();
        let (t0, t1) = word
            .as_ref()
            .map(|w| {
                (
                    (w.t0 - 0.055 - self.e.a).max(0.),
                    (w.t1 + 0.075 - self.e.a).min(span),
                )
            })
            .unwrap_or((here, (here + 0.5).min(span)));
        self.e.ranges.push(edit::Range {
            t0,
            t1,
            cut: false,
            beep: censor::DEFAULT,
            sound: self.beep_sound,
        });
        if let Some(word) = word {
            self.e.remember_caption_word(word);
        }
        self.select_beep(self.e.ranges.len() - 1);
    }

    /// Предпросмотр и применение используют одни и те же границы исходника.
    pub(super) fn range_at(&self, at: f64, cut: bool) -> edit::Range {
        let span = self.e.span().max(0.0);
        let here = ((at - self.e.a).clamp(0.0, span) * 10.0).round() / 10.0;
        let t0 = here.min((span - 0.5).max(0.0));
        edit::Range {
            t0,
            t1: (t0 + 2.0).min(span),
            cut,
            beep: 0.0,
            sound: Default::default(),
        }
    }

    pub(super) fn add_range(&mut self, range: edit::Range) {
        self.e.ranges.push(range);
        self.time_sel = Some(TimeSel::Range(self.e.ranges.len() - 1));
    }

    /// «Добавить аудио»: файл с компьютера идёт под клипом. Настройки прежнего файла сохраняются.
    pub(super) fn pick_music(&mut self) {
        let exts: Vec<&str> = [edit::AUD_EXT, edit::VID_EXT].concat();
        let Some(f) = rfd::FileDialog::new()
            .add_filter(crate::t("Аудио и видео"), &exts)
            .pick_file()
        else {
            return;
        };
        let path = f.to_string_lossy().to_string();
        let (dur, _, has_sound) = crate::ff::probe(&path);
        if !has_sound {
            self.say(crate::t("В этом файле нет звука. Выбери другой."));
            return;
        }
        self.add_sound(path, dur);
    }

    pub(super) fn add_sound(&mut self, path: String, dur: f64) {
        let old = self.e.music.take();
        self.e.music = Some(edit::Music {
            path,
            vol: old.as_ref().map(|m| m.vol).unwrap_or(0.5),
            at: old.as_ref().map(|m| m.at).unwrap_or(0.0),
            from: 0.0,
            dur,
            repeat: old.as_ref().is_some_and(|m| m.repeat),
            length: old.and_then(|m| m.length),
        });
        self.music_audio = None;
        self.time_sel = Some(TimeSel::Music);
    }
}
