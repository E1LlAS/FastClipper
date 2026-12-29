//! Один индикатор на экспорт. Фазы не делят фиктивные проценты между собой.
//! Время пересчитываем только при поступлении новой порции выполненной работы.
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Prepare,
    Analyze,
    Extract,
    Enhance,
    Captions,
    Assemble,
    Encode,
    Verify,
    Publish,
}

impl Stage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Prepare => crate::t("Готовлю клип"),
            Self::Analyze => crate::t("Анализирую исходник"),
            Self::Extract => crate::t("Извлекаю кадры"),
            Self::Enhance => crate::t("Улучшаю кадры"),
            Self::Captions => crate::t("Готовлю субтитры"),
            Self::Assemble => crate::t("Собираю видео"),
            Self::Encode => crate::t("Кодирую видео"),
            Self::Verify => crate::t("Проверяю файл"),
            Self::Publish => crate::t("Записываю файл"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Fragment {
    pub index: usize,
    pub count: usize,
    pub first_frame: u64,
    pub frames: u64,
    pub total_frames: u64,
    pub preroll: u64,
}

pub struct Snapshot {
    pub fps: Option<f64>,
    pub frame_count: u64,
    pub fragment: Option<Fragment>,
    pub stage: Stage,
    pub frames: Option<(u32, u32)>,
    pub fraction: f64,
    pub remaining: Option<u64>,
    pub stalled: Option<u64>,
    pub stopping: bool,
    pub encoder: Option<&'static str>,
}

struct Meter {
    frame_samples: VecDeque<(Instant, u64)>,
    encoder: Option<&'static str>,
    activity: Option<Instant>,
    stage: Stage,
    frames: Option<(u32, u32)>,
    samples: VecDeque<(Instant, f64)>,
}

impl Meter {
    fn new(stage: Stage, now: Instant) -> Self {
        Self {
            frame_samples: VecDeque::from([(now, 0)]),
            encoder: None,
            activity: None,
            stage,
            frames: None,
            samples: VecDeque::from([(now, 0.)]),
        }
    }

    fn observe(&mut self, now: Instant, fraction: f64) {
        if !fraction.is_finite() {
            return;
        }
        let fraction = fraction.clamp(0., 1.);
        if fraction <= self.samples.back().unwrap().1 {
            return;
        }
        self.samples.push_back((now, fraction));
        while self.samples.len() > 2 && now.duration_since(self.samples[1].0).as_secs() >= 20 {
            self.samples.pop_front();
        }
    }

    fn view(&self, now: Instant, stopping: bool) -> Snapshot {
        let (start, base) = self.samples[0];
        let (last, fraction) = *self.samples.back().unwrap();
        let elapsed = last.duration_since(start).as_secs_f64();
        let idle = now
            .duration_since(self.activity.unwrap_or(last).max(last))
            .as_secs();
        let stall_after = if self.samples.len() > 1 {
            (4. * elapsed / (self.samples.len() - 1) as f64).ceil().max(20.) as u64
        } else {
            20
        };
        let stalled = (idle >= stall_after && !stopping).then_some(idle);
        let remaining = if (self.samples.len() >= 3 || base > 0.)
            && elapsed >= 1.0
            && stalled.is_none()
            && !stopping
            && fraction < 1.
            && fraction > base
        {
            Some(((1. - fraction) * elapsed / (fraction - base)).ceil().max(1.) as u64)
        } else {
            None
        };
        let (f_start, first) = self.frame_samples[0];
        let (f_end, frame_count) = *self.frame_samples.back().unwrap();
        let delta = f_end.duration_since(f_start).as_secs_f64();
        let fps = if delta >= 0.25 && frame_count > first && stalled.is_none() && !stopping {
            Some((frame_count - first) as f64 / delta)
        } else if let Some((_, total)) = self
            .frames
            .filter(|_| elapsed >= 0.25 && stalled.is_none() && !stopping)
        {
            Some((fraction - base) * f64::from(total) / elapsed)
        } else {
            None
        };
        Snapshot {
            fps,
            frame_count,
            fragment: None,
            encoder: self.encoder,
            stage: self.stage,
            frames: self.frames,
            fraction,
            remaining,
            stalled,
            stopping,
        }
    }
}

pub struct Progress {
    meter: Mutex<Meter>,
    fragment: Mutex<Option<Fragment>>,
    gpu: AtomicBool,
    saved: AtomicU64,
    last_encoder: Mutex<Option<&'static str>>,
    pub stop: Arc<AtomicBool>,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            saved: AtomicU64::new(0),
            gpu: AtomicBool::new(true),
            fragment: Mutex::new(None),
            last_encoder: Mutex::new(None),
            meter: Mutex::new(Meter::new(Stage::Prepare, Instant::now())),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Progress {
    pub fn snapshot(&self) -> Snapshot {
        let mut view = self.meter.lock().unwrap().view(Instant::now(), self.cancelled());
        view.fragment = self.fragment();
        view.encoder = view.encoder.or_else(|| *self.last_encoder.lock().unwrap());
        view
    }

    pub(crate) fn saved_through(&self, n: u64) {
        self.saved.store(n, Ordering::Release);
    }
    pub(crate) fn saved_frames(&self) -> u64 {
        self.saved.load(Ordering::Acquire)
    }
    pub(crate) fn allow_gpu(&self, enabled: bool) {
        self.gpu.store(enabled, Ordering::Relaxed);
    }
    pub(crate) fn gpu_allowed(&self) -> bool {
        self.gpu.load(Ordering::Relaxed)
    }

    pub(crate) fn fragment(&self) -> Option<Fragment> {
        *self.fragment.lock().unwrap()
    }

    pub(crate) fn set_fragment(&self, piece: Option<Fragment>) {
        *self.fragment.lock().unwrap() = piece;
    }

    fn observe_frame(&self, frame: u64) {
        let now = Instant::now();
        let mut m = self.meter.lock().unwrap();
        if frame <= m.frame_samples.back().unwrap().1 {
            return;
        }
        m.frame_samples.push_back((now, frame));
        while m.frame_samples.len() > 2 && now.duration_since(m.frame_samples[1].0).as_secs() >= 5 {
            m.frame_samples.pop_front();
        }
    }

    pub fn can_retry_startup(&self) -> bool {
        self.can_retry_before_output(15)
    }

    /// The caller must establish that an actual hardware encoder failed to
    /// start. Slow startup alone is not evidence that CPU fallback is safe.
    pub(crate) fn can_retry_hardware_init(&self) -> bool {
        self.can_retry_before_output(75)
    }

    fn can_retry_before_output(&self, seconds: u64) -> bool {
        let m = self.meter.lock().unwrap();
        !self.cancelled()
            && m.stage == Stage::Encode
            && m.activity.is_none()
            && m.samples.back().unwrap().1 == 0.
            && m.samples[0].0.elapsed() < Duration::from_secs(seconds)
    }

    pub fn cancel(&self) {
        // После проверки и начала публикации готового файла отменять поздно.
        let meter = self.meter.lock().unwrap();
        if meter.stage != Stage::Publish {
            self.stop.store(true, Ordering::Release);
        }
    }

    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.cancelled() {
            Err("остановлено".into())
        } else {
            Ok(())
        }
    }

    pub fn begin(&self, stage: Stage) {
        crate::diagnostics::record(format_args!("Экспорт | {}", stage.title()));
        *self.meter.lock().unwrap() = Meter::new(stage, Instant::now());
    }

    pub fn fraction(&self, part: f64) {
        self.meter.lock().unwrap().observe(Instant::now(), part);
    }

    pub fn frames(&self, done: u32, total: u32) {
        if total == 0 {
            return;
        }
        let mut m = self.meter.lock().unwrap();
        if m.frames.is_some_and(|(n, _)| done <= n) {
            return;
        }
        m.frames = Some((done.min(total), total));
        m.observe(Instant::now(), f64::from(done) / f64::from(total));
    }

    pub fn ffmpeg<S: AsRef<std::ffi::OsStr>>(
        &self,
        stage: Stage,
        seconds: f64,
        args: &[S],
    ) -> std::process::Output {
        self.ffmpeg_with(None, stage, seconds, args)
    }

    pub fn ffmpeg_with<S: AsRef<std::ffi::OsStr>>(
        &self,
        exe: Option<&std::path::Path>,
        stage: Stage,
        seconds: f64,
        args: &[S],
    ) -> std::process::Output {
        self.begin(stage);
        let codec = args
            .windows(2)
            .find(|a| a[0].as_ref() == "-c:v")
            .and_then(|a| a[1].as_ref().to_str())
            .filter(|s| {
                matches!(
                    *s,
                    "libx264" | "h264_nvenc" | "h264_amf" | "h264_qsv" | "h264_mf" | "copy"
                )
            })
            .unwrap_or("auto");
        if stage == Stage::Encode {
            let label = match codec {
                "h264_nvenc" => Some("NVIDIA NVENC"),
                "h264_amf" => Some("AMD AMF"),
                "h264_qsv" => Some("Intel QSV"),
                "h264_mf" => Some("Media Foundation"),
                "libx264" => Some("CPU"),
                _ => None,
            };
            self.meter.lock().unwrap().encoder = label;
            *self.last_encoder.lock().unwrap() = label;
        }
        let opencl = args.iter().any(|a| a.as_ref() == "-init_hw_device");
        crate::diagnostics::record(format_args!(
            "FFmpeg | {codec} OpenCL={opencl} длина={seconds:.2}с"
        ));
        let mut last = Instant::now();
        let result = crate::ff::run_with_frames(
            exe,
            args,
            &self.stop,
            seconds,
            &mut |part| {
                let now = Instant::now();
                let mut m = self.meter.lock().unwrap();
                if stage == Stage::Encode {
                    m.activity = Some(now);
                }
                m.observe(now, part);
                drop(m);
                if last.elapsed() >= Duration::from_secs(10) {
                    crate::diagnostics::record(format_args!("FFmpeg | {codec} {:.0}%", part * 100.));
                    last = Instant::now();
                }
            },
            &mut |frame| self.observe_frame(frame),
        );
        crate::diagnostics::record(format_args!(
            "FFmpeg | {codec} завершён код={:?}",
            result.status.code()
        ));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_are_only_allowed_before_encoding_activity() {
        let p = Progress::default();
        p.begin(Stage::Encode);
        assert!(p.can_retry_startup());
        p.meter.lock().unwrap().activity = Some(Instant::now()); // Even without positive time.
        assert!(!p.can_retry_startup());
        p.begin(Stage::Encode);
        p.fraction(0.99);
        assert!(!p.can_retry_startup());
        p.begin(Stage::Encode);
        p.cancel();
        assert!(!p.can_retry_startup());
    }

    #[test]
    fn known_hardware_init_error_can_retry_after_slow_start_but_never_after_output() {
        let p = Progress::default();
        p.begin(Stage::Encode);
        p.meter.lock().unwrap().samples[0].0 -= Duration::from_secs(20);
        assert!(!p.can_retry_startup());
        assert!(p.can_retry_hardware_init());
        p.meter.lock().unwrap().activity = Some(Instant::now());
        assert!(!p.can_retry_hardware_init());
        p.begin(Stage::Encode);
        p.meter.lock().unwrap().samples[0].0 -= Duration::from_secs(80);
        assert!(!p.can_retry_hardware_init());
        p.cancel();
        assert!(!p.can_retry_hardware_init());
    }

    #[test]
    fn ongoing_activity_at_99_percent_is_not_a_stall() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut m = Meter::new(Stage::Encode, start);
        m.observe(at(1), 0.99);
        m.activity = Some(at(29));
        assert_eq!(m.view(at(30), false).stalled, None);
        assert_eq!(m.view(at(59), false).stalled, Some(30));
    }

    #[test]
    fn only_observed_progress_changes_remaining_time() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut m = Meter::new(Stage::Enhance, t);
        assert!(m.view(at(1), false).remaining.is_none());
        m.observe(at(2), 0.125);
        m.observe(at(4), 0.25);
        assert_eq!(m.view(at(4), false).remaining, Some(12));
        m.observe(at(9), 0.25);
        m.observe(at(10), 0.22);
        assert_eq!(m.view(at(10), false).remaining, Some(12));
        assert_eq!(m.view(at(25), false).stalled, Some(21));
        assert_eq!(m.view(at(25), false).remaining, None);
        m.observe(at(26), 0.5);
        assert_eq!(m.view(at(26), false).remaining, Some(44));
        assert!(m.view(at(26), false).stalled.is_none());
    }

    #[test]
    fn separate_exports_have_independent_progress_and_stop_flags() {
        let p = Progress::default();
        p.begin(Stage::Enhance);
        p.frames(15, 60);
        let snap = p.snapshot();
        assert_eq!((snap.frames, snap.fraction), (Some((15, 60)), 0.25));
        p.cancel();
        assert!(p.check().is_err());
        p.begin(Stage::Encode);
        assert!(p.cancelled());
        let next = Progress::default();
        assert!(!next.cancelled());
        assert_eq!(next.snapshot().fraction, 0.);
        next.begin(Stage::Verify);
        next.cancel();
        assert!(next.cancelled());
        let published = Progress::default();
        published.begin(Stage::Publish);
        published.cancel();
        assert!(!published.cancelled());
    }
}
