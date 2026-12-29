//! Defer an automatic cleanup until the queue can enumerate its inputs. Keep
//! the whole set of protected paths frozen across a destructive operation.
use super::*;

impl App {
    pub(super) fn storage_jobs_active(&self) -> bool {
        self.busy
            || self.eng.is_busy()
            || self.eng.exports.is_busy()
            || self.eng.exports.active_count() > 0
            || self.editor.background_jobs_active()
            || self.eng.reviews.snapshot().running
            || self.drops.active()
            || self.video_tools.waiting()
            || self.components.tasks()
            || self.model_check.running()
            || self.opening_editor.is_some()
            || self.activity.active()
            || self.studio_link.capture_active()
            || !self
                .eng
                .recs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
            || self.update_state == UpdateState::Installing
    }

    pub(super) fn check_media_references(&self) -> Result<(), String> {
        self.editor.check_publication_storage()?;
        if store::unread_projects() || self.editor.unsafe_to_cleanup() {
            return Err(crate::t("Не все проекты удалось прочитать или сохранить. Проверь черновики и закрой окно сборки ролика.").into());
        }
        store::verify_project_files(&store::app_dir()).map_err(|_|
            crate::t("Изменён или занят файл проекта. Закрой другие программы, открой FastClipper заново и повтори.").to_owned())
    }

    fn storage_protected_paths(&self) -> Result<Vec<String>, String> {
        if self.storage_jobs_active() {
            return Err(crate::t("Дождись завершения обработки или записи.").into());
        }
        self.check_media_references()?;
        let mut paths = self.eng.exports.try_protected_paths()?;
        paths.extend(self.editor.post_paths());
        {
            let state = self
                .store
                .try_lock()
                .map_err(|_| crate::t("Каталог сейчас обновляется. Повтори действие чуть позже."))?;
            state
                .ensure_catalog_removal()
                .map_err(|_| crate::t("Не удалось подтвердить содержимое каталога."))?;
            paths.extend(
                state
                    .clips
                    .iter()
                    .flat_map(Clip::media_references)
                    .map(str::to_owned),
            );
        }
        paths.extend(self.editor.retained_media_paths(&HashSet::new()));
        paths.extend(
            self.history
                .entries
                .iter()
                .map(|e| &e.clip)
                .chain(self.editor.queue.iter())
                .chain(self.editor.recording_drafts())
                .flat_map(Clip::media_references)
                .map(str::to_owned),
        );
        Ok(paths)
    }

    pub(super) fn storage_step(&mut self, ui: &mut Ui) -> bool {
        self.storage_panel.tick(ui);
        if !self.storage_panel.exclusive() {
            self.storage_hold = None;
        }
        if self.storage_panel.needs_paths() {
            let reservation = self.eng.files.exclusive();
            let paths = if reservation.is_none() {
                Err(
                    crate::t("Файлы используются для записи или обработки видео. Повтори после завершения.")
                        .into(),
                )
            } else {
                self.storage_protected_paths()
            };
            self.storage_panel.dispatch(paths);
            if self.storage_panel.exclusive() {
                self.storage_hold = reservation;
            }
        }
        if !self.storage_panel.exclusive() {
            self.storage_hold = None;
            return false;
        }
        // No parallel keyboard, drag, watch or menu action may introduce a new
        // source while its path is being moved. Keep a working Stop button.
        let p = &self.pal;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.43 - 38.).max(0.));
                    ui.spinner();
                    w::title(ui, p, crate::t("Хранилище"), w::T_TITLE);
                    ui.add_space(6.);
                    w::wrap(
                        ui,
                        p,
                        self.storage_panel.status().to_owned(),
                        w::T_TEXT,
                        false,
                    );
                    ui.add_space(10.);
                    if !self.draining_auxiliary
                        && w::button(ui, p, "Остановить", Kind::Soft).clicked()
                    {
                        self.storage_panel.stop();
                    }
                });
            });
        true
    }

    pub(crate) fn seal_obs_exit(&mut self,ctx:&egui::Context)->bool{
        if self.studio_link.settle_close() {true}
        else {
            self.draining_auxiliary=true;
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
            false
        }
    }

    pub(crate) fn closing_after_jobs(&self) -> bool {
        self.draining_auxiliary
    }
    pub(crate) fn finish_auxiliary_jobs(&mut self, ctx: &egui::Context) -> bool {
        self.storage_panel.stop();
        let activity = self.activity.prepare_close(ctx, &self.eng);
        let saving_obs=self.studio_link.finishing();
        if saving_obs && !self.draining_auxiliary {
            self.say_hint(crate::t("Завершаю сохранение повтора и настроек OBS перед выходом…"));
        }
        let importing = self.poll_desktop_import();
        self.draining_auxiliary =
            importing || saving_obs || !activity || self.storage_panel.active() || self.drops.preparing();
        if self.draining_auxiliary {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        !self.draining_auxiliary
    }
}
