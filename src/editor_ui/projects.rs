//! Черновики, связанные файлы и безопасное закрытие проекта.
use super::*;

/// A draft opened via history may no longer have a library row. Keep only a
/// display card, with no deletion rights and no temporary download links.
fn detached_card(id: &str, edit: &Edit, original: Option<&Clip>) -> Clip {
    let path = sequence::original(edit);
    let fallback_title = || {
        std::path::Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(crate::t("Проект"))
            .to_owned()
    };
    let mut card = Clip {
        id: id.into(),
        src: path.into(),
        files: if path.is_empty() {
            vec![]
        } else {
            vec![path.into()]
        },
        duration: sequence::media(edit).duration,
        title: original
            .map(|c| c.library_title().to_string())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(fallback_title),
        source: "Проект".into(),
        ..Default::default()
    };
    if let Some(clip) = original {
        card.login.clone_from(&clip.login);
        card.created.clone_from(&clip.created);
        card.rest.insert("home".into(), clip.home().into());
        if clip.is_movie() {
            card.rest.insert("movie".into(), true.into());
        }
    }
    card
}

/// Older draft files only stored a card for full recordings. Recover access
/// in memory, without rewriting the file or re-importing the removed video.
pub(super) fn recover_missing_cards(drafts: &mut HashMap<String, Draft>, clips: &[Clip]) {
    let catalog: std::collections::HashSet<_> = clips.iter().map(|c| c.id.as_str()).collect();
    for (id, draft) in drafts {
        if catalog.contains(id.as_str()) || id.is_empty() {
            continue;
        }
        if draft.recording.as_ref().is_some_and(|c| {
            c.id == *id
                && (c.is_full_recording() || c.id.starts_with("local-project-") || c.source == "Проект")
        }) {
            continue;
        }
        draft.recording = Some(detached_card(id, &draft.edit, draft.recording.as_ref()));
    }
}

impl EditorUi {
    fn card_for_draft(&self, id: &str) -> Option<Clip> {
        let clip = self.clip.as_ref()?;
        if clip.is_full_recording() || clip.id.starts_with("local-project-") {
            return Some(clip.clone());
        }
        if let Some(draft) = self.drafts.get(id) {
            return draft
                .recording
                .as_ref()
                .filter(|c| c.id == id && c.source == "Проект")
                .cloned();
        }
        let in_library = self.store.lock().unwrap().clips.iter().any(|c| c.id == id);
        (!in_library).then(|| detached_card(id, &self.e, Some(clip)))
    }

    pub(crate) fn take_removed_drafts(&mut self) -> std::collections::HashSet<String> {
        let mut removed = std::mem::take(&mut self.removed_drafts);
        removed.retain(|id| !self.drafts.contains_key(id));
        removed
    }

    /// Sources and assets used by other drafts must survive a library removal.
    pub(crate) fn retained_media_paths(&self, excluding: &std::collections::HashSet<String>) -> Vec<String> {
        fn collect(out: &mut Vec<String>, edit: &Edit) {
            if !edit.path.is_empty() {
                out.push(edit.path.clone());
            }
            sequence::keep_sources(edit, out);
            out.extend(edit.stock.iter().cloned());
            out.extend(edit.music.iter().map(|track| track.path.clone()));
            out.extend(edit.banners.iter().map(|banner| banner.path.clone()));
            out.extend(
                edit.studio
                    .cutouts
                    .iter()
                    .filter_map(|c| c.external().map(str::to_owned)),
            );
            out.extend(
                edit.studio_assets()
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned()),
            );
        }
        let mut out = Vec::new();
        // An episode can reference local media long before it is opened in the editor.
        out.extend(
            self.shelf
                .titles
                .iter()
                .flat_map(|t| &t.episodes)
                .map(|e| &e.source)
                .filter(|path| !path.is_empty() && !path.contains("://"))
                .cloned(),
        );
        for (id, draft) in &self.drafts {
            if excluding.contains(id) {
                continue;
            }
            collect(&mut out, &draft.edit);
            if let Some(recording) = &draft.recording {
                out.extend(recording.media_references().map(str::to_owned));
            }
        }
        if self
            .clip
            .as_ref()
            .is_some_and(|clip| !excluding.contains(&clip.id))
        {
            collect(&mut out, &self.e);
            for edit in self
                .undo
                .iter()
                .chain(&self.redo)
                .chain(std::iter::once(&self.hist_base))
            {
                collect(&mut out, edit);
            }
        }
        for pr in &self.presets.list {
            out.extend(pr.stock.iter().cloned());
            out.extend(pr.template_music.iter().map(|m| m.path.clone()));
            out.extend(pr.banners.iter().map(|b| b.path.clone()));
            out.extend(
                pr.studio
                    .cutouts
                    .iter()
                    .filter_map(|c| c.external().map(str::to_owned)),
            );
        }
        out
    }

    pub(crate) fn unsafe_to_cleanup(&self) -> bool {
        self.unread_draft
            || self.writes.busy()
            || (self.shelf.pending_save() && self.shelf.error.is_some())
            || !self.draft_retry.is_empty()
            || self.board.is_some()
    }

    /// The source length is needed for decoding, seeking and restoration.
    /// Only the visible library badge and its sort key use the edited length.
    pub(crate) fn library_duration(&self, clip: &Clip) -> f64 {
        self.drafts
            .get(&clip.id)
            .map(|d| d.edit.out_dur())
            .filter(|s| s.is_finite() && *s > 0.)
            .unwrap_or(clip.duration)
    }

    pub fn recording_drafts(&self) -> impl Iterator<Item = &Clip> {
        self.drafts.iter().filter_map(|(id, draft)| {
            let card = draft.recording.as_ref()?;
            (card.id == *id
                && (card.is_full_recording()
                    || card.id.starts_with("local-project-")
                    || card.source == "Проект"))
                .then_some(card)
        })
    }

    pub fn editor_path<'a>(&'a self, c: &'a Clip) -> Option<&'a str> {
        crate::history::editor_path(c, self.drafts.get(&c.id).map(|d| sequence::original(&d.edit)))
    }

    pub(crate) fn draft_source_name(&self, id: &str) -> Option<String> {
        let draft = self.drafts.get(id)?;
        std::path::Path::new(sequence::original(&draft.edit))
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }

    pub(crate) fn recovery_target(&self, id: &str) -> Option<crate::history::RecoveryTarget> {
        self.drafts.get(id).map(|d| crate::history::RecoveryTarget {
            media: sequence::media(&d.edit),
            source: d.source.clone(),
        })
    }

    pub(crate) fn current_clip_id(&self) -> Option<&str> {
        self.clip.as_ref().map(|clip| clip.id.as_str())
    }

    pub fn clip_home(&self) -> &'static str {
        self.clip.as_ref().map(Clip::home).unwrap_or("Клипы")
    }

    /// A rendered video is playable on its own. Its linked editable project
    /// always means the most recent draft, including edits made while encoding.
    pub(crate) fn linked_project(&self, output: &Clip) -> Option<Clip> {
        let id = output.project_id()?;
        let draft = self.drafts.get(id)?;
        if let Some(recording) = &draft.recording {
            return (recording.id == id).then(|| recording.clone());
        }
        self.store
            .lock()
            .unwrap()
            .clips
            .iter()
            .find(|c| c.id == id)
            .cloned()
    }

    pub fn current_draft(&self) -> bool {
        self.clip.as_ref().is_some_and(|c| self.has_draft(&c.id))
    }

    pub(crate) fn just_exported(&self) -> bool {
        self.saved_ok
    }

    pub fn current_edited(&self) -> bool {
        self.saved_ok || self.clip.as_ref().is_some_and(Clip::edited)
    }

    pub(super) fn sync_draft(&mut self, id: &str) {
        self.writes.supersede(id);
        if store::NO_SAVE.load(Ordering::Relaxed) {
            return;
        }
        let result = autosave::persist(id, self.drafts.get(id));
        self.draft_result(id, result);
    }

    pub(super) fn draft_result(&mut self, id: &str, result: std::io::Result<()>) {
        if let Err(e) = result {
            let reason = store::disk_hint(&e);
            let mut retry = DraftBackoff::failed(self.draft_backoff.get(id), std::time::Instant::now());
            retry.reason = reason.clone();
            self.draft_backoff.insert(id.into(), retry);
            if self.draft_retry.insert(id.to_owned()) {
                if self.drafts.contains_key(id) {
                    self.say(crate::tf!(
                        "Черновик не записан. При выходе можно сохранить копию. {reason}"
                    ));
                } else {
                    self.say(crate::tf!("Старый черновик остался на диске. При выходе можно оставить файл без изменений. {reason}"));
                }
            }
        } else {
            self.draft_retry.remove(id);
            self.draft_backoff.remove(id);
            if !self.drafts.contains_key(id) {
                self.removed_drafts.insert(id.to_owned());
            }
        }
    }

    pub(super) fn remember_draft(&mut self, leaving: bool) {
        self.remember_episode(leaving);
        self.draft_at = std::time::Instant::now();
        // Update the in-memory copy first. A retry in this same pass must
        // never publish the previous revision or write the current one twice.
        let mut pending = self.draft_retry.clone();
        if leaving {
            // Forced saves are ordered after all previous background writes.
            pending.extend(self.writes.pending().cloned());
        } else {
            for id in self.writes.pending() {
                pending.remove(id);
            }
        }
        if let Some(id) = self
            .clip
            .as_ref()
            .map(|c| c.id.clone())
            .filter(|id| !id.is_empty())
        {
            let now = draft_stamp(&self.e, &self.desc);
            if now != self.draft_last {
                self.saved_ok = false;
                self.saved_ids.remove(&id);
            }
            if now == self.draft_baseline {
                if self.drafts.remove(&id).is_some() {
                    pending.insert(id);
                }
            } else if now != self.draft_last || leaving {
                self.drafts.insert(
                    id.clone(),
                    Draft {
                        recording: self.card_for_draft(&id),
                        source: self.active_source.clone(),
                        edit: self.e.clone(),
                        desc: self.desc.clone(),
                        baseline: self.draft_baseline.clone(),
                        position: self.player.now_pos(),
                        sub_per: self.sub_per,
                    },
                );
                pending.insert(id);
            }
            self.draft_last = now;
        }
        for id in pending {
            if leaving {
                self.sync_draft(&id);
            } else if !store::NO_SAVE.load(Ordering::Relaxed)
                && self
                    .draft_backoff
                    .get(&id)
                    .is_none_or(|retry| self.draft_at >= retry.next)
            {
                self.writes.schedule(id);
            }
        }
        if !leaving {
            self.tick_drafts();
        }
    }

    pub fn forget_clips(&mut self, gone: &std::collections::HashSet<String>) -> bool {
        if self.clip.as_ref().is_some_and(|c| gone.contains(&c.id)) {
            self.previews.reset();
            self.library.reset_clip();
            self.bn_library = None;
            self.bn_prepare = false;
            self.clip = None;
            self.sub_stop.store(true, Ordering::SeqCst);
            self.cam_job = None;
            self.motion_job = None;
            self.trim_job = None;
            self.speaker_job = None;
            self.speaker_note.clear();
            self.leave();
            self.e = Edit::default();
            self.active_source = None;
            self.voices.clear();
            self.censor_words = None;
            self.censor_matches = None;
        }
        self.queue.retain(|c| !gone.contains(&c.id));
        for id in gone {
            self.saved_ids.remove(id);
            if self.drafts.remove(id).is_some() || self.writes.pending().any(|key| key == id) {
                self.sync_draft(id);
            }
        }
        self.draft_retry.is_disjoint(gone)
    }

    pub(crate) fn background_jobs_active(&self) -> bool {
        self.board.as_ref().is_some_and(sequence::Board::pending)
            || self.studio_running()
            || self.batch_running()
            || self.director.running()
            || self.auto_blur.is_running()
            || self.cam_job.is_some()
            || self.motion_job.is_some()
            || self.trim_job.is_some()
            || self.speaker_job.is_some()
            || self.pause_scan.is_some()
            || self.semantic_scan.is_some()
            || self.duplicate_scan.is_some()
            || self.stock_busy
            || self.assets_pending()
            || self.previews.writing()
            || self.sub_busy
            || self.exporting.is_some()
            || self.export_check.is_some()
            || !self.pending_exports.is_empty()
    }

    // A close request may be delivered again by the native window. Bind the
    // acknowledgement to both the pending operations and the live editor.
    fn draft_exit_state(&self) -> std::io::Result<Vec<u8>> {
        let pending = self
            .draft_retry
            .iter()
            .map(|id| (id, self.drafts.get(id)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let current = self.clip.as_ref().map(|clip| {
            (
                &clip.id,
                &self.e,
                &self.desc,
                &self.active_source,
                &self.draft_baseline,
                self.sub_per,
            )
        });
        let shelf = self.shelf.pending_save().then_some(&self.shelf.titles);
        Ok(serde_json::to_vec(&(pending, current, shelf))?)
    }

    pub(super) fn allow_draft_exit(&mut self, destination: Option<&Path>) -> std::io::Result<()> {
        self.draft_exit_once = None;
        let copies = self
            .draft_retry
            .iter()
            .filter_map(|id| self.drafts.get(id).map(|d| (id, d)))
            .collect::<Vec<_>>();
        let shelf = self.shelf.pending_save();
        if self.writes.busy()
            || (self.draft_retry.is_empty() && !shelf)
            || self
                .clip
                .as_ref()
                .is_some_and(|c| !c.id.is_empty() && draft_stamp(&self.e, &self.desc) != self.draft_last)
        {
            return Err(std::io::Error::other(
                crate::t("Состояние черновиков изменилось. Нажми «Повторить»."),
            ));
        }
        let state = self.draft_exit_state()?;
        match (destination, copies.is_empty() && !shelf) {
            (None, true) => {} // Only failed removals. The user explicitly kept the old files.
            (None, false) => return Err(std::io::Error::other(crate::t("Сначала сохрани копии правок."))),
            (Some(_), true) => return Err(std::io::Error::other(crate::t("Нет новых черновиков для копирования."))),
            (Some(dir), false) => {
                let folder = dir.join(format!("FastClipper-drafts-{:016x}", rand::random::<u64>()));
                std::fs::create_dir(&folder)?;
                let saved = copies
                    .into_iter()
                    .try_for_each(|(id, draft)| {
                        let path = folder.join(format!("{}.json", store::safe_name(id)));
                        if path.try_exists()? {
                            return Err(std::io::Error::other(crate::t("Совпали имена файлов черновиков.")));
                        }
                        store::write_json(&path, draft)
                    })
                    .and_then(|_| {
                        if shelf {
                            // This separate directory cannot collide with a draft named "cinema".
                            let library = folder.join("library");
                            std::fs::create_dir(&library)?;
                            store::write_json(&library.join("cinema.json"), &self.shelf.titles)?;
                        }
                        Ok::<(), std::io::Error>(())
                    });
                if let Err(error) = saved {
                    // Remove our new directory only if empty. Keep any successful copies.
                    let _ = std::fs::remove_dir(&folder);
                    return Err(error);
                }
            }
        }
        self.draft_exit_once = Some((self.ctx.cumulative_frame_nr() + 1, state));
        self.exit_problem = None;
        Ok(())
    }

    pub(super) fn take_draft_exit(&mut self) -> bool {
        // Cleanup and shutdown also call prepare_close. Only a native close
        // may consume this choice, before any retry can touch a retained file.
        self.draft_exit_once.take().is_some_and(|(deadline, state)| {
            self.ctx.cumulative_frame_nr() <= deadline
                && self.ctx.input(|i| i.viewport().close_requested())
                && self.draft_exit_state().is_ok_and(|now| now == state)
        })
    }

    pub fn prepare_close(&mut self) -> bool {
        if self.board.as_mut().is_some_and(|board| !board.request_close()) {
            self.draft_exit_once = None;
            self.ctx.request_repaint();
            return false;
        }
        // A task may have completed while another tab was visible.
        self.poll_transcription();
        self.poll_speakers();
        self.poll_translation();
        self.poll_studio();
        if !self.asset_snapshot_ready() {
            self.draft_exit_once = None;
            return false;
        }
        let accepted = self.take_draft_exit();
        if !accepted {
            self.remember_draft(true);
        }
        if self.studio_running()
            || self.sub_busy
            || self.translating()
            || self.speaker_job.is_some()
            || self.batch_running()
            || self.previews.writing()
            || !self.pending_exports.is_empty()
        {
            self.say(crate::t("Дождись завершения фоновой задачи редактора или останови её перед выходом."));
            return false;
        }
        if accepted || (self.draft_retry.is_empty() && !self.shelf.pending_save()) {
            self.exit_problem = None;
            return true;
        }
        self.exit_problem = Some(if self.shelf.pending_save() {
            self.shelf
                .error
                .clone()
                .unwrap_or_else(|| crate::t("Не удалось сохранить кинотеку.").into())
        } else {
            crate::t("Проверь доступ к папке черновиков, затем нажми «Повторить».").into()
        });
        false
    }

    pub fn close_dialog(&mut self, ctx: &egui::Context) {
        // Another service can cancel the native close before prepare_close runs.
        if self
            .draft_exit_once
            .as_ref()
            .is_some_and(|(deadline, _)| ctx.cumulative_frame_nr() >= *deadline)
        {
            self.draft_exit_once = None;
        }
        let Some(msg) = self.exit_problem.clone() else {
            return;
        };
        let copies = self
            .draft_retry
            .iter()
            .filter(|id| self.drafts.contains_key(*id))
            .count();
        let stale = self.draft_retry.len() - copies;
        let shelf = self.shelf.pending_save();
        let changes = copies + usize::from(shelf);
        let modal=egui::Modal::new(egui::Id::unique("draft_save_error")).show(ctx,|ui|{
            ui.set_width((ctx.content_rect().width()-60.).clamp(240.,430.));
            ui.heading(if shelf && copies==0 {crate::t("Кинотека не сохранена")} else if copies>0 {crate::t("Правки не сохранены")} else if stale==1 {crate::t("Старый черновик не удалён")} else if stale>1 {crate::t("Старые черновики не удалены")} else {crate::t("Черновики обновлены")});
            if shelf {ui.label(crate::t("Изменения списка видео, позиции просмотра и выбора озвучки можно сохранить в отдельный файл library/cinema.json."));}
            if copies==1 {ui.label(crate::t("Можно сохранить копию черновика в другую папку."));}
            else if copies>1 {ui.label(crate::tf!("Можно сохранить копии черновиков в другую папку. Всего их {copies}."));}
            if stale==1 {ui.label(crate::t("На диске остался старый черновик. При следующем запуске прежние правки могут вернуться."));}
            else if stale>1 {ui.label(crate::tf!("На диске остались старые файлы ({stale}). При следующем запуске прежние правки могут вернуться."));}
            if changes+stale>0 {ui.label(msg);}
            if ui.fc_button(crate::t("Повторить")).clicked() {
                if self.prepare_close(){ctx.send_viewport_cmd(egui::ViewportCommand::Close);}
                return;
            }
            let action=if changes>0 && stale>0 {crate::t("Сохранить копии, оставить старые файлы и выйти")}
                else if changes==1 {crate::t("Сохранить копию и выйти")}
                else if changes>1 {crate::t("Сохранить копии и выйти")}
                else if stale==1 {crate::t("Оставить старый черновик и выйти")}
                else {crate::t("Оставить старые черновики и выйти")};
            if changes+stale>0 && ui.fc_button(action).clicked() {
                let destination=if changes>0 {
                    let Some(dir)=rfd::FileDialog::new().pick_folder() else{return};
                    Some(dir)
                } else {None};
                match self.allow_draft_exit(destination.as_deref()) {
                    Ok(())=>ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e)=>self.exit_problem=Some(crate::tf!("Не удалось завершить сохранение. {e}"))
                }
                return;
            }
            if ui.fc_button(crate::t("Остаться")).clicked(){ui.close();}
        });
        if modal.should_close() {
            self.exit_problem = None;
            self.draft_exit_once = None;
        }
    }

    // Called only after *all* native close checks succeeded. on_exit must not
    // retry writes the user explicitly chose to leave on disk unchanged.
    pub(crate) fn seal_exit(&mut self) {
        self.sealed_exit = true;
    }

    pub fn leave(&mut self) {
        self.poll_transcription();
        self.poll_speakers();
        self.poll_translation();
        if let Some(board) = &mut self.board {
            board.suspend();
        }
        self.collect_asset_results();
        self.previews.leave();
        self.clear_stock_frame();
        self.restore_window();
        self.audio_ab = None;
        self.cancel_pause_search();
        self.track_selection = Default::default();
        self.stock_play.reset();
        self.picking_bg = None;
        censor::stop_audition();
        self.scrub = None;
        self.track_drag = None;
        self.line_drag = None;
        if !std::mem::take(&mut self.sealed_exit) {
            self.remember_draft(true);
        }
        self.music_audio = None;
        self.banner_previews.clear();
        // остановка под баннер не должна пережить уход с вкладки: иначе по возвращении ролик заиграет сам
        self.bn_hold = None;
        self.last_hold_end = None;
        let pos = self.player.now_pos();
        self.player.stop();
        if !self.e.path.is_empty() {
            self.player.seek(pos);
        }
    }
}
