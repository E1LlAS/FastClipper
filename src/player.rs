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
    pub pos: f64,
    generation: Arc<AtomicU64>,
    rx: Option<Receiver<Option<Frame>>>,
    proc: Arc<Mutex<Option<Child>>>,
    audio: Option<Audio>,
    /// Запасной звук через ffplay, если своё устройство не открылось.
    spare: Option<Child>,
    volume: Arc<AtomicU32>,
    clock: Clock,
    start: f64,
    end: f64,
    pending: Option<Frame>,
    pub ended: bool,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            path: String::new(),
            size: (1280, 720),
            playing: false,
            pos: 0.0,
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

    fn kill(&mut self) {
        if let Some(mut c) = self.proc.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.audio = None;
        if let Some(mut a) = self.spare.take() {
            let _ = a.kill();
            let _ = a.wait();
        }
    }

    fn spawn(&mut self, start: f64, end: f64, single: bool) {
        self.kill();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let (fw, fh) = self.dec_size();
        let mut args: Vec<String> = vec!["-ss".into(), format!("{start:.3}"), "-i".into(), self.path.clone()];
        if single {
            args.extend(["-frames:v".into(), "1".into()]);
        } else {
            args.extend(["-t".into(), format!("{:.3}", (end - start).max(0.1))]);
        }
        args.extend(["-an", "-vf"].map(String::from));
        args.push(format!("fps={FPS},scale={fw}:{fh}"));
        args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"].map(String::from));
        let Ok(mut child) = ff::spawn(&args, true) else { return };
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
                if tx.send(Some(Frame { generation, pos: start + n as f64 / FPS, w: fw, h: fh, rgb: buf })).is_err() {
                    return;
                }
                n += 1;
            }
            if !single && generations.load(Ordering::SeqCst) == generation {
                let _ = tx.send(None);
            }
        });
    }

    pub fn open(&mut self, path: &str, size: (u32, u32)) {
        self.stop();
        self.path = path.into();
        self.size = size;
        self.seek(0.0);
    }

    /// Показать один кадр в момент pos и остановиться.
    pub fn seek(&mut self, pos: f64) {
        if self.path.is_empty() {
            return;
        }
        self.playing = false;
        self.pos = pos.max(0.0);
        self.spawn(self.pos, self.pos + 1.0, true);
    }

    pub fn play(&mut self, from: f64, to: f64) {
        if self.path.is_empty() {
            return;
        }
        self.pos = from;
        self.playing = true;
        self.ended = false;
        self.spawn(from, to, false);
        self.start = from;
        self.end = to;
        // звук готовится сразу, но пойдёт только вместе с первым кадром картинки
        self.audio = Some(Audio::start(&self.path, from, (to - from).max(0.1), self.volume.clone()));
        self.clock = Clock::Pending(Instant::now());
    }

    /// Если своё устройство звука не открылось, играем через ffplay, как раньше.
    fn play_spare(&mut self) {
        let Some(fp) = ff::ffplay() else { return };
        let vol = (f32::from_bits(self.volume.load(Ordering::Relaxed)) * 100.0).round().clamp(0.0, 100.0);
        let mut c = std::process::Command::new(fp);
        ff::hide(&mut c);
        c.args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-volume", &format!("{vol:.0}"), "-ss", &format!("{:.2}", self.start), "-t", &format!("{:.2}", (self.end - self.start).max(0.1)), &self.path]);
        self.spare = c.stdin(std::process::Stdio::null()).spawn().ok();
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
                Some(Pos::Done(s)) => self.clock = Clock::Wall(Instant::now(), self.start + s),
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
                Some(Pos::Done(s)) => self.clock = Clock::Wall(Instant::now(), self.start + s),
                _ => self.clock = Clock::Wall(Instant::now(), self.pos),
            },
            Clock::Wall(..) => {}
        }
    }

    fn clock_now(&self) -> f64 {
        match self.clock {
            Clock::Pending(_) => self.start,
            Clock::Wall(t0, base) => base + t0.elapsed().as_secs_f64(),
            Clock::Audio => match self.audio.as_ref().map(|a| a.pos()) {
                Some(Pos::At(s)) | Some(Pos::Done(s)) => self.start + s,
                _ => self.pos,
            },
        }
    }

    /// Новый кадр для показа, если пора. Вызывается каждый кадр окна.
    pub fn poll(&mut self) -> Option<Frame> {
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
                    Err(_) => None,
                },
            };
            let Some(f) = f else { break };
            if f.generation != generation {
                continue;
            }
            if !self.playing {
                self.pos = f.pos;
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
    shown: f64,
    pending: Option<Frame>,
}

impl StockLoop {
    pub fn reset(&mut self) {
        self.stop();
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

    fn spawn(&mut self, t: f64, single: bool) {
        self.stop();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let off = if self.dur > 0.5 { t.rem_euclid(self.dur) } else { 0.0 };
        let (fw, fh) = (STOCK_W as usize, self.h);
        let mut args: Vec<String> = vec!["-stream_loop".into(), "-1".into(), "-ss".into(), format!("{off:.3}"), "-i".into(), self.path.clone()];
        if single {
            args.extend(["-frames:v".into(), "1".into()]);
        }
        args.extend(["-an", "-vf"].map(String::from));
        args.push(format!("fps={FPS},scale={fw}:{fh}"));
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
                if tx.send(Some(Frame { generation, pos: t + n as f64 / FPS, w: fw, h: fh, rgb: buf })).is_err() {
                    return;
                }
                n += 1;
            }
        });
    }

    /// Кадр футажа для момента t (секунды от начала отрезка), если он сменился. stock_h — высота кадра при ширине 480.
    pub fn update(&mut self, path: &str, stock_h: u32, t: f64, playing: bool) -> Option<Frame> {
        if path != self.path {
            self.stop();
            self.path = path.to_string();
            self.dur = ff::media_duration(path);
            self.h = ((stock_h.max(2) / 2) * 2) as usize;
            self.shown = -1.0;
        }
        if playing {
            // поток идёт, пока время не прыгнуло (перемотка): тогда запускаем заново с нужного места
            if !self.streaming || t < self.base - 0.05 || t > self.shown.max(self.base) + 1.0 {
                self.spawn(t, false);
            }
        } else if (t - self.shown).abs() > 0.04 && !(self.rx.is_some() && !self.streaming && (self.base - t).abs() < 0.04) {
            self.spawn(t, true);
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let rx = self.rx.clone()?;
        let mut out = None;
        loop {
            let f = match self.pending.take() {
                Some(f) => Some(f),
                None => rx.try_recv().ok().flatten(),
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
