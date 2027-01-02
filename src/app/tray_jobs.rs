//! Small, non-rendering pump for work that was already requested.
use super::*;
use crate::tray::{Status, Task};

#[derive(Default)]
pub(super) struct Background {
    pub(super) active: bool,
    pub(super) attention: bool,
    pub(super) issue: Option<String>,
    previous_warnings: (bool, bool),
}

impl App {
    fn queue_warnings(&self) -> (bool, bool) {
        (
            self.eng.exports.background_warning(),
            self.export_panel.recordings.background_warning(),
        )
    }

    pub(super) fn task_in_progress(&self) -> Option<Task> {
        if self.eng.live_work() {
            Some(Task::Live)
        } else if self.studio_link.finishing() || self.export_panel.recordings.work_pending() {
            Some(Task::Recording)
        } else if self.eng.exports.processing(true) {
            Some(Task::Export)
        } else if let Some(task) = self.editor.tray_task() {
            Some(task)
        } else if self.busy
            || self.eng.is_busy()
            || self.desk.imports.is_some()
            || self
                .transcript_dlg
                .as_ref()
                .is_some_and(|job| job.processing())
            || self
                .compilation_dlg
                .as_ref()
                .is_some_and(|job| job.processing())
            || self.opening_editor.is_some()
        {
            Some(Task::Processing)
        } else if self.components.tasks() {
            Some(Task::Install)
        } else if self.eng.titles_running()
            || self.eng.reviews.snapshot().running
            || self.activity.active()
        {
            Some(Task::Analysis)
        } else if self.eng.exports.loading() {
            Some(Task::Starting)
        } else {
            None
        }
    }

    pub(crate) fn normal_exit_requested(&self) -> bool {
        store::NO_SAVE.load(std::sync::atomic::Ordering::Acquire) || self.closing_after_jobs()
    }

    fn requires_visible_window(&self) -> bool {
        self.export_panel.pending_shutdown()
            || self.eng.exports.background_warning() && self.eng.exports.processing(true)
            || self.export_panel.recordings.blocks_exit()
                && self.export_panel.recordings.background_warning()
            || self.activity.paused()
            || self
                .transcript_dlg
                .as_ref()
                .is_some_and(|d| d.needs_retry())
            || self.drops.active()
            || self.video_tools.waiting()
            || self.storage_panel.active()
            || self.draft_open_choice.is_some()
            || self.update_state == UpdateState::Installing
            || self.editor.tray_needs_choice()
    }

    pub(crate) fn tray_status(&self) -> Status {
        if self.tray_state.active {
            let (exports, recordings) = self.queue_warnings();
            let (old_exports, old_recordings) = self.tray_state.previous_warnings;
            if self.tray_state.attention
                || self.tray_state.issue.is_some()
                || exports && !old_exports
                || recordings && !old_recordings
                || self.requires_visible_window()
            {
                return Status::Attention;
            }
        }
        let Some(task) = self.task_in_progress() else {
            return Status::Idle;
        };
        if self.requires_visible_window() {
            return Status::Attention;
        }
        Status::Running(task)
    }

    pub(crate) fn enter_tray(&mut self, ctx: &egui::Context) {
        self.close_live_player();
        self.tray_state = Background {
            active: true,
            previous_warnings: self.queue_warnings(),
            ..Default::default()
        };
        let _ = self.components.take_install_failure();
        self.clip_hover = None;
        self.last_clip_at = None;
        self.suspend_review();
        self.activity.suspend_preview();
        self.cinema.suspend_sample();
        if let Some(dialog) = &mut self.transcript_dlg {
            dialog.suspend_preview();
        }
        self.editor.pause_for_source();
        self.editor.stop_batch_preview();
        self.editor.stop_player();
        crate::censor::stop_audition();
        crate::logo::suspend_main(ctx);
    }

    pub(crate) fn tray_tick(&mut self, ctx: &egui::Context) -> Status {
        self.studio_link.tick(&self.eng);
        self.poll_current_models();
        if self.model_check.running() {
            self.model_check.poll(ctx);
        }
        self.poll_video_probe(ctx);
        if let Some(message) = self.components.take_install_failure() {
            self.say_err(message);
        }
        self.tray_state.attention |= self.activity.background_poll(ctx, &self.eng);
        if let Some(dialog) = &mut self.transcript_dlg {
            self.tray_state.attention |= dialog.poll_background();
        }
        if let Some(dialog) = &mut self.compilation_dlg {
            self.tray_state.attention |= dialog.poll_background();
        }
        self.tray_state.attention |= self.editor.poll_tray(ctx);
        self.worker_events(self.now());
        if let Some(error) = store::take_save_error() {
            self.say_err(error);
        }
        self.tray_status()
    }

    pub(crate) fn tray_has_queue(&self) -> bool {
        self.eng.exports.active_count() > 0 || self.export_panel.recordings.active() > 0
    }

    pub(crate) fn leave_tray(&mut self, ctx: &egui::Context, queue: bool) {
        let state = std::mem::take(&mut self.tray_state);
        self.draining_auxiliary = false;
        self.resume_review(ctx);
        if queue && !self.export_panel.pending_shutdown() {
            if self.export_panel.recordings.work_pending()
                || (!self.eng.exports.processing(true) && self.export_panel.recordings.visible())
            {
                self.export_panel.focus_recordings();
            } else {
                self.export_panel.focus_exports();
            }
        }
        if let Some(issue) = state.issue {
            self.say_err(issue);
        }
    }

    pub(crate) fn tray_unavailable(&mut self) {
        self.say_err(crate::t(
            "Не удалось показать значок в трее. Окно останется открытым, работа продолжится.",
        ));
    }

    pub(crate) fn tray_needs_input(&mut self) {
        if self.eng.exports.background_warning() && self.eng.exports.active_count() > 0 {
            self.export_panel.focus_exports();
            self.say_hint(crate::t(
                "Проверь очередь экспорта. Для продолжения нужно твоё решение.",
            ));
            return;
        }
        if self.export_panel.recordings.background_warning()
            && self.export_panel.recordings.active() > 0
        {
            self.export_panel.focus_recordings();
            self.say_hint(crate::t(
                "Проверь очередь записей. Для продолжения нужно твоё решение.",
            ));
            return;
        }
        self.say_hint(crate::t(
            "Сначала заверши действие в открытом окне. Обработка продолжается.",
        ));
    }
}
