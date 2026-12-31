//! Policy independent of Windows so the queue, the close request and late
//! worker results can be tested without touching a real notification area.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Task {
    Starting,
    Export,
    Recording,
    Live,
    Processing,
    Subtitles,
    Install,
    Analysis,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Status {
    Idle,
    Running(Task),
    Attention,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Decision {
    Continue,
    Restore,
    Close,
}

#[derive(Default)]
pub(super) struct Drain {
    idle_since: Option<Instant>,
}

impl Drain {
    pub(super) fn observe(&mut self, now: Instant, status: Status, reopen: bool) -> Decision {
        if reopen || status == Status::Attention {
            return Decision::Restore;
        }
        // An empty frame can be the gap between a receipt and its successor.
        // Require two or more quiet passes before asking for a native close.
        if status != Status::Idle {
            self.idle_since = None;
        } else if now.saturating_duration_since(*self.idle_since.get_or_insert(now))
            >= Duration::from_millis(650)
        {
            return Decision::Close;
        }
        Decision::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_must_persist_across_queue_handoffs_before_exiting() {
        let start = Instant::now();
        let mut drain = Drain::default();
        for step in [0, 100, 301] {
            assert_eq!(
                drain.observe(start + Duration::from_millis(step), Status::Idle, false),
                Decision::Continue
            );
        }
        assert_eq!(
            drain.observe(
                start + Duration::from_millis(330),
                Status::Running(Task::Processing),
                false
            ),
            Decision::Continue
        );
        assert_eq!(
            drain.observe(start + Duration::from_secs(2), Status::Idle, false),
            Decision::Continue
        );
        assert_eq!(
            drain.observe(start + Duration::from_secs(3), Status::Idle, false),
            Decision::Close
        );
    }

    #[test]
    fn late_error_or_manual_return_always_beats_auto_exit() {
        let start = Instant::now();
        for (status, reopen) in [
            (Status::Idle, true),
            (Status::Running(Task::Recording), true),
            (Status::Attention, false),
        ] {
            let mut drain = Drain::default();
            assert_eq!(
                drain.observe(start, Status::Idle, false),
                Decision::Continue
            );
            assert_eq!(
                drain.observe(start + Duration::from_secs(2), status, reopen),
                Decision::Restore
            );
        }
    }

    #[test]
    fn active_processing_or_a_game_hold_never_expires() {
        let mut drain = Drain::default();
        let start = Instant::now();
        for task in [
            Task::Starting,
            Task::Export,
            Task::Recording,
            Task::Live,
            Task::Processing,
            Task::Subtitles,
            Task::Install,
            Task::Analysis,
        ] {
            drain.observe(start, Status::Idle, false);
            assert_eq!(
                drain.observe(
                    start + Duration::from_secs(86400),
                    Status::Running(task),
                    false
                ),
                Decision::Continue
            );
            assert!(drain.idle_since.is_none());
        }
    }
}
