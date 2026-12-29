//! The draft and the outgoing video have different lifetimes. A panel can be
//! closed and reopened while its local export is still in the queue.
use super::*;
use crate::export_queue::{Options, Preflight, Queue, Request, SharePhase};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Origin {
    clip: String,
    source: SourceId,
    revision: String,
}

impl Origin {
    pub fn from_request(request: &Request) -> Self {
        Self {
            clip: request.clip.id.clone(),
            source: request.source.clone(),
            revision: draft_stamp(&request.edit, &request.description),
        }
    }
}

pub(super) struct Waiting {
    pub origin: Origin,
    pub options: Options,
    inactive_since: Option<Instant>,
}

impl Waiting {
    // A cancellation before the worker starts sends no Edited event. The
    // dashboard can also reach the terminal state just before a valid receipt.
    fn expired(&mut self, live: bool, now: Instant) -> bool {
        if live {
            self.inactive_since = None;
            false
        } else {
            now.saturating_duration_since(*self.inactive_since.get_or_insert(now))
                >= Duration::from_secs(2)
        }
    }
}

pub(super) struct PreparedCopy {
    pub origin: Origin,
    pub options: Options,
    pub clip_id: String,
    pub media: store::OwnedMedia,
}

pub(super) struct DraftExport {
    pub preflight: Preflight,
    pub start: bool,
    queue: Queue,
    origin: Origin,
    phase: SharePhase,
    job: Option<u64>,
    error: Option<String>,
}

impl DraftExport {
    pub fn new(request: Request, origin: Origin, queue: &Queue, job: Option<u64>) -> Self {
        let mut preflight = Preflight::new(request, queue);
        if job.is_some() {
            preflight.mark_share_started();
        }
        Self {
            preflight, origin, queue: queue.clone(), job, error: None, start: false,
            phase: if job.is_some() { SharePhase::Rendering } else { SharePhase::Auto },
        }
    }

    pub fn ready(&mut self) {
        // Do not acknowledge unsaved settings changed while the render was in flight.
        if self.phase == SharePhase::Auto {
            self.preflight.mark_share_started();
        }
        self.phase = SharePhase::Ready;
        self.job = None;
        self.error = None;
    }

    pub fn failed(&mut self, message: String) {
        self.phase = SharePhase::Failed;
        self.job = None;
        self.start = false;
        self.error = Some(message);
    }

    pub fn status(&mut self, ui: &mut Ui, p: &Pal) {
        if let Some(message) = &self.error {
            ui.colored_label(p.danger, message);
            return;
        }
        let Some(id) = self.job else { return };
        let (state, progress, _) = self.queue.share_progress(id)
            .unwrap_or_else(|| (crate::t("В очереди"), 0., String::new()));
        ui.vertical_centered(|ui| {
            w::title(ui, p, crate::t("Подготовка MP4"), w::T_TEXT);
            ui.add_space(4.);
            ui.add(egui::ProgressBar::new(progress).text(format!("{state} · {:.0}%", progress * 100.)));
            ui.add_space(4.);
            w::wrap(ui, p, crate::t("Пока идёт экспорт, можно заполнить данные публикации."), w::T_HINT, true);
            if quiet(ui, p, "Отменить экспорт").clicked() {
                self.queue.cancel_share(id);
            }
        });
    }

    pub fn settings(&mut self, ui: &mut Ui, p: &Pal) {
        self.start |= self.preflight.share_settings(ui, p, &self.queue, self.phase);
    }
}

impl EditorUi {
    pub(super) fn start_requested_export(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.share.dialog.as_mut() else { return };
        let Some(export) = dialog.export.as_mut() else { return };
        if !std::mem::take(&mut export.start) || dialog.closed || dialog.confirming || dialog.sent != 0 {
            return;
        }
        let origin = export.origin.clone();
        let mut request = export.preflight.request.clone();
        let options = request.edit.output;
        request.stamp = draft_stamp(&request.edit, &request.description);
        let old_job = export.job;
        let result = self.submit_export(request);
        let dialog = self.share.dialog.as_mut().unwrap();
        let export = dialog.export.as_mut().unwrap();
        match result {
            Ok(Some(job)) => {
                if let Some(old) = old_job && self.share.waiting.remove(&old).is_some() {
                    // Ignore a late event even if cancellation loses a race with commit.
                    self.eng.exports.cancel_share(old);
                }
                self.share.waiting.insert(job, Waiting { origin, options, inactive_since: None });
                export.preflight.mark_share_started();
                export.job = Some(job);
                export.phase = SharePhase::Rendering;
                export.error = None;
                dialog.preview.player.stop();
                dialog.preview = Default::default();
                dialog.media = None;
                dialog.preparing = None;
                dialog.accepted = false;
                dialog.confirming = false;
            }
            err => {
                let message = err.err().unwrap_or_else(|| crate::t("Для публикации нужен один готовый видеофайл.").into());
                if old_job.is_some() || dialog.media.is_some() {
                    // Keep the previous receipt but never send it with unapplied options.
                    dialog.problem = Some(message);
                } else {
                    export.failed(message);
                }
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn tick_share_exports(&mut self, ctx: &egui::Context) {
        if self.share.waiting.is_empty() { return; }
        let now = Instant::now();
        let mut expired = Vec::new();
        for (&job, wait) in &mut self.share.waiting {
            let live = self.pending_exports.iter().any(|(_, _, t)| t.id == job)
                || self.eng.exports.accepted_job_active(job);
            if wait.expired(live, now) {
                expired.push(job);
            }
        }
        for job in expired {
            let message = self.eng.exports.share_progress(job)
                .map(|(state, _, error)| if error.is_empty() { state.to_owned() } else { error })
                .unwrap_or_else(|| crate::t("Экспорт прерван.").into());
            self.share_failed(job, message);
        }
        ctx.request_repaint_after(Duration::from_millis(180));
    }

    pub(crate) fn share_failed(&mut self, job: u64, message: String) {
        if self.share.waiting.remove(&job).is_some()
            && let Some(dialog) = self.share.dialog.as_mut()
            && let Some(export) = dialog.export.as_mut()
            && export.job == Some(job)
        {
            export.failed(message);
        }
    }

    pub(crate) fn share_completion(&mut self, job: u64, output: Option<&Clip>) {
        if !self.share.waiting.contains_key(&job) { return; }
        let Some(c) = output.filter(|c| c.edited() && c.tracked_video().is_some()) else {
            self.share_failed(job, crate::t("Экспорт не завершён. Проверь очередь.").into());
            return;
        };
        let Some(wait) = self.share.waiting.remove(&job) else { return };
        if let Some(path) = c.tracked_video()
            && let Ok(media) = store::OwnedMedia::inspect(Path::new(path))
        {
            self.share.cached = Some(PreparedCopy {
                origin: wait.origin, options: wait.options, clip_id: c.id.clone(), media,
            });
        }
        if let Some(d) = self.share.dialog.as_mut()
            && d.export.as_ref().is_some_and(|e| e.job == Some(job))
        {
            d.attach(c.clone(), &self.ctx);
        }
    }
}
