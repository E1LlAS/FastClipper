use super::*;
use crate::live::Settings;

pub(super) fn controls(ui: &mut Ui, p: &Pal, live: &mut Settings) {
    let label_width = (ui.available_width() * 0.39).min(w::FORM_LABEL);
    let label_tip = |ui: &mut Ui, title: &str, tip: &str| {
        ui.horizontal(|ui| {
            let space = ui.spacing().item_spacing.x;
            w::form_label(ui, p, title, label_width - 18. - space, false);
            w::help(ui, p, tip);
        });
    };
    let row = |ui: &mut Ui, label: &str, pre: &mut u32, post: &mut u32| {
        label_tip(
            ui,
            label,
            if label == "По команде" {
                "Отсчёт идёт от начала распознанной команды. Например, при 40 с до и 10 с после команды на 02:00 в клип попадёт отрезок с 01:20 до 02:10."
            } else {
                "Сколько секунд сохранить до и после всплеска в чате или звуке."
            },
        );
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
            label_tip(ui,"Сигналы","Реакция чата — резкий рост числа сообщений. Громкость — скачок звука по сравнению с обычным уровнем эфира. Достаточно одного сигнала. Ссылки не учитываются. Серия сообщений одного зрителя считается один раз до паузы в 10 секунд.");
            ui.horizontal_wrapped(|ui| {
                w::check(ui, p, &mut live.use_chat, "Реакция чата");
                w::check(ui, p, &mut live.use_audio, "Громкость");
            });
            ui.end_row();
            if live.use_chat || live.use_audio {
                label_tip(ui,"Чувствительность","Чем выше, тем чаще находятся моменты. На 1 нужен всплеск чата в 4 раза или звука на 16 дБ, на 5 — в 1,9 раза или на 8 дБ. На голосовые команды не влияет.");
                w::slider_u32(ui, &mut live.sensitivity, 1, 5, "");
                ui.end_row();
                label_tip(ui,"Минимальная оценка","После всплеска Фастик оценивает реакцию чата и громкость. При пороге 45 момент с 44 баллами пропускается. 0 отключает фильтр. Голосовые команды проходят при любой оценке.");
                w::slider_u32(ui, &mut live.min_score, 0, 90, "");
                ui.end_row();
            }
            label_tip(ui,"Голосовая команда","Если стример или гость скажет «Клип!» или «Клипаните!», Фастик сохранит момент даже без всплеска громкости и реакции чата. Просьбу «Дайте клип» он пропустит. Команда работает только в звуке трансляции. Сообщения в чате её не запускают.");
            w::check(ui, p, &mut live.command, "Сохранять по голосу в эфире");
            ui.end_row();
            if live.command {
                row(
                    ui,
                    "По команде",
                    &mut live.command_pre,
                    &mut live.command_post,
                );
                label_tip(ui,"Модель речи","Быстро — Parakeet. Точнее — Whisper large-v3-turbo для русской речи. При нескольких эфирах возможна задержка.");
                let mut model = live.accurate as usize;
                w::seg(ui, p, "voice_model", &["Быстро", "Точнее"], &mut model);
                live.accurate = model == 1;
                ui.end_row();
            }
        });
    if live.command {
        let (name, _, mb, _) = crate::subs::MODELS[live.accurate as usize];
        let download = if crate::subs::have_model(name) {
            "уже скачана".into()
        } else {
            format!("скачается один раз (≈ {mb} МБ)")
        };
        w::wrap(
            ui,
            p,
            if live.accurate {
                "На слабом или загруженном процессоре «Точнее» может распознать команду слишком поздно. Фастик не успеет сохранить клип. Для нескольких эфиров лучше выбрать «Быстро»."
            } else {
                "На слабом процессоре даже «Быстро» может не успеть распознать команду и сохранить клип. Если есть задержка, сократи число одновременных эфиров."
            },
            w::T_HINT,
            false,
        );
        w::wrap(
            ui,
            p,
            format!(
                "Модель «{name}» {download}. Фастик распознаёт речь на этом компьютере."
            ),
            w::T_HINT,
            true,
        );
        w::wrap(
            ui,
            p,
            "Фастик слушает эфир и реагирует на «Клип!», «Клипаните!» и «Сохрани момент». Минимальная оценка не учитывается. Следующие 20 секунд Фастик пропускает голосовые команды на этом канале.",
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

mod platforms;
mod picker;
pub(super) use picker::Picker;

const SITES: [&str; 3] = ["Twitch", "Kick", "YouTube"];

pub(super) fn explicit_site(text: &str) -> bool {
    let text = text.trim();
    text.contains('/') || text.starts_with("yt:") || text.ends_with("@kick")
}

pub(super) fn choose_site(ui: &mut Ui, p: &Pal, id: &str, text: &str, selected: &mut usize) {
    if text.trim().is_empty() || explicit_site(text) {
        *selected = SITES.len();
        return;
    }
    ui.push_id(id, |ui| {
        if let Some(i) = picker::buttons(ui, p, &[*selected], &[], &[None;3]) {
            *selected = i;
        }
    });
}

pub(super) fn channel(text: &str, selected: usize) -> Result<String, &'static str> {
    if explicit_site(text) {
        return twitch::parse_login(text).ok_or("Проверь ссылку на канал или эфир.");
    }
    if text.trim().is_empty() {
        return Err("Введи ник или вставь ссылку на канал.");
    }
    let site = SITES.get(selected).ok_or("Выбери площадку под ником.")?;
    platforms::parse(site, text).ok_or("Проверь ник на выбранной площадке.")
}

#[test]
fn nick_needs_a_site() {
    assert!(channel("prostomaluy", 3).is_err());
    assert_eq!(channel("prostomaluy", 0).unwrap(), "prostomaluy");
    assert_eq!(channel("prostomaluy", 1).unwrap(), "prostomaluy@kick");
    assert_eq!(channel("@Prostomaluy", 2).unwrap(), "yt:@Prostomaluy");
    assert!(channel("x-y", 0).is_err());
}

#[test]
fn links_override_selection() {
    assert_eq!(channel("https://kick.com/abc", 0).unwrap(), "abc@kick");
    assert_eq!(channel("twitch.tv/abc", 1).unwrap(), "abc");
    assert_eq!(channel("youtube.com/@Example", 3).unwrap(), "yt:@Example");
    assert_eq!(channel("youtu.be/abcdefghijk", 0).unwrap(), "yt:abcdefghijk");
}

// Регистр @ника YouTube не различает, но ID видео и канала регистрозависимы.
fn login_key(login: &str) -> String {
    if login.starts_with("yt:@") {
        login.to_lowercase()
    } else {
        login.to_owned()
    }
}

pub(super) fn same_login(a: &str, b: &str) -> bool {
    a == b || (a.starts_with("yt:@") && b.starts_with("yt:@") && login_key(a) == login_key(b))
}
pub(super) struct Dialog {
    platforms: platforms::Links,
    channels: Vec<Streamer>,
    editing: bool,
    original: String,
    confirm_only: bool,
    shared: bool,
    inherit: bool,
    live: Settings,
}

impl Dialog {
    fn new(channels: Vec<Streamer>, editing: bool, cfg: &store::Config) -> Self {
        let local = channels[0].live.as_ref();
        Self {
            original: channels[0].login.clone(),
            confirm_only: false,
            platforms: platforms::Links::new(&channels[0], cfg),
            shared: cfg.shared_live,
            inherit: local.is_none(),
            live: local.unwrap_or(&cfg.live).clone(),
            editing,
            channels,
        }
    }

    fn apply(mut self, cfg: &mut store::Config) -> usize {
        let owner = self.channels[0].login.clone();
        if self.original != owner {
            let mut staged = cfg.clone();
            if self.editing {
                let Some(old) = staged.streamers.iter().find(|r| r.login == self.original) else { return 0; };
                if old.linked_to.is_some() { return 0; }
                staged.shared_live = self.shared;
                for r in &mut staged.streamers {
                    if r.linked_to.as_ref() == Some(&self.original) { r.linked_to = None; }
                }
            }
            if !platforms::Links::available(&owner, &owner, &staged.streamers) { return 0; }
            if let Some(saved) = staged.streamers.iter().find(|r| r.login == owner) {
                if !self.editing && self.inherit {
                    self.inherit = saved.live.is_none();
                    self.live = saved.live.clone().unwrap_or_else(|| staged.live.clone());
                }
                self.editing = true;
            } else {
                self.editing = false;
            }
            self.channels[0].linked_to = None;
            self.original = owner;
            let count = self.apply(&mut staged);
            if count > 0 { *cfg = staged; }
            return count;
        }
        if self.channels.len() == 1 && !self.platforms.valid(&owner, cfg) {
            return 0;
        }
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
            self.platforms.save(&owner, cfg);
            cfg.shared_live = self.shared;
            return 1;
        }
        let single = self.channels.len() == 1;
        let count = cfg.streamers.len();
        for mut s in self.channels {
            if cfg
                .streamers
                .iter()
                .any(|existing| same_login(&existing.login, &s.login))
            {
                continue;
            }
            s.live = local.clone();
            cfg.streamers.push(s);
        }
        let added = cfg.streamers.len() - count;
        if single && added == 1 {
            self.platforms.save(&owner, cfg);
        }
        added
    }
}

fn recording_channel(owner: &str, channels: &[Streamer]) -> String {
    channels
        .iter()
        .filter(|s| !crate::youtube_live::is(&s.login))
        .min_by_key(|s| {
            if s.login == owner {
                0
            } else if s.linked_to.as_deref() == Some(owner) {
                1
            } else {
                2
            }
        })
        .map(|s| s.login.clone())
        .unwrap_or_default()
}

impl App {
    pub(super) fn queue_streamers(&mut self, mut channels: Vec<Streamer>, batch: bool) {
        let mut have: HashSet<_> =
            self.cfg(|c| c.streamers.iter().map(|s| login_key(&s.login)).collect());
        have.extend(
            self.live_dialogs
                .iter()
                .flat_map(|d| d.channels.iter().map(|s| login_key(&s.login))),
        );
        channels.retain(|s| have.insert(login_key(&s.login)));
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
        self.eng.sync_watchers();
        if self.vod_login.is_empty() {
            self.vod_login = self.cfg(|c| recording_channel(&name, &c.streamers));
        }
        let name = crate::kick::show(&name);
        if editing {
            self.say_ok(format!("Настройки эфира для {name} сохранены."));
        } else {
            self.add_text.clear();
            self.picker = Default::default();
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
        let s = d.channels[0].clone();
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
                if s.name.is_empty() { crate::kick::slug(&s.login) } else { &s.name }
            )
        };
        let common = self.cfg(|c| c.live.clone());
        let (mut apply, mut cancel) = (false, false);
        let modal=egui::Modal::new(Id::unique(("live_profile",d.original.clone()))).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(),|ui|{
            let area=ui.ctx().content_rect().size();
            ui.set_width((area.x-64.).clamp(280.,560.));
            ui.add(egui::Label::new(egui::RichText::new(&title).font(w::fb(w::T_TITLE)).color(p.text)).truncate()).on_hover_text(&title);
            ui.add_space(w::GAP_S);
            egui::ScrollArea::vertical().max_height((area.y-174.).max(105.)).auto_shrink([false,true]).show(ui,|ui|{
                ui.set_width((ui.available_width()-12.).max(240.));
                if d.channels.len()==1 {
                    let mut all = self.cfg(|c|c.streamers.clone());
                    if d.editing && d.original != s.login {
                        for row in &mut all {
                            if row.linked_to.as_ref() == Some(&d.original) { row.linked_to = None; }
                        }
                    }
                    d.platforms.show(ui,p,&mut d.channels[0],&all);
                    if !d.editing && s.login != d.channels[0].login {
                        if let Some(saved) = all.iter().find(|r| r.login == d.channels[0].login) {
                            d.inherit = saved.live.is_none();
                            d.live = saved.live.clone().unwrap_or_else(|| common.clone());
                            d.editing = true;
                            d.original = saved.login.clone();
                        }
                    }
                    ui.separator();
                }
                if d.channels.len()>1 {
                    w::wrap(ui,p,"Один набор для выбранных каналов. Позже каждый можно изменить отдельно.",w::T_HINT,true);
                }
                if d.confirm_only { return; }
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
                let action = if d.editing { "Сохранить".to_string() }
                    else if d.platforms.errors.iter().any(Option::is_some) { format!("Добавить найденные ({})", 1+d.platforms.rows.len()) }
                    else { "Добавить".to_string() };
                ui.add_enabled_ui(d.channels.len()>1 || d.platforms.ready(),|ui| { apply=w::button(ui,p,&action,Kind::Accent).clicked(); });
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
                    assert!(
                        ui.min_rect().right() <= width + 1.,
                        "{width}: {:?}",
                        ui.min_rect()
                    );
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

mod removal;
