//! The history is already ordered by successful editor opens. Reuse it so
//! removing a project there also removes it from the home screen.
use super::*;

fn last_edit(entries: &[history::Entry], has_draft: impl Fn(&str) -> bool) -> Option<usize> {
    entries.iter().position(|row| has_draft(&row.clip.id))
}

fn project_title(clip: &Clip) -> String {
    let title = clip.library_title();
    if title.trim().is_empty() {
        let path = std::path::Path::new(&clip.src);
        path.file_name()
            .and_then(|f| f.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(crate::t("Без названия"))
            .to_owned()
    } else {
        title.to_string()
    }
}

impl App {
    pub(super) fn recent_projects(&mut self, ui: &mut Ui, p: &Pal) {
        let entries = &self.history.entries;
        if entries.is_empty() {
            return;
        }
        let draft = last_edit(entries, |id| self.editor.has_draft(id));
        let current = draft.unwrap_or(0);
        let row = &entries[current];
        let title = project_title(&row.clip);
        let caption = if draft.is_some() {
            "Продолжить монтаж"
        } else {
            "Открыть снова"
        };
        let narrow = ui.available_width() < 560.;
        let compact = ui.available_width() < 410.;
        let mut pick = None;
        let mut history = false;
        ui.horizontal(|ui| {
            let open = w::button_compact(ui, p, caption, Kind::Soft, compact)
                .on_hover_text(format!("{title} · {}", row.opened));
            if open.clicked() {
                pick = Some(current);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let trigger = w::button(
                    ui,
                    p,
                    if narrow {
                        "Недавние"
                    } else {
                        "Недавние проекты"
                    },
                    Kind::Soft,
                );
                egui::Popup::menu(&trigger)
                    .align(egui::RectAlign::BOTTOM_END)
                    .show(|ui| {
                        ui.set_width((ui.ctx().content_rect().width() - 70.).clamp(200., 390.));
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            for (i, entry) in entries.iter().take(5).enumerate() {
                                let name = project_title(&entry.clip);
                                let stamp = if self.editor.has_draft(&entry.clip.id) {
                                    format!("{} · {}", crate::t("В работе"), entry.opened)
                                } else {
                                    entry.opened.clone()
                                };
                                let text = fit_text(
                                    ui.painter(),
                                    &name,
                                    w::fb(w::T_TEXT),
                                    ui.available_width() - 24.,
                                    false,
                                );
                                let button = egui::Button::new("")
                                    .left_text(format!("{text}\n{stamp}"))
                                    .min_size(vec2(ui.available_width(), 46.))
                                    .frame_when_inactive(false);
                                if ui.add(button).on_hover_text(name).clicked() {
                                    pick = Some(i);
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if w::setup_link(ui, p, "Вся история").clicked() {
                                history = true;
                                ui.close();
                            }
                        });
                    });
                let room = ui.available_width();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let when = if room > 420. {
                        format!("  ·  {}", row.opened)
                    } else {
                        String::new()
                    };
                    let date_width = ui
                        .painter()
                        .layout_no_wrap(when.clone(), w::f(w::T_HINT), p.muted)
                        .size()
                        .x;
                    let text = fit_text(
                        ui.painter(),
                        &title,
                        w::f(w::T_TEXT),
                        room - date_width - 12.,
                        false,
                    );
                    let label = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .font(w::f(w::T_TEXT))
                                    .color(p.text),
                            )
                            .sense(Sense::click())
                            .truncate(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("{title} · {}", row.opened));
                    if label.clicked() {
                        pick = Some(current);
                    }
                    if !when.is_empty() {
                        w::label(ui, p, when, w::T_HINT, true);
                    }
                });
            });
        });
        if let Some(i) = pick {
            let source = &entries[i].clip;
            // History can predate a move or relink. Use the up-to-date card
            // when available, preserving the editor's normal source checks.
            let clip = self
                .store
                .lock()
                .unwrap()
                .clips
                .iter()
                .find(|c| c.id == source.id)
                .cloned()
                .or_else(|| {
                    self.editor
                        .recording_drafts()
                        .find(|c| c.id == source.id)
                        .cloned()
                })
                .unwrap_or_else(|| source.clone());
            self.open_editor(Some(clip), self.now());
        }
        if history {
            self.history.filter = 0;
            self.history.query.clear();
            self.go_tab(HISTORY_TAB, self.now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_project_resumes_latest_edit_even_after_previewing_another_clip() {
        let mut entries = ["viewed", "recent-edit", "older-edit"]
            .map(|id| history::Entry {
                clip: Clip {
                    id: id.into(),
                    ..Default::default()
                },
                opened: String::new(),
                size: None,
            })
            .to_vec();
        let has_draft = |id: &str| id.ends_with("-edit");
        assert_eq!(last_edit(&entries, has_draft), Some(1));
        entries.remove(1);
        assert_eq!(
            entries[last_edit(&entries, has_draft).unwrap()].clip.id,
            "older-edit"
        );
        assert_eq!(last_edit(&entries, |_| false), None);
        assert_eq!(last_edit(&[], |_| true), None);
    }
}
