use super::super::{entry, schedule};
use super::*;

pub(super) struct Reconnect {
    id: u64,
    stop: Arc<AtomicBool>,
    rx: crossbeam_channel::Receiver<Result<(), String>>,
}

impl Drop for Reconnect {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Reconnect {
    fn start(ctx: &egui::Context, job: &Job) -> Self {
        let id = job.id;
        let expected = job.account().id.clone();
        let site = job.form.site;
        let stop = Arc::new(AtomicBool::new(false));
        let (cancel, browser) = (stop.clone(), ctx.clone());
        let rx = panel::task(ctx, move || {
            accounts::add_matching(site, browser, &cancel, Some(&expected)).map(|_| ())
        });
        Self { id, stop, rx }
    }
}

fn needs_login(phase: &Phase) -> bool {
    let Phase::Failed(error) = phase else {
        return false;
    };
    let message = error.to_lowercase();
    ["подключи", "войти заново", "reconnect", "sign in again"]
        .iter()
        .any(|needle| message.contains(needle))
}

#[derive(Clone, Copy)]
enum Action {
    Cancel,
    Remove,
    Set(Option<i64>),
}

impl State {
    fn apply(&mut self, id: u64, action: Action, now: i64) -> Result<(), String> {
        if self.closed {
            return Err(crate::t("Очередь остановлена.").into());
        }
        let Some(i) = self.ledger.0.iter().position(|j| j.id == id) else {
            return Err(crate::t("Задание уже удалено.").into());
        };
        let current = &self.ledger.0[i];
        let conflict = crate::t("Статус изменился. Проверь задание ещё раз.");
        if matches!(current.phase, Phase::Sending) {
            if let Action::Cancel = action
                && let Some(runtime) = self.running.get(&id)
            {
                if runtime.percent.load(Ordering::Acquire) >= 100 {
                    return Err(crate::t(
                        "Площадка уже получила файл. Проверь публикацию в Studio.",
                    )
                    .into());
                }
                runtime.stop.store(true, Ordering::Release);
                return Ok(());
            }
            return Err(conflict.into());
        }
        if self.error.is_some() {
            return Err(STORAGE.into());
        }
        let old = current.clone();
        match action {
            Action::Remove if !matches!(current.phase, Phase::Waiting) => {
                self.ledger.0.remove(i);
            }
            Action::Cancel
                if matches!(
                    current.phase,
                    Phase::Waiting | Phase::Missed | Phase::Failed(_)
                ) =>
            {
                self.ledger.0[i].phase = Phase::Cancelled;
                self.ledger.0[i].cover = None;
            }
            Action::Set(due)
                if matches!(current.phase, Phase::Waiting) || current.phase.retriable() =>
            {
                if self
                    .ledger
                    .0
                    .iter()
                    .any(|j| j.id != id && j.duplicate(current))
                {
                    return Err(crate::t("Для этого аккаунта уже есть такая публикация.").into());
                }
                if due.is_some_and(|t| t <= now) {
                    return Err(crate::t("Выбери время в будущем.").into());
                }
                let job = &mut self.ledger.0[i];
                job.due = due;
                job.created = now;
                job.phase = Phase::Waiting;
            }
            _ => return Err(conflict.into()),
        }
        if let Err(e) = self.save() {
            if matches!(action, Action::Remove) {
                self.ledger.0.insert(i, old)
            } else {
                self.ledger.0[i] = old
            }
            return Err(e);
        }
        Ok(())
    }
}

impl Outbox {
    pub(super) fn panel(&mut self, ui: &mut Ui, p: &Pal) {
        if let Some(task) = &self.reconnect {
            use crossbeam_channel::TryRecvError;
            let result = match task.rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err(crate::t("Вход прерван.").into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.connection_result = Some((task.id, result));
                self.reconnect = None;
            }
        }
        let now = auth::now() as i64;
        let mut action = None;
        let mut s = lock(&self.state);
        if let Some(error) = &s.error {
            ui.colored_label(p.danger, error);
            if !s.unread && w::button(ui, p, "Повторить сохранение", Kind::Soft).clicked()
            {
                let _ = s.save();
                if let Some(t) = &self.thread {
                    t.unpark()
                }
            }
        }
        if let Some(message) = &self.message {
            ui.colored_label(p.danger, message);
        }
        if s.ledger.0.is_empty() {
            ui.add_space(12.);
            w::title(ui, p, crate::t("Публикаций пока нет"), w::T_HEAD);
            w::wrap(
                ui,
                p,
                crate::t(
                    "Открой «Поделиться» у готового клипа. Отметь аккаунты и при необходимости включи «Публикация позже».",
                ),
                w::T_TEXT,
                true,
            );
            return;
        }
        let mut jobs = s.ledger.0.iter().collect::<Vec<_>>();
        jobs.sort_by_key(|j| match j.phase {
            Phase::Sending => (0, 0),
            Phase::Missed | Phase::Failed(_) => (1, j.created),
            Phase::Waiting => (2, j.due.unwrap_or(j.created)),
            _ => (3, -j.created),
        });
        if jobs
            .iter()
            .any(|j| matches!(j.phase, Phase::Waiting | Phase::Sending))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
            w::wrap(
                ui,
                p,
                crate::t(
                    "Время на этом компьютере. Можешь свернуть FastClipper, оставь его запущенным.",
                ),
                w::T_HINT,
                true,
            );
        }
        for j in jobs {
            w::line(ui, p);
            ui.push_id(j.id, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                    entry::brand_mark(ui, j.form.site, r.center(), 24.);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{} · {}",
                                j.form.site.name(),
                                accounts::display_name(
                                    &j.account().name,
                                    &j.account().id,
                                    s.ledger.0.iter().any(|k| j.form.site == k.form.site
                                        && j.account().id != k.account().id
                                        && j.account().name == k.account().name)
                                )
                            ))
                            .font(w::fb(w::T_TEXT))
                            .color(p.text),
                        )
                        .truncate(),
                    );
                });
                let caption = if !j.form.title.trim().is_empty() {
                    j.form.title.as_str()
                } else {
                    j.form.text.lines().next().unwrap_or_default()
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!(
                            "{} · {}",
                            form::visibility(&j.form.controls.privacy),
                            caption
                        ))
                        .color(p.muted),
                    )
                    .truncate(),
                );
                if let Some(when) = j.due {
                    let date = schedule::formatted(when);
                    let text = if matches!(j.phase, Phase::Waiting) && when > now {
                        crate::tf!("{date}   ·   Осталось {}", schedule::countdown(when - now))
                    } else {
                        date
                    };
                    w::label(ui, p, text, w::T_TEXT, false);
                }
                match &j.phase {
                    Phase::Failed(_) | Phase::Missed | Phase::Complete(Receipt::Uncertain) => {
                        let result = self
                            .connection_result
                            .as_ref()
                            .filter(|(id, _)| *id == j.id);
                        if needs_login(&j.phase) && result.is_some_and(|(_, v)| v.is_ok()) {
                            ui.colored_label(
                                p.ok,
                                crate::t("Аккаунт подключён. Теперь можно повторить отправку."),
                            );
                        } else {
                            ui.colored_label(p.danger, j.phase.label());
                            if needs_login(&j.phase) {
                                w::wrap(ui,p,crate::t("После входа нажми «Отправить сейчас» или измени время. Автоматического повтора не будет."),w::T_HINT,true);
                                if let Some((_, Err(message))) = result {
                                    ui.colored_label(p.danger, message);
                                }
                                if let Some(task) = self.reconnect.as_ref().filter(|t| t.id == j.id)
                                {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spinner();
                                        w::label(
                                            ui,
                                            p,
                                            crate::t("Заверши вход в браузере"),
                                            w::T_TEXT,
                                            true,
                                        );
                                        if quiet(ui, p, "Отмена").clicked() {
                                            task.stop.store(true, Ordering::Release);
                                        }
                                    });
                                } else if w::button_dim(
                                    ui,
                                    p,
                                    "Подключить заново",
                                    Kind::Soft,
                                    self.reconnect.is_none(),
                                    false,
                                )
                                .clicked()
                                {
                                    self.connection_result = None;
                                    self.reconnect = Some(Reconnect::start(ui.ctx(), j));
                                }
                            }
                        }
                    }
                    Phase::Sending => {
                        let percent = s
                            .running
                            .get(&j.id)
                            .map_or(0, |r| r.percent.load(Ordering::Relaxed));
                        let text = if percent == 100 {
                            crate::t("Обработка на площадке…").into()
                        } else {
                            crate::tf!("Загрузка · {percent}%")
                        };
                        ui.add(
                            egui::ProgressBar::new(percent as f32 / 100.)
                                .text(text)
                                .fill(p.accent),
                        );
                    }
                    Phase::Waiting if j.due.is_some() => {}
                    _ => {
                        w::wrap(ui, p, j.phase.label(), w::T_TEXT, false);
                    }
                }
                if self.adjusting.as_ref().is_some_and(|(id, _)| *id == j.id)
                    && j.phase.protects()
                    && !matches!(j.phase, Phase::Sending)
                {
                    let when = &mut self.adjusting.as_mut().unwrap().1;
                    when.controls(ui, p, false);
                    let mut done = false;
                    ui.horizontal_wrapped(|ui| {
                        let due = when.due(now);
                        if w::button_dim(
                            ui,
                            p,
                            if when.later {
                                "Сохранить время"
                            } else {
                                "Отправить сейчас"
                            },
                            Kind::Accent,
                            due.is_ok(),
                            false,
                        )
                        .clicked()
                            && let Ok(due) = due
                        {
                            action = Some((j.id, Action::Set(due)));
                            done = true;
                        }
                        if quiet(ui, p, crate::t("Назад")).clicked() {
                            done = true
                        }
                    });
                    if done {
                        self.adjusting = None;
                    }
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if matches!(j.phase, Phase::Waiting) || j.phase.retriable() {
                            if w::button(ui, p, "Перенести", Kind::Soft).clicked() {
                                self.adjusting = Some((j.id, When::from_due(j.due.unwrap_or(0))))
                            }
                            if j.phase.retriable()
                                && w::button(ui, p, "Отправить сейчас", Kind::Soft).clicked()
                            {
                                action = Some((j.id, Action::Set(None)))
                            }
                        }
                        if let Phase::Complete(Receipt::Accepted {
                            link: Some(link), ..
                        }) = &j.phase
                            && w::button(ui, p, "Открыть на YouTube", Kind::Soft).clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(link));
                        }
                        if matches!(j.phase, Phase::Waiting | Phase::Sending | Phase::Missed) {
                            let can_cancel = s.running.get(&j.id).is_none_or(|rt| {
                                rt.percent.load(Ordering::Acquire) < 100
                                    && !rt.stop.load(Ordering::Acquire)
                            });
                            if can_cancel && w::button(ui, p, "Отменить", Kind::Danger).clicked()
                            {
                                action = Some((j.id, Action::Cancel))
                            }
                        } else if w::button(ui, p, "Убрать из очереди", Kind::Ghost)
                            .on_hover_text(crate::t("Видео останется на диске и на площадке."))
                            .clicked()
                        {
                            action = Some((j.id, Action::Remove))
                        }
                    });
                }
            });
        }
        if let Some((id, op)) = action {
            self.message = s.apply(id, op, now).err();
            if self.message.is_none() {
                if self.reconnect.as_ref().is_some_and(|r| r.id == id) {
                    self.reconnect = None;
                }
                if self
                    .connection_result
                    .as_ref()
                    .is_some_and(|(row, _)| *row == id)
                {
                    self.connection_result = None;
                }
            }
            if let Some(t) = &self.thread {
                t.unpark()
            }
            ui.ctx().request_repaint();
        }
    }
}
