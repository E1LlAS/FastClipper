//! Local cleanup requires an explicit selection. Do not enumerate unrelated profile data.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Selection {
    pub(super) settings: bool,
    pub(super) tools: bool,
    pub(super) clips_too: bool,
}
impl Selection {
    fn any(self) -> bool {
        self.settings || self.tools || self.clips_too
    }
}

// Only Dialog::plan may construct a non-empty cleanup request.
pub(super) struct Plan(Selection);
impl Plan {
    pub(super) fn selection(self) -> Selection {
        self.0
    }
}

#[derive(Default)]
pub(super) struct Dialog {
    selection: Selection,
}
impl Dialog {
    fn reason(&self) -> Option<&'static str> {
        if !self.selection.any() {
            Some(crate::t(
                "По умолчанию все данные сохраняются. Выбери только то, что хочешь удалить.",
            ))
        } else {
            None
        }
    }

    fn plan(&self) -> Option<Plan> {
        self.selection.any().then_some(Plan(self.selection))
    }

    fn choices(&mut self, ui: &mut Ui, p: &Pal, output: &str, n_clips: usize) {
        let app = store::app_dir();
        row(
            ui,
            p,
            &mut self.selection.settings,
            "Настройки и шаблоны",
            crate::t(
                "Настройки программы, шаблоны, список слов и подключение OBS.",
            ),
            |ui| path_label(ui, p, &app.to_string_lossy()),
        );
        row(
            ui,
            p,
            &mut self.selection.tools,
            "Проверенные модели распознавания",
            crate::t(
                "Удалятся только совпавшие с контрольной суммой модели. Ручные инструменты, кэш и другие файлы останутся.",
            ),
            |ui| path_label(ui, p, &app.join("models").to_string_lossy()),
        );
        row(
            ui,
            p,
            &mut self.selection.clips_too,
            "Клипы из списка",
            &crate::tf!(
                "Записи из списка ({n_clips} шт.) и их собственные файлы. Исходники, общие и неопознанные файлы останутся."
            ),
            |ui| path_label(ui, p, output),
        );
    }
}

fn path_label(ui: &mut Ui, p: &Pal, path: &str) {
    if path.trim().is_empty() {
        return;
    }
    let font = egui::FontId::monospace(12.);
    let shown = fit_text(
        ui.painter(),
        path,
        font.clone(),
        (ui.available_width() - 3.).max(1.),
        true,
    );
    ui.add(egui::Label::new(egui::RichText::new(shown).font(font).color(p.muted)).truncate())
        .on_hover_text(path);
}

// A single, wrapping checkbox supplies both the accessible name and its hit
// area. Explanations and paths start at its text inset.
fn row(
    ui: &mut Ui,
    p: &Pal,
    selected: &mut bool,
    title: &str,
    hint: &str,
    details: impl FnOnce(&mut Ui),
) {
    let edge = if *selected {
        p.danger.gamma_multiply(0.55)
    } else {
        p.border
    };
    let frame = egui::Frame::new()
        .fill(p.field)
        .stroke(Stroke::new(1., edge))
        .corner_radius(10)
        .inner_margin(egui::Margin {
            left: 12,
            right: 12,
            top: 4,
            bottom: 9,
        });
    w::glass_group(ui, p, frame, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.;
        w::check(ui, p, selected, title);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            ui.add_space(26.);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                w::wrap(ui, p, hint, w::T_HINT, true);
                details(ui);
            });
        });
    });
}

impl App {
    pub(super) fn uninstall_dialog(&mut self, ui: &mut Ui, p: &Pal, mut dialog: Dialog) {
        let (output, n_clips) = {
            let st = self.store.lock().unwrap();
            (st.cfg.out_dir.clone(), st.clips.len())
        };
        let bounds = ui.ctx().content_rect().size();
        let margin: i8 = if bounds.y < 680. || bounds.x < 670. {
            14
        } else {
            20
        };
        let surround = 2. * f32::from(margin) + 26.;
        let mut cancel = false;
        let mut apply = false;
        let response = egui::Modal::new(Id::unique("uninstall"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(margin))
            .show(ui.ctx(), |ui| {
                ui.set_width((bounds.x - surround).clamp(194., 630.));
                ui.spacing_mut().item_spacing.y = w::GAP_S;
                let top = ui.next_widget_position().y;
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                    w::icon(ui, ir.center(), '\u{e4e0}', 22., p.danger);
                    w::title(ui, p, crate::t("Удалить FastClipper?"), w::T_TITLE);
                });
                w::wrap(ui, p, crate::t("По умолчанию все данные сохраняются. Выбери только то, что хочешь удалить."), w::T_TEXT, false);
                let header = ui.next_widget_position().y - top;
                let footer = w::modal_footer_space(ui, &["Удалить выбранное", "Отмена"]);
                let height = (bounds.y - surround - header - footer).max(56.);
                w::modal_scroll(height).id_salt("uninstall-options").auto_shrink([false,true]).show(ui, |ui| {
                    dialog.choices(ui, p, &output, n_clips);
                    w::wrap(ui, p, crate::t("Вернуть удалённые данные нельзя. Папка с FastClipper.exe откроется после очистки. Удали файл вручную."), w::T_HINT, true);
                });
                let reason = dialog.reason();
                ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true), |ui| {
                    apply = w::feature_button(ui, p, "Удалить выбранное", Kind::Danger, reason).clicked() && reason.is_none();
                    cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
                });
            });
        if cancel || response.should_close() {
            return;
        }
        if apply && let Some(plan) = dialog.plan() {
            self.uninstall(plan);
            // The process exits on success. A blocked attempt needs fresh consent.
            dialog = Dialog::default();
        }
        self.confirm_uninstall = Some(dialog);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_data_is_selected_on_open_or_reopen() {
        let dialog = Dialog::default();
        assert!(!dialog.selection.any());
        assert!(dialog.plan().is_none());
    }

    #[test]
    fn cleanup_requires_each_choice_to_be_explicit() {
        for flags in 1..8 {
            let mut dialog = Dialog::default();
            dialog.selection.settings = flags & 1 != 0;
            dialog.selection.tools = flags & 2 != 0;
            dialog.selection.clips_too = flags & 4 != 0;
            let plan = dialog.plan().unwrap().selection();
            assert_eq!(plan.settings, flags & 1 != 0);
            assert_eq!(plan.tools, flags & 2 != 0);
            assert_eq!(plan.clips_too, flags & 4 != 0);
        }
    }

    #[test]
    fn settings_only_preserve_unrelated_profile_files() {
        use std::fs;
        let dir = crate::live::SessionDir::new("fc-uninstall-preserve-profile").unwrap();
        let config = dir.0.join("config.json");
        fs::write(
            &config,
            br#"{"theme":"dark","out_dir":"fixture","streamers":[]}"#,
        )
        .unwrap();
        let records = [
            ("publish-accounts.dat", "test account vault"),
            (
                "publish-queue.dat",
                "hidden receipt with cover and duplicate guard",
            ),
            (
                "publish-queue.dat.00000000000000000000000000000001.fcthumb",
                "test cover",
            ),
        ];
        for (name, data) in records {
            fs::write(dir.0.join(name), data).unwrap();
        }
        let mut dialog = Dialog::default();
        dialog.selection.settings = true;
        let plan = dialog.plan().unwrap().selection();
        let protected = UninstallOriginals::from_clips(std::iter::empty());
        let result = uninstall_profile_entries(
            &dir.0,
            plan.settings,
            plan.tools,
            &protected,
            |_| panic!("unexpected model cleanup"),
        );
        assert_eq!((result.deleted, result.failed), (1, 0));
        assert!(!config.exists());
        for (name, data) in records {
            assert_eq!(fs::read_to_string(dir.0.join(name)).unwrap(), data);
        }
    }
}
