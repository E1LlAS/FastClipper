//! Верхняя панель, уведомления и состояние главного окна.
use super::*;

const NAV_CLEARANCE: f32 = 12.;
const MIN_TAB_PAD: f32 = 6.;

#[derive(Debug)]
struct HeaderLayout {
    settings_compact: bool,
    queue_width: f32,
    pad: f32,
    start: f32,
    room: f32,
}

// Measure from the window centre in both directions. Neither the active
// route nor the live number of exports participates in these calculations.
fn header_layout(width: f32, left: f32, native: f32, settings: f32, queue: (f32, f32), gap: f32) -> HeaderLayout {
    let mid = width / 2.;
    let sides = (2 * TAB_ORDER.len()) as f32;
    let min_row = native - (12. - MIN_TAB_PAD) * sides;
    let limit = mid - min_row / 2.;
    let (label, full) = queue;
    let settings_compact = settings + gap + NAV_CLEARANCE + label > limit;
    let fixed = (if settings_compact { w::CTL_H + 4. } else { settings }) + gap + NAV_CLEARANCE;
    let queue_width = if limit < fixed + label {
        crate::export_queue::Panel::NAV_WIDTH
    } else {
        // Keep 10 pt around tab labels when possible, then grow the queue.
        (mid - (native - 2. * sides) / 2. - fixed).floor().clamp(label, full)
    };
    let right = fixed + queue_width;
    let room = (width - left - right).max(0.);
    let symmetric = width - 2. * left.max(right);
    let pad = (12. - (native - symmetric).max(0.) / sides).floor();
    let row_width = native - (12. - pad) * sides;
    HeaderLayout { settings_compact, queue_width, pad, start: mid - row_width / 2., room }
}

#[test]
fn navigation_remains_centered_with_translated_labels_and_full_counters() {
    use crate::i18n::{self, Language};
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    for language in [Language::En, Language::Ru] {
        i18n::set(language);
        for scale in [0.9309, 1., 1.2059, 1.25, 1.5, 1.75, 2.] {
            ctx.set_pixels_per_point(scale);
            ctx.run_ui(Default::default(), |ui| {
                let row = TAB_ORDER.iter().map(|&i| TABS[i]).collect::<Vec<_>>();
                let native = w::seg_width(ui, &row);
                let settings = w::button_width(ui, "Настройки");
                let queue = crate::export_queue::Panel::nav_widths(ui);
                for width in [1100., 1127.8, 1189., 1216., 1360., 1920., 2560., 3840.] {
                    let width = width - 32.;
                    for left in [108., 224., 248.] {
                        let nav = header_layout(width, left, native, settings, queue, 8.);
                        assert!(nav.pad >= MIN_TAB_PAD, "{width} {scale} {left} {nav:?} native={native}");
                        let end = nav.start + native - 2. * row.len() as f32 * (12. - nav.pad);
                        assert!(((nav.start + end - width) * scale).abs() <= 0.1);
                        assert!(nav.start >= left - 0.1);
                        assert!(!nav.settings_compact, "{width} {scale} {nav:?}");
                        assert!(nav.queue_width >= queue.0);
                        assert!(end + NAV_CLEARANCE + nav.queue_width + 8. + settings <= width + 0.1);
                    }
                }
            }).textures_delta.clear();
        }
    }
}

impl App {
    /// One global navigation row; its rectangle, slot order and presentation
    /// are functions of viewport and font only, never of the chosen route.
    pub(super) fn main_navigation(&mut self, root: &mut Ui, p: &Pal, now: f64, streams: bool, fill: egui::Color32) {
        egui::Panel::top("global_main_navigation")
            .exact_size(54.)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: 11,
                bottom: 9,
            }))
            .show(root, |ui| {
                if p.glass {
                    let chrome = ui.max_rect().expand2(vec2(16., 12.));
                    w::paint_glass_backdrop(ui.painter(), chrome, p);
                }
                w::fixed_route_icons(ui, |ui| {
                    ui.horizontal(|ui| {
                        let width = ui.available_width();
                        let origin = ui.next_widget_position();
                        let (logo_box, _) = ui.allocate_exact_size(Vec2::splat(32.), Sense::hover());
                        let mut mascot = ui.new_child(
                            egui::UiBuilder::new()
                                .scope_id(Id::unique("main_mascot_fixed"))
                                .max_rect(logo_box)
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                        );
                        // Leave room for his hands/props just as on the body overlay.
                        mascot.set_clip_rect(ui.ctx().content_rect());
                        // Export and editor jobs don't send Engine::Busy.
                        let working = self.busy || self.eng.exports.is_busy()
                            || self.editor.background_jobs_active() || self.activity.active();
                        if ui.input(|i| !i.focused || i.viewport().minimized == Some(true)
                            || i.viewport().occluded == Some(true)) {
                            self.last_clip_at = None;
                        }
                        crate::logo::active_logo(&mut mascot, p, 32., now, working, self.last_clip_at);
                        ui.add_space(10.);
                        if w::tg_button(ui, p, 32.).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(TG_CHANNEL));
                        }

                        // Configured OBS controls keep the same width when the buffer starts.
                        let row: Vec<&str> = TAB_ORDER.iter().map(|&i| TABS[i]).collect();
                        let native = w::seg_width(ui, &row);
                        let narrow_streamers = self.streamers_in_drawer(ui.ctx().content_rect().width());
                        let stream_overlay = narrow_streamers || self.cfg(|c| c.streamers_collapsed);
                        let gap = ui.spacing().item_spacing.x;
                        let full_stream = w::button_width(ui, "Стримеры");
                        let min_tabs = native - (12. - MIN_TAB_PAD) * 2. * row.len() as f32;
                        let left_budget = (width - min_tabs) / 2.;
                        let slack = left_budget - (ui.next_widget_position().x - origin.x)
                            - if stream_overlay { full_stream + gap } else { 0. } - gap - NAV_CLEARANCE;
                        if self.cfg(|c| c.show_obs_button)
                            && let Some(cmd) =
                                self.obs_quick.nav(ui, p, &mut self.studio_link, &self.eng, slack)
                        {
                            match cmd {
                                crate::studio_link::QuickAction::Edit(id) => self.open_replay_clip(&id, now),
                                crate::studio_link::QuickAction::Hide => {
                                    self.set_cfg(|c| c.show_obs_button = false);
                                    self.obs_button_hidden_notice(now);
                                    ui.ctx().request_repaint();
                                }
                            }
                        }
                        // Keep the same slot on routes without the drawer button.
                        let compact_stream = ui.next_widget_position().x - origin.x + full_stream + gap
                            + NAV_CLEARANCE > left_budget;
                        let stream_width = if !stream_overlay { 0. }
                            else if compact_stream { w::CTL_H + 4. } else { full_stream };
                        let (stream_slot, _) =
                            ui.allocate_exact_size(vec2(stream_width, w::CTL_H), Sense::hover());
                        if streams {
                            let mut stream = ui.new_child(
                                egui::UiBuilder::new()
                                    .scope_id(Id::unique("header_streamers_button"))
                                    .max_rect(stream_slot)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            let r = w::button_compact(&mut stream, p, "Стримеры", Kind::Soft, compact_stream)
                                .on_hover_text(if narrow_streamers {
                                    crate::t("Открыть список стримеров, не сжимая рабочую область")
                                } else {
                                    crate::t("Развернуть панель стримеров")
                                });
                            if std::mem::take(&mut self.compact_streamers_refocus) {
                                r.request_focus();
                            }
                            if r.clicked() {
                                if narrow_streamers {
                                    self.compact_streamers_open = true;
                                } else {
                                    self.set_cfg(|cfg| cfg.streamers_collapsed = false);
                                    ui.ctx().request_repaint();
                                }
                            }
                        }
                        let begin = ui.next_widget_position().x;
                        let HeaderLayout { settings_compact, queue_width, pad, start, room } =
                            header_layout(width, begin - origin.x + NAV_CLEARANCE - gap, native,
                                w::button_width(ui, "Настройки"), crate::export_queue::Panel::nav_widths(ui), gap);
                        let mut next = TAB_ORDER
                            .iter()
                            .position(|&i| i == self.tab)
                            .unwrap_or(TAB_ORDER.len());
                        if pad >= MIN_TAB_PAD {
                            ui.add_space((origin.x + start - begin).max(0.));
                            if w::seg_stationary(ui, p, "tabs", &row, &mut next, pad) {
                                self.go_tab(TAB_ORDER[next], now);
                            }
                        } else {
                            let before = self.tab;
                            let combo_width = (room - 7.).clamp(74., 230.);
                            let centered = (origin.x + width / 2. - combo_width / 2. - begin)
                                .clamp(0., (room - combo_width - 7.).max(0.));
                            ui.add_space(centered);
                            let combo = egui::ComboBox::from_id_salt("narrow_tabs")
                                .selected_text(crate::t(TABS[before]))
                                .width(combo_width)
                                .show_combo(ui, |ui| {
                                    for tab in TAB_ORDER.iter().copied().chain([SETTINGS_TAB]) {
                                        if w::menu_icon_label(ui, p, before == tab, TABS[tab]).clicked() {
                                            self.go_tab(tab, now);
                                        }
                                    }
                                })
                                .response;
                            combo.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::ComboBox,
                                    true,
                                    crate::tf!("Раздел: {}", crate::t(TABS[before])),
                                )
                            });
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let on = self.tab == SETTINGS_TAB;
                            if w::button_compact(
                                ui,
                                p,
                                "Настройки",
                                if on { Kind::Accent } else { Kind::Soft },
                                settings_compact,
                            )
                            .clicked()
                                && !on
                            {
                                self.go_tab(SETTINGS_TAB, now);
                            }
                            self.export_panel.nav(ui, p, &self.eng.exports, queue_width);
                        });
                    })
                });
            });
    }

    /// Плашка с итогом действия: по центру под карточкой вкладки, сама гаснет через несколько секунд.
    pub(super) fn obs_button_hidden_notice(&mut self, now: f64) {
        self.toast = Some(Toast {
            text: crate::t("Кнопка скрыта. Вернуть её можно в «Настройки → OBS Studio».").into(),
            kind: 0,
            t0: now,
            action: Some(ToastAction::RestoreObsButton),
        });
    }

    pub(super) fn show_toast(&mut self, ctx: &egui::Context, p: &Pal, now: f64) {
        let Some(t) = &self.toast else { return };
        let age = now - t.t0;
        // с кнопкой плашка висит дольше: до неё надо успеть дотянуться
        let life = if t.action.is_some() {
            TOAST_SEC * 2.0
        } else if t.kind == 2 {
            TOAST_SEC * 1.4
        } else {
            TOAST_SEC
        };
        if age > life {
            self.toast = None;
            return;
        }
        let k = w::ease_out((age / 0.18) as f32).min(((life - age) / 0.35).clamp(0.0, 1.0) as f32);
        let (l, r) = if self.card_x.1 > 0.0 {
            self.card_x
        } else {
            (300.0, ctx.content_rect().right())
        };
        let bottom = if self.card_y.1 > 0.0 {
            self.card_y.1
        } else {
            ctx.content_rect().bottom() - 40.0
        };
        // плашка лежит на нижнем крае карточки, поверх строки состояния: кнопки и список она не закрывает
        // пока идёт работа, справа внизу стоят проценты и «Стоп»: плашка сдвигается левее и их не закрывает
        let r = if self.busy && self.transfer.is_none() { (r - 370.0).max(l + 320.0) } else { r };
        let anchor = pos2(
            (l + r) / 2.0,
            if self.busy && self.transfer.is_some() { bottom - 6. } else { (bottom + 42.0).min(ctx.content_rect().bottom() - 6.0) },
        );
        let (act, close) = w::toast(
            ctx,
            p,
            anchor,
            (r - l - 40.0).clamp(240.0, 620.0),
            &t.text,
            t.kind,
            t.action.as_ref().map(ToastAction::label),
            k,
        );
        if act {
            if let Some(action) = self.toast.take().and_then(|t| t.action) {
                let tab = match action {
                    ToastAction::Tab(_, tab) => tab,
                    ToastAction::VideoTools => {
                        self.export_panel.open = false;
                        request_dependency_settings(ctx, SettingsAnchor::VideoTools);
                        return;
                    }
                    ToastAction::RestoreObsButton => {
                        self.set_cfg(|c| c.show_obs_button = true);
                        ctx.request_repaint();
                        return;
                    }
                    ToastAction::ExportQueue => {
                        self.export_panel.focus_exports();
                        ctx.request_repaint();
                        return;
                    }
                    ToastAction::ShowExport(file) => {
                        if std::path::Path::new(&file).is_file() {
                            reveal(&file);
                        } else {
                            self.say_hint(crate::t("Не удалось найти готовый файл. Проверь папку экспорта."));
                        }
                        return;
                    }
                    ToastAction::Replay(id) => {
                        self.open_replay_clip(&id, now);
                        return;
                    }
                };
                if tab == VIDEO_TAB {
                    self.show_video_clips(ORIGINAL);
                } else if tab == 0 {
                    if self.lists[0].kind != ALL {
                        self.lists[0].kind = ORIGINAL;
                    }
                    self.lists[0].search.clear();
                }
                self.go_tab(tab, now);
            }
        } else if close {
            self.toast = None;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(if k < 1.0 { 16 } else { 200 }));
    }

    fn open_replay_clip(&mut self, id: &str, now: f64) {
        // Resolve at click time. The user may have deleted or renamed a clip
        // while the banner was on screen. Never reinsert a stale snapshot.
        let result = self.store.try_lock().ok().map(|store| {
            store
                .clips
                .iter()
                .find(|c| c.id == id && (c.source == "OBS" || c.rest.get("manual_replay").and_then(|v| v.as_bool())==Some(true)))
                .cloned()
        });
        match result {
            Some(Some(clip)) => {
                self.obs_quick.close();
                self.open_editor(Some(clip), now);
            }
            Some(None) => self.say_hint(crate::t("Этого повтора уже нет в библиотеке.")),
            None => self.say_hint(crate::t("Библиотека обновляется. Повтори попытку через секунду.")),
        }
    }

    pub(super) fn statusbar(&mut self, ui: &mut Ui, p: &Pal, quiet: bool, snow: bool) {
        let fill = if snow { egui::Color32::TRANSPARENT } else { p.bg };
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin {
                left: 18,
                right: 18,
                top: 4,
                bottom: if snow { w::winter::GUTTER as i8 } else { 10 },
            }))
            .show_separator_line(false)
            .show(ui, |ui| {
                w::paint_glass_backdrop(ui.painter(), ui.max_rect().expand2(vec2(18., 10.)), p);
                ui.horizontal(|ui| {
                    let busy = self.busy || (self.progress > 0.001 && self.progress < 0.999);
                    let t = ui.ctx().animate_bool_with_time(Id::unique("busy"), busy, 0.25);
                    if self.busy && let Some((title,data)) = &self.transfer {
                        if crate::transfer::ui::footer(ui, p, title, *data, self.eng.stopped(), snow) {
                            self.eng.cancel();
                        }
                        return;
                    }
                    let right = if t > 0.01 { 360.0 * t } else { 0.0 };
                    let mut status_width = ui.available_width() - right;
                    if snow {
                        let row = Rect::from_min_size(ui.next_widget_position(), vec2(status_width, 22.));
                        let safe = w::winter::status_space(ui, row, 472.);
                        ui.add_space((safe.left() - row.left()).max(0.));
                        status_width = safe.width();
                    }
                    let (ir, _) = ui.allocate_exact_size(vec2(16.0, 22.0), Sense::hover());
                    // в редакторе строка молчит, пока нечего сказать: тогда и значка нет
                    if self.toast.is_none() && !(self.status.is_empty() && quiet) {
                        w::icon(ui, ir.center(), '\u{e2ce}', 15.0, p.muted);
                    }
                    let wv = (ui.available_width() - right).min(status_width - 24.).max(100.0);
                    ui.allocate_ui_with_layout(
                        vec2(wv, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_size(vec2(wv, 22.0));
                            if self.video_tools_link(ui, p, wv) {
                                return;
                            }
                            // пока ничего не случилось, строка говорит, что программа делает сейчас; в редакторе она молчит
                            let hint = if p.festive {
                                w::winter::hint(ui)
                            } else {
                                String::new()
                            };
                            let (primary, extra) = footer_messages(&self.status, &hint, busy, self.toast.is_some());
                            let idle = if primary.is_some() || quiet {
                                String::new()
                            } else {
                                let (all, on) = self.cfg(|c| {
                                    let visible = c.streamers.iter().filter(|s| crate::youtube_live::can_watch(&s.login));
                                    (visible.clone().count(), visible.filter(|s| s.watch).count())
                                });
                                match (all, on) {
                                    (0, _) => crate::t("Чтобы включить автоклипы, добавь канал в разделе «Стримеры».")
                                        .to_string(),
                                    (_, 0) => crate::t("Автоклипы выключены").to_string(),
                                    (1, 1) => crate::t("Автоклипы включены").to_string(),
                                    _ => crate::tf!("Каналы с автоклипами · {on} из {all}"),
                                }
                            };
                            let show = |ui: &mut Ui, text: &str| {
                                let label = egui::Label::new(
                                    egui::RichText::new(text).font(w::f(w::T_HINT)).color(p.muted),
                                ).truncate();
                                if snow && !text.is_empty() {
                                    w::winter::status_label(ui, label, p.bg);
                                } else {
                                    ui.add(label);
                                }
                            };
                            show(ui, primary.unwrap_or(&idle));
                            // Successes and errors stay in self.status after
                            // their toast expires. Share only unused space.
                            if let Some(extra) = extra {
                                let width = ui.painter().layout_no_wrap(
                                    extra.to_owned(), w::f(w::T_HINT), p.muted,
                                ).size().x;
                                if ui.available_width() >= width + 24. {
                                    ui.add_space(20.);
                                    show(ui, extra);
                                }
                            }
                        },
                    );
                    if t > 0.01 {
                        ui.multiply_opacity(t);
                        ui.label(
                            egui::RichText::new(crate::tf!("Этап · {:.0}%", self.progress * 100.0))
                                .font(w::f(w::T_HINT))
                                .color(p.muted),
                        );
                        let (r, _) = ui.allocate_exact_size(vec2(140.0, 22.0), Sense::hover());
                        let bar = Rect::from_center_size(r.center(), vec2(140.0, 6.0));
                        ui.painter().rect_filled(bar, CornerRadius::same(3), p.soft);
                        let shown = ui
                            .ctx()
                            .animate_value_with_time(Id::unique("prog"), self.progress, 0.3);
                        ui.painter().rect_filled(
                            Rect::from_min_size(bar.min, vec2(bar.width() * shown.clamp(0.0, 1.0), 6.0)),
                            CornerRadius::same(3),
                            w::mark(p),
                        );
                        // нажали «Стоп»: текущий шаг доделывается, кнопка показывает, что нажатие принято
                        if self.busy && self.eng.stopped() {
                            ui.add_enabled_ui(false, |ui| w::button(ui, p, "Останавливаю…", Kind::Soft));
                        } else if self.busy && w::button(ui, p, "Стоп", Kind::Danger).clicked() {
                            self.eng.cancel();
                        }
                    }
                });
            });
    }
}

// None asks the caller for the normal idle copy. Never replace a result,
// error, next step or progress message with an incidental snow gesture.
fn footer_messages<'a>(status: &'a str, hint: &'a str, busy: bool, toast: bool)
    -> (Option<&'a str>, Option<&'a str>)
{
    if toast { return (Some(""), None); }
    let snow = (!busy && !hint.is_empty()).then_some(hint);
    if !status.is_empty() || busy { (Some(status), snow) } else { (snow, None) }
}

#[test]
fn snow_help_only_uses_spare_footer_space() {
    let message = "Сохранённых записей нет";
    let help = "Зажми и потяни к полу";
    assert_eq!(footer_messages(message, help, false, false), (Some(message), Some(help)));
    assert_eq!(footer_messages(message, help, true, false), (Some(message), None));
    assert_eq!(footer_messages(message, help, false, true), (Some(""), None));
    assert_eq!(footer_messages("", help, false, false), (Some(help), None));
    assert_eq!(footer_messages("", "", false, false), (None, None));
}
