use super::*;

mod score;
use crate::review::{self, Availability, Snapshot};

fn status(s: &Snapshot) -> String {
    let processed = s.done + s.skipped;
    if s.running {
        if s.message.starts_with("Останавливаю") {
            return s.message.clone();
        }
        crate::tf!("{} · обработано {processed} из {}", s.phase, s.total)
    } else if s.skipped > 0 {
        crate::tf!(
            "Оценено {} из {} · без изменений {}. {}",
            s.done, s.total, s.skipped, s.message
        )
    } else {
        crate::tf!("Оценено клипов — {}", s.done)
    }
}
impl App {
    pub(super) fn poll_current_models(&mut self) {
        if self.components.managed_delete_started() {
            self.eng.reviews.cancel();
        }
        let stopped = self.components.stopping();
        let finished = self.components.model_poll();
        if finished {
            self.editor.semantic_probe.retry();
            crate::upscale::refresh_capability();
            self.model_check.cancel();
        }
        // Keep the legacy setup marker for profiles opened by older builds.
        if (stopped || finished) && !self.cfg(|c| c.model_setup_started) {
            self.set_cfg(|c| c.model_setup_started = true);
        }
    }

    pub(super) fn model_tick(&mut self, ui: &mut Ui) {
        let enabled = self.cfg(|c| c.neural_enabled);
        self.poll_current_models();
        if !enabled {
            self.components.stop_download();
            self.eng.reviews.cancel();
            return;
        }
        if self.components.first_speech_enable(ui) {
            self.set_cfg(|c| c.tinyasr_setup_done = true);
        }
        if self.model_check.state == Availability::Unknown {
            self.model_check.start();
        }
        self.model_check.poll(ui.ctx());
        self.components
            .external_rating(self.model_check.state == Availability::Ready);
    }

    pub(super) fn review_settings(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut store::Config) {
        use review::install::{self, QWEN};
        let current = self.eng.reviews.snapshot();
        let bundled = install::installed(&store::tools_dir(), QWEN).is_some();
        let external = self.model_check.state == Availability::Ready;
        let active = bundled || external;
        let rating_on = review::enabled(cfg);
        ui.horizontal_wrapped(|ui| {
            if cfg.neural_enabled
                && w::toggle(ui, p, &mut cfg.rate_clips).changed()
                && !cfg.rate_clips
            {
                self.eng.reviews.cancel();
            }
            w::title(ui, p, crate::t("Оценивать новые клипы"), w::T_TEXT);
            w::help(ui, p, review::REVIEW_HELP);
            if active
                && rating_on
                && cfg.rate_clips
                && !current.running
                && w::button(ui, p, "Оценить сохранённые", Kind::Soft)
                    .on_hover_text(crate::t("Оценит новые клипы и обновит прежние оценки. Полные записи и актуальные оценки пропустит."))
                    .clicked()
            {
                let ids = self
                    .store
                    .lock()
                    .unwrap()
                    .clips
                    .iter()
                    .filter(|c| review::eligible(c) && c.neural_review.as_ref().is_none_or(review::Review::legacy))
                    .map(|c| c.id.clone())
                    .collect::<Vec<_>>();
                self.start_rating(ids);
            }
        });
        if cfg.neural_enabled {
            let info = if !active {
                crate::t("Для перевода достаточно установить Qwen. Оценивать можно клипы до 3 минут.")
            } else if !cfg.rate_clips {
                crate::t("Перевод субтитров в редакторе работает и без оценки клипов.")
            } else if crate::subs::available_model().is_some() {
                crate::t("Кадры и речь · после сохранения клипа до 3 минут · на этом ПК")
            } else {
                crate::t("Пока только кадры. Для анализа речи установи TinyASR или Whisper с модулем распознавания.")
            };
            w::wrap(ui, p, info, w::T_HINT, true);
        }
        if current.total > 0 {
            ui.horizontal_wrapped(|ui| {
                if current.running && w::button(ui, p, "Остановить оценку", Kind::Soft).clicked()
                {
                    self.eng.reviews.cancel();
                }
                w::wrap(ui, p, status(&current), w::T_HINT, true);
            });
        }
    }

    fn start_rating(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            self.say(crate::t("Нет доступных клипов для оценки."));
            return;
        }
        let n = self.eng.reviews.submit(&self.store, ids);
        if n > 0 {
            self.say(crate::tf!("Клипов в очереди на оценку — {n}."));
        } else {
            self.say(crate::t("Оценка этих клипов уже запущена."));
        }
    }

    fn rating_model_available(&self) -> bool {
        self.model_check.state == Availability::Ready
            || review::install::installed(&store::tools_dir(), review::install::QWEN).is_some()
    }

    fn rating_ready(&self) -> bool {
        self.cfg(review::enabled) && self.rating_model_available()
    }

    pub(super) fn review_menu(&mut self, ui: &mut Ui, p: &Pal, li: usize, compact: bool) {
        let s = self.eng.reviews.snapshot();
        let active = self.rating_ready();
        let text = if s.running {
            crate::tf!("ИИ · {}/{}", s.done + s.skipped, s.total)
        } else {
            crate::t("Оценить с ИИ").into()
        };
        let slot = w::button_width(ui, "Оценить с ИИ");
        let resp = if compact {
            w::button(ui, p, "ИИ", if s.running { Kind::Accent } else { Kind::Soft })
                .on_hover_text(if s.running { text } else { crate::t("Оценить клипы по кадрам и речи").into() })
        } else if s.running && w::button_width(ui, &text) > slot {
            w::button_exact(ui, p, "Оценить с ИИ", Kind::Accent, slot).on_hover_text(text)
        } else {
            w::button_exact(ui, p, if s.running { &text } else { "Оценить с ИИ" }, Kind::Soft, slot)
        };
        if !active {
            if resp
                .on_hover_text(crate::t("Настроить оценку клипов по кадрам и речи"))
                .clicked()
            {
                request_dependency_settings(ui.ctx(), SettingsAnchor::Review);
            }
            return;
        }
        egui::Popup::menu(&resp)
            .align(egui::RectAlign::BOTTOM_END)
            .show(|ui| {
                ui.set_width(245.);
                if s.total > 0 {
                    w::wrap(ui, p, status(&s), w::T_HINT, true);
                    ui.separator();
                }
                let clips = self.visible(li);
                let sel = clips
                    .iter()
                    .filter(|c| self.lists[li].sel.contains(&c.id) && review::eligible(c))
                    .map(|c| c.id.clone())
                    .collect::<Vec<_>>();
                let fresh = clips
                    .iter()
                    .filter(|c| c.neural_review.is_none() && review::eligible(c))
                    .map(|c| c.id.clone())
                    .collect::<Vec<_>>();
                let old = clips
                    .iter()
                    .filter(|c| c.neural_review.as_ref().is_some_and(review::Review::legacy) && review::eligible(c))
                    .map(|c| c.id.clone())
                    .collect::<Vec<_>>();
                if !sel.is_empty()
                    && ui
                        .fc_button(crate::tf!("Оценить выбранные ({})", sel.len()))
                        .clicked()
                {
                    self.start_rating(sel);
                    ui.close();
                }
                if !old.is_empty()
                    && ui
                        .fc_button(crate::tf!("Обновить старые оценки ({})", old.len()))
                        .on_hover_text(crate::t("Повторно разберёт клипы из этого списка по новой шкале. Если файл недоступен, прежняя оценка сохранится."))
                        .clicked()
                {
                    self.start_rating(old);
                    ui.close();
                }
                if !fresh.is_empty()
                    && ui
                        .fc_button(crate::tf!("Оценить в этом списке ({})", fresh.len()))
                        .on_hover_text(crate::t("Только клипы без оценки ИИ"))
                        .clicked()
                {
                    self.start_rating(fresh);
                    ui.close();
                }
                if s.running && ui.fc_button(crate::t("Остановить оценку")).clicked() {
                    self.eng.reviews.cancel();
                    ui.close();
                }
                if ui.fc_button(crate::t("Настройки оценки")).clicked() {
                    self.model_check.start();
                    request_dependency_settings(ui.ctx(), SettingsAnchor::Review);
                    ui.close();
                }
            });
    }

    pub(super) fn score_order(&mut self, ui: &mut Ui, p: &Pal, li: usize, compact: bool) {
        let top = self.lists[li].sort == Some((Col::Score, true));
        let resp = w::button_compact(ui, p, "По оценке", if top { Kind::Accent } else { Kind::Soft }, compact);
        if resp
            .on_hover_text(if top {
                crate::t("Вернуть порядок добавления")
            } else {
                crate::t("Показать лучшие оценки первыми")
            })
            .clicked()
        {
            self.lists[li].sort = (!top).then_some((Col::Score, true));
        }
    }
}
