//! Инструменты выделения, надписей, внешнего вида и времени.
use super::*;

/// Reserve a stable value column, including the sign or percent suffix.
/// Call inside the row so the minimum field width stays local to the slider.
pub(super) fn fit_value_slider(ui: &mut Ui, after: f32) {
    let room = ui.available_rect_before_wrap().width() - after;
    let spacing = ui.spacing_mut();
    spacing.interact_size.x = spacing.interact_size.x.max(60.);
    spacing.slider_width = (room - spacing.interact_size.x - spacing.item_spacing.x).max(36.);
}

/// A separate stepper already shows the number. Wrap the rail if it gets too short.
pub(super) fn fit_plain_slider(ui: &mut Ui) {
    if ui.available_rect_before_wrap().width() < 48. {
        ui.end_row();
    }
    ui.spacing_mut().slider_width = ui.available_rect_before_wrap().width().max(48.);
}

/// Balance wrapped rows so the custom colour wheel isn't stranded on its own.
pub(super) fn swatch_grid(ui: &mut Ui, count: usize) {
    let room = (ui.available_width() - 1.).max(28.);
    let capacity = (room / 28.).floor() as usize;
    let columns = count.div_ceil(count.div_ceil(capacity)).max(2);
    let gap = ((room - 28. * columns as f32) / (columns - 1) as f32).clamp(0., 8.);
    ui.spacing_mut().item_spacing = vec2(gap, 2.);
}

impl EditorUi {
    pub(super) fn tool_rects(&mut self, ui: &mut Ui, p: &Pal) {
        if ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("camera_mode_help")))
            .unwrap_or(false)
        {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        let panel_h = ui.clip_rect().height();
        ui.spacing_mut().item_spacing.y = if panel_h < 475. {
            3.
        } else if panel_h < 565. {
            4.
        } else {
            6.
        };
        self.framing_controls(ui, p);
        let tex = self.frame_tex.as_ref().map(|t| t.id());
        if self.e.mode != "split" {
            ui.add_space(4.0);
            let region = if matches!(self.e.mode.as_str(), "fill" | "crop") {
                self.e.fill_rect()
            } else {
                self.e.crop.unwrap_or([0., 0., 1., 1.])
            };
            if frame_ui::picker(
                ui,
                p,
                &mut self.e.shape,
                crate::t("Форма рамки"),
                &mut self.shape_panel,
                tex,
                region,
                self.e.size,
            ) && self.need_blur()
            {
                self.make_blur();
            }
            return;
        }
        ui.add_space(4.0);
        w::line(ui, p);
        ui.add_space(4.0);
        let active = self.e.active;
        let heading = match self.e.rects[active].name.as_str() {
            "Игра" => crate::t("Форма игры").to_owned(),
            "Камера" => crate::t("Форма камеры").to_owned(),
            _ => crate::tf!("Форма камеры {}", active + 1),
        };
        let region = self.e.rects[active].rect;
        if frame_ui::picker(
            ui,
            p,
            &mut self.e.rects[active].shape,
            &heading,
            &mut self.shape_panel,
            tex,
            region,
            self.e.size,
        ) && self.need_blur()
        {
            self.make_blur();
        }
        let share_help = crate::t("Доля — сколько высоты клипа занимает выбранная рамка. Границу между рамками можно тянуть мышью на окне «Что получится». Там же можно тянуть саму картинку в рамке, а колесом мыши приблизить или отдалить её.");
        let share_text = |edit: &crate::edit::Edit| {
            let hs = edit.heights(edit.main_h());
            let parts: Vec<String> = edit
                .rects
                .iter()
                .zip(hs)
                .zip(edit.shares())
                .map(|((r, h), s)| format!("{} {s:.0}% ({h} px)", crate::i18n::region_label(&r.name).to_lowercase()))
                .collect();
            let sd = if edit.has_sdvg() {
                crate::tf!(
                    " {} ещё фоновое видео {} px.",
                    if edit.sdvg_top {
                        crate::t("Сверху")
                    } else {
                        crate::t("Снизу")
                    },
                    edit.sdvg_h
                )
            } else {
                String::new()
            };
            crate::tf!("Сверху вниз: {}.{sd}", parts.join(", "))
        };
        if self.e.rects.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                let top = ui.next_widget_position();
                w::form_label(ui, p, "Доля в клипе", TOOL_LABEL, true);
                ui.interact(
                    Rect::from_min_size(top, vec2(TOOL_LABEL, w::CTL_H)),
                    ui.scope_id().with("share_help"),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!("{}\n{share_help}", share_text(&self.e)));
                let mut v = self.e.shares()[self.e.active.min(self.e.rects.len() - 1)];
                if w::stepper(ui, p, &mut v, 5.0, 10.0, 90.0, 0, " %") {
                    self.e.set_share(self.e.active, v);
                }
                let mut s = v as f32;
                fit_plain_slider(ui);
                if crate::w::number(ui, egui::Slider::new(&mut s, 10.0..=90.0).show_value(false)).changed() {
                    self.e.set_share(self.e.active, s as f64);
                }
            });
        }
        {
            let a = self.e.active.min(self.e.rects.len() - 1);
            let mut free = self.e.rects[a].free;
            if w::check(ui, p, &mut free, "Менять ширину и высоту отдельно").on_hover_text(crate::t("Потяни за сторону рамки на исходнике. Уголки меняют оба размера. По краям можно оставить чёрные поля или размыть фон.")).changed() {
                self.e.rects[a].free = free;
                if !free {
                    self.e.refit();
                }
                if self.need_blur() {
                    self.make_blur();
                }
            }
        }
    }

    pub(super) fn tool_texts(&mut self, ui: &mut Ui, p: &Pal) {
        let mut sel_text = match self.e.layer {
            Some(Layer::Text(i)) if self.e.texts.get(i).is_some_and(|t| t.chat.is_none()) => Some(i),
            _ => None,
        };
        let plain: Vec<_> = (0..self.e.texts.len()).filter(|&i|self.e.texts[i].chat.is_none()).collect();
        if plain.len()>1 || (sel_text.is_none() && !plain.is_empty()) {
            let mut selected = sel_text;
            let name = |i: usize| crate::tf!("{} из {} · {}", plain.iter().position(|&j|j==i).unwrap_or(0) + 1, plain.len(), self.e.texts[i].text);
            egui::ComboBox::from_id_salt("text_items")
                .selected_text(sel_text.map_or_else(|| crate::t("Выбрать надпись").into(), name))
                .width(ui.available_width())
                .truncate()
                .show_combo(ui, |ui| {
                    for &i in &plain {
                        ui.fc_value(&mut selected, Some(i), name(i));
                    }
                });
            if let Some(i) = selected.filter(|_| sel_text != selected) {
                self.select_text(i);
                self.jump_overlay(Layer::Text(i), false);
                sel_text = selected;
            }
        }
        let mut clicked = false;
        let editing = sel_text.is_some();
        let r = w::input_row(ui, p, &mut self.text_input, "Текст надписи", |ui| {
            let label = if editing { "Новая" } else { "Добавить" };
            clicked = w::button(ui, p, label, Kind::Accent)
                .on_hover_text(if editing {
                    crate::t("Начать другую надпись. Текущая уже в клипе.")
                } else {
                    crate::t("Добавить на текущем кадре · Enter")
                })
                .clicked();
        });
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if let Some(i) = sel_text {
            if r.changed() && !self.text_input.trim().is_empty() {
                self.e.texts[i].text = self.text_input.clone();
            }
            if r.lost_focus() && self.text_input.trim().is_empty() {
                self.text_input = self.e.texts[i].text.clone();
            }
            if clicked {
                self.text_input.clear();
                self.e.layer = None;
                sel_text = None;
                r.request_focus();
            } else {
                self.overlay_times(ui, p, Layer::Text(i));
                self.animate_controls(ui, p, edit::studio::keys::Target::Label(i));
                if self.e.layer != Some(Layer::Text(i)) {
                    sel_text = None;
                }
            }
        } else if clicked || enter {
            self.add_text_at_cursor();
        }
        if sel_text.is_some() {
            w::line(ui, p);
        }
        let label_w = 64.;
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Шрифт", label_w, true);
            let width = (ui.available_width() - 2. * (w::CTL_H + 4. + ui.spacing().item_spacing.x)).max(48.);
            if font_picker(ui, p, "tfont", &mut self.text_font, width)
                && let Some(i) = sel_text {
                self.e.texts[i].font = self.text_font.clone();
                }
            if let Some(n) = font_buttons(ui, p) {
                self.say(n);
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Цвет", label_w, true);
            // кружки, как у субтитров: двенадцать названий в ряд не помещались и уходили за край.
            // В узкой колонке кружки переносятся на вторую строку под первой, а не под подписью
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    swatch_grid(ui, paint::COLORS.len() + 1);
                    for (k, c) in paint::COLORS.iter().enumerate() {
                        if swatch(ui, p, c.1, self.text_hex.is_none() && self.text_color == k, c.0).clicked()
                        {
                            self.text_color = k;
                            self.text_hex = None;
                            if let Some(i) = sel_text {
                                self.e.texts[i].color = c.0.into();
                            }
                        }
                    }
                    custom_swatch(ui, p, "text", self.text_hex.as_deref().unwrap_or(""));
                });
                // палитра: любой цвет, а не только двенадцать готовых
                let cur = self
                    .text_hex
                    .clone()
                    .unwrap_or_else(|| paint::COLORS[self.text_color].0.to_string());
                if let Some(hex) = custom_picker(ui, p, "text", &cur) {
                    if let Some(i) = sel_text
                        && let Some(t) = self.e.texts.get_mut(i) {
                        t.color = hex.clone();
                        }
                    self.text_hex = Some(hex);
                }
            });
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Размер", label_w, true);
            fit_value_slider(ui, 0.);
            if crate::w::number(ui,egui::Slider::new(&mut self.text_size, 30.0..=180.0).max_decimals(0))
                .on_hover_text(crate::t("Длинные надписи переносятся по словам. Если места мало, шрифт временно уменьшается. Сократи текст, чтобы вернуть выбранный размер."))
                .changed()
                && let Some(i) = sel_text {
                self.e.texts[i].size = self.text_size;
                }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Начало", label_w, true);
            egui::ComboBox::from_id_salt("tanim")
                .selected_text(crate::t(TEXT_ANIMS[self.text_anim]))
                .width(ui.available_width())
                .truncate()
                .show_combo(ui, |ui| {
                    for (k, a) in TEXT_ANIMS.iter().enumerate() {
                        if ui.fc_value(&mut self.text_anim, k, crate::t(a)).changed()
                            && let Some(i) = sel_text {
                            self.e.texts[i].anim = a.to_string();
                            }
                    }
                });
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Уход", label_w, true);
            egui::ComboBox::from_id_salt("text_out")
                .selected_text(crate::t(edit::TEXT_OUTS[self.text_out]))
                .width(ui.available_width())
                .truncate()
                .show_combo(ui, |ui| {
                    for (k, a) in edit::TEXT_OUTS.iter().enumerate() {
                        if ui.fc_value(&mut self.text_out, k, crate::t(a)).changed()
                            && let Some(i) = sel_text {
                            self.e.texts[i].out = a.to_string();
                            }
                    }
                })
                .response
                .on_hover_text(crate::t("Анимация заканчивается на правом краю надписи на дорожке."));
        });
        hint_help(
            ui,
            p,
            crate::t("За середину полоски можно двигать надпись, за края — менять длину."),
            crate::t("Нажми на время и введи секунды или минуты и секунды. Кнопка «Здесь» берёт позицию текущего кадра. Чтобы добавить ещё одну надпись, нажми «Новая»."),
        );
    }

    /// Короткая проба звучит отдельно от ролика. Сам ролик на паузе не перематываем.
    pub(super) fn sound_picker(&mut self, ui: &mut Ui, p: &Pal, mut sound: Sound, volume: f32) -> Sound {
        let prior = sound;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let play_w = w::button_width(ui, "Прослушать").max(w::button_width(ui, "Стоп"));
            if ui.available_width() >= 52. + 126. + play_w + 16. {
                w::form_label(ui, p, "Сигнал", 52., true);
            }
            // В horizontal_wrapped available_width() отдаёт всю строку даже после подписи.
            let combo_w = (ui.available_rect_before_wrap().width() - play_w - 10.).clamp(126., 180.);
            egui::ComboBox::from_id_salt("beep_sound")
                .selected_text(sound.label())
                .width(combo_w)
                .show_combo(ui, |ui| {
                    for &candidate in censor::SOUNDS {
                        ui.fc_value(&mut sound, candidate, candidate.label());
                    }
                })
                .response
                .on_hover_text(crate::t("Выбрать звук сигнала"));
            if sound != prior {
                censor::stop_audition();
            }
            let playing = censor::auditioning();
            if playing {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(60));
            }
            if w::button_exact(
                ui,
                p,
                if playing {
                    "Стоп"
                } else {
                    "Прослушать"
                },
                Kind::Soft,
                play_w,
            )
            .on_hover_text(if playing {
                crate::t("Остановить образец")
            } else {
                crate::t("Послушать только сигнал")
            })
            .clicked()
            {
                if playing {
                    censor::stop_audition();
                } else {
                    if self.watching() {
                        self.toggle_play();
                    }
                    self.music_audio = None;
                    for preview in self.banner_previews.values_mut() {
                        preview.audio = None;
                    }
                    censor::audition(sound, volume);
                }
                ui.ctx().request_repaint();
            }
        });
        sound
    }

    pub(super) fn censor_controls(&mut self, ui: &mut Ui, p: &Pal) {
        if !self.e.has_audio {
            return;
        }
        if !self.sub_busy {
            let model = subs::MODELS[self.sub_quality].0;
            let language = crate::t(subs::LANGS[self.sub_lang].0);
            if let Some(note) = self.speech_note() {
                w::wrap(ui, p, note, w::T_HINT, true);
            }
            let previous = self.e.mask_subtitles;
            w::check(ui,p,&mut self.e.mask_subtitles,"Скрывать слова в субтитрах")
                .on_hover_text(crate::t("Заменить запиканные слова звёздочками в кадре, на шкале и в готовом видео. Исходный текст доступен при редактировании фразы."));
            if !previous && self.e.mask_subtitles {
                self.restore_caption_marks();
            }
            if self.censor_transcript().is_none() {
                if w::button(ui, p, "Найти мат", Kind::Soft)
                    .on_hover_text(
                        crate::t("Распознать речь и найти слова по словарю. Субтитры и их время останутся как есть."),
                    )
                    .clicked()
                {
                    self.start_recognition(true);
                }
            } else if matches!(self.line_drag, Some(LineDrag::A(_) | LineDrag::B(_))) {
                // На длинной записи пересчёт каждого сдвига ручки тормозил бы перемотку.
                w::label(
                    ui,
                    p,
                    crate::t("Проверю слова, когда отпустишь край отрезка."),
                    w::T_HINT,
                    true,
                );
            } else {
                let count = self.censor_count();
                if count > 0 {
                    self.beep_sound = self.sound_picker(ui, p, self.beep_sound, censor::DEFAULT);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    let hint = if count > 0 {
                        crate::t("Использует уже распознанные слова. Заменит звук на свободных участках. Исходный текст и время фраз сохранятся.")
                    } else {
                        crate::t("Среди уже распознанных слов нет новых совпадений. Добавь свои слова или проверь речь заново.")
                    };
                    if w::button_dim(ui, p, &crate::tf!("Запикать мат ({count})"), Kind::Soft, count > 0, false)
                        .on_hover_text(hint).clicked() && count > 0 {
                        self.apply_suggested_beeps();
                    }
                    if w::button(ui, p, "Проверить заново", Kind::Soft)
                        .on_hover_text(crate::tf!("Ещё раз распознать речь для поиска мата. Модель «{model}», язык «{language}». Субтитры, их время и добавленные сигналы останутся как есть.")).clicked() {
                        self.start_recognition(true);
                    }
                });
            }
        }
        let revision = crate::user_words::revision();
        crate::user_words::controls(ui, p);
        if revision != crate::user_words::revision() {
            ui.ctx().request_repaint();
        }
    }

    /// Настройки того, что выбрано на шкале: вырезанный кусок, кусок без звука или аудио под клипом.
    pub(super) fn tool_time(&mut self, ui: &mut Ui, p: &Pal) {
        let span = self.e.span();
        let here = ((self.player.now_pos() - self.e.a).clamp(0.0, span) * 10.0).round() / 10.0;
        if w::button(ui, p, "Назад к инструментам", Kind::Soft)
            .on_hover_text(crate::t("Закрыть эти настройки и вернуться к выбранной вкладке"))
            .clicked()
        {
            censor::stop_audition();
            self.time_sel = None;
            return;
        }
        ui.add_space(4.0);
        match self.time_sel {
            Some(TimeSel::Range(i)) if i < self.e.ranges.len() => {
                let mut r = self.e.ranges[i].clone();
                let mut gone = false;
                if r.cut {
                    // In the narrow layout the inspector replaces the transport after a cut.
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, crate::t("Вырезано"), w::T_TEXT, false);
                        gone = w::button(ui, p, "Вернуть кусок", Kind::Soft)
                            .on_hover_text(crate::t("Вернуть этот кусок как в исходнике: клавиша Delete"))
                            .clicked();
                    });
                    w::wrap(ui, p, crate::t("Этот участок исчезнет вместе со звуком."), w::T_HINT, true);
                } else {
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, crate::t("Звук на участке"), w::T_TEXT, false);
                        let mut mode = usize::from(r.beep > 0.);
                        if w::seg(ui, p, "range_audio", &["Тишина", "Сигнал"], &mut mode) {
                            censor::stop_audition();
                            r.beep = if mode == 0 { 0. } else { censor::DEFAULT };
                        }
                        w::help(
                            ui,
                            p,
                            "Меняется только звук исходника. Музыка и добавленные медиа продолжают играть.",
                        );
                    });
                    if r.beep > 0. {
                        if self.is_stale_signal(&r) {
                            w::wrap(
                                ui,
                                p,
                                crate::t("Сигнал остался от прежней озвучки. Прослушай участок перед экспортом."),
                                w::T_HINT,
                                true,
                            );
                            if w::button(ui, p, "Сигнал проверен", Kind::Soft).clicked()
                                && let Some(origin) = SpeechOrigin::capture(&self.e) {
                                let mut tags = std::mem::take(&mut self.e.speech_signals);
                                tags.retain(|tag| !tag.identifies(&self.e, &r));
                                tags.push(SpeechSignal::new(&origin, &self.e, &r));
                                self.e.speech_signals = tags;
                                }
                        }
                        self.signal_settings(ui, p, i, &mut r);
                    }
                }
                // Автоматический сигнал между ручными участками тишины бывает короче
                // 0,1 с. При открытии его нельзя расширять за счёт соседнего участка.
                let gap = (r.t1 - r.t0).clamp(0.0, 0.1);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    w::form_label(ui, p, "С", 30., true);
                    let lo = r.t0.min(0.0);
                    let hi = (r.t1 - gap).max(r.t0);
                    w::stepper(ui, p, &mut r.t0, 0.1, lo, hi, 2, crate::t(" с"));
                    let compact = ui.available_rect_before_wrap().width() < w::button_width(ui, "Здесь");
                    if w::button_dim(ui, p, "Здесь", Kind::Soft, here <= hi, compact)
                        .on_hover_text(crate::t("Кусок начнётся там, где сейчас стоит просмотр"))
                        .on_disabled_hover_text(crate::t("Перемести курсор воспроизведения ближе к началу фрагмента."))
                        .clicked()
                        && here <= hi
                    {
                        r.t0 = here;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    w::form_label(ui, p, "По", 30., true);
                    let lo = (r.t0 + gap).min(r.t1);
                    let hi = (self.e.dur - self.e.a).max(span).max(r.t1);
                    w::stepper(ui, p, &mut r.t1, 0.1, lo, hi, 2, crate::t(" с"));
                    let compact = ui.available_rect_before_wrap().width() < w::button_width(ui, "Здесь");
                    if w::button_dim(ui, p, "Здесь", Kind::Soft, here >= lo, compact)
                        .on_hover_text(crate::t("Кусок закончится там, где сейчас стоит просмотр"))
                        .on_disabled_hover_text(crate::t("Перемести курсор воспроизведения ближе к концу фрагмента."))
                        .clicked()
                        && here >= lo
                    {
                        r.t1 = here;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if w::button(
                        ui,
                        p,
                        if r.cut {
                            "Показать"
                        } else {
                            "Проверить в клипе"
                        },
                        Kind::Soft,
                    )
                    .on_hover_text(crate::t("Проиграть участок с полутора секундами до и после него"))
                    .clicked()
                    {
                        self.seek_preview(self.e.a + (r.t0 - 1.5).max(0.0));
                        if !self.player.playing {
                            self.toggle_play();
                        }
                        self.audition_end = Some((self.e.a + r.t1 + 1.5).min(self.e.b));
                    }
                    if !r.cut && w::button(ui, p, "Удалить", Kind::Danger)
                        .on_hover_text(crate::t("Вернуть этот кусок как в исходнике: клавиша Delete"))
                        .clicked()
                    {
                        gone = true;
                    }
                });
                if gone {
                    censor::stop_audition();
                    self.delete_selected();
                } else if r != self.e.ranges[i] {
                    self.e.ranges[i] = r;
                    self.player.sound_edits(self.e.a, &self.e.ranges);
                }
                hint_help(
                    ui,
                    p,
                    crate::t("Тяни участок или его края на шкале."),
                    crate::t("Тяни сам участок, чтобы сдвинуть его, и края, чтобы изменить длину. Вырезанные участки заштрихованы, тишина отмечена тёмной полосой внизу."),
                );
            }
            Some(TimeSel::Music) if self.e.music.is_some() => {
                let old = self.e.music.clone().unwrap();
                let mut m = old.clone();
                w::label(ui, p, crate::t("Аудио под клип"), w::T_TEXT, false);
                let name = Path::new(&m.path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let missing = !Path::new(&m.path).is_file();
                w::label(
                    ui,
                    p,
                    if missing {
                        crate::tf!("Файл «{name}» не найден. Перед экспортом верни его, выбери другой или убери дорожку.")
                    } else {
                        name
                    },
                    w::T_HINT,
                    !missing,
                );
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Громкость", TOOL_LABEL, true);
                    let mut v = (m.vol * 100.0).round();
                    fit_value_slider(ui, 0.);
                    if crate::w::number(
                        ui,
                        egui::Slider::new(&mut v, 0.0..=200.0)
                            .suffix("%")
                            .step_by(5.0)
                            .max_decimals(0),
                    )
                    .changed()
                    {
                        m.vol = v / 100.0;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if ui.available_width() < 318.0 && span >= 3600.0 {
                        w::form_label(ui, p, "С", 30.0, true);
                    } else {
                        w::form_label(ui, p, "Включить с", TOOL_LABEL, true);
                    }
                    let hi = (span - 0.5).max(m.at).max(0.0);
                    w::stepper(ui, p, &mut m.at, 0.1, 0.0, hi, 2, crate::t(" с"));
                    let compact = ui.available_width() < w::button_width(ui, "Здесь");
                    if w::button_compact(ui, p, "Здесь", Kind::Soft, compact)
                        .on_hover_text(crate::t("Аудио включится там, где сейчас стоит просмотр"))
                        .clicked()
                    {
                        m.at = here.min((span - 0.5).max(0.0));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Начать трек с", TOOL_LABEL, true);
                    let hi = m.max_offset();
                    let step = if m.dur > 0. && m.dur < 2. { 0.1 } else { 1. };
                    w::stepper(ui, p, &mut m.from, step, 0.0, hi, 2, crate::t(" с"));
                });
                w::check(ui, p, &mut m.repeat, "Повторять, если короче клипа").on_hover_text(crate::t("Музыка пойдёт по кругу до конца клипа. Без галочки аудио сыграет один раз: так нужно голосовому или отдельному звуку"));
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Длина", 61., true);
                    let mut max = (span - m.at).max(0.);
                    if !m.repeat && m.dur > 0.0 {
                        max = max.min((m.dur - m.from).max(0.));
                    }
                    let mut value = m.plays().min(max);
                    if w::stepper(ui, p, &mut value, 0.1, max.min(0.1), max, 2, crate::t(" с")) {
                        m.length = Some(value);
                    }
                    if w::button(ui, p, "До конца", Kind::Soft).clicked() {
                        m.length = None;
                    }
                });
                let (mut gone, mut other) = (false, false);
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, "Показать", Kind::Soft)
                        .on_hover_text(crate::t("Проиграть клип с места, где включается аудио"))
                        .clicked()
                    {
                        self.seek_preview(self.e.a + (m.at - 0.5).max(0.0));
                        if !self.player.playing {
                            self.toggle_play();
                        }
                    }
                    other = w::button(ui, p, "Другой файл…", Kind::Soft)
                        .on_hover_text(crate::t("Заменить аудио другим файлом, настройки останутся"))
                        .clicked();
                    gone = w::button(ui, p, "Удалить", Kind::Danger)
                        .on_hover_text(crate::t("Убрать аудио из клипа: клавиша Delete"))
                        .clicked();
                });
                if gone {
                    self.delete_selected();
                } else if other {
                    self.pick_music();
                } else if m != old {
                    // место включения или начало трека поменялись: в просмотре он запустится заново с нового места
                    if m.at != old.at
                        || m.from != old.from
                        || m.repeat != old.repeat
                        || m.length != old.length
                    {
                        self.music_audio = None;
                    }
                    self.e.music = Some(m);
                }
                hint_help(
                    ui,
                    p,
                    crate::t("Тяни за середину аудио, чтобы сдвинуть его. За края меняется длина."),
                    crate::t("Чтобы добавить музыку до конца клипа, включи повтор и растяни правый край до конца. Громкость оригинала меняется под роликом, громкость музыки здесь."),
                );
            }
            // выбранного больше нет (его убрала отмена шага)
            _ => self.time_sel = None,
        }
    }

    /// «Картинка»: цвет всего клипа и сглаживание кожи на вебке. Видно сразу в «Что получится».
    pub(super) fn tool_look(&mut self, ui: &mut Ui, p: &Pal) {
        let lw = (ui.available_width() * 0.39).clamp(102., 118.);
        ui.horizontal(|ui| {
            w::title(ui, p, crate::t("Цвет"), w::T_HEAD);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn_if(ui, p, "Сбросить", Kind::Soft, self.e.look.color_on())
                    .on_hover_text(crate::t("Вернуть цвет как в исходнике"))
                    .clicked()
                {
                    self.e.look.reset_color();
                }
            });
        });
        ui.add_space(4.0);
        let look = &mut self.e.look;
        for (name, v, tip) in [
            (crate::t("Яркость"), &mut look.bright, crate::t("Темнее или светлее")),
            (
                crate::t("Контраст"),
                &mut look.contrast,
                crate::t("Мягче или резче переход от тёмного к светлому"),
            ),
            (crate::t("Насыщенность"), &mut look.sat, crate::t("Бледнее или ярче цвета")),
            (
                crate::t("Теплее"),
                &mut look.warm,
                crate::t("Вправо: теплее и желтее, влево: холоднее и синее"),
            ),
        ] {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, name, lw, false);
                fit_value_slider(ui, 0.);
                crate::w::number(
                    ui,
                    egui::Slider::new(v, -100..=100).custom_formatter(|x, _| {
                        if x > 0.0 {
                            format!("+{x:.0}")
                        } else {
                            format!("{x:.0}")
                        }
                    }),
                )
                .on_hover_text(tip);
            });
        }
        ui.add_space(w::GAP_S);
        ui.separator();
        ui.add_space(w::GAP_S);
        let where_ = if self.e.mode == "split" {
            crate::t("только в рамке «Камера»")
        } else {
            crate::t("во всём кадре клипа")
        };
        w::check(ui, p, &mut self.e.look.skin, "Сгладить кожу на вебке")
            .on_hover_text(crate::t("Мягко размывает ровные места кожи, края лица и глаза остаются чёткими"));
        ui.label(egui::RichText::new(where_).font(w::f(w::T_HINT)).color(p.muted));
        if self.e.look.skin && self.e.look.skin_k == 0 {
            self.e.look.skin_k = 40;
        }
        let on = self.e.look.skin;
        ui.add_enabled_ui(on, |ui| {
            ui.horizontal(|ui| {
                w::form_label(ui, p, "Сила", lw, !on);
                fit_value_slider(ui, 0.);
                crate::w::number(ui, egui::Slider::new(&mut self.e.look.skin_k, 0..=100));
            });
        });
    }

    pub(super) fn tool_sdvg(&mut self, ui: &mut Ui, p: &Pal) {
        let field_w = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Фоновое видео"), w::T_TEXT, false);
            let mut on = self.e.sdvg;
            if w::toggle(ui, p, &mut on).changed() {
                if on && self.e.stock.is_none() {
                    self.refresh_assets();
                }
                if on && self.e.stock.is_none() {
                    self.say(crate::t("Сначала скачай видео или добавь свой файл."));
                } else {
                    if on && matches!(self.e.mode.as_str(), "wide" | "frame") {
                        self.say(crate::t("Для фонового видео выбери формат 9:16."));
                    }
                    self.e.sdvg = on;
                    self.e.refit();
                }
            }
            let cur = self
                .e
                .stock
                .as_ref()
                .map(|s| media_label(Path::new(s), true))
                .unwrap_or(crate::t("видео пока нет").into());
            let mut pick = None;
            egui::ComboBox::from_id_salt("stock")
                .selected_text(cur)
                .width(field_w)
                .truncate()
                .show_combo(ui, |ui| {
                    for f in &self.stock_files {
                        if ui
                            .fc_choice(
                                self.e.stock.as_deref().is_some_and(|s| {
                                    Path::new(s).file_name() == Some(std::ffi::OsStr::new(f))
                                }),
                                media_label(Path::new(f), true),
                            )
                            .on_hover_text(f)
                            .clicked()
                        {
                            pick = Some(f.clone());
                        }
                    }
                });
            if let Some(f) = pick {
                self.request_stock_file(folder(&self.store, "стоки").join(f), false);
            }
        });
        self.asset_progress(ui, p);
        // скачивание идёт минуту-две, а иногда дольше: полоса и время, чтобы было видно, что программа не зависла
        if let (true, Some(t0)) = (self.stock_busy, self.stock_t0) {
            let sec = t0.elapsed().as_secs();
            let f = self.stock_pct.load(Ordering::Relaxed) as f32 / 1000.0;
            let state = if f > 0.0 {
                format!("{:.0}%", f * 100.0)
            } else {
                crate::t("ищу ролик и подключаюсь").to_string()
            };
            w::label(
                ui,
                p,
                crate::tf!(
                    "Скачиваю {}: {state} · прошло {}:{:02}.",
                    self.stock_what,
                    sec / 60,
                    sec % 60
                ),
                w::T_HINT,
                true,
            );
            let bar = egui::ProgressBar::new(f)
                .desired_width(ui.available_width().min(360.0))
                .desired_height(6.0)
                .fill(w::mark(p));
            ui.add(if f > 0.0 { bar } else { bar.animate(true) });
            ui.add_space(4.0);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("stockdl").selected_text(crate::t(extra::STOCK_TOPICS[self.stock_dl])).width(field_w).truncate().show_combo(ui, |ui| {
                for (i, &topic) in extra::STOCK_TOPICS.iter().enumerate() {
                    ui.fc_value(&mut self.stock_dl, i, crate::t(topic));
                }
            });
            if w::button(ui, p, if self.stock_busy { "Скачиваю…" } else { "Скачать видео" }, Kind::Accent).on_hover_text(crate::t("Скачивает следующий ролик из подборки. Автор и лицензия сохраняются в текстовом файле рядом.")).clicked() && !self.stock_busy {
                self.stock_busy = true;
                let name = extra::STOCK_TOPICS[self.stock_dl].to_string();
                self.say(crate::tf!("Скачиваю видео «{name}»…"));
                let (dir, eng) = (folder(&self.store, "стоки"), self.eng.clone());
                self.stock_stop.store(false, Ordering::Relaxed);
                let stop = self.stock_stop.clone();
                self.stock_t0 = Some(std::time::Instant::now());
                self.stock_what = crate::tf!("видео «{name}»");
                self.stock_pct.store(0, Ordering::Relaxed);
                let pct = self.stock_pct.clone();
                let (rev,old)=(self.stock_revision,self.e.stock.clone());
                std::thread::spawn(move || {
                    let r = extra::stock_download(&name, &dir, &stop, |f| pct.store((f * 1000.0) as usize, Ordering::Relaxed));
                    eng.emit(Event::Stock(r,rev,old));
                });
            }
            if self.stock_busy && w::button(ui, p, "Отменить", Kind::Soft).on_hover_text(crate::t("Остановить скачивание")).clicked() {
                self.stock_stop.store(true, Ordering::Relaxed);
                self.say(crate::t("Останавливаю скачивание…"));
            }
            if w::button(ui, p, if self.stock_busy { "Качаю…" } else { "Набор" }, Kind::Soft).on_hover_text(crate::t("Скачать набор по одному ролику каждой темы, по три сразу")).clicked() && !self.stock_busy {
                self.stock_busy = true;
                self.say(crate::t("Качаю набор видео: по ролику каждой темы, по три сразу…"));
                let (dir, eng) = (folder(&self.store, "стоки"), self.eng.clone());
                self.stock_stop.store(false, Ordering::Relaxed);
                let stop = self.stock_stop.clone();
                self.stock_t0 = Some(std::time::Instant::now());
                self.stock_what = crate::t("набор видео").into();
                self.stock_pct.store(0, Ordering::Relaxed);
                let pct = self.stock_pct.clone();
                let (rev,old)=(self.stock_revision,self.e.stock.clone());
                std::thread::spawn(move || {
                    let names = extra::STOCK_TOPICS;
                    let done = std::sync::atomic::AtomicUsize::new(0);
                    let total = names.len();
                    let res = extra::par_map(names, 3, |name| {
                        let r = extra::stock_download(name, &dir, &stop, |_| {});
                        let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        pct.store(k * 1000 / total.max(1), Ordering::Relaxed);
                        eng.emit(Event::Say(crate::tf!("Набор видео: готово {k} из {total}")));
                        r
                    });
                    let ok = res.iter().filter(|r| r.is_ok()).count();
                    let last = res.into_iter().rev().find(|r| r.is_ok()).unwrap_or(Err(crate::t("ни одно видео не скачалось").to_string()));
                    eng.emit(Event::Say(crate::tf!("Набор видео скачан: {ok} из {total}")));
                    eng.emit(Event::Stock(last,rev,old));
                });
            }
            if w::button(ui, p, "Файл…", Kind::Soft).on_hover_text(crate::t("Добавить фоновое видео с компьютера")).clicked()
                && let Some(f) = rfd::FileDialog::new().add_filter(crate::t("Видео"), edit::VID_EXT).pick_file() {
                self.request_stock_file(f, true);
                }
            if w::button_compact(ui, p, "Открыть папку", Kind::Soft, true).clicked() {
                crate::app::open_path(&folder(&self.store, "стоки").to_string_lossy());
            }
        });
        let label_w = 64.;
        ui.horizontal_wrapped(|ui| {
            w::form_label(ui, p, "Где", label_w, true);
            let mut i = self.e.sdvg_top as usize;
            if w::seg_padded(ui, p, "sdvgpos", &["Снизу", "Сверху"], &mut i, 8.) {
                self.e.sdvg_top = i == 1;
                self.e.refit();
            }
            let compact = ui.available_rect_before_wrap().width() < w::button_width(ui, "По центру");
            if w::button_compact(ui, p, "По центру", Kind::Soft, compact)
                .on_hover_text(crate::t("Показать середину фонового видео"))
                .clicked()
            {
                self.e.sdvg_pan = [0.5, 0.5];
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Высота", label_w, true);
            let mut h = self.e.stock_height() as f32 * 100.0 / 1920.0;
            fit_value_slider(ui, 0.);
            if crate::w::number(
                ui,
                egui::Slider::new(&mut h, 25.0..=50.0).suffix("%").max_decimals(0),
            )
            .changed()
            {
                self.e.sdvg_h = edit::even(1920.0 * h as f64 / 100.0);
                self.e.refit();
            }
        });
        hint_help(
            ui,
            p,
            crate::t("Снизу или сверху клипа идёт залипательное видео: паркур, чистка ковров и т. п."),
            if cfg!(fc_creator) {
                crate::t("Тяни видео в окне «Что получится», чтобы выбрать видимую область. Видео повторяется, звук остаётся от стрима. Автор и лицензия сохраняются рядом с файлом.")
            } else {
                crate::t("Видео можно двигать мышью в окне «Что получится»: тяни, чтобы выбрать, какая его часть видна. Если перетащить на другую половину клипа, оно переедет наверх или вниз. Видео крутится по кругу, звук остаётся от стрима. «Скачать видео» берёт ролик без авторских прав с YouTube (первые 4 минуты, за 15–45 секунд), каждый раз новый. «Набор» скачивает по ролику каждой темы, три сразу.")
            },
        );
    }
}
