use super::*;
use crate::engine::LiveStatus;
use std::collections::HashMap;

type Errors = [Option<&'static str>; 3];
type Found = Vec<(usize, Result<Streamer, &'static str>)>;

#[derive(Default)]
pub(in crate::app) struct Picker {
    sites: Vec<usize>,
    nicks: [String; 3],
    separate: bool,
    errors: Errors,
    pending: Option<Receiver<Found>>,
}

pub(super) fn buttons(
    ui: &mut Ui,
    p: &Pal,
    on: &[usize],
    locked: &[usize],
    errors: &Errors,
) -> Option<usize> {
    let width = ui.available_width().min(486.);
    let gap = if width >= 360. { w::GAP_S } else { 4. };
    let (area, _) = ui.allocate_exact_size(vec2(width, w::CTL_H), Sense::hover());
    let step = (width + gap) / visible_sites().len() as f32;
    let mut click = None;
    for (i, &site) in visible_sites().iter().enumerate() {
        let r = Rect::from_min_size(
            area.min + vec2(step * i as f32, 0.),
            vec2(step - gap, w::CTL_H),
        );
        let active = on.contains(&i);
        let lock = locked.contains(&i);
        let resp = ui.interact(
            r,
            ui.scope_id().with(("channel-site", i)),
            if lock { Sense::hover() } else { Sense::click() },
        );
        let hovered = resp.hovered();
        if !lock && resp.clicked() {
            click = Some(i);
        }
        if !lock && hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, !lock && ui.is_enabled(),active,site));
        let resp = resp.on_hover_text(if lock {
            crate::t("Уже в карточке")
        } else if active {
            crate::t("Снять выбор")
        } else {
            crate::t("Выбрать площадку")
        });
        let brand = [
            Color32::from_rgb(125, 54, 224),
            Color32::from_rgb(83, 252, 24),
            Color32::from_rgb(208, 0, 30),
        ][i];
        let painter = ui.painter();
        let fill = if active {
            brand
        } else {
            w::lerp(p.field, brand, if hovered { 0.29 } else { 0.13 })
        };
        let color = if p.glass || !active {
            p.text
        } else if i == 1 {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        if p.glass {
            if lock { w::glass_piece(painter, p, r, 13., if active {0.72} else {0.14}, None); }
            else { w::choice_face(ui, p, &resp, r, active); }
        } else {
            painter.rect_filled(r, 9, fill);
        }
        if errors[i].is_some() {
            painter.rect_stroke(r, if p.glass {14} else {9}, Stroke::new(1.5, p.danger), StrokeKind::Inside);
            painter.circle_filled(r.right_top() + vec2(-4., 4.), 7., p.danger);
            painter.text(
                r.right_top() + vec2(-4., 4.),
                Align2::CENTER_CENTER,
                "!",
                w::fb(11.),
                if p.glass {p.bg} else {Color32::WHITE},
            );
        }
        let label = painter.layout_no_wrap(site.to_string(), w::fb(12.), color);
        let x = r.center().x - (25. + label.size().x) / 2.;
        let icon = Rect::from_min_size(pos2(x, r.center().y - 10.), vec2(20., 20.));
        if !p.glass && active && i == 2 {
            painter.rect_filled(
                icon.expand2(vec2(1., -2.)),
                5,
                Color32::from_rgb(146, 0, 20),
            );
        }
        w::paint_platform_hover(ui, icon, site, resp.id, !lock && (hovered || resp.has_focus()));
        painter.galley(
            pos2(x + 25., r.center().y - label.size().y / 2.),
            label,
            color,
        );
        if active && errors[i].is_none() && (!p.glass || lock) {
            let c = r.right_top() + vec2(-5., 5.);
            painter.circle_filled(c, 6., color);
            let t = w::symbol_phase(ui, resp.id.with("site-check"), !lock && (hovered || resp.has_focus()));
            let nudge = 4. * t * (1. - t);
            let elbow = (-1., 2. + 0.9 * nudge);
            for (a, b) in [((-3., 0.), elbow), (elbow, (3., -2. - nudge))] {
                painter.line_segment(
                    [c + vec2(a.0, a.1), c + vec2(b.0, b.1)],
                    Stroke::new(1.5, if p.glass {p.bg} else {brand}),
                );
            }
        }
    }
    click
}

pub(super) fn errors(ui: &mut Ui, p: &Pal, errors: &Errors) {
    for (i, e) in errors.iter().enumerate() {
        if let Some(reason) = e {
            ui.label(
                egui::RichText::new(format!("{} · {reason}", SITES[i]))
                    .font(w::f(w::T_HINT))
                    .color(p.danger),
            );
        }
    }
}

impl Picker {
    pub(in crate::app) fn cancel_lookup(&mut self) {
        self.pending = None;
    }
    fn toggle(&mut self, i: usize) {
        if self.sites.contains(&i) {
            self.sites.retain(|&j| j != i);
        } else {
            self.sites.push(i);
        }
        self.errors[i] = None;
        self.nicks[i].clear();
    }
    fn requests(&self, base: &str) -> Vec<(usize, Option<String>)> {
        self.sites
            .iter()
            .map(|&i| {
                let other = self.nicks[i].trim();
                let text = if self.separate && !other.is_empty() {
                    other
                } else {
                    base
                };
                (i, platforms::parse(SITES[i], text))
            })
            .collect()
    }
    fn show(&mut self, ui: &mut Ui, p: &Pal, text: &mut String, onboarding: bool) -> bool {
        let busy = self.pending.is_some();
        let ready = !text.trim().is_empty() && (!self.sites.is_empty() || explicit_site(text));
        let mut submit = false;
        let r = w::input_row(ui, p, text, "Ник или ссылка", |ui| {
            let b = w::button_dim(
                ui,
                p,
                if busy {
                    "Проверяю…"
                } else {
                    "Добавить"
                },
                Kind::Accent,
                ready && !busy,
                false,
            );
            submit = ready && !busy && b.clicked();
            b.on_hover_text(crate::t("Выбери одну или несколько площадок для этого ника"));
        });
        if r.changed() {
            self.pending = None;
            self.errors = [None; 3];
            if text.trim().is_empty() {
                *self = Default::default();
            } else if explicit_site(text) && self.sites.len() > 1
                && let Some(login) = twitch::parse_login(text) {
                let site = crate::kick::site(&login);
                let handle = crate::kick::slug(&login);
                if site != "YouTube" || login.starts_with("yt:@") {
                    if let Some(i) = SITES.iter().position(|&s|s==site) {
                        if !self.sites.contains(&i) {self.sites.push(i);}
                        self.nicks[i].clear();
                        *text = handle.trim_start_matches('@').to_string();
                    }
                }
                }
        }
        if ui.ctx().data_mut(|d|d.remove_temp::<bool>(egui::Id::unique("focus_first_login"))).unwrap_or(false){r.request_focus();}
        submit |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if !explicit_site(text) && (onboarding || !text.trim().is_empty()) {
            // Keep the choices under the pointer while the hint changes.
            let needs_site = !text.trim().is_empty() && self.sites.is_empty();
            let hint = if needs_site { crate::t("Теперь выбери площадку") }
                else { crate::t("Можно выбрать несколько площадок") };
            w::wrap(ui, p, hint, w::T_HINT, !needs_site);
            if let Some(i) = buttons(ui, p, &self.sites, &[], &self.errors) {
                self.pending = None;
                self.toggle(i);
            }
            if self.sites.len() > 1 || self.separate {
                if w::check(ui, p, &mut self.separate, "Разные ники").changed() {
                    self.pending = None;
                    self.errors = [None; 3];
                }
                if self.separate {
                    for &i in &self.sites {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(20., 20.), Sense::hover());
                            w::paint_platform(ui, r, SITES[i]);
                            let input =
                                w::input(ui, p, &mut self.nicks[i], text, ui.available_width());
                            if input.changed() {
                                self.pending = None;
                                self.errors[i] = None;
                            }
                            submit |= input.lost_focus() && ui.input(|k| k.key_pressed(Key::Enter));
                        });
                    }
                }
            }
        }
        errors(ui, p, &self.errors);
        submit && !busy && !text.trim().is_empty()
    }
}

fn lookup(i: usize, login: Option<String>) -> Result<Streamer, &'static str> {
    let login = login.ok_or(crate::t("проверь ник"))?;
    let u = twitch::user_info(&login)
        .map_err(|_| crate::t("не удалось проверить"))?
        .ok_or(crate::t("канал не найден"))?;
    if crate::kick::site(&u.login) != SITES[i] || !same_login(&login, &u.login) {
        return Err(crate::t("проверь адрес канала"));
    }
    Ok(Streamer {
        login: u.login,
        id: u.id,
        name: u.name,
        watch: true,
        ..Default::default()
    })
}

fn grouped(results: Found, cfg: &store::Config, errors: &mut Errors) -> Option<Dialog> {
    let mut found = Vec::new();
    for (i, result) in results {
        match result {
            Ok(row)
                if cfg
                    .streamers
                    .iter()
                    .any(|r| same_login(&r.login, &row.login)) =>
            {
                errors[i] = Some(crate::t("уже в списке"))
            }
            Ok(row) => found.push(row),
            Err(reason) => errors[i] = Some(reason),
        }
    }
    if found.is_empty() {
        return None;
    }
    let rest = found.split_off(1);
    let mut d = Dialog::new(found, false, cfg);
    d.platforms.rows = rest;
    d.platforms.errors = *errors;
    d.confirm_only = d.shared;
    Some(d)
}

impl App {
    pub(in crate::app) fn pick_channels(&mut self, ui: &mut Ui, p: &Pal, onboarding: bool) {
        if self.picker.show(ui, p, &mut self.add_text, onboarding) {
            if explicit_site(&self.add_text) {
                if cfg!(fc_creator) && crate::youtube_live::parse_login(&self.add_text).is_some() {
                    self.say_hint(crate::youtube_live::import_disabled());
                    return;
                }
                match twitch::parse_login(&self.add_text) {
                    Some(login) => self.add_streamer(login),
                    None => self.say_hint(crate::t("Проверь ссылку на канал или эфир.")),
                }
                return;
            }
            let jobs = self.picker.requests(&self.add_text);
            if jobs.is_empty() {
                self.say_hint(crate::t("Выбери площадку под ником."));
                return;
            }
            let (tx, rx) = crossbeam_channel::bounded(1);
            self.picker.pending = Some(rx);
            self.picker.errors = [None; 3];
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let handles: Vec<_> = jobs
                    .into_iter()
                    .map(|(i, l)| (i, std::thread::spawn(move || lookup(i, l))))
                    .collect();
                let rows = handles
                    .into_iter()
                    .map(|(i, h)| (i, h.join().unwrap_or(Err(crate::t("ошибка проверки")))))
                    .collect();
                let _ = tx.send(rows);
                ctx.request_repaint();
            });
        }
        if let Some(rx) = &self.picker.pending {
            match rx.try_recv() {
                Ok(results) => {
                    self.picker.pending = None;
                    let mut errors = [None; 3];
                    let dialog = self.cfg(|c| grouped(results, c, &mut errors));
                    self.picker.errors = errors;
                    if let Some(mut d) = dialog {
                        for (i, nick) in self.picker.nicks.iter().enumerate() {
                            d.platforms.retry[i] =
                                if self.picker.separate && !nick.trim().is_empty() {
                                    nick.clone()
                                } else {
                                    self.add_text.clone()
                                };
                        }
                        if d.shared && self.picker.sites.len() == 1 {
                            self.save_live(d);
                        } else {
                            self.live_dialogs.push_back(d);
                        }
                    }
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.picker.pending = None;
                    self.say_hint(crate::t("Повтори проверку каналов."));
                }
                Err(_) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(150)),
            }
        }
    }

    pub(in crate::app) fn streamer_header(&self, ui: &mut Ui, p: &Pal) {
        let names = [
            crate::t("Сначала старые"),
            crate::t("Сначала новые"),
            crate::t("Имя А–Я"),
            crate::t("Имя Я–А"),
            crate::t("Больше зрителей"),
            crate::t("Сначала с автоклипами"),
            crate::t("Меньше зрителей"),
            crate::t("Сначала Twitch"),
            crate::t("Сначала Kick"),
            crate::t("Сначала YouTube"),
        ];
        let (old, first) = self.cfg(|c| (c.streamer_sort, c.live_first));
        let current = visible_sort(old);
        let (mut mode, mut live) = (current, first);
        ui.horizontal(|ui|{
            if self.compact_streamers_open {
                w::label(ui, p, crate::t("Сортировка"), w::T_TEXT, true);
            } else {
                w::title(ui, p, crate::t("Стримеры"), w::T_TITLE);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if !self.compact_streamers_open {
                    self.collapse_streamers(ui, p);
                }
                let width = ui.available_width().clamp(72., 166.);
                let full = names[mode as usize];
                let needed = ui.painter().layout_no_wrap(full.into(), w::f(w::T_TEXT), p.text).size().x;
                let compact = match mode {
                    0 => crate::t("Старые выше"),
                    1 => crate::t("Новые выше"),
                    4 => crate::t("Зрители ↓"),
                    5 => crate::t("Автоклипы"),
                    6 => crate::t("Зрители ↑"),
                    7 => "Twitch",
                    8 => "Kick",
                    9 => "YouTube",
                    _ => full,
                };
                let caption = if needed + 46. <= width { full } else { compact };
                let font = if ui.painter().layout_no_wrap(caption.into(), w::f(w::T_TEXT), p.text).size().x + 46. > width {
                    w::f(w::T_HINT)
                } else { w::f(w::T_TEXT) };
                egui::ComboBox::from_id_salt("sort_streamers").width(width).truncate().height(480.)
                    .selected_text(egui::RichText::new(caption).font(font)).show_combo(ui,|ui|{
                    ui.spacing_mut().interact_size.y = 27.;
                    ui.spacing_mut().item_spacing.y = 3.;
                    for i in [0,1,2,3,4,6,5,7,8,9] {
                        if cfg!(fc_creator) && i == 9 { continue; }
                        if i==4 || i==7 {ui.separator();}
                        ui.fc_value(&mut mode,i as u8,names[i]);
                    }
                    ui.separator();
                    w::check(ui,p,&mut live,"В эфире первыми");
                }).response.on_hover_text(format!("{full}\n{}", crate::t("Сортировка стримеров. Учитывается вся карточка. Для зрителей берётся самый крупный эфир.")));
            });
        });
        if (mode, live) != (current, first) {
            self.set_cfg(|c| {
                if current != mode { c.streamer_sort = mode; }
                c.live_first = live;
            });
        }
    }

    pub(in crate::app) fn sort_cards(
        &self,
        rows: &mut [Streamer],
        linked: &HashMap<String, Vec<Streamer>>,
        status: &HashMap<String, LiveStatus>,
    ) {
        let (mode, live) = self.cfg(|c| (c.streamer_sort, c.live_first));
        sort(rows, linked, status, visible_sort(mode), live);
    }
}

fn visible_sort(mode: u8) -> u8 {
    if cfg!(fc_creator) && mode >= 9 { 0 } else { mode.min(9) }
}

fn sort(
    rows: &mut [Streamer],
    linked: &HashMap<String, Vec<Streamer>>,
    status: &HashMap<String, LiveStatus>,
    mode: u8,
    live: bool,
) {
    use std::cmp::Reverse;
    let group = |r: &Streamer| {
        std::iter::once(r)
            .chain(linked.get(&r.login).into_iter().flatten())
            .fold((false, 0u64, false), |(active, n, watch), s| {
                let st = status.get(&s.login).filter(|x| x.live);
                (
                    active || st.is_some(),
                    n.max(st.map_or(0, |x| x.viewers)),
                    watch || s.watch,
                )
            })
    };
    let name = |s: &Streamer| {
        if s.name.is_empty() {
            crate::kick::slug(&s.login).to_lowercase()
        } else {
            s.name.to_lowercase()
        }
    };
    match mode {
        1 => rows.reverse(),
        2 => rows.sort_by_cached_key(name),
        3 => rows.sort_by_cached_key(|s| Reverse(name(s))),
        4 => rows.sort_by_key(|s| Reverse(group(s).1)),
        5 => rows.sort_by_key(|s| !group(s).2),
        6 => rows.sort_by_key(|s| group(s).1),
        7..=9 => {
            let site = SITES[(mode-7) as usize];
            rows.sort_by_key(|s| !std::iter::once(s).chain(linked.get(&s.login).into_iter().flatten()).any(|r| crate::kick::site(&r.login)==site));
        }
        _ => {}
    }
    if live {
        rows.sort_by_key(|s| !group(s).0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nickname_prompts_for_a_platform_without_moving_the_choices() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        let mut picker = Picker::default();
        let draw = |picker: &mut Picker, input: &str, onboarding: bool, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(480., 270.))),
                events, ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                assert!(!picker.show(ui, &p, &mut input.to_owned(), onboarding));
            });
            out.textures_delta.clear();
            let text = |s: &str| out.shapes.iter().find_map(|shape| {
                let egui::Shape::Text(t) = &shape.shape else { return None };
                (t.galley.job.text == s).then_some(t.pos + t.galley.rect.center().to_vec2())
            });
            (text(crate::t("Теперь выбери площадку")).is_some(), text(SITES[0]))
        };
        let (hint, site) = draw(&mut picker, "", true, vec![]);
        assert!(!hint);
        let pos = site.expect("platform shown on first launch");
        assert_eq!(draw(&mut picker, "studio", true, vec![]), (true, site));
        assert_eq!(draw(&mut picker, "studio", false, vec![]), (true, site));
        for pressed in [true, false] {
            draw(&mut picker, "studio", true, vec![egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        assert_eq!(picker.sites, [0]);
        assert_eq!(draw(&mut picker, "studio", true, vec![]), (false, site));
        assert_eq!(draw(&mut Picker::default(), "https://twitch.tv/studio", true, vec![]), (false, None));
    }

    fn row(id: &str) -> Streamer {
        Streamer {
            login: id.into(),
            watch: true,
            ..Default::default()
        }
    }
    #[cfg(fc_creator)]
    #[test]
    fn creator_preserves_site_indices_and_handles_saved_youtube_sort() {
        assert_eq!(visible_sites(), &["Twitch", "Kick"]);
        assert_eq!(visible_sort(9), 0);
        assert_eq!(visible_sort(8), 8);
        let mut picker = Picker::default();
        picker.toggle(0);
        picker.toggle(1);
        assert_eq!(picker.requests("Alex"), vec![(0, Some("alex".into())), (1, Some("alex@kick".into()))]);
    }
    #[cfg(not(fc_creator))]
    #[test]
    fn nick_on_three_sites_and_per_site_override() {
        let mut picker = Picker::default();
        for i in [2, 0, 1] {
            picker.toggle(i);
        }
        let names = |p: &Picker| {
            p.requests("Alex")
                .into_iter()
                .map(|(_, x)| x.unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&picker), ["yt:@Alex", "alex", "alex@kick"]);
        picker.separate = true;
        picker.nicks[1] = "someone-else".into();
        assert_eq!(names(&picker), ["yt:@Alex", "alex", "someone-else@kick"]);
        picker.toggle(0);
        assert_eq!(names(&picker), ["yt:@Alex", "someone-else@kick"]);
        picker.nicks[2] = "https://youtu.be/abcdefghijk".into();
        assert!(picker.requests("Alex")[0].1.is_none());
    }
    #[test]
    fn all_partial_successes_keep_one_card() {
        for mask in 0..8 {
            let mut cfg = store::Config::default();
            let ids = ["abc", "abc@kick", "yt:@abc"];
            let results = [1, 2, 0]
                .into_iter()
                .map(|i| {
                    (
                        i,
                        if mask & (1 << i) != 0 {
                            Ok(row(ids[i]))
                        } else {
                            Err("канал не найден")
                        },
                    )
                })
                .collect();
            let mut errors = [None; 3];
            let d = grouped(results, &cfg, &mut errors);
            assert_eq!(d.is_none(), mask == 0);
            if let Some(d) = d {
                assert_eq!(d.apply(&mut cfg), 1);
            }
            for i in 0..3 {
                assert_eq!(errors[i].is_some(), mask & (1 << i) == 0);
                assert_eq!(
                    cfg.streamers.iter().any(|r| r.login == ids[i]),
                    mask & (1 << i) != 0
                );
            }
            if mask != 0 {
                let owner = &cfg.streamers[0].login;
                assert_eq!(
                    owner,
                    ids[if mask & 2 != 0 {
                        1
                    } else if mask & 4 != 0 {
                        2
                    } else {
                        0
                    }]
                );
                assert!(cfg
                    .streamers
                    .iter()
                    .skip(1)
                    .all(|s| s.linked_to.as_ref() == Some(owner)));
            }
        }
    }
    #[test]
    fn removing_first_keeps_remaining_channels() {
        let mut cfg = store::Config::default();
        let mut d = Dialog::new(vec![row("alex")], false, &cfg);
        d.platforms.rows = vec![row("yt:@alex"),row("alex@kick")];
        d.channels[0] = d.platforms.rows.remove(0);
        assert_eq!(d.apply(&mut cfg), 1);
        assert_eq!(cfg.streamers.len(),2);
        assert_eq!(cfg.streamers[0].login,"yt:@alex");
        assert_eq!(cfg.streamers[1].linked_to.as_deref(),Some("yt:@alex"));
        let mut d = Dialog::new(vec![cfg.streamers[0].clone()],true,&cfg);
        d.channels[0] = d.platforms.rows.remove(0);
        assert_eq!(d.apply(&mut cfg),1);
        assert_eq!(cfg.streamers.len(),2);
        assert!(cfg.streamers.iter().all(|r| r.linked_to.is_none()));
    }
    #[test]
    fn switching_primary_preserves_settings() {
        let mut cfg = store::Config::default();
        let mut kick = row("abc@kick");
        kick.live = Some(Settings::default());
        cfg.streamers.push(kick.clone());
        let mut d = Dialog::new(vec![row("abc")], false, &cfg);
        d.channels[0] = kick.clone();
        assert_eq!(d.apply(&mut cfg),1);
        assert!(cfg.streamers[0].live.is_some());
        cfg.shared_live = true;
        let mut d = Dialog::new(vec![kick], true, &cfg);
        d.shared = false;
        d.inherit = false;
        d.channels[0] = row("yt:@abc");
        assert_eq!(d.apply(&mut cfg),1);
        assert!(!cfg.shared_live);
        assert_eq!(cfg.streamers.len(),2);
        assert!(cfg.streamers.iter().all(|r| r.live.is_some()));
    }
    #[test]
    fn platform_priority_respects_linked_channels() {
        let linked = HashMap::from([("abc".into(),vec![row("other@kick")])]);
        for (mode, first) in [(7,"abc"), (8,"abc"), (9,"yt:@alex")] {
            let mut rows = [row("yt:@alex"),row("abc")];
            sort(&mut rows,&linked,&HashMap::new(),mode,false);
            assert_eq!(rows[0].login,first);
        }
    }
    #[test]
    fn existing_card_not_absorbed() {
        let mut cfg = store::Config::default();
        cfg.shared_live = true;
        cfg.streamers.push(row("abc"));
        let mut errors = [None; 3];
        let d = grouped(
            vec![(0, Ok(row("abc"))), (1, Ok(row("abc@kick")))],
            &cfg,
            &mut errors,
        )
        .unwrap();
        assert!(d.confirm_only && errors[0].is_some());
        assert_eq!(d.apply(&mut cfg), 1);
        assert!(cfg.streamers.iter().all(|s| s.linked_to.is_none()));
    }
    #[test]
    fn stable_card_sort_and_persistence() {
        let mut cfg: store::Config = serde_json::from_str("{}").unwrap();
        assert!(cfg.live_first);
        cfg.streamer_sort = 4;
        cfg.live_first = false;
        let copy: store::Config =
            serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        assert_eq!((copy.streamer_sort, copy.live_first), (4, false));
        let linked = HashMap::from([("beta".into(), vec![row("other@kick")])]);
        let status = HashMap::from([
            (
                "other@kick".into(),
                LiveStatus {
                    live: true,
                    viewers: 120,
                    ..Default::default()
                },
            ),
            (
                "abc".into(),
                LiveStatus {
                    live: true,
                    viewers: 45,
                    ..Default::default()
                },
            ),
        ]);
        for (mode, first, expected) in [
            (0, true, ["abc", "beta", "zzz"]),
            (0, false, ["zzz", "abc", "beta"]),
            (1, false, ["beta", "abc", "zzz"]),
            (2, false, ["abc", "beta", "zzz"]),
            (3, false, ["zzz", "beta", "abc"]),
            (4, true, ["beta", "abc", "zzz"]),
            (5, false, ["abc", "beta", "zzz"]),
            (6, true, ["abc", "beta", "zzz"]),
            (6, false, ["zzz", "abc", "beta"]),
            (8, false, ["beta", "zzz", "abc"]),
        ] {
            let mut rows = [row("zzz"), row("abc"), row("beta")];
            rows[0].watch = false;
            rows[2].watch = false;
            sort(&mut rows, &linked, &status, mode, first);
            assert_eq!(rows.map(|s| s.login), expected);
        }
    }
}
