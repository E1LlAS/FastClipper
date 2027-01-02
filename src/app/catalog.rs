//! Фильтры и действия библиотеки. Таблица и карточки используют одну выборку.
use super::*;
mod hover;
pub(super) use hover::HoverPreview;
mod order;
mod table;

// A draft may have a rendered video as its own input. Its parent project's
// draft is unrelated to the file being previewed here.
pub(super) fn draft_preview_title(clip: &Clip, title: &str) -> String {
    if clip.edited() {
        crate::tf!("Без новых правок · {}", title)
    } else {
        crate::tf!("Исходник · {}", title)
    }
}

fn draft_preview_hint() -> &'static str {
    crate::t("Открыть видео без правок из черновика. Монтаж виден в редакторе.")
}

// A popup or editor may consume Escape and release focus while the library
// is being painted. Check both before and after the controls handle input.
fn library_input_available(ui: &Ui) -> bool {
    ui.is_enabled()
        && ui.input(|i| i.focused)
        && !ui.ctx().text_edit_focused()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.memory(|m| m.top_modal_layer().is_none())
}

fn library_key_scope(ui: &Ui, tab: usize, mode: usize, list: Rect) -> bool {
    if !matches!((tab, mode), (0, 0) | (VIDEO_TAB, VIDEO_LIST)) || !library_input_available(ui) {
        return false;
    }
    // Tab can leave focus on a row or thumbnail. The pointer may be anywhere,
    // but a focused control in the sidebar or navigation owns its own keys.
    ui.memory(|m| m.focused()).is_none_or(|id| {
        ui.ctx().read_response(id).is_some_and(|r| {
            r.enabled() && r.layer_id == ui.layer_id() && list.contains(r.rect.center())
        })
    })
}

#[test]
fn library_shortcuts_follow_the_active_list_without_requiring_a_pointer() {
    let ctx = egui::Context::default();
    let input = || egui::RawInput { focused: true, ..Default::default() };
    ctx.run_ui(input(), |ui| {
        let header = ui.button("Header");
        let list = ui.available_rect_before_wrap();
        let row = ui.button("Clip");
        row.request_focus();
        assert!(library_key_scope(ui, 0, 0, list));
        assert!(library_key_scope(ui, VIDEO_TAB, VIDEO_LIST, list));
        for tab in [1, 2, VIDEO_TAB, DESKTOP_TAB, SETTINGS_TAB, HISTORY_TAB] {
            assert!(!library_key_scope(ui, tab, 0, list));
        }
        assert!(!library_key_scope(ui, 0, VIDEO_LIST, list));
        header.request_focus();
        assert!(!library_key_scope(ui, 0, 0, list));
        let field = ui.text_edit_singleline(&mut String::new());
        field.request_focus();
        assert!(!library_key_scope(ui, 0, 0, list));
        row.request_focus();
        egui::Popup::open_id(ui.ctx(), Id::unique("library-key-menu"));
        assert!(!library_key_scope(ui, 0, 0, list));
    }).textures_delta.clear();

    let ctx = egui::Context::default();
    ctx.run_ui(input(), |ui| {
        egui::Modal::new(Id::unique("library-key-dialog")).show(ui.ctx(), |ui| { ui.label("Confirm"); });
    }).textures_delta.clear();
    ctx.run_ui(input(), |ui| {
        assert!(!library_key_scope(ui, 0, 0, ui.max_rect()));
    }).textures_delta.clear();
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput { focused: false, ..Default::default() }, |ui| {
        assert!(!library_key_scope(ui, 0, 0, ui.max_rect()));
    }).textures_delta.clear();
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BatchAction {
    Open,
    Combine,
    Template,
    Pin,
    SelectAll,
    Clear,
    Remove,
}

const PIN: &str = "На стол FastClipper";

// Reserve every hit target first, then restore one label at a time in
// priority order. A long optional action must not collapse the entire row.
fn compact_actions<const N: usize>(ui: &Ui, controls: [(&str, usize); N]) -> [bool; N] {
    let gap = ui.spacing().item_spacing.x;
    let mut budget = ui.available_width() + gap - 1.;
    let extras = controls.map(|(key, _)| {
        if key.is_empty() { return 0.; }
        let full = w::button_width(ui, key);
        let small = if w::icon_for(key).is_some() { (w::CTL_H + 4.).min(full) } else { full };
        budget -= small + gap;
        full - small
    });
    let mut compact = [false; N];
    let mut order: [usize; N] = std::array::from_fn(|i| i);
    order.sort_by_key(|&i| std::cmp::Reverse(controls[i].1));
    for i in order {
        if extras[i] > 0. && extras[i] > budget {
            compact[i] = true;
        } else {
            budget -= extras[i];
        }
    }
    compact
}

// Keep all the labels if a little less horizontal padding is enough.
// The gap before the two right-aligned controls should still read as a gap.
fn single_actions<const N: usize>(ui: &Ui, controls: [(&str, usize); N]) -> ([bool; N], f32) {
    let gap = ui.spacing().item_spacing.x;
    let mut width = 0.;
    let mut buttons = 0.;
    for (key, _) in controls {
        if key.is_empty() { continue; }
        width += w::button_width(ui, key) + gap;
        // The copy button paints its own confirmation with its usual inset.
        if key != "Скопировать описание" { buttons += 1.; }
    }
    let trim = ((width + gap - ui.available_width()) / f32::max(buttons, 1.)).ceil().max(0.);
    // Keep at least 8 pt of padding on each side of the text and icon.
    if trim <= 2. * (w::PAD_X - w::GAP_S) {
        ([false; N], trim)
    } else {
        (compact_actions(ui, controls), 0.)
    }
}

fn with_folder_label<const N: usize>(
    plan: impl Fn(&'static str) -> ([bool; N], f32),
) -> (&'static str, ([bool; N], f32)) {
    let full = plan("В проводнике");
    if full.0.contains(&true) {
        let short = plan("В папке");
        if short.0.iter().filter(|&&b| b).count() < full.0.iter().filter(|&&b| b).count() {
            return ("В папке", short);
        }
    }
    ("В проводнике", full)
}

// A lower-row click must not put a different control under the second
// click. Selection itself is immediate. Only defer a panel that would
// actually cover the pointer before the double-click interval ends.
pub(super) struct Reveal {
    id: String,
    until: f64,
    pointer_y: Option<f32>,
}

impl Reveal {
    fn hold(&self, now: f64, bottom: f32) -> bool {
        now < self.until && self.pointer_y.is_some_and(|y| y >= bottom)
    }
}

// Keep destructive controls away from the three actions that start editing.
// Both rows stay in place when the size of the selection changes.
fn batch_toolbar(ui: &mut Ui, p: &Pal, count: usize, remove: &str) -> Option<BatchAction> {
    let title = crate::tf!("Выбрано клипов · {}", count);
    let room = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let heading = ui.painter().layout_no_wrap(title.clone(), w::fb(w::T_HEAD), p.text).size().x.ceil();
    let full = heading + 3. * gap + w::button_width(ui, "Выбрать все")
        + w::button_width(ui, "Снять выделение") + w::button_width(ui, remove);
    let compact = room < full;
    let short = compact && room < heading + 3. * (w::CTL_H + 4. + gap);
    let mut action = None;
    ui.horizontal(|ui| {
        let text = if short { count.to_string() } else { title.clone() };
        let width = ui.painter().layout_no_wrap(text.clone(), w::fb(w::T_HEAD), p.text).size().x.ceil();
        let (slot, response) = ui.allocate_exact_size(vec2(width, w::CTL_H), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &title));
        w::icon_label(ui.painter(), slot.left_center(), Align2::LEFT_CENTER, &text, w::fb(w::T_HEAD), p.text);
        if short { response.on_hover_text(title); }
        let clear = if compact { w::clear_button(ui, p, crate::t("Снять выделение")) }
            else { w::button(ui, p, "Снять выделение", Kind::Soft) };
        if clear.on_hover_text("Esc").clicked() { action = Some(BatchAction::Clear); }
        if w::button_compact(ui, p, "Выбрать все", Kind::Soft, compact)
            .on_hover_text(crate::t("Выбрать все клипы в списке (Ctrl+A)")).clicked() {
            action = Some(BatchAction::SelectAll);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::button_compact(ui, p, remove, Kind::Danger, compact).clicked() {
                action = Some(BatchAction::Remove);
            }
        });
    });
    // Prefer a shorter verb before losing the destination of a shortcut.
    let mut budget = room - 3. * gap - 1. - w::button_width(ui, PIN)
        - ["Открыть", "Склеить", "Шаблон"].iter().map(|s| w::button_width(ui, s)).sum::<f32>();
    let mut expand = |brief: &'static str, long: &'static str| {
        let cost = w::button_width(ui, long) - w::button_width(ui, brief);
        if cost <= budget { budget -= cost; long } else { brief }
    };
    let open = if count > 1 { expand("Открыть", "Открыть во вкладках") } else { "Открыть" };
    let template = expand("Шаблон", "Шаблон и экспорт");
    let combine = expand("Склеить", "Собрать в один ролик");
    let [short_open, short_join, short_template, short_pin] = compact_actions(ui, [(open, 3), (combine, 2), (template, 2), (PIN, 1)]);
    ui.horizontal(|ui| {
        if w::destination_button(ui, p, open, "Редактор", Kind::Accent, short_open)
            .on_hover_text(crate::t("Открыть выбранные клипы в отдельных вкладках редактора")).clicked() {
            action = Some(BatchAction::Open);
        }
        if w::button_compact(ui, p, combine, Kind::Soft, short_join)
            .on_hover_text(crate::t("Выбрать порядок и собрать выделенные клипы в одно видео")).clicked() {
            action = Some(BatchAction::Combine);
        }
        if w::button_compact(ui, p, template, Kind::Soft, short_template)
            .on_hover_text(crate::t("Применить шаблон, проверить каждый клип и сохранить черновики или отправить в очередь экспорта")).clicked() {
            action = Some(BatchAction::Template);
        }
        if w::button_compact(ui, p, PIN, Kind::Soft, short_pin)
            .on_hover_text(crate::t("Добавить ярлыки на рабочий стол FastClipper")).clicked() {
            action = Some(BatchAction::Pin);
        }
    });
    action
}

// A recovered draft becomes a regular catalog item again when its source
// is restored. Show the authoritative catalog row first and only once.
pub(super) fn library_clips<'a>(clips: &'a [Clip], drafts: impl Iterator<Item=&'a Clip>) -> impl Iterator<Item=&'a Clip> {
    let mut seen = HashSet::new();
    clips.iter().chain(drafts).filter(move |clip| seen.insert(clip.id.as_str()))
}

impl App {
    // egui's modal layer describes the previous pass. These dialogs are
    // drawn after the library, so also guard the frame in which they open.
    fn library_dialog_pending(&self) -> bool {
        self.quick_review_active() || self.export_panel.open || self.compact_streamers_open || self.speech_setup || self.speech_install.is_some()
            || self.confirm_delete.is_some() || self.confirm_uninstall.is_some()
            || self.remove_group.is_some() || !self.live_dialogs.is_empty()
            || self.ready_dlg.is_some() || self.recording_dlg.is_some() || self.transcript_dlg.is_some()
            || self.compilation_dlg.is_some() || self.extend_dlg.is_some() || self.chat_pick.is_some()
            || self.restore.is_some() || self.draft_open_choice.is_some() || self.opening_editor.is_some()
            || self.palette_open.is_some() || self.setup_dir.is_some()
            || self.drops.prompting() || self.video_tools.waiting()
    }

    pub(super) fn tab_clips(&mut self, ui: &mut Ui, p: &Pal, now: f64, mode: usize) {
        let input_available = library_input_available(ui);
        if mode == 0 {
            if !self.library_dialog_pending() {
                self.clip_paste(ui);
            }
            if self.first_home() {
                self.recent_projects(ui, p);
                self.simple_home(ui, p, now);
                return;
            }
        }
        let live = mode == 1;
        let li = mode;
        let mut start_review = false;
        let gallery = !live && ui.available_width() >= 490. && ui.available_height() >= 330.;
        if live {
            let status = self.eng.status.lock().unwrap().clone();
            let names: Vec<String> = self.cfg(|c| {
                c.streamers
                    .iter()
                    .filter(|s| s.watch && status.get(&s.login).is_some_and(|x| x.live))
                    .map(|s| {
                        if s.name.is_empty() {
                            s.login.clone()
                        } else {
                            s.name.clone()
                        }
                    })
                    .collect()
            });
            ui.horizontal(|ui| {
                w::title(
                    ui,
                    p,
                    if names.is_empty() {
                        crate::t("Сейчас никто из списка не в эфире").to_string()
                    } else {
                        crate::tf!("Сейчас в эфире: {}", names.join(", "))
                    },
                    w::T_HEAD,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    w::label(
                        ui,
                        p,
                        crate::t("Здесь только клипы, пойманные во время эфира."),
                        w::T_HINT,
                        true,
                    );
                });
            });
        } else {
            start_review = self.library_header(ui, p, mode, gallery);
        }
        let projection = self.lists[li].moments.project(self.filtered_clips(mode));
        if self.lists[li].moments.toolbar(ui, p, mode, &projection) {
            self.lists[li].sel.clear();
            self.lists[li].anchor = None;
            ui.ctx().request_repaint();
        }
        let clips = projection.clips;
        if !live && self.lists[li].can_review != (clips.len() >= 2) {
            self.lists[li].can_review = clips.len() >= 2;
            ui.ctx().request_repaint();
        }
        if start_review && !self.library_dialog_pending() {
            self.begin_quick_review(ui.ctx(), li, &clips);
        }
        let selected = clips
            .iter()
            .filter(|c| self.lists[li].sel.contains(&c.id))
            .take(2)
            .count();
        let has_sel = selected > 0;
        let batch_available = selected > 1;
        let actions_h = if batch_available {
            2. * (w::GAP_S + w::CTL_H)
        } else {
            w::GAP_S + w::CTL_H
        };
        let grid = gallery && !self.lists[li].rows && !clips.is_empty();
        let room = ui.available_height() - actions_h;
        let detail = if grid {
            cards::detail_height(ui.available_width(), room, clips.len())
        } else if room >= PREVIEW_H + w::GAP_S + 168. { PREVIEW_H } else { 0. };
        let strip = if detail > 0. { detail + w::GAP_S } else { 0. };
        let current = ui.input(|i| i.time);
        let pending = self.lists[li].reveal.take().filter(|v| selected == 1 && self.lists[li].sel.contains(&v.id));
        let bottom = ui.available_rect_before_wrap().bottom() - actions_h - strip;
        let hold = pending.as_ref().is_some_and(|v| v.hold(current, bottom));
        let pk = w::glide(ui, Id::unique(("preview", li)), f32::from(selected == 1 && !hold), 0.16);
        let strip_h = if batch_available { 0. } else { (strip * pk).round() };
        let list_h = ui.available_height() - if has_sel && !hold { actions_h + strip_h } else { 0. };
        let mut reveal_index = None;
        if let Some(request) = pending {
            if hold || strip_h < strip {
                if hold {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(request.until - current));
                }
                self.lists[li].reveal = Some(request);
            } else {
                reveal_index = clips.iter().position(|c| c.id == request.id);
            }
        }
        let list_area = Rect::from_min_size(ui.next_widget_position(), vec2(ui.available_width(), list_h.max(0.)));
        if grid {
            self.clip_grid(ui, p, &clips, li, list_h, &projection.decoration, has_sel, reveal_index);
        } else {
            self.table(ui, p, &clips, li, list_h, &projection.decoration, has_sel, reveal_index);
        }
        let keys = input_available && !self.library_dialog_pending()
            && library_key_scope(ui, self.tab, mode, list_area);
        let select_all = keys && ui.input_mut(|i| {
            !i.modifiers.alt && !i.modifiers.shift && i.consume_key(egui::Modifiers::COMMAND, Key::A)
        });
        if select_all {
            self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
            ui.ctx().request_repaint();
        }
        if !has_sel {
            return;
        }
        let sel: Vec<Clip> = clips
            .iter()
            .filter(|c| self.lists[li].sel.contains(&c.id))
            .cloned()
            .collect();
        if strip_h > w::GAP_S {
            let (sr, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), (strip_h - w::GAP_S).max(0.0)),
                Sense::hover(),
            );
            if let [c] = sel.as_slice() {
                if detail == PREVIEW_H { self.preview_strip(ui, p, sr, c, pk); }
                else { self.selection_line(ui, p, sr, c, pk); }
            }
        }
        if sel.is_empty() {
            return;
        }
        let drafts = !live && self.lists[li].kind == DRAFT;
        if keys && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.lists[li].sel.clear();
            self.lists[li].anchor = None;
            ui.ctx().request_repaint();
            return;
        }
        if keys && !select_all && ui.input_mut(|i| {
            i.modifiers == egui::Modifiers::NONE && i.consume_key(egui::Modifiers::NONE, Key::Delete)
        }) {
            self.ask_delete(&sel, drafts);
        }
        if hold { return; }
        let remove = if drafts { "Сбросить правки" } else { "Удалить" };
        if sel.len() > 1 {
            if !batch_available {
                // Ctrl+A or a second selection happened after measuring the list.
                ui.ctx().request_repaint();
                return;
            }
            match batch_toolbar(ui, p, sel.len(), remove) {
                Some(BatchAction::Open) => self.open_editor_group(sel.clone(), now),
                Some(BatchAction::Combine) => self.open_compilation(sel.clone()),
                Some(BatchAction::SelectAll) => self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect(),
                Some(BatchAction::Pin) => self.pin_videos(&sel),
                Some(BatchAction::Template) => self.editor.begin_batch(&sel),
                Some(BatchAction::Remove) => self.ask_delete(&sel, drafts),
                Some(BatchAction::Clear) => {
                    self.lists[li].sel.clear();
                    self.lists[li].anchor = None;
                }
                None => {}
            }
            return;
        }
        // в узком окне кнопки второго плана сжимаются до иконок, подпись уходит в подсказку
        let extend = sel.len() == 1 && crate::extend::available(&sel[0]);
        let project = if sel.len() == 1 && !drafts {
            self.editor.linked_project(&sel[0])
        } else {
            None
        };
        let linked = project.is_some();
        let project_name = if ui.available_width() < 620. { "К проекту" } else { "Продолжить проект" };
        let edit = if drafts { "Продолжить монтаж" } else if linked { "Монтаж файла" } else { "Редактор" };
        let trim = if ui.available_width() < 720. { "Границы" } else { "Изменить границы" };
        let source = match sel.first() {
            Some(c) if c.home() == "YouTube" || crate::youtube_live::is(&c.login) || yt_preview::video_id(&c.url).is_some() => "На YouTube",
            _ if mode == VIDEO_LIST => "Источник",
            Some(c) if c.slug.starts_with(crate::kick::CLIP_PREFIX) || crate::kick::is(&c.login) => "На Kick",
            _ => "На Twitch",
        };
        let url = !sel[0].url.trim().is_empty();
        let desc = !sel[0].desc.trim().is_empty();
        let plan = |folder| single_actions(ui, [
            (if linked { project_name } else { "" }, 9), (edit, 8),
            (if extend { trim } else { "" }, 5),
            ("Смотреть", 7), (PIN, 4), (folder, 4),
            (if url { source } else { "" }, 3), (if desc { "Скопировать описание" } else { "" }, 1),
            ("Выбрать все", 2), (remove, 6),
        ]);
        let (folder, layout) = with_folder_label(plan);
        let ([short_project, short_edit, short_trim, short_watch, short_pin, short_folder,
            short_source, short_copy, short_all, short_remove], inset) = layout;
        let action = |ui: &mut Ui, key: &str, kind, enabled, short| {
            if inset > 0. && enabled {
                w::button_exact(ui, p, key, kind, w::button_width(ui, key) - inset)
            } else {
                w::button_dim(ui, p, key, kind, enabled, short)
            }
        };
        let has = !sel.is_empty();
        ui.horizontal(|ui| {
            let one = sel.first().cloned();
            if let Some(source) = project {
                if action(ui, project_name, Kind::Accent, true, short_project)
                    .on_hover_text(crate::t("Последняя правка из «В работе» со всеми фрагментами и дорожками. Готовое видео не изменится."))
                    .clicked() {
                    self.open_editor(Some(source),now);
                }
            }
            let hint = if linked { crate::t("Открыть готовое видео как один ролик. Для отдельных дорожек нажми «Продолжить проект».") }
                else { crate::t("Открыть клип в редакторе") };
            if action(ui, edit, if linked {Kind::Soft} else {Kind::Accent}, has, short_edit).on_hover_text(hint).clicked() {
                match &one {
                    Some(_) => self.open_editor(one.clone(), now),
                    None => self.say_hint(crate::t("Сначала выбери клип в списке, потом жми «Редактор».")),
                }
            }
            if extend && action(ui, trim, Kind::Soft, true, short_trim)
                .on_hover_text(crate::t("Добавить секунды в начало и конец клипа из исходной записи. Сохранится отдельная копия.")).clicked() {
                if self.eng.is_busy() {
                    self.say_hint(crate::t("Дождись завершения текущей задачи или останови её."));
                } else {
                    self.extend_dlg = crate::extend::Dialog::new(sel[0].clone(), self.eng.cfg());
                }
            }
            let watch = action(ui, "Смотреть", Kind::Soft, has, short_watch);
            let playing = detail < PREVIEW_H && one.as_ref().is_some_and(|clip| {
                self.watch_preview(ui, clip, watch.id.with("compact-preview"), watch.rect)
            });
            if !playing {
                watch.clone().on_hover_text(if one.as_ref().is_some_and(|c| self.editor.has_draft(&c.id)) {
                    draft_preview_hint()
                } else {
                    crate::t("Посмотреть клип в плеере")
                });
            }
            if watch.clicked() {
                if let Some(f) = one.as_ref().and_then(|c| c.file().cloned()) {
                    open_path(&f);
                } else if one.is_some() {
                    self.say_err(crate::t("Файл клипа не найден: его удалили или переместили."));
                } else {
                    self.say_hint(crate::t("Сначала выбери клип в списке, потом жми «Смотреть»."));
                }
            }
            if action(ui, PIN, Kind::Soft, has, short_pin)
                .on_hover_text(crate::t("Добавить ярлык на рабочий стол FastClipper")).clicked() {
                self.pin_videos(&sel);
            }
            if action(ui, folder, Kind::Soft, has, short_folder).on_hover_text(crate::t("Показать файл клипа в проводнике")).clicked() {
                match one.as_ref().and_then(|c| c.file().cloned()) {
                    Some(f) => reveal(&f),
                    None if one.is_some() => self.say_err(crate::t("Файл клипа не найден: его удалили или переместили.")),
                    None => self.say_hint(crate::t("Сначала выбери клип в списке: кнопка покажет его файл в папке.")),
                }
            }
            if url &&
               action(ui, source, Kind::Soft, has, short_source).on_hover_text(crate::t("Открыть исходное видео")).clicked() {
                match one.as_ref().filter(|c| !c.url.is_empty()) {
                    Some(c) => ui.ctx().open_url(egui::OpenUrl::new_tab(&c.url)),
                    None if one.is_some() => self.say_hint(crate::t("У клипа нет ссылки на источник.")),
                    None => self.say_hint(crate::t("Выбери клип, чтобы открыть источник.")),
                }
            }
            if let Some(c) = one.as_ref().filter(|c| !c.desc.trim().is_empty()) {
                let (copy, queued) = ui.push_id(("catalog_copy_clip", &c.id), |ui|
                    w::clipboard_button(ui, p, "Скопировать описание", true, short_copy, || Some(c.desc.clone()))).inner;
                copy.on_hover_text(crate::t("Скопировать описание"));
                if queued { self.say_ok(crate::t("Описание скопировано: название и хештеги.")); }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action(ui, remove, Kind::Danger, has, short_remove).clicked() {
                    self.ask_delete(&sel, drafts);
                }
                if action(ui, "Выбрать все", Kind::Soft, !clips.is_empty(), short_all).on_hover_text(crate::t("Выбрать все клипы в списке (Ctrl+A)")).clicked() {
                    self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
                }
            });
        });
    }

    /// Лента открытых в редакторе клипов: кадр, название и состояние. Клик переключает клип, правки каждого держатся.
    pub(super) fn queue_strip(&mut self, ui: &mut Ui, p: &Pal) {
        const H: f32 = project_strip::HEIGHT;
        const TW: f32 = 64.0;
        let items = self.editor.queue_view();
        let active = items.iter().position(|(_, _, open)| *open).unwrap_or(0);
        let go = project_strip::show(ui, p, active, items.len(), |ui, i, wdt| {
            let (c, st, open) = &items[i];
            let (r, resp) = ui.allocate_exact_size(vec2(wdt, H), Sense::click());
            if !ui.is_rect_visible(r) {
                return false;
            }
            self.want_thumb(c);
            let font = if *open { w::fb(w::T_TEXT) } else { w::f(w::T_TEXT) };
            let mark = if *st > 0 { 18.0 } else { 6.0 };
            let name = fit_text(ui.painter(), &c.title, font.clone(), wdt - TW - 24. - mark, true);
            let galley = ui.painter().layout_no_wrap(
                name,
                font,
                if *open { p.text } else { p.text.gamma_multiply(0.8) },
            );
            let hov = resp.hovered() && !open;
            let pnt = ui.painter();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), &c.title));
            if p.glass {
                w::choice_face(ui, p, &resp, r, *open);
            } else {
                pnt.rect_filled(r, CornerRadius::same(10), if hov { p.soft_hover } else { p.card });
                pnt.rect_stroke(
                    r,
                    CornerRadius::same(10),
                    if *open {
                        Stroke::new(2.0, p.accent)
                    } else {
                        Stroke::new(1.0, p.border)
                    },
                    StrokeKind::Inside,
                );
            }
            let tr = Rect::from_min_size(r.min + vec2(6.0, (H - 36.0) / 2.0), vec2(TW, 36.0));
            match self.thumbs.get(&c.id) {
                Some(Thumb::Ready(t, _)) => {
                    // кадр заполняет окошко 16:9, лишнее срезается поровну
                    let a = t.size_vec2().x / t.size_vec2().y.max(1.0);
                    let k = (16.0 / 9.0) / a;
                    let uv = if k < 1.0 {
                        Rect::from_min_max(pos2((1.0 - k) / 2.0, 0.0), pos2((1.0 + k) / 2.0, 1.0))
                    } else {
                        Rect::from_min_max(pos2(0.0, (1.0 - 1.0 / k) / 2.0), pos2(1.0, (1.0 + 1.0 / k) / 2.0))
                    };
                    egui::Image::new((t.id(), tr.size()))
                        .uv(uv)
                        .corner_radius(6)
                        .paint_at(ui, tr);
                }
                _ => {
                    pnt.rect_filled(tr, CornerRadius::same(6), p.soft);
                }
            }
            let ty = r.center().y - galley.size().y / 2.0;
            let tx = tr.right() + 10.0;
            let gw = galley.size().x;
            pnt.galley(pos2(tx, ty), galley, p.text);
            let mx = tx + gw + 10.0;
            match st {
                1 | 4 | 5 => {
                    pnt.circle_filled(
                        pos2(mx + 3.0, r.center().y),
                        4.0,
                        Color32::from_rgb(0xff, 0xcb, 0x47),
                    );
                }
                2 | 3 => {
                    let t = w::symbol_phase(
                        ui,
                        resp.id.with(("queue-check", &c.id)),
                        resp.hovered() || resp.has_focus(),
                    );
                    let dip = 4. * t * (1. - t);
                    let (a, b, c2) = (
                        pos2(mx - 1.0, r.center().y),
                        pos2(mx + 2.5, r.center().y + 3.5 + dip),
                        pos2(mx + 8.0, r.center().y - 4.0 - 1.5 * dip),
                    );
                    pnt.line_segment([a, b], Stroke::new(2.0, Color32::from_rgb(0x3d, 0xdc, 0x84)));
                    pnt.line_segment([b, c2], Stroke::new(2.0, Color32::from_rgb(0x3d, 0xdc, 0x84)));
                }
                _ => {}
            }
            let tip = match st {
                1 => crate::tf!("{}\nЕсть несохранённые правки", c.title),
                2 => crate::tf!("{}\nВидео экспортировано", c.title),
                3 => crate::tf!("{}\nЧерновик сохранён", c.title),
                4 => crate::tf!("{}\nСохраняю изменения", c.title),
                5 => crate::tf!("{}\nНе удалось записать изменения черновика", c.title),
                _ => c.title.clone(),
            };
            let resp = resp.on_hover_text(tip);
            !open && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        });
        ui.add_space(w::GAP_S);
        if let Some(i) = go {
            self.editor.queue_go(i);
        }
    }

    // At laptop height the card already shows the image. Keep the title,
    // duration and interactive score instead of repeating the whole card.
    fn selection_line(&mut self, ui: &mut Ui, p: &Pal, r: Rect, c: &Clip, k: f32) {
        let mut paint = ui.painter_at(r);
        paint.multiply_opacity(k);
        if p.glass { w::paint_control_surface(&paint, r, p, 8); }
        else { paint.rect_filled(r, 8, p.field); }
        if r.height() < 20. { return; }
        let cy = r.center().y;
        let left = r.left() + 10.;
        let mut right = r.right() - 10.;
        let pending = self.eng.reviews.pending(&c.id);
        if c.displayed_rating().is_some() || pending {
            let badge = cards::ScoreBadge::for_clip(c, p, pending);
            let id = ui.scope_id().with(("compact-score", &c.id));
            let width = badge.draw(ui, &paint, pos2(right, cy), w::T_HINT,
                (cards::preview_ink(p, badge.color), p.muted), id, false);
            let area = r.with_min_x(right - width - 5.);
            if k >= 0.99 { self.score_button(ui, p, c, area, id, pending); }
            right -= width + 16.;
        }
        let duration = media_duration(self.editor.library_duration(c));
        let d = paint.text(pos2(right, cy), Align2::RIGHT_CENTER, duration, w::f(w::T_HINT), p.muted);
        let name = c.library_title();
        let title = if name.trim().is_empty() { crate::t("Без названия") } else { name.as_ref() };
        let text = cards::clip_title(&paint, title, w::fb(w::T_TEXT), (d.left() - left - 12.).max(0.));
        paint.text(pos2(left, cy), Align2::LEFT_CENTER, text, w::fb(w::T_TEXT), p.text);
        ui.interact(r.with_max_x(right), ui.scope_id().with("selection-title"), Sense::hover())
            .on_hover_text(title);
    }

    fn preview_strip(&mut self, ui: &mut Ui, p: &Pal, r: Rect, c: &Clip, k: f32) {
        self.want_thumb(c);
        let pnt = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        // всё содержимое обрезается по полосе: пока она выезжает, кадр и значки не торчат за её край
        let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(r));
        cu.set_clip_rect(r.intersect(ui.clip_rect()));
        let fade = |col: Color32| col.gamma_multiply(k);
        if p.glass {
            let mut layer = pnt.clone();
            layer.multiply_opacity(k);
            w::paint_control_surface(&layer, r, p, 12);
        } else {
            pnt.rect_filled(r, CornerRadius::same(12), fade(p.field));
        }
        // кадр: по высоте полосы, ширина по пропорциям видео (вертикальный клип узкий, горизонтальный широкий)
        let th = PREVIEW_H - 16.0;
        let (tex, aspect) = match self.thumbs.get(&c.id) {
            Some(Thumb::Ready(t, _)) => (
                Some(t.id()),
                (t.size_vec2().x / t.size_vec2().y.max(1.0)).clamp(0.4, 1.9),
            ),
            _ => (None, 16.0 / 9.0),
        };
        let tr = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2((th * aspect).round(), th));
        let resp = ui.interact(tr, Id::unique(("thumb", &c.id)), Sense::click());
        match tex {
            Some(id) => {
                egui::Image::new((id, tr.size()))
                    .corner_radius(CornerRadius::same(8))
                    .tint(Color32::WHITE.gamma_multiply(k))
                    .paint_at(&cu, tr);
            }
            None => {
                pnt.rect_filled(tr, CornerRadius::same(8), fade(p.soft));
                let failed = matches!(self.thumbs.get(&c.id), Some(Thumb::Failed(_)));
                w::icon_hover_for(
                    &cu,
                    tr.center(),
                    if failed { '\u{eae0}' } else { '\u{e3d0}' },
                    18.0,
                    fade(p.idle),
                    resp.id,
                    resp.hovered() || resp.has_focus(),
                );
            }
        }
        if p.glass {
            if tex.is_some() {
                let lens = Rect::from_center_size(tr.center(), vec2(30., 30.));
                w::paint_named_button_frame(&cu, p, lens, &resp, "Смотреть клип", Kind::Soft, true);
                let centre = w::painted_rect(&cu, p, &resp, lens).center();
                w::icon_hover_for(
                    &cu,
                    centre + vec2(0.6, 0.),
                    '\u{e3d0}',
                    15.,
                    fade(p.text),
                    resp.id,
                    resp.hovered() || resp.has_focus(),
                );
            } else {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, crate::t("Смотреть клип")));
            }
        } else if tex.is_some() {
            let hv = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
            pnt.circle_filled(
                tr.center(),
                13.0,
                Color32::from_black_alpha((120.0 + 80.0 * hv) as u8).gamma_multiply(k),
            );
            w::icon_hover_for(
                &cu,
                tr.center() + vec2(1.0, 0.0),
                '\u{e3d0}',
                14.0,
                Color32::WHITE.gamma_multiply(k),
                resp.id,
                resp.hovered() || resp.has_focus(),
            );
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let playing = k >= 0.99 && self.thumbnail_panel(&cu, c, resp.id, tr);
        if !playing {
            resp.clone().on_hover_text(if self.editor.has_draft(&c.id) {
                draft_preview_hint()
            } else {
                crate::t("Смотреть клип в плеере")
            });
        }
        if resp.clicked() {
            self.clip_hover = None;
            match c.file().cloned() {
                Some(f) => open_path(&f),
                None => self.say_err(crate::t("Файл клипа не найден: его удалили или переместили.")),
            }
        }
        // подписи справа от кадра: три строки
        let x = tr.right() + 14.0;
        let tw = (r.right() - 12.0 - x).max(60.0);
        let text_clip = pnt.with_clip_rect(
            Rect::from_min_max(pos2(x, r.top()), pos2(r.right() - 12.0, r.bottom()))
                .intersect(ui.clip_rect()),
        );
        let rated = c.displayed_rating().is_some();
        let pending = self.eng.reviews.pending(&c.id);
        let cy = r.center().y + if !rated && !pending { 12. } else { 0. };
        let title = if c.title.trim().is_empty() {
            crate::t("Без названия").to_string()
        } else {
            c.library_title().into_owned()
        };
        let short_title = fit_text(&text_clip, &title, w::fb(w::T_HEAD), tw, false);
        text_clip.text(
            pos2(x, cy - 24.0),
            Align2::LEFT_CENTER,
            &short_title,
            w::fb(w::T_HEAD),
            fade(p.text),
        );
        let when = match (c.created.get(8..10), c.created.get(5..7), c.created.get(11..16)) {
            (Some(d), Some(m), Some(t)) => format!("{d}.{m} {t}"),
            _ => c.created.clone(),
        };
        let mark = c.moment_label().unwrap_or_default();
        let meta = [
            crate::kick::show(&c.login),
            crate::t(&c.source).to_owned(),
            media_duration(self.editor.library_duration(c)),
            mark.clone(),
            when,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ");
        let mut short_meta = fit_text(&text_clip, &meta, w::f(w::T_TEXT), tw, false);
        if short_meta != meta && !mark.is_empty() {
            short_meta = fit_text(
                &text_clip,
                &format!(
                    "{mark}  ·  {}  ·  {}",
                    media_duration(self.editor.library_duration(c)),
                    crate::kick::show(&c.login)
                ),
                w::f(w::T_TEXT),
                tw,
                false,
            );
        }
        if short_title != title || short_meta != meta {
            let info = Rect::from_min_max(pos2(x, r.top()), pos2(r.right(), cy + 10.0)).intersect(r);
            ui.interact(info, ui.scope_id().with("preview_text"), Sense::hover())
                .on_hover_text(format!("{title}\n{meta}"));
        }
        text_clip.text(
            pos2(x, cy),
            Align2::LEFT_CENTER,
            short_meta,
            w::f(w::T_TEXT),
            fade(p.muted),
        );
        if !rated {
            if pending {
                text_clip.text(
                    pos2(x, cy + 24.),
                    Align2::LEFT_CENTER,
                    crate::t("В очереди на оценку ИИ"),
                    w::f(w::T_HINT),
                    fade(p.muted),
                );
            }
            return;
        }
        let badge = cards::ScoreBadge::for_clip(c, p, pending);
        let score_area = Rect::from_min_max(pos2(x, cy + 10.), r.right_bottom());
        let edge = r.right() - 12.;
        let width = badge.draw(&cu, &text_clip, pos2(edge, cy + 24.), w::T_TEXT,
            (fade(cards::preview_ink(p, badge.color)), fade(p.muted)),
            ui.scope_id().with(("preview-grade", &c.id)), cu.rect_contains_pointer(score_area));
        let right = edge - width - 12.;
        self.score_button(ui, p, c, score_area, ui.scope_id().with("preview_score"), pending);
        if let Some(review) = &c.neural_review {
            let tx = x;
            let text = fit_text(
                &text_clip,
                review.evidence(),
                w::f(w::T_HINT),
                (right - tx).max(0.),
                false,
            );
            text_clip.text(
                pos2(tx, cy + 24.),
                Align2::LEFT_CENTER,
                text,
                w::f(w::T_HINT),
                fade(p.muted),
            );
        } else {
            // у слабого и среднего клипа сначала говорим, чего ему не хватило, потом разбор баллов
            let weak = crate::score::weak_points(&c.why);
            // «не хватило» тёплым цветом, разбор приглушённым; что не влезло до правого края, сворачивается в многоточие
            let (lead, rest) = if c.score < 55 && !weak.is_empty() {
                (
                    crate::tf!("не хватило: {}", weak.join(", ")),
                    crate::tf!("  ·  разбор: {}", c.why.trim()),
                )
            } else {
                (String::new(), c.primary_reason().replace('\n', " "))
            };
            let mut tx = x;
            let font = w::f(w::T_HINT);
            if !lead.is_empty() {
                let warm = fade(w::grade_color(p, "Средний"));
                let lead = fit_text(&text_clip, &lead, font.clone(), (right - tx).max(0.0), false);
                let g = text_clip.layout_no_wrap(lead, font.clone(), warm);
                let gw2 = g.size().x;
                text_clip.galley(pos2(tx, cy + 24.0 - g.size().y / 2.0), g, warm);
                tx += gw2;
            }
            if right - tx > 40.0 {
                let rest = fit_text(&text_clip, &rest, font.clone(), right - tx, false);
                let why = text_clip.layout_no_wrap(rest, font, fade(p.muted));
                text_clip.galley(pos2(tx, cy + 24.0 - why.size().y / 2.0), why, fade(p.muted));
            }
        }
        let _ = tw;
    }

    pub(super) fn open_compilation(&mut self, clips: Vec<Clip>) {
        match crate::compilation::Dialog::new(clips, &self.eng.cfg(), |id| self.editor.has_draft(id)) {
            Ok(dialog) => self.compilation_dlg = Some(dialog),
            Err(err) => self.say_err(err),
        }
    }

    pub(super) fn clip_kind(&self, c: &Clip) -> usize {
        if self.editor.has_draft(&c.id) {
            DRAFT
        } else if c.edited() {
            EDITED
        } else {
            ORIGINAL
        }
    }

    pub(super) fn reveal_existing_clip(&mut self, clip: &Clip) {
        let kind = self.clip_kind(clip);
        if self.lists[0].kind != ALL {
            self.lists[0].kind = kind;
        }
        // Keep the search and grouping if they already include this clip.
        if !self.lists[0].search.is_empty()
            && !self.filtered_clips(0).iter().any(|c| c.id == clip.id)
        {
            self.lists[0].search.clear();
        }
        if !self.visible(0).iter().any(|c| c.id == clip.id) {
            self.lists[0].moments.reveal_all();
        }
        let list = &mut self.lists[0];
        list.sel = [clip.id.clone()].into();
        list.anchor = Some(clip.id.clone());
        list.reveal = Some(Reveal { id: clip.id.clone(), until: 0., pointer_y: None });
    }

    pub fn visible(&self, mode: usize) -> Vec<Clip> {
        self.lists[mode].moments.project(self.filtered_clips(mode)).clips
    }

    fn filtered_clips(&self, mode: usize) -> Vec<Clip> {
        let live = mode == 1;
        let s = self.store.lock().unwrap();
        let q = self.lists[mode]
            .search
            .trim()
            .trim_start_matches('@')
            .to_lowercase();
        let mut v: Vec<Clip> = library_clips(&s.clips, self.editor.recording_drafts())
            .filter(|c| {
                if live {
                    return c.source == "Эфир";
                }
                let ok_kind = self.lists[mode].kind == ALL || self.lists[mode].kind == self.clip_kind(c);
                let q_ok = q.is_empty()
                    || c.login.to_lowercase().contains(&q)
                    || c.title.to_lowercase().contains(&q)
                    || (c.edited() && c.library_title().to_lowercase().contains(&q));
                ok_kind && self.in_library(c, mode) && q_ok
            })
            .cloned()
            .collect();
        drop(s);
        if let Some((col, desc)) = self.lists[mode].sort {
            order::sort(&mut v, col, desc, mode, |c| self.editor.library_duration(c));
        }
        v
    }

    fn clip_grid(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        clips: &[Clip],
        li: usize,
        h: f32,
        decoration: &moments::Decorations,
        selecting: bool,
        reveal: Option<usize>,
    ) {
        let mut clicked = None;
        let mut mods = ui.input(|i| i.modifiers);
        cards::grid(ui, Id::unique(("grid", li)), clips.len(), h, reveal, |ui, i, rect| {
            let c = &clips[i];
            self.want_thumb(c);
            let name = c.library_title();
            let title = match (name.trim(), c.source.trim()) {
                ("", "") => crate::t("Без названия"),
                ("", source) => crate::t(source),
                (title, _) => title,
            };
            let source = if li == VIDEO_LIST {
                video::Filter::display(c)
            } else {
                crate::t(match c.source.as_str() {
                    "Клип зрителей" => "Зрители",
                    "Запись стрима" => "Запись",
                    source => source,
                })
            };
            let meta = decoration.episode(c).map(str::to_owned).unwrap_or_else(|| {
                [crate::kick::show(&c.login), source.to_owned()]
                    .into_iter()
                    .filter(|v| !v.is_empty() && *v != title)
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            });
            let pending = self.eng.reviews.pending(&c.id);
            let rated = c.displayed_rating().is_some();
            let score = (rated || pending).then(|| cards::ScoreBadge::for_clip(c, p, pending));
            let is_selected = self.lists[li].sel.contains(&c.id);
            let viewer_mark = c.rest.get("viewer_mark").and_then(|v| v.as_bool()) == Some(true);
            let id = ui.scope_id().with(("clip", li, &c.id));
            let media = cards::media_rect(rect);
            let corner = cards::selection_zone(rect);
            let duration = self.editor.library_duration(c);
            let preview = if ui.rect_contains_pointer(corner) { None }
                else { self.hover_frame(ui, c, id, media, Rect::NOTHING) };
            let draft = self.editor.has_draft(&c.id);
            let time_hint = if draft { cards::draft_duration_hint(c, duration) } else { None };
            let preview_title = (draft && preview.is_some()).then(|| draft_preview_title(c, title));
            let (resp, score_rect, time_zone) = cards::Card {
                id,
                title: preview_title.as_deref().unwrap_or(title),
                meta: &meta,
                duration,
                selected: is_selected,
                score,
                viewer_mark,
                multi_select: true,
                cover_failed: matches!(self.thumbs.get(&c.id), Some(Thumb::Failed(_))),
                cover: preview.as_ref().or_else(|| match self.thumbs.get(&c.id) {
                    Some(Thumb::Ready(t, _)) => Some(t),
                    _ => None,
                }),
            }
            .draw_with_selection(ui, p, rect, selecting, time_hint.is_some());
            if let Some(zone) = score_rect.filter(|_| rated) {
                self.score_button(ui, p, c, zone, resp.id, pending);
            }
            let (reserve, mut handled) = self.moment_buttons(ui, p, c, li, rect, true, decoration);
            let mut resp = resp;
            if preview.is_some() && let Some(player) = &mut self.clip_hover {
                let badge = if !p.glass && time_zone.is_positive() { time_zone.width() + 8. } else { 0. };
                let left = if reserve > 0. { reserve + 5. } else { 0. };
                let controls = player.controls(ui, media, left, badge);
                handled |= controls.clicked() && !mods.shift && !mods.command;
                // Forward right-click and modifier selection to the existing card.
                resp = resp.union(controls);
            }
            if !handled && resp.clicked() {
                let check = resp.interact_pointer_pos().is_some_and(|at| corner.contains(at));
                if check {
                    mods.command = true;
                }
                let keyboard = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                clicked = Some((
                    i,
                    !mods.shift && !mods.command && (keyboard || (is_selected && resp.double_clicked())),
                ));
            }
            resp.context_menu(|ui| self.clip_menu(ui, c, li));
            if resp.has_focus() && !cards::item_hovered(ui, &resp) && ui.is_rect_visible(rect) {
                let login = crate::kick::show(&c.login);
                resp.show_tooltip_text(if login.is_empty() { title.to_owned() } else { format!("{title}\n{login}") });
            } else if let Some(hint) = time_hint.filter(|_| resp.hovered() && ui.rect_contains_pointer(time_zone)) {
                resp.on_hover_text(hint);
            } else if resp.hovered() && preview.is_none() {
                if ui.rect_contains_pointer(corner) {
                    resp.on_hover_text(if is_selected {
                        crate::t("Снять выделение")
                    } else {
                        crate::t("Добавить к выделению")
                    });
                } else if score_rect.is_some_and(|zone| ui.rect_contains_pointer(zone)) {
                    // The score button owns its detailed explanation.
                    if pending && !rated {
                        resp.on_hover_text(crate::t("В очереди на оценку ИИ"));
                    }
                } else if !meta.is_empty() &&
                    ui.rect_contains_pointer(cards::metadata_zone(rect, ui.clip_rect(), score_rect))
                {
                    let login = crate::kick::show(&c.login);
                    let channel = !login.is_empty() && meta.strip_prefix(&login)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with("  ·  "));
                    resp.on_hover_text(if channel { login } else { meta });
                } else {
                    resp.on_hover_ui(|ui| {
                        // The preceding tooltip may have contained only the
                        // channel name. A title must not inherit that width.
                        ui.set_max_width(380.);
                        w::wrap(ui, p, title, w::T_TEXT, false);
                        let info = [crate::kick::show(&c.login), catalog_ui::date_label(&c.created)]
                            .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                        if !info.is_empty() { w::wrap(ui, p, info, w::T_HINT, true); }
                        if pending { w::wrap(ui, p, crate::t("В очереди на оценку ИИ"), w::T_HINT, true); }
                        let tip = if !draft && c.project_id().is_some_and(|id| self.editor.has_draft(id)) {
                            crate::t("Двойной клик открывает готовый файл. Для работы с дорожками нажми правой кнопкой и выбери «Продолжить проект».")
                        } else { crate::t("Двойной клик — монтаж. Ctrl или Shift — выделить несколько.") };
                        w::wrap(ui, p, tip, w::T_HINT, true);
                    });
                }
            }
        });
        self.select_clips(ui, clips, li, mods, clicked);
    }

    /// Both views act on the right-clicked item, even if a different clip
    /// was selected before the menu opened. Keep the output selected on return.
    fn clip_menu(&mut self, ui: &mut Ui, c: &Clip, li: usize) {
        let project = self.editor.linked_project(c);
        let mut open = None;
        let label = if project.is_some() {
            crate::t("Монтаж файла")
        } else {
            crate::t("Открыть в редакторе")
        };
        if let Some(source) = project
            && ui.fc_button(crate::t("Продолжить проект"))
                .on_hover_text(crate::t("Последняя правка из «В работе» со всеми фрагментами и дорожками. Готовое видео не изменится."))
                .clicked() {
            open = Some(source);
        }
        if ui
            .fc_button(label)
            .on_hover_text(if c.edited() {
                crate::t("Открыть готовое видео как один ролик")
            } else {
                crate::t("Открыть клип в редакторе")
            })
            .clicked()
        {
            open = Some(c.clone());
        }
        if let Some(view) = self.editor.chat_entry(c) {
            let (label, tip) = if view == crate::chat_lines::ReadFrom::Archive {
                (
                    crate::t("Загрузить чат"),
                    crate::t("Внешний архив получит идентификатор канала или видео и время отрезка."),
                )
            } else {
                (crate::t("Открыть чат"), crate::t("Показать сохранённые сообщения в редакторе"))
            };
            if ui.fc_button(label).on_hover_text(tip).clicked() {
                let mut source = c.clone();
                source.open_chat = Some(view);
                open = Some(source);
            }
        }
        if ui.fc_button(crate::t("На стол FastClipper…")).clicked() {
            self.pin_videos(std::slice::from_ref(c));
            ui.close();
        }
        if let Some(clip) = open {
            self.lists[li].sel = [c.id.clone()].into();
            self.lists[li].anchor = Some(c.id.clone());
            self.open_editor(Some(clip), self.now());
            ui.close();
        }
    }

    fn select_clips(
        &mut self,
        ui: &Ui,
        clips: &[Clip],
        li: usize,
        mods: egui::Modifiers,
        clicked: Option<(usize, bool)>,
    ) {
        if let Some((i, dbl)) = clicked {
            let id = clips[i].id.clone();
            let l = &mut self.lists[li];
            let first = l.sel.is_empty();
            l.reveal = None;
            if dbl {
                l.sel = [id.clone()].into();
                let now = self.t_start.elapsed().as_secs_f64();
                self.open_editor(Some(clips[i].clone()), now);
                return;
            }
            if mods.shift {
                let a = l
                    .anchor
                    .as_ref()
                    .and_then(|a| clips.iter().position(|c| &c.id == a))
                    .unwrap_or(i);
                let (lo, hi) = (a.min(i), a.max(i));
                if !mods.command {
                    l.sel.clear();
                }
                for c in &clips[lo..=hi] {
                    l.sel.insert(c.id.clone());
                }
            } else if mods.command {
                if !l.sel.remove(&id) {
                    l.sel.insert(id.clone());
                }
                l.anchor = Some(id);
            } else {
                let pointer_y = if first { ui.input(|i| i.pointer.interact_pos().map(|pos| pos.y)) } else { None };
                let until = ui.input(|i| i.time) + ui.ctx().options(|o| o.input_options.max_double_click_delay);
                l.reveal = Some(Reveal { id: id.clone(), until, pointer_y });
                l.sel = [id.clone()].into();
                l.anchor = Some(id);
            }
            if (mods.command || mods.shift) && l.sel.len() == 1 {
                l.reveal = l.sel.iter().next().map(|id| Reveal {
                    id: id.clone(), until: 0., pointer_y: None,
                });
            }
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn preview_waits_only_if_it_would_cover_the_second_click() {
        let mut pending = Reveal { id: "six".to_owned(), until: 1.3, pointer_y: Some(512.) };
        assert!(pending.hold(1.1, 479.));
        assert!(!pending.hold(1.3, 479.));
        assert!(!pending.hold(1.1, 549.));
        pending.pointer_y = None;
        assert!(!pending.hold(1.1, 479.));
    }

    #[test]
    fn narrow_library_keeps_all_six_single_clip_labels_and_a_gap_before_select_all() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        w::apply_style(&ctx, &w::palette("dark"));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(720., 120.))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let controls = |folder| [
                ("Редактор", 8), ("Смотреть", 7), (PIN, 4), (folder, 4),
                ("Выбрать все", 2), ("Удалить", 6),
            ];
            let (folder, (flags, trim)) = with_folder_label(|folder| single_actions(ui, controls(folder)));
            let controls = controls(folder);
            assert_eq!(flags, [false; 6]);
            let width = controls.iter().map(|(key, _)| w::button_width(ui, key) - trim).sum::<f32>();
            assert!(width + 6. * ui.spacing().item_spacing.x <= ui.available_width());
        }).textures_delta.clear();
    }

    #[test]
    fn selection_count_and_actions_align_the_first_capital() {
        let ctx = egui::Context::default();
        let p = w::palette("dark");
        w::setup_fonts(&ctx);
        w::apply_style(&ctx, &p);
        for remove in ["Удалить", "Сбросить правки"] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200., 120.))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                batch_toolbar(ui, &p, 2, remove);
            });
            out.textures_delta.clear();
            let cap = |text: &str| {
                out.shapes.iter().find_map(|s| {
                    let egui::Shape::Text(t) = &s.shape else { return None };
                    if t.galley.job.text != text { return None; }
                    let row = &t.galley.rows[0];
                    let v = &row.visuals.mesh.vertices[row.visuals.glyph_vertex_range.clone()];
                    let mut bounds = Rect::NOTHING;
                    for vertex in &v[..4] { bounds.extend_with(vertex.pos); }
                    Some((t.pos.y + row.pos.y).round() + bounds.center().y)
                }).unwrap_or_else(|| panic!("missing {text}"))
            };
            let count = cap(&crate::tf!("Выбрано клипов · {}", 2));
            let clear = cap(w::icon_parts("Снять выделение").1);
            let reset = cap(w::icon_parts(remove).1);
            let template = cap(w::icon_parts("Шаблон и экспорт").1);
            let combine = cap(w::icon_parts("Собрать в один ролик").1);
            let open = cap(w::icon_parts("Открыть во вкладках").1);
            assert!((count - clear).abs() <= 1. && (count - reset).abs() <= 1.,
                "count {count}, clear {clear}, remove {reset}");
            assert!((open - combine).abs() <= 1. && (open - template).abs() <= 1.,
                "open {open}, combine {combine}, template {template}");
        }
    }

    #[test]
    fn clip_actions_fit_at_the_minimum_window_and_restore_full_labels() {
        let single = [
            ("Продолжить проект", 3), ("Монтаж файла", 2), ("Изменить границы", 2),
            ("Смотреть", 1), (PIN, 1), ("В проводнике", 1), ("На YouTube", 1),
            ("Скопировать описание", 1), ("Выбрать все", 1), ("Удалить", 2),
        ];
        let batch = [
            ("Открыть", 3), ("Собрать в один ролик", 2), ("Шаблон и экспорт", 2), (PIN, 1),
        ];
        let ctx = egui::Context::default();
        let p = w::palette("dark");
        w::setup_fonts(&ctx);
        w::apply_style(&ctx, &p);
        for width in [476., 580., 736., 996., 1680.] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 120.))),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let single_flags = compact_actions(ui, single);
                let batch_flags = compact_actions(ui, batch);
                let mut check = |controls: &[(&str, usize)], flags: &[bool]| {
                    if width >= 1680. {
                        assert!(flags.iter().all(|short| !short));
                    }
                    let row = ui.horizontal(|ui| {
                        for (&(label, _), &short) in controls.iter().zip(flags) {
                            w::button_compact(ui, &p, label, Kind::Soft, short);
                        }
                    });
                    assert!(row.response.rect.width() <= width + 1.);
                    assert!(row.response.rect.height() <= w::CTL_H + 1.);
                };
                check(&single, &single_flags);
                check(&batch, &batch_flags);
            }).textures_delta.clear();
        }
    }

    #[test]
    fn batch_actions_stay_clickable_in_two_rows_at_wide_and_narrow_widths() {
        for width in [236., 480., 1024.] {
            for (target, action) in [
                ("Открыть", BatchAction::Open),
                ("Собрать в один ролик", BatchAction::Combine),
                ("Шаблон и экспорт", BatchAction::Template),
                (PIN, BatchAction::Pin),
                ("Выбрать все", BatchAction::SelectAll),
                ("Снять выделение", BatchAction::Clear),
                ("Удалить", BatchAction::Remove),
            ] {
                let ctx = egui::Context::default();
                let p = w::palette("dark");
                w::setup_fonts(&ctx);
                w::apply_style(&ctx, &p);
                let draw = |events| {
                    let mut action = None;
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 120.))),
                        focused: true,
                        events,
                        ..Default::default()
                    };
                    ctx.run_ui(input, |ui| {
                        action = batch_toolbar(ui, &p, 5, "Удалить");
                        assert!(ui.min_rect().width() <= width + 1.);
                        assert!(ui.min_rect().height() <= 2. * w::CTL_H + ui.spacing().item_spacing.y + 1.);
                    }).textures_delta.clear();
                    action
                };
                assert_eq!(draw(vec![]), None);
                let button = |label: &str| w::test_button_rect(&ctx, label)
                    .or_else(|| w::test_button_rect(&ctx, crate::t(label)))
                    .or_else(|| match label {
                        "Шаблон и экспорт" => w::test_button_rect(&ctx, "Шаблон"),
                        "Собрать в один ролик" => w::test_button_rect(&ctx, "Склеить"),
                        "Открыть" => w::test_button_rect(&ctx, "Открыть во вкладках"),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"));
                let open = button("Открыть");
                let combine = button("Собрать в один ролик");
                let template = button("Шаблон и экспорт");
                let clear = button("Снять выделение");
                let remove = button("Удалить");
                assert!(clear.right() < remove.left() && remove.bottom() < template.top());
                assert_eq!(remove.center().y, clear.center().y);
                assert!(open.right() < combine.left() && combine.right() < template.left());
                assert_eq!(open.center().y, template.center().y);
                assert!(template.width() >= w::CTL_H - 1.);
                if width >= 480. {
                    let label = if w::test_button_rect(&ctx, "Шаблон и экспорт").is_some() { "Шаблон и экспорт" } else { "Шаблон" };
                    let name = w::icon_parts(label).1.to_owned();
                    let line = ctx.fonts_mut(|f| f.layout_no_wrap(name, w::fb(w::T_TEXT), p.text));
                    assert!(template.width() >= line.size().x + 22.);
                }
                let pos = button(target).center();
                for pressed in [true, false] {
                    let result = draw(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
                        },
                    ]);
                    assert_eq!(result, (!pressed).then_some(action));
                }
            }
        }
    }
}
