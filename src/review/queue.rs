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

fn target(store: &Store, original: &Clip) -> Option<usize> {
    if !enabled(&store.cfg) {
        return None;
    }
    store.clips.iter().position(|c| {
        c.id == original.id
            && c.created == original.created
            && c.src == original.src
            && c.files == original.files
            && c.source == original.source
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
            s.progress.message = "Останавливаю оценку…".into();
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
                    queue.lock().finish(Some(
                        "Разбор прервался. Сохранённые оценки не потеряны.".into(),
                    ));
                }
            })
            .is_err()
        {
            state.finish(Some("Не удалось запустить оценку.".into()));
            return 0;
        }
        count
    }
    fn work(&self, shared: Shared, model: Local, stop: &AtomicBool) {
        self.lock().progress.phase = "Проверяю модель";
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
                    state.finish(Some("Оценка остановлена.".into()));
                    return;
                }
                let Some(id) = state.pop() else {
                    state.finish(None);
                    return;
                };
                id
            };
            let (clip, gpu) = {
                let s = shared.lock().unwrap();
                if !enabled(&s.cfg) {
                    drop(s);
                    self.lock().finish(Some("Оценка отключена.".into()));
                    return;
                }
                (
                    s.clips.iter().find(|c| c.id == id && eligible(c)).cloned(),
                    !s.cfg.neural_cpu && s.cfg.gpu_encode,
                )
            };
            // Check before decoding. A missing runtime must not cause a full-library rescan.
            if let Err(e) = model.ready() {
                self.lock().finish(Some(e));
                return;
            }
            let result = clip
                .ok_or_else(|| "Клип недоступен.".to_owned())
                .and_then(|clip| self.run_one(&shared, model, stop, &clip, gpu));
            let mut s = self.lock();
            s.queued.remove(&id);
            match result {
                Ok(()) => s.progress.done += 1,
                Err(e) => {
                    s.progress.skipped += 1;
                    s.progress.message = e;
                }
            }
        }
    }
    fn run_one(
        &self,
        shared: &Shared,
        model: Local,
        stop: &AtomicBool,
        clip: &Clip,
        gpu: bool,
    ) -> Result<(), String> {
        let changed = "Клип изменился или удалён. Оценка не применена.";
        self.lock().progress.phase = "Кадры и речь";
        let (sample, file) = media::take(clip, stop)?;
        if stop.load(Ordering::Acquire) || target(&shared.lock().unwrap(), clip).is_none() {
            return Err(changed.into());
        }
        self.lock().progress.phase = "Оцениваю момент";
        let result = model.review(&sample, gpu, stop)?;
        if !file.still_owned().unwrap_or(false) {
            return Err(changed.into());
        }
        // No catalog or queue lock is held during decoding, speech recognition or inference.
        let mut store = shared.lock().unwrap();
        let pos = target(&store, clip).ok_or(changed)?;
        if stop.load(Ordering::Acquire) {
            return Err(changed.into());
        }
        store.commit_review(pos, result).map_err(|e| {
            format!(
                "Не удалось сохранить оценку. {}",
                crate::store::disk_hint(&e)
            )
        })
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
}
