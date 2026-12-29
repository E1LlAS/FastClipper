//! Only one disk writer is active. Until it has finished we keep just an ID,
//! so a second edit or a return to the baseline supersedes a queued revision.
use super::{Draft, EditorUi, draft_path, store};
use crossbeam_channel::{Receiver, TryRecvError};
use std::collections::VecDeque;
use std::io;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub(super) struct Writes {
    active: Option<(String, Receiver<io::Result<()>>)>,
    queued: VecDeque<String>,
}

impl Writes {
    pub(super) fn busy(&self) -> bool {
        self.active.is_some() || !self.queued.is_empty()
    }

    pub(super) fn pending(&self) -> impl Iterator<Item = &String> {
        self.queued
            .iter()
            .chain(self.active.iter().map(|(id, _)| id))
    }

    pub(super) fn schedule(&mut self, id: String) {
        if !self.queued.contains(&id) {
            self.queued.push_back(id);
        }
    }

    pub(super) fn supersede(&mut self, id: &str) {
        self.queued.retain(|name| name != id);
        // An explicit switch, deletion or exit must finish *after* the earlier
        // write. Discard its receipt: this caller is about to write the latest.
        if self.active.as_ref().is_some_and(|(key, _)| key == id)
            && let Some((_, rx)) = self.active.take()
        {
            let _ = rx.recv();
        }
    }

    fn result(&mut self) -> Option<(String, io::Result<()>)> {
        let reply = match self.active.as_ref()?.1.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Err(io::Error::other(crate::t("Запись черновика прервалась.")))
            }
        };
        let (id, _) = self.active.take()?;
        // Never report a stale success or a stale failure as the current one.
        (!self.queued.contains(&id)).then_some((id, reply))
    }
}

pub(super) fn persist(id: &str, draft: Option<&Draft>) -> io::Result<()> {
    if store::NO_SAVE.load(Ordering::Relaxed) {
        return Ok(());
    }
    let path = draft_path(id);
    store::expect_draft(&path);
    // Verify the identity before parsing. In particular, do not read a link
    // substituted for a file since the library was loaded.
    store::verify_document(&path)?;
    if path.try_exists()? && store::read_json::<Draft>(&path).is_none() {
        return Err(io::Error::other(
            crate::t("Исходный черновик не прочитан и оставлен без изменений"),
        ));
    }
    if let Some(draft) = draft {
        std::fs::create_dir_all(store::app_dir().join("drafts"))?;
        store::write_json(&path, draft)
    } else {
        store::remove_document(&path)
    }
}

impl EditorUi {
    pub(super) fn tick_drafts(&mut self) {
        if let Some((id, result)) = self.writes.result() {
            self.draft_result(&id, result);
        }
        while self.writes.active.is_none() {
            let Some(id) = self.writes.queued.pop_front() else {
                return;
            };
            let draft = self.drafts.get(&id).cloned();
            let (tx, rx) = crossbeam_channel::bounded(1);
            let repaint = self.ctx.clone();
            let name = id.clone();
            match std::thread::Builder::new()
                .name("draft-write".into())
                .spawn(move || {
                    let result = persist(&name, draft.as_ref());
                    // Send before touching the GUI: a synchronous close must
                    // never wait on a worker that is waiting for egui.
                    let _ = tx.send(result);
                    repaint.request_repaint();
                }) {
                Ok(_) => self.writes.active = Some((id, rx)),
                Err(error) => self.draft_result(&id, Err(error)),
            }
        }
        // Handle a panic, including one that happens before request_repaint.
        self.ctx
            .request_repaint_after(std::time::Duration::from_millis(240));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Clip;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn isolated() -> (EditorUi, String) {
        assert_eq!(
            store::app_dir(),
            PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap())
        );
        let mut ed = super::super::censor_ui_tests::editor();
        let id = format!("saving-{:016x}", rand::random::<u64>());
        ed.clip = Some(Clip {
            id: id.clone(),
            ..Default::default()
        });
        ed.draft_baseline = super::super::draft_stamp(&ed.e, &ed.desc);
        ed.draft_last = ed.draft_baseline.clone();
        (ed, id)
    }

    fn settle(ed: &mut EditorUi) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while ed.writes.busy() {
            assert!(Instant::now() < deadline);
            ed.tick_drafts();
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    #[test]
    fn project_tabs_distinguish_loaded_drafts_pending_writes_and_new_edits() {
        let mut ed = super::super::censor_ui_tests::editor();
        let clip = Clip { id: "local-project-tab-a".into(), ..Default::default() };
        let other = Clip { id: "local-project-tab-b".into(), ..Default::default() };
        ed.queue = vec![clip.clone(), other.clone()];
        ed.clip = Some(clip.clone());
        ed.draft_baseline = super::super::draft_stamp(&ed.e, &ed.desc);
        ed.draft_last = ed.draft_baseline.clone();
        assert_eq!(ed.queue_view()[0].1, 0);
        ed.desc = "Первая правка".into();
        assert_eq!(ed.queue_view()[0].1, 1);
        ed.draft_last = super::super::draft_stamp(&ed.e, &ed.desc);
        for item in [&clip, &other] {
            ed.drafts.insert(item.id.clone(), Draft {
                recording: Some(item.clone()), source: None, edit: ed.e.clone(),
                desc: ed.desc.clone(), baseline: ed.draft_baseline.clone(), position: 0., sub_per: 2,
            });
        }
        let states = |ed: &EditorUi| ed.queue_view().iter().map(|row|row.1).collect::<Vec<_>>();
        assert_eq!(states(&ed), [3, 3], "restored drafts are already saved");
        ed.writes.schedule(clip.id.clone());
        ed.draft_retry.insert(other.id.clone());
        assert_eq!(states(&ed), [4, 5]);
        ed.writes.supersede(&clip.id);
        ed.draft_retry.remove(&other.id);
        ed.saved_ids.insert(clip.id.clone());
        assert_eq!(states(&ed), [2, 3]);
        ed.desc.push('!');
        assert_eq!(states(&ed), [1, 3], "a previous export cannot cover new edits");
        ed.clip = None;
    }

    #[test]
    #[ignore = "requires isolated FC_PROFILE_DIR"]
    fn exported_project_retains_tracks_across_restart_and_newer_edits() {
        let (mut ed, id) = isolated();
        let id = format!("local-project-{id}");
        let project = Clip {
            id: id.clone(), title: "Три фрагмента".into(), source: "Файл".into(), duration: 24.,
            ..Default::default()
        };
        let mut output = Clip {
            id: format!("render-{id}"), source: "Редактор".into(),
            files: vec!["synthetic_edit1.mp4".into()], duration: 31., ..Default::default()
        };
        output.rest.insert("project_id".into(), id.clone().into());
        ed.clip = Some(project.clone());
        ed.queue = vec![project];
        let pristine = ed.draft_baseline.clone();
        ed.e.a=0.; ed.e.b=28.433; ed.e.dur=28.433; ed.e.speed=1.;
        ed.e.markers.push(3.0);
        ed.desc = "Исходное описание".into();
        ed.remember_draft(true);
        let stamp = ed.draft_last.clone();
        let finish = |ed: &mut EditorUi| {
            ed.export_origin(id.clone(), stamp.clone());
            let artifact = crate::engine::RenderedClip {
                clip: output.clone(), has_recovery_record: false, description_warning: None,
            };
            let _ = ed.finish_export_with(Ok(artifact), |_, c| Ok(c));
        };
        finish(&mut ed);
        assert!(ed.has_draft(&id) && ed.just_exported());
        assert_eq!(ed.queue_view()[0].1, 2);
        assert_eq!(ed.draft_baseline, pristine);
        ed.remember_draft(true);
        assert!(ed.saved_ok && ed.draft_retry.is_empty());
        drop(ed);

        let mut ed = super::super::censor_ui_tests::editor();
        let source = ed.linked_project(&output).expect("project must survive restart");
        assert_eq!(source.id, id);
        assert_eq!(source.duration, 24., "do not change source metadata");
        assert_eq!(ed.library_duration(&source), 28.433);
        assert_eq!(ed.library_duration(&output), 31., "exports keep their own duration");
        let draft = ed.drafts.get(&id).unwrap().clone();
        assert_eq!(draft.edit.markers, [3.0]);
        assert_eq!(draft.desc, "Исходное описание");
        ed.clip = Some(source);
        ed.e = draft.edit;
        ed.draft_baseline = draft.baseline;
        ed.draft_last = stamp.clone();
        ed.desc = "Более новая правка".into();
        ed.e.markers.push(8.);
        finish(&mut ed);
        assert!(!ed.just_exported());
        assert_eq!(ed.drafts[&id].desc, "Более новая правка");
        assert_eq!(ed.drafts[&id].edit.markers, [3., 8.]);
        ed.clip = None;
        finish(&mut ed);
        assert_eq!(store::read_json::<Draft>(&draft_path(&id)).unwrap().edit.markers, [3., 8.]);
        assert!(ed.forget_clips(&[id.clone()].into_iter().collect()));
        assert!(ed.linked_project(&output).is_none());
        assert!(!draft_path(&id).exists());
    }

    #[test]
    #[ignore = "requires isolated FC_PROFILE_DIR"]
    fn async_save_keeps_only_last_change_and_guards_cleanup() {
        let (mut ed, id) = isolated();
        let (tx, rx) = crossbeam_channel::bounded(1);
        ed.writes.active = Some((id.clone(), rx));
        for n in 0..50 {
            ed.desc = format!("Правка {n}");
            ed.remember_draft(false);
            assert!(ed.unsafe_to_cleanup());
            assert_eq!(ed.writes.queued.len(), 1);
        }
        tx.send(Err(io::Error::other("замещённая версия"))).unwrap();
        settle(&mut ed);
        assert!(ed.draft_retry.is_empty());
        assert_eq!(
            store::read_json::<Draft>(&draft_path(&id)).unwrap().desc,
            "Правка 49"
        );
        ed.desc.clear();
        ed.remember_draft(false);
        settle(&mut ed);
        assert!(!draft_path(&id).exists());
        assert!(!ed.drafts.contains_key(&id) && ed.draft_retry.is_empty());
    }

    #[test]
    #[ignore = "requires isolated FC_PROFILE_DIR"]
    fn queued_draft_cannot_resurrect_a_removed_or_overwrite_a_forced_save() {
        let (mut ed, id) = isolated();
        ed.desc = "Старая версия".into();
        ed.remember_draft(false);
        assert!(ed.writes.busy());
        ed.desc = "Сохранить сейчас".into();
        ed.remember_draft(true);
        assert!(!ed.writes.busy());
        assert_eq!(
            store::read_json::<Draft>(&draft_path(&id)).unwrap().desc,
            ed.desc
        );
        ed.desc = "Ещё правка".into();
        ed.remember_draft(false);
        assert!(ed.forget_clips(&[id.clone()].into_iter().collect()));
        settle(&mut ed);
        assert!(!draft_path(&id).exists() && ed.draft_retry.is_empty());
    }

    #[test]
    #[ignore = "requires isolated FC_PROFILE_DIR"]
    fn async_save_reports_lost_worker_and_retries_current_version() {
        let (mut ed, id) = isolated();
        ed.desc = "Последняя версия".into();
        ed.remember_draft(false);
        settle(&mut ed);
        ed.writes.active = Some((id.clone(), crossbeam_channel::bounded(1).1));
        ed.tick_drafts();
        assert!(ed.draft_retry.contains(&id));
        assert!(ed.unsafe_to_cleanup());
        ed.desc.push('!');
        assert!(ed.prepare_close());
        assert!(ed.draft_retry.is_empty());
        assert_eq!(
            store::read_json::<Draft>(&draft_path(&id)).unwrap().desc,
            ed.desc
        );
    }
}
