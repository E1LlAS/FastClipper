//! Субтитры, оформление фраз и запуск распознавания.
use super::*;

// Measure against the unscrolled inspector. Reading the current screen edge
// directly would move controls while the user is scrolling between groups.
fn keep_model_row_together(ui: &mut Ui) {
    let Some(area) = ui.stack().iter().find(|ancestor| {
        ancestor.kind() == Some(egui::UiKind::ScrollArea)
    }) else {
        return;
    };
    let remaining = area.max_rect.top() + ui.clip_rect().height() - ui.cursor().top();
    if remaining > 0. && remaining < w::CTL_H + 1. {
        ui.add_space(remaining + 1.);
    }
}

impl EditorUi {
    pub(super) fn tool_subs(&mut self, ui: &mut Ui, p: &Pal) {
        let top = ui.cursor().top();
        if ui.clip_rect().height() < 440. {
            ui.spacing_mut().item_spacing.y = 5.;
        }
        let requested = std::mem::take(&mut self.scroll_tools);
        let reveal = ui
            .scope(|ui| {
                let short = ui.clip_rect().height() < 440.;
                ui.spacing_mut().item_spacing.y = if short { 4. } else { 6. };
                self.phrase_editor(ui, p, requested)
            })
            .inner;
        if !self.e.subs.is_empty() {
            let compact = ui.available_width() >= 260.
                && self.e.caption_language.is_empty()
                && self.translation.job.is_none() && self.translation.note.is_empty()
                && self.translation_count() > 0;
            let search = |ui:&mut Ui, width:f32, query:&mut String| {
                let hint = if width < 225. { "Найти фразу…" } else { "Найти по словам или смыслу" };
                w::input(ui,p,query,hint,width).on_hover_text(
                    crate::t("Поиск по тексту субтитров. Для поиска по смыслу введи запрос и нажми «По смыслу»."),
                );
            };
            if compact {
                ui.horizontal(|ui|{
                    ui.spacing_mut().item_spacing.x = 6.;
                    let button = (w::button_width(ui, "Перевести…") + 3.).clamp(96.,128.);
                    let width = (ui.available_width() - button - ui.spacing().item_spacing.x).max(64.);
                    search(ui, width, &mut self.subtitle_query);
                    self.translation_controls(ui,p);
                });
            } else {
                self.translation_controls(ui,p);
                search(ui,ui.available_width(),&mut self.subtitle_query);
            }
        } else if self.translating() {
            self.translation_controls(ui,p);
        }
        let stamp = self.poll_semantic_result();
        let prerequisite = if self.is_exporting() {
            Some(crate::t("Дождись завершения экспорта."))
        } else if self.semantic_scan.is_some() {
            Some(crate::t("Поиск уже выполняется."))
        } else if self.e.subs.is_empty() {
            Some(crate::t("Сначала распознай речь или добавь субтитры."))
        } else if self.e.subs.len() > edit::clip_review::MAX_SEMANTIC_PHRASES {
            Some(crate::t("Локальная модель проверяет до 240 фраз. Поиск по словам доступен."))
        } else if self.subtitle_query.trim().is_empty() {
            Some(crate::t("Введи запрос."))
        } else {
            None
        };
        let status = self.semantic_probe.poll(ui.ctx(), prerequisite.is_none());
        let troubleshoot = prerequisite.is_none() && status.is_some_and(|s| s.reason().is_some());
        let install = status.is_some_and(|s| s.offers_install());
        let reason = prerequisite.or_else(|| {
            status.map_or(
                Some(crate::t("Проверяю локальный Ollama и наличие bge-m3.")),
                |s| s.reason(),
            )
        });
        if !self.subtitle_query.trim().is_empty() || self.semantic_scan.is_some() {
            ui.horizontal_wrapped(|ui| {
                let label = if self.semantic_scan.is_some() { crate::t("Ищу похожие фразы…") } else if ui.available_width() < 282. { crate::t("По смыслу · локально") } else { crate::t("По смыслу в субтитрах · локально") };
                let button = if troubleshoot {
                    let hint = if install { crate::t("Как установить") } else { crate::t("Открыть настройки") };
                    let (button,help)=w::feature_button_help(ui,p,label,Kind::Soft,reason.map(|why| (why,hint)));
                    if help { crate::app::request_dependency_settings(ui.ctx(),crate::app::SettingsAnchor::SubtitleSearch); }
                    button
                } else {
                    let button=ui.add_enabled_ui(reason.is_none(), |ui|w::button(ui,p,label,Kind::Soft)).inner;
                    match reason {
                        Some(why)=>button.on_disabled_hover_text(why),
                        None=>button.on_hover_text(crate::t("Сравнивает запрос с 240 фразами через локальный Ollama (127.0.0.1). Сходство текста не подтверждает, кто говорил и как реагировал.")),
                    }
                };
                if button.clicked() && reason.is_none() {
                    let query = self.subtitle_query.trim().to_owned();
                    let phrases: Vec<_> = self.e.subs.iter().map(|p| {
                        let source = self.e.caption_text(p);
                        match self.e.current_translation(p) {
                            Some(text) => format!("{source}\n{text}"),
                            None => source.into_owned(),
                        }
                    }).collect();
                    let (tx,rx) = std::sync::mpsc::channel();
                    let ctx = ui.ctx().clone();
                    self.semantic_matches = None;
                    self.semantic_scan = Some((stamp,rx));
                    std::thread::spawn(move || {
                        let _ = tx.send(edit::clip_review::semantic_subtitles(&query,&phrases));
                        ctx.request_repaint();
                    });
                }
                if troubleshoot
                    && w::button(ui,p,"Проверить снова",Kind::Soft).clicked() {
                    self.semantic_probe.retry();
                    ui.ctx().request_repaint();
                    }
                if self.semantic_matches.is_some() && w::button(ui,p,"По словам",Kind::Soft).clicked() {
                    self.semantic_matches = None;
                }
            });
        }
        let query = self.subtitle_query.trim();
        let indices: Vec<_> = self
            .semantic_matches
            .as_ref()
            .map(|(_, i)| i.clone())
            .unwrap_or_else(|| {
                self.e
                    .subs
                    .iter()
                    .enumerate()
                    .filter(|(_, phrase)| edit::clip_review::subtitle_matches(query, &phrase.text)
                        || self.e.current_translation(phrase).is_some_and(|text|edit::clip_review::subtitle_matches(query,text)))
                    .map(|(i, _)| i)
                    .collect()
            });
        if !self.e.subs.is_empty() && indices.is_empty() {
            w::wrap(ui, p, crate::t("Подходящих фраз не найдено."), w::T_HINT, true);
        }
        if !self.e.subs.is_empty() {
            self.phrase_list(ui, p, &indices, reveal, top);
            w::line(ui, p);
        }
        if !self.sub_note.0.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&self.sub_note.0)
                        .font(w::f(w::T_HINT))
                        .color(if self.sub_note.1 { p.danger } else { p.muted }),
                )
                .wrap(),
            );
            // модель не скачалась: даём прямой путь к архиву с ней и к инструкции, куда его положить
            let quality = subs::MODELS[self.sub_quality.min(subs::MODELS.len() - 1)].0;
            if self.sub_note.1
                && quality == subs::WHISPER
                && !subs::have_model(quality)
            {
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, "Скачать модель вручную", Kind::Soft)
                        .on_hover_text(
                            crate::t("Откроет в браузере страницу с архивом модели и инструкцией, куда его положить"),
                        )
                        .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(subs::models_page()));
                    }
                    if w::button(ui, p, "Открыть папку моделей", Kind::Soft)
                        .on_hover_text(crate::t("Сюда кладётся файл .bin из архива"))
                        .clicked()
                    {
                        let dir = store::models_dir().join("whisper");
                        let _ = std::fs::create_dir_all(&dir);
                        crate::app::open_path(&dir.to_string_lossy());
                    }
                });
            }
        }
        if let Some(note) = self.speech_note() {
            w::wrap(ui, p, note, w::T_HINT, true);
        }
        let model = subs::MODELS[self.sub_quality].0;
        let neural = store::neural();
        let ready = !self.sub_busy && neural && w::speech_ready(ui, model);
        if self.e.has_audio && self.e.subs.is_empty() && ready {
            self.first_tip(ui, p, "transcription", crate::t("Выбери язык записи. Распознавание охватит только отрезок между началом и концом клипа."));
        }
        keep_model_row_together(ui);
        ui.horizontal_wrapped(|ui| {
            let (action, hint) = if self.sub_busy {
                ("Остановить", crate::t("Прервать распознавание"))
            } else if !neural {
                (crate::t("Включить нейросети"), crate::t("Открыть настройки нейросетей"))
            } else if !ready {
                if model == subs::WHISPER {
                    (crate::t("Настроить Whisper"), crate::t("Узнать размер и установить Whisper"))
                } else {
                    (crate::t("Настроить TinyASR"), crate::t("Узнать размер и установить TinyASR"))
                }
            } else {
                ("Распознать речь", crate::t("Распознать речь в выбранном отрезке и расставить фразы по времени"))
            };
            let blocked = if self.translating() && !self.sub_busy {
                Some(crate::t("Дождись перевода или останови его в субтитрах."))
            } else if ready && self.speaker_job.is_some() {
                Some(crate::t("Дождись разметки голосов или нажми «Стоп» рядом с её прогрессом."))
            } else {
                None
            };
            let transcribe = w::feature_button(ui, p, action, Kind::Accent, blocked).on_hover_text(hint);
            #[cfg(test)]
            {
                super::subtitle_panel::record(ui, "transcribe", &transcribe);
                ui.data_mut(|d| d.insert_temp(egui::Id::unique("caption_transcribe_enabled"), transcribe.enabled()));
            }
            if transcribe.clicked() {
                // Recheck on click in case an external runtime changed since the UI probe.
                if !self.sub_busy && (!store::neural() || !subs::ready(model)) {
                    if store::neural() && !subs::ready(model) {
                        crate::app::request_speech_install(ui.ctx(), self.sub_quality);
                    } else {
                        crate::app::request_dependency_settings(ui.ctx(), crate::app::SettingsAnchor::Speech);
                    }
                } else {
                    self.recognize();
                }
            }
            let (name, code) = subs::LANGS[self.sub_lang];
            let speech = format!("{} · {}", crate::t("Язык речи"), crate::t(name));
            let full_width = ui.painter().layout_no_wrap(speech.clone(), w::f(w::T_HINT), p.text).size().x.ceil() + 38.;
            let (caption, width) = if full_width <= ui.available_size_before_wrap().x {
                (speech.clone(), full_width)
            } else {
                let short = if code == "auto" { crate::t("Авто").to_owned() } else { code.to_ascii_uppercase() };
                (format!("{} · {short}", crate::t("Речь")), 104.)
            };
            egui::ComboBox::from_id_salt("sublang")
                .selected_text(egui::RichText::new(caption).font(w::f(w::T_HINT)))
                .width(width)
                .show_combo(ui, |ui| {
                    for (i, l) in subs::LANGS.iter().enumerate() {
                        ui.fc_value(&mut self.sub_lang, i, crate::t(l.0));
                    }
                }).response.on_hover_text(speech);
        });
        {
            keep_model_row_together(ui);
            let model_picker = ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, "Модель", (TOOL_LABEL - 30.).min(66.), true);
                let previous = self.sub_quality;
                w::speech_picker(ui, p, "subq", &mut self.sub_quality);
                if previous != self.sub_quality && !self.sub_busy && self.sub_note.1 {
                    self.sub_note = (String::new(), false);
                }
            }).response;
            #[cfg(test)]
            super::subtitle_panel::record(ui, "model_picker", &model_picker);
            let _ = model_picker;
            {
                let (name, _, _, _) = subs::MODELS[self.sub_quality];
                let what = if !store::neural() {
                    crate::t("Разреши распознавание в настройках нейросетей.")
                } else if !w::speech_ready(ui, name) {
                    if name == subs::WHISPER {
                        crate::t("Для шумных записей. Нажми на Whisper, чтобы установить модель.")
                    } else {
                        crate::t("Установи TinyASR из комплекта приложения. Интернет не нужен.")
                    }
                } else if self.e.span() > 180.0 {
                    crate::t("Длинную запись распознаём по частям. Время зависит от длины и модели.")
                } else if self.sub_quality == 0 {
                    crate::t("Быстрая расшифровка. Работает без интернета.")
                } else {
                    crate::t("Для сложной речи и записей с шумом. Работает дольше.")
                };
                w::wrap(ui, p, what, w::T_HINT, true);
            }
        }
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Слов во фразе"), w::T_HINT, true);
            let before = self.sub_per;
            egui::ComboBox::from_id_salt("subper").selected_text((self.sub_per + 1).to_string()).width(50.0).show_combo(ui, |ui| {
                for i in 0..5 {
                    ui.fc_value(&mut self.sub_per, i, (i + 1).to_string());
                }
            }).response.on_hover_text(crate::t("Для следующего распознавания. Готовые фразы меняются только по кнопке «Пересобрать»."));
            if self.verified_words().is_empty() && before != self.sub_per {
                self.sub_note.0.clear();
            }
            if !self.verified_words().is_empty() && w::button(ui, p, "Пересобрать", Kind::Soft)
                .on_hover_text(crate::t("Заменяет текущие фразы текстом распознавания и сбрасывает ручные правки. Можно отменить.")).clicked()
            {
                self.request_rebuild();
            }
        });
        self.rebuild_translation_dialog(ui, p);
        self.censor_controls(ui, p);
        w::line(ui, p);
        self.sub_style(ui, p);
        if !self.e.subs.is_empty() {
            w::line(ui, p);
            if w::button(ui, p, "Убрать все", Kind::Ghost)
                .on_hover_text(crate::t("Убрать все субтитры. Одну выбранную фразу убирает клавиша Delete"))
                .clicked()
            {
                self.commit_step();
                self.e.subs.clear();
                self.clear_translation();
                self.e.words.clear();
                self.e.speech_origin = None;
                self.censor_matches = None;
                self.sub_sel = None;
                self.scroll_tools = true;
                self.sub_note = (
                    crate::t("Субтитры убраны. Вернуть их можно кнопкой «Отменить».").into(),
                    false,
                );
            }
        }
    }

    pub(super) fn add_sub_phrase(&mut self) {
        // The timeline can land between hundredths. Keep the actual time:
        // rounding up would make the new caption invisible at the playhead.
        let pos = self.player.now_pos().clamp(0.0, self.e.dur);
        if let Some(i) = self.e.subs.iter().position(|x| (x.t0 - pos).abs() < 0.005) {
            self.sub_sel = Some(i);
            self.scroll_tools = true;
            return;
        }
        let next = self
            .e
            .subs
            .iter()
            .map(|x| x.t0)
            .filter(|t| *t > pos)
            .fold(self.e.dur, f64::min);
        let end = (pos + 1.5).min(next);
        if end - pos < 0.02 {
            self.say(crate::t("Перед концом клипа или следующей фразой нет места. Переставь курсор немного назад."));
            return;
        }
        self.commit_step();
        for x in self.e.subs.iter_mut().filter(|x| x.t0 < pos && x.t1 > pos) {
            x.t1 = pos;
        }
        let at = self.e.subs.partition_point(|x| x.t0 < pos);
        self.e.subs.insert(
            at,
            Phrase {
                translation: None,
                speaker: 0,
                t0: pos,
                t1: end,
                text: crate::t("текст").into(),
            },
        );
        self.sub_sel = Some(at);
        self.scroll_tools = true;
    }

    /// Вид субтитров: шрифт, цвет, размер, анимация. Стоит в панели «Субтитры» между распознаванием и списком фраз,
    /// сворачивается кликом по заголовку, чтобы список фраз был ближе.
    pub(super) fn sub_style(&mut self, ui: &mut Ui, p: &Pal) {
        if self.reveal_favorite(ui, Favorite::SubtitleStyle) {
            self.sub_style_open = true;
        }
        if frame_ui::section(ui, p, crate::t("  Вид субтитров").trim(), "", self.sub_style_open)
            .on_hover_text(crate::t("Шрифт, цвет, размер и анимация субтитров. Клик сворачивает блок"))
            .clicked()
        {
            self.sub_style_open = !self.sub_style_open;
        }
        if !self.sub_style_open {
            return;
        }
        self.favorite_detail(ui, Favorite::SubtitleStyle);
        w::glass_group(
            ui,
            p,
            egui::Frame::new()
                .fill(p.card)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(10),
            |ui| {
                let inner = ui.available_width();
                ui.set_width(inner);
                ui.spacing_mut().item_spacing.y = 6.0;
                let lw = 82.0;
                let cw = (inner - lw - ui.spacing().item_spacing.x).max(60.);
                let lab = |ui: &mut Ui, t: &str| w::form_label(ui, p, t, lw, true);
                ui.horizontal(|ui| {
                    lab(ui, crate::t("Шрифт"));
                    font_picker(ui, p, "subfont", &mut self.e.sub.font, cw);
                });
                // кружки переносятся на вторую строку под первой, а не под подписью
                ui.horizontal(|ui| {
                    lab(ui, if self.e.speaker_colors {crate::t("Общий цвет")} else {crate::t("Цвет")});
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            tools::swatch_grid(ui, paint::COLORS.len() + 1);
                            for c in paint::COLORS {
                                if swatch(ui, p, c.1, self.e.sub.color == c.0, c.0).clicked() {
                                    self.e.sub.color = c.0.into();
                                }
                            }
                            custom_swatch(ui, p, "sub", &self.e.sub.color);
                        });
                        if let Some(hex) = custom_picker(ui, p, "sub", &self.e.sub.color) {
                            self.e.sub.color = hex;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    lab(ui, crate::t("Размер"));
                    tools::fit_value_slider(ui, 0.);
                    crate::w::number(
                        ui,
                        egui::Slider::new(&mut self.e.sub.size, 14.0..=220.0).max_decimals(0),
                    );
                });
                ui.horizontal(|ui| {
                    lab(ui, crate::t("Анимация"));
                    egui::ComboBox::from_id_salt("subanim")
                        .selected_text(crate::t(&self.e.sub.anim))
                        .width(cw)
                        .truncate()
                        .show_combo(ui, |ui| {
                            for a in SUB_ANIMS {
                                ui.fc_value(&mut self.e.sub.anim, a.to_string(), crate::t(a));
                            }
                        });
                });
                ui.horizontal(|ui| {
                    lab(ui, crate::t("Подсветка"));
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            tools::swatch_grid(ui, paint::COLORS.len());
                            for c in paint::COLORS.iter().filter(|c| c.0 != "Чёрный") {
                                if swatch(ui, p, c.1, self.e.sub.hi == c.0, c.0).clicked() {
                                    self.e.sub.hi = c.0.into();
                                }
                            }
                            custom_swatch(ui, p, "subhi", &self.e.sub.hi);
                        });
                        if let Some(hex) = custom_picker(ui, p, "subhi", &self.e.sub.hi) {
                            self.e.sub.hi = hex;
                        }
                    });
                });
                w::check(ui, p, &mut self.e.sub.upper, "ЗАГЛАВНЫМИ");
                if let Some(ph) = self.e.sub_at(self.player.now_pos()) {
                    let px = self.e.sub_px(&self.e.sub_text(ph), 1080);
                    if px <= 0. {
                        w::wrap(ui, p, crate::t("Фраза не помещается в кадре. Раздели её на несколько реплик или уменьши отступы."), w::T_HINT, true);
                    } else if px + 1. < self.e.sub.size {
                        w::wrap(
                            ui,
                            p,
                            crate::tf!(
                                "Размер текста уменьшен до {:.0} пкс. Раздели фразу, чтобы увеличить текст.",
                                px
                            ),
                            w::T_HINT,
                            true,
                        );
                    }
                }
                w::check(ui, p, &mut self.e.sub.plate, "Плашка под текстом");
                if self.e.sub.plate {
                    let s = &mut self.e.sub;
                    ui.horizontal(|ui| {
                        lab(ui, crate::t("Фон"));
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                tools::swatch_grid(ui, paint::COLORS.len() + 1);
                                for &(name, color) in paint::COLORS {
                                    if swatch(ui, p, color, s.plate_color == name, name).clicked() {
                                        s.plate_color = name.into();
                                    }
                                }
                                custom_swatch(ui, p, "subplate", &s.plate_color);
                            });
                            if let Some(hex) = custom_picker(ui, p, "subplate", &s.plate_color) {
                                s.plate_color = hex;
                            }
                        });
                    });
                    for (title, v, max) in [
                        ("Плотность", &mut s.plate_alpha, 100),
                        ("По ширине", &mut s.pad_x, 120),
                        ("По высоте", &mut s.pad_y, 90),
                        ("Углы", &mut s.radius, 100),
                    ] {
                        ui.horizontal(|ui| {
                            lab(ui, title);
                            tools::fit_value_slider(ui, 0.);
                            crate::w::number(
                                ui,
                                egui::Slider::new(v, 0..=max).suffix(if title == "Плотность" {
                                    "%"
                                } else {
                                    ""
                                }),
                            );
                        });
                    }
                }
            },
        );
    }

    fn recognize(&mut self) {
        self.start_recognition(false);
    }

    /// Results belong to this editor request. A minimized window can close
    /// without running the application's foreground event dispatcher.
    pub(crate) fn poll_transcription(&mut self) -> bool {
        while let Some(events) = self.sub_events.as_ref() {
            let event = match events.try_recv() {
                Ok(event) => event,
                Err(crossbeam_channel::TryRecvError::Empty) => {
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(250));
                    break;
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => Event::Subs(
                    Err(crate::t("Распознавание прервалось. Попробуй ещё раз.").into()),
                    self.sub_stop.clone(),
                    false,
                ),
            };
            let _ = self.event(event);
            if !self.sub_busy {
                self.sub_events = None;
                self.remember_draft(false);
                break;
            }
        }
        self.sub_busy
    }

    pub(super) fn cancel_recognition(&mut self) {
        self.translation = Default::default();
        self.speaker_job = None;
        self.speaker_note.clear();
        self.sub_stop.store(true, Ordering::SeqCst);
        self.sub_stop = Arc::new(AtomicBool::new(false));
        self.sub_busy = false;
        self.sub_events = None;
        self.sub_request = None;
    }

    pub(super) fn start_recognition(&mut self, find_only: bool) {
        if self.sub_busy {
            self.sub_stop.store(true, Ordering::SeqCst);
            self.sub_note = (crate::t("Останавливаю…").into(), false);
            return;
        }
        if self.translating() {
            self.sub_note = (crate::t("Дождись перевода или останови его в субтитрах.").into(),false);
            return;
        }
        if !find_only && self.speaker_job.is_some() {
            self.sub_note = (crate::t("Дождись разметки голосов или нажми «Стоп» рядом с её прогрессом.").into(), false);
            return;
        }
        let Some(origin) = SpeechOrigin::capture(&self.e) else {
            self.sub_note = (
                crate::t("Сначала открой доступный исходный файл и выбери отрезок.").into(),
                true,
            );
            return;
        };
        self.sub_busy = true;
        self.sub_request = Some(SpeechRequest {
            started: std::time::Instant::now(),
            model: subs::MODELS[self.sub_quality].0,
            origin,
            captions: (!find_only).then(|| self.e.subs.clone()),
        });
        let stop = Arc::new(AtomicBool::new(false));
        self.sub_stop = stop.clone();
        let (path, a, b) = (self.e.path.clone(), self.e.a, self.e.b);
        let track = self.e.audio_track;
        let q = subs::MODELS[self.sub_quality].0.to_string();
        let l = subs::LANGS[self.sub_lang].0.to_string();
        let (tx, rx) = crossbeam_channel::unbounded();
        self.sub_events = Some(rx);
        let ctx = self.ctx.clone();
        let launch = std::thread::Builder::new().name("fc-transcribe".into()).spawn(move || {
            let step = |t: String, _progress: f64| {
                let _ = tx.send(Event::SubsStep(t, stop.clone()));
            };
            let r = subs::transcribe_track(&path, a, b, &q, &l, &stop, &step, track);
            if tx.send(Event::Subs(r, stop, find_only)).is_ok() {
                ctx.request_repaint();
            }
        });
        if let Err(e) = launch {
            self.sub_events = None;
            self.sub_busy = false;
            self.sub_request = None;
            self.sub_note = (crate::tf!("Не получилось: {e}"), true);
            return;
        }
        self.ctx.request_repaint();
        self.sub_note = (crate::t("Готовлю распознавание…").into(), false);
    }
}

impl EditorUi {
    pub(super) fn poll_semantic_result(&mut self) -> u64 {
        let stamp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.e.path.hash(&mut h);
            self.subtitle_query.trim().hash(&mut h);
            for p in &self.e.subs {
                self.e.caption_text(p).hash(&mut h);
                self.e.current_translation(p).hash(&mut h);
            }
            h.finish()
        };
        if let Some((key, rx)) = &self.semantic_scan {
            let got = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err(crate::t("Локальный поиск не завершился.").into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                let current = *key == stamp;
                self.semantic_scan = None;
                if current {
                    match result {
                        Ok(found) => self.semantic_matches = Some((stamp, found)),
                        Err(err) => self.say(err),
                    }
                }
            }
        }
        if self
            .semantic_matches
            .as_ref()
            .is_some_and(|(key, _)| *key != stamp)
        {
            self.semantic_matches = None;
        }
        stamp
    }
}
