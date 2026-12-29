//! All disk and decoder work runs on an asset worker, including metadata probes.
use super::Kind;
use crate::{edit, ff};
use image::RgbaImage;
use std::{
    io::Read,
    path::Path,
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);
const STOPPED: &str = "Импорт отменён.";
const TIMEOUT_ERROR: &str = "Не удалось вовремя получить кадр из видео.";
const READ_ERROR: &str = "Не удалось прочитать изображение или видео.";

#[derive(Clone)]
pub(in crate::editor_ui) struct Frame {
    pub pixels: Arc<RgbaImage>,
    pub aspect: f64,
    pub duration: Option<f64>,
    pub sound: bool,
    pub decoder: Option<&'static str>,
}

fn check(stopped: &dyn Fn() -> bool, deadline: Instant) -> Result<(), String> {
    if stopped() {
        Err(STOPPED.into())
    } else if Instant::now() >= deadline {
        Err(TIMEOUT_ERROR.into())
    } else {
        Ok(())
    }
}

/// FFmpeg reports metadata on stderr and exits unsuccessfully with no output
/// argument. Frame extraction instead requires a successful PNG on stdout.
fn capture(
    args: &[&str],
    probe: bool,
    deadline: Instant,
    stopped: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    check(stopped, deadline)?;
    let mut cmd = ff::base_cmd();
    cmd.args(["-nostdin", "-filter_threads", "1", "-threads", "1"])
        .args(args)
        .stdin(Stdio::null())
        .stderr(if probe { Stdio::piped() } else { Stdio::null() })
        .stdout(if probe { Stdio::null() } else { Stdio::piped() });
    let mut child = crate::ff::spawn_owned(&mut cmd).map_err(|_| crate::t("Не удалось запустить FFmpeg."))?;
    let pipe: Option<Box<dyn Read + Send>> = if probe {
        child.stderr.take().map(|p| Box::new(p) as _)
    } else {
        child.stdout.take().map(|p| Box::new(p) as _)
    };
    let limit = if probe { 512 * 1024 } else { 6 * 1024 * 1024 };
    let (tx, rx) = crossbeam_channel::bounded(1);
    let reader = std::thread::Builder::new().spawn(move || {
        let Some(pipe) = pipe else { return };
        let mut bytes = vec![];
        if pipe.take(limit + 1).read_to_end(&mut bytes).is_ok() && bytes.len() <= limit as usize {
            let _ = tx.send(bytes);
        }
    });
    let outcome = loop {
        if let Err(err) = check(stopped, deadline) {
            break Err(err);
        }
        if reader.is_err() {
            break Err(READ_ERROR.to_owned());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !probe && !status.success() {
                    // Some containers reject a seek beyond EOF instead of emitting
                    // an empty image2pipe. Retry at zero with the same deadline.
                    return Ok(vec![]);
                }
                loop {
                    check(stopped, deadline)?;
                    match rx.recv_timeout(Duration::from_millis(15)) {
                        Ok(bytes) => return Ok(bytes),
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                            return Err(READ_ERROR.into());
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    }
                }
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(_) => break Err(READ_ERROR.to_owned()),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    outcome
}

fn decode_video(
    path: &str,
    kind: Kind,
    stopped: &dyn Fn() -> bool,
    deadline: Instant,
) -> Result<Frame, String> {
    let log = capture(
        &[
            "-loglevel",
            "info",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
            path,
        ],
        true,
        deadline,
        stopped,
    )?;
    let log = String::from_utf8_lossy(&log);
    let (duration, _, sound) = ff::probe_info(&log, (0, 0));
    if !duration.is_finite() || duration <= 0. {
        return Err(crate::t("Не удалось определить длительность видео.").into());
    }
    let decoder = path
        .to_ascii_lowercase()
        .ends_with(".webm")
        .then(|| ff::webm_codec(&log))
        .flatten();
    let stock_scale = format!(
        "scale={}:1920:force_original_aspect_ratio=decrease:force_divisible_by=2",
        crate::player::STOCK_W
    );
    let (seek, scale) = match kind {
        Kind::Stock => ("3", stock_scale.as_str()),
        Kind::Banner => ("1", "scale=960:960:force_original_aspect_ratio=decrease"),
    };
    for at in [Some(seek), None] {
        let mut args = vec!["-protocol_whitelist", "file,pipe"];
        if let Some(t) = at {
            args.extend(["-ss", t]);
        }
        if let Some(codec) = decoder {
            args.extend(["-c:v", codec]);
        }
        args.extend([
            "-i",
            path,
            "-map",
            "0:V:0",
            "-an",
            "-frames:v",
            "1",
            "-vf",
            scale,
            "-threads",
            "1",
            "-c:v",
            "png",
            "-pix_fmt",
            "rgba",
            "-f",
            "image2pipe",
            "pipe:1",
        ]);
        let bytes = capture(&args, false, deadline, stopped)?;
        if bytes.is_empty() {
            continue;
        }
        let pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|_| READ_ERROR)?
            .into_rgba8();
        check(stopped, deadline)?;
        return Ok(Frame {
            aspect: f64::from(pixels.width()) / f64::from(pixels.height()),
            pixels: Arc::new(pixels),
            duration: Some(duration),
            sound,
            decoder,
        });
    }
    Err(READ_ERROR.into())
}

pub(in crate::editor_ui) fn decode(
    path: &str,
    kind: Kind,
    stopped: &dyn Fn() -> bool,
) -> Result<Frame, String> {
    let deadline = Instant::now() + TIMEOUT;
    check(stopped, deadline)?;
    let file = Path::new(path);
    if !file.is_file() {
        return Err(crate::t("Файл перемещён или недоступен.").into());
    }
    if kind == Kind::Stock
        || file
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| edit::VID_EXT.iter().any(|e| ext.eq_ignore_ascii_case(e)))
    {
        return decode_video(path, kind, stopped, deadline);
    }
    let mut reader = image::ImageReader::open(file)
        .and_then(|r| r.with_guessed_format())
        .map_err(|_| READ_ERROR)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| READ_ERROR)?;
    let aspect = f64::from(image.width()) / f64::from(image.height());
    let image = if image.width().max(image.height()) > 1536 {
        image.thumbnail(1536, 1536)
    } else {
        image
    };
    check(stopped, deadline)?;
    Ok(Frame {
        pixels: Arc::new(image.into_rgba8()),
        aspect,
        duration: None,
        sound: false,
        decoder: None,
    })
}

#[test]
#[ignore = "Требуется локальный FFmpeg"]
fn stalled_pipe_is_killed_on_deadline_or_cancellation() {
    let args = [
        "-re",
        "-f",
        "lavfi",
        "-i",
        "color=red:s=16x16:d=30",
        "-f",
        "null",
        "-",
    ];
    let began = Instant::now();
    let timed_out = capture(&args, false, began + Duration::from_millis(180), &|| false);
    assert_eq!(timed_out.unwrap_err(), TIMEOUT_ERROR);
    assert!(began.elapsed() < Duration::from_secs(8));
    let began = Instant::now();
    let stopped = capture(&args, false, began + TIMEOUT, &|| {
        began.elapsed() >= Duration::from_millis(120)
    });
    assert_eq!(stopped.unwrap_err(), STOPPED);
    assert!(began.elapsed() < Duration::from_secs(8));
}
