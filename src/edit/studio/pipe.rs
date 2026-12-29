//! Bounded, cancellable FFmpeg pipes. Closing a receiver and killing the
//! producer also unblocks a pending read when a job is cancelled.
use super::{Result, check};
use crate::ff;
use crossbeam_channel::{Receiver, RecvTimeoutError, SendTimeoutError, Sender, bounded};
use std::io::{Read, Write};
use std::process::{Child, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
const TICK: Duration = Duration::from_millis(80);
const TIMEOUT: Duration = Duration::from_secs(90);

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Process {
    fn finish(&mut self, stop: &AtomicBool) -> Result<()> {
        let at = Instant::now();
        loop {
            check(stop)?;
            match self.0.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) | Err(_) => {
                    return Err(
                        crate::t("FFmpeg не смог обработать дорожку. Проверь файл и свободное место.").into(),
                    );
                }
                Ok(None) if at.elapsed() >= TIMEOUT => {
                    return Err(crate::t("FFmpeg не завершил обработку дорожки.").into());
                }
                _ => std::thread::sleep(TICK),
            }
        }
    }
}

struct Fallback {
    args: Vec<String>,
    bytes: usize,
    count: usize,
    delivered: usize,
}
pub(super) struct Decoder {
    fallback: Option<Fallback>,
    child: Process,
    receiver: Receiver<Result<Vec<u8>>>,
    ended: bool,
}
impl Decoder {
    pub(super) fn analysis(
        path:&str, from:f64, duration:f64, hz:usize, w:usize, h:usize, pre:&str
    )->Result<Self> {
        Self::start_video(path,from,duration,hz,w,h,pre,false,true)
    }
    pub(super) fn video(
        path:&str, from:f64, duration:f64, hz:usize, w:usize, h:usize, pre:&str, repeat:bool
    )->Result<Self> {
        Self::start_video(path,from,duration,hz,w,h,pre,repeat,false)
    }
    fn start_video(
        path: &str,
        from: f64,
        duration: f64,
        hz: usize,
        w: usize,
        h: usize,
        pre: &str,
        repeat: bool,
        analysis: bool,
    ) -> Result<Self> {
        if !duration.is_finite()
            || duration <= 0.
            || hz == 0
            || w == 0
            || h == 0
            || w.saturating_mul(h) > 40_000_000
        {
            return Err(crate::t("Проверь размер и длительность видео.").into());
        }
        let seek = format!("{from:.9}");
        let limit = format!("{duration:.9}");
        let vf = format!("fps={hz}:round=up,{pre}scale={w}:{h}:flags=bicubic");
        let mut args = vec!["-filter_threads", "2", "-threads", "2"];
        if repeat {
            args.extend(["-stream_loop", "-1"]);
        }
        args.extend([
            "-ss", &seek, "-t", &limit, "-i", path, "-an", "-sn", "-dn", "-vf", &vf, "-t", &limit,
            "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
        ]);
        if analysis {
            let count = (duration * hz as f64).floor().max(1.) as usize;
            Self::open_analysis(&args, w * h * 3, count)
        } else {
            Self::open(&args, w * h * 3, false)
        }
    }
    pub(super) fn open_analysis(args:&[&str],bytes:usize,count:usize)->Result<Self> {
        let options = ff::decode_options();
        if !options.is_empty() {
            let mut hw = options.iter().map(String::as_str).collect::<Vec<_>>();
            hw.extend_from_slice(args);
            if let Ok(mut decoder) = Self::start(&hw,bytes,false,true) {
                decoder.fallback = Some(Fallback {
                    args:args.iter().copied().map(String::from).collect(),
                    bytes, count, delivered:0,
                });
                return Ok(decoder);
            }
        }
        Self::start(args,bytes,false,true)
    }
    pub(super) fn open(args: &[&str], bytes: usize, partial: bool) -> Result<Self> {
        Self::start(args,bytes,partial,false)
    }
    fn start(args:&[&str],bytes:usize,partial:bool,analysis:bool)->Result<Self> {
        let child = if analysis {ff::spawn_analysis(args)} else {ff::spawn(args,true)};
        let mut child = Process(child.map_err(|_| crate::t("Не удалось открыть FFmpeg."))?);
        let mut stdout = child.0.stdout.take().ok_or(crate::t("Недоступен вывод FFmpeg."))?;
        let (sender, receiver) = bounded(1);
        std::thread::spawn(move || {
            loop {
                let mut frame = vec![0; bytes];
                let mut n = 0;
                while n < bytes {
                    match stdout.read(&mut frame[n..]) {
                        Ok(0) if n == 0 => return,
                        Ok(0) if partial => {
                            frame.truncate(n);
                            break;
                        }
                        Ok(0) | Err(_) => {
                            let _ = sender.send(Err(crate::t("Неполный кадр при чтении дорожки.").into()));
                            return;
                        }
                        Ok(k) => n += k,
                    }
                }
                if sender.send(Ok(frame)).is_err() || n < bytes {
                    break;
                }
            }
        });
        Ok(Self {
            fallback: None,
            child,
            receiver,
            ended: false,
        })
    }
    pub(super) fn next(&mut self, stop: &AtomicBool) -> Result<Option<Vec<u8>>> {
        let frame = self.read(stop);
        let Some(fallback) = &mut self.fallback else {return frame;};
        match &frame {
            Ok(Some(_)) => {fallback.delivered += 1; return frame;}
            Ok(None) if fallback.delivered >= fallback.count => return frame,
            _ => {}
        }
        check(stop)?;
        let _ = self.child.0.kill();
        let _ = self.child.0.wait();
        let Fallback {args, bytes, delivered, ..} = self.fallback.take().unwrap();
        crate::diagnostics::record(format_args!("Анализ | повтор на CPU после {delivered} кадров"));
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        *self = Self::start(&args,bytes,false,true)?;
        // Restart the identical filter from the original seek point. Seeking
        // to an approximate VFR timestamp would duplicate or skip a frame.
        for _ in 0..delivered {
            self.read(stop)?.ok_or(crate::t("Не удалось восстановить позицию в видео."))?;
        }
        self.read(stop)
    }
    fn read(&mut self, stop: &AtomicBool) -> Result<Option<Vec<u8>>> {
        if self.ended {
            return Ok(None);
        }
        let at = Instant::now();
        loop {
            check(stop)?;
            match self.receiver.recv_timeout(TICK) {
                Ok(result) => return result.map(Some),
                Err(RecvTimeoutError::Disconnected) => {
                    self.ended = true;
                    self.child.finish(stop)?;
                    return Ok(None);
                }
                Err(RecvTimeoutError::Timeout) if at.elapsed() > TIMEOUT => {
                    return Err(crate::t("FFmpeg не выдаёт новые кадры.").into());
                }
                _ => {}
            }
        }
    }
}
#[test]
#[ignore = "requires local FFmpeg with lavfi"]
fn failed_decoder_restarts_once_without_replaying_delivered_frames() {
    let source = ["-f","lavfi","-i","testsrc=size=32x32:rate=5:duration=1",
        "-threads","1","-pix_fmt","rgb24","-f","rawvideo","-"];
    let short = ["-f","lavfi","-i","testsrc=size=32x32:rate=5:duration=0.4",
        "-threads","1","-pix_fmt","rgb24","-f","rawvideo","-"];
    let stop = AtomicBool::new(false);
    let bytes = 32 * 32 * 3;
    let mut reference = Decoder::open(&source,bytes,false).unwrap();
    let mut recovering = Decoder::open(&short,bytes,false).unwrap();
    recovering.fallback = Some(Fallback{args:source.map(String::from).to_vec(),bytes,count:5,delivered:0});
    for _ in 0..5 {
        let frame = recovering.next(&stop).unwrap().unwrap();
        assert_eq!(frame,reference.next(&stop).unwrap().unwrap());
    }
    assert!(recovering.fallback.is_none());
    assert!(recovering.next(&stop).unwrap().is_none());
}

pub(super) struct Encoder {
    child: Process,
    sender: Sender<Vec<u8>>,
    written: std::thread::JoinHandle<std::io::Result<()>>,
}
impl Encoder {
    pub(super) fn new(args: &[&str]) -> Result<Self> {
        let mut cmd = ff::base_cmd();
        let mut child = Process(
            ff::spawn_owned(cmd.args(args)
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .stdout(Stdio::null()))
                .map_err(|_| crate::t("Не удалось запустить FFmpeg."))?,
        );
        let mut input = child.0.stdin.take().ok_or(crate::t("Недоступен ввод FFmpeg."))?;
        let (sender, rx) = bounded::<Vec<u8>>(1);
        let written = std::thread::spawn(move || {
            for frame in rx {
                input.write_all(&frame)?;
            }
            input.flush()
        });
        Ok(Self {
            child,
            sender,
            written,
        })
    }
    pub(super) fn write(&self, mut data: Vec<u8>, stop: &AtomicBool) -> Result<()> {
        let at = Instant::now();
        loop {
            check(stop)?;
            match self.sender.send_timeout(data, TICK) {
                Ok(()) => return Ok(()),
                Err(SendTimeoutError::Timeout(d)) if at.elapsed() < TIMEOUT => data = d,
                Err(_) => {
                    return Err(
                        crate::t("Не удалось записать дорожку. Проверь FFmpeg и свободное место.").into(),
                    );
                }
            }
        }
    }
    pub(super) fn finish(mut self, stop: &AtomicBool) -> Result<()> {
        drop(self.sender);
        self.child.finish(stop)?;
        self.written
            .join()
            .map_err(|_| crate::t("Не удалось собрать дорожку."))?
            .map_err(|e| crate::store::disk_hint(&e))
    }
}
