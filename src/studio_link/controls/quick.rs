//! Keep the last seconds one click away, even while editing another video.
//! No second websocket, vault or hotkey registration belongs to this view.
use super::*;
use egui::{Color32, Id, Rect, Sense, Stroke, pos2, vec2};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum QuickAction {
    Edit(String),
    Hide,
}

#[derive(Default)]
pub(crate) struct Quick {
    open: bool,
    tab: usize,
    once: Option<u32>,
    custom: bool,
    last: String,
    stop_armed: bool,
    held: Option<CommandButton>,
    epoch: Option<(u64, u64)>,
    connection: Weak<Runtime>,
    last_default: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CommandButton {
    Show,
    Start,
    Save(u32),
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Task {
    Submit,
    Reconnect,
    Disconnect,
    Start,
    Stop,
    Save(u32),
    UseDefault(u32),
    Revert,
}

impl Quick {
    pub(crate) fn imported(&mut self, id: &str) {
        self.last = id.to_owned();
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.stop_armed = false;
        self.held = None;
    }

    fn seconds(&self, panel: &Panel) -> u32 {
        self.once.unwrap_or(panel.saved.obs.seconds).clamp(1, 120)
    }

    fn button(&self, panel: &Panel, step: Step) -> CommandButton {
        if panel.locked || panel.imports.waiting() || !panel.error.is_empty() {
            return CommandButton::Show;
        }
        match step {
            Step::Ready => CommandButton::Save(self.seconds(panel)),
            Step::Start => CommandButton::Start,
            _ => CommandButton::Show,
        }
    }

    fn dispatch(&mut self, panel: &mut Panel, task: Task, eng: &Engine) {
        if panel.saving_replay() || panel.vault_job.is_some() || panel.locked {
            return;
        }
        self.stop_armed = false;
        match task {
            Task::Save(_) | Task::Stop | Task::Start => {
                if panel.form.obs != panel.saved.obs || !panel.saved.obs.enabled {
                    self.open = true;
                    return;
                }
                let request = match task {
                    Task::Save(seconds) => Replay::with_seconds(seconds),
                    Task::Stop => Replay::stop_buffer(),
                    _ => Replay::start_buffer(),
                };
                let result = panel
                    .runtime
                    .as_ref()
                    .ok_or(crate::t("Нет связи с OBS."))
                    .and_then(|runtime| runtime.enqueue(request));
                match result {
                    Ok(()) => {
                        panel.error.clear();
                        // A per-clip choice is consumed by a single accepted command.
                        // Hotkeys and events keep using the saved default.
                        if matches!(task, Task::Save(_)) {
                            self.once = None;
                            self.custom = false;
                            self.close();
                        }
                    }
                    Err(reason) => {
                        panel.error = reason.to_owned();
                        self.open = true;
                    }
                }
            }
            Task::Submit => panel.perform(Action::Apply, eng),
            Task::Reconnect => panel.perform(Action::Connect, eng),
            Task::Disconnect => panel.perform(Action::Disconnect, eng),
            Task::UseDefault(seconds) => {
                panel.form.obs.seconds = seconds.clamp(1, 120);
                panel.perform(Action::Apply, eng);
            }
            Task::Revert => {
                panel.form = panel.saved.clone();
                panel.custom_length = ![30, 60, 90, 120].contains(&panel.form.obs.seconds);
                panel.key_listening = false;
                panel.error.clear();
            }
        }
    }

    pub(crate) fn nav(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        panel: &mut Panel,
        eng: &Engine,
        slack: f32,
    ) -> Option<QuickAction> {
        // Only a saved opt-in owns a slot. In particular, a new profile and an
        // unfinished vault read must not briefly show a connect prompt.
        if !panel.saved.obs.enabled || panel.locked {
            self.close();
            self.once = None;
            self.custom = false;
            return None;
        }
        let state = panel
            .runtime
            .as_ref()
            .map(|r| r.lock().clone())
            .unwrap_or_default();
        let epoch = state
            .obs
            .connected
            .then_some((state.obs.profile_generation, state.obs.buffer_generation));
        let connection = panel
            .runtime
            .as_ref()
            .map(Arc::downgrade)
            .unwrap_or_default();
        if self.epoch != epoch || !self.connection.ptr_eq(&connection) {
            self.epoch = epoch;
            self.connection = connection;
            self.stop_armed = false;
            if self.held.is_some() {
                // Invalidate a previously pressed command, including a same-state
                // restart in OBS. A release mustn't control a different buffer.
                self.held = Some(CommandButton::Show);
            }
        }
        let step = panel.step(&state.obs);
        if self.last_default.replace(panel.saved.obs.seconds) != Some(panel.saved.obs.seconds) {
            self.once = None;
            self.custom = false;
        }
        let seconds = self.seconds(panel);
        let painter = ui.painter().clone();
        let width = |s: &str| {
            painter
                .layout_no_wrap(s.to_owned(), w::fb(w::T_TEXT), p.text)
                .size()
                .x
                .ceil()
                + 64.
        };
        // Reserve by the largest label in this size class, never by live state.
        let wide = width(crate::t("OBS · Сохранить 120 с"))
            .max(width(crate::t("OBS · Запустить буфер")))
            .max(width(crate::t("OBS · Включить буфер")));
        let small = width(crate::t("Сохранить 120 с"))
            .max(width(crate::t("Запустить буфер")));
        let (slot, class) = if slack >= wide {
            (wide, 2)
        } else if slack >= small {
            (small, 1)
        } else {
            (width("OBS"), 0)
        };
        // At the minimum window width the header is an entry point only:
        // clicking a label with no verb must never start OBS or save a clip.
        let direct = if class == 0 {
            CommandButton::Show
        } else {
            self.button(panel, step)
        };
        let (bounds, _) = ui.allocate_exact_size(vec2(slot, w::CTL_H), Sense::hover());
        let split = bounds.right() - w::CTL_H;
        let face = Rect::from_min_max(bounds.min, pos2(split, bounds.bottom()));
        let more = Rect::from_min_max(pos2(split, bounds.top()), bounds.max);
        let id = Id::unique("obs-replay-shortcut");
        let action = ui.interact(face, id, Sense::click());
        let arrow = ui.interact(more, id.with("more"), Sense::click());
        // Never reinterpret a launch click as "save" if OBS changes state
        // while the mouse is held down.
        if action.is_pointer_button_down_on() && self.held.is_none() {
            self.held = Some(direct);
        }
        if action.clicked() && self.held.take().is_none_or(|v| v == direct) {
            match direct {
                CommandButton::Start => self.dispatch(panel, Task::Start, eng),
                CommandButton::Save(s) => self.dispatch(panel, Task::Save(s), eng),
                CommandButton::Show => {
                    self.open = true;
                    self.tab = 0;
                }
            }
            ui.ctx().request_repaint();
        }
        if !action.is_pointer_button_down_on() {
            self.held = None;
        }
        if arrow.clicked() {
            self.open = !self.open;
            self.tab = 0;
            self.stop_armed = false;
        }
        let failed = panel.imports.waiting() || panel.locked || !panel.error.is_empty();
        let (title, brief, tip): (String, String, String) = if panel.imports.waiting() {
            (
                crate::t("Импорт OBS").into(),
                crate::t("Импорт").into(),
                crate::t("Повторить импорт из OBS").into(),
            )
        } else if failed {
            (
                crate::t("Проверить OBS").into(),
                "OBS".into(),
                crate::t("Проверить подключение и настройки OBS").into(),
            )
        } else {
            match step {
                Step::Connect => return None,
                Step::Retry if state.obs.status.is_empty() => (
                    crate::t("Подключаю OBS…").into(),
                    "OBS…".into(),
                    crate::t("Жду ответа от OBS").into(),
                ),
                Step::Retry => (
                    crate::t("OBS · Нет связи").into(),
                    "OBS".into(),
                    crate::t("Проверить подключение к OBS").into(),
                ),
                Step::SaveSettings => (
                    crate::t("Параметры OBS").into(),
                    "OBS".into(),
                    crate::t("Проверить изменения перед сохранением").into(),
                ),
                Step::Buffer => (
                    crate::t("OBS · Включить буфер").into(),
                    crate::t("Включить буфер").into(),
                    crate::t("Как включить буфер повтора в OBS").into(),
                ),
                Step::Paused => (
                    crate::t("OBS · Пауза").into(),
                    crate::t("Пауза").into(),
                    crate::t("Запись OBS на паузе").into(),
                ),
                Step::Start => (
                    crate::t("OBS · Запустить буфер").into(),
                    crate::t("Запустить буфер").into(),
                    crate::t("Запустить буфер повтора OBS").into(),
                ),
                Step::Ready => (
                    crate::tf!("OBS · Сохранить {seconds} с"),
                    crate::tf!("Сохранить {seconds} с"),
                    crate::tf!("Сохранить последние {seconds} с из OBS в «Клипы»"),
                ),
                Step::Saving if panel.imports.busy() => (
                    crate::t("Идёт импорт OBS").into(),
                    "OBS…".into(),
                    crate::t("Обрабатываю запрос повтора OBS").into(),
                ),
                _ => (
                    crate::t("OBS · Ожидание").into(),
                    "OBS…".into(),
                    crate::t("Жду подтверждения OBS").into(),
                ),
            }
        };
        let text = match class {
            0 => "OBS",
            1 if width(&title) > slot => brief.as_str(),
            _ => title.as_str(),
        };
        let tip = if class == 0 {
            crate::tf!("Открыть управление OBS. {tip}")
        } else {
            tip
        };
        action.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
        let mut frame = action.clone();
        frame.rect = bounds;
        w::paint_named_button_frame(ui, p, bounds, &frame, &tip, Kind::Soft, true);
        let inner = w::painted_rect(ui, p, &frame, bounds);
        let off = inner.center() - bounds.center();
        let mid = inner.center().y;
        let accent = if failed || (step == Step::Retry && !state.obs.status.is_empty()) {
            p.danger
        } else if step == Step::Ready {
            p.ok
        } else {
            p.text
        };
        let glyph = match direct {
            CommandButton::Save(_) => '\u{eae0}',
            CommandButton::Start => '\u{e3d0}',
            _ => '\u{e0f2}',
        };
        let label = ui
            .painter()
            .layout_no_wrap(text.into(), w::fb(w::T_TEXT), p.text);
        let start = face.center().x + off.x - (label.size().x + 22.) / 2.;
        w::icon_hover_for(
            ui,
            pos2(start + 8., mid),
            glyph,
            16.,
            accent,
            action.id,
            action.hovered() || action.has_focus(),
        );
        let top = w::label_top(ui.painter(), &label, mid);
        ui.painter().galley(pos2(start + 22., top), label, p.text);
        let x = split + off.x;
        ui.painter().vline(
            x,
            (mid - 7.5)..=(mid + 7.5),
            Stroke::new(1., p.text.gamma_multiply(0.20)),
        );
        let center = more.center() + off;
        let t = w::glide(ui, arrow.id.with("turn"), f32::from(self.open), 0.17);
        let turn = egui::emath::Rot2::from_angle(std::f32::consts::PI * t);
        let ink = if arrow.hovered() || self.open {
            p.text
        } else {
            p.muted
        };
        if arrow.hovered() || arrow.has_focus() {
            ui.painter()
                .circle_filled(center, 12., p.text.gamma_multiply(0.10));
        }
        let fold = w::symbol_phase(ui, arrow.id.with("more-caret"), arrow.hovered() || arrow.has_focus());
        let bend = fold * fold * (3. - 2. * fold);
        let arm = 4.3 + 0.75 * bend;
        let line = [vec2(-arm, -2.), vec2(0., 2.3 + 2.1 * bend), vec2(arm, -2.)]
            .map(|v| center + turn * v);
        ui.painter()
            .add(egui::Shape::line(line.to_vec(), Stroke::new(1.65, ink)));
        arrow.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, crate::t("Управление повторами OBS"))
        });
        if !self.open {
            let mut hide = false;
            for response in [&action, &arrow] {
                response.context_menu(|ui| {
                    if Self::hide_button(ui, p).clicked() {
                        hide = true;
                        ui.close();
                    }
                });
            }
            if hide {
                self.close();
                return Some(QuickAction::Hide);
            }
            action.on_hover_text(tip);
            arrow.on_hover_text(crate::t("Длина повтора, горячая клавиша и подключение OBS"));
        }
        if panel.runtime.is_some() || panel.vault_job.is_some() {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if panel.finishing() {
                    100
                } else {
                    550
                }));
        }
        if !self.open {
            return None;
        }
        self.flyout(ui, p, panel, eng, &state, bounds)
    }

    fn status(panel: &Panel, s: &obs::State, p: &Pal) -> (&'static str, Color32) {
        if panel.locked || panel.imports.waiting() || !panel.error.is_empty() {
            return (crate::t("Нужна проверка"), p.danger);
        }
        match panel.step(s) {
            Step::Connect => (crate::t("Без подключения"), p.muted),
            Step::Writing | Step::Switching => (crate::t("Обновление…"), p.muted),
            Step::Saving if panel.imports.busy() => (crate::t("Идёт импорт"), p.muted),
            Step::Saving => (crate::t("Ожидание OBS…"), p.muted),
            Step::Retry if s.status.is_empty() => (crate::t("Подключение…"), p.muted),
            Step::Retry => (crate::t("Нет связи"), p.danger),
            Step::SaveSettings => (crate::t("Есть изменения"), p.muted),
            Step::Start | Step::Buffer => (crate::t("Буфер выключен"), p.muted),
            Step::Paused => (crate::t("Запись на паузе"), p.muted),
            Step::Ready => (crate::t("Буфер включён"), p.ok),
        }
    }

    fn hide_button(ui: &mut Ui, p: &Pal) -> egui::Response {
        w::button(ui, p, "Скрыть кнопку OBS", Kind::Soft)
            .on_hover_text(crate::t("Вернуть кнопку можно в «Настройки → OBS Studio». Подключение и горячая клавиша сохранятся."))
    }

    fn flyout(
        &mut self,
        ui: &Ui,
        p: &Pal,
        panel: &mut Panel,
        eng: &Engine,
        state: &State,
        bounds: Rect,
    ) -> Option<QuickAction> {
        let ctx = ui.ctx();
        let id = Id::unique("obs-replay-dock");
        let screen = ctx.content_rect().shrink(10.);
        let width = (screen.width() - 34.).clamp(220., 408.);
        let x = bounds
            .left()
            .min(screen.right() - width - 34.)
            .max(screen.left());
        let y = bounds.bottom() + 8.;
        let height = (screen.bottom() - y - 34.).max(156.);
        let area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .sense(Sense::hover())
            .order(egui::Order::Foreground)
            .fixed_pos(pos2(x, y))
            .default_width(width + 34.)
            .movable(false);
        let frame = egui::Frame::popup(ui.style())
            .fill(p.card)
            .stroke(Stroke::new(1., p.border))
            .corner_radius(16)
            .inner_margin(16);
        let mut task = None;
        let mut edit = None;
        let mut dismiss = false;
        let mut hide = false;
        let result = egui::Modal::new(id)
            .area(area)
            .frame(frame)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8., 8.);
                ui.horizontal(|ui| {
                    w::title(ui, p, "OBS Studio", w::T_HEAD);
                    let status = Self::status(panel, &state.obs, p);
                    let (dot, _) = ui.allocate_exact_size(vec2(7., 10.), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3., status.1);
                    w::label(ui, p, status.0, w::T_HINT, true);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        dismiss = w::button_exact(ui, p, "×", Kind::Ghost, w::CTL_H)
                            .on_hover_text(crate::t("Закрыть панель OBS"))
                            .clicked();
                    });
                });
                let room = (height - 42. - w::CTL_H - 19.).max(58.);
                w::modal_scroll(room)
                    .auto_shrink([false, true])
                    .id_salt("obs-dock-sections")
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if panel.locked || panel.vault_job.as_ref().is_some_and(|job| !job.write) {
                            ui.push_id("obs-unlock", |ui| panel.controls(ui, p, eng));
                            return;
                        }
                        panel.import_status(ui, p, eng);
                        let s = &state.obs;
                        let connected = s.connected && panel.saved.obs.enabled;
                        let busy = panel.finishing() || s.changing || s.buffer_changing;
                        if !s.replay {
                            self.stop_armed = false;
                        }
                        if connected {
                            let stats = if s.paused {
                                crate::t("Запись на паузе")
                            } else if s.recording {
                                crate::t("Идёт запись")
                            } else if s.streaming {
                                crate::t("Идёт эфир")
                            } else {
                                crate::t("Без записи")
                            };
                            let label: String = if s.scene.is_empty() {
                                stats.into()
                            } else {
                                format!("{}  ·  {stats}", s.scene)
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&label)
                                        .font(w::f(w::T_HINT))
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&label);
                            if w::seg_fit(
                                ui,
                                p,
                                "obs-head-tabs",
                                &["Повтор", "События", "Вебка", "Связь"],
                                &mut self.tab,
                            ) {
                                self.stop_armed = false;
                                panel.key_listening = false;
                            }
                        }
                        let tab = if connected { self.tab } else { 3 };
                        ui.push_id(("obs-head-content", tab), |ui| {
                            let dirty = panel.saved.obs != panel.form.obs;
                            if s.buffer_changing || s.changing || panel.vault_job.is_some() {
                                w::wrap(ui, p, crate::t("Обновляю состояние OBS…"), w::T_TEXT, true);
                            } else {
                                ui.add_enabled_ui(!busy, |ui| match tab {
                                    0 => self.replay(ui, p, panel, state, dirty, &mut task),
                                    1 => panel.automatic_events(ui, p, eng),
                                    2 => panel.webcam(ui, p, s),
                                    _ => self.connection(ui, p, panel, state, &mut task),
                                });
                            }
                            if !panel.error.is_empty() {
                                w::wrap(ui, p, &panel.error, w::T_TEXT, false);
                            }
                            if panel.form.obs != panel.saved.obs && !busy && (tab != 3 || connected)
                            {
                                ui.horizontal_wrapped(|ui| {
                                    if w::button(ui, p, "Сохранить изменения", Kind::Accent)
                                        .clicked()
                                    {
                                        task = Some(Task::Submit);
                                    }
                                    if w::button(ui, p, "Отменить", Kind::Soft).clicked() {
                                        task = Some(Task::Revert);
                                    }
                                });
                            }
                        });
                        if tab == 0 || !connected {
                            edit = self.last_replay(ui, p, eng);
                        }
                    });
                w::line(ui, p);
                hide = Self::hide_button(ui, p).clicked();
            });
        if hide {
            self.close();
            panel.key_listening = false;
            ctx.request_repaint();
            return Some(QuickAction::Hide);
        }
        if let Some(task) = task {
            self.dispatch(panel, task, eng);
            if matches!(task, Task::Reconnect | Task::Disconnect) {
                self.tab = 0;
                self.once = None;
                self.custom = false;
            }
            ctx.request_repaint();
        }
        if result.should_close() || dismiss || edit.is_some() || !self.open {
            self.close();
            panel.key_listening = false;
            ctx.request_repaint();
        }
        edit.map(QuickAction::Edit)
    }

    fn last_replay(&self, ui: &mut Ui, p: &Pal, eng: &Engine) -> Option<String> {
        let last = eng.store.try_lock().ok().and_then(|store| {
            let mut list = store
                .clips
                .iter()
                .filter(|c| c.source == "OBS" && !c.edited() && !c.is_slice());
            let c = if !self.last.is_empty() {
                list.clone().find(|c| c.id == self.last)
            } else {
                None
            };
            c.or_else(|| list.next())
                .map(|c| (c.id.clone(), c.duration, c.created.clone()))
        });
        let (id, seconds, at) = last?;
        ui.separator();
        let mut clicked = false;
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Открыть клип", Kind::Soft)
                .on_hover_text(crate::t("Открыть последний повтор OBS в редакторе"))
                .clicked()
            {
                clicked = true;
            }
            w::label(ui, p, crate::tf!("{seconds:.1} с  ·  {at}"), w::T_HINT, true);
        });
        clicked.then_some(id)
    }

    fn connection(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        panel: &mut Panel,
        state: &State,
        task: &mut Option<Task>,
    ) {
        let s = &state.obs;
        if !s.connected {
            if !s.status.is_empty() && panel.saved.obs.enabled {
                w::wrap(ui, p, &s.status, w::T_TEXT, false);
            }
            w::wrap(
                ui,
                p,
                crate::t("В OBS открой «Сервис → Настройки сервера WebSocket». Включи сервер и скопируй пароль из «Показать данные подключения»."),
                w::T_TEXT,
                false,
            );
        }
        panel.credentials(ui, p, false);
        ui.horizontal_wrapped(|ui| {
            if !s.connected || panel.saved.obs == panel.form.obs {
                if w::button(ui, p, "Переподключить", Kind::Accent).clicked() {
                    *task = Some(Task::Reconnect);
                }
            }
            if panel.saved.obs.enabled
                && panel.form.obs == panel.saved.obs
                && w::button(ui, p, "Отключить", Kind::Soft).clicked()
            {
                *task = Some(Task::Disconnect);
            }
            if !s.connected
                && panel.saved.obs != panel.form.obs
                && w::button(ui, p, "Отменить", Kind::Soft).clicked()
            {
                *task = Some(Task::Revert);
            }
        });
        w::wrap(
            ui,
            p,
            crate::t("Только на этом компьютере. Для повторов можно не запускать эфир."),
            w::T_HINT,
            true,
        );
    }

    fn replay(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        panel: &mut Panel,
        state: &State,
        dirty: bool,
        task: &mut Option<Task>,
    ) {
        let s = &state.obs;
        let busy = panel.saving_replay();
        if busy {
            w::wrap(ui, p, crate::t("Жду подтверждения OBS…"), w::T_TEXT, false);
        } else if !s.replay && !s.buffer_available {
            w::wrap(
                ui,
                p,
                crate::t("В OBS открой «Настройки → Вывод», включи буфер повтора и нажми «Применить». Затем здесь появится кнопка запуска."),
                w::T_TEXT,
                false,
            );
        } else if !s.replay {
            w::wrap(
                ui,
                p,
                crate::t("Запусти буфер повтора. OBS будет запоминать последние секунды, даже без эфира."),
                w::T_TEXT,
                false,
            );
            if w::button_dim(ui, p, "Запустить буфер", Kind::Accent, !dirty, false).clicked()
            {
                *task = Some(Task::Start);
            }
        } else if s.paused {
            w::wrap(
                ui,
                p,
                crate::t("Возобнови запись в OBS, чтобы сохранить повтор."),
                w::T_TEXT,
                false,
            );
        }
        if s.replay && !s.paused && !busy {
            w::title(ui, p, crate::t("Длина следующего повтора"), w::T_TEXT);
            let options = [30, 60, 90, 120];
            let mut seconds = self.seconds(panel);
            let mut choice = if self.custom {
                4
            } else {
                options.iter().position(|v| *v == seconds).unwrap_or(4)
            };
            if w::seg_fit(
                ui,
                p,
                "obs-once",
                &["30 с", "60 с", "90 с", "120 с", "Своя"],
                &mut choice,
            ) {
                self.custom = choice == 4;
                if let Some(&v) = options.get(choice) {
                    seconds = v;
                    self.once = Some(v);
                }
            }
            if choice == 4 && w::slider_u32(ui, &mut seconds, 1, 120, crate::t(" с")) {
                self.once = Some(seconds);
            }
            ui.horizontal_wrapped(|ui| {
                if w::button_dim(
                    ui,
                    p,
                    &crate::tf!("Сохранить {seconds} с"),
                    Kind::Accent,
                    !dirty,
                    false,
                )
                .clicked()
                {
                    *task = Some(Task::Save(seconds));
                }
                if seconds != panel.saved.obs.seconds
                    && w::button_dim(ui, p, "Сделать основной", Kind::Soft, !dirty, false)
                        .on_hover_text(crate::t("Запомнить эту длину для кнопки, горячей клавиши и событий"))
                        .clicked()
                {
                    *task = Some(Task::UseDefault(seconds));
                }
            });
            let note: String = if seconds == panel.saved.obs.seconds {
                crate::t("Повтор появится в «Клипах». Если в буфере меньше видео, сохранится доступная часть.").into()
            } else {
                crate::tf!(
                    "По кнопке — {seconds} с. Горячая клавиша и события — {} с.",
                    panel.saved.obs.seconds
                )
            };
            w::wrap(ui, p, note, w::T_HINT, true);
        }
        ui.separator();
        panel.key_control(ui, p, state);
        if s.replay && !busy && s.buffer_available {
            if self.stop_armed && !dirty {
                w::wrap(
                    ui,
                    p,
                    crate::t("Несохранённые секунды буфера пропадут. Запись и эфир продолжатся."),
                    w::T_HINT,
                    false,
                );
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, "Остановить буфер", Kind::Danger).clicked() {
                        *task = Some(Task::Stop);
                    }
                    if w::button(ui, p, "Оставить", Kind::Soft).clicked() {
                        self.stop_armed = false;
                    }
                });
            } else if w::button_dim(ui, p, "Остановить буфер…", Kind::Soft, !dirty, false).clicked()
            {
                self.stop_armed = true;
            }
        }
    }
}

#[cfg(debug_assertions)]
impl Quick {
    pub(crate) fn test_state(&mut self, panel: &mut Panel, ready: bool, open: bool) {
        if std::env::var_os("FC_TEST").is_none() {
            return;
        }
        panel.form = Vault::default();
        panel.form.obs.enabled = true;
        panel.saved = panel.form.clone();
        let mut state = State::default();
        state.obs.connected = true;
        state.obs.scene = "Игра".into();
        state.obs.buffer_available = true;
        state.obs.replay = ready;
        panel.runtime = Some(Arc::new(Runtime {
            config: panel.saved.clone(),
            state: Mutex::new(state),
            replay: mpsc::sync_channel(1).0,
            stop: Default::default(),
            saving: Default::default(),
        }));
        self.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    #[test]
    fn popup_uses_the_same_priority_for_pause_errors_and_reconnecting() {
        let (mut panel, _, _) = fixture();
        let mut state = panel.runtime.as_ref().unwrap().lock().obs.clone();
        let p = w::palette("dark");
        assert_eq!(Quick::status(&panel, &state, &p), ("Буфер включён", p.ok));
        state.paused = true;
        assert_eq!(
            Quick::status(&panel, &state, &p),
            ("Запись на паузе", p.muted)
        );
        panel.error = "Ошибка подключения".into();
        assert_eq!(
            Quick::status(&panel, &state, &p),
            ("Нужна проверка", p.danger)
        );
        panel.error.clear();
        state.connected = false;
        state.status = "Повтор".into();
        assert_eq!(Quick::status(&panel, &state, &p), ("Нет связи", p.danger));
    }

    #[test]
    fn header_dispatches_exactly_one_save_preserving_the_default_and_profile() {
        let (mut panel, eng, rx) = fixture();
        let mut quick = Quick::default();
        let runtime = panel.runtime.clone().unwrap();
        let mut state = runtime.lock().obs.clone();
        let saved = panel.saved.clone();
        quick.once = Some(90);
        assert_eq!(
            quick.button(&panel, panel.step(&state)),
            CommandButton::Save(90)
        );
        quick.dispatch(&mut panel, Task::Save(90), &eng);
        assert_eq!(quick.seconds(&panel), 41);
        assert!(panel.saving_replay());
        quick.dispatch(&mut panel, Task::Save(41), &eng);
        quick.dispatch(&mut panel, Task::Stop, &eng);
        let replay = rx.try_recv().unwrap();
        assert!(replay.command == Command::Save);
        assert_eq!(replay.seconds, Some(90));
        assert!(rx.try_recv().is_err());
        drop(replay);
        assert!(panel.saved.obs == saved.obs && panel.form.obs == saved.obs);
        assert_eq!(
            quick.button(&panel, panel.step(&state)),
            CommandButton::Save(41)
        );
        state.paused = true;
        assert_eq!(
            quick.button(&panel, panel.step(&state)),
            CommandButton::Show
        );
        state.paused = false;
        state.buffer_changing = true;
        assert_eq!(
            quick.button(&panel, panel.step(&state)),
            CommandButton::Show
        );
        state.buffer_changing = false;
        state.replay = false;
        state.buffer_available = true;
        assert_eq!(
            quick.button(&panel, panel.step(&state)),
            CommandButton::Start
        );
        runtime.lock().obs = state;
        quick.dispatch(&mut panel, Task::Start, &eng);
        assert!(rx.try_recv().unwrap().command == Command::StartBuffer);
        runtime.lock().obs.replay = true;
        quick.dispatch(&mut panel, Task::Stop, &eng);
        assert!(rx.try_recv().unwrap().command == Command::StopBuffer);
        panel.form.obs.seconds = 60;
        quick.dispatch(&mut panel, Task::Save(60), &eng);
        assert!(rx.try_recv().is_err());
        assert!(quick.open);
    }

    #[test]
    fn header_follows_real_pointer_clicks_and_never_uses_changed_buffer_state() {
        let (mut panel, eng, rx) = fixture();
        let mut quick = Quick::default();
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        let run = |quick: &mut Quick, panel: &mut Panel, down: Option<bool>| {
            let at = pos2(32., 17.);
            let mut events = vec![egui::Event::PointerMoved(at)];
            if let Some(pressed) = down {
                events.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 640.))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| {
                        quick.nav(ui, &p, panel, &eng, 400.);
                    });
                },
            );
            output.textures_delta.clear();
        };
        run(&mut quick, &mut panel, None);
        run(&mut quick, &mut panel, Some(true));
        run(&mut quick, &mut panel, Some(false));
        let replay = rx
            .try_recv()
            .expect("left side of the control saves directly");
        assert_eq!(replay.seconds, Some(41));
        assert!(!quick.open);
        drop(replay);
        run(&mut quick, &mut panel, Some(true));
        panel.runtime.as_ref().unwrap().lock().obs.buffer_generation += 2;
        run(&mut quick, &mut panel, Some(false));
        assert!(
            rx.try_recv().is_err(),
            "never save a new buffer on a stale pointer release"
        );
        run(&mut quick, &mut panel, Some(true));
        {
            let mut state = panel.runtime.as_ref().unwrap().lock();
            state.obs.replay = false;
            state.obs.buffer_available = true;
        }
        run(&mut quick, &mut panel, Some(false));
        assert!(
            rx.try_recv().is_err(),
            "releasing Save must not start a buffer"
        );
    }

    #[test]
    fn header_preference_survives_restart_for_connected_profiles() {
        let mut cfg: store::Config = serde_json::from_str("{}").unwrap();
        assert!(cfg.show_obs_button && store::Config::default().show_obs_button);
        cfg.show_obs_button = false;
        let mut loaded: store::Config =
            serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        assert!(!loaded.show_obs_button);
        loaded.show_obs_button = true;
        assert!(
            serde_json::from_slice::<store::Config>(&serde_json::to_vec(&loaded).unwrap())
                .unwrap()
                .show_obs_button
        );
    }

    #[test]
    fn unconfigured_obs_never_reserves_a_header_slot_or_reopens_an_old_menu() {
        let (mut panel, eng, rx) = fixture();
        let mut quick = Quick { open: true, once: Some(20), ..Default::default() };
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        for enabled in [false, true, false] {
            panel.saved.obs.enabled = enabled;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                ui.horizontal(|ui| {
                    let start = ui.next_widget_position();
                    assert!(quick.nav(ui, &p, &mut panel, &eng, 400.).is_none());
                    assert_eq!(ui.next_widget_position().x > start.x, enabled);
                });
            });
            out.textures_delta.clear();
            assert!(!quick.open && quick.once.is_none());
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn hide_button_in_flyout_does_not_change_obs_or_submit_a_replay() {
        let (mut panel, eng, rx) = fixture();
        let before = panel.saved.obs.clone();
        let runtime = panel.runtime.as_ref().map(Arc::downgrade).unwrap();
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        let mut quick = Quick {
            open: true,
            ..Default::default()
        };
        let mut target = None;
        let mut reply = None;
        for i in 0..6 {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 640.))),
                focused: true,
                ..Default::default()
            };
            if i >= 3 {
                let pos = target.expect("hide action was not visible");
                input.events.push(egui::Event::PointerMoved(pos));
                if i >= 4 {
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: i == 4,
                        modifiers: Default::default(),
                    });
                }
            }
            let mut out = ctx.run_ui(input, |ui| {
                ui.horizontal(|ui| {
                    if let Some(action) = quick.nav(ui, &p, &mut panel, &eng, 400.) {
                        assert!(reply.replace(action).is_none());
                    }
                });
            });
            out.textures_delta.clear();
            for clipped in out.shapes {
                if let egui::Shape::Text(t) = clipped.shape
                    && t.galley.text() == "Скрыть кнопку OBS"
                {
                    let rect = t.galley.rect.translate(t.pos.to_vec2());
                    if clipped.clip_rect.contains(rect.center()) {
                        target = Some(rect.center());
                    }
                }
            }
        }
        assert_eq!(reply, Some(QuickAction::Hide));
        assert!(!quick.open && panel.form.obs == before && panel.saved.obs == before);
        assert!(runtime.ptr_eq(&Arc::downgrade(panel.runtime.as_ref().unwrap())));
        assert!(rx.try_recv().is_err() && panel.vault_job.is_none());
    }

    #[test]
    fn opening_the_obs_dock_never_sends_or_reveals_anything() {
        let (mut panel, eng, rx) = fixture();
        for (theme, w, h) in [
            ("glass_light", 960., 640.),
            ("ny_dark", 780., 430.),
            ("dark", 1366., 768.),
        ] {
            let ctx = egui::Context::default();
            crate::w::setup_fonts(&ctx);
            let p = crate::w::palette(theme);
            crate::w::apply_style(&ctx, &p);
            for tab in 0..4 {
                let mut quick = Quick {
                    open: true,
                    tab,
                    ..Default::default()
                };
                for _ in 0..3 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h))),
                            focused: true,
                            ..Default::default()
                        },
                        |ui| {
                            ui.horizontal(|ui| {
                                quick.nav(ui, &p, &mut panel, &eng, w - 930.);
                            });
                        },
                    );
                    output.textures_delta.clear();
                    for item in output.shapes {
                        if let egui::Shape::Text(text) = item.shape {
                            assert!(!text.galley.text().contains("dummy-qa-secret"));
                        }
                    }
                }
                let rect = ctx
                    .read_response(Id::unique("obs-replay-dock"))
                    .expect("dock")
                    .rect;
                assert!(
                    rect.left() >= -1. && rect.right() <= w + 1. && rect.bottom() <= h + 1.,
                    "{theme}/{tab} {rect:?}"
                );
                assert!(panel.form.obs == panel.saved.obs && rx.try_recv().is_err());
            }
        }
    }
}
