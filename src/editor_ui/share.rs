//! Publishing is always a separate user action after a successful local export.
//! Preflight, export receipts and platform acknowledgements are different states.
use super::*;
use std::time::{Duration, Instant};

mod accounts;
mod api;
mod auth;
mod entry;
mod export;
mod form;
mod media;
mod outbox;
mod panel;
mod preview;
#[cfg(test)]
mod probe_a;
#[cfg(debug_assertions)]
mod qa;
mod schedule;
mod setup;
mod transport;
mod ui;
pub(crate) use accounts::{account_path, remove_accounts};
pub(super) use form::Platform;
use form::PostForm;
use media::Media;
pub(crate) use outbox::{path as history_path, remove_history as remove_post_history};
use panel::Dialog;
use export::{DraftExport, Origin, PreparedCopy, Waiting};

/// A secondary action keeps its icon, focus ring and hover feedback.
/// The global Ghost style is reserved for destructive actions.
fn quiet(ui: &mut Ui, p: &Pal, text: &str) -> egui::Response {
    let style = Pal {
        soft: egui::Color32::TRANSPARENT,
        ..*p
    };
    w::button(ui, &style, text, Kind::Soft)
}

#[derive(Default)]
pub(super) struct Share {
    // Closing a panel must neither cancel the local MP4 nor reopen it on completion.
    waiting: std::collections::BTreeMap<u64, Waiting>,
    cached: Option<PreparedCopy>,
    dialog: Option<Box<Dialog>>,
    outbox: outbox::Outbox,
}

impl EditorUi {
    fn share_ready(&self) -> bool {
        self.clip.is_some()
            && self.board.is_none()
            && self.export_error.as_ref().is_none_or(|problem| {
                self.clip
                    .as_ref()
                    .is_none_or(|clip| problem.clip_id != clip.id)
            })
            && ((self.saved_ok && self.last_saved.is_some())
                || self
                    .clip
                    .as_ref()
                    .is_some_and(|c| c.edited() && !self.has_draft(&c.id) && !self.dirty))
    }
    fn ready_in_editor(&self) -> Option<Clip> {
        if !self.share_ready() {
            return None;
        }
        let current = self.clip.as_ref()?;
        let revision = draft_stamp(&self.e, &self.desc);
        if self.saved_ok && revision == self.draft_last {
            let path = self.last_saved.as_ref()?;
            return self
                .store
                .lock()
                .ok()?
                .clips
                .iter()
                .find(|c| c.edited() && c.tracked_video() == Some(path))
                .cloned();
        }
        (current.edited() && revision == self.draft_baseline).then(|| current.clone())
    }
    fn saved_draft_request(&self, c: &Clip) -> Result<crate::export_queue::Request, String> {
        let draft = self
            .drafts
            .get(&c.id)
            .ok_or(crate::t("Проект изменился. Открой его в редакторе."))?;
        let mut edit = draft.edit.clone();
        edit.check_export_length()?;
        if edit.look.sharp
            && let Some(message) = crate::upscale::availability(&self.ctx).reason()
        {
            return Err(message.into());
        }
        let source = edit
            .reel
            .as_ref()
            .map(|r| r.proof.clone())
            .or_else(|| draft.source.clone())
            .ok_or(crate::t(
                "Открой проект в редакторе, чтобы проверить исходник.",
            ))?;
        edit.save_scene();
        let data = self.store.lock().unwrap();
        Ok(crate::export_queue::Request {
            clip: c.clone(),
            source,
            description: draft.desc.trim().to_owned(),
            stamp: draft_stamp(&edit, &draft.desc),
            edit,
            directory: data.cfg.edited_root(),
            gpu: data.cfg.gpu_encode,
            paired: false,
        })
    }
    fn request_share(&mut self, library: Option<&Clip>) {
        let site = Platform::TikTok;
        if self.export_check.is_some() || self.share.dialog.is_some() {
            return;
        }
        // Library selection wins even if a different revision is open in the editor.
        let mut request = match library {
            Some(c) if !self.has_draft(&c.id) => {
                if c.edited() {
                    self.preview_for_share(c.clone(), site);
                }
                return;
            }
            Some(c) if self.clip.as_ref().is_none_or(|active| active.id != c.id) => {
                match self.saved_draft_request(c) {
                    Ok(request) => request,
                    Err(message) => {
                        self.say(message);
                        return;
                    }
                }
            }
            _ => {
                if let Some(ready) = self.ready_in_editor() {
                    self.preview_for_share(ready, site);
                    return;
                }
                let Some(request) = self.export_request() else {
                    return;
                };
                request
            }
        };
        request.edit.output.format = store::ExportFormat::Mp4;
        request.paired = false;
        // The baseline excludes changes made in this panel. Restore the selected
        // quality when the user reopens exactly the same project and revision.
        let origin = Origin::from_request(&request);
        let pending = self.share.waiting.iter().find(|(_, w)| w.origin == origin);
        let cached = self.share.cached.as_ref().filter(|copy| copy.origin == origin);
        let mut job = None;
        let mut ready = None;
        if let Some((&id, w)) = pending {
            request.edit.output = w.options;
            job = Some(id);
        } else if let Some(copy) = cached
            && copy.media.still_owned().unwrap_or(false)
        {
            ready = self.store.lock().ok().and_then(|db| {
                db.clips.iter().find(|c| {
                    c.id == copy.clip_id && c.edited() && c.tracked_video().is_some_and(|path| {
                        store::path_key(Path::new(path)) == store::path_key(Path::new(&copy.media.path))
                    })
                }).cloned()
            });
            if ready.is_some() {
                request.edit.output = copy.options;
            }
        }
        self.stop_player();
        let mut clip = request.clip.clone();
        let project = clip.clone();
        clip.desc = request.description.clone();
        let mut dialog = Dialog::base(clip, Some(project), site);
        dialog.export = Some(Box::new(DraftExport::new(request, origin, &self.eng.exports, job)));
        if let Some(ready) = ready {
            dialog.attach(ready, &self.ctx);
        }
        self.share.dialog = Some(Box::new(dialog));
        self.ctx.request_repaint();
    }
    fn preview_for_share(&mut self, c: Clip, site: Platform) {
        if !c.edited() || c.tracked_video().is_none() {
            self.say(crate::t("Для публикации нужен один готовый видеофайл."));
            return;
        }
        self.stop_player();
        let project = self.linked_project(&c);
        self.share.dialog = Some(Box::new(Dialog::new(c, project, site, &self.ctx)));
        self.ctx.request_repaint();
    }
    pub(crate) fn share_busy(&self) -> bool {
        self.share
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.busy())
            || self.share.outbox.active()
    }
    pub(crate) fn share_dialog(&mut self, ctx: &egui::Context, p: &Pal) -> Option<Clip> {
        self.tick_share_exports(ctx);
        let dialog = self.share.dialog.as_mut()?;
        dialog.show(ctx, p, &mut self.share.outbox);
        if !dialog.closed {
            self.start_requested_export(ctx);
            return None;
        }
        let mut dialog = self.share.dialog.take()?;
        dialog.edit.take()
    }
}
