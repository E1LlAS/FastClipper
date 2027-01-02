//! One desktop pass reads the current folder, draws its visible cards, then
//! commits the requested navigation, pin or metadata operation after the grid.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
struct Actions {
    enter: Option<u64>,
    keyboard_enter: bool,
    drop_to: Option<(Item, u64)>,
    reposition: Option<(Item, usize)>,
    detach: Option<Item>,
    watch: Option<(String, bool)>,
    join: Option<Vec<Clip>>,
    metadata_changed: bool,
    over_folder: bool,
}

struct Workspace {
    data: Desktop,
    people: Vec<Streamer>,
    live: HashSet<String>,
    mode: Smart,
    now: f64,
    pending: Actions,
}

type Videos = HashMap<String, Clip>;

struct Tile<'a> {
    item: &'a Item,
    rect: Rect,
    media: Rect,
    response: &'a egui::Response,
    toggle: bool,
    drop: bool,
}

// Hold the catalogue lock only while taking a snapshot. Off-screen slots
// need no copies of their clip, additional metadata or AI review.
fn collect_videos<'a>(
    clips: &'a [Clip],
    drafts: impl Iterator<Item = &'a Clip>,
    ids: &HashSet<&str>,
) -> Videos {
    let mut result = HashMap::with_capacity(ids.len());
    for clip in clips.iter().chain(drafts) {
        if result.len() == ids.len() {
            break;
        }
        if ids.contains(clip.id.as_str()) && !result.contains_key(&clip.id) {
            result.insert(clip.id.clone(), clip.clone());
        }
    }
    result
}

impl App {
    pub(in crate::app) fn tab_desktop(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        self.desk.preview.expire(now);
        let (mut d, mut people) = self.cfg(|c| (c.desktop.clone(), c.streamers.clone()));
        people.retain(|s| crate::youtube_live::can_watch(&s.login));
        if d.folder(d.current).is_none() {
            d.current = 0;
        }

        self.desktop_modes(ui, p);
        let mut frame = Workspace {
            data: d,
            people,
            live: self
                .eng
                .status
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(id, s)| s.live.then_some(id.clone()))
                .collect(),
            mode: self.desk.smart,
            now,
            pending: Actions::default(),
        };
        let items = self.desktop_items(ui, &frame);
        let layout = if frame.mode == Smart::Normal {
            frame.data.arrange(&items, None)
        } else {
            items
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, item)| (item, i))
                .collect()
        };
        self.desktop_header(ui, p, &mut frame, !items.is_empty());
        self.desktop_selection(ui, p, &frame, &items);
        self.desktop_grid(ui, p, &mut frame, &items, &layout);
        self.apply_desktop_actions(frame, &items);
    }

    fn desktop_modes(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("smart_desktop")
                .selected_text(self.desk.smart.label())
                .show_combo(ui, |ui| {
                    for mode in [
                        Smart::Normal,
                        Smart::Favorite,
                        Smart::Streamer,
                        Smart::Score,
                        Smart::Date,
                    ] {
                        if ui.fc_value(&mut self.desk.smart, mode, mode.label()).changed() {
                            self.desk.smart_group = None;
                            self.desk.selection.clear();
                        }
                    }
                });
            if w::button(ui, p, "Корзина", Kind::Soft).clicked() {
                self.desk.show(Dialog::Trash);
            }
            if self.desk.imports.is_some() {
                ui.label(crate::t("Импортирую видео…"));
            } else if self.desk.smart == Smart::Normal {
                w::label(ui, p, crate::t("Перетащи видео из проводника"), w::T_HINT, true);
            }
            if self.desk.dialog.is_none() {
                w::label(ui, p, crate::t("F6: к карточкам"), w::T_HINT, true);
            }
        });
    }

    fn desktop_items(&mut self, ui: &mut Ui, frame: &Workspace) -> Vec<Item> {
        let d = &frame.data;
        let smart = frame.mode;
        let at = d.current;
        let mut items: Vec<_> = d
            .folders
            .iter()
            .filter(|f| f.parent == at)
            .map(|f| Item::Folder(f.id))
            .collect();
        items.extend_from_slice(d.pins(at));
        if smart != Smart::Normal {
            let groups = {
                let store = self.store.lock().unwrap();
                let rows = smart_clips(
                    smart,
                    library_clips(&store.clips, self.editor.recording_drafts()),
                    &d.favorite,
                );
                let mut groups = Vec::<(String, Vec<String>)>::new();
                let mut by_name = std::collections::HashMap::new();
                for clip in rows {
                    let group = smart.group(clip);
                    let index = *by_name.entry(group.to_lowercase()).or_insert_with(|| {
                        groups.push((group, Vec::new()));
                        groups.len() - 1
                    });
                    groups[index].1.push(clip.id.clone());
                }
                groups
            };
            if matches!(smart, Smart::Streamer | Smart::Score | Smart::Date) {
                if self
                    .desk
                    .smart_group
                    .as_ref()
                    .is_some_and(|group| !groups.iter().any(|(name, _)| name == group))
                {
                    self.desk.smart_group = None;
                }
                egui::ComboBox::from_id_salt(("smart_desktop_group", smart.label()))
                    .selected_text(self.desk.smart_group.as_deref().unwrap_or(crate::t("Все группы")))
                    .show_combo(ui, |ui| {
                        if ui
                            .fc_value(&mut self.desk.smart_group, None, crate::t("Все группы"))
                            .changed()
                        {
                            self.desk.selection.clear();
                        }
                        for (group, ids) in &groups {
                            if ui
                                .fc_value(
                                    &mut self.desk.smart_group,
                                    Some(group.clone()),
                                    format!("{group} · {}", ids.len()),
                                )
                                .changed()
                            {
                                self.desk.selection.clear();
                            }
                        }
                    })
                    .response
                    .on_hover_text(crate::t("Открыть умную папку. Состав меняется вместе с библиотекой."));
            }
            items = groups
                .into_iter()
                .filter(|(group, _)| self.desk.smart_group.as_ref().is_none_or(|name| name == group))
                .flat_map(|(_, ids)| ids.into_iter().map(Item::Video))
                .collect();
        }
        items
    }

    fn desktop_header(&mut self, ui: &mut Ui, p: &Pal, frame: &mut Workspace, has_items: bool) {
        let pending = &mut frame.pending;
        let d = &mut frame.data;
        let smart = frame.mode;
        let at = d.current;
        let show_actions = at != 0 || has_items;
        let gap = ui.spacing().item_spacing.x;
        let actions_width = w::button_width(ui, "Добавить") + w::button_width(ui, "Новая папка")
            + 2. * gap + if show_actions { w::button_width(ui, "Действия") + gap } else { 0. };
        let compact_header = ui.available_width() < (actions_width + 310.).max(670.);
        let toolbar = |this: &mut Self, ui: &mut Ui| {
            if w::button(
                ui,
                p,
                "Действия",
                if this.desk.tidy { Kind::Accent } else { Kind::Soft },
            )
            .on_hover_text(crate::t("Действия с текущей папкой"))
            .clicked()
                && show_actions
            {
                this.desk.tidy = !this.desk.tidy;
            }
        };
        let buttons = |this: &mut Self, ui: &mut Ui| {
            if w::button(ui, p, "Добавить", Kind::Accent).clicked() {
                this.desk.show(Dialog::Add(0, String::new(), vec![]));
            }
            if w::button(ui, p, "Новая папка", Kind::Soft).clicked() {
                this.desk.show(Dialog::Name(None, String::new(), true));
            }
            if show_actions {
                toolbar(this, ui);
            }
        };
        ui.horizontal(|ui| {
            if smart != Smart::Normal {
                w::title(ui, p, smart.label(), 22.);
                return;
            }
            let path = d.path(at);
            let heading = if path.len() == 1 { 22. } else { w::T_HEAD };
            if path.len() > 1
                && smart == Smart::Normal
                && w::button_compact(ui, p, "Назад", Kind::Soft, true).clicked()
            {
                pending.enter = Some(path[path.len() - 2]);
            }
            // Reserve the translated actions and separators before sharing
            // the remaining width among the visible folder names.
            let mut names = path.len().min(3);
            let separator = |s: &str| ui.painter().layout_no_wrap(s.into(), w::f(w::T_TEXT), p.muted).size().x + 2. * gap;
            let dividers = match path.len() {
                0 | 1 => 0.,
                2 => separator("/"),
                3 => 2. * separator("/"),
                _ => separator("… /") + separator("/"),
            };
            let mut budget = ui.available_width() - dividers - if compact_header { 0. } else { actions_width };
            for (index, k) in path.iter().enumerate() {
                if index != 0 && index + 2 < path.len() {
                    continue;
                }
                if index != 0 {
                    w::label(
                        ui,
                        p,
                        if index > 1 && index + 2 == path.len() {
                            "… /"
                        } else {
                            "/"
                        },
                        w::T_TEXT,
                        true,
                    );
                }
                let full = d.title(*k);
                let label = fit_text(
                    ui.painter(),
                    full,
                    w::fb(heading),
                    (budget / names as f32).max(0.),
                    false,
                );
                let r = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(label)
                                .font(w::fb(heading))
                                .color(if *k == at { p.text } else { p.muted }),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text(d.breadcrumb(*k));
                budget -= r.rect.width();
                names -= 1;
                if *k != at {
                    if r.clicked() {
                        pending.enter = Some(*k)
                    }
                    if let Some(i) = r.dnd_release_payload::<Item>() {
                        pending.drop_to = Some(((*i).clone(), *k))
                    }
                }
            }
            if !compact_header {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    buttons(self, ui);
                });
            }
        });
        if smart == Smart::Normal && compact_header {
            ui.horizontal_wrapped(|ui| buttons(self, ui));
        }
        if smart == Smart::Normal && self.desk.tidy {
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, "Выровнять по сетке", Kind::Soft).clicked() {
                    d.slots.retain(|(f, _, _)| *f != at);
                    pending.metadata_changed = true;
                    self.desk.tidy = false;
                }
                if at != 0 && w::button(ui, p, "Переименовать", Kind::Soft).clicked() {
                    self.desk.show(Dialog::Name(Some(at), d.title(at).into(), true));
                    self.desk.tidy = false;
                }
                if at != 0 && w::button(ui, p, "Удалить папку…", Kind::Soft).clicked() {
                    self.desk.show(Dialog::Delete(at));
                    self.desk.tidy = false;
                }
            });
        }
        ui.add_space(6.);
        ui.separator();
    }

    fn desktop_selection(&mut self, ui: &mut Ui, p: &Pal, frame: &Workspace, items: &[Item]) {
        let d = &frame.data;
        let smart = frame.mode;
        if !self.desk.selection.is_empty() {
            let visible: HashSet<_> = items.iter().collect();
            self.desk.selection.retain(|item| visible.contains(item));
        }
        if self.desk.dialog.is_none()
            && ui.is_enabled()
            && self.compilation_dlg.is_none()
            && !egui::Popup::is_any_open(ui.ctx())
        {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::A)) {
                self.desk.selection = items.to_vec();
            }
            if self.desk.marquee.is_none() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.desk.selection.clear();
            }
        }
        if !matches!(self.desk.selection.as_slice(), [] | [Item::Folder(_)]) {
            let selected: Vec<_> = {
                let store = self.store.lock().unwrap();
                let available: HashSet<_> = store
                    .clips
                    .iter()
                    .chain(self.editor.recording_drafts())
                    .map(|clip| clip.id.as_str())
                    .collect();
                self.desk
                    .selection
                    .iter()
                    .filter_map(|item| match item {
                        Item::Video(id) if available.contains(id.as_str()) => Some(id.clone()),
                        _ => None,
                    })
                    .collect()
            };
            let count = selected.len();
            let mut edit = false;
            let mut compile = false;
            ui.horizontal_wrapped(|ui| {
                w::label(
                    ui,
                    p,
                    crate::tf!("Выбрано · {}", self.desk.selection.len()),
                    w::T_TEXT,
                    true,
                );
                if count != 0 && w::button(ui, p, "Редактор", Kind::Soft).clicked() {
                    edit = true;
                }
                if count > 1 && w::button(ui, p, "Подборка", Kind::Soft).clicked() {
                    compile = true;
                }
                if smart == Smart::Normal
                    && !d.folders.is_empty()
                    && w::button(ui, p, "Переместить…", Kind::Soft).clicked()
                {
                    self.desk.show(Dialog::To(self.desk.selection.clone(), true));
                }
                if w::button(ui, p, "Снять выбор", Kind::Soft).clicked() {
                    self.desk.selection.clear();
                }
            });

            if !edit && !compile {
                return;
            }
            let chosen = {
                let ids = selected.iter().map(String::as_str).collect();
                let store = self.store.lock().unwrap();
                let mut clips = collect_videos(&store.clips, self.editor.recording_drafts(), &ids);
                selected.iter().filter_map(|id| clips.remove(id)).collect()
            };
            if edit {
                self.open_editor_group(chosen, frame.now);
            } else if compile {
                self.open_compilation(chosen);
            }
        }
    }

    fn desktop_grid(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        items: &[Item],
        layout: &[(Item, usize)],
    ) {
        let at = frame.data.current;
        let smart = frame.mode;
        let cols = ((ui.available_width() - 12.) / 158.).floor().max(1.) as usize;
        let step = vec2(((ui.available_width() - 12.) / cols as f32).floor(), 152.);
        let height = ui.available_height();
        let keyboard_jump = std::mem::take(&mut self.desk.focus_contents)
            || (self.desk.dialog.is_none()
                && self.compilation_dlg.is_none()
                && ui.is_enabled()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F6)));
        egui::ScrollArea::vertical()
            .id_salt(("workspace", at))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let grid_width = step.x * cols as f32;
                let grid_height = layout.iter().map(|(_, slot)| *slot).max()
                    .map_or(0., |last| (last / cols + 2) as f32 * step.y);
                let start = ui.cursor().min + vec2(((ui.available_width() - grid_width) * 0.5).max(0.), 0.);
                let grid = |slot: usize| {
                    Rect::from_min_size(
                        start + vec2((slot % cols) as f32 * step.x, (slot / cols) as f32 * step.y),
                        step,
                    )
                    .shrink(5.)
                };
                let area = Rect::from_min_size(start, vec2(grid_width, grid_height.max(height)));
                let canvas = self.desk.select_area(ui, p, area, layout, grid);
                self.desktop_canvas(ui, p, frame, items, &canvas, area);
                let dragging = egui::DragAndDrop::payload::<Item>(ui.ctx());
                let mut ids: HashSet<_> = layout
                    .iter()
                    .filter_map(|(item, slot)| match item {
                        Item::Video(id) if ui.is_rect_visible(grid(*slot)) => Some(id.as_str()),
                        _ => None,
                    })
                    .collect();
                if let Some(Item::Video(id)) = dragging.as_deref() {
                    ids.insert(id.as_str());
                }
                let videos = if ids.is_empty() {
                    Videos::new()
                } else {
                    let store = self.store.lock().unwrap();
                    collect_videos(&store.clips, self.editor.recording_drafts(), &ids)
                };
                let focus_slot = keyboard_jump
                    .then(|| {
                        layout
                            .iter()
                            .filter(|(item, slot)| {
                                ui.is_rect_visible(grid(*slot))
                                    && match item {
                                        Item::Folder(_) => true,
                                        Item::Video(k) => videos.contains_key(k),
                                        Item::Channel(k) => frame.people.iter().any(|s| s.login == *k),
                                    }
                            })
                            .map(|(_, slot)| *slot)
                            .min()
                    })
                    .flatten();
                for (item, slot) in layout {
                    let tile = grid(*slot);
                    if !ui.is_rect_visible(tile) {
                        continue;
                    }

                    self.desktop_tile(ui, p, frame, &videos, item, (tile, focus_slot == Some(*slot)));
                }
                let pending = &mut frame.pending;
                if smart == Smart::Normal
                    && !pending.over_folder
                    && let Some(item) = egui::DragAndDrop::payload::<Item>(ui.ctx())
                    && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    && area.contains(pos)
                    && ui.clip_rect().contains(pos)
                {
                    let offset = pos - start;
                    let dst = (offset.y / step.y) as usize * cols + (offset.x / step.x) as usize;
                    ui.painter().rect_stroke(
                        grid(dst),
                        if p.glass { 8 } else { 12 },
                        Stroke::new(1.5, if p.glass { p.text } else { p.accent }),
                        StrokeKind::Inside,
                    );
                    if ui.input(|i| i.pointer.any_released()) {
                        pending.reposition = Some(((*item).clone(), dst));
                    }
                }
            });
    }

    fn desktop_canvas(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        items: &[Item],
        canvas: &egui::Response,
        area: Rect,
    ) {
        let smart = frame.mode;
        let pending = &mut frame.pending;
        let d = &mut frame.data;
        let at = d.current;
        canvas.context_menu(|ui| {
            ui.set_min_width(182.);
            if smart == Smart::Normal {
                for (label, dialog) in [
                    (crate::t("Создать папку"), Dialog::Name(None, String::new(), true)),
                    (crate::t("Добавить стримера"), Dialog::Add(0, String::new(), vec![])),
                    (crate::t("Добавить клипы"), Dialog::Add(1, String::new(), vec![])),
                ] {
                    if ui.fc_button(label).clicked() {
                        self.desk.show(dialog);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.fc_button(crate::t("Выровнять по сетке")).clicked() {
                    d.slots.retain(|(f, _, _)| *f != at);
                    pending.metadata_changed = true;
                    ui.close();
                }
            }
            if !items.is_empty() && ui.fc_button(crate::t("Выделить всё")).clicked() {
                self.desk.selection = items.to_vec();
                ui.close();
            }
            if !self.desk.selection.is_empty() && ui.fc_button(crate::t("Снять выделение")).clicked() {
                self.desk.selection.clear();
                ui.close();
            }
            if ui.fc_button(crate::t("Корзина")).clicked() {
                self.desk.show(Dialog::Trash);
                ui.close();
            }
        });
        if items.is_empty() {
            let title = if smart == Smart::Favorite {
                crate::t("Нет избранных клипов")
            } else if at == 0 {
                crate::t("Рабочий стол пуст")
            } else {
                crate::t("Папка пуста")
            };
            let hint = if smart == Smart::Favorite {
                crate::t("Добавь клип в избранное через меню ⋯")
            } else if smart == Smart::Normal {
                crate::t("Перетащи видео сюда или нажми «Добавить»")
            } else {
                crate::t("В библиотеке пока нет клипов")
            };
            let paint = ui.painter_at(area);
            let centered = |text: &str, font, ink| {
                let mut job = egui::text::LayoutJob::simple(text.into(), font, ink, area.width().max(1.));
                job.halign = egui::Align::Center;
                paint.layout_job(job)
            };
            let title = centered(title, w::fb(w::T_TITLE), p.text);
            let hint = centered(hint, w::f(w::T_TEXT), p.muted);
            let text_h = title.size().y + 6. + hint.size().y;
            let art_h = if area.height() >= text_h + 88. { 76. } else { 0. };
            let mut at = area.center() - vec2(0., 0.5 * (text_h + art_h));
            if art_h > 0. {
                folder_icon(ui, p, Rect::from_center_size(at + vec2(0., 32.), vec2(88., 64.)), false);
                at.y += art_h;
            }
            let hint_at = at + vec2(0., title.size().y + 6.);
            paint.galley(at, title, p.text);
            paint.galley(hint_at, hint, p.muted);
        }
    }

    fn desktop_tile(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        videos: &Videos,
        item: &Item,
        placement: (Rect, bool),
    ) {
        let (tile, focused) = placement;
        let at = frame.data.current;
        let id = ui.make_persistent_id(("tile", at, item));
        let r = ui.interact(tile, id, Sense::click_and_drag());
        if focused && r.enabled() {
            r.request_focus();
        }
        r.dnd_set_drag_payload(item.clone());
        let drop = r.dnd_hover_payload::<Item>().is_some_and(|v| *v != *item);
        let selected = self
            .desk
            .marquee
            .as_ref()
            .map_or(&self.desk.selection, |m| &m.live)
            .contains(item);
        let mut secondary = if p.glass {
            let picked = w::glass_progress(ui, id.with("tile-picked"), selected || drop);
            let hover = w::glass_progress(ui, id.with("tile-hover"), r.hovered() || r.dragged());
            let ink = cards::library_ink(p, picked, hover);
            if picked > 0. || hover > 0. {
                ui.painter().rect_filled(tile, 8, ink.wash);
            }
            if selected {
                cards::tick(ui, &r, tile.min + vec2(12., 8.), p.text);
            }
            if drop {
                ui.painter().hline(
                    tile.shrink(8.).x_range(),
                    tile.bottom() - 3.,
                    Stroke::new(2., p.text),
                );
            }
            ink.secondary
        } else {
            if r.hovered() || drop || r.dragged() {
                ui.painter().rect_filled(
                    tile,
                    12,
                    if drop {
                        p.accent.gamma_multiply(0.25)
                    } else {
                        p.soft
                    },
                );
            }
            if selected {
                ui.painter().rect_filled(tile, 12, p.accent.gamma_multiply(0.14));
                ui.painter()
                    .rect_stroke(tile, 12, Stroke::new(1.5, p.accent), StrokeKind::Inside);
            }
            p.muted
        };
        let toggle = r.clicked_by(egui::PointerButton::Primary)
            && ui.input(|i| i.modifiers.command || i.modifiers.shift);
        if toggle {
            if selected {
                self.desk.selection.retain(|k| k != item);
            } else {
                self.desk.selection.push(item.clone());
            }
        }
        let media = Rect::from_center_size(tile.center_top() + vec2(0., 52.), vec2(126., 74.));

        let cell = Tile {
            item,
            rect: tile,
            media,
            response: &r,
            toggle,
            drop,
        };
        let (title, sub) = match item {
            Item::Folder(k) => self.desktop_folder_tile(ui, p, frame, &cell, k),
            Item::Video(key) => self.desktop_clip_tile(ui, p, frame, &cell, key, videos),
            Item::Channel(key) => {
                let (title, subtitle, live) = self.desktop_channel_tile(ui, p, frame, &cell, key);
                if live { secondary = w::link_ink(p); }
                (title, subtitle)
            }
        };
        if r.dragged()
            && let Some(mouse) = ui.input(|i| i.pointer.interact_pos())
        {
            let ghost = ui
                .ctx()
                .layer_painter(egui::LayerId::new(egui::Order::Tooltip, id.with("ghost")));
            let pos = mouse + vec2(16., 12.);
            let panel = Rect::from_min_size(pos, vec2(146., 42.));
            if p.glass {
                w::paint_control_surface(&ghost, panel, p, 8);
            } else {
                ghost.rect_filled(panel, 9, p.soft_hover);
                ghost.rect_stroke(panel, 9, Stroke::new(1., p.accent), StrokeKind::Inside);
            }
            ghost.text(
                panel.center(),
                Align2::CENTER_CENTER,
                truncate(ui, &title, 130.),
                w::fb(w::T_TEXT),
                p.text,
            );
        }
        let painter = ui.painter();
        let short = fit_text(painter, &title, w::fb(w::T_TEXT), tile.width() - 10., false);
        let short_sub = fit_text(painter, &sub, w::f(w::T_HINT), tile.width() - 10., true);
        if short_sub != sub {
            r.clone().on_hover_text(format!("{title}\n{sub}"));
        } else if short != title {
            r.clone().on_hover_text(&title);
        }
        painter.text(
            tile.center_top() + vec2(0., 103.),
            Align2::CENTER_CENTER,
            short,
            w::fb(w::T_TEXT),
            p.text,
        );
        painter.text(
            tile.center_top() + vec2(0., 123.),
            Align2::CENTER_CENTER,
            short_sub,
            w::f(w::T_HINT),
            secondary,
        );
        let rect = Rect::from_min_size(tile.right_top() + vec2(-28., 1.), vec2(28., 24.));
        let more = ui
            .interact(rect, id.with("more"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        more.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, more.enabled(), crate::t("Ещё действия")));
        if r.hovered() || more.hovered() || more.has_focus() {
            let tint = if p.glass {
                p.text
            } else {
                w::accent_glyph_between(p, p.text, p.bg, p.soft, p.soft, false)
            };
            // Same top rail as the colour, favourite and selection marks.
            let at = tile.right_top() + vec2(-12., 8.);
            w::icon_hover_for(
                ui,
                at,
                '\u{e1fe}',
                15.,
                tint,
                more.id,
                more.enabled() && (more.hovered() || more.has_focus()),
            );
        }

        let mut actions = |ui: &mut Ui| self.desktop_tile_actions(ui, p, frame, item, &title, videos);
        r.context_menu(&mut actions);
        egui::Popup::menu(&more).show(actions);
    }

    fn desktop_folder_tile(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        cell: &Tile,
        k: &u64,
    ) -> (String, String) {
        let d = &frame.data;
        let pending = &mut frame.pending;
        let Tile {
            item,
            media,
            response: r,
            toggle,
            drop,
            ..
        } = *cell;
        if drop {
            pending.over_folder = true;
            if let Some(i) = r.dnd_release_payload::<Item>() {
                pending.drop_to = Some(((*i).clone(), *k));
            }
        }

        let title = d.title(*k).to_owned();
        let count = d.pins(*k).len() + d.folders.iter().filter(|f| f.parent == *k).count();
        folder_tile_icon(
            ui,
            p,
            Rect::from_center_size(media.center(), vec2(89., 66.)),
            count > 0,
            r.id,
            r.enabled()
                && !r.dragged()
                && (if drop {
                    p.glass
                } else {
                    r.hovered() || r.has_focus()
                }),
        );
        let sub = if count == 0 {
            crate::t("Пусто").into()
        } else {
            format!(
                "{count} {}",
                crate::app::count_noun(count, [crate::t("объект"), crate::t("объекта"), crate::t("объектов")])
            )
        };
        r.clone().on_hover_ui(|ui| {
            ui.strong(&title);
            let store = self.store.lock().unwrap();
            let mut shown = 0;
            for child in d.folders.iter().filter(|f| f.parent == *k).take(6) {
                ui.label(crate::tf!("Папка: {}", child.name));
                shown += 1;
            }
            for entry in d.pins(*k).iter().take(6usize.saturating_sub(shown)) {
                ui.label(match entry {
                    Item::Video(key) => store
                        .clips
                        .iter()
                        .chain(self.editor.recording_drafts())
                        .find(|c| &c.id == key)
                        .map(clip_name)
                        .unwrap_or_else(|| crate::t("Клип недоступен").into()),
                    Item::Channel(key) => crate::kick::slug(key).into(),
                    Item::Folder(key) => d.title(*key).into(),
                });
                shown += 1;
            }
            if count > shown {
                ui.label(crate::tf!("И ещё {}", count - shown));
            }
            if count == 0 {
                ui.label(crate::t("Пусто"));
            }
            ui.small(crate::t("Открыть: двойной щелчок или Enter"));
        });
        if desktop_folder_activate(ui, p, r, &title) && !toggle {
            pending.keyboard_enter = !r.clicked_by(egui::PointerButton::Primary);
            pending.enter = Some(*k);
        } else if r.clicked() && !toggle {
            self.desk.selection = vec![item.clone()];
        }
        (title, sub)
    }

    fn desktop_clip_tile(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        cell: &Tile,
        key: &String,
        videos: &Videos,
    ) -> (String, String) {
        let d = &frame.data;
        let now = frame.now;
        let pending = &mut frame.pending;
        let smart = frame.mode;
        let Tile {
            item,
            rect: tile,
            media,
            response: r,
            toggle,
            drop,
        } = *cell;
        let title;
        let mut sub;
        if let Some(c) = videos.get(key) {
            if drop
                && r.dnd_hover_payload::<Item>().is_some_and(|v| {
                    matches!(*v, Item::Video(_))
                        && !(self.desk.selection.len() > 1 && self.desk.selection.contains(v.as_ref()))
                })
            {
                pending.over_folder = true;
                if let Some(origin) = r.dnd_release_payload::<Item>()
                    && let Item::Video(from) = origin.as_ref()
                    && from != key
                    && let Some(first) = videos.get(from)
                {
                    pending.join = Some(vec![first.clone(), c.clone()]);
                }
            }
            if let Some(i) = d.colors.get(key).and_then(|i| DESKTOP_COLORS.get(*i as usize)) {
                let at = if p.glass { vec2(27., 8.) } else { vec2(12., 8.) };
                ui.painter().circle_filled(tile.left_top() + at, 4., i.1);
            }
            if d.favorite.contains(key) {
                let (x, ink) = if p.glass {
                    (42., p.text)
                } else {
                    (
                        27.,
                        w::accent_glyph_between(p, p.text, p.bg, p.soft, p.soft, false),
                    )
                };
                w::icon_hover_for(
                    ui,
                    tile.min + vec2(x, 8.),
                    '\u{e0ea}',
                    14.,
                    ink,
                    r.id.with("bookmark"),
                    !r.dragged() && (r.hovered() || r.has_focus()),
                );
            }
            r.clone().on_hover_ui(|ui| {
                ui.label(clip_name(c));
                self.desk.preview.show(ui, c, now);
            });
            self.want_thumb(c);
            title = clip_name(c);
            sub = crate::app::media_duration(self.editor.library_duration(c));
            let group = smart.group(c);
            if !group.is_empty() {
                sub = format!("{group} · {sub}");
            }
            if let Some(Thumb::Ready(t, _)) = self.thumbs.get(key) {
                ui.painter().rect_filled(media, 8, Color32::BLACK);
                let sz = t.size_vec2();
                let target = Rect::from_center_size(
                    media.center(),
                    sz * (media.width() / sz.x).min(media.height() / sz.y),
                );
                egui::Image::new((t.id(), target.size()))
                    .corner_radius(6)
                    .paint_at(ui, target);
            } else {
                let backing = if p.glass {
                    cards::neutral(p, 0.065)
                } else {
                    Color32::BLACK
                };
                ui.painter().rect_filled(media, 8, backing);
                let icon_ink = if p.glass { p.text } else { p.muted };
                w::icon_hover_for(
                    ui,
                    media.center(),
                    '\u{e3d0}',
                    24.,
                    icon_ink,
                    r.id,
                    r.enabled() && (r.hovered() || r.has_focus()) && !r.dragged(),
                );
            }
            let (open, pointer) = desktop_video_activate(ui, p, r, &title);
            if open || (pointer && !toggle && (r.double_clicked() || self.desk.selection.is_empty())) {
                self.open_editor(Some(c.clone()), now);
            } else if pointer && !toggle {
                self.desk.selection = vec![item.clone()];
            }
        } else {
            title = crate::t("Клип недоступен").into();
            sub = crate::t("Ярлык в корзину").into();
        }
        (title, sub)
    }

    fn desktop_channel_tile(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        cell: &Tile,
        key: &String,
    ) -> (String, String, bool) {
        let people = &frame.people;
        let Tile {
            media,
            response: r,
            toggle,
            ..
        } = *cell;
        let title;
        let sub;
        let mut active = false;
        if let Some(s) = people.iter().find(|s| &s.login == key) {
            title = nick(s).to_owned();
            desktop_tile_access(ui, p, r, &crate::tf!("Настройки стримера: {title}"));
            let rows: Vec<_> = std::iter::once(s)
                .chain(people.iter().filter(|v| v.linked_to.as_ref() == Some(key)))
                .collect();
            let n = rows.iter().filter(|v| v.watch).count();
            let on_air: Vec<_> = rows.iter().copied().filter(|v| frame.live.contains(&v.login)).collect();
            active = !on_air.is_empty();
            let center = media.center() - vec2(0., 12.);
            let avatar = if p.glass {
                cards::neutral(p, 0.08)
            } else {
                p.soft_hover
            };
            ui.painter().circle_filled(center, 26., avatar);
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                title.chars().take(2).collect::<String>().to_uppercase(),
                w::fb(w::T_TITLE),
                p.text,
            );
            w::dot(
                ui,
                center + vec2(18., 18.),
                5.,
                if active { p.live } else { p.idle },
            );
            for (i, v) in rows.iter().enumerate() {
                w::paint_platform_hover(
                    ui,
                    Rect::from_center_size(
                        media.center() + vec2((i as f32 - (rows.len() - 1) as f32 / 2.) * 24., 27.),
                        vec2(20., 20.),
                    ),
                    crate::kick::site(&v.login),
                    r.id.with(("platform", i)),
                    !r.dragged() && (r.hovered() || r.has_focus()),
                );
            }
            sub = if active {
                if n == 0 {
                    crate::t("В эфире · авто выкл.").into()
                } else if rows.len() == 1 {
                    crate::t("В эфире · авто вкл.").into()
                } else {
                    crate::tf!("В эфире · авто {n}/{}", rows.len())
                }
            } else if n == 0 {
                crate::t("Автоклипы выкл.").into()
            } else if rows.len() == 1 {
                crate::t("Автоклипы вкл.").into()
            } else {
                crate::tf!("Автоклипы · {n}/{}", rows.len())
            };
            if active && !ui.input(|i| i.modifiers.command || i.modifiers.shift) {
                let bounds=Rect::from_center_size(cell.rect.center_top()+vec2(0.,123.),vec2(cell.rect.width()-6.,24.));
                let play=ui.interact(bounds,r.id.with("watch-live"),Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let name=&title;
                let hint=crate::tf!("Смотреть эфир · {name}");
                play.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,play.enabled(),&hint));
                let play=play.on_hover_text(hint);
                if let [only]=on_air.as_slice() {
                    if play.clicked(){self.open_live_player(&only.login);}
                }else{
                    egui::Popup::menu(&play).show(|ui|{
                        for row in &on_air {
                            let name=format!("{} · {}",crate::kick::site(&row.login),crate::kick::slug(&row.login));
                            if ui.fc_button(name).clicked() {
                                self.open_live_player(&row.login);
                                ui.close();
                            }
                        }
                    });
                }
            }
            if r.clicked() && !toggle {
                self.edit_live(s.clone());
            }
        } else {
            title = crate::t("Канал недоступен").into();
            sub = String::new();
        }
        (title, sub, active)
    }

    fn desktop_tile_actions(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &mut Workspace,
        item: &Item,
        title: &str,
        videos: &Videos,
    ) {
        let d = &mut frame.data;
        let at = d.current;
        let smart = frame.mode;
        let people = &frame.people;
        let pending = &mut frame.pending;
        if let Item::Folder(k) = item
            && ui.fc_button(crate::t("Переименовать")).clicked()
        {
            self.desk.show(Dialog::Name(Some(*k), title.to_owned(), true));
            ui.close();
        }
        if let Item::Channel(k) = item {
            for row in people
                .iter()
                .filter(|s| &s.login == k || s.linked_to.as_ref() == Some(k))
            {
                let mut on = row.watch;
                if w::check(ui, p, &mut on, crate::kick::site(&row.login)).changed() {
                    pending.watch = Some((row.login.clone(), on));
                }
            }
        }
        if let Item::Video(k) = item
            && let Some(c) = videos.get(k)
        {
            let is_favorite = d.favorite.contains(k);
            if ui
                .fc_button(if is_favorite {
                    crate::t("Убрать из избранного")
                } else {
                    crate::t("В избранное")
                })
                .clicked()
            {
                if is_favorite {
                    d.favorite.remove(k);
                } else {
                    d.favorite.insert(k.clone());
                }
                pending.metadata_changed = true;
                ui.close();
            }
            ui.fc_menu(crate::t("Цветная метка"), |ui| {
                for (index, (name, color)) in DESKTOP_COLORS.iter().enumerate() {
                    if ui.fc_button(egui::RichText::new(crate::t(name)).color(*color)).clicked() {
                        d.colors.insert(k.clone(), index as u8);
                        pending.metadata_changed = true;
                        ui.close();
                    }
                }
                if ui.fc_button(crate::t("Без метки")).clicked() {
                    d.colors.remove(k);
                    pending.metadata_changed = true;
                    ui.close();
                }
            });
            if ui.fc_button(crate::t("Выделить")).clicked() {
                if !self.desk.selection.contains(item) {
                    self.desk.selection.push(item.clone());
                }
                ui.close();
            }
            if ui.fc_button(crate::t("Смотреть")).clicked() {
                if let Some(path) = c.file() {
                    open_path(path)
                } else {
                    self.say_err(crate::t("Файл не найден"))
                }
                ui.close();
            }
            if ui.fc_button(crate::t("В проводнике")).clicked() {
                if let Some(path) = c.file() {
                    reveal(path)
                } else {
                    self.say_err(crate::t("Файл не найден"))
                }
                ui.close();
            }
            if ui.fc_button(crate::t("Добавить ещё в папку…")).clicked() {
                self.desk.send(vec![item.clone()]);
                ui.close();
            }
        }
        if smart == Smart::Normal
            && (d
                .folders
                .iter()
                .any(|f| f.id != at && item != &Item::Folder(f.id))
                || at != 0)
            && ui.fc_button(crate::t("Переместить…")).clicked()
        {
            self.desk.show(Dialog::To(self.desk.moving(item), true));
            ui.close();
        }
        if smart == Smart::Normal
            && ui
                .fc_button(if matches!(item, Item::Folder(_)) {
                    crate::t("Удалить папку…")
                } else if at == 0 {
                    crate::t("Убрать со стола")
                } else {
                    crate::t("Ярлык в корзину")
                })
                .clicked()
        {
            if let Item::Folder(k) = item {
                self.desk.show(Dialog::Delete(*k))
            } else {
                pending.detach = Some(item.clone())
            }
            ui.close();
        }
    }

    fn apply_desktop_actions(&mut self, frame: Workspace, items: &[Item]) {
        let Workspace {
            data: mut d, pending, ..
        } = frame;
        let Actions {
            enter,
            keyboard_enter,
            drop_to,
            reposition,
            detach,
            watch,
            join,
            metadata_changed,
            ..
        } = pending;
        if let Some((key, on)) = watch {
            self.set_cfg(|c| {
                if let Some(s) = c.streamers.iter_mut().find(|s| s.login == key) {
                    s.watch = on;
                }
            });
            self.eng.sync_watchers();
        }
        if let Some(clips) = join {
            self.open_compilation(clips);
        }
        if let Some((item, target)) = drop_to {
            let moving = self.desk.moving(&item);
            if let Err(msg) = d.place(&moving, target, true) {
                self.say_hint(msg);
                return;
            }
        } else if let Some((item, slot)) = reposition {
            d.arrange(items, Some((&item, slot)));
        } else if let Some(i) = detach {
            d.discard(&i);
        } else if let Some(k) = enter {
            d.current = k;
            self.desk.focus_contents = keyboard_enter;
            self.desk.selection.clear();
            self.desk.tidy = false;
        } else if !metadata_changed {
            return;
        }
        self.save_desktop(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_and_dragged_cards_need_copies_and_the_catalog_wins() {
        let catalog = [
            Clip {
                id: "1".into(),
                title: "published".into(),
                ..Default::default()
            },
            Clip {
                id: "2".into(),
                ..Default::default()
            },
        ];
        let drafts = [
            Clip {
                id: "1".into(),
                title: "draft".into(),
                ..Default::default()
            },
            Clip {
                id: "3".into(),
                ..Default::default()
            },
        ];
        let found = collect_videos(&catalog, drafts.iter(), &HashSet::from(["3", "1"]));
        assert_eq!(found.len(), 2);
        assert!(found.contains_key("3"));
        assert!(!found.contains_key("2"));
        assert_eq!(found["1"].title, "published");
    }
}
