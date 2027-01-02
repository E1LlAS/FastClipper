//! Подборка клипов и разбор отдельной записи.
use super::*;

const RECORDING_MODES: [&str; 4] = ["Лучшие моменты", "Клипы подряд", "Поиск по тексту", "Вся запись"];
const LENGTHS: [&str; 4] = ["30 с", "1 мин", "2 мин", "5 мин"];
const FORMATS: [&str; 3] = ["9:16", "16:9", "Оба"];
const QUALITY: [&str; 4] = ["480p", "720p", "1080p", "2K"];

// Before a VOD is looked up, its fallback title already contains the localized
// source. Keep that title for queued work, but only show the source once.
fn show_source_label(label: &str, title: &str) -> bool {
    !title.strip_prefix(label).is_some_and(|rest| rest.is_empty() || rest.starts_with(" · "))
}

#[test]
fn recording_source_appears_once_for_pasted_links_and_named_recordings() {
    assert!(!show_source_label("Запись Twitch", "Запись Twitch · 123456789"));
    assert!(!show_source_label("Twitch recording", "Twitch recording · 123456789"));
    assert!(!show_source_label("Запись Kick", "Запись Kick"));
    assert!(show_source_label("Запись Twitch", "Запись TwitchCon"));
    assert!(show_source_label("Запись Twitch", "Вечерний эфир"));
    assert!(show_source_label("Запись Kick", ""));
}

// Keep the values on one axis. Stack every label above its control if a
// longer translation or a wider font leaves too little room for any row.
fn recording_label_width(ui: &Ui, mode: usize, online: bool) -> f32 {
    let rows = [
        (mode == 1, "Длительность части", &LENGTHS[..], 72. + ui.spacing().item_spacing.x),
        (mode != 3, "Формат", &FORMATS[..], 0.),
        (online, "Качество загрузки", &QUALITY[..], 0.),
    ];
    let mut label = 0_f32;
    let mut value = 0_f32;
    for (visible, key, items, extra) in rows {
        if visible {
            let line = ui.painter().layout_no_wrap(crate::t(key).into(), w::f(w::T_TEXT), Color32::WHITE);
            label = label.max(line.size().x.ceil() + w::GAP_S);
            value = value.max(w::seg_width(ui, items) + extra);
        }
    }
    if label + ui.spacing().item_spacing.x + value <= ui.available_width() { label } else { 0. }
}

fn recording_row(ui: &mut Ui, p: &Pal, width: f32, label: &str, value: impl FnOnce(&mut Ui)) {
    if width > 0. {
        ui.horizontal(|ui| {
            w::form_label(ui, p, label, width, false);
            value(ui);
        });
    } else {
        w::label(ui, p, crate::t(label), w::T_TEXT, false);
        value(ui);
    }
}

/// Fit the four labels to the same edges as the title and footer. Each
/// segment is rounded separately, so change its total padding in whole points.
fn mode_strip(room: f32, natural: f32, modes: usize) -> (f32, Option<f32>) {
    let columns = modes as f32;
    let extra = ((room - natural) / columns).floor();
    let padding = 12. + extra * 0.5;
    if padding >= 6. {
        (natural + columns * extra, Some(padding))
    } else {
        (room, None)
    }
}

#[test]
fn recording_modes_share_the_form_edges_without_clipping_labels() {
    for (room, natural) in [(520., 481.), (520., 394.), (476.5, 481.), (379., 492.), (240., 481.)] {
        let (width, padding) = mode_strip(room, natural, RECORDING_MODES.len());
        assert!(width <= room && room - width < RECORDING_MODES.len() as f32);
        match padding {
            Some(pad) => {
                assert!(pad >= 6.);
                assert_eq!(natural + (2. * pad - 24.) * RECORDING_MODES.len() as f32, width);
            }
            None => assert!(room < natural - 12. * RECORDING_MODES.len() as f32),
        }
    }
}

impl App {
    /// Открывает окно сбора клипов зрителей. `only` – из карточки стримера: отмечен только он.
    pub(super) fn ask_ready(&mut self, only: Option<String>) {
        let mut c = self.cfg(|c| c.clone());
        c.streamers.retain(|s| crate::twitch::has_catalog(&s.login));
        if c.streamers.is_empty() {
            self.say_hint(crate::t("Для клипов зрителей добавь стримера с Twitch или Kick."));
            return;
        }
        let remembered: Vec<&String> = if c.ready_remember {
            c.ready_pick
                .iter()
                .filter(|l| c.streamers.iter().any(|s| &s.login == *l))
                .collect()
        } else {
            vec![]
        };
        let list = c
            .streamers
            .iter()
            .map(|s| {
                let on = match &only {
                    Some(o) => &s.login == o,
                    None => remembered.is_empty() || remembered.contains(&&s.login),
                };
                (
                    s.login.clone(),
                    if s.name.is_empty() {
                        s.login.clone()
                    } else {
                        s.name.clone()
                    },
                    on,
                )
            })
            .collect();
        self.ready_dlg = Some(ReadyDlg {
            list,
            period: c.ready_period,
            top: c.ready_top.max(c.ready_keep),
            keep: c.ready_keep,
            quality: c.ready_quality,
            min: c.ready_min,
            remember: c.ready_remember,
            smart: c.ready_smart,
        });
    }

    fn shortlist_option(&self, ui: &mut Ui, p: &Pal, on: &mut bool) -> bool {
        let installed = self.cfg(|c| c.neural_enabled)
            && (self.model_check.state == crate::review::Availability::Ready
                || crate::review::install::installed(&store::tools_dir(), crate::review::install::QWEN)
                    .is_some());
        if installed {
            w::check(ui,p,on,"Отбирать с Qwen до сохранения")
                .on_hover_text(crate::t("Сравнить на этом компьютере до пяти кандидатов на место. В «Клипы» попадут только лучшие. Если оценка недоступна, сработает обычный отбор."));
        } else {
            *on = false;
            if ui
                .link(crate::t("Настроить отбор с Qwen"))
                .on_hover_text(crate::t("Настройки → Нейросети → Оценка клипов и перевод субтитров"))
                .clicked()
            {
                request_dependency_settings(ui.ctx(), SettingsAnchor::Review);
                return true;
            }
        }
        false
    }

    pub(super) fn ready_window(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.ready_dlg.take() else {
            return;
        };
        let (mut go, mut close) = (false, false);
        egui::Modal::new(Id::unique("ready"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22))
            .show(ui.ctx(), |ui| {
                const W: f32 = 760.0;
                const LW: f32 = 230.0;
                ui.set_width(W);
                w::title(ui, p, crate::t("Клипы зрителей"), w::T_TITLE);
                ui.add_space(w::GAP_S);
                let rw = W - LW - w::GAP_L;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = w::GAP_L;
                    // слева стримеры: колонка строго в LW, список столбиком
                    ui.allocate_ui_with_layout(
                        vec2(LW, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            w::glass_group(
                                ui,
                                p,
                                egui::Frame::new()
                                    .fill(p.field)
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(12),
                                |ui| {
                                    ui.set_width(LW - 24.0);
                                    ui.set_min_height(360.0);
                                    ui.horizontal(|ui| {
                                        w::title(ui, p, crate::t("Каналы"), w::T_TEXT);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let all = d.list.iter().all(|x| x.2);
                                                if w::button(
                                                    ui,
                                                    p,
                                                    if all {
                                                        "Снять выбор"
                                                    } else {
                                                        "Выбрать все"
                                                    },
                                                    Kind::Soft,
                                                )
                                                .clicked()
                                                {
                                                    for x in d.list.iter_mut() {
                                                        x.2 = !all;
                                                    }
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(4.0);
                                    crate::frame_ui::scroll_hint(ui);
                                    w::modal_scroll(300.0).id_salt("ready_list").show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width(LW - 30.0);
                                            for x in d.list.iter_mut() {
                                                ui.horizontal(|ui| {
                                                    w::platform_icon(ui, &x.0);
                                                    let name = fit_text(
                                                        ui.painter(),
                                                        crate::kick::slug(&x.1),
                                                        w::f(w::T_TEXT),
                                                        ui.available_width() - 34.,
                                                        false,
                                                    );
                                                    w::check(ui, p, &mut x.2, &name)
                                                        .on_hover_text(crate::kick::slug(&x.0));
                                                });
                                            }
                                        });
                                    });
                                },
                            );
                        },
                    );
                    // справа настройки: подпись над полем, чтобы ничего не вылезало за окно
                    ui.vertical(|ui| {
                        ui.set_width(rw);
                        ui.spacing_mut().slider_width = rw - 70.0;
                        let head = |ui: &mut Ui, t: &str, hint: &str| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(t).font(w::f(w::T_TEXT)).color(p.text));
                                if !hint.is_empty() {
                                    ui.label(egui::RichText::new(hint).font(w::f(w::T_HINT)).color(p.muted));
                                }
                            });
                        };
                        head(ui, crate::t("За какой период"), "");
                        const PERIODS: [&str; 4] = ["LAST_DAY", "LAST_WEEK", "LAST_MONTH", "ALL_TIME"];
                        let mut i = PERIODS.iter().position(|x| *x == d.period).unwrap_or(0);
                        if w::seg(
                            ui,
                            p,
                            "rd_period",
                            &["За сутки", "За неделю", "За месяц", "За всё время"],
                            &mut i,
                        ) {
                            d.period = PERIODS[i].into();
                        }
                        ui.add_space(w::GAP_S);
                        head(ui, crate::t("Проверить на каждом канале"), crate::t("по числу просмотров"));
                        w::slider_u32(ui, &mut d.top, 5, 50, "");
                        ui.add_space(w::GAP_S);
                        head(ui, crate::t("Сохранить с каждого канала"), crate::t("по оценке клипа"));
                        w::slider_u32(ui, &mut d.keep, 1, 20, "");
                        close |= self.shortlist_option(ui, p, &mut d.smart);
                        if d.keep > d.top {
                            d.top = d.keep;
                        }
                        ui.add_space(w::GAP_S);
                        head(ui, crate::t("Качество видео"), "");
                        let q = [480, 720, 1080, 1440, 0];
                        let mut i = q.iter().position(|x| *x == d.quality).unwrap_or(4);
                        if w::seg(ui, p, "rd_qual", &["480", "720", "1080", "2K", "Лучшее"], &mut i) {
                            d.quality = q[i];
                        }
                        ui.add_space(w::GAP_S);
                        head(ui, crate::t("Минимальная оценка"), "");
                        w::slider_u32(ui, &mut d.min, 0, 90, "");
                        let g = crate::score::grade(d.min as i32);
                        let gt = if d.min == 0 {
                            crate::t("Любая оценка").to_string()
                        } else {
                            crate::tf!("От {} из 100 · {g} и выше", d.min)
                        };
                        ui.label(
                            egui::RichText::new(gt)
                                .font(w::f(w::T_HINT))
                                .color(w::grade_color(p, g)),
                        );
                        if d.min >= 70 && d.period == "LAST_DAY" {
                            ui.label(
                                egui::RichText::new(crate::t("Если клипов мало, увеличь период или снизь оценку."))
                                    .font(w::f(w::T_HINT))
                                    .color(w::grade_color(p, "Средний")),
                            );
                        }
                        ui.add_space(w::GAP_S);
                        ui.separator();
                        let n = d.list.iter().filter(|x| x.2).count() as u32;
                        if n == 0 {
                            ui.label(
                                egui::RichText::new(crate::t("Выбери хотя бы один канал"))
                                    .font(w::fb(w::T_TEXT))
                                    .color(p.muted),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(crate::tf!(
                                    "Каналов — {n}  ·  Проверю до {}  ·  Сохраню до {}",
                                    n * d.top,
                                    n * d.keep
                                ))
                                .font(w::fb(w::T_TEXT))
                                .color(p.text),
                            );
                            let mb = match d.quality {
                                480 => 5,
                                720 => 10,
                                1080 => 20,
                                _ => 25,
                            } * n
                                * d.top;
                            let size = crate::transfer::size(mb as u64 * 1_000_000);
                            let min = ((n * d.top * 5) as f32 / 60.0).ceil().max(1.0) as u32;
                            ui.label(
                                egui::RichText::new(crate::tf!(
                                    "На время проверки понадобится около {size} · ≈ {min} мин"
                                ))
                                .font(w::f(w::T_HINT))
                                .color(p.muted),
                            );
                        }
                    });
                });
                ui.add_space(w::GAP_L);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), w::CTL_H),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let any = d.list.iter().any(|x| x.2);
                        if w::button_dim(ui, p, "Собрать", Kind::Accent, any, false).clicked() && any {
                            go = true;
                        }
                        if w::button(ui, p, "Отмена", Kind::Soft).clicked()
                            || ui.input(|i| i.key_pressed(Key::Escape))
                        {
                            close = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            w::check(ui, p, &mut d.remember, "Запомнить каналы");
                        });
                    },
                );
            });
        if go {
            let logins: Vec<String> = d.list.iter().filter(|x| x.2).map(|x| x.0.clone()).collect();
            self.set_cfg(|c| {
                c.ready_period = d.period.clone();
                c.ready_top = d.top;
                c.ready_keep = d.keep;
                c.ready_smart = d.smart;
                c.ready_quality = d.quality;
                c.ready_min = d.min;
                c.ready_remember = d.remember;
                c.ready_pick = if d.remember { logins.clone() } else { vec![] };
            });
            self.collect_ready(logins);
        } else if !close {
            self.ready_dlg = Some(d);
        }
    }

    /// Собрать клипы зрителей у этих стримеров.
    pub(super) fn collect_ready(&mut self, logins: Vec<String>) {
        if logins.is_empty() {
            self.say_hint(crate::t("Сначала добавь канал в панели «Стримеры»."));
            return;
        }
        self.say(if logins.len() == 1 {
            crate::tf!("Собираю клипы зрителей · {}", crate::kick::show(&logins[0]))
        } else {
            crate::t("Собираю клипы зрителей на выбранных каналах…").to_string()
        });
        self.eng.fetch_ready(logins);
    }

    pub(super) fn ask_recording(&mut self, source: RecordingSource, title: String, duration: Option<f64>) {
        #[cfg(fc_creator)]
        if let Err(message) = source.check_import() {
            self.say_hint(message);
            return;
        }
        self.cancel_editor_open();
        let probe = if let RecordingSource::FileOrUrl(path) = &source {
            if !path.starts_with("http") && !self.video_tools.missing() {
                let id = rand::random::<u64>();
                let path = path.clone();
                let tx = self.eng.tx.clone();
                std::thread::spawn(move || {
                    let duration = crate::ff::video_duration_hint(&path).unwrap_or(0.0);
                    let voices = crate::ff::editor_info(&path).2;
                    let _ = tx.send(Event::RecordingMetadata(id, duration, voices));
                });
                Some(id)
            } else {
                None
            }
        } else {
            None
        };
        let mode = if matches!(&source, RecordingSource::FileOrUrl(path) if !path.starts_with("http")) {
            3
        } else {
            0
        };
        let pending = crate::engine::pending_recording(&source);
        let mode = if pending.is_some() || self.eng.is_busy() || self.export_panel.recordings.active() > 0 {
            0
        } else { mode };
        self.recording_dlg = Some(RecordingDlg {
            from_queue: false,
            continuing: pending.is_some(),
            pending,
            source,
            title,
            duration: duration.filter(|n| *n > 0.0),
            probe,
            voices: vec![],
            voice: 0,
            cfg: self.eng.cfg(),
            mode,
            seconds: 60,
            advanced: false,
            transfer: None,
        });
    }

    pub(super) fn recording_window(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.recording_dlg.take() else {
            return;
        };
        let online = d.online();
        let worker_busy = self.eng.is_busy();
        let busy = worker_busy || self.export_panel.recordings.active() > 0;
        let mut transcript = false;
        let mut activity = None;
        let mut ready = true;
        let (mut go, mut cancel) = (false, false);
        let area = ui.ctx().content_rect().size();
        let tight = area.y < 440. || area.x < 520.;
        let margin = if tight { 12 } else { 22 };
        let gap = if tight { 0. } else { w::GAP_S };
        let modal = egui::Modal::new(Id::unique("recording"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(margin)).show(ui.ctx(), |ui| {
            let room = (area.x - 2. * margin as f32 - 20.).clamp(240., 520.);
            let modes = if d.from_queue { &RECORDING_MODES[..2] } else { &RECORDING_MODES[..] };
            let (width, padding) = mode_strip(room, w::seg_width(ui, modes), modes.len());
            ui.set_width(width);
            let heading = if d.from_queue { crate::t("Добавить запись") } else { crate::t("Разобрать видео") };
            w::title(ui, p, heading, w::T_TITLE);
            let source_label = match &d.source {
                RecordingSource::Twitch(id) if crate::kick::is_vod(id) => crate::t("Запись Kick"),
                RecordingSource::Twitch(_) => crate::t("Запись Twitch"),
                RecordingSource::YouTube(_) => "YouTube",
                RecordingSource::FileOrUrl(_) if online => crate::t("Ролик по ссылке"),
                RecordingSource::FileOrUrl(_) => crate::t("Файл"),
            };
            ui.horizontal(|ui| {
                if show_source_label(source_label, &d.title) {
                    w::label(ui, p, source_label, w::T_HINT, true);
                }
                let duration = d.duration.map(fmt_len);
                let reserve = duration.as_ref().map_or(0., |s| {
                    ui.painter().layout_no_wrap(s.clone(), w::f(w::T_HINT), p.muted).size().x.ceil()
                        + ui.spacing().item_spacing.x
                });
                let title = fit_text(ui.painter(), &d.title, w::f(w::T_HINT), ui.available_width() - reserve, false);
                w::label(ui, p, title, w::T_HINT, true).on_hover_text(&d.title);
                if let Some(duration) = duration {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        w::label(ui, p, duration, w::T_HINT, true);
                    });
                }
            });
            ui.add_space(gap);
            let old_mode=d.mode;
            if let Some(padding) = padding {
                w::seg_stationary(ui, p, "recording_mode", modes, &mut d.mode, padding);
            } else {
                egui::ComboBox::from_id_salt("recording_mode_compact")
                    .width(width)
                    .truncate()
                    .selected_text(crate::t(modes[d.mode.min(modes.len() - 1)]))
                    .show_combo(ui, |ui| {
                        for (i, label) in modes.iter().copied().enumerate() {
                            ui.fc_value(&mut d.mode, i, crate::t(label));
                        }
                    });
            }
            if old_mode==0 && d.mode!=0 && d.continuing {
                d.cfg=self.eng.cfg();
                d.transfer=None;
            }
            if d.mode == 2 { transcript=true; return; }
            ui.add_space(gap);
            crate::frame_ui::scroll_hint(ui);
            // Объём виден рядом с кнопкой запуска и не уезжает за край
            // даже в развёрнутых параметрах на небольшом экране.
            let footer = if !online { 0. } else if d.mode == 0 { 48. } else { 24. };
            let reserve = (if tight { 185. } else { 235. }) + footer + if busy { 24. } else { 0. };
            w::modal_scroll((area.y - reserve).max(w::CTL_H)).id_salt("recording_controls").show(ui, |ui| {
                if d.mode==0 && let Some(previous)=&d.pending {
                    w::wrap(ui,p,previous.label(),w::T_TEXT,false);
                    if w::check(ui,p,&mut d.continuing,"Продолжить с сохранёнными параметрами").changed() {
                        d.cfg=self.eng.cfg();
                        d.transfer=None;
                    }
                    if d.continuing {
                        let voice=previous.apply(&mut d.cfg);
                        if let Some(i)=voice {
                            d.voice=i;
                            if d.probe.is_none() && d.analysis_track()!=Some(i) {
                                ready=false;
                                w::wrap(ui,p,crate::t("Дорожка недоступна. Начни разбор заново."),w::T_HINT,true);
                            }
                        }
                        let mut text=crate::tf!("Лимит клипов · {} · {} с до и {} с после",d.cfg.vod_top,d.cfg.pre,d.cfg.post);
                        if let Some(i)=voice {text.push_str(&crate::tf!(" · дорожка {}",i+1));}
                        if d.cfg.smart_selection {text.push_str(" · Qwen");}
                        w::wrap(ui,p,text,w::T_HINT,true);
                        return;
                    }
                    w::wrap(ui,p,crate::t("Новый разбор заменит сохранённый прогресс. Уже готовые клипы останутся."),w::T_HINT,true);
                }
                d.voice_picker(ui, p);
                if !d.from_queue {
                    ui.horizontal_wrapped(|ui|{
                        let map = w::button_dim(ui, p, "Тепловая карта", Kind::Soft, d.probe.is_none(), false)
                            .on_disabled_hover_text(crate::t("Проверяю звуковые дорожки…"))
                            .on_hover_text(crate::t("Пики, отметки и выделение диапазона. Для онлайн-записи нужен звук."));
                        if d.probe.is_none() && map.clicked() { activity=Some(false); }
                        if w::button(ui,p,"Добавить в индекс",Kind::Soft).on_hover_text(crate::t("Искать фразы в этой и других записях")).clicked(){activity=Some(true);}
                    });
                }
                ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(90.0);
                let label_width = recording_label_width(ui, d.mode, online);
                let cfg = &mut d.cfg;
                if d.mode == 0 {
                    w::label(ui, p, crate::t("Максимум клипов"), w::T_TEXT, false);
                    w::slider_u32(ui, &mut cfg.vod_top, 1, 100, "");
                    cancel |= self.shortlist_option(ui,p,&mut cfg.smart_selection);
                    if cfg.smart_selection {
                        w::wrap(ui,p,crate::tf!("До {} временных проб. Их загрузка и оценка займут дополнительное время.",cfg.vod_top.saturating_mul(5)),w::T_HINT,true);
                    }
                    if w::button(ui, p, if d.advanced { "Скрыть параметры поиска" } else { "Параметры поиска" }, Kind::Soft).clicked() {
                        d.advanced = !d.advanced;
                    }
                    if d.advanced {
                    let threshold = if cfg.min_score == 0 { crate::t("любая оценка") } else { crate::t(crate::score::grade(cfg.min_score as i32)) };
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, crate::t("Минимальная оценка"), w::T_TEXT, false);
                        let hint = if cfg.min_score == 0 { threshold.to_string() } else { crate::tf!("{threshold} и выше") };
                        w::label(ui, p, hint, w::T_HINT, true);
                    });
                    ui.horizontal(|ui| { w::slider_u32(ui, &mut cfg.min_score, 0, 90, ""); w::help(ui,p,"С оценкой 45 останутся моменты от 45 баллов из 100. Укажи 0, чтобы снять ограничение."); });
                        w::label(ui, p, crate::t("Чувствительность"), w::T_TEXT, false);
                        w::slider_u32(ui, &mut cfg.sensitivity, 1, 5, "");
                        ui.horizontal_wrapped(|ui| {
                            w::label(ui, p, crate::t("До момента"), w::T_TEXT, false);
                            crate::w::number(ui,egui::DragValue::new(&mut cfg.pre).range(3..=60).suffix(crate::t(" с")));
                            w::label(ui, p, crate::t("После"), w::T_TEXT, false);
                            crate::w::number(ui,egui::DragValue::new(&mut cfg.post).range(3..=30).suffix(crate::t(" с")));
                        });
                        w::check(ui, p, &mut cfg.context, "Захватить фразу и реакцию целиком")
                            .on_hover_text(crate::t("С распознаванием речи проверю, не оборвалась ли фраза. При отборе с Qwen учту и соседнюю реплику, если в ней завязка или развязка шутки. Запас до 8 с с каждой стороны."));
                    }
                } else if d.mode == 1 {
                    recording_row(ui, p, label_width, "Длительность части", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            w::number(ui, egui::DragValue::new(&mut d.seconds).range(1..=3600).suffix(crate::t(" с")));
                            let presets = [30, 60, 120, 300];
                            let mut preset = presets.iter().position(|&s| s == d.seconds).unwrap_or(presets.len());
                            let remaining = ui.available_width();
                            let natural = w::seg_width(ui, &LENGTHS);
                            let padding = (12. + ((remaining - natural) / 8.).floor()).clamp(6., 12.);
                            if w::seg_stationary(ui, p, "recording_seconds", &LENGTHS, &mut preset, padding) {
                                d.seconds = presets[preset];
                            }
                        });
                    });
                    let details = slice_summary(d.duration, d.seconds);
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 0.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if label_width > 0. {
                            ui.add_space(label_width + ui.spacing().item_spacing.x);
                        }
                        w::wrap(ui, p, details, w::T_HINT, true);
                    });
                } else {
                    w::wrap(ui,p,if online {
                        crate::t("Видео скачается в папку «Записи» и откроется в редакторе.")
                    } else {
                        crate::t("Оригинал останется на месте. Монтаж сохранится отдельным файлом.")
                    },w::T_TEXT,false);
                    if !online { return; }
                }
                ui.separator();
                if d.mode != 3 {
                    recording_row(ui, p, label_width, "Формат", |ui| {
                        let formats = ["vertical", "horizontal", "both"];
                        let mut format = formats.iter().position(|f| *f == cfg.format).unwrap_or(1);
                        if w::seg_fit(ui, p, "recording_format", &FORMATS, &mut format) {
                            cfg.format = formats[format].into();
                        }
                    });
                }
                if online {
                    recording_row(ui, p, label_width, "Качество загрузки", |ui| {
                        let qualities = [480, 720, 1080, 1440];
                        let mut quality = qualities.iter().position(|q| *q == cfg.quality).unwrap_or(2);
                        if w::seg_fit(ui, p, "recording_quality", &QUALITY, &mut quality) {
                            cfg.quality = qualities[quality];
                        }
                    });
                }
            });
            ui.add_space(gap);
            if online { ready &= d.transfer_hint(ui,p); }
            let probing = d.mode == 0 && d.probe.is_some();
            let queued_mode = matches!(d.mode, 0 | 1);
            if queued_mode && self.export_panel.recordings.contains(&d.source) {
                ready = false;
                w::wrap(ui, p, crate::t("Эта запись уже в очереди."), w::T_HINT, true);
            } else if probing {
                ready = false;
                w::wrap(ui, p, crate::t("Проверяю звуковые дорожки…"), w::T_HINT, true);
            } else if busy && queued_mode {
                w::wrap(ui, p, self.export_panel.recordings.next_hint(d.from_queue), w::T_HINT, true);
            } else if worker_busy {
                ready = false;
                w::wrap(ui, p, crate::t("Дождись завершения текущей задачи."), w::T_HINT, true);
            }
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let action = match d.mode {
                    0 | 1 if busy || d.from_queue => "В очередь",
                    0 if d.continuing => "Продолжить разбор",
                    0 if d.pending.is_some() => "Начать заново",
                    0 => "Найти моменты",
                    1 => "Нарезать",
                    _ if online && !d.transfer.as_ref().is_some_and(|t| t.result == Some(Transfer::Cached)) => "Скачать и открыть",
                    _ => "Открыть в редакторе",
                };
                let compact_cancel = ui.available_width() < w::button_width(ui, action)
                    + w::button_width(ui, "Отмена") + ui.spacing().item_spacing.x;
                go = w::button_dim(ui, p, action, Kind::Accent, ready, false).clicked() && ready;
                cancel |= w::button_compact(ui, p, "Отмена", Kind::Soft, compact_cancel).clicked();
            });
        });
        let track = d.analysis_track();
        if let Some(index) = activity {
            self.activity
                .open_source(&self.eng, d.source, d.title, index, track);
        } else if transcript {
            use crate::transcript::Source;
            let source = match d.source {
                RecordingSource::Twitch(id) => Source::Twitch(id),
                RecordingSource::YouTube(url) => Source::YouTube(url),
                RecordingSource::FileOrUrl(src) => Source::FileOrUrl(src),
            };
            let bytes = match d.transfer.as_mut().and_then(TransferEstimate::poll) {
                Some(Transfer::Video { bytes, .. }) => Some(bytes),
                _ => None,
            };
            self.transcript_dlg = Some(
                crate::transcript::Dialog::new(source, d.title, &d.cfg).with_download_info(d.duration, bytes),
            );
        } else if go && d.mode == 3 && !online {
            if let RecordingSource::FileOrUrl(file) = d.source {
                self.open_local_video(file);
            }
        } else if go && d.mode == 3 {
            self.say(crate::t("Открываю полную запись…"));
            crate::full_recording::open(&self.eng, d.source, d.cfg);
        } else if go {
            if let Err(message) = self.queue_recording(&d, track) {
                self.say_err(message);
                self.recording_dlg = Some(d);
            } else if d.from_queue {
                self.export_panel.focus_recordings();
            }
        } else if !cancel && !modal.should_close() {
            self.recording_dlg = Some(d);
        } else if d.from_queue {
            self.export_panel.focus_recordings();
        }
    }
}
