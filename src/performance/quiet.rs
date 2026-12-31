//! Temporary admission limits. Never change saved preferences or take
//! a running job away from its worker.
use std::sync::atomic::{AtomicBool, Ordering};
static QUIET: AtomicBool = AtomicBool::new(false);

pub(crate) fn active() -> bool {
    QUIET.load(Ordering::Acquire)
}
pub(super) fn switch(on: bool) {
    QUIET.store(on, Ordering::Release);
}

fn tasks_for(existing: usize, quiet: bool) -> usize {
    if quiet { existing.min(1) } else { existing }
}
fn threads_for(existing: u32, quiet: bool) -> u32 {
    if quiet { existing.min(2) } else { existing }
}
pub(super) fn tasks(existing: usize) -> usize {
    tasks_for(existing, active())
}
pub(super) fn threads(existing: u32) -> u32 {
    threads_for(existing, active())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_limits_preserve_holds_and_stricter_settings() {
        for n in 0..=16 {
            assert_eq!(tasks_for(n, false), n);
            assert_eq!(tasks_for(n, true), n.min(1));
            assert_eq!(threads_for(n as u32, false), n as u32);
            assert_eq!(threads_for(n as u32, true), (n as u32).min(2));
        }
    }
}
