//! Субтитры, оформление фраз и запуск распознавания.
use super::*;

impl EditorUi {
    pub(super) fn tool_subs(&mut self, ui: &mut Ui, p: &Pal) {
        let requested = std::mem::take(&mut self.scroll_tools);
        let reveal = ui
            .scope(|ui| {
                let short = ui.clip_rect().height() < 440.;
                ui.spacing_mut().item_spacing.y = if short { 4. } else { 6. };
                self.phrase_editor(ui, p, requested)
            })
            .inner;
        if !self.e.subs.is_empty() {
            let width = ui.available_width();
            w::input(
                ui,
                p,
                &mut self.subtitle_query,
                "Найти по словам или смыслу",
                width,
            )
            .on_hover_text(
                crate::t("Поиск по тексту субтитров. Для поиска по смыслу введи запрос и нажми «По смыслу»."),
            );
        }
        let stamp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.e.path.hash(&mut h);
            self.subtitle_query.trim().hash(&mut h);
            for p in &self.e.subs {
                p.text.hash(&mut h);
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
                    let phrases: Vec<_> = self.e.subs.iter().map(|p|p.text.clone()).collect();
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
                    .filter(|(_, phrase)| edit::clip_review::subtitle_matches(query, &phrase.text))
                    .map(|(i, _)| i)
                    .collect()
            });
        if !self.e.subs.is_empty() && indices.is_empty() {
            w::wrap(ui, p, crate::t("Подходящих фраз не найдено."), w::T_HINT, true);
        }
        if !self.e.subs.is_empty() {
            self.phrase_list(ui, p, &indices, reveal);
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
        ui.horizontal_wrapped(|ui| {
            let model = subs::MODELS[self.sub_quality].0;
            let (action, hint) = if self.sub_busy {
                (crate::t("Остановить"), crate::t("Прервать распознавание"))
            } else if !store::neural() {
                (crate::t("Включить нейросети"), crate::t("Открыть настройки нейросетей"))
            } else if !w::speech_ready(ui, model) {
                if model == subs::WHISPER {
                    (crate::t("Настроить Whisper"), crate::t("Открыть настройки и установить Whisper"))
                } else {
                    (crate::t("Настроить TinyASR"), crate::t("Открыть настройки и установить TinyASR"))
                }
            } else {
                (crate::t("Распознать речь"), crate::t("Распознать речь в выбранном отрезке и расставить фразы по времени"))
            };
            if w::button(ui, p, action, Kind::Accent).on_hover_text(hint).clicked() {
                // Recheck on click in case an external runtime changed since the UI probe.
                if !self.sub_busy && (!store::neural() || !subs::ready(model)) {
                    crate::app::request_dependency_settings(ui.ctx(), crate::app::SettingsAnchor::Speech);
                } else {
                    self.recognize();
                }
            }
            egui::ComboBox::from_id_salt("sublang")
                .selected_text(crate::t(subs::LANGS[self.sub_lang].0))
                .width(104.0)
                .show_combo(ui, |ui| {
                    for (i, l) in subs::LANGS.iter().enumerate() {
                        ui.fc_value(&mut self.sub_lang, i, crate::t(l.0));
                    }
                });
        });
        {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, "Модель", (TOOL_LABEL - 30.).min(66.), true);
                let previous = self.sub_quality;
                w::speech_picker(ui, p, "subq", &mut self.sub_quality);
                if previous != self.sub_quality && !self.sub_busy && self.sub_note.1 {
                    self.sub_note = (String::new(), false);
                }
            });
            {
                let (name, _, _, _) = subs::MODELS[self.sub_quality];
                let what = if !store::neural() {
                    crate::t("Разреши распознавание в настройках нейросетей.")
                } else if !w::speech_ready(ui, name) {
                    if name == subs::WHISPER {
                        crate::t("Для шумных записей. Установи Whisper в настройках нейросетей.")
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
                self.rechunk();
            }
        });
        self.censor_controls(ui, p);
        w::line(ui, p);
        self.sub_style(ui, p);
        if !self.e.subs.is_empty() {
            w::line(ui, p);
            if w::button(ui, p, "Убрать все", Kind::Ghost)
                .on_hover_text(crate::t("Убрать все субтитры. Одну выбранную фразу убирает клавиша Delete"))
                .clicked()
            {
                self.e.subs.clear();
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
        for x in self.e.subs.iter_mut().filter(|x| x.t0 < pos && x.t1 > pos) {
            x.t1 = pos;
        }
        let at = self.e.subs.partition_point(|x| x.t0 < pos);
        self.e.subs.insert(
            at,
            Phrase {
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
        let total = ui.available_width();
        // Reserve the original glyph's advance so the caption and its hit target stay put.
        let arrow = if self.sub_style_open {
            '\u{e136}'
        } else {
            '\u{e13a}'
        };
        let format = egui::TextFormat {
            font_id: w::fb(w::T_TEXT),
            color: p.muted,
            ..Default::default()
        };
        let width = ui
            .painter()
            .layout_no_wrap(arrow.to_string(), format.font_id.clone(), p.muted)
            .size()
            .x;
        let mut head = egui::text::LayoutJob::default();
        head.append(
            &arrow.to_string(),
            0.,
            egui::TextFormat {
                color: Color32::TRANSPARENT,
                ..format.clone()
            },
        );
        head.append(crate::t("  Вид субтитров"), 0., format);
        let hr = ui
            .add(egui::Label::new(head).sense(Sense::click()))
            .on_hover_text(crate::t("Шрифт, цвет, размер и анимация субтитров. Клик сворачивает блок"));
        w::icon_hover_for(
            ui,
            hr.rect.left_center() + vec2(width * 0.5, 0.),
            arrow,
            w::T_TEXT,
            p.muted,
            hr.id,
            hr.enabled() && (hr.hovered() || hr.has_focus()),
        );
        if hr.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if hr.clicked() {
            self.sub_style_open = !self.sub_style_open;
        }
        if !self.sub_style_open {
            return;
        }
        w::glass_group(
            ui,
            p,
            egui::Frame::new()
                .fill(p.card)
                .corner_radius(CornerRadius::same(10))
                .inner_margin(10),
            |ui| {
                let inner = total - 20.0;
                ui.set_width(inner);
                ui.spacing_mut().item_spacing.y = 6.0;
                let lw = 82.0;
                let cw = (inner - lw - 8.0).max(90.0);
                let lab = |ui: &mut Ui, t: &str| {
                    let (r, _) = ui.allocate_exact_size(vec2(lw, 28.0), Sense::hover());
                    ui.painter()
                        .text(r.left_center(), Align2::LEFT_CENTER, t, w::f(w::T_TEXT), p.muted);
                };
                ui.horizontal(|ui| {
                    lab(ui, crate::t("Шрифт"));
                    font_picker(ui, p, "subfont", &mut self.e.sub.font, cw);
                });
                // кружки переносятся на вторую строку под первой, а не под подписью
                ui.horizontal(|ui| {
                    lab(ui, crate::t("Цвет"));
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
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
                    ui.spacing_mut().slider_width = (cw - 52.0).max(60.0);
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
                            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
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
                                ui.spacing_mut().item_spacing = vec2(2., 2.);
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
                        (crate::t("Плотность"), &mut s.plate_alpha, 100),
                        (crate::t("По ширине"), &mut s.pad_x, 120),
                        (crate::t("По высоте"), &mut s.pad_y, 90),
                        (crate::t("Углы"), &mut s.radius, 100),
                    ] {
                        ui.horizontal(|ui| {
                            lab(ui, title);
                            ui.spacing_mut().slider_width = (cw - 58.).max(60.);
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

    pub(super) fn cancel_recognition(&mut self) {
        self.sub_stop.store(true, Ordering::SeqCst);
        self.sub_stop = Arc::new(AtomicBool::new(false));
        self.sub_busy = false;
        self.sub_request = None;
    }

    pub(super) fn start_recognition(&mut self, find_only: bool) {
        if self.sub_busy {
            self.sub_stop.store(true, Ordering::SeqCst);
            self.sub_note = (crate::t("Останавливаю…").into(), false);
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
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let step = |t: String, _progress: f64| {
                let _ = tx2.send(Event::SubsStep(t, stop.clone()));
            };
            let r = subs::transcribe_track(&path, a, b, &q, &l, &stop, &step, track);
            let _ = tx.send(Event::Subs(r, stop, find_only));
        });
        self.sub_note = (crate::t("Готовлю распознавание…").into(), false);
    }
}
