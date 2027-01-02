use super::*;

enum Action {
    Remove(usize),
    Move(usize, usize),
    Retry(Option<usize>),
    Dismiss,
}

fn heading(ui: &mut Ui, p: &Pal, title: &str) {
    let text = egui::RichText::new(title)
        .color(p.text)
        .font(w::fb(w::T_TEXT));
    ui.add(egui::Label::new(text).truncate())
        .on_hover_text(title);
}
fn error(ui: &mut Ui, p: &Pal, message: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(message)
                .font(w::f(w::T_HINT))
                .color(p.danger),
        )
        .wrap(),
    );
}
impl RecordingQueue {
    pub(crate) fn ui(&mut self, ui: &mut Ui, p: &Pal) {
        let mut action = None;
        if !self.visible() {
            if self.picker.is_none() {
                ui.add_space(w::GAP_L);
                w::title(ui, p, crate::t("В очереди пока нет записей"), w::T_HEAD);
                w::wrap(
                    ui,
                    p,
                    crate::t(
                        "Добавь ссылку или выбери файл. FastClipper найдёт лучшие моменты или нарежет запись на части.",
                    ),
                    w::T_TEXT,
                    true,
                );
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if self.interrupted.is_none() && !self.waiting.is_empty() {
                let label = if self.paused {
                    "Продолжить очередь"
                } else if self.running.is_some() {
                    "Пауза после текущей"
                } else {
                    "Пауза очереди"
                };
                let kind = if self.paused {
                    Kind::Accent
                } else {
                    Kind::Soft
                };
                let width = w::button_width(ui, "Продолжить очередь")
                    .max(w::button_width(ui, "Пауза очереди"))
                    .max(w::button_width(ui, "Пауза после текущей"));
                if w::button_sized(ui, p, label, kind, width).clicked() {
                    self.paused = !self.paused;
                    self.error.clear();
                }
            }
            w::label(ui, p, self.summary(), w::T_TEXT, false);
        });
        if !self.warning.is_empty() {
            error(ui, p, &self.warning);
            if self.storage.is_some()
                && w::button(ui, p, "Повторить сохранение", Kind::Soft).clicked()
            {
                self.persist();
            }
        }
        if !self.error.is_empty() {
            error(ui, p, &self.error);
        }

        if let Some(plan) = &self.interrupted {
            ui.add_space(w::GAP_S);
            w::card(p).inner_margin(12).show(ui, |ui| {
                heading(ui, p, plan.title());
                let message = if plan.split() {
                    crate::t("Нарезка прервалась. При повторном запуске части создадутся заново.")
                } else {
                    match self.recovery {
                        Recovery::Continue(_) => crate::t("Запись была прервана. Можно вернуться к сохранённому этапу."),
                        Recovery::Restart => crate::t("Сохранённого этапа нет. Если начать заново, готовые клипы могут повториться."),
                        Recovery::Unavailable => crate::t("Источник или сохранённый разбор изменился. Открой запись заново."),
                    }
                };
                w::wrap(ui, p, message, w::T_HINT, true);
                ui.horizontal_wrapped(|ui| {
                    if self.recovery != Recovery::Unavailable && w::button(
                        ui,
                        p,
                        if self.recovery == Recovery::Restart {
                            "Начать заново"
                        } else {
                            "Продолжить разбор"
                        },
                        Kind::Accent,
                    )
                    .clicked()
                    {
                        action = Some(Action::Retry(None));
                    }
                    if w::button(ui, p, "Убрать из очереди", Kind::Soft).clicked() {
                        action = Some(Action::Dismiss);
                    }
                });
            });
        }
        if let Some(run) = &mut self.running {
            ui.add_space(w::GAP_S);
            w::card(p).inner_margin(12).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    w::title(ui, p, crate::t("Текущая запись"), w::T_TEXT);
                    if w::button_dim(
                        ui,
                        p,
                        if run.stop {
                            "Останавливаю…"
                        } else {
                            "Остановить разбор"
                        },
                        Kind::Danger,
                        !run.stop,
                        false,
                    )
                    .on_hover_text(crate::t(
                        "Текущая запись остановится. Следующие останутся на паузе.",
                    ))
                    .clicked()
                    {
                        run.stop = true;
                        if !self.waiting.is_empty() {
                            self.paused = true;
                        }
                    }
                });
                heading(ui, p, run.plan.title());
                w::wrap(ui, p, run.plan.details(), w::T_HINT, true);
                let stage = if self.stage.is_empty() {
                    crate::t("Подготовка…")
                } else {
                    &self.stage
                };
                w::wrap(ui, p, stage, w::T_HINT, false);
                w::queue_progress(ui, p, self.progress);
            });
        }
        if !self.waiting.is_empty() {
            ui.add_space(w::GAP_S);
            w::title(ui, p, crate::t("Ожидают"), w::T_TEXT);
            for (i, plan) in self.waiting.iter().enumerate() {
                ui.push_id(("pending-recording", i), |ui| {
                    ui.separator();
                    let n =
                        i + 1 + usize::from(self.running.is_some() || self.interrupted.is_some());
                    let label = format!("№{n} · {}", plan.title());
                    let narrow = ui.available_width() < 438.;
                    let actions = |ui: &mut Ui, action: &mut Option<Action>| {
                        if w::button_dim(ui, p, "↑", Kind::Soft, i > 0, true)
                            .on_hover_text(crate::t("Выше"))
                            .clicked()
                            && i > 0
                        {
                            *action = Some(Action::Move(i, i - 1));
                        }
                        if w::button_dim(ui, p, "↓", Kind::Soft, i + 1 < self.waiting.len(), true)
                            .on_hover_text(crate::t("Ниже"))
                            .clicked()
                        {
                            *action = Some(Action::Move(i, i + 1));
                        }
                        if w::button(ui, p, "Убрать из очереди", Kind::Ghost).clicked()
                        {
                            *action = Some(Action::Remove(i));
                        }
                    };
                    if narrow {
                        heading(ui, p, &label);
                        w::wrap(ui, p, plan.details(), w::T_HINT, true);
                        ui.horizontal_wrapped(|ui| actions(ui, &mut action));
                    } else {
                        ui.horizontal(|ui| {
                            let width = (ui.available_width()
                                - 2. * (w::CTL_H + 4.)
                                - 3. * ui.spacing().item_spacing.x
                                - w::button_width(ui, "Убрать из очереди"))
                            .max(80.);
                            ui.allocate_ui_with_layout(
                                vec2(width, 0.),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(width);
                                    heading(ui, p, &label);
                                    w::wrap(ui, p, plan.details(), w::T_HINT, true);
                                },
                            );
                            actions(ui, &mut action);
                        });
                    }
                });
            }
        }
        if !self.history.is_empty() {
            ui.add_space(w::GAP_S);
            ui.horizontal_wrapped(|ui| {
                w::title(ui, p, crate::t("Недавние"), w::T_TEXT);
                if w::button(ui, p, "Очистить список", Kind::Ghost)
                    .on_hover_text(crate::t("Файлы останутся на диске"))
                    .clicked()
                {
                    self.clear_history();
                }
            });
            for (i, row) in self.history.iter().enumerate() {
                ui.push_id(("recording-receipt", i), |ui| {
                    ui.separator();
                    heading(ui, p, row.plan.title());
                    let count = row.saved;
                    w::label(ui, p, crate::tf!("Сохранено · {count}"), w::T_HINT, true);
                    if let Some(issue) = &row.issue {
                        w::wrap(ui, p, issue, w::T_HINT, false);
                        if row.recovery == Recovery::Unavailable {
                            w::wrap(ui, p, crate::t("Источник или сохранённый разбор изменился. Открой запись заново."), w::T_HINT, true);
                            return;
                        }
                        let restart = row.recovery == Recovery::Restart && row.saved > 0;
                        if restart {
                            w::wrap(
                                ui,
                                p,
                                if row.plan.split() {
                                    crate::t("При повторе уже сохранённые части могут дублироваться.")
                                } else {
                                    crate::t("Сохранённого этапа нет. Если начать заново, готовые клипы могут повториться.")
                                },
                                w::T_HINT,
                                true,
                            );
                        }
                        if w::button(
                            ui,
                            p,
                            if restart {
                                "Начать заново"
                            } else if matches!(row.recovery, Recovery::Continue(_)) {
                                "Продолжить разбор"
                            } else {
                                "Повторить"
                            },
                            Kind::Soft,
                        )
                        .clicked()
                        {
                            action = Some(Action::Retry(Some(i)));
                        }
                    }
                });
            }
        }
        if let Some(a) = action {
            self.error.clear();
            match a {
                Action::Remove(i) => self.remove(i),
                Action::Move(i, j) => self.move_to(i, j),
                Action::Retry(i) => {
                    if let Err(reason) = self.retry(i) {
                        self.error = reason;
                    }
                }
                Action::Dismiss => {
                    self.interrupted = None;
                    self.recovery = Recovery::default();
                    self.paused = !self.waiting.is_empty();
                    self.persist();
                }
            }
            ui.ctx().request_repaint();
        }
    }
}
