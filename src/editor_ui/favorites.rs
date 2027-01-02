//! Shortcuts only navigate the existing inspector. No command starts a job or changes the edit.
use super::*;

const LIMIT: usize = 4;
const PANELS: [&str; TOOLS.len()] = [
    "frames",
    "text",
    "captions",
    "media",
    "background",
    "image",
    "blur",
    "chat",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Favorite {
    Panel(usize),
    FrameKeys,
    Follow,
    SubtitleStyle,
    Privacy,
}

impl Favorite {
    fn all() -> impl Iterator<Item = Self> {
        (0..TOOLS.len()).map(Self::Panel).chain([
            Self::FrameKeys,
            Self::Follow,
            Self::SubtitleStyle,
            Self::Privacy,
        ])
    }

    fn key(self) -> &'static str {
        match self {
            Self::Panel(index) => PANELS[index],
            Self::FrameKeys => "frame_keys",
            Self::Follow => "follow",
            Self::SubtitleStyle => "subtitle_style",
            Self::Privacy => "privacy",
        }
    }

    fn panel(self) -> usize {
        match self {
            Self::Panel(index) => index,
            Self::FrameKeys | Self::Follow => 0,
            Self::SubtitleStyle => 2,
            Self::Privacy => BLUR_TOOL,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Panel(index) => crate::t(TOOLS[index]),
            Self::FrameKeys => crate::t("Ключевые кадры рамки"),
            Self::Follow => crate::t("Автокадрирование"),
            Self::SubtitleStyle => crate::t("Вид субтитров"),
            Self::Privacy => crate::t("Личные данные"),
        }
    }

    fn saved(keys: &[String]) -> Vec<Self> {
        let mut saved = Vec::new();
        for key in keys {
            if let Some(item) = Self::all().find(|item| item.key() == key)
                && !saved.contains(&item)
            {
                saved.push(item);
                if saved.len() == LIMIT {
                    break;
                }
            }
        }
        saved
    }
}

#[derive(Default)]
pub(super) struct Guide {
    pub(super) changed: bool,
    pub(super) buttons: Vec<egui::Id>,
    pub(super) hints: HashMap<&'static str, u64>,
    reveal: Option<Favorite>,
    detail: Option<(Favorite, u64)>,
    choosing: bool,
    focus_first: bool,
}

impl Guide {
    pub(super) fn owns_focus(&self, id: egui::Id) -> bool {
        self.buttons.contains(&id)
    }

    pub(super) fn reveal_camera(&self) -> bool {
        matches!(self.reveal, Some(Favorite::FrameKeys | Favorite::Follow))
    }
}

impl EditorUi {
    pub(crate) fn take_preferences_changed(&mut self) -> bool {
        std::mem::take(&mut self.guide.changed)
    }

    fn set_favorite(&mut self, item: Favorite, pin: bool) {
        let mut store = self.store.lock().unwrap();
        let keys = &mut store.cfg.editor_favorites;
        if pin {
            if keys.iter().any(|key| key == item.key()) || Favorite::saved(keys).len() == LIMIT {
                return;
            }
            keys.push(item.key().to_owned());
        } else {
            let before = keys.len();
            keys.retain(|key| key != item.key());
            if keys.len() == before {
                return;
            }
        }
        drop(store);
        self.guide.changed = true;
        self.ctx.request_repaint();
    }

    pub(super) fn reveal_inspector(&mut self, item: Favorite) {
        let panel = item.panel();
        let preview = usize::from(panel != 0);
        self.set_tool(panel, self.ctx.input(|i| i.time));
        self.guide.reveal = Some(item);
        self.tracks_sidebar = true;
        self.tracks_sidebar_tab = 0;
        self.tracks_preview = preview;
        self.narrow_page = 1;
        self.narrow_tool_view = Some((panel, preview));
    }

    fn open_favorite(&mut self, item: Favorite, narrow: bool) {
        self.reveal_inspector(item);
        let preview = self.tracks_preview;
        if self.large_preview.is_some() {
            // The narrow enlarged monitor has no inspector.
            self.preview_mode((!narrow).then_some(preview));
        } else if !narrow && !self.tracks_expanded {
            self.show_tool_monitor(preview);
        }
        self.ctx.request_repaint();
    }

    pub(super) fn reveal_favorite(&mut self, ui: &Ui, item: Favorite) -> bool {
        if self.guide.reveal != Some(item) {
            return false;
        }
        self.guide.reveal = None;
        ui.scroll_to_cursor(Some(egui::Align::TOP));
        true
    }

    // Prefer a visible, expanded section over its parent in the one-step Add action.
    pub(super) fn favorite_detail(&mut self, ui: &Ui, item: Favorite) {
        if ui.clip_rect().contains(ui.next_widget_position()) {
            self.guide.detail = Some((item, ui.ctx().cumulative_frame_nr()));
        }
    }

    pub(super) fn favorite_menu(&mut self, ui: &mut Ui, p: &Pal, narrow: bool) {
        self.guide.buttons.clear();
        let saved = Favorite::saved(&self.store.lock().unwrap().cfg.editor_favorites);
        let title = crate::t("Избранное");
        let full = crate::t("Избранные инструменты");
        let caption = ui.available_width() >= if narrow { 350. } else { 360. };
        let width = if caption {
            w::button_width(ui, title) + 35.
        } else {
            46.
        };
        let height = if narrow { 26. } else { w::CTL_H };
        let (r, trigger) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        self.guide.buttons.push(trigger.id);
        #[cfg(debug_assertions)]
        crate::selftest::usability::track(ui.ctx(), "ux-favorites", r);
        w::paint_named_button_frame(ui, p, r, &trigger, full, Kind::Soft, true);
        let rect = w::painted_rect(ui, p, &trigger, r);
        let hot = trigger.enabled() && (trigger.hovered() || trigger.has_focus());
        let star = if p.glass || saved.is_empty() {
            p.text
        } else {
            w::accent_glyph_between(p, p.text, p.soft, p.soft_hover, p.soft, true)
        };
        w::icon_hover_for(
            ui,
            rect.left_center() + vec2(16., 0.),
            '\u{e46a}',
            18.,
            star,
            trigger.id,
            hot,
        );
        if caption {
            w::icon_label(
                ui.painter(),
                rect.center() + vec2(2., 0.),
                Align2::CENTER_CENTER,
                title,
                w::fb(w::T_TEXT),
                p.text,
            );
        }
        let trigger = trigger
            .on_hover_text(full)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let menu_width = (ui.ctx().content_rect().width() - 24.).clamp(196., 294.);
        let menu = egui::Popup::menu(&trigger)
            .id(trigger.id.with("editor_favorites"))
            .align(egui::RectAlign::BOTTOM_END)
            .width(menu_width)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let open = menu.is_open();
        let arrow = if open { '\u{e13c}' } else { '\u{e136}' };
        w::icon_hover_for(
            ui,
            rect.right_center() - vec2(13., 0.),
            arrow,
            14.,
            p.text,
            trigger.id,
            hot,
        );
        let now = ui.ctx().cumulative_frame_nr();
        let current = self
            .guide
            .detail
            .filter(|(item, pass)| item.panel() == self.tool && now <= pass + 1)
            .map_or(Favorite::Panel(self.tool), |(item, _)| item);
        if !open || trigger.clicked() {
            self.guide.choosing = false;
            self.guide.focus_first = trigger.clicked() && trigger.interact_pointer_pos().is_none();
        }
        let restore = open && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let list_height = (ui.ctx().content_rect().bottom() - r.bottom() - 76.).clamp(60., 420.);
        menu.show(|ui| {
            let keyboard = std::mem::take(&mut self.guide.focus_first);
            let choosing = self.guide.choosing;
            ui.set_width(menu_width - 16.);
            ui.spacing_mut().item_spacing.y = w::GAP_XS;
            ui.horizontal(|ui| {
                w::title(ui, p, if choosing { title } else { full }, w::T_HEAD);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if choosing {
                        let done = w::button_compact(
                            ui,
                            p,
                            "Готово",
                            Kind::Soft,
                            ui.available_width() < 140.,
                        );
                        if keyboard {
                            done.request_focus();
                        }
                        if done.clicked() {
                            self.guide.choosing = false;
                            ui.close();
                            trigger.request_focus();
                        }
                    }
                    w::label(ui, p, format!("{} / {LIMIT}", saved.len()), w::T_HINT, true);
                });
            });
            // A popup starts with the minimum scroll area height (64 pt).
            // Give both lists the space below the header, then shrink to fit
            // their content so that the last action is never cut in half.
            if choosing {
                egui::ScrollArea::vertical()
                    .id_salt("pick_favorites")
                    .min_scrolled_height(list_height)
                    .max_height(list_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for item in Favorite::all() {
                            if item == Favorite::FrameKeys {
                                ui.separator();
                            }
                            let mut on = saved.contains(&item);
                            let enabled = on || saved.len() < LIMIT;
                            let choice = ui
                                .add_enabled_ui(enabled, |ui| w::check(ui, p, &mut on, item.name()))
                                .inner;
                            if choice.gained_focus() && !ui.clip_rect().contains_rect(choice.rect) {
                                choice.scroll_to_me(None);
                            }
                            if choice.changed() {
                                self.set_favorite(item, on);
                            }
                            choice.on_disabled_hover_text(crate::t(
                                "Убери один инструмент, чтобы добавить другой.",
                            ));
                        }
                    });
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("open_favorites")
                .min_scrolled_height(list_height)
                .max_height(list_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let add = !saved.contains(&current) && saved.len() < LIMIT;
                    if add {
                        let label = crate::tf!("Добавить «{}»", current.name());
                        let kind = if saved.is_empty() {
                            Kind::Accent
                        } else {
                            Kind::Soft
                        };
                        let button = w::button_exact(ui, p, &label, kind, ui.available_width());
                        if keyboard {
                            button.request_focus();
                        }
                        if button.clicked() && !keyboard {
                            self.set_favorite(current, true);
                            self.guide.focus_first = button.interact_pointer_pos().is_none();
                        }
                    }
                    if !saved.is_empty() {
                        for (i, &item) in saved.iter().enumerate() {
                            ui.push_id(item.key(), |ui| {
                                ui.horizontal(|ui| {
                                    let width = (ui.available_width()
                                        - w::CTL_H
                                        - ui.spacing().item_spacing.x)
                                        .max(64.);
                                    let button =
                                        w::button_exact(ui, p, item.name(), Kind::Soft, width);
                                    if keyboard && !add && i == 0 {
                                        button.request_focus();
                                    }
                                    if button.clicked() && !keyboard {
                                        self.open_favorite(item, narrow);
                                        ui.close();
                                        trigger.request_focus();
                                    }
                                    let remove =
                                        crate::tf!("Убрать «{}» из избранного", item.name());
                                    let clear = w::clear_button(ui, p, &remove);
                                    if clear.clicked() {
                                        self.set_favorite(item, false);
                                        self.guide.focus_first =
                                            clear.interact_pointer_pos().is_none();
                                    }
                                });
                            });
                        }
                    }
                    ui.separator();
                    let choose = w::button_exact(
                        ui,
                        p,
                        "Выбрать инструменты",
                        Kind::Soft,
                        ui.available_width(),
                    );
                    if choose.clicked() {
                        self.guide.choosing = true;
                        self.guide.focus_first = choose.interact_pointer_pos().is_none();
                        ui.ctx().request_repaint();
                    }
                });
        });
        if restore {
            trigger.request_focus();
        }

        // A wide window can expose one-click shortcuts without shrinking either monitor.
        if !narrow {
            for item in saved {
                if ui.available_width() < w::button_width(ui, item.name()) + 260. {
                    break;
                }
                let button = w::button(ui, p, item.name(), Kind::Soft);
                self.guide.buttons.push(button.id);
                if button.clicked() {
                    self.open_favorite(item, narrow);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_ui::responsive_editor_tests::test_editor;

    #[test]
    fn favorite_keys_preserve_order_skip_duplicates_and_ignore_unknown_entries() {
        let mut ed = test_editor();
        ed.store.lock().unwrap().cfg.editor_favorites =
            vec!["future".into(), "text".into(), "text".into()];
        for item in [
            Favorite::FrameKeys,
            Favorite::Privacy,
            Favorite::Follow,
            Favorite::Panel(2),
        ] {
            ed.set_favorite(item, true);
        }
        let restored: store::Config =
            serde_json::from_slice(&serde_json::to_vec(&ed.store.lock().unwrap().cfg).unwrap())
                .unwrap();
        assert_eq!(
            Favorite::saved(&restored.editor_favorites),
            [
                Favorite::Panel(1),
                Favorite::FrameKeys,
                Favorite::Privacy,
                Favorite::Follow
            ]
        );
        ed.set_favorite(Favorite::Panel(1), false);
        assert_eq!(
            ed.store.lock().unwrap().cfg.editor_favorites,
            ["future", "frame_keys", "privacy", "follow"]
        );
        for item in Favorite::all() {
            assert_eq!(Favorite::saved(&[item.key().to_string()]), [item]);
            assert!(item.panel() < TOOLS.len());
        }
    }

    #[test]
    fn favorite_links_reveal_nested_sections_without_editing_or_starting_analysis() {
        for item in [
            Favorite::FrameKeys,
            Favorite::Follow,
            Favorite::Privacy,
            Favorite::SubtitleStyle,
        ] {
            let mut ed = test_editor();
            let ctx = ed.ctx.clone();
            let p = w::palette("dark");
            let before = draft_stamp(&ed.e, &ed.desc);
            ed.open_favorite(item, false);
            ctx.run_ui(egui::RawInput::default(), |ui| ed.show(ui, &p, false))
                .textures_delta
                .clear();
            assert_eq!(ed.tool, item.panel());
            assert!(ed.guide.reveal.is_none(), "unreachable {item:?}");
            assert_eq!(draft_stamp(&ed.e, &ed.desc), before);
            assert!(!ed.background_jobs_active());
        }
    }
}
