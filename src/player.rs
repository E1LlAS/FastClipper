//! Просмотр клипа в редакторе: кадры читает ffmpeg в отдельном потоке, звук играет сама программа.
//! Часы ролика идут по звуку, картинка подстраивается под них, поэтому звук не отстаёт и не убегает.
use crate::audio::{Audio, Pos};
use crate::ff;
use crossbeam_channel::{bounded, Receiver};
use std::io::Read;
use std::process::Child;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const FPS: f64 = 30.0;
pub const DEC_W: u32 = 960;
/// Сколько ждём звук, прежде чем пустить картинку по обычным часам.
const AUDIO_WAIT: f64 = 2.0;

pub struct Frame {
    pub generation: u64,
    pub pos: f64,
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

/// По каким часам идёт ролик.
#[derive(Clone, Copy)]
enum Clock {
    /// Звук ещё не пошёл: стоим на первом кадре.
    Pending(Instant),
    /// Идём по звуку.
    Audio,
    /// Звука нет или он кончился: обычные часы от места base.
    Wall(Instant, f64),
}

pub struct Player {
    pub path: String,
    pub size: (u32, u32),
    pub playing: bool,
    pub play_error: Option<String>,
    pub pos: f64,
    speed: f64,
    pub audio_track: Option<usize>,
    sound_edits: Vec<crate::edit::Range>,
    range_start: f64,
    generation: Arc<AtomicU64>,
    rx: Option<Receiver<Option<Frame>>>,
    proc: Arc<Mutex<Option<Child>>>,
    audio: Option<Audio>,
    /// Запасной звук через ffplay, если своё устройство не открылось.
    spare: Option<(Child, Option<crate::censor::PreviewFilter>)>,
    volume: Arc<AtomicU32>,
    clock: Clock,
    start: f64,
    end: f64,
    pending: Option<Frame>,
    pub ended: bool,
    still: Option<crossbeam_channel::Sender<StillRequest>>,
}

struct StillRequest {
    path: String,
    pos: f64,
    size: (usize, usize),
    generation: u64,
    reply: crossbeam_channel::Sender<Option<Frame>>,
}

#[derive(Clone, Copy, PartialEq)]
enum SeekMode { Exact, Tail, LastKeyframe }

/// В конце файла -ss может оказаться за последним кадром. Читаем хвост,
/// а если частота кадров очень низкая — от предыдущего ключевого кадра.
fn decode_still(req: &StillRequest, generation: &AtomicU64, mode: SeekMode, started: Instant) -> Option<Vec<u8>> {
    let (w,h) = req.size;
    let tail = mode != SeekMode::Exact;
    let at = if tail { (req.pos - 0.5).max(0.0) } else { req.pos };
    let time = format!("{at:.6}");
    let scale = format!("scale={w}:{h}");
    let mut args = vec!["-ss", time.as_str(), "-threads", "2"];
    if mode == SeekMode::LastKeyframe { args.push("-noaccurate_seek"); }
    args.extend(["-i", req.path.as_str(), "-an", "-vf", scale.as_str()]);
    if tail {
        args.extend(["-fps_mode", "passthrough"]);
    } else {
        args.extend(["-frames:v", "1"]);
    }
    args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
    let mut child = ff::spawn(&args, true).ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut frame = vec![0; w*h*3];
        stdout.read_exact(&mut frame).ok()?;
        if tail {
            let mut next = vec![0; frame.len()];
            while stdout.read_exact(&mut next).is_ok() { std::mem::swap(&mut frame,&mut next); }
        }
        Some(frame)
    });
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return reader.join().ok().flatten(),
            Ok(None) if generation.load(Ordering::Acquire) == req.generation
                && started.elapsed().as_secs_f32() < 3.0 => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
}

/// Отпускание мыши или смена клипа отменяет устаревшее декодирование.
fn still_worker(generation: Arc<AtomicU64>) -> crossbeam_channel::Sender<StillRequest> {
    let (tx, rx) = crossbeam_channel::unbounded::<StillRequest>();
    std::thread::spawn(move || {
        while let Ok(mut req) = rx.recv() {
            while let Ok(next) = rx.try_recv() { req = next; }
            let (w,h) = req.size;
            let current = || generation.load(Ordering::Acquire) == req.generation;
            if !current() { continue; }
            // У правой границы точный запрос может не вернуть кадр. Под нагрузкой
            // он не должен расходовать время резервного чтения конца записи.
            // Смена позиции прерывает любую попытку по generation.
            let rgb = [SeekMode::Exact, SeekMode::Tail, SeekMode::LastKeyframe].into_iter()
                .take_while(|mode| current() && (*mode == SeekMode::Exact || req.pos > 0.0))
                .find_map(|mode| decode_still(&req, &generation, mode, Instant::now()));
            if let Some(rgb) = rgb.filter(|_| current()) {
                let _ = req.reply.send(Some(Frame { generation: req.generation, pos: req.pos, w, h, rgb }));
            }
        }
    });
    tx
}

impl Default for Player {
    fn default() -> Self {
        Self {
            path: String::new(),
            size: (1280, 720),
            playing: false, play_error:None,
            pos: 0.0,
            speed: 1.0,
            audio_track: None,
            sound_edits: vec![],
            range_start: 0.0,
            generation: Arc::new(AtomicU64::new(0)),
            rx: None,
            proc: Default::default(),
            audio: None,
            spare: None,
            volume: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            clock: Clock::Wall(Instant::now(), 0.0),
            start: 0.0,
            end: 0.0,
            pending: None,
            ended: false,
            still: None,
        }
    }
}

impl Player {
    pub fn dec_size(&self) -> (usize, usize) {
        let (w, h) = self.size;
        let k = (DEC_W as f64 / w as f64).min(1.0);
        (((w as f64 * k) as usize / 2 * 2).max(2), ((h as f64 * k) as usize / 2 * 2).max(2))
    }

    /// Громкость клипа: 1.0 — как в исходнике. Меняется на ходу.
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 3.0).to_bits(), Ordering::Relaxed);
    }

    pub fn sound_edits(&mut self, start: f64, edits: &[crate::edit::Range]) {
        if self.range_start == start && self.sound_edits == edits { return; }
        self.range_start = start;
        self.sound_edits.clear();
        self.sound_edits.extend_from_slice(edits);
        if self.playing { self.play(self.now_pos(), self.end); }
    }

    pub fn set_speed(&mut self, speed: f64) {
        let speed = crate::edit::bounded_speed(speed);
        if (self.speed - speed).abs() > 0.001 {
            let from = self.now_pos();
            self.speed = speed;
            if self.playing {
                self.play(from, self.end);
            }
        }
    }

    fn kill(&mut self) {
        if let Some(mut c) = self.proc.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.audio = None;
        if let Some((mut a, _filter)) = self.spare.take() {
            let _ = a.kill();
            let _ = a.wait();
        }
    }

    fn spawn(&mut self, start:f64,end:f64)->std::io::Result<()> {
        self.kill();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let (fw, fh) = self.dec_size();
        let mut args: Vec<String> = vec!["-ss".into(), format!("{start:.6}"), "-i".into(), self.path.clone()];
        args.extend(["-t".into(), format!("{:.6}", (end - start).max(0.1))]);
        args.extend(["-an", "-vf"].map(String::from));
        // При 5× выдаём 30 кадров в секунду показа, а не 150 полноразмерных кадров.
        let fps = FPS / self.speed.max(1.0);
        args.push(format!("fps={fps}:round=up,scale={fw}:{fh}"));
        args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"].map(String::from));
        let mut child=ff::spawn(&args,true)?;
        let so = child.stdout.take();
        *self.proc.lock().unwrap() = Some(child);
        let (tx, rx) = bounded::<Option<Frame>>(8);
        self.rx = Some(rx);
        self.pending = None;
        let generations = self.generation.clone();
        std::thread::spawn(move || {
            let Some(mut so) = so else { return };
            let size = fw * fh * 3;
            let mut n = 0u64;
            loop {
                let mut buf = vec![0u8; size];
                if so.read_exact(&mut buf).is_err() || generations.load(Ordering::SeqCst) != generation {
                    break;
                }
                if tx.send(Some(Frame { generation, pos: start + n as f64 / fps, w: fw, h: fh, rgb: buf })).is_err() {
                    return;
                }
                n += 1;
            }
            if generations.load(Ordering::SeqCst) == generation {
                let _ = tx.send(None);
            }
        });
        Ok(())
    }

    pub fn open(&mut self, path: &str, size: (u32, u32)) {
        self.stop();
        self.audio_track = None;
        self.path = path.into();
        self.size = size;
        self.seek(0.0);
    }

    /// Показать один кадр в момент pos и остановиться.
    pub fn seek(&mut self, pos: f64) {
        if self.path.is_empty() {
            return;
        }
        if self.playing || self.rx.is_none() { self.kill(); }
        self.playing = false;
        self.ended = false;
        self.pending = None;
        self.pos = pos.max(0.0);
        let (reply, rx) = bounded(1);
        let request = StillRequest {
            path: self.path.clone(), pos: self.pos, size: self.dec_size(),
            generation: self.generation.fetch_add(1, Ordering::SeqCst)+1, reply,
        };
        self.rx = Some(rx);
        let _ = self.still.get_or_insert_with(|| still_worker(self.generation.clone())).send(request);
    }

    pub fn pending_frame(&self) -> bool {
        !self.playing && self.rx.is_some()
    }

    pub fn play(&mut self, from: f64, to: f64) {
        if self.path.is_empty() {
            return;
        }
        self.pos = from;
        self.stop();
        self.ended = false;
        if let Err(e)=self.spawn(from,to) {
            self.ended=true;
            self.play_error=Some(format!("Не удалось запустить FFmpeg: {e}"));
            return;
        }
        self.play_error=None;
        self.playing=true;
        self.start = from;
        self.end = to;
        // звук готовится сразу, но пойдёт только вместе с первым кадром картинки
        let filter = crate::censor::filter(&self.sound_edits, from - self.range_start, to - from);
        self.audio = Some(Audio::edited(&self.path, from, (to - from).max(0.1), self.volume.clone(), self.speed, filter, self.audio_track));
        self.clock = Clock::Pending(Instant::now());
    }

    /// Если своё устройство звука не открылось, играем через ffplay, как раньше.
    fn play_spare(&mut self) {
        let Some(fp) = ff::ffplay() else { return };
        let vol = (f32::from_bits(self.volume.load(Ordering::Relaxed)) * 100.0).round().clamp(0.0, 100.0);
        let mut c = std::process::Command::new(fp);
        ff::hide(&mut c);
        if let Some(n) = self.audio_track { c.args(["-ast", &format!("a:{n}")]); }
        c.args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-volume", &format!("{vol:.0}"), "-ss", &format!("{:.6}", self.start), "-t", &format!("{:.6}", (self.end - self.start).max(0.1))]);
        let mut af: Vec<_> = crate::censor::filter(&self.sound_edits, 0.0, self.end - self.range_start).into_iter().collect();
        if !af.is_empty() { af.insert(0, format!("asetpts=PTS-{:.6}/TB", self.range_start)); }
        if (self.speed - 1.0).abs() > 0.001 { af.push(ff::tempo_filter(self.speed)); }
        let filter = if af.is_empty() {
            None
        } else {
            let Ok(filter) = crate::censor::PreviewFilter::new(af.join(",")) else { return };
            c.args(filter.args());
            Some(filter)
        };
        c.arg(&self.path);
        self.spare = c.stdin(std::process::Stdio::null()).spawn().ok().map(|child| (child, filter));
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.kill();
        self.rx = None;
    }

    /// Переключает часы, когда звук пошёл, кончился или стало ясно, что его не будет.
    fn tick_clock(&mut self) {
        let pos = self.audio.as_ref().map(|a| a.pos());
        match self.clock {
            Clock::Pending(since) => match pos {
                Some(Pos::At(_)) => self.clock = Clock::Audio,
                Some(Pos::Done(s)) => self.clock = Clock::Wall(Instant::now(), self.start + s * self.speed),
                Some(Pos::NoDevice) => {
                    self.audio = None;
                    self.play_spare();
                    self.clock = Clock::Wall(Instant::now(), self.start);
                }
                Some(Pos::NoTrack) | None => {
                    self.audio = None;
                    self.clock = Clock::Wall(Instant::now(), self.start);
                }
                Some(Pos::Waiting) => {
                    if since.elapsed().as_secs_f64() > AUDIO_WAIT {
                        self.audio = None;
                        self.clock = Clock::Wall(Instant::now(), self.start);
                    }
                }
            },
            Clock::Audio => match pos {
                Some(Pos::At(_)) => {}
                Some(Pos::Done(s)) => self.clock = Clock::Wall(Instant::now(), self.start + s * self.speed),
                _ => self.clock = Clock::Wall(Instant::now(), self.pos),
            },
            Clock::Wall(..) => {}
        }
    }

    fn clock_now(&self) -> f64 {
        match self.clock {
            Clock::Pending(_) => self.start,
            Clock::Wall(t0, base) => base + t0.elapsed().as_secs_f64() * self.speed,
            Clock::Audio => match self.audio.as_ref().map(|a| a.pos()) {
                Some(Pos::At(s)) | Some(Pos::Done(s)) => self.start + s * self.speed,
                _ => self.pos,
            },
        }
    }

    /// Новый кадр для показа, если пора. Вызывается каждый кадр окна.
    pub fn poll(&mut self) -> Option<Frame> {
        if let Some((child, _)) = &mut self.spare
            && matches!(child.try_wait(), Ok(Some(_)))
        {
            self.spare = None;
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let rx = self.rx.clone()?;
        if self.playing {
            self.tick_clock();
        }
        let mut out = None;
        loop {
            let f = match self.pending.take() {
                Some(f) => Some(f),
                None => match rx.try_recv() {
                    Ok(Some(f)) => Some(f),
                    Ok(None) => {
                        self.ended = true;
                        self.playing = false;
                        self.rx = None;
                        self.audio = None;
                        return out;
                    }
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        self.rx = None;
                        None
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => None,
                },
            };
            let Some(f) = f else { break };
            if f.generation != generation {
                continue;
            }
            if !self.playing {
                self.pos = f.pos;
                self.rx = None;
                return Some(f);
            }
            // первый кадр готов: теперь можно пускать звук, они начнут вместе
            if let Some(a) = &self.audio {
                if !a.gate_open() {
                    a.open_gate();
                }
            }
            let now = self.clock_now();
            // пока звук не пошёл, часы стоят на начале: первый кадр показывается сразу, второй ждёт звук
            if f.pos > now + 0.02 {
                self.pending = Some(f);
                break;
            }
            self.pos = f.pos;
            out = Some(f);
        }
        out
    }

    /// По каким часам идёт ролик: для проверки.
    pub fn clock_name(&self) -> &'static str {
        match self.clock {
            Clock::Pending(_) => "ждёт звук",
            Clock::Audio => "по звуку",
            Clock::Wall(..) => "по часам",
        }
    }

    /// Где сейчас воспроизведение: во время игры — по часам, иначе — показанный кадр.
    pub fn now_pos(&self) -> f64 {
        if self.playing { self.clock_now().min(self.pos + 0.25) } else { self.pos }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

const MEDIA_FPS: f64 = 20.0;

pub struct MediaFrame {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
    time: f64,
}

/// Кадры медиа идут по часам редактора. Прозрачность нужна для видео-баннеров.
#[derive(Default)]
pub struct MediaPlayback {
    path: String,
    decoder: Option<&'static str>,
    child: Option<Child>,
    rx: Option<Receiver<MediaFrame>>,
    pending: Option<MediaFrame>,
    last_request: Option<f64>,
    base: f64,
    streaming: bool,
    ready: bool,
    fps: f64,
}

impl MediaPlayback {
    fn stop(&mut self) {
        self.pending = None;
        self.rx = None;
        self.ready = false;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn start(&mut self, aspect: f64, from: f64, playing: bool) {
        self.stop();
        let aspect = aspect.clamp(0.05, 20.0);
        let w = (480.0 * aspect.min(1.0)).round() as usize;
        let h = (480.0 / aspect.max(1.0)).round() as usize;
        self.base = from;
        self.streaming = playing;
        let mut args = vec!["-filter_threads".into(), "1".into(), "-ss".into(), format!("{from:.3}"), "-threads".into(), "2".into()];
        if let Some(decoder) = self.decoder {
            args.extend(["-c:v".into(), decoder.into()]);
        }
        args.extend(["-i".into(), self.path.clone()]);
        let scale = format!("scale={w}:{h}");
        let fps = self.fps;
        let filter = if playing { format!("fps={fps}:round=up,{scale}") } else { scale };
        if !playing {
            args.extend(["-frames:v".into(), "1".into()]);
        }
        args.extend(["-an".into(), "-vf".into(), filter, "-threads".into(), "1".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "-".into()]);
        let Ok(mut child) = ff::spawn(&args, true) else { return };
        let Some(mut stdout) = child.stdout.take() else { return };
        self.child = Some(child);
        let (tx, rx) = bounded(4);
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let mut index = 0u64;
            loop {
                let mut rgba = vec![0; w * h * 4];
                if stdout.read_exact(&mut rgba).is_err() {
                    break;
                }
                let frame = MediaFrame { size: [w, h], rgba, time: from + index as f64 / fps };
                if tx.send(frame).is_err() {
                    break;
                }
                index += 1;
            }
        });
    }

    /// Первый результат сообщает о запуске или перемотке и позволяет перезапустить звук.
    pub fn update(&mut self, path: &str, aspect: f64, at: f64, playing: bool, speed: f64) -> (bool, Option<MediaFrame>) {
        let changed = self.path != path;
        if changed {
            self.path = path.into();
            self.decoder = ff::webm_decoder(path);
        }
        let fps = MEDIA_FPS / speed.max(1.0);
        let jumped = self.last_request.is_none_or(|last| at < last - 0.08 || at > last + 0.35 * speed.max(1.0));
        let restart = changed || self.streaming != playing || jumped || (playing && self.fps != fps) || (!playing && (self.base - at).abs() > 0.07);
        if restart {
            self.fps = fps;
            self.start(aspect, at, playing);
        }
        self.last_request = Some(at);
        let Some(rx) = &self.rx else { return (restart, None) };
        let mut frame = None;
        let mut done = false;
        loop {
            let next = match self.pending.take().map(Ok).unwrap_or_else(|| rx.try_recv()) {
                Ok(frame) => frame,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            };
            if playing && next.time > at + 0.025 {
                self.pending = Some(next);
                break;
            }
            frame = Some(next);
        }
        if done {
            self.stop();
        }
        self.ready |= frame.is_some();
        (restart, frame)
    }

    pub fn waiting(&self) -> bool {
        self.rx.is_some() && !self.ready
    }
}

impl Drop for MediaPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

/// СДВГ-видео в окне «Что получится»: крутится по кругу и идёт по тем же часам, что и клип.
/// Время t — секунды от начала отрезка; в сохранённом клипе футаж тоже начинается с нуля и повторяется
/// (-stream_loop -1), поэтому кадр в окне совпадает с кадром в результате.
pub const STOCK_W: u32 = 480;
#[derive(Default)]
pub struct StockLoop {
    path: String,
    dur: f64,
    h: usize,
    generation: Arc<AtomicU64>,
    rx: Option<Receiver<Option<Frame>>>,
    proc: Arc<Mutex<Option<Child>>>,
    /// Время (от начала отрезка), с которого идёт текущий поток кадров, и идёт ли он в режиме игры.
    base: f64,
    streaming: bool,
    fps: f64,
    shown: f64,
    pending: Option<Frame>,
}

impl StockLoop {
    pub fn reset(&mut self) {
        if !self.path.is_empty() { self.stop(); }
        self.path.clear();
    }

    fn stop(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(mut c) = self.proc.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.rx = None;
        self.pending = None;
        self.streaming = false;
    }

    fn spawn(&mut self, t: f64, single: bool, remaining: f64) {
        self.stop();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let off = if self.dur > 0.5 { t.rem_euclid(self.dur) } else { 0.0 };
        let (fw, fh) = (STOCK_W as usize, self.h);
        let mut args: Vec<String> = vec!["-stream_loop".into(), "-1".into(), "-ss".into(), format!("{off:.3}"), "-t".into(), format!("{:.3}", remaining.max(0.1) + 0.1), "-i".into(), self.path.clone()];
        if single {
            args.extend(["-frames:v".into(), "1".into()]);
        }
        args.extend(["-an", "-vf"].map(String::from));
        let fps = if single { FPS } else { self.fps };
        args.push(format!("fps={fps}:round=up,scale={fw}:{fh}"));
        args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"].map(String::from));
        let Ok(mut child) = ff::spawn(&args, true) else { return };
        let so = child.stdout.take();
        *self.proc.lock().unwrap() = Some(child);
        let (tx, rx) = bounded::<Option<Frame>>(6);
        self.rx = Some(rx);
        self.base = t;
        self.streaming = !single;
        let generations = self.generation.clone();
        std::thread::spawn(move || {
            let Some(mut so) = so else { return };
            let mut n = 0u64;
            loop {
                let mut buf = vec![0u8; fw * fh * 3];
                if so.read_exact(&mut buf).is_err() || generations.load(Ordering::SeqCst) != generation {
                    break;
                }
                if tx.send(Some(Frame { generation, pos: t + n as f64 / fps, w: fw, h: fh, rgb: buf })).is_err() {
                    return;
                }
                n += 1;
            }
        });
    }

    /// Кадр футажа для момента t (секунды от начала отрезка), если он сменился. stock_h — высота кадра при ширине 480.
    pub fn update(&mut self, path: &str, stock_h: u32, t: f64, remaining: f64, playing: bool, speed: f64) -> Option<Frame> {
        if path != self.path {
            self.stop();
            self.path = path.to_string();
            self.dur = ff::media_duration(path);
            self.h = ((stock_h.max(2) / 2) * 2) as usize;
            self.shown = -1.0;
        }
        if !playing && self.streaming { self.stop(); }
        if playing {
            // поток идёт, пока время не прыгнуло (перемотка): тогда запускаем заново с нужного места
            let fps = FPS / speed.max(1.0);
            if !self.streaming || self.fps != fps || t < self.base - 0.05 || t > self.shown.max(self.base) + speed.max(1.0) {
                self.fps = fps;
                self.spawn(t, false, remaining);
            }
        } else if (t - self.shown).abs() > 0.04 && !(self.rx.is_some() && !self.streaming && (self.base - t).abs() < 0.04) {
            self.spawn(t, true, remaining);
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let rx = self.rx.clone()?;
        let mut out = None;
        loop {
            let f = match self.pending.take() {
                Some(f) => Some(f),
                None => match rx.try_recv() {
                    Ok(frame) => frame,
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        self.rx = None;
                        self.shown = self.base;
                        break;
                    }
                },
            };
            let Some(f) = f else { break };
            if f.generation != generation {
                continue;
            }
            if playing && f.pos > t + 0.02 {
                self.pending = Some(f);
                break;
            }
            self.shown = if playing { f.pos } else { t };
            out = Some(f);
            if !playing {
                break;
            }
        }
        out
    }
}

impl StockLoop {
    /// Ждём один кадр после перемотки: окну нужно перерисоваться, чтобы его забрать.
    pub fn waiting(&self) -> bool {
        self.rx.is_some() && !self.streaming && (self.shown - self.base).abs() > 0.001
    }
}

impl Drop for StockLoop {
    fn drop(&mut self) {
        self.stop();
    }
}
