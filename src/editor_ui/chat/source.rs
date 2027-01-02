use super::*;

impl Panel {
    pub(in crate::editor_ui) fn source_header(&self, ui: &mut Ui, p: &Pal) {
        let detail = if self.mode == 1 {
            crate::t("Только в ролике")
        } else if self.archive_active {
            crate::t("Из архива")
        } else if !self.live.is_empty() {
            crate::t("Из эфира")
        } else {
            ""
        };
        if ui.available_width() > 130. {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                w::label(ui, p, detail, w::T_HINT, true);
            });
        }
    }
}

pub(super) fn input(
    ui: &mut Ui,
    p: &Pal,
    value: &mut String,
    label: &str,
    limit: usize,
) -> egui::Response {
    let field = egui::TextEdit::singleline(value)
        .font(w::f(w::T_TEXT))
        .char_limit(limit)
        .hint_text(
            egui::RichText::new(crate::t(label))
                .font(w::f(w::T_TEXT))
                .color(p.muted),
        )
        .desired_width(ui.available_width());
    w::singleline_field(ui, p, true, field)
}

// The short summary in the inspector is kept on one line. The feed can wrap.
pub(super) fn draw_line(ui: &Ui, p: &Pal, r: Rect, line: &ChatLine, background: Color32) {
    let mut job = crate::chat_lines::view::message_job(p, line, background);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(1.));
    let galley = ui.painter().layout_job(job);
    let at = pos2(r.left(), (r.center().y - galley.size().y * 0.5).round());
    ui.painter_at(r).galley(at, galley, p.text);
}

impl EditorUi {
    pub(in crate::editor_ui) fn chat_source(&mut self, ui: &mut Ui, p: &Pal, height: f32) {
        let size = vec2(ui.available_width(), height.max(48.));
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        pane.set_clip_rect(area.intersect(ui.clip_rect()));
        w::glass_group(&mut pane, p, w::panel(p), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.;
            let room = (area.bottom() - ui.next_widget_position().y - 10.).max(26.);
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("chat_source_scroll")
                .max_height(room)
                .auto_shrink([false, false]);
            if room > 180.
                && !self.chat.lines().is_empty()
                && self.chat.mode == 0
                && self.chat.note.is_empty()
            {
                scroll = scroll
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            }
            scroll.show(ui, |ui| {
                let top = ui.next_widget_position().y;
                let edited = self.chat.editing.as_ref().is_some_and(|edit| {
                    let (i, j, old) = (&edit.layer, &edit.row, &edit.original);
                    self.chat_layer() == Some(*i)
                        && self
                            .e
                            .texts
                            .get(*i)
                            .and_then(|t| t.chat.as_ref())
                            .and_then(|g| g.entries.get(*j))
                            .is_some_and(|r| &r.line == old)
                });
                if !edited && self.chat.editing.is_some() {
                    self.chat.finish_edit();
                }
                if w::seg_fit(
                    ui,
                    p,
                    "chat_sources",
                    &["Из чата", "Своё сообщение"],
                    &mut self.chat.mode,
                ) && self.chat.mode == 0
                    && edited
                {
                    self.chat.finish_edit();
                }
                if self.chat.mode == 1 {
                    self.own_line_fields(ui, p);
                } else {
                    self.source_list(ui, p, top + room);
                }
            });
        });
    }

    fn own_line_fields(&mut self, ui: &mut Ui, p: &Pal) {
        let editing = self.chat.editing.is_some();
        let name = ui
            .horizontal(|ui| {
                w::form_label(ui, p, "Ник", 40., true);
                input(
                    ui,
                    p,
                    &mut self.chat.nickname,
                    "Например, Alex",
                    chat_lines::MAX_AUTHOR,
                )
            })
            .inner;
        let text = egui::TextEdit::multiline(&mut self.chat.message)
            .hint_text(
                egui::RichText::new(crate::t("Сообщение"))
                    .color(p.muted)
                    .font(w::f(w::T_TEXT)),
            )
            .desired_rows(2)
            .font(w::f(w::T_TEXT))
            .desired_width(ui.available_width())
            .char_limit(chat_lines::MAX_MESSAGE);
        let response = w::edit_field(ui, p, true, text);
        #[cfg(debug_assertions)]
        {
            crate::selftest::usability::track(ui.ctx(), "ux-chat-nick", name.rect);
            crate::selftest::usability::track(ui.ctx(), "ux-chat-message", response.rect);
        }
        if name.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter)) {
            response.request_focus();
        }
        let ready = ChatLine::new(0., &self.chat.nickname, &self.chat.message, None).is_some();
        let label = if editing {
            crate::t("Сохранить").to_string()
        } else {
            crate::tf!("Добавить в кадр · {}", t_fmt(self.own_display_time()))
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let key = response.has_focus()
                && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
            let add = ui
                .add_enabled_ui(ready, |ui| w::button(ui, p, &label, Kind::Accent))
                .inner;
            #[cfg(debug_assertions)]
            crate::selftest::usability::track(ui.ctx(), "ux-chat-add", add.rect);
            let add = add
                .on_disabled_hover_text(crate::t("Введи ник и сообщение."))
                .on_hover_text(crate::t("Только для видео. В чат ничего не отправляется."))
                .clicked();
            if ready && (add || key) && self.save_own_line() {
                response.request_focus();
            }
            if editing {
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                    self.chat.finish_edit();
                }
            }
        });
        if !self.chat.separate_source {
            w::label(
                ui,
                p,
                crate::t("Сообщение появится только в видео."),
                w::T_HINT,
                true,
            );
        }
    }

    fn source_list(&mut self, ui: &mut Ui, p: &Pal, bottom: f32) {
        let have = !self.chat.lines().is_empty();
        if self.chat.archive_available {
            let range = Panel::range(self.e.a, self.e.b, self.player.now_pos());
            let hint = crate::tf!(
                "Внешний архив получит идентификатор канала или видео и время отрезка {} – {}.",
                t_fmt(range.0),
                t_fmt(range.1)
            );
            if self.chat.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    w::label(ui, p, crate::t("Загружаю чат…"), w::T_HINT, true);
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        self.chat.pending = None;
                    }
                });
            } else if !have {
                w::label(
                    ui,
                    p,
                    crate::t("Чат не сохранён с клипом. Можно проверить архив."),
                    w::T_TEXT,
                    true,
                );
                if w::button(ui, p, "Загрузить из архива", Kind::Soft)
                    .on_hover_text(hint)
                    .clicked()
                {
                    self.load_chat();
                }
            } else if self.chat.archive.is_none() {
                if w::setup_link(ui, p, "Загрузить из архива")
                    .on_hover_text(hint)
                    .clicked()
                {
                    self.load_chat();
                }
            } else {
                ui.horizontal(|ui| {
                    if !self.chat.live.is_empty() && self.chat.archive.is_some() {
                        let mut view = usize::from(self.chat.archive_active);
                        if w::seg_fit(ui, p, "chat_feed", &["Эфир", "Архив"], &mut view) {
                            self.chat.archive_active = view == 1;
                            self.chat.follow = feed::Follow::default();
                            self.chat.query.clear();
                            self.chat.note.clear();
                        }
                    } else if self.chat.archive_active {
                        if let Some(((a, b), _)) = &self.chat.archive {
                            w::label(
                                ui,
                                p,
                                format!("{} – {}", t_fmt(*a), t_fmt(*b)),
                                w::T_HINT,
                                true,
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.chat.archive_active
                            && self.chat.archive.as_ref().is_some_and(|((a, b), rows)| {
                                range.0 < *a - 0.001 || range.1 > *b + 0.001 || rows.len() >= 400
                            })
                            && w::button_compact(ui, p, "Обновить", Kind::Ghost, true)
                                .on_hover_text(hint)
                                .clicked()
                        {
                            self.load_chat();
                        }
                    });
                });
            }
        } else if !have {
            w::label(
                ui,
                p,
                crate::t("У этого фрагмента нет привязки к чату."),
                w::T_TEXT,
                true,
            );
            if w::button(ui, p, "Своё сообщение", Kind::Soft).clicked() {
                self.chat.mode = 1;
            }
        }
        if !self.chat.note.is_empty() {
            w::label(ui, p, &self.chat.note, w::T_HINT, true);
        }
        if !have {
            return;
        }
        self.messages(ui, p, bottom);
    }
}
