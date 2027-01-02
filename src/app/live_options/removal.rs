use super::*;

fn remove(rows: &mut Vec<Streamer>, owner: &str, selected: &[String]) -> Option<String> {
    let Some(root) = rows.iter().find(|r| r.login == owner) else { return None };
    let settings = root.live.clone();
    rows.retain(|r| !(r.login == owner || r.linked_to.as_deref() == Some(owner))
        || !selected.contains(&r.login));
    if !selected.iter().any(|id| id == owner) {
        return Some(owner.to_owned());
    }
    let next = rows.iter_mut()
        .filter(|r| r.linked_to.as_deref() == Some(owner))
        .min_by_key(|r| !crate::youtube_live::can_watch(&r.login))?;
    next.linked_to = None;
    next.live = settings;
    let key = next.login.clone();
    for row in rows.iter_mut().filter(|r| r.linked_to.as_deref() == Some(owner)) {
        row.linked_to = Some(key.clone());
    }
    (!crate::channel_filter::blocked(&key)).then_some(key)
}

impl App {
    pub(in crate::app) fn remove_channels(&mut self, owner: &str, selected: &[String]) {
        let mut next = None;
        self.set_cfg(|cfg| {
            next = remove(&mut cfg.streamers, owner, selected);
            cfg.desktop.replace_channel(owner,next.as_deref());
            if cfg.folded_cards.remove(owner)
                && let Some(key)=&next { cfg.folded_cards.insert(key.clone()); }
        });
        self.eng.sync_watchers();
        if selected.contains(&self.vod_login) {
            self.vod_login = self.cfg(|c| recording_channel(next.as_deref().unwrap_or(""), &c.streamers));
        }
        if self.collect_after.as_ref().is_some_and(|id| selected.contains(id)) {
            self.collect_after = None;
        }
        self.say_ok(crate::tf!("Убрано каналов: {}. Клипы сохранены.", selected.len()));
    }

    pub(in crate::app) fn remove_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let Some((owner, mut selected)) = self.remove_group.take() else { return };
        let rows = self.cfg(|c| c.streamers.iter()
            .filter(|s| crate::youtube_live::can_watch(&s.login))
            .filter(|s| s.login == owner || s.linked_to.as_ref() == Some(&owner))
            .map(|s| s.login.clone()).collect::<Vec<_>>());
        selected.retain(|id| rows.contains(id));
        let mut apply = false;
        let mut cancel = false;
        let modal = egui::Modal::new(Id::unique("remove_channels"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22))
            .show(ui.ctx(), |ui| {
                ui.set_width(390.);
                w::title(ui, p, crate::t("Какие каналы убрать из списка?"), w::T_TITLE);
                w::wrap(ui, p, crate::t("На выбранных каналах автоклипы отключатся. Остальные каналы останутся вместе. Готовые клипы сохранятся."), w::T_HINT, true);
                ui.add_space(6.);
                let mut all = selected.len() == rows.len();
                ui.horizontal(|ui| {
                    ui.add_space(20. + ui.spacing().item_spacing.x);
                    let check = w::check(ui, p, &mut all, "Все площадки");
                    if check.changed() {
                        selected = if all { rows.clone() } else { Vec::new() };
                    }
                    if !selected.is_empty() && !all {
                        let mid = check.rect.left_center() + vec2(9., 0.);
                        let t = w::symbol_phase(ui, check.id.with("partial"), check.hovered() || check.has_focus());
                        let arm = vec2(4. - 1.5 * t * t * (3. - 2. * t), 0.);
                        ui.painter().line_segment([mid - arm, mid + arm], Stroke::new(2., p.text));
                    }
                });
                ui.separator();
                for id in &rows {
                    ui.horizontal(|ui| {
                        w::platform_icon(ui, id);
                        let mut checked = selected.contains(id);
                        let label = format!("{} · {}", crate::kick::site(id), crate::kick::slug(id));
                        if w::check(ui, p, &mut checked, &label).changed() {
                            if checked { selected.push(id.clone()); }
                            else { selected.retain(|key| key != id); }
                        }
                    });
                }
                ui.add_space(10.);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if selected.is_empty() { crate::t("Убрать").to_owned() }
                        else { crate::tf!("Убрать ({})", selected.len()) };
                    apply = w::button_dim(ui, p, &label, Kind::Danger, !selected.is_empty(), false).clicked();
                    cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
                });
            });
        if apply && !selected.is_empty() {
            self.remove_channels(&owner, &selected);
        } else if !cancel && !modal.should_close() {
            self.remove_group = Some((owner, selected));
        }
    }
}

#[test]
fn blocklist_never_promotes_a_hidden_channel_over_a_visible_one() {
    let mut rows = vec![
        Streamer { login: "alex".into(), ..Default::default() },
        Streamer { login: "enzzai@kick".into(), linked_to: Some("alex".into()), ..Default::default() },
        Streamer { login: "yt:@other".into(), linked_to: Some("alex".into()), ..Default::default() },
    ];
    if !cfg!(fc_creator) {
        assert_eq!(remove(&mut rows, "alex", &["alex".into()]).as_deref(), Some("yt:@other"));
        assert_eq!(rows[0].linked_to.as_deref(), Some("yt:@other"));
        assert!(rows[1].linked_to.is_none());
        assert_eq!(remove(&mut rows, "yt:@other", &["yt:@other".into()]), None);
        assert_eq!(rows.len(), 1);
    }
}

#[test]
fn remove_each_subset() {
    let ids = ["abc", "def@kick", "yt:@ghi"];
    for mask in 0..8 {
        let mut rows = vec![Streamer { login: "neighbor".into(), ..Default::default() }];
        let mut selected = Vec::new();
        for (i,id) in ids.iter().enumerate() {
            rows.push(Streamer { login: id.to_string(), linked_to: (i>0).then(|| ids[0].into()),
                live: (i==0).then(|| Settings { command_pre: 73, ..Default::default() }),
                watch: i != 1, ..Default::default() });
            if mask & (1<<i) != 0 { selected.push(id.to_string()); }
        }
        let next = remove(&mut rows, ids[0], &selected);
        let rows: Vec<Streamer> = serde_json::from_slice(&serde_json::to_vec(&rows).unwrap()).unwrap();
        assert_eq!(rows.len(), 4-selected.len());
        assert_eq!(rows[0].login,"neighbor");
        assert_eq!(next.as_ref(), rows.get(1).map(|s| &s.login));
        for (i,row) in rows.iter().skip(1).enumerate() {
            assert!(!selected.contains(&row.login));
            assert_eq!(row.watch, row.login != ids[1]);
            if i==0 {
                assert!(row.linked_to.is_none());
                assert_eq!(row.live.as_ref().unwrap().command_pre,73);
            } else { assert_eq!(row.linked_to, next); }
        }
    }
}
