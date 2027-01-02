use super::*;

fn language_name(code: &str) -> Option<&'static str> {
    subs::LANGS
        .iter()
        .take(3)
        .find(|l| l.1 == code)
        .map(|l| crate::t(l.0))
}

fn mode_name(mode: CaptionMode) -> &'static str {
    crate::t(match mode {
        CaptionMode::Original => "Оригинал",
        CaptionMode::Translated => "Перевод",
        CaptionMode::Both => "Оба языка",
    })
}

impl EditorUi {
    pub(in crate::editor_ui) fn rebuild_translation_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(n) = self.translation.confirm_rebuild else {
            return;
        };
        let mut confirm = false;
        let dialog = egui::Modal::new(egui::Id::unique("rebuild_translation_warning"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(w::GAP_L as i8))
            .show(ui.ctx(), |ui| {
                ui.set_width((ui.ctx().content_rect().width() - 54.).clamp(196., 350.));
                ui.spacing_mut().item_spacing.y = w::GAP_S;
                w::title(ui, p, crate::t("Пересобрать фразы?"), w::T_HEAD);
                w::wrap(ui, p, crate::tf!("Ручной перевод будет сброшен. Затронуто фраз — {n}. Правки можно вернуть кнопкой «Отменить»."), w::T_TEXT, false);
                ui.horizontal_wrapped(|ui| {
                    confirm = w::button(ui, p, "Пересобрать", Kind::Accent).clicked();
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() { ui.close(); }
                });
            });
        if dialog.should_close() || confirm {
            self.translation.confirm_rebuild = None;
        }
        if confirm && !self.translating() {
            self.commit_step();
            self.rechunk_preserving_voices();
        }
    }

    pub(in crate::editor_ui) fn translation_controls(&mut self, ui: &mut Ui, p: &Pal) {
        if let Some(job) = self.translation.job.as_ref() {
            let (done, total) = job.progress();
            let ready = job.ready.load(Ordering::Acquire);
            let percent = job.checked.load(Ordering::Relaxed);
            let label = if done > 0 {
                crate::tf!("Переведено · {done} из {total}")
            } else if ready {
                crate::t("Перевожу субтитры…").to_owned()
            } else if percent == 100 {
                crate::t("Запускаю Qwen…").to_owned()
            } else if percent > 0 {
                crate::tf!("Проверяю Qwen · {percent}%")
            } else {
                crate::t("Готовлю Qwen…").to_owned()
            };
            ui.horizontal(|ui| {
                if w::button(ui, p, "Стоп", Kind::Soft).clicked() {
                    self.stop_translation();
                }
                if done == 0 {
                    ui.add(egui::Spinner::new().size(14.).color(w::mark(p)));
                }
                w::wrap(ui, p, label, w::T_HINT, false);
            });
            if done > 0 {
                ui.add(
                    egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                        .desired_width(ui.available_width())
                        .desired_height(4.)
                        .fill(w::mark(p)),
                );
            }
            w::wrap(
                ui,
                p,
                crate::t("Правки субтитров остановят перевод."),
                w::T_HINT,
                true,
            );
            return;
        }
        if self.translation_count() == 0 {
            return;
        }
        let translated = language_name(&self.e.caption_language).is_some();
        let blocked = self.translation_blocker();
        let trigger = |ui: &mut Ui| {
            let hint = if translated {
                "Изменить язык перевода"
            } else {
                "Перевести субтитры…"
            };
            w::feature_button(ui, p, "Перевести…", Kind::Soft, blocked)
                .on_hover_text(crate::t(hint))
                .clicked()
        };
        let open = if translated {
            let mut mode = self.e.caption_mode;
            let modes = [
                CaptionMode::Original,
                CaptionMode::Translated,
                CaptionMode::Both,
            ];
            let full_label = |item| format!("{} · {}", crate::t("На видео"), mode_name(item));
            let width = ui.available_width();
            let button = w::button_width(ui, "Перевести…");
            let gap = 6.;
            let inline = width - button - gap >= 124.;
            let field = if inline {
                (width - button - gap).floor()
            } else {
                width
            };
            // A ComboBox width is a minimum. Give it a bounded child Ui and choose
            // the label using the widest mode, so switching never moves the row.
            let prefix_fits = modes.iter().all(|&item| {
                let label = ui
                    .painter()
                    .layout_no_wrap(full_label(item), w::f(w::T_TEXT), p.text);
                label.size().x.ceil() + 42. <= field
            });
            let mut select = |ui: &mut Ui| {
                let label = full_label(mode);
                let caption = if prefix_fits {
                    label.as_str()
                } else {
                    mode_name(mode)
                };
                ui.allocate_ui_with_layout(
                    vec2(field, w::CTL_H),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_width(field);
                        egui::ComboBox::from_id_salt("caption_output")
                            .width(field)
                            .truncate()
                            .selected_text(egui::RichText::new(caption).font(w::f(w::T_TEXT)))
                            .show_combo(ui, |ui| {
                                for item in modes {
                                    ui.fc_value(&mut mode, item, mode_name(item));
                                }
                            })
                            .response
                            .on_hover_text(label.as_str());
                    },
                );
            };
            let clicked = if inline {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    select(ui);
                    trigger(ui)
                })
                .inner
            } else {
                select(ui);
                trigger(ui)
            };
            if mode != self.e.caption_mode {
                self.set_caption_mode(mode);
            }
            clicked
        } else {
            trigger(ui)
        };
        if translated
            && self.e.caption_mode != CaptionMode::Original
            && let (n, Some(i)) = self.e.translation_gaps()
            && w::setup_link(ui, p, &crate::tf!("Без перевода · {n}"))
                .on_hover_text(crate::t("Перейти к первой фразе без перевода"))
                .clicked()
        {
            self.subtitle_query.clear();
            self.semantic_matches = None;
            self.semantic_scan = None;
            self.translation.editing_translation = true;
            self.choose_phrase(i, true);
            ui.ctx().request_repaint();
        }
        if open {
            self.open_translation();
        }
        if !self.translation.note.is_empty() {
            let ink = if self.translation.error {
                p.danger
            } else {
                p.muted
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&self.translation.note)
                        .font(w::f(w::T_HINT))
                        .color(ink),
                )
                .wrap(),
            );
        }
        if self.translation.open {
            self.translation_dialog(ui, p, store::neural());
        }
    }

    fn translation_dialog(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        self.translation.probe.poll(ui.ctx());
        let ready = enabled && self.translation_ready();
        let checking = enabled && !ready && self.translation.probe.running();
        let blocked = self.translation_blocker();
        let (_, target) = subs::LANGS[self.translation.target.min(2)];
        let (missing, automatic) = Plan::estimate(self, target);
        let n = if self.translation.refresh_all {
            missing + automatic
        } else {
            missing
        };
        let primary = if n == 0 {
            "Применить"
        } else if !enabled {
            "Включить нейросети"
        } else if ready {
            "Перевести"
        } else {
            "Настроить Qwen"
        };
        let mut start = false;
        let mut settings = false;
        let dialog = egui::Modal::new(egui::Id::unique("caption_translation"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(w::GAP_L as i8))
            .show(ui.ctx(), |ui| {
                let bounds = ui.ctx().content_rect();
                ui.set_width((bounds.width() - 54.).clamp(190., 370.));
                ui.spacing_mut().item_spacing.y = w::GAP_S;
                w::title(ui, p, crate::t("Перевод субтитров"), w::T_HEAD);
                let footer = w::modal_footer_space(ui, &[primary, "Отмена"]);
                w::modal_scroll((bounds.height() - 98. - footer).max(64.))
                    .id_salt("caption_translation_options")
                    .show(ui, |ui| {
                        if n > 0 {
                            w::label(
                                ui,
                                p,
                                crate::tf!("Фраз для перевода · {n}"),
                                w::T_HINT,
                                true,
                            );
                        } else {
                            w::label(ui, p, crate::t("Все фразы переведены."), w::T_HINT, true);
                        }
                        self.translation_options(ui, p);
                        if automatic > 0 {
                            w::check(ui, p, &mut self.translation.refresh_all, "Перевести заново")
                                .on_hover_text(crate::t(
                                    "Обновить и готовые фразы. Ручные правки сохранятся.",
                                ));
                        }
                        if let Some(reason) = blocked {
                            w::wrap(ui, p, reason, w::T_HINT, false);
                        }
                        if n == 0 {
                            return;
                        }
                        if !enabled {
                            w::wrap(
                                ui,
                                p,
                                crate::t("Включи нейросети в «Настройки → Нейросети»."),
                                w::T_TEXT,
                                false,
                            );
                        } else if ready {
                            w::wrap(
                                ui,
                                p,
                                crate::t("Перевод выполнит Qwen на этом компьютере."),
                                w::T_HINT,
                                true,
                            );
                        } else if checking {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                w::label(ui, p, crate::t("Проверяю Qwen…"), w::T_HINT, true);
                            });
                        } else {
                            w::wrap(
                                ui,
                                p,
                                crate::t("Для перевода на этом компьютере нужна модель Qwen."),
                                w::T_TEXT,
                                false,
                            );
                            if w::setup_link(ui, p, "Проверить снова").clicked() {
                                self.translation.probe.start();
                                ui.ctx().request_repaint();
                            }
                        }
                    });
                w::line(ui, p);
                ui.horizontal_wrapped(|ui| {
                    if ready || n == 0 {
                        start = w::feature_button(ui, p, primary, Kind::Accent, blocked).clicked();
                    } else if !checking {
                        settings = w::button(ui, p, primary, Kind::Accent).clicked();
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        ui.close();
                    }
                });
            });
        if dialog.should_close() {
            self.translation.open = false;
        } else if settings {
            self.translation.resume_setup = true;
            self.translation.open = false;
            crate::app::request_dependency_settings(ui.ctx(), crate::app::SettingsAnchor::Review);
        } else if start {
            self.start_translation();
        }
    }

    fn translation_options(&mut self, ui: &mut Ui, p: &Pal) {
        let languages = &subs::LANGS[..3];
        let target = &mut self.translation.target;
        *target = (*target).min(languages.len() - 1);
        let old_target = *target;
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Перевести на"), w::T_TEXT, false);
            egui::ComboBox::from_id_salt("caption_target_language")
                .width(136.)
                .selected_text(crate::t(languages[*target].0))
                .show_combo(ui, |ui| {
                    for (i, &(name, _)) in languages.iter().enumerate() {
                        ui.fc_value(target, i, crate::t(name));
                    }
                });
        });
        if old_target != *target {
            self.translation.refresh_all = false;
        }
        w::label(ui, p, crate::t("На видео"), w::T_TEXT, false);
        let mut both = usize::from(self.translation.mode == CaptionMode::Both);
        let options = ["Только перевод", "Оба языка"];
        if w::seg_width(ui, &options) <= ui.available_width() {
            w::seg(ui, p, "translation_output", &options, &mut both);
        } else {
            egui::ComboBox::from_id_salt("translation_output")
                .width(ui.available_width())
                .selected_text(crate::t(options[both]))
                .show_combo(ui, |ui| {
                    for (i, label) in options.into_iter().enumerate() {
                        ui.fc_value(&mut both, i, crate::t(label));
                    }
                });
        }
        let hint = if both == 1 {
            self.translation.mode = CaptionMode::Both;
            crate::t("Сверху будет оригинал, снизу — перевод.")
        } else {
            self.translation.mode = CaptionMode::Translated;
            crate::t("В готовом видео будет только перевод. Оригинал останется в проекте.")
        };
        w::wrap(ui, p, hint, w::T_HINT, true);
        if !self.e.caption_language.is_empty() {
            if self.e.caption_language != languages[*target].1 {
                w::wrap(
                    ui,
                    p,
                    crate::t(
                        "Смена языка заменит текущий перевод, включая ручные правки. Оригинал сохранится.",
                    ),
                    w::T_TEXT,
                    false,
                );
            } else if self
                .e
                .subs
                .iter()
                .any(|cue| cue.translation.as_ref().is_some_and(|t| t.manual))
            {
                w::wrap(
                    ui,
                    p,
                    crate::t("Для неизменённых фраз ручные правки сохранятся."),
                    w::T_HINT,
                    true,
                );
            }
        }
    }

    pub(in crate::editor_ui) fn translation_target(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        i: usize,
    ) -> bool {
        let Some(language) = language_name(&self.e.caption_language) else {
            self.translation.editing_translation = false;
            return false;
        };
        let Some(cue) = self.e.subs.get(i) else {
            return false;
        };
        let mut target = usize::from(self.translation.editing_translation);
        w::seg_fit(
            ui,
            p,
            "caption_edit_target",
            &["Оригинал", language],
            &mut target,
        );
        self.translation.editing_translation = target == 1;
        if cue
            .translation
            .as_ref()
            .is_some_and(|t| !t.text.trim().is_empty())
            && self.e.current_translation(cue).is_none()
        {
            w::wrap(
                ui,
                p,
                crate::t("Фраза изменилась. Проверь перевод."),
                w::T_HINT,
                false,
            );
        }
        self.translation.editing_translation
    }

    pub(in crate::editor_ui) fn translation_field(&mut self, ui: &mut Ui, p: &Pal, i: usize) {
        let Some(cue) = self.e.subs.get(i) else {
            return;
        };
        // A new mask or a changed source must invalidate both the old text and
        // the widget's undo buffer. Keep whitespace while the user is typing.
        let source = self.e.caption_text(cue);
        let mut text = cue
            .translation
            .as_ref()
            .filter(|t| t.language == self.e.caption_language && t.source == source.as_ref())
            .map(|t| t.text.clone())
            .unwrap_or_default();
        let id = egui::Id::unique("caption_translation_text").with((
            &self.e.path,
            &self.e.caption_language,
            self.e.subs.len(),
            i,
            source.as_ref(),
        ));
        let font = w::f(w::T_HEAD);
        let rows = if ui.clip_rect().height() < 412. { 2 } else { 3 };
        let height = ui.fonts_mut(|f| f.row_height(&font)).ceil() * rows as f32 + 2.;
        let focus = ui.memory(|m| m.has_focus(id));
        let frame = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1., if focus { p.accent } else { p.border }))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(8, 5));
        let response = w::input_group(ui, p, frame, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(id.with("scroll"))
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_enabled(
                        !self.translating(),
                        egui::TextEdit::multiline(&mut text)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(font)
                            .desired_rows(rows)
                            .hint_text(crate::t("Текст перевода"))
                            .desired_width(f32::INFINITY)
                            .min_size(Vec2::ZERO)
                            .margin(Vec2::ZERO),
                    )
                })
                .inner
        });
        if response.gained_focus() || response.clicked() || response.changed() {
            self.sub_sel = Some(i);
            self.e.layer = Some(Layer::Subs);
        }
        if response.changed() {
            self.update_translation_text(i, text);
        }
    }
}

#[cfg(test)]
mod tests;
