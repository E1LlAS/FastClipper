//! Сообщения от фоновых процессов и доставка обложек.
use super::*;
mod completion;

impl App {
    pub(super) fn worker_events(&mut self, now: f64) {
        self.poll_twitch_account();
        if !self.tray_state.active { self.editor.poll_translation(); }
        self.clear_removed_shortcuts();
        self.poll_desktop_import();
        self.poll_vods();
        while let Ok(e) = self.rx.try_recv() {
            if self.tray_state.active && matches!(&e,
                Event::OpenEditor(_) | Event::EditorPrepared {..} | Event::CinemaReady(_) |
                Event::CinemaParts(_) | Event::ExportsDone { failed: 1.., .. })
            {
                self.tray_state.attention = true;
            }
            self.dispatch(e, now);
        }
        if let Some(report) = self.poll_recording_queue() {
            self.show_clip_report(report);
        }
    }

    pub(super) fn events(&mut self, now: f64) {
        self.worker_events(now);
        self.poll_thumbnails();
        // стример из приветственного окна добавлен: как только всё готово к работе, собираем у него клипы зрителей
        if let Some(l) = self.collect_after.clone()
            && self.cfg(|c| c.streamers.iter().any(|s| s.login == l))
            && self.video_tools.available()
            && !self.eng.is_busy()
        {
            self.collect_after = None;
            self.collect_ready(vec![l]);
        }
        if self
            .remove_ask
            .as_ref()
            .is_some_and(|(_, t)| now - t > REMOVE_ASK_SEC)
        {
            self.remove_ask = None;
        }
    }

    fn accept_prepared(
        &mut self,
        clip: Clip,
        scope: std::sync::Arc<std::sync::atomic::AtomicBool>,
        media: Result<Box<crate::editor_ui::PreparedMedia>, String>,
        now: f64,
    ) {
        if self
            .opening_editor
            .as_ref()
            .is_some_and(|job| std::sync::Arc::ptr_eq(&scope, job))
        {
            self.opening_editor.take();
            match media {
                Ok(media) => self.finish_editor_open(clip, now, *media),
                Err(err) => {
                    if let Some((clip, path)) = self.next_editor_source(err) {
                        self.open_editor_checked(clip, path, false, now);
                    }
                }
            }
        }
    }

    fn finish_restore(&mut self, result: Result<Clip, String>, now: f64) {
        match result {
            Ok(c) => {
                self.thumbs.remove(&c.id);
                let _ = std::fs::remove_file(clip_thumb::cache_path(&c.id, c.video_revision()));
                let source = c.src.clone();
                self.open_editor_at(c, source, false, now);
            }
            Err(_) if self.eng.stopped() => self.say_hint(crate::t("Восстановление остановлено.")),
            Err(e) => self.say_err(friendly(crate::tf!("Клип не удалось восстановить. {e}"))),
        }
    }

    fn finish_add_channel(&mut self, r: Result<twitch::UserInfo, String>) {
        match r {
            Err(e) => {
                self.collect_after = None;
                self.say_err(e);
            }
            Ok(u) => {
                self.queue_streamers(
                    vec![Streamer {
                        login: u.login,
                        id: u.id,
                        name: u.name,
                        watch: true,
                        live: None,
                        linked_to: None,
                    }],
                    false,
                );
            }
        }
    }

    fn finish_update_check(&mut self, r: Result<Option<crate::update::Release>, String>) {
        let asked = self.update_state == UpdateState::ManualCheck;
        self.update_state = UpdateState::Idle;
        match r {
            Ok(Some(rel)) => {
                self.say_ok(crate::tf!(
                    "Доступна версия {}. Обновить можно в настройках на вкладке «Программа».",
                    rel.label()
                ));
                self.update = Some(rel);
            }
            Ok(None) if asked => self.say_ok(crate::tf!(
                "Обновлений нет: стоит последняя версия {}.",
                crate::update::VERSION
            )),
            Err(e) if asked => self.say_err(crate::tf!("Не получилось проверить обновления: {e}")),
            _ => {}
        }
    }

    fn finish_update_install(&mut self, r: Result<(), String>) {
        match r {
            Ok(()) => {
                self.update_state = UpdateState::Prepared;
                self.say_ok(crate::t("Обновление готово. Нажми «Перезапустить» для установки. Закрытие окна отменит обновление."));
            }
            Err(e) => {
                self.update_state = UpdateState::Failed;
                self.say_err(crate::tf!(
                    "Обновление не поставилось: {e}. Скачай новую версию с GitHub."
                ));
            }
        }
    }

    fn finish_export(
        &mut self,
        superseded: bool,
        source_id: String,
        stamp: String,
        result: Result<crate::engine::RenderedClip, String>,
        catalog_error: Option<std::io::Error>,
    ) {
        // Report every job, but a late export is not the active
        // revision. It cannot change Undo, drafts or «В папке».
        let file = result
            .as_ref()
            .ok()
            .and_then(|done| done.clip.files.first())
            .cloned();

        let notice = if superseded {
            match (result, catalog_error) {
                (Ok(_), Some(e)) => Notice::Warning(crate::tf!(
                    "Предыдущая версия сохранена в файле. Не удалось добавить её в библиотеку. {}",
                    store::disk_hint(&e)
                )),
                (Ok(done), None) => {
                    self.eng.review_new(&done.clip);
                    if let Some(reason) = done.description_warning {
                        Notice::Warning(crate::tf!(
                            "Предыдущая версия сохранена без файла описания. {reason}"
                        ))
                    } else {
                        Notice::Success(crate::t("Предыдущая версия клипа добавлена в «Готовые».").into())
                    }
                }
                (Err(e), _) if e == "остановлено" => {
                    Notice::Warning(crate::t("Экспорт предыдущей версии остановлен.").into())
                }
                (Err(e), _) => Notice::Error(crate::tf!("Предыдущая версия не сохранилась. {e}")),
            }
        } else {
            self.editor.export_origin(source_id, stamp);
            self.editor.finish_export_result(result, catalog_error)
        };
        self.show_export_notice(notice, file);
    }

    fn dispatch(&mut self, e: Event, now: f64) {
        match e {
            Event::Say(t) => self.say(friendly(t)),
            Event::Notice(notice) => self.show_notice(notice),
            Event::Log(t) => {
                self.logs.push(friendly(crate::diagnostics::redact(&t)));
                if self.logs.len() > 500 {
                    self.logs.drain(..self.logs.len() - 500);
                }
            }
            Event::Progress(stage) => {
                self.recording_progress(&stage);
                self.progress = stage.overall;
                if let Some(data) = stage.download {
                    self.status.clear();
                    self.transfer = Some((stage.label, data));
                } else {
                    self.status = friendly(stage.label);
                    self.transfer = None;
                }
            }
            Event::Busy(busy) => {
                self.busy = busy;
                if !busy {
                    if !self.eng.is_busy() {
                        self.finish_clip_link();
                    }
                    self.progress = 0.0;
                    self.transfer = None;
                }
            }
            Event::ClipJobFinished(report) => self.show_clip_report(report),
            Event::ClipAdded => self.last_clip_at = Some(now),
            Event::Clips | Event::Status => {}
            Event::OpenEditor(c) => self.open_editor(Some(c), now),

            Event::EditorPrepared { clip, scope, media } => self.accept_prepared(clip, scope, media, now),
            Event::CinemaParts(result) => {
                if let Ok((c, t, n, source)) = result {
                    self.remember_source(&c, *t, n, source);
                }
            }
            Event::CinemaReady(result) => match result {
                Ok((c, t, n, source)) => {
                    self.editor.remember_episode(true);
                    self.remember_source(&c, *t, n, source);
                    self.open_editor(Some(c), now);
                }
                Err(msg) => self.say_err(msg),
            },
            Event::EditorOpened(c) => {
                self.want_thumb(&c);
                if let Err(e) = self.history.opened(c) {
                    self.say_err(crate::tf!("История не сохранилась на диске. {e}"));
                }
            }
            Event::NeedRestore(c) => self.open_editor(Some(c), now),
            Event::ObsImportFailed(job) => self.studio_link.receive_import_failure(job),
            Event::ReplaySaved { id, message } => {
                self.status = message.clone();
                self.toast = Some(Toast {text:message,kind:1,t0:now,action:Some(ToastAction::Replay(id))});
            }
            Event::ObsImported { id, message } => {
                self.status = message.clone();
                self.obs_quick.imported(&id);
                self.toast = Some(Toast {
                    text: message,
                    kind: 1,
                    t0: now,
                    action: Some(ToastAction::Replay(id)),
                });
            }

            Event::Restored(result) => self.finish_restore(result, now),
            Event::RecordingMetadata(id, duration, voices) => {
                if let Some(dialog) = &mut self.recording_dlg {
                    dialog.recording_metadata(id, duration, voices);
                }
            }

            Event::Added(r) => self.finish_add_channel(r),
            Event::Update(r) => self.finish_update_check(r),
            Event::Updated(r) => self.finish_update_install(r),
            ev @ (Event::Stock(..) | Event::Subs(..) | Event::SubsStep(..)) => {
                if let Some(msg) = self.editor.event(ev) {
                    self.say(msg);
                }
            }
            Event::ExportsDone { succeeded, failed } => {
                crate::logo::milestones::exports(succeeded, failed);
                self.export_panel.completed(succeeded, failed);
                // Keep a single job's detailed error. For a batch, the last
                // success must not hide an earlier failure or link to its file.
                if failed > 0 && succeeded.saturating_add(failed) > 1 {
                    self.say_err(crate::tf!("Экспорт завершён. Готово · {succeeded}. Ошибок · {failed}."));
                    if let Some(toast) = &mut self.toast {
                        toast.action = Some(ToastAction::ExportQueue);
                    }
                }
            }

            Event::Edited {
                superseded,
                source_id,
                stamp,
                result,
                catalog_error,
            } => {
                self.finish_export(superseded, source_id, stamp, result, catalog_error);
            }
        }
    }

    pub(super) fn external_jobs_active(&self) -> bool {
        self.drops.active()
            || self.video_tools.waiting()
            || self.studio_link.capture_active()
            || self.activity.active()
            || self.storage_panel.active()
            || self.components.tasks()
            || self.model_check.running()
            || self.opening_editor.is_some()
            || self.eng.reviews.snapshot().running
            || self.editor.studio_running()
            || self.editor.batch_running()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_batch_keeps_errors_visible_and_links_to_the_queue() {
        isolated_app(|mut app, _| {
            app.say_ok("last clip");
            app.toast.as_mut().unwrap().action = Some(ToastAction::ShowExport("clip.mp4".into()));
            app.dispatch(Event::ExportsDone { succeeded: 3, failed: 1 }, 0.);
            let notice = app.toast.as_ref().unwrap();
            assert!(matches!(&notice.action, Some(ToastAction::ExportQueue)));
            assert_eq!(notice.kind, 2);
            assert!(notice.text.contains('3') && notice.text.contains('1'));
            app.say_err("specific reason");
            app.dispatch(Event::ExportsDone { succeeded: 0, failed: 1 }, 1.);
            assert_eq!(app.toast.as_ref().unwrap().text, "specific reason");
            app.dispatch(Event::ExportsDone { succeeded: 0, failed: 4 }, 2.);
            assert!(matches!(&app.toast.as_ref().unwrap().action, Some(ToastAction::ExportQueue)));
        });
    }
}
