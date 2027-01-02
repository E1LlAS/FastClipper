use super::*;
use crate::live::Settings;

pub(super) fn label_width(ui: &Ui) -> f32 {
    (ui.available_width() * 0.39).min(w::FORM_LABEL)
}

fn speech_model_hint(name: &str, mb: u32, installed: bool) -> String {
    let download = if installed {
        crate::t("уже установлена").into()
    } else {
        crate::tf!("не установлена. Нажми на название модели, чтобы установить её (≈ {mb} МБ)")
    };
    crate::tf!("Модель «{name}» {download}. Фастик распознаёт речь на этом компьютере.")
}

pub(super) fn controls(ui: &mut Ui, p: &Pal, live: &mut Settings) {
    let label_width = label_width(ui);
    // Match the speech comparison target so its question mark and every
    // ordinary tooltip share an axis, even with voice commands disabled.
    let label_tip = |ui: &mut Ui, title: &str, tip: &str| {
        ui.horizontal(|ui| {
            let space = ui.spacing().item_spacing.x;
            w::form_label(ui, p, title, label_width - 22. - space, false);
            let (r, resp) = ui.allocate_exact_size(vec2(22., 24.), egui::Sense::hover());
            w::help_at(ui, p, r.center(), resp.id, resp.hovered());
            resp.on_hover_text(crate::t(tip));
        });
    };
    let row = |ui: &mut Ui, label: &str, pre: &mut u32, post: &mut u32| {
        label_tip(
            ui,
            label,
            if label == "По команде" {
                crate::t("Отсчёт идёт от начала распознанной команды. Например, при 40 с до и 10 с после команды на 02:00 в клип попадёт отрезок с 01:20 до 02:10.")
            } else {
                crate::t("Сколько секунд сохранить до и после всплеска в чате или звуке.")
            },
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.x = 58.;
            w::label(ui, p, crate::t("До"), w::T_TEXT, false);
            crate::w::number(ui,egui::DragValue::new(pre).range(3..=120).suffix(crate::t(" с")));
            w::label(ui, p, crate::t("После"), w::T_TEXT, false);
            crate::w::number(ui,egui::DragValue::new(post).range(1..=60).suffix(crate::t(" с")));
            w::label(ui, p, crate::tf!("Всего {} с", *pre + *post), w::T_HINT, true);
        });
        ui.end_row();
    };
    egui::Grid::new("liveopts")
        .num_columns(2)
        .spacing([w::GAP_L, w::GAP_S])
        .show(ui, |ui| {
            row(ui, crate::t("Обычный момент"), &mut live.pre, &mut live.post);
            label_tip(ui,crate::t("Сигналы"),crate::t("Реакция чата — резкий рост числа сообщений. Громкость — скачок звука по сравнению с обычным уровнем эфира. Достаточно одного сигнала. Ссылки не учитываются. Серия сообщений одного зрителя считается один раз до паузы в 10 секунд."));
            ui.horizontal_wrapped(|ui| {
                w::check(ui, p, &mut live.use_chat, "Реакция чата");
                w::check(ui, p, &mut live.use_audio, "Громкость");
            });
            ui.end_row();
            if live.use_chat || live.use_audio {
                label_tip(ui,crate::t("Чувствительность"),crate::t("Чем выше, тем чаще находятся моменты. На 1 нужен всплеск чата в 4 раза или звука на 16 дБ, на 5 — в 1,9 раза или на 8 дБ. На голосовые команды не влияет."));
                w::slider_u32(ui, &mut live.sensitivity, 1, 5, "");
                ui.end_row();
                label_tip(ui,crate::t("Минимальная оценка"),crate::t("После всплеска Фастик оценивает реакцию чата и громкость. При пороге 45 момент с 44 баллами пропускается. 0 отключает фильтр. Голосовые команды проходят при любой оценке."));
                w::slider_u32(ui, &mut live.min_score, 0, 90, "");
                ui.end_row();
            }
            label_tip(ui,crate::t("Голосовая команда"),crate::t("Если стример или гость скажет «Клип!» или «Клипаните!», Фастик сохранит момент даже без всплеска громкости и реакции чата. Просьбу «Дайте клип» он пропустит. После команды следующие 20 секунд новые команды на этом канале пропускаются. Команда работает только в звуке трансляции. Сообщения в чате её не запускают."));
            w::check(ui, p, &mut live.command, "Сохранять по голосу в эфире");
            ui.end_row();
            if live.command {
                row(
                    ui,
                    "По команде",
                    &mut live.command_pre,
                    &mut live.command_post,
                );
                ui.horizontal(|ui| {
                    let space = ui.spacing().item_spacing.x;
                    w::form_label(ui, p, "Модель речи", label_width - 22. - space, false);
                    w::speech_help(ui, p);
                });
                let mut model = live.accurate as usize;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    w::speech_choices(ui, p, "voice_model", &mut model);
                });
                live.accurate = model == 1;
                ui.end_row();
            }
        });
    if live.command {
        let (name, _, mb, _) = crate::subs::MODELS[live.accurate as usize];
        let installed = w::speech_ready(ui, name);
        w::wrap(
            ui,
            p,
            if live.accurate {
                crate::t("Whisper может распознавать команды с задержкой. Для нескольких эфиров выбери TinyASR.")
            } else {
                crate::t("Если команды срабатывают с задержкой, сократи число одновременных эфиров.")
            },
            w::T_HINT,
            false,
        );
        w::wrap(ui, p, speech_model_hint(name, mb, installed), w::T_HINT, true);
        w::wrap(
            ui,
            p,
            crate::t("«Клип!», «Клипаните!» и «Сохрани момент» сработают даже при низкой оценке."),
            w::T_HINT,
            true,
        );
    }
    live.viewer.controls(ui,p);
    live.weights.controls(ui,p);
    if !(live.use_chat || live.use_audio || live.command || live.viewer.enabled) {
        w::wrap(
            ui,
            p,
            crate::t("Все сигналы выключены. Выбери хотя бы один, чтобы получать клипы."),
            w::T_HINT,
            true,
        );
    }
    w::wrap(
        ui,
        p,
        crate::t("На Twitch клип длится до 60 секунд. Полный выбранный отрезок сохраняется на компьютере. Моменты YouTube и Kick сохраняются локально."),
        w::T_HINT,
        true,
    );
}

mod platforms;
mod picker;
pub(super) use picker::Picker;

const SITES: [&str; 3] = ["Twitch", "Kick", "YouTube"];

// Keep persisted indices stable. Site 2 and sort mode 9 are still valid
// metadata when reopening this profile in the standard build.
fn visible_sites() -> &'static [&'static str] {
    if cfg!(fc_creator) { &SITES[..2] } else { &SITES }
}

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
    if crate::channel_filter::blocked(text) { return Err(crate::channel_filter::message()); }
    let login = parse_channel(text, selected)?;
    if crate::channel_filter::blocked(&login) { return Err(crate::channel_filter::message()); }
    Ok(login)
}

fn parse_channel(text: &str, selected: usize) -> Result<String, &'static str> {
    if explicit_site(text) {
        return twitch::parse_login(text).ok_or(crate::t("Проверь ссылку на канал или эфир."));
    }
    if text.trim().is_empty() {
        return Err(crate::t("Введи ник или вставь ссылку на канал."));
    }
    let site = visible_sites().get(selected).ok_or(crate::t("Выбери площадку под ником."))?;
    platforms::parse(site, text).ok_or(crate::t("Проверь ник на выбранной площадке."))
}

#[test]
fn nick_needs_a_site() {
    assert!(channel("prostomaluy", 3).is_err());
    assert_eq!(channel("prostomaluy", 0).unwrap(), "prostomaluy");
    assert_eq!(channel("prostomaluy", 1).unwrap(), "prostomaluy@kick");
    if cfg!(fc_creator) {
        assert!(channel("@Prostomaluy", 2).is_err());
    } else {
        assert_eq!(channel("@Prostomaluy", 2).unwrap(), "yt:@Prostomaluy");
    }
    assert!(channel("x-y", 0).is_err());
}

#[test]
fn links_override_selection() {
    assert_eq!(channel("https://kick.com/abc", 0).unwrap(), "abc@kick");
    assert_eq!(channel("twitch.tv/abc", 1).unwrap(), "abc");
    if cfg!(fc_creator) {
        assert!(channel("youtube.com/@Example", 3).is_err());
        assert!(channel("youtu.be/abcdefghijk", 0).is_err());
    } else {
        assert_eq!(channel("youtube.com/@Example", 3).unwrap(), "yt:@Example");
        assert_eq!(channel("youtu.be/abcdefghijk", 0).unwrap(), "yt:abcdefghijk");
    }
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
    // A link has a confirmation screen of its own. It must not clear
    // unrelated channel names currently entered in the sidebar.
    from_link: bool,
    picker_watch: Option<bool>,
    shared: bool,
    inherit: bool,
    live: Settings,
}

impl Dialog {
    // A visible child of a hidden channel continues using its original
    // group's settings. Editing it must not detach the group or change IDs.
    fn settings_owner<'a>(row: &'a Streamer, cfg: &'a store::Config) -> &'a Streamer {
        row.linked_to.as_ref().filter(|id| !crate::youtube_live::can_watch(id))
            .and_then(|id| cfg.streamers.iter().find(|r| r.login == *id))
            .unwrap_or(row)
    }

    fn new(channels: Vec<Streamer>, editing: bool, cfg: &store::Config) -> Self {
        let local = Self::settings_owner(&channels[0], cfg).live.as_ref();
        Self {
            original: channels[0].login.clone(),
            confirm_only: false,
            from_link: false,
            picker_watch: None,
            platforms: platforms::Links::new(&channels[0], cfg),
            shared: cfg.shared_live,
            inherit: local.is_none(),
            live: local.unwrap_or(&cfg.live).clone(),
            editing,
            channels,
        }
    }

    fn from_link(channels: Vec<Streamer>, cfg: &store::Config) -> Self {
        let mut d = Self::new(channels, false, cfg);
        d.from_link = true;
        d.picker_watch = Some(d.channels[0].watch);
        d.confirm_only = d.shared;
        d
    }

    fn apply(mut self, cfg: &mut store::Config) -> usize {
        if self.channels.iter().any(|s| crate::channel_filter::blocked(&s.login)) { return 0; }
        // A retry or an extra platform added in the confirmation dialog must
        // follow the original choice. Existing platforms keep their own switch.
        if let Some(watch) = self.picker_watch {
            for row in self.channels.iter_mut().chain(&mut self.platforms.rows) {
                if !cfg.streamers.iter().any(|saved| same_login(&saved.login, &row.login)) {
                    row.watch = watch;
                }
            }
        }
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
            let profile = Self::settings_owner(&self.channels[0], cfg).login.clone();
            let Some(s) = cfg
                .streamers
                .iter_mut()
                .find(|s| s.login == profile)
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
        .filter(|s| crate::twitch::has_catalog(&s.login))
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
                .flat_map(|d| d.channels.iter().chain(&d.platforms.rows).map(|s| login_key(&s.login))),
        );
        channels.retain(|s| crate::youtube_live::can_watch(&s.login) && have.insert(login_key(&s.login)));
        if channels.is_empty() {
            self.say_hint(if batch {
                crate::t("Нет новых стримеров в эфире.")
            } else {
                crate::t("Этот канал уже в списке или ожидает добавления.")
            });
            return;
        }
        let d = self.cfg(|c| {
            if batch { Dialog::new(channels, false, c) } else { Dialog::from_link(channels, c) }
        });
        if batch && d.shared {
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
        let picker_watch = d.picker_watch;
        let clear_picker = picker_watch.is_some() && !d.from_link;
        let watch = picker_watch.unwrap_or(d.channels[0].watch);
        let name = d.channels[0].login.clone();
        let mut count = 0;
        self.set_cfg(|c| count = d.apply(c));
        if count == 0 {
            self.say_hint(crate::t("Список стримеров уже изменился."));
            return;
        }
        self.eng.sync_watchers();
        if self.vod_login.is_empty() {
            self.vod_login = self.cfg(|c| recording_channel(&name, &c.streamers));
        }
        let name = crate::kick::show(&name);
        if clear_picker {
            self.add_text.clear();
            self.picker = Default::default();
        }
        if editing {
            self.say_ok(crate::tf!("Настройки эфира для {name} сохранены."));
        } else {
            if count == 1 {
                self.say_ok(if watch {
                    crate::tf!("Канал {name} добавлен. Автоклипы включены.")
                } else {
                    crate::tf!("Канал {name} добавлен. Автоклипы выключены.")
                });
            } else {
                self.say_ok(crate::tf!("Добавлено стримеров в эфире: {count}."));
            }
        }
    }

    pub(super) fn live_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.live_dialogs.pop_front() else {
            return;
        };
        let s = d.channels[0].clone();
        let title = if d.channels.len() > 1 {
            crate::tf!("Добавить стримеров · {}", d.channels.len())
        } else {
            format!(
                "{} · {}",
                if d.editing {
                    crate::t("Настройки эфира")
                } else {
                    crate::t("Добавить стримера")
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
            w::modal_scroll((area.y-174.).max(105.)).auto_shrink([false,true]).show(ui,|ui|{
                ui.set_width((ui.available_width()-12.).max(240.));
                if d.channels.len()==1 {
                    let mut all = self.cfg(|c|c.streamers.clone());
                    if d.editing && d.original != s.login {
                        for row in &mut all {
                            if row.linked_to.as_ref() == Some(&d.original) { row.linked_to = None; }
                        }
                    }
                    d.platforms.show(ui,p,&mut d.channels[0],&all);
                    if !d.editing && s.login != d.channels[0].login
                        && let Some(saved) = all.iter().find(|r| r.login == d.channels[0].login) {
                        d.inherit = saved.live.is_none();
                        d.live = saved.live.clone().unwrap_or_else(|| common.clone());
                        d.editing = true;
                        d.original = saved.login.clone();
                        }
                    ui.separator();
                }
                if d.channels.len()>1 {
                    w::wrap(ui,p,crate::t("Один набор для выбранных каналов. Позже каждый можно изменить отдельно."),w::T_HINT,true);
                }
                if d.from_link && let Some(watch) = &mut d.picker_watch {
                    ui.horizontal(|ui| picker::auto_clip_switch(ui, p, watch));
                    w::wrap(ui, p, crate::t("Если выключить, можно смотреть эфир и сохранять клипы вручную."), w::T_HINT, true);
                    if !*watch { return; }
                    ui.add_space(w::GAP_S);
                }
                if d.confirm_only { return; }
                if self.cfg(|c|c.shared_live) {
                    w::check(ui,p,&mut d.shared,"Общие настройки эфира для всех стримеров");
                    w::wrap(ui,p,crate::t("Сними галочку, чтобы вернуть личные настройки всех каналов и настроить этот эфир."),w::T_HINT,true);
                }
                if d.shared {
                    let mut values=common.clone();
                    ui.add_enabled_ui(false,|ui| controls(ui,p,&mut values));
                } else {
                    if w::check(ui,p,&mut d.inherit,"Использовать общие настройки").changed() && d.inherit {
                        d.live=common.clone();
                    }
                    w::wrap(ui,p,if d.inherit {crate::t("Измени любой параметр, чтобы задать личные настройки.")} else {crate::t("Эти параметры не зависят от изменений общих настроек.")},w::T_HINT,true);
                    ui.add_space(w::GAP_S);
                    let before=d.live.clone();
                    controls(ui,p,&mut d.live);
                    if before!=d.live {d.inherit=false;}
                }
            });
            ui.add_space(w::GAP_S);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                let action = if d.editing { crate::t("Сохранить").to_string() }
                    else if d.platforms.errors.iter().any(Option::is_some) { crate::tf!("Добавить найденные ({})", 1+d.platforms.rows.len()) }
                    else { crate::t("Добавить").to_string() };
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
                self.say_hint(crate::t("Добавление отменено."));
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
    fn speech_missing_model_hint_points_to_the_model_button_instead_of_settings() {
        crate::i18n::set(crate::i18n::Language::Ru);
        for &(name, _, mb, _) in crate::subs::MODELS {
            let missing = speech_model_hint(name, mb, false);
            assert!(missing.contains(name) && missing.contains("Нажми на название модели"), "{missing}");
            assert!(missing.contains(&format!("{mb} МБ")), "{missing}");
            assert!(!missing.contains("Настройки") && !missing.contains("Нейросети"), "{missing}");
            let ready = speech_model_hint(name, mb, true);
            assert!(ready.contains(name) && ready.contains("уже установлена"), "{ready}");
            assert!(!ready.contains("Нажми") && !ready.contains("МБ"), "{ready}");
        }
    }

    #[test]
    fn live_controls_fit_modal_and_settings() {
        use crate::i18n::{self, Language};
        for (language, theme, width) in [
            (Language::En, "dark", 548.),
            (Language::En, "light", 548.),
            (Language::En, "dark", 760.),
            (Language::Ru, "dark", 548.),
            (Language::Ru, "light", 548.),
            (Language::Ru, "dark", 760.),
        ] {
            i18n::set(language);
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let palette = w::palette(theme);
            w::apply_style(&ctx, &palette);
            let mut opts = Settings::default();
            for (frame, command) in [true, true, false].into_iter().enumerate() {
                opts.command = command;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 620.))),
                    ..Default::default()
                };
                let mut value_column = 0.;
                let mut bounds = Rect::NOTHING;
                let mut out = ctx.run_ui(input, |ui| {
                    value_column = ui.cursor().left() + label_width(ui) + w::GAP_L;
                    controls(ui, &palette, &mut opts);
                    bounds = ui.min_rect();
                });
                out.textures_delta.clear();
                assert!(bounds.right() <= width + 1., "{language:?} {theme} {width} frame {frame}: {bounds:?}");
                // The first pass lets egui measure the grid. A second label
                // width accidentally added to a cell still fits in wide windows
                // but strands the inputs against the far right.
                if frame > 0 {
                    let starts: Vec<_> = out.shapes.iter().filter_map(|entry| {
                        if let egui::Shape::Text(line) = &entry.shape
                            && line.galley.text() == crate::t("До") {
                            return Some(line.pos.x);
                        }
                        None
                    }).collect();
                    assert_eq!(starts.len(), if command { 2 } else { 1 }, "{language:?} {theme} {width}");
                    assert!(starts.iter().all(|x| (x - value_column).abs() <= 2.), "{language:?} {theme} {width}: {starts:?} vs {value_column}");
                }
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
    fn link_confirmation_can_choose_manual_replay_even_with_shared_settings() {
        for shared in [true, false] {
            let mut cfg = store::Config { shared_live: shared, ..Default::default() };
            let mut d = Dialog::from_link(vec![channel("demo")], &cfg);
            assert!(d.from_link && d.picker_watch == Some(true));
            assert_eq!(d.confirm_only, shared);
            assert!(cfg.streamers.is_empty());
            d.picker_watch = Some(false);
            d.platforms.rows.push(channel("demo@kick"));
            assert_eq!(d.apply(&mut cfg), 1);
            assert_eq!(cfg.streamers.len(), 2);
            assert!(cfg.streamers.iter().all(|row| !row.watch));
            assert_eq!(cfg.shared_live, shared);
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
