//! A nonblocking per-session boundary between active media I/O and cache /
//! model maintenance. Status polling and browsing need no permit. Acquiring
//! a permit before spawning also accounts for work not yet visible to the UI.
use std::sync::{
    Arc,
    atomic::{AtomicIsize, Ordering},
};

#[derive(Clone, Default)]
pub(crate) struct Gate(Arc<AtomicIsize>);

pub(crate) struct Guard(Gate, isize);

impl Gate {
    pub fn processing(&self) -> Option<Guard> {
        self.0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                if n < 0 { None } else { n.checked_add(1) }
            })
            .ok()
            .map(|_| Guard(self.clone(), 1))
    }

    pub fn exclusive(&self) -> Option<Guard> {
        self.0
            .compare_exchange(0, -1, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Guard(self.clone(), -1))
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.0.fetch_sub(self.1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maintenance_does_not_race_worker_or_its_finalizer() {
        let g = Gate::default();
        let recording = g.processing().unwrap();
        let finalizer = g.processing().unwrap();
        drop(recording);
        assert!(g.exclusive().is_none());
        drop(finalizer);
        let reservation = g.exclusive().unwrap();
        let application = g.clone();
        assert!(
            !std::thread::spawn(move || application.processing().is_some())
                .join()
                .unwrap()
        );
        assert!(g.exclusive().is_none());
        drop(reservation);
        assert!(g.processing().is_some());
    }
}
