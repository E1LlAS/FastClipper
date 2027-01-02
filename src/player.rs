//! Просмотр клипа в редакторе: кадры читает ffmpeg в отдельном потоке, звук играет сама программа.
//! Часы ролика идут по звуку, картинка подстраивается под них, поэтому звук не отстаёт и не убегает.
use crate::audio::{Audio, Pos};
use crate::ff;
use crossbeam_channel::{bounded, Receiver};
use std::io::Read;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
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
    pub(crate) studio_mix: Option<crate::edit::studio::stems::Mix>,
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
    // Both FFmpeg inputs use the same cancellation token for a seek.
    live_input: Option<Arc<AtomicBool>>,
    pub(crate) live_audio_error: bool,
    live_audio_progress: Option<(f64, Instant)>,
}

struct StillRequest {
    path: String,
    pos: f64,
    size: (usize, usize),
    generation: u64,
    reply: crossbeam_channel::Sender<Option<Frame>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SeekMode { Exact, Tail, LastKeyframe }

enum StillResult {
    Pixels(Vec<u8>),
    Empty,
    TimedOut,
    Failed,
}

// Only a clean end of stream may advance to an earlier seek point. A slow
// launch must retry the same timestamp, never substitute the end of the clip.
fn seek_still(pos: f64, current: impl Fn() -> bool,
    mut decode: impl FnMut(SeekMode, std::time::Duration) -> StillResult) -> Option<Vec<u8>> {
    for mode in [SeekMode::Exact, SeekMode::Tail, SeekMode::LastKeyframe] {
        if !current() || (mode != SeekMode::Exact && pos <= 0.) { return None; }
        let mut result = decode(mode, std::time::Duration::from_secs(3));
        if matches!(result, StillResult::TimedOut) && current() {
            // A busy system can delay process startup. A new seek still
            // cancels this attempt via generation on the next polling tick.
            result = decode(mode, std::time::Duration::from_secs(20));
        }
        match result {
            StillResult::Pixels(rgb) => return current().then_some(rgb),
            StillResult::Empty => continue,
            StillResult::Failed | StillResult::TimedOut => return None,
        }
    }
    None
}

// A short RGB frame is a decoder/pipe failure, not a clean empty seek.
fn read_still(mut input: impl Read, bytes: usize, tail: bool) -> std::io::Result<Option<Vec<u8>>> {
    let mut frame = vec![0; bytes];
    let mut complete = false;
    while input.read(&mut frame[..1])? != 0 {
        input.read_exact(&mut frame[1..])?;
        complete = true;
        if !tail { break; }
    }
    Ok(complete.then_some(frame))
}

/// В конце файла -ss может оказаться за последним кадром. Читаем хвост,
/// а если частота кадров очень низкая — от предыдущего ключевого кадра.
fn decode_still(req: &StillRequest, generation: &AtomicU64, mode: SeekMode, limit: std::time::Duration) -> StillResult {
    let (w,h) = req.size;
    let tail = mode != SeekMode::Exact;
    let at = if tail { (req.pos - 0.5).max(0.0) } else { req.pos };
    let time = format!("{at:.6}");
    // Keep preroll with negative PTS for sparse/VFR input (-noaccurate_seek).
    // A duration cap on the output instead starts counting at the keyframe.
    let scale = if tail {
        format!("settb=AVTB,trim=end={:.6},scale={w}:{h}", req.pos-at+0.000001)
    } else { format!("scale={w}:{h}") };
    let mut args = vec!["-ss", time.as_str(), "-threads", "2"];
    if mode == SeekMode::LastKeyframe { args.push("-noaccurate_seek"); }
    args.extend(["-i", req.path.as_str(), "-an", "-vf", scale.as_str()]);
    if tail {
        args.extend(["-fps_mode", "passthrough"]);
    } else {
        args.extend(["-frames:v", "1"]);
    }
    args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
    let Ok(mut child) = ff::spawn(&args, true) else { return StillResult::Failed; };
    let started = Instant::now();
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return StillResult::Failed;
    };
    let reader = std::thread::spawn(move || read_still(stdout, w*h*3, tail));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let pixels = reader.join();
                if !status.success() || generation.load(Ordering::Acquire) != req.generation {
                    return StillResult::Failed;
                }
                return match pixels {
                    Ok(Ok(Some(rgb))) => StillResult::Pixels(rgb),
                    Ok(Ok(None)) => StillResult::Empty,
                    _ => StillResult::Failed,
                };
            }
            Ok(None) if generation.load(Ordering::Acquire) == req.generation && started.elapsed() < limit => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            state => {
                let timeout = matches!(state, Ok(None)) && generation.load(Ordering::Acquire) == req.generation;
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return if timeout { StillResult::TimedOut } else { StillResult::Failed };
            }
        }
    }
}

#[cfg(test)]
mod still_tests {
    use super::*;

    #[test]
    fn timeout_retries_exact_position_and_never_uses_an_unrelated_tail() {
        let mut calls = vec![];
        let frame = seek_still(1.5, || true, |mode, limit| {
            calls.push((mode, limit.as_secs()));
            if calls.len() == 1 { StillResult::TimedOut } else { StillResult::Pixels(vec![42]) }
        });
        assert_eq!(frame, Some(vec![42]));
        assert_eq!(calls, [(SeekMode::Exact,3), (SeekMode::Exact,20)]);
        for fail in [true, false] {
            let mut attempts = 0;
            assert!(seek_still(7., || true, |mode, _| {
                assert_eq!(mode, SeekMode::Exact);
                attempts += 1;
                if fail { StillResult::Failed } else { StillResult::TimedOut }
            }).is_none());
            assert_eq!(attempts, if fail {1} else {2});
        }
    }

    #[test]
    fn cancelled_still_drops_pixels_and_stops_before_retry() {
        for delayed in [true,false] {
            let current = std::cell::Cell::new(true);
            assert!(seek_still(1.5, || current.get(), |_,_| {
                assert!(current.replace(false));
                if delayed { StillResult::TimedOut } else { StillResult::Pixels(vec![1]) }
            }).is_none());
        }
        assert!(seek_still(0., || false, |_,_| panic!("cancelled before launch")).is_none());
    }

    #[test]
    fn empty_seek_can_read_last_keyframe_but_partial_rgb_is_not_empty() {
        assert!(read_still(&b""[..],3,true).unwrap().is_none());
        assert_eq!(read_still(&b"abcdef"[..],3,true).unwrap(),Some(b"def".to_vec()));
        for partial in [&b"ab"[..], &b"abcde"[..]] {
            assert!(read_still(partial,3,true).is_err());
        }
        let mut calls = vec![];
        let frame = seek_still(3., || true, |mode, _| {
            calls.push(mode);
            if mode == SeekMode::LastKeyframe { StillResult::Pixels(vec![2]) } else { StillResult::Empty }
        });
        assert_eq!(frame, Some(vec![2]));
        assert_eq!(calls,[SeekMode::Exact,SeekMode::Tail,SeekMode::LastKeyframe]);
    }

    #[test]
    #[ignore="requires local FFmpeg and isolated temporary directory"]
    fn last_frame_uses_source_timestamps_for_sparse_and_variable_rate_video() {
        let dir = crate::live::SessionDir::new("still-vfr").unwrap();
        for (name,graph,pos,last) in [
            ("slow.mp4","testsrc2=s=160x90:r=1:d=3",3.,2),
            ("sparse.mkv","testsrc2=s=160x90:r=10:d=6,select='eq(n,0)+eq(n,10)+eq(n,31)'",3.8,2),
            ("dense.mp4","testsrc2=s=160x90:r=30:d=3",3.,89),
        ] {
            let path=dir.0.join(name);
            let file=path.to_str().unwrap();
            let made=ff::run(&["-f","lavfi","-i",graph,"-c:v","libx264","-threads:v","1","-fps_mode","vfr",file]);
            assert!(ff::ok(&made),"{}",ff::err_text(&made));
            let picked=format!("select=eq(n\\,{last})");
            let reference=ff::run(&["-i",file,"-vf",&picked,"-frames:v","1","-pix_fmt","rgb24","-f","rawvideo","-"]);
            assert_eq!(reference.stdout.len(),160*90*3);
            let mut player=Player::default();
            player.open(file,(160,90));
            player.seek(pos);
            let started=Instant::now();
            let image=loop {
                if let Some(frame)=player.poll() {break frame;}
                assert!(player.pending_frame() && started.elapsed().as_secs()<75,"{name}: missing frame");
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            assert_eq!(image.pos,pos);
            assert!(image.rgb==reference.stdout,"{name}: wrong last frame");
            println!("{name}: frame {last} at {pos}s matched");
            player.stop();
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
            let rgb = seek_still(req.pos, current, |mode, limit| decode_still(&req, &generation, mode, limit));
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
            studio_mix: None,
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
            live_input: None, live_audio_error: false, live_audio_progress:None,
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

    /// The ffplay fallback cannot change its gain in-place. Restart at the
    /// current clock once the user releases the slider (mute immediately).
    pub(crate) fn set_preview_volume(&mut self, value: f32, commit: bool) {
        self.set_volume(value);
        if self.spare.is_some() && (commit || value == 0.) {
            if self.playing {
                let at = self.now_pos();
                self.play(at, self.end);
            } else {
                self.stop();
            }
        }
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
        if let Some(stop)=self.live_input.take() {stop.store(true,Ordering::Release);}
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
        let child=ff::spawn(&args,true)?;
        self.read_video(child, generation, start, fps);
        Ok(())
    }

    fn read_video(&mut self,mut child:Child,generation:u64,start:f64,fps:f64) {
        let (fw, fh) = self.dec_size();
        let so = child.stdout.take();
        *self.proc.lock().unwrap() = Some(child);
        let (tx, rx) = bounded::<Option<Frame>>(if self.live_input.is_some() {3} else {8});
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
    }

    /// Positions are on the capture's stable segment clock. Opening the player
    /// never starts a second network download or touches the editor transport.
    pub(crate) fn play_live(&mut self, feed:crate::live::replay::Feed, size:(u32,u32), still:bool, sound:bool) {
        self.stop();
        self.ended=false;
        self.play_error=None;
        self.live_audio_error=false;
        self.live_audio_progress=None;
        self.size=size;
        self.live_input=Some(feed.stop.clone());
        self.speed=1.;
        let (fw,fh)=self.dec_size();
        // A TS clock can end just after its final video frame (AAC padding
        // and frame reordering). A seek in this tail must show that frame,
        // never the beginning of the next recording part.
        let tail=if still {"tpad=stop_mode=clone:stop_duration=0.25,"}else{""};
        let filter=format!("{tail}fps={FPS}:round=up,scale={fw}:{fh}:flags=bilinear");
        let mut args=vec!["-an","-threads","2","-vf",&filter];
        if still {args.extend(["-frames:v","1"]);}
        args.extend(["-f","rawvideo","-pix_fmt","rgb24","-"]);
        let child=match feed.spawn_video(&args,still) {
            Ok(child)=>child,
            Err(e)=>{
                self.ended=true;
                self.play_error=Some(crate::tf!("Не удалось открыть эфир. {e}"));
                return;
            }
        };
        let start=feed.at;
        self.start=start;
        self.pos=start;
        self.playing=!still;
        self.clock=Clock::Pending(Instant::now());
        self.read_video(child,self.generation.load(Ordering::Acquire),start,FPS);
        if sound && !still {
            self.audio=Some(Audio::live(feed,self.volume.clone()));
        }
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
            self.play_error=Some(crate::tf!("Не удалось запустить FFmpeg: {e}"));
            return;
        }
        self.play_error=None;
        self.playing=true;
        self.start = from;
        self.end = to;
        // звук готовится сразу, но пойдёт только вместе с первым кадром картинки
        let mut filters=Vec::new();
        if let Some(mix)=&self.studio_mix{
            match mix.filter(from,to){
                Ok(Some(filter))=>filters.push(filter),
                Ok(None)=>{},
                Err(reason)=>{self.play_error=Some(reason);self.stop();return}
            }
        }
        filters.extend(crate::censor::filter(&self.sound_edits,from-self.range_start,to-from));
        let filter=(!filters.is_empty()).then(||filters.join(","));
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
        if let Some(mix)=&self.studio_mix{
            af.clear();
            if let Ok(Some(graph))=mix.filter(self.start,self.end){af.push(graph);}
            af.extend(crate::censor::filter(&self.sound_edits,self.start-self.range_start,self.end-self.start));
        }else if !af.is_empty() { af.insert(0, format!("asetpts=PTS-{:.6}/TB", self.range_start)); }
        if (self.speed - 1.0).abs() > 0.001 { af.push(ff::tempo_filter(self.speed)); }
        let filter = if af.is_empty() {
            None
        } else {
            let Ok(filter) = crate::censor::PreviewFilter::new(af.join(",")) else { return };
            c.args(filter.args());
            Some(filter)
        };
        c.arg(&self.path);
        self.spare = crate::ff::spawn_owned(c.stdin(std::process::Stdio::null())).ok().map(|child| (child, filter));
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
                    if self.live_input.is_some(){self.live_audio_error=true;}
                    else {self.play_spare();}
                    self.clock = Clock::Wall(Instant::now(), self.start);
                }
                None if self.live_input.is_some() => {}
                Some(Pos::NoTrack) | None => {
                    if self.live_input.is_some(){self.live_audio_error=true;}
                    self.audio = None;
                    self.clock = Clock::Wall(Instant::now(), self.start);
                }
                Some(Pos::Waiting) => {
                    if since.elapsed().as_secs_f64() > AUDIO_WAIT
                        && (self.live_input.is_none() || self.audio.as_ref().is_some_and(Audio::gate_open)) {
                        if self.live_input.is_some(){self.live_audio_error=true;}
                        self.audio = None;
                        self.clock = Clock::Wall(Instant::now(), self.start);
                    }
                }
            },
            Clock::Audio => match pos {
                Some(Pos::At(s)) if self.live_input.is_some() => {
                    if self.pending.is_none() ||
                        self.live_audio_progress.is_none_or(|(last,_)|(s-last).abs()>0.001) {
                        self.live_audio_progress=Some((s,Instant::now()));
                    } else if self.live_audio_progress.is_some_and(|(_,time)|time.elapsed().as_secs_f64()>AUDIO_WAIT) {
                        // A video frame is waiting on a device which has
                        // stopped advancing. The stream may have lost audio.
                        self.live_audio_error=true;
                        self.audio=None;
                        self.clock=Clock::Wall(Instant::now(),self.pos);
                    }
                }
                Some(Pos::At(_)) => {}
                Some(Pos::NoDevice | Pos::NoTrack) if self.live_input.is_some() => {
                    self.live_audio_error=true;
                    self.audio=None;
                    self.clock=Clock::Wall(Instant::now(),self.pos);
                }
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
            if self.live_input.is_some() && self.audio.is_none() && self.playing
                && (matches!(self.clock,Clock::Pending(_)) || self.clock_now() > f.pos+0.65) {
                // Start on the first frame and rebase after a network stall.
                self.clock=Clock::Wall(Instant::now(),f.pos);
            }
            if !self.playing {
                self.pos = f.pos;
                self.rx = None;
                return Some(f);
            }
            // первый кадр готов: теперь можно пускать звук, они начнут вместе
            if let Some(a) = &self.audio
                && !a.gate_open() {
                if self.live_input.is_some() {self.clock=Clock::Pending(Instant::now());}
                a.open_gate();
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
            Clock::Pending(_) => crate::t("ждёт звук"),
            Clock::Audio => crate::t("по звуку"),
            Clock::Wall(..) => crate::t("по часам"),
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

/// Background loops and transparent overlays share the same lifetime rules.
/// The UI only drops the receiver and sets a flag. The worker owns spawning,
/// monitoring, killing and reaping FFmpeg, even while a pipe read is stuck.
struct PreviewStream(Arc<AtomicBool>);

impl Drop for PreviewStream {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn preview_stream<T: Send + 'static>(
    depth: usize,
    args: impl FnOnce() -> Vec<String> + Send + 'static,
    mut next: impl FnMut(&mut std::process::ChildStdout) -> Option<T> + Send + 'static,
) -> (PreviewStream, Receiver<T>) {
    let (tx, rx) = bounded(depth);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let _ = std::thread::Builder::new().spawn(move || {
        if flag.load(Ordering::Acquire) { return; }
        let args = args();
        if flag.load(Ordering::Acquire) { return; }
        let Ok(mut child) = ff::spawn(&args, true) else { return };
        let start = Instant::now();
        let last = Arc::new(AtomicU64::new(0));
        let progress = last.clone();
        let reader = child.stdout.take().and_then(|mut stdout| {
            std::thread::Builder::new().spawn(move || {
                while let Some(frame) = next(&mut stdout) {
                    progress.store(start.elapsed().as_millis() as u64, Ordering::Release);
                    if tx.send(frame).is_err() { break; }
                }
            }).ok()
        });
        while reader.is_some() && !flag.load(Ordering::Acquire)
            && (start.elapsed().as_millis() as u64).saturating_sub(last.load(Ordering::Acquire)) < 10_000 {
            match child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
                Err(_) => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    (PreviewStream(stop), rx)
}

/// Кадры медиа идут по часам редактора. Прозрачность нужна для видео-баннеров.
#[derive(Default)]
pub struct MediaPlayback {
    path: String,
    // Outer None requests detection for callers without a prepared preview.
    decoder: Option<Option<&'static str>>,
    stream: Option<PreviewStream>,
    rx: Option<Receiver<MediaFrame>>,
    pending: Option<MediaFrame>,
    last_request: Option<f64>,
    base: f64,
    streaming: bool,
    ready: bool,
    fps: f64,
}

impl MediaPlayback {
    pub(crate) fn prepared(&mut self, path: &str, decoder: Option<&'static str>) {
        self.path = path.into();
        self.decoder = Some(decoder);
    }

    fn stop(&mut self) {
        self.pending = None;
        self.rx = None;
        self.ready = false;
        self.stream = None;
    }

    fn start(&mut self, aspect: f64, from: f64, playing: bool) {
        self.stop();
        let aspect = aspect.clamp(0.05, 20.0);
        let w = (480.0 * aspect.min(1.0)).round() as usize;
        let h = (480.0 / aspect.max(1.0)).round() as usize;
        self.base = from;
        self.streaming = playing;
        let path = self.path.clone();
        let decoder = self.decoder;
        let scale = format!("scale={w}:{h}");
        let fps = self.fps;
        let filter = if playing { format!("fps={fps}:round=up,{scale}") } else { scale };
        let mut index = 0u64;
        let (stream, rx) = preview_stream(4, move || {
            let mut args = vec!["-nostdin".into(), "-filter_threads".into(), "1".into(), "-ss".into(), format!("{from:.3}"), "-threads".into(), "2".into()];
            if let Some(codec) = decoder.unwrap_or_else(|| ff::webm_decoder(&path)) {
                args.extend(["-c:v".into(), codec.into()]);
            }
            args.extend(["-protocol_whitelist".into(), "file,pipe".into(), "-i".into(), path, "-map".into(), "0:V:0".into()]);
            if !playing {
                args.extend(["-frames:v".into(), "1".into()]);
            }
            args.extend(["-an".into(), "-vf".into(), filter, "-threads".into(), "1".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "rgba".into(), "pipe:1".into()]);
            args
        }, move |stdout| {
            let mut rgba = vec![0; w * h * 4];
            stdout.read_exact(&mut rgba).ok()?;
            let frame = MediaFrame { size: [w, h], rgba, time: from + index as f64 / fps };
            index += 1;
            Some(frame)
        });
        self.stream = Some(stream);
        self.rx = Some(rx);
    }

    /// Первый результат сообщает о запуске или перемотке и позволяет перезапустить звук.
    pub fn update(&mut self, path: &str, aspect: f64, at: f64, playing: bool, speed: f64) -> (bool, Option<MediaFrame>) {
        let changed = self.path != path;
        if changed {
            self.path = path.into();
            self.decoder = None;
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
    size: (u32, u32),
    generation: Arc<AtomicU64>,
    rx: Option<Receiver<Option<Frame>>>,
    stream: Option<PreviewStream>,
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
        self.stream = None;
        self.rx = None;
        self.pending = None;
        self.streaming = false;
    }

    fn spawn(&mut self, t: f64, single: bool, remaining: f64) {
        self.stop();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let off = if self.dur > 0.0 { t.rem_euclid(self.dur) } else { 0.0 };
        let (fw, fh) = (self.size.0 as usize, self.size.1 as usize);
        let mut args: Vec<String> = vec!["-nostdin".into(), "-filter_threads".into(), "1".into(), "-threads".into(), "2".into(),
            "-stream_loop".into(), "-1".into(), "-ss".into(), format!("{off:.3}"), "-protocol_whitelist".into(), "file,pipe".into(),
            "-i".into(), self.path.clone(), "-map".into(), "0:V:0".into(), "-t".into(), format!("{:.3}", remaining.max(0.1) + 0.1)];
        if single {
            args.extend(["-frames:v".into(), "1".into()]);
        }
        args.extend(["-an", "-vf"].map(String::from));
        let fps = if single { FPS } else { self.fps };
        args.push(format!("fps={fps}:round=up,scale={fw}:{fh}"));
        args.extend(["-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"].map(String::from));
        let mut n = 0u64;
        let (stream, rx) = preview_stream(6, move || args, move |so| {
            let mut rgb = vec![0u8; fw * fh * 3];
            so.read_exact(&mut rgb).ok()?;
            let frame = Frame { generation, pos: t + n as f64 / fps, w: fw, h: fh, rgb };
            n += 1;
            Some(Some(frame))
        });
        self.stream = Some(stream);
        self.rx = Some(rx);
        self.base = t;
        self.streaming = !single;
    }

    /// Кадр футажа для момента t. Размер и длительность уже получены в фоне.
    pub fn update(&mut self, path: &str, size: (u32, u32), duration: f64, t: f64, remaining: f64, playing: bool, speed: f64) -> Option<Frame> {
        if path != self.path || self.size != size || self.dur != duration {
            self.stop();
            self.path = path.to_string();
            self.dur = duration;
            self.size = size;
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
