//! Один индикатор на экспорт. Фазы не делят фиктивные проценты между собой.
//! Время пересчитываем только при поступлении новой порции выполненной работы.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage { Prepare, Download, Unpack, Extract, Enhance, Assemble, Encode, Verify, Publish }

impl Stage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Prepare => "Готовлю клип",
            Self::Download => "Скачиваю нейросеть",
            Self::Unpack => "Распаковываю нейросеть",
            Self::Extract => "Извлекаю кадры",
            Self::Enhance => "Улучшаю кадры",
            Self::Assemble => "Собираю кадры",
            Self::Encode => "Сохраняю видео",
            Self::Verify => "Проверяю файл",
            Self::Publish => "Записываю файл",
        }
    }
}

pub struct Snapshot {
    pub stage: Stage,
    pub frames: Option<(u32,u32)>,
    pub fraction: f64,
    pub remaining: Option<u64>,
    pub stalled: Option<u64>,
    pub stopping: bool,
}

struct Meter {
    stage: Stage,
    frames: Option<(u32,u32)>,
    samples: VecDeque<(Instant,f64)>,
}

impl Meter {
    fn new(stage:Stage, now:Instant) -> Self {
        Self { stage, frames:None, samples:VecDeque::from([(now,0.)]) }
    }

    fn observe(&mut self, now:Instant, fraction:f64) {
        if !fraction.is_finite() { return; }
        let fraction = fraction.clamp(0.,1.);
        if fraction <= self.samples.back().unwrap().1 { return; }
        self.samples.push_back((now,fraction));
        while self.samples.len() > 2 && now.duration_since(self.samples[1].0).as_secs() >= 20 {
            self.samples.pop_front();
        }
    }

    fn view(&self, now:Instant, stopping:bool) -> Snapshot {
        let (start,base) = self.samples[0];
        let (last,fraction) = *self.samples.back().unwrap();
        let elapsed = last.duration_since(start).as_secs_f64();
        let idle = now.duration_since(last).as_secs();
        let stall_after = if self.samples.len() > 1 {
            (4.*elapsed/(self.samples.len()-1) as f64).ceil().max(20.) as u64
        } else { 20 };
        let stalled = (idle >= stall_after && !stopping).then_some(idle);
        let remaining = if (self.samples.len() >= 3 || base > 0.) && elapsed >= 1.0 && stalled.is_none()
            && !stopping && fraction < 1. && fraction > base {
            Some(((1.-fraction)*elapsed/(fraction-base)).ceil().max(1.) as u64)
        } else { None };
        Snapshot {stage:self.stage, frames:self.frames, fraction, remaining, stalled, stopping}
    }
}

pub struct Progress {
    meter:Mutex<Meter>,
    pub stop:Arc<AtomicBool>,
}

impl Default for Progress {
    fn default() -> Self {
        Self { meter:Mutex::new(Meter::new(Stage::Prepare,Instant::now())), stop:Arc::new(AtomicBool::new(false)) }
    }
}

impl Progress {
    pub fn snapshot(&self) -> Snapshot {
        self.meter.lock().unwrap().view(Instant::now(),self.cancelled())
    }

    pub fn cancel(&self) {
        // После проверки и начала публикации готового файла отменять поздно.
        let meter = self.meter.lock().unwrap();
        if meter.stage != Stage::Publish {
            self.stop.store(true,Ordering::Release);
        }
    }

    pub fn cancelled(&self) -> bool { self.stop.load(Ordering::Acquire) }

    pub fn check(&self) -> Result<(),String> {
        if self.cancelled() { Err("остановлено".into()) } else { Ok(()) }
    }

    pub fn begin(&self, stage:Stage) {
        crate::diagnostics::record(format_args!("Экспорт | {}",stage.title()));
        *self.meter.lock().unwrap() = Meter::new(stage,Instant::now());
    }

    pub fn fraction(&self, part:f64) {
        self.meter.lock().unwrap().observe(Instant::now(),part);
    }

    pub fn frames(&self, done:u32, total:u32) {
        if total == 0 { return; }
        let mut m = self.meter.lock().unwrap();
        if m.frames.is_some_and(|(n,_)| done <= n) { return; }
        m.frames = Some((done.min(total),total));
        m.observe(Instant::now(), f64::from(done)/f64::from(total));
    }

    pub fn ffmpeg<S:AsRef<std::ffi::OsStr>>(&self, stage:Stage, seconds:f64, args:&[S]) -> std::process::Output {
        self.begin(stage);
        let codec = args.windows(2).find(|a| a[0].as_ref()=="-c:v")
            .and_then(|a| a[1].as_ref().to_str())
            .filter(|s| matches!(*s,"libx264"|"h264_nvenc"|"h264_amf"|"h264_qsv"|"h264_mf"|"copy")).unwrap_or("auto");
        let opencl=args.iter().any(|a| a.as_ref()=="-init_hw_device");
        crate::diagnostics::record(format_args!("FFmpeg | {codec} OpenCL={opencl} длина={seconds:.2}с"));
        let mut last=Instant::now();
        let result=crate::ff::run_monitored(args,&self.stop,Duration::MAX,Some((seconds,&mut |part|{
            self.fraction(part);
            if last.elapsed()>=Duration::from_secs(10) {
                crate::diagnostics::record(format_args!("FFmpeg | {codec} {:.0}%",part*100.));
                last=Instant::now();
            }
        })));
        crate::diagnostics::record(format_args!("FFmpeg | {codec} завершён код={:?}",result.status.code()));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_observed_progress_changes_remaining_time() {
        let t=Instant::now();
        let at=|s| t+Duration::from_secs(s);
        let mut m=Meter::new(Stage::Enhance,t);
        assert!(m.view(at(1),false).remaining.is_none());
        m.observe(at(2),0.125);
        m.observe(at(4),0.25);
        assert_eq!(m.view(at(4),false).remaining,Some(12));
        m.observe(at(9),0.25);
        m.observe(at(10),0.22);
        assert_eq!(m.view(at(10),false).remaining,Some(12));
        assert_eq!(m.view(at(25),false).stalled,Some(21));
        assert_eq!(m.view(at(25),false).remaining,None);
        m.observe(at(26),0.5);
        assert_eq!(m.view(at(26),false).remaining,Some(44));
        assert!(m.view(at(26),false).stalled.is_none());
    }

    #[test]
    fn separate_exports_have_independent_progress_and_stop_flags() {
        let p=Progress::default();
        p.begin(Stage::Enhance);
        p.frames(15,60);
        let snap=p.snapshot();
        assert_eq!((snap.frames,snap.fraction),(Some((15,60)),0.25));
        p.cancel();
        assert!(p.check().is_err());
        p.begin(Stage::Encode);
        assert!(p.cancelled());
        let next=Progress::default();
        assert!(!next.cancelled());
        assert_eq!(next.snapshot().fraction,0.);
        next.begin(Stage::Verify);
        next.cancel();
        assert!(next.cancelled());
        let published=Progress::default();
        published.begin(Stage::Publish);
        published.cancel();
        assert!(!published.cancelled());
    }
}
