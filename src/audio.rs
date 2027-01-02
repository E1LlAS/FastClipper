//! Звук при просмотре клипа. ffmpeg отдаёт несжатый звук, играет его сама программа,
//! поэтому точно известно, какое место ролика сейчас слышно: по этим часам идёт картинка.
use crate::ff;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::collections::VecDeque;
use std::io::Read;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Что известно о звуке в эту минуту.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pos {
    /// Устройство ещё открывается или ждёт первый кадр картинки.
    Waiting,
    /// Слышно это место, в секундах от начала воспроизведения.
    At(f64),
    /// Звук доиграл до конца на этой секунде.
    Done(f64),
    /// В клипе нет звуковой дорожки.
    NoTrack,
    /// Не открылось устройство вывода звука.
    NoDevice,
}

struct Shared {
    /// Стерео: левый и правый отсчёты по очереди.
    buf: Mutex<VecDeque<f32>>,
    /// Сколько стереоотсчётов уже отдано устройству до последнего вызова.
    before: AtomicU64,
    /// Сколько отдано в последнем вызове.
    chunk: AtomicU64,
    /// Когда был последний вызов, в наносекундах от base.
    at_ns: AtomicU64,
    latency_us: AtomicU64,
    rate: AtomicU32,
    gate: AtomicBool,
    stop: AtomicBool,
    eof: AtomicBool,
    no_track: AtomicBool,
    no_device: AtomicBool,
    child: Mutex<Option<Child>>,
    base: Instant,
    preview_poll_ms: Option<AtomicU64>,
}

impl Shared {
    fn stop(&self) {
        if self.preview_poll_ms.is_some() {
            self.gate.store(false, Ordering::SeqCst);
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn running(&self) -> bool {
        if self.stop.load(Ordering::SeqCst) { return false; }
        // A minimized native window may stop receiving UI frames altogether.
        // Only the hover loop depends on a visible player polling its clock.
        // Allow slow frames, including a synchronous screenshot readback.
        if let Some(last) = &self.preview_poll_ms
            && self.base.elapsed().as_millis() as u64 > last.load(Ordering::Relaxed) + 2_000
        {
            self.stop();
            return false;
        }
        true
    }
}

pub struct Audio {
    sh: Arc<Shared>,
}

enum Repeat {
    Once,
    File,
    Preview,
    Live(crate::live::replay::Feed),
}

// Keep the samples for exactly one video loop. Trim the leading part only
// after looping, so unmuting mid-frame does not shorten subsequent passes.
fn preview_filter(duration: f64, phase: f64) -> String {
    let samples = (duration * 48_000.).round().max(1.) as u32;
    let start = (phase * 48_000.).round() as u32 % samples;
    // Keep an intentionally late audio track late, including on each repeat.
    format!("aresample=48000:first_pts=0,aformat=channel_layouts=stereo,apad=whole_len={samples},atrim=end_sample={samples},aloop=loop=-1:size={samples},atrim=start_sample={start},asetpts=N/SR/TB")
}

#[test]
#[ignore = "requires FFmpeg, no playback device"]
fn preview_audio_starts_at_the_visible_frame_and_repeats_the_entire_window() {
    let decode = |phase, delay: &str| {
        let out = ff::run(&["-f", "lavfi", "-i", "sine=frequency=431:sample_rate=48000:duration=0.25",
            "-af", &format!("{delay}{}", preview_filter(0.5, phase)), "-t", "1", "-f", "f32le", "-"]);
        assert!(out.status.success());
        out.stdout
    };
    let period = 24_000 * 2 * 4;
    let pcm = decode(0., "");
    assert_eq!(pcm.len(), 2 * period);
    assert!(pcm[..period / 2].iter().any(|b| *b != 0));
    assert!(pcm[period / 2..period].iter().all(|b| *b == 0));
    assert!(pcm[..period] == pcm[period..]);
    let shifted = decode(0.125, "");
    assert!(shifted[..period] == pcm[period / 4..period + period / 4]);
    assert!(shifted[..period] == shifted[period..]);
    let late = decode(0., "asetpts=PTS+6000,");
    assert!(late[..period / 4].iter().all(|b| *b == 0));
    assert!(late[period / 4..3 * period / 4] == pcm[..period / 2]);
}

impl Audio {
    pub(crate) fn live(feed: crate::live::replay::Feed, volume: Arc<AtomicU32>) -> Self {
        Self::start_with(None, 0., 0., volume, Repeat::Live(feed), 1., None, None)
    }

    pub fn edited(path: &str, from: f64, dur: f64, volume: Arc<AtomicU32>, speed: f64, filter: Option<String>, track: Option<usize>) -> Self {
        Self::start_with(Some(path), from, dur, volume, Repeat::Once, speed, filter, track)
    }

    pub(crate) fn preview(path: &str, from: f64, dur: f64, phase: f64, volume: Arc<AtomicU32>) -> Self {
        let filter = preview_filter(dur, phase);
        let a = Self::start_with(Some(path), from, dur, volume, Repeat::Preview, 1., Some(filter), None);
        a.open_gate();
        a
    }

    /// Аудио под клипом: звучит сразу, не дожидаясь картинки; looped — по кругу, если короче клипа.
    pub fn start_under(path: &str, from: f64, dur: f64, volume: Arc<AtomicU32>, looped: bool, speed: f64) -> Self {
        let repeat = if looped { Repeat::File } else { Repeat::Once };
        let a = Self::start_with(Some(path), from, dur, volume, repeat, speed, None, None);
        a.open_gate();
        a
    }

    /// Короткий синтезированный звук тем же фильтром, что используется для клипа.
    pub(crate) fn signal(dur: f64, filter: String) -> Self {
        let a = Self::start_with(None, 0.0, dur, Arc::new(AtomicU32::new(1f32.to_bits())), Repeat::Once, 1.0, Some(filter), None);
        a.open_gate();
        a
    }

    #[allow(clippy::too_many_arguments)]
    fn start_with(path: Option<&str>, from: f64, dur: f64, volume: Arc<AtomicU32>, repeat: Repeat, speed: f64, filter: Option<String>, track: Option<usize>) -> Self {
        let sh = Arc::new(Shared {
            buf: Mutex::new(VecDeque::new()),
            before: AtomicU64::new(0),
            chunk: AtomicU64::new(0),
            at_ns: AtomicU64::new(0),
            latency_us: AtomicU64::new(0),
            rate: AtomicU32::new(48000),
            gate: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            eof: AtomicBool::new(false),
            no_track: AtomicBool::new(false),
            no_device: AtomicBool::new(false),
            child: Mutex::new(None),
            base: Instant::now(),
            preview_poll_ms: matches!(repeat, Repeat::Preview).then(AtomicU64::default),
        });
        let (s2, path) = (sh.clone(), path.map(str::to_owned));
        std::thread::spawn(move || run(s2, path, from, dur, volume, repeat, speed, filter, track));
        Self { sh }
    }

    /// Разрешает звуку идти: картинка готова.
    pub fn open_gate(&self) {
        self.sh.gate.store(true, Ordering::SeqCst);
    }

    pub fn gate_open(&self) -> bool {
        self.sh.gate.load(Ordering::SeqCst)
    }

    pub fn pos(&self) -> Pos {
        let sh = &self.sh;
        if let Some(last) = &sh.preview_poll_ms {
            last.store(sh.base.elapsed().as_millis() as u64, Ordering::Relaxed);
        }
        if sh.no_device.load(Ordering::SeqCst) {
            return Pos::NoDevice;
        }
        if sh.no_track.load(Ordering::SeqCst) {
            return Pos::NoTrack;
        }
        let rate = sh.rate.load(Ordering::SeqCst).max(1) as f64;
        let before = sh.before.load(Ordering::SeqCst) as f64;
        let chunk = sh.chunk.load(Ordering::SeqCst) as f64;
        let given = before + chunk;
        if given <= 0.0 {
            return Pos::Waiting;
        }
        // последний кусок устройство начнёт играть через задержку вывода: между вызовами время идёт по обычным часам
        let since = sh.base.elapsed().as_nanos() as f64 / 1e9 - sh.at_ns.load(Ordering::SeqCst) as f64 / 1e9;
        let latency = sh.latency_us.load(Ordering::SeqCst) as f64 / 1e6;
        let heard = (before / rate + since - latency).clamp(0.0, given / rate);
        if sh.eof.load(Ordering::SeqCst) && sh.buf.lock().unwrap().is_empty() && heard >= given / rate - 0.005 {
            return Pos::Done(given / rate);
        }
        Pos::At(heard)
    }

    pub fn stop(&self) {
        self.sh.stop();
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, sh: Arc<Shared>, volume: Arc<AtomicU32>) -> Option<cpal::Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let ch = cfg.channels.max(1) as usize;
    let silence = T::from_sample(0.0f32);
    let device_state = sh.clone();
    let cb = move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
        let ts = info.timestamp();
        if let Some(d) = ts.playback.duration_since(&ts.callback) {
            sh.latency_us.store(d.as_micros().min(500_000) as u64, Ordering::SeqCst);
        }
        let vol = f32::from_bits(volume.load(Ordering::Relaxed));
        let frames = data.len() / ch;
        let mut done = 0usize;
        if sh.gate.load(Ordering::SeqCst) {
            let mut b = sh.buf.lock().unwrap();
            while done < frames && b.len() >= 2 {
                let l = (b.pop_front().unwrap_or(0.0) * vol).clamp(-1.0, 1.0);
                let r = (b.pop_front().unwrap_or(0.0) * vol).clamp(-1.0, 1.0);
                let o = done * ch;
                if ch == 1 {
                    data[o] = T::from_sample((l + r) * 0.5);
                } else {
                    data[o] = T::from_sample(l);
                    data[o + 1] = T::from_sample(r);
                    for x in &mut data[o + 2..o + ch] {
                        *x = silence;
                    }
                }
                done += 1;
            }
        }
        for x in &mut data[done * ch..] {
            *x = silence;
        }
        if done > 0 {
            let prev = sh.before.load(Ordering::SeqCst) + sh.chunk.load(Ordering::SeqCst);
            sh.before.store(prev, Ordering::SeqCst);
            sh.chunk.store(done as u64, Ordering::SeqCst);
            sh.at_ns.store(sh.base.elapsed().as_nanos() as u64, Ordering::SeqCst);
        }
    };
    dev.build_output_stream(cfg, cb, move |_| {
        device_state.no_device.store(true, Ordering::SeqCst);
    }, None).ok()
}

#[allow(clippy::too_many_arguments)]
fn run(sh: Arc<Shared>, path: Option<String>, from: f64, dur: f64, volume: Arc<AtomicU32>, repeat: Repeat, speed: f64, filter: Option<String>, track: Option<usize>) {
    if sh.stop.load(Ordering::SeqCst) { return; }
    let no_device = |sh: &Shared| sh.no_device.store(true, Ordering::SeqCst);
    let Some(dev) = cpal::default_host().default_output_device() else { return no_device(&sh) };
    let Ok(sup) = dev.default_output_config() else { return no_device(&sh) };
    let fmt = sup.sample_format();
    let cfg: cpal::StreamConfig = sup.into();
    let rate = cfg.sample_rate.0.max(8000);
    sh.rate.store(rate, Ordering::SeqCst);
    let stream = match fmt {
        cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg, sh.clone(), volume),
        cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg, sh.clone(), volume),
        cpal::SampleFormat::U16 => build::<u16>(&dev, &cfg, sh.clone(), volume),
        cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg, sh.clone(), volume),
        _ => None,
    };
    let Some(stream) = stream else { return no_device(&sh) };
    if stream.play().is_err() {
        return no_device(&sh);
    }
    let mut args: Vec<std::ffi::OsString> = match repeat {
        Repeat::Once | Repeat::Live(_) => vec![],
        Repeat::File => vec!["-stream_loop".into(), "-1".into()],
        Repeat::Preview => vec!["-protocol_whitelist".into(), "file".into()],
    };
    if let Some(path) = path {
        if from > 0.0000005 { args.extend([std::ffi::OsString::from("-ss"), format!("{from:.6}").into()]); }
        args.extend([std::ffi::OsString::from("-t"), format!("{:.6}", dur.max(0.1)).into(), "-i".into(), path.into()]);
        if let Some(n) = track { args.extend([std::ffi::OsString::from("-map"), format!("0:a:{n}").into()]); }
    } else if !matches!(repeat, Repeat::Live(_)) {
        args.extend(["-f", "lavfi", "-i", &format!("anullsrc=r={rate}:cl=stereo:d={dur:.6}")].map(std::ffi::OsString::from));
    }
    let mut af: Vec<String> = filter.into_iter().collect();
    if (speed - 1.0).abs() > 0.001 { af.push(ff::tempo_filter(speed)); }
    let filter = if af.is_empty() {
        None
    } else {
        match crate::censor::PreviewFilter::new(af.join(",")) {
            Ok(filter) => Some(filter),
            Err(_) => return sh.no_track.store(true, Ordering::SeqCst),
        }
    };
    if let Some(filter) = &filter {
        args.extend(filter.args().map(std::ffi::OsStr::to_os_string));
    }
    args.extend(["-vn", "-ac", "2", "-ar", &rate.to_string(), "-f", "f32le", "-"].map(std::ffi::OsString::from));

    if !sh.running() { return; }
    let child = match repeat {
        Repeat::Live(feed) => feed.spawn_audio(rate),
        _ => ff::spawn(&args, true),
    };
    let Ok(mut child) = child else { return sh.no_track.store(true, Ordering::SeqCst) };
    let stdout = child.stdout.take();
    let mut current = sh.child.lock().unwrap();
    let mut so = match stdout {
        Some(so) if !sh.stop.load(Ordering::SeqCst) => so,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return sh.no_track.store(true, Ordering::SeqCst);
        }
    };
    *current = Some(child);
    drop(current);
    // держим в запасе не больше 0,6 с звука: остальное ffmpeg отдаст, когда понадобится
    let cap = rate as usize * 2 * 6 / 10;
    let mut raw = vec![0u8; 16384];
    let mut carry: Vec<u8> = Vec::with_capacity(32768);
    let mut total = 0usize;
    while sh.running() {
        if sh.buf.lock().unwrap().len() > cap {
            std::thread::sleep(Duration::from_millis(6));
            continue;
        }
        match so.read(&mut raw) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                carry.extend_from_slice(&raw[..n]);
                let k = carry.len() / 4 * 4;
                let mut b = sh.buf.lock().unwrap();
                for q in carry[..k].chunks_exact(4) {
                    b.push_back(f32::from_le_bytes([q[0], q[1], q[2], q[3]]));
                }
                total += k / 4;
                drop(b);
                carry.drain(..k);
            }
        }
    }
    if total == 0 && !sh.stop.load(Ordering::SeqCst) {
        sh.no_track.store(true, Ordering::SeqCst);
    }
    sh.eof.store(true, Ordering::SeqCst);
    // поток звука живёт, пока его не остановят: иначе хвост из запаса не доиграет
    while sh.running() {
        std::thread::sleep(Duration::from_millis(15));
    }
    drop(stream);
}
