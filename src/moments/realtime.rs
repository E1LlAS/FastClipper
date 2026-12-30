//! Keep ML off the HLS reader. Bound the queue and discard stale audio, never the recording.
use super::{Events, Signals, yamnet};
use crate::{
    engine::Engine,
    live::{Pending, Settings, marks},
};
use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

struct Worker {
    send: Sender<(f64, PathBuf)>,
    receive: Receiver<Result<(f64, Vec<Events>), String>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl Worker {
    fn new(engine: Engine, login: String) -> Result<Self, String> {
        let (send, tasks) = crossbeam_channel::bounded::<(f64, PathBuf)>(5);
        let (results, receive) = crossbeam_channel::bounded(12);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("live-audio".into())
            .spawn(move || {
                let mut model = match yamnet::Model::open() {
                    Ok(m) => m,
                    Err(err) => {
                        let _ = results.send(Err(err));
                        return;
                    }
                };
                let mut ready = false;
                while let Ok((at, path)) = tasks.recv() {
                    if flag.load(Ordering::Acquire) || !crate::store::neural() {
                        break;
                    }
                    let outcome = model.scan(&path.to_string_lossy(), &flag, &|_| {});
                    if flag.load(Ordering::Acquire) || !crate::store::neural() {
                        break;
                    }
                    match outcome {
                        Ok((_, events)) => {
                            if !ready {
                                engine.log(crate::tf!(
                                    "{login} · YAMNet · анализ работает · {}",
                                    model.device()
                                ));
                                ready = true;
                            }
                            if results.send(Ok((at, events))).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = results.send(Err(err));
                            break;
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            send,
            receive,
            stop,
        })
    }
}
#[derive(Default)]
struct Retry {
    installed: Option<bool>,
    next: Option<Instant>,
    failures: u32,
}
impl Retry {
    fn failed(&mut self, now: Instant) -> Duration {
        let wait = Duration::from_secs((3u64 << self.failures.min(5)).min(60));
        self.failures = self.failures.saturating_add(1);
        self.next = Some(now + wait);
        wait
    }
    fn available(&mut self, installed: bool, now: Instant) -> bool {
        if self.installed != Some(installed) {
            // Avoid racing a model installer or restarting in a tight loop.
            self.next = self.installed.map(|_| now + Duration::from_secs(2));
            self.installed = Some(installed);
            self.failures = 0;
        }
        installed && self.next.is_none_or(|t| now >= t)
    }
}
#[derive(Default)]
pub struct Watcher {
    worker: Option<Worker>,
    recent: VecDeque<(f64, Events)>,
    retry: Retry,
    fault: Option<String>,
    dropped: usize,
    last_warning: Option<Instant>,
}
impl Watcher {
    fn fail(&mut self, error: String) {
        self.worker = None;
        self.recent.clear();
        let delay = self.retry.failed(Instant::now());
        self.fault = Some(crate::tf!(
            "анализ прерван · {}. Повтор через {} с.",
            crate::diagnostics::redact(&error),
            delay.as_secs()
        ));
    }
    pub fn configure(&mut self, engine: &Engine, login: &str, opts: &Settings) {
        if !opts.use_audio || !opts.weights.neural || !crate::store::neural() {
            *self = Self::default();
            return;
        }
        let now = Instant::now();
        let installed = yamnet::installed();
        if !installed && self.retry.installed != Some(false) {
            self.worker = None;
            self.recent.clear();
            engine.log(crate::tf!("{login} · Пока доступен анализ громкости. Установи YAMNet, чтобы находить реакции."));
        }
        let ready = self.retry.available(installed, now);
        if let Some(msg) = self.fault.take()
            && installed
        {
            engine.log(format!("{login} · YAMNet · {msg}"));
        }
        if self.dropped > 0
            && self
                .last_warning
                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(30))
        {
            engine.log(crate::tf!("{login} · YAMNet не успевает обработать звук. Пропущено фрагментов {}. Запись продолжается.",self.dropped));
            self.dropped = 0;
            self.last_warning = Some(now);
        }
        if self.worker.is_none() && ready {
            match Worker::new(engine.clone(), login.into()) {
                Ok(worker) => self.worker = Some(worker),
                Err(err) => self.fail(err),
            }
        }
    }
    pub fn push(&mut self, at: f64, path: PathBuf) {
        if let Some(worker) = &self.worker {
            match worker.send.try_send((at, path)) {
                Err(TrySendError::Full(_)) => self.dropped = self.dropped.saturating_add(1),
                // poll() drains an explicit failure before reporting a disconnected worker.
                Err(TrySendError::Disconnected(_)) | Ok(()) => {}
            }
        }
    }
    pub fn poll(&mut self, now: f64, opts: &Settings) -> Option<f64> {
        let worker = self.worker.as_ref()?;
        let mut hit = None;
        loop {
            let (at, rows) = match worker.receive.try_recv() {
                Ok(Ok(row)) => row,
                Ok(Err(err)) => {
                    self.fail(err);
                    return None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.fail(crate::t("Поток анализа остановился").into());
                    return None;
                }
                Err(TryRecvError::Empty) => break,
            };
            self.retry.failures = 0;
            self.retry.next = None;
            for (i, event) in rows.into_iter().enumerate() {
                let time = at + i as f64;
                let signal = Signals {
                    events: event,
                    ..Default::default()
                };
                if (0.0..60.).contains(&(now - time))
                    && opts.use_audio
                    && opts.weights.neural
                    && crate::store::neural()
                    && signal.rate(&opts.weights) >= opts.min_score.max(35) as i32
                    && event.clear_reaction()
                {
                    hit = Some(time);
                }
                self.recent.push_back((time, event));
            }
        }
        while self.recent.front().is_some_and(|e| now - e.0 > 400.) {
            self.recent.pop_front();
        }
        hit
    }
    pub fn near(&self, time: f64) -> Events {
        let mut events = Events::default();
        for &(at, e) in &self.recent {
            if (at - time).abs() <= 3.5 {
                events.merge(e);
            }
        }
        events
    }
}

pub fn evaluate(
    m: &Pending,
    opts: &Settings,
    chat: &[(f64, bool)],
    audio: &[(f64, f64)],
    db: f64,
    (ratio, share, users): (f64, f64, u32),
) -> (i32, String) {
    let mut density = 0u8;
    let mut repeats = 0u8;
    if opts.use_audio && db > 0. {
        let baseline = crate::score::median(
            &audio
                .iter()
                .filter(|(t, v)| (t - m.event).abs() < 90. && *v > -80.)
                .map(|&(_, v)| v)
                .collect::<Vec<_>>(),
        )
        .max(-55.);
        let mut last = f64::NEG_INFINITY;
        for &(t, v) in audio {
            let d = (t - m.event).abs();
            if v - baseline >= 5. && d <= 3.5 {
                density = density.saturating_add(1);
            }
            if d > 8. && d < 60. && (v - baseline - db).abs() <= 3. && t - last >= 4. {
                repeats = repeats.saturating_add(1);
                last = t;
            }
        }
    }
    let signal = Signals {
        db,
        ratio,
        users,
        reactions: share,
        density,
        repeats,
        command: m.word.is_some(),
        marks: m.viewers,
        events: if opts.weights.neural && opts.use_audio && crate::store::neural() {
            m.events
        } else {
            Events::default()
        },
        ..Default::default()
    };
    let (rating, mut why) = signal.rated(&opts.weights);
    if !opts.use_chat || !chat.iter().any(|(t, _)| (t - m.event).abs() <= 180.) {
        why.push_str(crate::t(" · нет данных чата"));
    }
    if m.by == "звук" && users == 0 && signal.marks == 0 && !signal.command
        && signal.events.labels().is_empty()
    {
        why = crate::score::sound_only_reason(why);
    }
    (rating, why)
}
pub fn kind(m: &Pending) -> Option<&'static str> {
    match m.by {
        marks::BY => Some("command"),
        "чат" => Some("chat"),
        "эмоция" if m.events.clear_reaction() => Some("emotion"),
        _ if m.word.is_some() => Some("voice"),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_sources_are_identified() {
        let settings = Settings::default();
        for (by, expected) in [
            (marks::BY, Some("command")),
            ("чат", Some("chat")),
            ("звук", None),
            ("эмоция", None),
        ] {
            assert_eq!(kind(&Pending::new(0., by, None, &settings)), expected);
        }
        let m = Pending::new(0., "по голосу", Some("клип".into()), &settings);
        assert_eq!(kind(&m), Some("voice"));
        let mut reaction = Pending::new(0., "эмоция", None, &settings);
        reaction.events.laugh = 60;
        assert_eq!(kind(&reaction), Some("emotion"));
    }
    #[test]
    fn loud_noise_is_not_an_obs_emotion_even_at_zero_threshold() {
        let opts = Settings {
            min_score: 0,
            ..Default::default()
        };
        let mut m = Pending::new(20., "звук", None, &opts);
        m.events = Events {
            effects: 95,
            ..Default::default()
        };
        let (score, why) = evaluate(&m, &opts, &[], &[], 55., (0., 0., 0));
        assert!(score > 0 && score < 70 && !why.contains("YAMNet"));
        assert_eq!(kind(&m), None);
        m.by = "эмоция";
        assert_eq!(kind(&m), None);
    }
    #[test]
    fn disconnect_and_inference_error_are_distinct_from_silence() {
        for error in [None, Some("complete failure")] {
            let (send, _rx) = crossbeam_channel::bounded(1);
            let (tx, receive) = crossbeam_channel::bounded(1);
            let mut watcher = Watcher {
                worker: Some(Worker {
                    send,
                    receive,
                    stop: Default::default(),
                }),
                ..Default::default()
            };
            let settings = Settings::default();
            assert!(watcher.poll(15., &settings).is_none());
            assert!(watcher.worker.is_some() && watcher.fault.is_none());
            if let Some(message) = error {
                tx.send(Err(message.into())).unwrap();
            }
            drop(tx);
            assert!(watcher.poll(16., &settings).is_none());
            assert!(watcher.worker.is_none() && watcher.fault.is_some());
            assert!(watcher.retry.next.is_some());
        }
    }
    #[test]
    fn missing_model_can_be_installed_mid_stream_and_retries_are_bounded() {
        let mut retry = Retry::default();
        let now = Instant::now();
        assert!(!retry.available(false, now));
        assert!(!retry.available(true, now));
        let soon = now + Duration::from_secs(2);
        assert!(retry.available(true, soon));
        assert_eq!(retry.failed(soon), Duration::from_secs(3));
        assert!(!retry.available(true, soon));
        assert!(retry.available(true, soon + Duration::from_secs(3)));
        for _ in 0..100 {
            assert!(retry.failed(soon) <= Duration::from_secs(60));
        }
    }
}
