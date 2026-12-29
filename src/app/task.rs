//! Одно фоновое действие на запрос. Смена выбранного объекта отменяет прежнее
//! действие вместе с его каналом, даже если результат уже пришёл.
use crossbeam_channel::Receiver;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub(crate) struct Job<T> {
    pub(super) rx: Receiver<Result<T, String>>,
    pub(super) stop: Arc<AtomicBool>,
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl<T: Send + 'static> Job<T> {
    pub(crate) fn run(
        ctx: &egui::Context,
        work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let ctx = ctx.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let r = work(&flag);
            if tx.send(r).is_ok() {
                ctx.request_repaint();
            }
        });
        Self { rx, stop }
    }
    pub(crate) fn take(job: &mut Option<Self>) -> Option<Result<T, String>> {
        let item = match job.as_ref()?.rx.try_recv() {
            Ok(item) => item,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Err(crate::t("Загрузка прервалась. Попробуй ещё раз.").into())
            }
            _ => return None,
        };
        *job = None;
        Some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::bounded;

    #[test]
    fn changing_selection_retires_late_and_already_queued_replies() {
        let request = || {
            let (tx, rx) = bounded(1);
            let stop = Arc::new(AtomicBool::new(false));
            (
                tx,
                Job {
                    rx,
                    stop: stop.clone(),
                },
                stop,
            )
        };
        let (old_tx, old_a, stop_a) = request();
        let (b_tx, b, stop_b) = request();
        let (new_tx, new_a, _) = request();
        let mut current = Some(old_a);
        assert!(Job::take(&mut current).is_none());
        current = Some(b);
        assert!(stop_a.load(Ordering::Acquire));
        b_tx.send(Ok("b")).unwrap();
        assert!(!current.as_ref().unwrap().rx.is_empty());
        current = Some(new_a);
        assert!(stop_b.load(Ordering::Acquire));
        new_tx.send(Ok("a-new")).unwrap();
        assert!(old_tx.send(Ok("a-old")).is_err());
        assert_eq!(Job::take(&mut current), Some(Ok("a-new")));
        assert!(current.is_none());
    }
}
