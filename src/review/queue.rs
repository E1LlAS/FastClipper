use super::{eligible, enabled, media, ollama::Local};
use crate::store::{Clip, Shared, Store};
use std::collections::{HashSet, VecDeque};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Default)]
pub(crate) struct Queue(Arc<Mutex<State>>);
#[derive(Default)]
struct State {
    todo: VecDeque<String>,
    queued: HashSet<String>,
    running: bool,
    stop: Arc<AtomicBool>,
    progress: Snapshot,
}

#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub running: bool,
    pub total: usize,
    pub done: usize,
    pub skipped: usize,
    pub message: String,
    pub phase: &'static str,
}
impl State {
    fn push(&mut self, ids: Vec<String>) -> usize {
        let mut added = 0;
        for id in ids {
            if self.queued.insert(id.clone()) {
                self.todo.push_back(id);
                added += 1;
            }
        }
        self.progress.total += added;
        added
    }
    fn pop(&mut self) -> Option<String> {
        self.todo.pop_front()
    }
    fn complete(&mut self, id: String, result: Result<(), String>, replaced: bool) {
        if replaced && !self.stop.load(Ordering::Acquire) && self.queued.contains(&id) {
            // The old work item still owns this ID. Transfer it to the latest
            // file without incrementing total or reporting a spurious failure.
            self.todo.push_back(id);
            return;
        }
        self.queued.remove(&id);
        match result {
            Ok(()) => self.progress.done += 1,
            Err(e) => {
                self.progress.skipped += 1;
                self.progress.message = e;
            }
        }
    }

    fn finish(&mut self, reason: Option<String>) {
        if let Some(reason) = reason {
            self.progress.message = reason;
        }
        self.progress.skipped = self.progress.total - self.progress.done;
        self.progress.phase = "";
        self.progress.running = false;
        self.running = false;
        self.todo.clear();
        self.queued.clear();
    }
}

const MEDIA_CHANGED: &str = "Клип изменился или удалён. Оценка не применена.";

fn matching_row(store: &Store, original: &Clip) -> Option<usize> {
    if !enabled(&store.cfg) {
        return None;
    }
    store.clips.iter().position(|row| {
        row.id == original.id
            && row.created == original.created
            && row.src == original.src
            && row.files == original.files
            && row.source == original.source
            && eligible(row)
    })
}

fn target(store: &Store, original: &Clip) -> Option<usize> {
    matching_row(store, original).filter(|&i| store.clips[i].video_revision() == original.video_revision())
}

// An imported file may be replaced while its old thumbnail stays on screen.
// Resolve that change from the media we actually decoded. Two workers can
// agree on a revision, but an older worker must never roll a newer one back.
fn accept_sample(
    store: &mut Store,
    snapshot: &mut Clip,
    revision: &str,
    seconds: f64,
    save: impl FnOnce(&Store) -> std::io::Result<()>,
) -> Result<(), String> {
    let pos = matching_row(store, snapshot).ok_or(MEDIA_CHANGED)?;
    if snapshot.tracked_video().is_none() {
        return Ok(());
    }
    if snapshot.video_revision() != Some(revision)
        || store.clips[pos].video_revision() != Some(revision)
        || (snapshot.duration - seconds).abs() > 0.05
    {
        let outcome = store
            .sync_video_with(snapshot, revision, seconds, save)
            .map_err(|error| {
                crate::tf!(
                    "Не удалось обновить данные ролика. {}",
                    crate::store::disk_hint(&error)
                )
            })?;
        if outcome == crate::store::VideoSync::Stale || store.clips[pos].video_revision() != Some(revision) {
            return Err(MEDIA_CHANGED.into());
        }
        *snapshot = store.clips[pos].clone();
    }
    Ok(())
}

fn replaced_video(store: &Store, original: &Clip) -> bool {
    original.tracked_video().is_some()
        && enabled(&store.cfg)
        && store.clips.iter().any(|c| {
            c.id == original.id
                && c.src == original.src
                && c.tracked_video() == original.tracked_video()
                && c.video_revision().is_some()
                && c.video_revision() != original.video_revision()
                && c.neural_review.is_none()
                && eligible(c)
        })
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn snapshot(&self) -> Snapshot {
        self.lock().progress.clone()
    }
    pub fn pending(&self, id: &str) -> bool {
        self.lock().queued.contains(id)
    }
    pub fn cancel(&self) {
        let mut s = self.lock();
        if s.running || !s.todo.is_empty() {
            s.stop.store(true, Ordering::Release);
            s.todo.clear();
            s.queued.clear();
            s.progress.message = crate::t("Останавливаю оценку…").into();
        }
    }
    pub fn submit(&self, store: &Shared, ids: Vec<String>) -> usize {
        self.submit_to(store, ids, Local::default())
    }
    pub(super) fn submit_to(&self, store: &Shared, ids: Vec<String>, model: Local) -> usize {
        if ids.is_empty() || !enabled(&store.lock().unwrap().cfg) {
            return 0;
        }
        let mut state = self.lock();
        if state.running && state.stop.load(Ordering::Acquire) {
            return 0;
        }
        if !state.running {
            state.progress = Snapshot::default();
            state.stop = Default::default();
        }
        let count = state.push(ids);
        if count == 0 || state.running {
            return count;
        }
        state.running = true;
        state.progress.running = true;
        let stop = state.stop.clone();
        let queue = self.clone();
        let shared = store.clone();
        if std::thread::Builder::new()
            .name("fc-clip-review".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    queue.work(shared, model, &stop)
                }));
                if result.is_err() {
                    queue
                        .lock()
                        .finish(Some(crate::t("Разбор прервался. Сохранённые оценки не потеряны.").into()));
                }
            })
            .is_err()
        {
            state.finish(Some(crate::t("Не удалось запустить оценку.").into()));
            return 0;
        }
        count
    }
    fn work(&self, shared: Shared, model: Local, stop: &AtomicBool) {
        self.lock().progress.phase = crate::t("Проверяю модель");
        let session = match super::portable::Session::open(model, stop) {
            Ok(session) => session,
            Err(e) => {
                self.lock().finish(Some(e));
                return;
            }
        };
        let model = session.model;
        loop {
            let id = {
                let mut state = self.lock();
                if stop.load(Ordering::Acquire) {
                    state.finish(Some(crate::t("Оценка остановлена.").into()));
                    return;
                }
                let Some(id) = state.pop() else {
                    state.finish(None);
                    return;
                };
                id
            };
            let (mut clip, gpu) = {
                let s = shared.lock().unwrap();
                if !enabled(&s.cfg) {
                    drop(s);
                    self.lock().finish(Some(crate::t("Оценка отключена.").into()));
                    return;
                }
                (
                    s.clips.iter().find(|c| c.id == id && eligible(c)).cloned(),
                    !s.cfg.neural_cpu,
                )
            };
            // Check before decoding. A missing runtime must not cause a full-library rescan.
            if let Err(e) = model.ready() {
                self.lock().finish(Some(e));
                return;
            }
            let result = clip
                .as_mut()
                .ok_or_else(|| crate::t("Клип недоступен.").to_owned())
                .and_then(|clip| self.run_one(&shared, model, stop, clip, gpu));
            // Lock in catalog → queue order only for this hand-off. A concurrent
            // replacement either joins this item or submits a new one after it.
            let store = shared.lock().unwrap();
            let replaced = clip.as_ref().is_some_and(|c| replaced_video(&store, c));
            self.lock().complete(id, result, replaced);
        }
    }
    fn run_one(
        &self,
        shared: &Shared,
        model: Local,
        stop: &AtomicBool,
        clip: &mut Clip,
        gpu: bool,
    ) -> Result<(), String> {
        self.lock().progress.phase = crate::t("Кадры и речь");
        let (sample, file) = media::take(clip, stop)?;
        if stop.load(Ordering::Acquire) || !file.still_owned().unwrap_or(false) {
            return Err(MEDIA_CHANGED.into());
        }
        accept_sample(
            &mut shared.lock().unwrap(),
            clip,
            &file.video_revision(),
            sample.seconds,
            Store::save_catalog,
        )?;
        self.lock().progress.phase = crate::t("Оцениваю момент");
        let result = model.review(&sample, gpu, stop)?;
        if !file.still_owned().unwrap_or(false) {
            return Err(MEDIA_CHANGED.into());
        }
        // No catalog or queue lock is held during decoding, speech recognition or inference.
        let mut store = shared.lock().unwrap();
        let pos = target(&store, clip).ok_or(MEDIA_CHANGED)?;
        if stop.load(Ordering::Acquire) {
            return Err(MEDIA_CHANGED.into());
        }
        store
            .commit_review(pos, result)
            .map_err(|e| crate::tf!("Не удалось сохранить оценку. {}", crate::store::disk_hint(&e)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Clip, Store};
    #[test]
    fn queued_clips_are_unique_and_cancellation_drops_the_backlog() {
        let mut jobs = State::default();
        assert_eq!(jobs.push(vec!["A".into(), "B".into(), "A".into()]), 2);
        let q = Queue(Arc::new(Mutex::new(jobs)));
        let current = q.lock().pop().unwrap();
        assert_eq!(current, "A");
        assert_eq!(q.lock().push(vec!["A".into(), "B".into()]), 0);
        let stop = q.lock().stop.clone();
        q.cancel();
        assert!(stop.load(Ordering::Acquire));
        assert!(q.lock().todo.is_empty());
    }
    #[test]
    fn replacement_during_inference_gets_one_turn_and_cancellation_still_wins() {
        let mut old = Clip {
            id: "A".into(),
            src: "a.mp4".into(),
            files: vec!["a.mp4".into()],
            source: "Файл".into(),
            duration: 6.,
            ..Default::default()
        };
        old.refresh_video("old", 6.);
        let cfg = crate::store::Config {
            neural_enabled: true,
            rate_clips: true,
            ..Default::default()
        };
        let mut store = Store {
            cfg,
            clips: vec![old.clone()],
        };
        let mut jobs = State::default();
        jobs.push(vec![old.id.clone()]);
        let active = jobs.pop().unwrap();
        assert!(!replaced_video(&store, &old));
        store.clips[0].refresh_video("new", 6.);
        assert_eq!(jobs.push(vec![old.id.clone()]), 0);
        assert!(target(&store, &old).is_none());
        jobs.complete(active, Err("stale".into()), replaced_video(&store, &old));
        assert_eq!(jobs.progress.skipped, 0);
        assert_eq!(jobs.progress.total, 1);
        assert!(jobs.progress.message.is_empty());
        assert_eq!(jobs.pop().as_deref(), Some("A"));
        jobs.complete(old.id.clone(), Ok(()), replaced_video(&store, &store.clips[0]));
        assert!(jobs.pop().is_none());
        assert_eq!(jobs.progress.done, 1);
        jobs.push(vec![old.id.clone()]);
        let active = jobs.pop().unwrap();
        jobs.stop.store(true, Ordering::Release);
        jobs.complete(active, Err("stop".into()), true);
        assert!(jobs.pop().is_none());
        store.clips.clear();
        assert!(!replaced_video(&store, &old));
    }

    #[test]
    fn late_result_ignores_disabled_deleted_or_replaced_media_but_allows_a_rename() {
        let c = Clip {
            id: "same".into(),
            src: "1.mp4".into(),
            ..Default::default()
        };
        let mut s = Store {
            clips: vec![c.clone()],
            cfg: Default::default(),
        };
        assert!(target(&s, &c).is_none());
        s.cfg.neural_enabled = true;
        s.cfg.rate_clips = true;
        s.clips[0].title = "Ручное название".to_owned();
        assert_eq!(target(&s, &c), Some(0));
        s.clips[0].src = "2.mp4".into();
        assert!(target(&s, &c).is_none());
        s.clips.clear();
        assert!(target(&s, &c).is_none());
    }

    fn local_review_pair() -> (Clip, Store) {
        let mut clip = Clip {
            id: "local".into(),
            src: "a.mp4".into(),
            files: vec!["a.mp4".into()],
            source: "Файл".into(),
            duration: 7.,
            ..Default::default()
        };
        clip.refresh_video("first", 7.);
        let cfg = crate::store::Config {
            neural_enabled: true,
            rate_clips: true,
            ..Default::default()
        };
        (
            clip.clone(),
            Store {
                cfg,
                clips: vec![clip],
            },
        )
    }

    #[test]
    fn rating_a_replaced_file_does_not_depend_on_the_thumbnail_worker() {
        let (mut clip, mut store) = local_review_pair();
        store.clips[0].title = "Наш заголовок".into();
        accept_sample(&mut store, &mut clip, "next", 9., |rows| {
            assert_eq!(rows.clips[0].video_revision(), Some("next"));
            Ok(())
        })
        .unwrap();
        assert_eq!(target(&store, &clip), Some(0));
        assert_eq!(clip.duration, 9.);
        assert_eq!(clip.title, "Наш заголовок");
        assert!(!replaced_video(&store, &clip));
        accept_sample(&mut store, &mut clip, "next", 9., |_| panic!("duplicate write")).unwrap();
    }

    #[test]
    fn same_revision_joins_a_preview_but_older_probe_cannot_undo_a_new_import() {
        let (clip, mut store) = local_review_pair();
        store.clips[0].refresh_video("third", 8.);
        let mut outdated = clip.clone();
        let err = accept_sample(&mut store, &mut outdated, "second", 9., |_| panic!("replaced")).unwrap_err();
        assert_eq!(err, MEDIA_CHANGED);
        assert!(replaced_video(&store, &outdated));
        assert_eq!(store.clips[0].video_revision(), Some("third"));
        let mut same = clip;
        accept_sample(&mut store, &mut same, "third", 8., |_| panic!("duplicate write")).unwrap();
        assert_eq!(target(&store, &same), Some(0));
    }

    #[test]
    fn failed_catalog_update_does_not_leave_the_queue_on_a_new_revision() {
        let (mut clip, mut store) = local_review_pair();
        let failed = accept_sample(&mut store, &mut clip, "changed", 8., |_| {
            Err(std::io::ErrorKind::PermissionDenied.into())
        });
        assert!(failed.is_err());
        assert_eq!(clip.video_revision(), Some("first"));
        assert_eq!(store.clips[0].video_revision(), Some("first"));
        assert!(!replaced_video(&store, &clip));
    }
}
