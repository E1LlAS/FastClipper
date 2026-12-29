//! Проверка повторов, поиск пауз, предпрослушивание и обработка звука.
use super::*;

impl EditorUi {
    pub(super) fn poll_duplicate_review(&mut self) {
        let Some(current) = self.clip.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        if let Some(scan) = &self.duplicate_scan {
            let got = match scan.rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err(crate::t("Не удалось завершить сравнение.").into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                let current_scan = scan.id == current;
                self.duplicate_scan = None;
                if current_scan {
                    match result {
                        Ok(result) => {
                            let n = result.matches.len();
                            self.duplicate_matches = result.matches;
                            self.say(if result.unreadable > 0 {
                                crate::tf!("Похожих: {n}. Не удалось прочитать: {}.", result.unreadable)
                            } else if n > 0 {
                                crate::tf!("Похожих клипов: {n}. Проверь их в «Ещё».")
                            } else {
                                crate::t("Среди проверенных клипов похожих не найдено.").into()
                            });
                        }
                        Err(e) => self.say(e),
                    }
                }
            }
        }
    }

    pub(super) fn duplicate_review_ui(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(current) = self.clip.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        if self.queue.len() < 2 || !(1.0..=180.).contains(&self.e.dur) {
            let reason = if self.queue.len() < 2 {
                crate::t("Сравнение работает по очереди редактора. Выдели несколько клипов и открой их вместе.")
            } else {
                crate::t("Для сравнения нужен клип длиной от 1 секунды до 3 минут.")
            };
            w::feature_button(ui, p, "Найти похожие клипы", Kind::Soft, Some(reason));
            w::wrap(ui, p, reason, w::T_HINT, true);
            return;
        }
        if let Some(scan) = &self.duplicate_scan {
            let mut cancel = false;
            ui.horizontal_wrapped(|ui| {
                w::label(
                    ui,
                    p,
                    crate::tf!(
                        "Проверено: {} из {}",
                        scan.checked.load(Ordering::Relaxed),
                        scan.total
                    ),
                    w::T_HINT,
                    true,
                );
                cancel = w::button(ui, p, "Остановить сравнение", Kind::Soft).clicked();
            });
            if cancel {
                self.duplicate_scan = None;
                self.say(crate::t("Сравнение остановлено. Клипы не изменились."));
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150));
            }
        } else if self.is_exporting() {
            let (_, help) = w::feature_button_help(
                ui,
                p,
                crate::t("Найти похожие клипы"),
                Kind::Soft,
                Some((
                    crate::t("Идёт экспорт. Сравнение будет доступно после завершения."),
                    crate::t("К результату"),
                )),
            );
            if help {
                self.narrow_page = 2;
                self.tracks_sidebar_tab = 1;
                ui.close();
            }
        } else if w::button(ui, p, "Найти похожие клипы", Kind::Soft)
            .on_hover_text(
                crate::t("Сравнивает все локальные клипы близкой длительности в открытой очереди. Ничего не удаляет."),
            )
            .clicked()
        {
            let source = (self.e.path.clone(), self.e.dur);
            let candidates: Vec<_> = self
                .queue
                .iter()
                .filter(|c| c.id != current && edit::clip_review::comparable_length(source.1, c.duration))
                .filter_map(|c| {
                    self.editor_path(c)
                        .filter(|path| std::path::Path::new(path).is_file())
                        .map(|path| (c.id.clone(), path.to_owned(), c.duration))
                })
                .collect();
            if candidates.is_empty() {
                self.say(crate::t("В очереди нет локальных клипов близкой длительности (от 1 секунды до 3 минут)."));
            } else {
                let total = candidates.len();
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx = ui.ctx().clone();
                let stop = Arc::new(AtomicBool::new(false));
                let checked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                self.duplicate_scan = Some(DuplicateScan {
                    id: current,
                    stop: stop.clone(),
                    checked: checked.clone(),
                    total,
                    rx,
                });
                self.duplicate_matches.clear();
                std::thread::spawn(move || {
                    let result =
                        edit::clip_review::find_visual_duplicates(&source, &candidates, &stop, &checked);
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
        }
        let mut open = None;
        if !self.duplicate_matches.is_empty() {
            w::label(ui, p, crate::t("Возможные дубли по кадрам"), w::T_HINT, true);
            ui.horizontal_wrapped(|ui| {
                for (i, c) in self
                    .queue
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| self.duplicate_matches.contains(&c.id))
                {
                    if w::button(ui, p, &crate::tf!("Клип {}", i + 1), Kind::Soft)
                        .on_hover_text(&c.title)
                        .clicked()
                    {
                        open = Some(i);
                    }
                }
            });
        }
        if let Some(i) = open {
            self.queue_go(i);
        }
    }

    fn audition_dialogue(&mut self, enhanced: bool) {
        if self.watching() {
            self.toggle_play();
        }
        crate::censor::stop_audition();
        self.audio_ab = None;
        let from = self.player.now_pos().clamp(self.e.a, self.e.b);
        let duration = (self.e.b - from).min(5.0);
        if duration < 0.1 {
            self.say(crate::t("Передвинь курсор на нужный фрагмент."));
            return;
        }
        // Both versions use the same source, selected track, position and output gain.
        let audio = crate::audio::Audio::edited(
            &self.e.path,
            from,
            duration,
            Arc::new(std::sync::atomic::AtomicU32::new(1f32.to_bits())),
            1.0,
            enhanced.then(|| edit::audio_tools::ENHANCE.to_owned()),
            self.e.audio_track,
        );
        audio.open_gate();
        self.audio_ab = Some(audio);
    }

    pub(super) fn silence_key(&self) -> SilenceKey {
        (
            self.e.path.clone(),
            self.e.a,
            self.e.b,
            self.e.audio_track.unwrap_or(0),
        )
    }

    pub(super) fn cancel_pause_search(&mut self) {
        if let Some((_, _, stop)) = self.pause_scan.take() {
            stop.store(true, Ordering::Release);
        }
    }

    pub(super) fn poll_pause_search(&mut self) {
        let key = self.silence_key();
        if self
            .pause_scan
            .as_ref()
            .is_some_and(|(active, _, _)| *active != key)
        {
            self.cancel_pause_search();
        }
        if let Some((scan_key, rx, _)) = &self.pause_scan {
            let got = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err(crate::t("Не удалось завершить поиск пауз.").into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                let same = *scan_key == key;
                self.pause_scan = None;
                if same {
                    match result {
                        Ok(r) if r.is_empty() => self.say(crate::t("Подходящих пауз не найдено.")),
                        Ok(r) => {
                            self.pause_review = Some((key.clone(), r));
                            self.say(crate::t("Найдены паузы. Проверь результаты в «Ещё»."));
                        }
                        Err(e) => self.say(e),
                    }
                }
            }
        }
        if self
            .pause_review
            .as_ref()
            .is_some_and(|(review_key, _)| *review_key != key)
        {
            self.pause_review = None;
        }
    }

    pub(super) fn audio_unavailable(&self) -> Option<&'static str> {
        if self.is_exporting() {
            Some(crate::t("Дождись завершения экспорта."))
        } else if self.e.path.is_empty() {
            Some(crate::t("Сначала открой видео."))
        } else if !self.e.has_audio {
            Some(crate::t("В исходном файле нет звуковой дорожки."))
        } else {
            None
        }
    }

    pub(super) fn pause_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let key = self.silence_key();
        let audio_unavailable = self.audio_unavailable();
        let enabled = audio_unavailable.is_none();
        ui.horizontal_wrapped(|ui| {
            if self.pause_scan.is_some() {
                if w::button(ui, p, "Остановить поиск пауз", Kind::Soft).clicked() {
                    self.cancel_pause_search();
                    self.say(crate::t("Поиск пауз остановлен."));
                }
                return;
            }
            let scan_reason = audio_unavailable.or_else(|| {
                if !(0.8..=3600.).contains(&self.e.span()) {
                    Some(crate::t("Выбери отрезок от 0,8 секунды до часа."))
                } else {
                    None
                }
            });
            if w::button_dim(ui, p, "Найти паузы", Kind::Soft, scan_reason.is_none(), false)
                .on_hover_text(
                    crate::t("Найти тихие участки от 0,8 секунды. Вырезки появятся только после подтверждения."),
                )
                .on_disabled_hover_text(scan_reason.unwrap_or_default())
                .clicked()
                && scan_reason.is_none()
            {
                let (tx, rx) = std::sync::mpsc::channel();
                let req = key.clone();
                let ctx = ui.ctx().clone();
                let stop = Arc::new(AtomicBool::new(false));
                self.pause_scan = Some((key.clone(), rx, stop.clone()));
                self.pause_review = None;
                std::thread::spawn(move || {
                    let result =
                        edit::audio_tools::silence_candidates(&req.0, req.1, req.2 - req.1, req.3, &stop);
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
        });
        if let Some((_, ranges)) = &self.pause_review {
            let label = crate::tf!("Добавить вырезки: {}", ranges.len());
            let mut add = false;
            let mut dismiss = false;
            ui.horizontal_wrapped(|ui| {
                add = w::button_dim(ui, p, &label, Kind::Soft, enabled, false)
                    .on_disabled_hover_text(audio_unavailable.unwrap_or_default())
                    .on_hover_text(crate::t("Добавить на таймлайн. Границы можно изменить, а вырезки удалить или отменить Ctrl+Z."))
                    .clicked() && enabled;
                dismiss = w::button(ui,p,"Не добавлять",Kind::Soft).clicked();
            });
            if add {
                let count = edit::audio_tools::add_silence_ranges(&mut self.e, ranges);
                self.pause_review = None;
                self.say(crate::tf!(
                    "Добавлено вырезок: {count}. Проверь границы на таймлайне."
                ));
            } else if dismiss {
                self.pause_review = None;
            }
        }
    }

    pub(super) fn enhance_audio_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let audio_unavailable = self.audio_unavailable();
        let enabled = audio_unavailable.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(enabled, |ui| {
                w::check(ui, p, &mut self.e.improve_audio, "Улучшить звук при экспорте")
            })
            .inner
            .on_hover_text(crate::t("Шумоподавление, выравнивание громкости и ограничение пиков исходной дорожки."))
            .on_disabled_hover_text(audio_unavailable.unwrap_or_default());
            let preview_reason = audio_unavailable.or_else(|| {
                (self.e.b - self.player.now_pos().max(self.e.a) < 0.1)
                    .then_some(crate::t("Передвинь курсор ближе к началу фрагмента."))
            });
            // The two listening actions belong together, including on a second row.
            let width = w::button_width(ui, "До").max(w::button_width(ui, "После"));
            let pair = width * 2. + ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(
                vec2(pair, w::CTL_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    for (label, enhanced, tip) in [
                        ("До", false, crate::t("Пять секунд исходного звука от курсора")),
                        ("После", true, crate::t("Тот же фрагмент с обработкой, без изменения проекта")),
                    ] {
                        let button = ui.add_enabled_ui(preview_reason.is_none(), |ui| {
                            w::button_exact(ui, p, label, Kind::Soft, width)
                        }).inner;
                        if button.on_hover_text(tip)
                            .on_disabled_hover_text(preview_reason.unwrap_or_default())
                            .clicked() && preview_reason.is_none()
                        {
                            self.audition_dialogue(enhanced);
                        }
                    }
                },
            );
            if self.audition_active() && w::button(ui, p, "Стоп звука", Kind::Soft).clicked() {
                self.audio_ab = None;
            }
        });
    }
}
