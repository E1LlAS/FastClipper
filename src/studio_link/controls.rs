use super::*;
use crate::w::{GlassCombo as _, GlassUi as _};
use egui::Ui;
mod quick;
pub(crate) use quick::{Quick, QuickAction};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Connect,
    Retry,
    SaveSettings,
    Switching,
    Buffer,
    Start,
    Paused,
    Ready,
    Saving,
    Writing,
}

#[derive(Clone, Copy)]
enum Action {
    Connect,
    Disconnect,
    Forget,
    Apply,
    Start,
    Replay,
}

impl Panel {
    pub(crate) fn controls(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine) {
        self.import_status(ui, p, eng);
        if self.vault_job.is_some() || self.saving_replay() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.vault_job.as_ref().is_some_and(|job| !job.write) {
            w::wrap(ui, p, crate::t("Проверяю подключение OBS…"), w::T_HINT, true);
            return;
        }
        if self.locked && (self.saving_replay() || self.vault_job.is_some()) {
            w::wrap(ui, p, crate::t("Завершаю сохранение…"), w::T_HINT, true);
            return;
        }
        if self.locked {
            w::wrap(
                ui,
                p,
                crate::t("Не удалось прочитать подключение OBS. Автоматические моменты пока сохраняются только на компьютере."),
                w::T_TEXT,
                false,
            );
            if w::button(ui, p, "Повторить чтение", Kind::Accent).clicked() {
                self.vault(false);
                return;
            }
            if !self.allow_reset {
                if w::button(ui, p, "Сбросить подключения", Kind::Soft).clicked()
                {
                    self.allow_reset = true;
                }
            } else {
                w::wrap(
                    ui,
                    p,
                    crate::t("Будут удалены только настройки OBS."),
                    w::T_HINT,
                    true,
                );
                if w::button(ui, p, "Удалить данные подключений", Kind::Soft).clicked()
                {
                    self.form = Vault::default();
                    self.vault(true);
                }
                if w::button(ui, p, "Оставить", Kind::Soft).clicked() {
                    self.allow_reset = false;
                }
            }
            if !self.error.is_empty() {
                w::wrap(ui, p, &self.error, w::T_TEXT, false);
            }
            return;
        }
        let state = self
            .runtime
            .as_ref()
            .map(|r| r.lock().clone())
            .unwrap_or_default();
        self.obs(ui, p, eng, &state);
        if self.runtime.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(450));
        }
    }

    fn step(&self, s: &obs::State) -> Step {
        if self.saving_replay() {
            Step::Saving
        } else if self.vault_job.is_some() {
            Step::Writing
        } else if !self.saved.obs.enabled {
            Step::Connect
        } else if self.form.obs != self.saved.obs {
            Step::SaveSettings
        } else if s.changing || s.buffer_changing {
            Step::Switching
        } else if !s.connected {
            Step::Retry
        } else if !s.replay && s.buffer_available {
            Step::Start
        } else if !s.replay {
            Step::Buffer
        } else if s.paused {
            Step::Paused
        } else {
            Step::Ready
        }
    }

    // Act after drawing every field. A change and a click can arrive in the
    // same input frame, or a hotkey can start a save while drawing the panel.
    fn perform(&mut self, action: Action, eng: &Engine) {
        if self.saving_replay() || self.vault_job.is_some() || self.locked {
            return;
        }
        match action {
            Action::Replay | Action::Start => {
                self.error = if self.form.obs != self.saved.obs {
                    crate::t("Сначала сохрани настройки OBS.").into()
                } else if let Some(r) = self.runtime.as_ref().filter(|_| self.saved.obs.enabled) {
                    r.enqueue(if matches!(action, Action::Start) {
                        Replay::start_buffer()
                    } else {
                        Replay::new(None)
                    })
                    .err()
                    .unwrap_or_default()
                    .into()
                } else {
                    crate::t("Нет связи с OBS.").into()
                };
                return;
            }
            Action::Connect => self.form.obs.enabled = true,
            Action::Disconnect => {
                self.form = self.saved.clone();
                self.form.obs.enabled = false;
            }
            Action::Forget => self.form = Vault::default(),
            Action::Apply => {}
        }
        self.apply(eng);
    }

    fn credentials(&mut self, ui: &mut Ui, p: &Pal, busy: bool) {
        // Keep the text edit independent of changing status messages and button widths.
        ui.push_id("obs_credentials", |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                w::title(ui, p, crate::t("WebSocket на этом компьютере"), w::T_TEXT);
                ui.horizontal(|ui| {
                    w::label(ui, p, crate::t("Порт"), w::T_TEXT, false);
                    w::number(
                        ui,
                        egui::DragValue::new(&mut self.form.obs.port).range(1..=65535),
                    );
                    w::label(ui, p, crate::t("Пароль"), w::T_TEXT, false);
                    let width = (ui.available_width() - 24.).clamp(50., 250.);
                    w::input_ex(
                        ui,
                        p,
                        &mut self.form.obs.password,
                        "Из OBS",
                        width,
                        true,
                        !busy,
                    );
                });
            });
        });
    }

    fn obs(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, state: &State) {
        let s = &state.obs;
        let step = self.step(s);
        let busy = matches!(step, Step::Saving | Step::Writing);
        let (heading, hint) = match step {
            Step::Connect => (
                crate::t("Шаг 1 из 3 · Подключи OBS"),
                crate::t("Запусти OBS на этом ПК. В меню «Сервис → Настройки сервера WebSocket» включи сервер и перенеси сюда его порт и пароль. Для проверки эфир не нужен."),
            ),
            Step::Retry => (
                crate::t("Шаг 1 из 3 · Нет связи с OBS"),
                crate::t("Открой OBS и сверь порт и пароль в меню «Сервис → Настройки сервера WebSocket»."),
            ),
            Step::SaveSettings => (
                crate::t("Настройки OBS изменены"),
                crate::t("Чтобы сохранить повтор с новыми настройками, сначала примени изменения."),
            ),
            Step::Switching if s.buffer_changing => {
                (crate::t("Буфер переключается…"), crate::t("Жду подтверждения от OBS."))
            }
            Step::Switching => (
                crate::t("OBS меняет коллекцию или профиль"),
                crate::t("Дождись завершения смены коллекции сцен или профиля."),
            ),
            Step::Buffer => (
                crate::t("Шаг 2 из 3 · OBS подключена"),
                crate::t("В OBS открой «Настройки → Вывод», включи буфер повтора и нажми «Применить». Для минутных клипов задай длительность от 60 секунд."),
            ),
            Step::Start => (
                crate::t("Шаг 2 из 3 · Запусти буфер"),
                crate::t("OBS будет запоминать последние секунды игры. Запусти буфер, затем нажми «Сохранить повтор»."),
            ),
            Step::Paused => (
                crate::t("Запись на паузе"),
                crate::t("Возобнови запись в OBS, чтобы сохранить повтор."),
            ),
            Step::Ready => (
                crate::t("Шаг 3 из 3 · Буфер работает"),
                crate::t("Для проверки подожди несколько секунд и сохрани повтор. Найдёшь его в разделе «Клипы» по названию «Повтор OBS»."),
            ),
            Step::Saving if !self.imports.busy() => (
                crate::t("Жду ответа OBS…"),
                crate::t("Состояние буфера обновится автоматически."),
            ),
            Step::Saving => (
                crate::t("Сохраняю повтор…"),
                crate::t("Дождись добавления видео в «Клипы». Настройки снова станут доступны после сохранения."),
            ),
            Step::Writing => (
                crate::t("Сохраняю настройки OBS…"),
                crate::t("Подожди, пока FastClipper обновит подключение."),
            ),
        };
        w::title(ui, p, heading, w::T_HEAD);
        w::wrap(ui, p, hint, w::T_TEXT, false);
        if !s.connected {
            self.credentials(ui, p, busy);
        }
        let mut action = None;
        let primary = match step {
            Step::Connect => Some((crate::t("Сохранить и подключить OBS"), Action::Connect)),
            Step::Retry => Some((crate::t("Переподключить OBS"), Action::Connect)),
            Step::SaveSettings => Some((crate::t("Сохранить настройки OBS"), Action::Apply)),
            Step::Start => Some((crate::t("Запустить буфер повтора"), Action::Start)),
            Step::Ready => Some((crate::t("Сохранить повтор"), Action::Replay)),
            _ => None,
        };
        if let Some((label, command)) = primary {
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, label, Kind::Accent).clicked() {
                    action = Some(command);
                }
                if step == Step::Ready {
                    w::label(
                        ui,
                        p,
                        crate::tf!("Последние {} с", self.saved.obs.seconds),
                        w::T_HINT,
                        true,
                    );
                }
            });
        } else if step == Step::Buffer {
            w::wrap(
                ui,
                p,
                crate::t("Вернись сюда, чтобы запустить буфер. Если кнопка не появилась, запусти его в главном окне OBS."),
                w::T_HINT,
                true,
            );
        }
        if step == Step::Retry && !s.status.is_empty() {
            w::wrap(ui, p, &s.status, w::T_HINT, true);
        }
        if !self.error.is_empty() {
            w::wrap(ui, p, &self.error, w::T_TEXT, false);
        }
        if s.connected && !s.changing {
            w::wrap(
                ui,
                p,
                crate::tf!(
                    "Эфир {} · Запись {} · Буфер {}",
                    if s.streaming {
                        crate::t("идёт")
                    } else {
                        crate::t("выключен")
                    },
                    if s.paused {
                        crate::t("на паузе")
                    } else if s.recording {
                        crate::t("идёт")
                    } else {
                        crate::t("остановлена")
                    },
                    if s.replay {
                        crate::t("включён")
                    } else {
                        crate::t("выключен")
                    }
                ),
                w::T_HINT,
                true,
            );
            if !s.scene.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(crate::tf!("Сцена · {}", s.scene))
                            .font(w::f(w::T_HINT))
                            .color(p.muted),
                    )
                    .truncate(),
                )
                .on_hover_text(&s.scene);
            }
            if !s.message.is_empty() {
                w::wrap(ui, p, &s.message, w::T_HINT, true);
            }
        }
        if s.connected {
            ui.separator();
            self.credentials(ui, p, busy);
        }
        ui.add_enabled_ui(!busy, |ui| {
            if self.saved.obs != Obs::default() {
                ui.horizontal_wrapped(|ui| {
                    if self.saved.obs.enabled {
                        if s.connected && step != Step::SaveSettings &&
                            w::button(ui, p, "Переподключить", Kind::Soft).clicked() {
                            action = Some(Action::Connect);
                        }
                        if w::button(ui, p, "Отключить", Kind::Soft).clicked() {
                            action = Some(Action::Disconnect);
                        }
                    }
                    if w::button(ui, p, "Забыть OBS", Kind::Ghost).clicked() {
                        self.allow_reset = true;
                    }
                });
            }
            if self.allow_reset {
                w::wrap(ui, p, crate::t("Удалить пароль, выбор вебки и настройки повторов? События снова будут обрабатываться по обычным настройкам канала."), w::T_HINT, true);
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, "Удалить настройки OBS", Kind::Soft).clicked() {
                        action = Some(Action::Forget);
                    }
                    if w::button(ui, p, "Оставить", Kind::Soft).clicked() {
                        self.allow_reset = false;
                    }
                });
            }
            self.replay_options(ui, p, eng, state);
            self.webcam(ui, p, s);
            if self.form.obs != self.saved.obs {
                let label = if self.form.obs.enabled {crate::t("Сохранить изменения")} else {crate::t("Сохранить без подключения")};
                if w::button(ui, p, label, Kind::Soft).clicked() {
                    action = Some(Action::Apply);
                }
            }
        });
        if let Some(cmd) = action {
            self.perform(cmd, eng);
            ui.ctx().request_repaint();
        }
    }

    fn webcam(&mut self, ui: &mut Ui, p: &Pal, s: &obs::State) {
        if s.connected && !s.changing {
            ui.separator();
            w::title(ui, p, crate::t("Вебка для монтажа"), w::T_TEXT);
            ui.horizontal_wrapped(|ui| {
                if ui.is_enabled()
                    && !self.selected_scene.is_empty()
                    && !s
                        .scenes
                        .iter()
                        .any(|(name, _)| name == &self.selected_scene)
                {
                    self.selected_scene.clear();
                }
                let mut picked = self.selected_scene.clone();
                egui::ComboBox::from_id_salt("inspect_scene")
                    .truncate()
                    .selected_text(if picked.is_empty() {
                        crate::tf!("Сейчас · {}", s.scene)
                    } else {
                        picked.clone()
                    })
                    .show_combo(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.fc_value(&mut picked, String::new(), crate::t("Текущая сцена"));
                        for (n, _) in s.scenes.iter() {
                            ui.fc_value(&mut picked, n.to_owned(), n);
                        }
                    })
                    .response
                    .on_hover_text(if picked.is_empty() {
                        s.scene.as_str()
                    } else {
                        picked.as_str()
                    });
                self.selected_scene = picked;
                let scene = if self.selected_scene.is_empty() {
                    &s.scene
                } else {
                    &self.selected_scene
                };
                let selected = &mut self.form.obs.source;
                egui::ComboBox::from_id_salt("webcam_in_scene")
                    .truncate()
                    .selected_text(if selected.is_empty() {
                        crate::t("Выбери источник вебки")
                    } else {
                        selected.as_str()
                    })
                    .show_combo(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.fc_value(selected, String::new(), crate::t("Автопоиск вебки"));
                        if let Some((_, sources)) = s.scenes.iter().find(|(n, _)| n == scene) {
                            for source in sources {
                                let info = if !source.enabled {
                                    crate::t("скрыт").into()
                                } else if let Some([l, t, r, b]) = source.rect {
                                    let [width, height] = s.canvas;
                                    crate::tf!(
                                        "{:.0} × {:.0} пикс. · X {:.0}, Y {:.0}",
                                        width * (r - l),
                                        height * (b - t),
                                        l * width,
                                        t * height
                                    )
                                } else {
                                    crate::t("вне кадра").into()
                                };
                                ui.fc_value(
                                    selected,
                                    source.name.clone(),
                                    format!("{} · {info}", source.name),
                                );
                            }
                        }
                    })
                    .response
                    .on_hover_text(if selected.is_empty() {
                        crate::t("Выбери источник вебки")
                    } else {
                        selected.as_str()
                    });
            });
            w::wrap(
                ui,
                p,
                crate::t("Выбор сохраняет расположение камеры в повторах. Сцена и источники в OBS остаются без изменений."),
                w::T_HINT,
                true,
            );
        }
    }

    fn replay_options(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, state: &State) {
        ui.separator();
        w::title(ui, p, crate::t("Длина клипа из повтора"), w::T_TEXT);
        let mut i = if self.custom_length {
            4
        } else {
            [30, 60, 90, 120]
                .iter()
                .position(|v| *v == self.form.obs.seconds)
                .unwrap_or(4)
        };
        if w::seg_fit(
            ui,
            p,
            "buffer-duration",
            &["30 с", "60 с", "90 с", "120 с", "Своя длина"],
            &mut i,
        ) {
            self.custom_length = i == 4;
            if i < 4 {
                self.form.obs.seconds = [30, 60, 90, 120][i];
            }
        }
        if i == 4 {
            w::slider_u32(ui, &mut self.form.obs.seconds, 1, 120, crate::t(" с"));
        }
        w::wrap(
            ui,
            p,
            crate::t("Длину буфера задай в OBS. Если в нём меньше видео, FastClipper сохранит доступную часть. Оригинал останется в папке записей OBS."),
            w::T_HINT,
            true,
        );
        self.key_control(ui, p, state);
        self.automatic_events(ui, p, eng);
    }
    fn automatic_events(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine) {
        ui.separator();
        w::title(ui, p, crate::t("Автоматические повторы по событиям"), w::T_TEXT);
        w::wrap(
            ui,
            p,
            crate::t("Кнопка и горячая клавиша сохраняют повтор вручную. Здесь выбирается, что делать при событиях на твоём канале. По умолчанию действует режим Twitch."),
            w::T_HINT,
            true,
        );
        w::seg_fit(
            ui,
            p,
            "replay-method",
            &["Twitch", "Только OBS", "OBS, иначе Twitch"],
            &mut self.form.obs.mode,
        );
        if self.form.obs.mode != 0 {
            let login = &mut self.form.obs.login;
            ui.horizontal_wrapped(|ui| {
                w::label(ui, p, crate::t("Мой канал"), w::T_TEXT, false);
                egui::ComboBox::from_id_salt("my-channel")
                    .truncate()
                    .selected_text(if login.is_empty() {
                        crate::t("Выбери из отслеживаемых")
                    } else {
                        login.as_str()
                    })
                    .show_combo(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.fc_value(login, String::new(), crate::t("Без привязки"));
                        if let Ok(store) = eng.store.try_lock() {
                            for s in store.cfg.streamers.iter().filter(|s| s.watch) {
                                ui.fc_value(login, s.login.clone(), &s.login);
                            }
                        } else {
                            ui.label(crate::t("Обновляю список каналов…"));
                            ui.ctx().request_repaint_after(Duration::from_millis(150));
                        }
                    })
                    .response
                    .on_hover_text(if login.is_empty() {
                        crate::t("Выбери из отслеживаемых")
                    } else {
                        login.as_str()
                    });
            });
            for (i, key) in [
                crate::t("Голосовая команда"),
                crate::t("Всплеск в чате"),
                crate::t("Эмоциональная реакция"),
                crate::t("Команда зрителей"),
            ]
            .iter()
            .enumerate()
            {
                w::check(ui, p, &mut self.form.obs.signals[i], key);
            }
            let hint = if self.form.obs.login.is_empty() || !self.form.obs.signals.contains(&true) {
                crate::t("Выбери свой канал и события. Остальные события обрабатываются по обычным настройкам эфира.")
            } else if self.form.obs.mode == 1 {
                crate::t("Для выбранных событий клипы Twitch не создаются даже после отключения OBS. Чтобы вернуть обычный режим, выбери «Twitch» и сохрани настройки.")
            } else {
                crate::t("Если буфер недоступен, клип Twitch создаётся только при подключённом аккаунте и разрешении на создание клипов. При потере подтверждения повторно ничего не отправляем.")
            };
            w::wrap(ui, p, hint, w::T_HINT, true);
        }
    }
    fn key_control(&mut self, ui: &mut Ui, p: &Pal, state: &State) {
        let cfg = &mut self.form.obs;
        ui.horizontal_wrapped(|ui| {
            w::check(
                ui,
                p,
                &mut cfg.global,
                &crate::tf!("Сохранить {} с по горячей клавише", cfg.seconds),
            );
            if cfg.global {
                let key = if self.key_listening {
                    crate::t("Нажми сочетание…").into()
                } else {
                    shortcuts::label(cfg.key, cfg.modifiers)
                };
                if w::button(ui, p, &key, Kind::Soft).clicked() {
                    self.key_listening = true;
                }
                if self.key_listening && ui.is_enabled() {
                    ui.input_mut(|i| {
                        if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                            self.key_listening = false;
                            return;
                        }
                        if let Some((key, m)) = i.events.iter().find_map(|e| {
                            if let egui::Event::Key {
                                key,
                                physical_key,
                                pressed: true,
                                modifiers,
                                repeat: false,
                                ..
                            } = e
                            {
                                let m = modifiers.alt as u32
                                    + 2 * modifiers.ctrl as u32
                                    + 4 * modifiers.shift as u32;
                                if m > 0 {
                                    return shortcuts::vk(physical_key.unwrap_or(*key))
                                        .map(|k| (k, m));
                                }
                            }
                            None
                        }) {
                            cfg.key = key;
                            cfg.modifiers = m;
                            self.key_listening = false;
                        }
                    });
                }
            }
        });
        if !cfg.global && ui.is_enabled() {
            self.key_listening = false;
        }
        if self.key_listening {
            w::wrap(
                ui,
                p,
                crate::t("Ctrl, Alt или Shift вместе с буквой, цифрой или F-клавишей. Esc отменяет выбор."),
                w::T_HINT,
                true,
            );
        }
        if cfg.global && !state.hotkey.is_empty() {
            w::wrap(ui, p, &state.hotkey, w::T_HINT, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> (Panel, Engine, mpsc::Receiver<Replay>) {
        let eng = Engine::new(
            Arc::new(Mutex::new(store::Store {
                cfg: Default::default(),
                clips: vec![],
            })),
            crossbeam_channel::unbounded().0,
        );
        let scene = "Студия с длинным названием ".repeat(5);
        let camera = "Камера_очень_длинное_имя_".repeat(6);
        let mut state = State::default();
        state.obs.connected = true;
        state.obs.replay = true;
        state.obs.scene = scene.clone();
        state.obs.canvas = [1920., 1080.];
        state.obs.scenes = Arc::new(vec![(
            scene,
            vec![scenes::Source {
                name: camera.clone(),
                enabled: true,
                rect: Some([0.75, 0.75, 1., 1.]),
            }],
        )]);
        let v = Vault {
            obs: Obs {
                enabled: true,
                global: true,
                mode: 1,
                login: "my_channel".into(),
                seconds: 41,
                signals: [true; 4],
                source: camera,
                password: "dummy-qa-secret".into(),
                ..Default::default()
            },
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let r = Arc::new(Runtime {
            config: v.clone(),
            stop: Default::default(),
            saving: Default::default(),
            state: Mutex::new(state),
            replay: tx,
        });
        // Build only the view. Do not start a worker, register a real shortcut
        // or read a connection file when exercising the drawing code.
        let panel = Panel {
            runtime: Some(r),
            saved: v.clone(),
            form: v,
            error: String::new(),
            locked: false,
            selected_scene: String::new(),
            allow_reset: false,
            key_listening: false,
            custom_length: true,
            vault_job: None,
            imports: Default::default(),
        };
        (panel, eng, rx)
    }

    #[test]
    fn obs_steps_and_replay_guard_cover_the_whole_form() {
        let (mut panel, eng, rx) = fixture();
        let mut s = obs::State::default();
        panel.saved.obs.enabled = false;
        assert_eq!(panel.step(&s), Step::Connect);
        panel.saved.obs.enabled = true;
        assert_eq!(panel.step(&s), Step::Retry);
        s.connected = true;
        assert_eq!(panel.step(&s), Step::Buffer);
        s.buffer_available = true;
        assert_eq!(panel.step(&s), Step::Start);
        s.replay = true;
        s.paused = true;
        assert_eq!(panel.step(&s), Step::Paused);
        s.paused = false;
        assert_eq!(panel.step(&s), Step::Ready);
        s.changing = true;
        assert_eq!(panel.step(&s), Step::Switching);
        s.changing = false;
        for edit in 0..5 {
            match edit {
                0 => panel.form.obs.port += 1,
                1 => panel.form.obs.password.push('x'),
                2 => panel.form.obs.login.push('x'),
                3 => panel.form.obs.signals[2] = false,
                _ => panel.form.obs.global = false,
            }
            assert_eq!(panel.step(&s), Step::SaveSettings);
            panel.perform(Action::Replay, &eng);
            assert!(rx.try_recv().is_err());
            assert!(panel.error.contains("сохрани настройки"));
            panel.form = panel.saved.clone();
        }
        panel.perform(Action::Replay, &eng);
        let pending = rx.try_recv().expect("one manual replay");
        assert_eq!(panel.step(&s), Step::Saving);
        for action in [
            Action::Start,
            Action::Disconnect,
            Action::Forget,
            Action::Connect,
            Action::Apply,
            Action::Replay,
        ] {
            panel.perform(action, &eng);
            assert!(panel.form.obs == panel.saved.obs);
            assert!(panel.vault_job.is_none() && panel.saving_replay());
            assert!(rx.try_recv().is_err());
        }
        drop(pending);
        assert_eq!(panel.step(&s), Step::Ready);
    }

    #[test]
    fn obs_panel_fits_narrow_and_glass_views_with_long_source_names() {
        let (mut panel, eng, _rx) = fixture();
        for (theme, width) in [("glass_light", 360.), ("glass_dark", 560.), ("dark", 890.)] {
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let p = w::palette(theme);
            w::apply_style(&ctx, &p);
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 1800.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    panel.controls(ui, &p, &eng);
                    assert!(
                        ui.min_rect().left() >= -1. && ui.min_rect().right() <= width + 1.,
                        "{theme} {width} {:?}",
                        ui.min_rect()
                    );
                },
            );
            out.textures_delta.clear();
            for item in out.shapes {
                if let egui::Shape::Text(text) = item.shape {
                    assert!(!text.galley.text().contains("dummy-qa-secret"));
                }
            }
        }
        assert_eq!(panel.form.obs.seconds, 41);
        assert!(panel.form.obs == panel.saved.obs);
    }
}
