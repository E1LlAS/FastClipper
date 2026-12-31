//! One receipt per accepted clip operation. A simultaneous recording, edit,
//! or deletion in the library must not affect the count for a different job.
use super::{Engine, Event, RecordingSource};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    Clips,
    Video,
}
impl Destination {
    pub(super) fn for_source(source: &RecordingSource) -> Self {
        match source {
            RecordingSource::Twitch(_) => Self::Clips,
            RecordingSource::YouTube(_) | RecordingSource::FileOrUrl(_) => Self::Video,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Complete,
    AlreadyPresent,
    Stopped,
    Failed(String),
}

#[derive(Debug)]
pub(crate) struct ClipReport {
    pub destination: Destination,
    pub saved: usize,
    pub planned: Option<usize>,
    pub outcome: Outcome,
}

impl ClipReport {
    pub(super) fn new(destination: Destination) -> Self {
        Self {
            destination,
            saved: 0,
            planned: None,
            outcome: Outcome::Complete,
        }
    }

    /// Keep a useful reason even when the remaining channels still succeed.
    pub(super) fn problem(&mut self, reason: String) {
        if self.outcome == Outcome::Complete {
            self.outcome = Outcome::Failed(reason);
        }
    }

    pub(super) fn finish(self, engine: &Engine, result: Result<(), String>) {
        engine.emit(Event::ClipJobFinished(self.resolved(engine, result)));
    }

    pub(super) fn resolved(mut self, engine: &Engine, result: Result<(), String>) -> Self {
        if engine.stopped() {
            self.outcome = Outcome::Stopped;
        } else if let Err(error) = result {
            self.outcome = Outcome::Failed(error);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Clip, Store};
    use std::sync::{Arc, Mutex, atomic::Ordering};

    #[test]
    fn result_belongs_to_the_job_not_the_catalog_or_next_cancel_flag() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let store = Arc::new(Mutex::new(Store {
            cfg: Default::default(),
            clips: vec![Clip::default()],
        }));
        let eng = Engine::new(store.clone(), tx);
        let mut current = ClipReport::new(Destination::Video);
        current.saved = 2;
        current.planned = Some(5);
        store.lock().unwrap().clips.clear();
        eng.stop.store(true, Ordering::Release);
        current.finish(&eng, Ok(()));
        eng.stop.store(false, Ordering::Release);
        ClipReport::new(Destination::Clips).finish(&eng, Err("Плейлист недоступен (403)".into()));
        let mut results = rx.try_iter().filter_map(|msg| {
            if let Event::ClipJobFinished(r) = msg {
                Some(r)
            } else {
                None
            }
        });
        let first = results.next().unwrap();
        assert_eq!(
            (first.outcome, first.saved, first.planned),
            (Outcome::Stopped, 2, Some(5))
        );
        let other = results.next().unwrap();
        assert_eq!(other.outcome, Outcome::Failed("Плейлист недоступен (403)".into()));
        assert_eq!(other.saved, 0);
        assert!(results.next().is_none());
    }
}
