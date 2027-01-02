//! The hidden root has no UI pass. Keep receiving worker results without
//! starting previews, accepting dialogs or triggering a new export.
use super::*;
use crate::tray::Task;

impl EditorUi {
    fn analysis_active(&self) -> bool {
        self.studio_running()
            || self.director.running()
            || self.auto_blur.is_running()
            || self.cam_job.is_some()
            || self.motion_job.is_some()
            || self.trim_job.is_some()
            || self.pause_scan.is_some()
            || self.semantic_scan.is_some()
            || self.duplicate_scan.is_some()
            || self.stock_busy
    }

    pub(crate) fn tray_task(&self) -> Option<Task> {
        if self.is_exporting() || !self.pending_exports.is_empty() {
            Some(Task::Export)
        } else if self.sub_busy || self.speaker_job.is_some() || self.translating() {
            Some(Task::Subtitles)
        } else if self.analysis_active() {
            Some(Task::Analysis)
        } else if self.batch_processing()
            || self.board.as_ref().is_some_and(sequence::Board::processing)
            || self.assets_pending()
            || self.previews.writing()
        {
            Some(Task::Processing)
        } else {
            None
        }
    }

    pub(crate) fn tray_needs_choice(&self) -> bool {
        self.export_check.is_some() || self.exit_problem.is_some()
    }

    pub(crate) fn poll_tray(&mut self, ctx: &egui::Context) -> bool {
        self.ctx = ctx.clone();
        let speech = self.sub_busy;
        self.poll_transcription();
        self.poll_voice_draft();
        let translating = self.translating();
        self.poll_translation();
        let mut attention = (speech && !self.sub_busy && self.sub_note.1)
            || (translating && !self.translating() && self.translation.error);
        self.poll_export_receipts(ctx);
        attention |= self.poll_batch_hidden();
        let building = self.board.as_ref().is_some_and(sequence::Board::processing);
        if building {
            self.poll_board_job();
            // An insertion or failure leaves the board open for a decision.
            attention |= self.board.as_ref().is_some_and(|board| !board.processing());
        }

        // These tools can produce candidates to review. Keep the existing
        // editor and restore it for inspection when their results arrive.
        let analysing = self.analysis_active();
        if analysing {
            self.poll_cam();
            self.poll_camera_motion();
            self.poll_speech_trim();
            self.poll_pause_search();
            self.poll_duplicate_review();
            self.poll_auto_blur();
            self.poll_studio();
            self.poll_director();
            if self.semantic_scan.is_some() {
                self.poll_semantic_result();
            }
            if !self.analysis_active() {
                self.remember_draft(false);
                attention = true;
            }
        }
        attention || self.tray_needs_choice()
    }
}
