use super::*;
use crate::live::Settings;

pub(super) fn controls(ui: &mut Ui, p: &Pal, live: &mut Settings) {
    let label_width = (ui.available_width() * 0.39).min(w::FORM_LABEL);
    let row = |ui: &mut Ui, label: &str, pre: &mut u32, post: &mut u32| {
        w::form_label(ui, p, label, label_width, false);
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "До", w::T_TEXT, false);
            ui.add(egui::DragValue::new(pre).range(3..=120).suffix(" с"));
            w::label(ui, p, "После", w::T_TEXT, false);
            ui.add(egui::DragValue::new(post).range(1..=60).suffix(" с"));
            w::label(ui, p, format!("Всего {} с", *pre + *post), w::T_HINT, true);
        });
        ui.end_row();
    };
    egui::Grid::new("liveopts")
        .num_columns(2)
        .spacing([w::GAP_L, w::GAP_S])
        .show(ui, |ui| {
            row(ui, "Обычный момент", &mut live.pre, &mut live.post);
            w::form_label(ui, p, "Сигналы", label_width, false);
            ui.horizontal_wrapped(|ui| {
                w::check(ui, p, &mut live.use_chat, "Реакция чата");
                w::check(ui, p, &mut live.use_audio, "Громкость");
            });
            ui.end_row();
            if live.use_chat || live.use_audio {
                w::form_label(ui, p, "Чувствительность", label_width, false);
                w::slider_u32(ui, &mut live.sensitivity, 1, 5, "");
                ui.end_row();
                w::form_label(ui, p, "Сохранять с оценкой от", label_width, false);
                w::slider_u32(ui, &mut live.min_score, 0, 90, "");
                ui.end_row();
            }
            w::form_label(ui, p, "Голосовая команда", label_width, false);
            w::check(ui, p, &mut live.command, "Сохранять по голосу в эфире");
            ui.end_row();
            if live.command {
                row(
                    ui,
                    "По команде",
                    &mut live.command_pre,
                    &mut live.command_post,
                );
            }
        });
    if live.command {
        w::wrap(
            ui,
            p,
            "«Клип», «делайте клип», «клипаните» и «сохрани момент» сработают даже при низкой оценке. Время считается от команды. Повторы за 20 секунд дают один клип.",
            w::T_HINT,
            true,
        );
        w::wrap(
            ui,
            p,
            "Речь из трансляции распознаётся на компьютере. Слышны и голоса гостей. Модель «Быстро» (≈ 670 МБ) скачается один раз.",
            w::T_HINT,
            true,
        );
    }
    if !(live.use_chat || live.use_audio || live.command) {
        w::wrap(
            ui,
            p,
            "Все сигналы выключены. Выбери хотя бы один, чтобы получать клипы.",
            w::T_HINT,
            true,
        );
    }
    w::wrap(
        ui,
        p,
        "На Twitch клип длится до 60 секунд. Полный выбранный отрезок сохраняется на компьютере. Моменты YouTube и Kick сохраняются локально.",
        w::T_HINT,
        true,
    );
}

pub(super) struct Dialog {
    channels: Vec<Streamer>,
    editing: bool,
    shared: bool,
    inherit: bool,
    live: Settings,
}

impl Dialog {
    fn new(channels: Vec<Streamer>, editing: bool, cfg: &store::Config) -> Self {
        let local = channels[0].live.as_ref();
        Self {
            shared: cfg.shared_live,
            inherit: local.is_none(),
            live: local.unwrap_or(&cfg.live).clone(),
            editing,
            channels,
        }
    }

    fn apply(mut self, cfg: &mut store::Config) -> usize {
        self.live.normalize();
        let local = (!self.inherit).then_some(self.live);
        if self.editing {
            let Some(s) = cfg
                .streamers
                .iter_mut()
                .find(|s| s.login == self.channels[0].login)
            else {
                return 0;
            };
            if !self.shared {
                s.live = local;
            }
            cfg.shared_live = self.shared;
            return 1;
        }
        let count = cfg.streamers.len();
        for mut s in self.channels {
            if cfg
                .streamers
                .iter()
                .any(|existing| existing.login == s.login)
            {
                continue;
            }
            s.live = local.clone();
            cfg.streamers.push(s);
        }
        cfg.streamers.len() - count
    }
}

impl App {
    pub(super) fn queue_streamers(&mut self, mut channels: Vec<Streamer>, batch: bool) {
        let mut have: HashSet<_> =
            self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
        have.extend(
            self.live_dialogs
                .iter()
                .flat_map(|d| d.channels.iter().map(|s| s.login.clone())),
        );
        channels.retain(|s| have.insert(s.login.clone()));
        if channels.is_empty() {
            self.say_hint(if batch {
                "Нет новых стримеров в эфире."
            } else {
                "Этот канал уже в списке или ожидает добавления."
            });
            return;
        }
        let d = self.cfg(|c| Dialog::new(channels, false, c));
        if d.shared {
            self.save_live(d)
        } else {
            self.live_dialogs.push_back(d)
        }
    }

    pub(super) fn edit_live(&mut self, s: Streamer) {
        let d = self.cfg(|c| Dialog::new(vec![s], true, c));
        self.live_dialogs.push_back(d);
    }

    fn save_live(&mut self, d: Dialog) {
        let editing = d.editing;
        let name = d.channels[0].login.clone();
        let mut count = 0;
        self.set_cfg(|c| count = d.apply(c));
        if count == 0 {
            self.say_hint("Список стримеров уже изменился.");
            return;
        }
        if editing {
            self.say_ok(format!("Настройки эфира для {name} сохранены."));
        } else {
            self.add_text.clear();
            self.eng.sync_watchers();
            if self.vod_login.is_empty() {
                self.vod_login = self.cfg(|c| {
                    c.streamers
                        .iter()
                        .rev()
                        .take(count)
                        .find(|s| !crate::youtube_live::is(&s.login))
                        .map(|s| s.login.clone())
                        .unwrap_or_default()
                });
            }
            if count == 1 {
                self.say_ok(format!("{name} добавлен. Слежу за эфиром."));
            } else {
                self.say_ok(format!("Добавлено стримеров в эфире: {count}."));
            }
        }
    }

    pub(super) fn live_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.live_dialogs.pop_front() else {
            return;
        };
        let s = &d.channels[0];
        let title = if d.channels.len() > 1 {
            format!("Добавить стримеров · {}", d.channels.len())
        } else {
            format!(
                "{} · {}",
                if d.editing {
                    "Настройки эфира"
                } else {
                    "Добавить стримера"
                },
                if s.name.is_empty() { &s.login } else { &s.name }
            )
        };
        let common = self.cfg(|c| c.live.clone());
        let (mut apply, mut cancel) = (false, false);
        let modal=egui::Modal::new(Id::unique(("live_profile",&s.login))).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(),|ui|{
            let area=ui.ctx().content_rect().size();
            ui.set_width((area.x-64.).clamp(280.,560.));
            ui.add(egui::Label::new(egui::RichText::new(&title).font(w::fb(w::T_TITLE)).color(p.text)).truncate()).on_hover_text(&title);
            ui.add_space(w::GAP_S);
            egui::ScrollArea::vertical().max_height((area.y-174.).max(105.)).auto_shrink([false,true]).show(ui,|ui|{
                ui.set_width((ui.available_width()-12.).max(240.));
                if d.channels.len()>1 {
                    w::wrap(ui,p,"Один набор для выбранных каналов. Позже каждый можно изменить отдельно.",w::T_HINT,true);
                }
                if self.cfg(|c|c.shared_live) {
                    w::check(ui,p,&mut d.shared,"Общие настройки эфира для всех стримеров");
                    w::wrap(ui,p,"Сними галочку, чтобы вернуть личные настройки всех каналов и настроить этот эфир.",w::T_HINT,true);
                }
                if d.shared {
                    let mut values=common.clone();
                    ui.add_enabled_ui(false,|ui| controls(ui,p,&mut values));
                } else {
                    if w::check(ui,p,&mut d.inherit,"Использовать общие настройки").changed() && d.inherit {
                        d.live=common.clone();
                    }
                    w::wrap(ui,p,if d.inherit {"Измени любой параметр, чтобы задать личные настройки."} else {"Эти параметры не зависят от изменений общих настроек."},w::T_HINT,true);
                    ui.add_space(w::GAP_S);
                    let before=d.live.clone();
                    controls(ui,p,&mut d.live);
                    if before!=d.live {d.inherit=false;}
                }
            });
            ui.add_space(w::GAP_S);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                apply=w::button(ui,p,if d.editing {"Сохранить"} else {"Добавить"},Kind::Accent).clicked();
                cancel=w::button(ui,p,"Отмена",Kind::Soft).clicked();
            });
        });
        if apply {
            self.save_live(d);
        } else if cancel || modal.should_close() {
            if !d.editing {
                if d.channels
                    .iter()
                    .any(|row| Some(&row.login) == self.collect_after.as_ref())
                {
                    self.collect_after = None;
                }
                self.say_hint("Добавление отменено.");
            }
        } else {
            self.live_dialogs.push_front(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{Pending, enqueue_command};

    #[test]
    fn live_controls_fit_modal_and_settings() {
        for (theme, width) in [("dark", 548.), ("light", 548.), ("dark", 760.)] {
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let palette = w::palette(theme);
            w::apply_style(&ctx, &palette);
            let mut opts = Settings::default();
            for command in [true, true, false] {
                opts.command = command;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 620.))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    controls(ui, &palette, &mut opts);
                    assert!(ui.min_rect().right() <= width + 1., "{width}: {:?}", ui.min_rect());
                });
                out.textures_delta.clear();
            }
        }
    }

    fn channel(login: &str) -> Streamer {
        Streamer {
            login: login.into(),
            watch: true,
            ..Default::default()
        }
    }

    #[test]
    fn legacy_channels_inherit_and_shared_preserves_overrides() {
        let mut cfg: store::Config = serde_json::from_str(
            r#"{"streamers":[{"login":"a","watch":false},{"login":"a@kick"}]}"#,
        )
        .unwrap();
        assert!(!cfg.shared_live);
        cfg.live.pre = 34;
        let mut d = Dialog::new(vec![cfg.streamers[0].clone()], true, &cfg);
        assert!(d.inherit);
        d.inherit = false;
        d.live.command = false;
        d.live.use_chat = false;
        assert_eq!(d.apply(&mut cfg), 1);
        assert!(!cfg.streamers[0].watch);
        cfg.live.pre = 20;
        cfg.shared_live = true;
        let mut cfg: store::Config =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(cfg.live_for("a"), &cfg.live);
        let add = Dialog::new(vec![channel("b")], false, &cfg);
        assert!(add.shared);
        add.apply(&mut cfg);
        cfg.shared_live = false;
        for login in ["b", "a@kick"] {
            assert_eq!(cfg.live_for(login), &cfg.live);
        }
        let opts = cfg.live_for("a");
        assert_eq!(opts.pre, 34);
        let mut pending = Vec::new();
        let mut last = 0.;
        assert!(!enqueue_command(
            &mut pending,
            &mut last,
            60.,
            "клип".into(),
            opts
        ));
        assert!(enqueue_command(
            &mut pending,
            &mut last,
            60.,
            "клип".into(),
            &cfg.live
        ));
        assert!(!opts.accepts(&pending[0]));
        assert!(!opts.accepts(&Pending::new(60., "чат", None, opts)));
        assert!(opts.accepts(&Pending::new(60., "звук", None, opts)));
    }

    #[test]
    fn batch_has_independent_timing_and_reset() {
        let mut cfg = store::Config::default();
        let mut d = Dialog::new(vec![channel("a"), channel("b"), channel("a")], false, &cfg);
        d.inherit = false;
        d.live.command_pre = 72;
        d.live.command_post = 17;
        d.live.pre = 5;
        d.live.post = 99;
        assert_eq!(d.apply(&mut cfg), 2);
        let mut reset = Dialog::new(vec![cfg.streamers[0].clone()], true, &cfg);
        reset.inherit = true;
        assert_eq!(reset.apply(&mut cfg), 1);
        assert_eq!(cfg.live_for("a"), &cfg.live);
        let opts = cfg.live_for("b");
        assert_eq!(opts.window(false), (5, 60));
        let m = Pending::new(70., "по голосу", Some("клип".into()), opts);
        assert_eq!((m.pre, m.post, m.due), (72, 17, 87.));
        let stale = Dialog::new(vec![cfg.streamers.pop().unwrap()], true, &cfg);
        assert_eq!(stale.apply(&mut cfg), 0);
        assert_eq!(cfg.streamers.len(), 1);
    }
}
