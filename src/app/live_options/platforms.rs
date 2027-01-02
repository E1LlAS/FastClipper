use super::*;
use crate::{kick, youtube_live};

fn single_video(login: &str) -> bool {
    login
        .strip_prefix("yt:")
        .is_some_and(|id| !id.starts_with('@') && id.len() == 11)
}

pub(super) fn parse(site: &str, text: &str) -> Option<String> {
    if !visible_sites().contains(&site) { return None; }
    let value = text.trim();
    if value.contains('/') && crate::channel_filter::blocked(value) { return None; }
    let login = if value.contains('/') {
        twitch::parse_login(value)?
    } else {
        match site {
            "Kick" => kick::parse_login(&format!("{}@kick", value.trim_end_matches("@kick")))?,
            "YouTube" => {
                youtube_live::parse_login(&format!("yt:@{}", value.trim_start_matches('@')))?
            }
            _ => twitch::parse_login(value)?,
        }
    };
    // Для привязки нужен постоянный канал. Одиночные эфиры по-прежнему
    // добавляются через основную строку приложения.
    if single_video(&login) {
        return None;
    }
    (kick::site(&login) == site).then_some(login)
}

#[derive(Default)]
pub(super) struct Links {
    pub(super) rows: Vec<Streamer>,
    pub(super) errors: [Option<&'static str>; 3],
    pub(super) retry: [String;3],
    site: Option<&'static str>,
    input: String,
    message: String,
    pending: Option<Receiver<Result<Streamer, String>>>,
}

impl Links {
    pub(super) fn new(owner: &Streamer, cfg: &store::Config) -> Self {
        Self {
            rows: cfg
                .streamers
                .iter()
                .filter(|s| s.linked_to.as_ref() == Some(&owner.login) && !crate::channel_filter::blocked(&s.login))
                .cloned()
                .collect(),
            ..Self::default()
        }
    }
    pub(super) fn ready(&self) -> bool {
        self.pending.is_none() && self.input.trim().is_empty()
    }
    pub(super) fn available(owner: &str, login: &str, all: &[Streamer]) -> bool {
        !all.iter().any(|s| {
            (same_login(&s.login, login) && s.linked_to.as_deref().is_some_and(|k| k != owner))
                || s.linked_to.as_deref() == Some(login)
        })
    }
    pub(super) fn valid(&self, owner: &str, cfg: &store::Config) -> bool {
        let mut sites = HashSet::from([kick::site(owner)]);
        self.ready()
            && self.rows.iter().all(|s| {
                sites.insert(kick::site(&s.login))
                    && Self::available(owner, &s.login, &cfg.streamers)
            })
    }
    pub(super) fn save(self, owner: &str, cfg: &mut store::Config) {
        for s in &mut cfg.streamers {
            if s.linked_to.as_deref() == Some(owner) && !crate::channel_filter::blocked(&s.login) {
                s.linked_to = None;
            }
        }
        for mut row in self.rows {
            if let Some(s) = cfg
                .streamers
                .iter_mut()
                .find(|s| same_login(&s.login, &row.login))
            {
                s.linked_to = Some(owner.to_owned());
            } else {
                row.linked_to = Some(owner.to_owned());
                cfg.streamers.push(row);
            }
        }
    }
    fn accept(&mut self, owner: &Streamer, all: &[Streamer], row: Streamer) {
        if !Self::available(&owner.login, &row.login, all) {
            self.message = crate::t("Канал уже связан с другой карточкой. Сначала отвяжи его там.").into();
            return;
        }
        if Some(kick::site(&row.login)) != self.site {
            self.message = crate::t("Проверь площадку и ссылку.").into();
            return;
        }
        if let Some(i) = SITES.iter().position(|&s| s == kick::site(&row.login)) { self.errors[i] = None; }
        self.rows.push(row);
        self.reset();
    }
    fn reset(&mut self) {
        self.input.clear();
        self.message.clear();
        self.pending = None;
        self.site = None;
    }
    pub(super) fn show(&mut self, ui: &mut Ui, p: &Pal, owner: &mut Streamer, all: &[Streamer]) {
        if owner.linked_to.as_deref().is_some_and(|id| !youtube_live::can_watch(id)) {
            w::wrap(ui, p, crate::t("Настройки эфира общие. Автоклипы можно включить отдельно для каждой площадки."), w::T_HINT, true);
            return;
        }
        if let Some(rx) = &self.pending {
            use crossbeam_channel::TryRecvError;
            match rx.try_recv() {
                Ok(Ok(row)) => {
                    self.pending = None;
                    self.accept(owner, all, row);
                }
                Ok(Err(err)) => {
                    self.pending = None;
                    self.message = err;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.message = crate::t("Не удалось проверить канал.").into();
                }
                Err(TryRecvError::Empty) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150)),
            }
        }
        // Keep hidden rows in the dialog model so saving cannot erase links.
        let first = self.rows.iter().position(|row| youtube_live::can_watch(&row.login));
        let mut drop_first = false;
        ui.horizontal(|ui| {
            w::platform_icon(ui, &owner.login);
            let name = format!("{} · {}", kick::site(&owner.login), kick::slug(&owner.login));
            let existing = all.iter().any(|r| same_login(&r.login, &owner.login));
            let action = if existing { crate::t("Отвязать") } else { crate::t("Убрать") };
            let width = (ui.available_width() - w::button_width(ui, action) - 16.).max(60.);
            ui.allocate_ui_with_layout(vec2(width, w::CTL_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(&name).truncate()).on_hover_text(&name);
            });
            if first.is_some() {
                drop_first = w::button(ui,p,action,Kind::Soft)
                    .on_hover_text(if existing { crate::t("Канал останется отдельной карточкой") } else { crate::t("Не добавлять этот канал") }).clicked();
            }
        });
        if drop_first && let Some(i) = first {
            *owner = self.rows.remove(i);
            ui.ctx().request_repaint();
            return;
        }
        let site = kick::site(&owner.login);
        if single_video(&owner.login) && self.rows.is_empty() {
            w::wrap(
                ui,
                p,
                crate::t("Это отдельный эфир YouTube. Чтобы связать площадки, добавь канал по ссылке на его страницу."),
                w::T_HINT,
                true,
            );
            return;
        }
        let mut remove = None;
        for (i, s) in self.rows.iter().enumerate() {
            if !youtube_live::can_watch(&s.login) { continue; }
            ui.horizontal(|ui| {
                let existing = all.iter().any(|v| same_login(&v.login, &s.login));
                let action = if existing {
                    crate::t("Отвязать")
                } else {
                    crate::t("Убрать")
                };
                w::platform_icon(ui, &s.login);
                let width = (ui.available_width() - w::button_width(ui, action) - 16.).max(60.);
                let name = format!("{} · {}",kick::site(&s.login),kick::slug(&s.login));
                ui.allocate_ui_with_layout(vec2(width, w::CTL_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(&name).truncate()).on_hover_text(&name);
                });
                if w::button(ui, p, action, Kind::Soft)
                    .on_hover_text(if existing { crate::t("Канал останется отдельной карточкой") } else { crate::t("Не добавлять этот канал") })
                    .clicked()
                {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.rows.remove(i);
        }
        if self.rows.iter().any(|r| youtube_live::can_watch(&r.login)) {
            w::wrap(
                ui,
                p,
                crate::t("Настройки эфира общие. Автоклипы можно включить отдельно для каждой площадки."),
                w::T_HINT,
                true,
            );
        }
        if let Some(selected) = self.site {
            let busy = self.pending.is_some();
            let mut check = false;
            let mut cancel = false;
            let hint = crate::tf!("{selected} · ник или ссылка на канал");
            let r = w::input_row(ui, p, &mut self.input, &hint, |ui| {
                cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
                ui.add_enabled_ui(!busy, |ui| {
                    check = w::button(ui, p, "Привязать", Kind::Soft).clicked();
                });
            });
            if r.changed() {
                self.pending = None;
                self.message.clear();
            }
            if cancel {
                self.reset();
                return;
            }
            check |= !busy && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if check {
                if crate::channel_filter::blocked(&self.input) {
                    self.message = crate::channel_filter::message().into();
                } else if let Some(login) = parse(selected, &self.input) {
                    if crate::channel_filter::blocked(&login) {
                        self.message = crate::channel_filter::message().into();
                    } else if let Some(row) = all.iter().find(|s| same_login(&s.login, &login)) {
                        self.accept(owner, all, row.clone());
                    } else {
                        let (tx, rx) = crossbeam_channel::bounded(1);
                        self.pending = Some(rx);
                        self.message = crate::t("Проверяю канал…").into();
                        let ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            let result = match twitch::user_info(&login) {
                                Ok(Some(u)) => Ok(Streamer {
                                    login: u.login,
                                    id: u.id,
                                    name: u.name,
                                    watch: true,
                                    ..Default::default()
                                }),
                                Ok(None) => Err(crate::tf!("Канал на {selected} не найден.")),
                                Err(e) if crate::channel_filter::is_error(&e) => Err(e),
                                Err(_) => Err(crate::tf!(
                                    "Не удалось проверить канал на {selected}. Попробуй ещё раз."
                                )),
                            };
                            let _ = tx.send(result);
                            ctx.request_repaint();
                        });
                    }
                } else {
                    self.message = if selected == "YouTube" {
                        crate::t("Укажи @ник или ссылку на канал YouTube. Ссылку на отдельный эфир можно добавить в основном списке.").into()
                    } else {
                        crate::tf!("Укажи ник или ссылку на канал {selected}.")
                    };
                }
            }
            if !self.message.is_empty() {
                w::wrap(ui, p, &self.message, w::T_HINT, true);
            }
        } else {
            let used: Vec<_> = SITES.iter().enumerate().filter_map(|(i,&s)|
                (site == s || self.rows.iter().any(|r| kick::site(&r.login)==s)).then_some(i)).collect();
            let mut fix = picker::buttons(ui, p, &used, &used, &self.errors);
            for (i, error) in self.errors.iter().enumerate() {
                if let Some(reason) = error {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(format!("{} · {reason}", SITES[i])).font(w::f(w::T_HINT)).color(p.danger));
                        if w::button(ui,p,"Исправить ник",Kind::Soft).clicked() { fix = Some(i); }
                    });
                }
            }
            if let Some(i) = fix {
                self.site = Some(SITES[i]);
                self.input = if self.retry[i].is_empty(){kick::slug(&owner.login).to_owned()}else{self.retry[i].clone()};
            }

        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn channel(login: &str) -> Streamer {
        Streamer {
            login: login.into(),
            ..Default::default()
        }
    }
    #[test]
    fn blocklist_hidden_link_does_not_occupy_the_site_or_erase_saved_settings() {
        let mut cfg = store::Config::default();
        let mut root = channel("alex");
        let mut hidden = channel("enzzai@kick");
        hidden.linked_to = Some(root.login.clone());
        cfg.streamers = vec![root.clone(), hidden];
        let mut links = Links::new(&root, &cfg);
        assert!(links.rows.is_empty());
        links.site = Some("Kick");
        links.accept(&mut root, &cfg.streamers, channel("other@kick"));
        assert!(links.valid("alex", &cfg));
        links.save("alex", &mut cfg);
        assert_eq!(cfg.streamers.len(), 3);
        assert_eq!(cfg.streamers[1].linked_to.as_deref(), Some("alex"));
        let visible = Links::new(&root, &cfg);
        assert_eq!(visible.rows.len(), 1);
        assert_eq!(visible.rows[0].login, "other@kick");
    }

    #[cfg(fc_creator)]
    #[test]
    fn creator_keeps_legacy_channel_groups_when_updating_stream_settings() {
        assert!(parse("YouTube", "@third_name").is_none());
        assert!(parse("Twitch", "https://youtube.com/@third_name").is_none());
        assert_eq!(parse("Kick", "another").as_deref(), Some("another@kick"));
        for (root, child) in [("yt:@third", "alex@kick"), ("alex", "yt:@third")] {
            let mut cfg = store::Config::default();
            cfg.shared_live = false;
            cfg.streamers.push(channel(root));
            cfg.streamers.push(Streamer { linked_to: Some(root.into()), watch: true, ..channel(child) });
            let visible = cfg.streamers.iter().find(|s| youtube_live::can_watch(&s.login)).unwrap().clone();
            let mut d = Dialog::new(vec![visible.clone()], true, &cfg);
            d.inherit = false;
            d.live.command_pre = 73;
            assert_eq!(d.apply(&mut cfg), 1);
            assert_eq!(cfg.streamers[1].linked_to.as_deref(), Some(root));
            assert!(cfg.streamers[1].watch);
            assert_eq!(cfg.live_for(&visible.login).command_pre, 73);
        }
    }
    #[cfg(not(fc_creator))]
    #[test]
    fn resolves_platform_and_rejects_mismatches() {
        assert_eq!(parse("Kick", "another").as_deref(), Some("another@kick"));
        assert_eq!(
            parse("Twitch", "https://twitch.tv/Example").as_deref(),
            Some("example")
        );
        assert_eq!(
            parse("YouTube", "@third_name").as_deref(),
            Some("yt:@third_name")
        );
        assert_eq!(
            parse("YouTube", "https://youtube.com/@third_name").as_deref(),
            Some("yt:@third_name")
        );
        assert!(parse("YouTube", "https://youtu.be/UC123456789").is_none());
        assert!(parse("YouTube", "https://youtube.com/watch?v=AbC12345678").is_none());
        assert!(parse("YouTube", "https://youtube.com/live/AbC12345678").is_none());
        assert!(
            parse(
                "YouTube",
                "https://youtube.com/channel/UC1234567890123456789012"
            )
            .is_some()
        );
        assert!(parse("Kick", "https://twitch.tv/example").is_none());
        assert!(parse("Twitch", "https://kick.com/example").is_none());
    }
    #[test]
    fn platform_rows_fit() {
        for (theme, width) in [("dark", 340.), ("light", 548.)] {
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let p = w::palette(theme);
            w::apply_style(&ctx, &p);
            let mut owner = channel("main");
            let mut links = Links::default();
            links.rows.push(channel("yt:@very_very_long_channel_name"));
            links.site = Some("Kick");
            links.input = "https://kick.com/long_channel".into();
            let (_tx, rx) = crossbeam_channel::bounded(1);
            for pending in [None, Some(rx)] {
                links.pending = pending;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 620.))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    links.show(ui, &p, &mut owner, &[]);
                    assert!(
                        ui.min_rect().left() >= -1. && ui.min_rect().right() <= width + 1.,
                        "{width}: {:?}",
                        ui.min_rect()
                    );
                });
                out.textures_delta.clear();
            }
        }
    }

    #[test]
    fn unique_handles_and_recording_channel() {
        let mut cfg = store::Config::default();
        let d = Dialog::new(vec![channel("yt:@User"), channel("yt:@uSer")], false, &cfg);
        assert_eq!(d.apply(&mut cfg), 1);
        assert!(!same_login("yt:AbC12345678", "yt:abc12345678"));
        assert!(!same_login(
            "yt:UC123456789012345678901A",
            "yt:UC123456789012345678901a"
        ));
        let mut d = Dialog::new(vec![channel("main")], false, &cfg);
        d.platforms.rows.push(channel("yt:@USER"));
        assert_eq!(d.apply(&mut cfg), 1);
        assert_eq!(cfg.streamers.len(), 2);
        assert_eq!(recording_channel("main", &cfg.streamers), "main");
        let mut linked = channel("alt@kick");
        linked.linked_to = Some("yt:@owner".into());
        assert_eq!(
            recording_channel("yt:@owner", &[channel("other"), linked]),
            "alt@kick"
        );
    }

    #[test]
    fn links_preserve_separate_watch_and_restore_settings() {
        let mut cfg = store::Config::default();
        let other = channel("second@kick");
        cfg.streamers.push(other.clone());
        let mut d = Dialog::new(vec![channel("first")], false, &cfg);
        d.inherit = false;
        d.live.accurate = true;
        d.platforms.rows = vec![
            other,
            Streamer {
                watch: true,
                ..channel("yt:@third")
            },
        ];
        assert_eq!(d.apply(&mut cfg), 1);
        let mut cfg: store::Config =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(cfg.streamers.len(), 3);
        assert!(cfg.live_for("second@kick").accurate && cfg.live_for("yt:@third").accurate);
        assert!(!cfg.streamers[0].watch && cfg.streamers[2].watch);
        assert!(!Links::available("other", "second@kick", &cfg.streamers));
        assert!(!Links::available("other", "first", &cfg.streamers));
        cfg.shared_live = true;
        assert!(!cfg.live_for("second@kick").accurate);
        cfg.shared_live = false;
        let mut d = Dialog::new(vec![cfg.streamers[1].clone()], true, &cfg);
        d.platforms.rows.clear();
        assert_eq!(d.apply(&mut cfg), 1);
        assert!(!cfg.live_for("second@kick").accurate);
        assert!(cfg.live_for("first").accurate);
        assert!(cfg.streamers.iter().all(|s| s.linked_to.is_none()));
    }
}
