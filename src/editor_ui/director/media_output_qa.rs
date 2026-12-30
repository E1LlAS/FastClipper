//! Opt-in end-to-end checks for the editor. Run with --ignored --test-threads=1
//! in an empty scratch directory with FC_TEST, FC_PROFILE_DIR, TEMP and TMP
//! pointing inside it. Set FC_OUTPUT_QA to a scratch subdirectory to retain
//! encoded files for independent inspection. No playback or model downloads.
use super::{Choices, EditorUi};
use crate::{
    edit::{Edit, Range, Src},
    editor_ui::PreparedMedia,
    engine::Engine,
    export_progress::Progress,
    export_queue::Resolution,
    ff,
    player::Player,
    store::{self, Clip, ExportFormat},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};

struct Case(PathBuf);
impl Drop for Case {
    fn drop(&mut self) {
        if std::env::var_os("FC_OUTPUT_QA").is_none() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn sandbox(name: &str) -> Case {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let inside = |key| {
        let p = PathBuf::from(std::env::var_os(key).expect("isolated test directory required"));
        assert!(
            p.is_absolute() && p.is_dir() && p.canonicalize().unwrap().starts_with(&cwd),
            "{key} must point inside the test directory"
        );
        p
    };
    assert_eq!(store::app_dir(), inside("FC_PROFILE_DIR"));
    for key in ["TEMP", "TMP", "FC_TEST"] {
        inside(key);
    }
    let base = if std::env::var_os("FC_OUTPUT_QA").is_some() {
        inside("FC_OUTPUT_QA")
    } else {
        inside("TEMP")
    };
    let dir = base.join(format!("{name} тест {:016x}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    println!("case={}", dir.display());
    Case(dir)
}

fn run(args: &[&str]) -> Vec<u8> {
    let out = ff::run(args);
    assert!(
        ff::ok(&out),
        "fixture or decode failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

// A white strip and an audible burst start 400 ms into each second.
// The two streams differ in both frequency and amplitude.
fn fixture(dir: &Path, seconds: u32) -> String {
    let path = dir.join("Тест с двумя дорожками.mp4");
    let file = path.to_str().unwrap();
    let source = format!(
        "testsrc2=s=320x180:r=30:d={seconds},drawbox=w=iw:h=32:c=black:t=fill,drawbox=w=iw:h=32:c=white:t=fill:enable='between(mod(n,30),12,17)'"
    );
    let tone = |hz: u32, peak: f64| {
        format!(
            "aevalsrc=exprs='{peak}*sin(2*PI*{hz}*t)*between(mod(t,1),0.4,0.59999)':s=48000:d={seconds}"
        )
    };
    run(&[
        "-f",
        "lavfi",
        "-i",
        &source,
        "-f",
        "lavfi",
        "-i",
        &tone(433, 0.18),
        "-f",
        "lavfi",
        "-i",
        &tone(907, 0.06),
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:a",
        "-metadata:s:a:0",
        "language=eng",
        "-metadata:s:a:1",
        "language=rus",
        "-disposition:a:0",
        "default",
        "-disposition:a:1",
        "0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-threads:v",
        "2",
        "-g",
        "30",
        "-c:a",
        "aac",
        file,
    ]);
    assert!((ff::import_video_duration(file).unwrap() - seconds as f64).abs() < 0.04);
    file.to_owned()
}

fn fresh_editor(dir: &Path, clip: &Clip) -> EditorUi {
    let mut cfg = store::Config::default();
    cfg.out_dir = dir.to_string_lossy().into_owned();
    cfg.format = "horizontal".into();
    let shared = Arc::new(Mutex::new(store::Store {
        cfg,
        clips: vec![clip.clone()],
    }));
    EditorUi::new(
        shared.clone(),
        Engine::new(shared, crossbeam_channel::unbounded().0),
        egui::Context::default(),
    )
}

fn open_editor(dir: &Path, clip: &Clip) -> EditorUi {
    let mut ed = fresh_editor(dir, clip);
    ed.load(clip).unwrap();
    assert_eq!(ed.e.size, (320, 180));
    assert_eq!(ed.voices.len(), 2);
    assert!(ed.cam_job.is_none());
    ed
}

fn render(e: &Edit, dir: &Path, gpu: bool) -> PathBuf {
    let out = dir.join(format!(
        "{} результат.{}",
        e.mode,
        e.output.format.extension()
    ));
    let progress = Progress::default();
    progress.allow_gpu(gpu);
    let elapsed = Instant::now();
    let dur = e
        .export_tracked(&out, &|s| println!("{s}"), &progress)
        .unwrap();
    let codec = progress.snapshot().encoder.unwrap();
    let path = out.to_str().unwrap();
    println!(
        "output={path} encoder={codec} gpu_allowed={gpu} elapsed={:.2}s",
        elapsed.elapsed().as_secs_f64()
    );
    if !gpu {
        assert_eq!(codec, "CPU");
    }
    let (actual, size, voices) = ff::editor_info(path);
    assert_eq!(voices.len(), 1);
    assert_eq!(size, e.output.size(e.out_size()));
    assert!(
        (dur - e.out_dur()).abs() < 0.001 && (actual - dur).abs() < 0.06,
        "duration {actual} vs {dur}"
    );
    out
}

fn audio(path: &str) -> Vec<f32> {
    let bytes = run(&[
        "-i", path, "-map", "0:a:0", "-vn", "-ac", "1", "-ar", "8000", "-f", "f32le", "-",
    ]);
    let samples: Vec<_> = bytes
        .chunks_exact(4)
        .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
        .collect();
    assert!(samples.iter().all(|v| v.is_finite() && v.abs() <= 1.));
    samples
}

fn sync(out: &Path, seconds: usize, hz: usize) {
    let file = out.to_str().unwrap();
    let video = run(&[
        "-threads",
        "2",
        "-i",
        file,
        "-an",
        "-vf",
        "crop=iw:ih/8:0:0,scale=2:2:flags=area,format=gray",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert_eq!(video.len(), seconds * 30 * 4);
    let samples = audio(file);
    assert!(samples.len().abs_diff(seconds * 8000) < 400);
    let mut worst = 0f64;
    let mut max_error = 0usize;
    for sec in 0..seconds {
        let frames = &video[sec * 120..(sec + 1) * 120];
        let first = frames
            .chunks_exact(4)
            .position(|p| p[0] > 180)
            .expect("missing flash");
        let s = &samples[8000 * sec..8000 * sec + 7000];
        let begin = s
            .iter()
            .position(|v| v.abs() > 0.025)
            .expect("missing burst");
        let freq = 10
            * s[3600..4400]
                .windows(2)
                .filter(|p| p[0] < 0. && p[1] >= 0.)
                .count();
        let delta = (first as f64 / 30. - begin as f64 / 8000.).abs();
        max_error = max_error.max(freq.abs_diff(hz));
        worst = worst.max(delta);
        assert!(
            first.abs_diff(12) <= 1
                && begin.abs_diff(3200) < 330
                && delta < 0.042
                && max_error <= 15,
            "s={sec} frame={first} audio={begin}Hz={freq} offset={delta}s"
        );
    }
    println!(
        "sync events={seconds} frames={} samples={} worst_ms={:.3} tone={hz}Hz max_bin_error={max_error}Hz",
        video.len() / 4,
        samples.len(),
        worst * 1000.
    );
}

// Resolve the same frame and UVs as the paused editor. Compare an interior
// grid after H.264 decoding, allowing chroma subsampling and interpolation.
fn preview(player: &mut Player, e: &Edit, out: &Path, source_at: f64, at: f64) {
    player.seek(source_at);
    let deadline = Instant::now() + Duration::from_secs(30);
    let frame = loop {
        if let Some(frame) = player.poll() {
            break frame;
        }
        assert!(
            Instant::now() < deadline && player.pending_frame(),
            "no preview frame"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let (w, h) = e.output.size(e.out_size());
    let (bounds, uv) = e
        .regions_at(w as f32, h as f32, source_at)
        .into_iter()
        .find_map(|(r, s)| {
            if let Src::Frame(uv) = s {
                Some((r, uv))
            } else {
                None
            }
        })
        .unwrap();
    let rgb = run(&[
        "-ss",
        &format!("{at:.6}"),
        "-i",
        out.to_str().unwrap(),
        "-frames:v",
        "1",
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert_eq!(rgb.len(), (w * h * 3) as usize);
    let mut error = 0u64;
    let mut n = 0u64;
    for y in (8..h - 8).step_by(7) {
        for x in (8..w - 8).step_by(7) {
            let map = |coord: u32, lo: f32, hi: f32, a: f32, b: f32, size: usize| {
                let t: f32 = (coord as f32 + 0.5 - lo) / (hi - lo);
                (((a + (b - a) * t) * size as f32) as usize).min(size - 1)
            };
            let u = map(x, bounds[0], bounds[2], uv[0], uv[2], frame.w);
            let v = map(y, bounds[1], bounds[3], uv[1], uv[3], frame.h);
            for c in 0..3 {
                error += u64::from(
                    rgb[((y * w + x) * 3) as usize + c]
                        .abs_diff(frame.rgb[(v * frame.w + u) * 3 + c]),
                );
                n += 1;
            }
        }
    }
    let mae = error as f64 / n as f64;
    println!(
        "preview mode={} source={source_at} output={at} rgb_mae={mae:.3} samples={n}",
        e.mode
    );
    assert!(mae < 6., "preview mismatch: {mae}");
}

#[test]
#[ignore = "isolated editor and local FFmpeg"]
fn manual_cuts_draft_and_six_decoded_outputs() {
    let dir = sandbox("manual");
    let file = fixture(&dir.0, 7);
    let original = fs::read(&file).unwrap();
    let clip = Clip {
        id: format!("local-project-{:016x}", rand::random::<u64>()),
        src: file.clone(),
        files: vec![file.clone()],
        duration: 7.,
        ..Default::default()
    };
    let mut ed = open_editor(&dir.0, &clip);
    assert_eq!(ed.e.audio_track, Some(0));
    ed.select_voice(1);
    ed.e.a = 1.;
    ed.e.b = 6.;
    ed.e.ranges = [1., 3.]
        .map(|t0| Range {
            t0,
            t1: t0 + 1.,
            cut: true,
            beep: 0.,
            sound: Default::default(),
        })
        .to_vec();
    ed.e.fill_x = 0.63;
    ed.e.output.resolution = Resolution::Hd;
    ed.commit_step();
    assert_eq!(ed.e.out_dur(), 3.);
    ed.undo_step();
    assert!(ed.e.ranges.is_empty());
    ed.redo_step();
    let saved = ed.e.ranges.clone();
    ed.leave();
    assert!(ed.has_draft(&clip.id));
    drop(ed);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let project = crate::editor_ui::draft_path(&clip.id);
        let bytes = fs::read(&project).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&project)
            .unwrap();
        let mut blocked = fresh_editor(&dir.0, &clip);
        let err = blocked.load(&clip).unwrap_err();
        assert!(err.contains("черновик") && blocked.e.path.is_empty());
        drop(blocked);
        drop(lock);
        assert_eq!(fs::read(&project).unwrap(), bytes);
        println!("locked draft preserved: {err}");
    }
    let mut ed = open_editor(&dir.0, &clip);
    assert!(ed.has_draft(&clip.id));
    assert_eq!(
        (ed.e.a, ed.e.b, ed.e.audio_track, ed.player.audio_track),
        (1., 6., Some(1), Some(1))
    );
    assert_eq!(ed.e.ranges, saved);
    assert_eq!(ed.e.fill_x, 0.63);
    assert_eq!(ed.e.output.resolution, Resolution::Hd);
    assert_eq!(ed.e.mode, "wide");
    println!(
        "draft={} cuts={:?} selected={:?}",
        clip.id,
        ed.e.cuts(),
        ed.e.audio_track
    );
    for mode in ["wide", "fill"] {
        ed.e.mode = mode.into();
        for format in ExportFormat::ALL {
            ed.e.output.format = format;
            let out = render(&ed.e, &dir.0, false);
            sync(&out, 3, 907);
            for (source_at, at) in [(1.5, 0.5), (3.8, 1.8), (5.2, 2.2)] {
                preview(&mut ed.player, &ed.e, &out, source_at, at);
            }
        }
    }
    ed.stop_player();
    assert_eq!(fs::read(file).unwrap(), original);
}

// The second track on this fixture used to stall the bundled native AAC
// encoder after 384 ms of output. Fail quickly even if the encoder regresses.
#[test]
#[ignore = "isolated profile and local FFmpeg, two synthetic audio tracks"]
fn normalized_aac_finishes_and_preserves_channel_layout() {
    let dir = sandbox("aac");
    let input = fixture(&dir.0, 7);
    for channels in [1_usize, 2] {
        let out = dir.0.join(format!("audio-{channels}.m4a"));
        let mut args = vec!["-i", input.as_str(), "-vn"];
        if channels == 1 {
            args.extend(["-map", "0:a:1", "-af", "volume=2.51"]);
        } else {
            args.extend(["-filter_complex", "[0:a:0][0:a:1]join=inputs=2:channel_layout=stereo[a]", "-map", "[a]"]);
        }
        args.extend(ff::EXPORT_AAC);
        args.extend(["-t", "7.0", out.to_str().unwrap()]);
        let result = ff::run_stoppable(&args, &AtomicBool::new(false), Duration::from_secs(30));
        assert!(ff::ok(&result), "AAC {channels}ch: {}", ff::err_text(&result));
        // Decode without a resampler or channel override. Channel count, sample
        // rate, duration and the selected tone all matter here.
        let pcm = run(&["-i", out.to_str().unwrap(), "-f", "f32le", "-"]);
        let frames = pcm.len() / (4 * channels);
        assert!(frames.abs_diff(7 * 48_000) <= 1024, "{channels}ch: {frames}");
        for ch in 0..channels {
            let (hz, expected) = match (channels, ch) {
                (1, _) => (907., 0.06 * 2.51),
                (2, 0) => (433., 0.18),
                _ => (907., 0.06),
            };
            for burst in 0..7 {
                let mut re = 0.;
                let mut im = 0.;
                for n in 0..4800 {
                    let frame = burst * 48_000 + 21_600 + n;
                    let i = (frame * channels + ch) * 4;
                    let sample = f32::from_le_bytes(pcm[i..i+4].try_into().unwrap()) as f64;
                    let phase = std::f64::consts::TAU * hz * n as f64 / 48_000.;
                    re += sample * phase.cos();
                    im += sample * phase.sin();
                }
                let level = re.hypot(im) / 2400.;
                assert!((level - expected).abs() < expected * 0.20, "{channels}ch, {ch}, {burst}: {level}");
            }
        }
    }
}

#[test]
#[ignore = "isolated editor and local FFmpeg"]
fn director_analyzes_selected_tone_then_undo_and_render() {
    let dir = sandbox("director");
    let file = fixture(&dir.0, 7);
    let clip = Clip {
        id: format!("local-project-{:016x}", rand::random::<u64>()),
        src: file.clone(),
        files: vec![file],
        duration: 7.,
        ..Default::default()
    };
    let mut ed = open_editor(&dir.0, &clip);
    ed.select_voice(1);
    ed.e.mode = "frame".into();
    ed.commit_step();
    ed.director.choices = Choices {
        layout: false,
        motion: false,
        volume: true,
        pauses: false,
        captions: false,
        beeps: false,
        visual: false,
    };
    ed.start_director(clip.id);
    let deadline = Instant::now() + Duration::from_secs(100);
    while ed.director.running() {
        assert!(Instant::now() < deadline, "director timeout");
        std::thread::sleep(Duration::from_millis(20));
        ed.poll_director();
    }
    let gain = ed.e.volume;
    println!("director={:?} gain={gain}", ed.director.report);
    assert!(ed.director.reporting && gain > 2.4 && gain < 2.6);
    ed.undo_step();
    assert_eq!(ed.e.volume, 1.);
    ed.redo_step();
    assert_eq!(ed.e.volume, gain);
    let out = render(&ed.e, &dir.0, false);
    sync(&out, 7, 907);
    let samples = audio(out.to_str().unwrap());
    let peak = samples[3600..4400]
        .iter()
        .map(|x| x.abs())
        .fold(0., f32::max);
    println!("director decoded_peak={peak} expected={}", gain * 0.06);
    assert!((peak - gain * 0.06).abs() < 0.02);
    ed.stop_player();
}

#[test]
#[ignore = "isolated CPU export and local FFmpeg"]
fn two_minutes_with_repeated_cuts_measure_every_flash() {
    let dir = sandbox("two-minutes");
    let file = fixture(&dir.0, 126);
    let mut e = Edit::open(&file);
    e.a = 1.;
    e.b = 125.;
    e.mode = "frame".into();
    e.ranges = [10., 41., 73., 108.]
        .map(|t0| Range {
            t0,
            t1: t0 + 1.,
            cut: true,
            beep: 0.,
            sound: Default::default(),
        })
        .to_vec();
    assert_eq!(e.out_dur(), 120.);
    let out = render(&e, &dir.0, false);
    sync(&out, 120, 433);
}

#[test]
#[ignore = "isolated low-bitrate 90-minute source and local FFmpeg"]
fn film_seek_and_extract_near_end() {
    let dir = sandbox("film");
    let block = dir.0.join("10 секунд.mkv");
    let long = dir.0.join("Полтора часа.mkv");
    let path = long.to_str().unwrap();
    run(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=160x90:r=5:d=10,drawbox=w=iw:h=18:c=black:t=fill,drawbox=w=iw:h=18:c=white:t=fill:enable='eq(mod(n,5),2)'",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=exprs='0.18*sin(2*PI*433*t)*between(mod(t,1),0.4,0.59999)':s=16000:d=10",
        "-c:v",
        "libx264",
        "-preset",
        "fast",
        "-threads:v",
        "2",
        "-g",
        "5",
        "-c:a",
        "flac",
        block.to_str().unwrap(),
    ]);
    run(&[
        "-stream_loop",
        "539",
        "-i",
        block.to_str().unwrap(),
        "-map",
        "0",
        "-c",
        "copy",
        path,
    ]);
    let meta = PreparedMedia::read(path, false, &AtomicBool::new(false)).unwrap();
    println!(
        "film seconds={} bytes={}",
        meta.duration(),
        long.metadata().unwrap().len()
    );
    assert!((meta.duration() - 5400.).abs() < 0.1);
    let mut e = Edit::open(path);
    e.mode = "frame".into();
    e.a = 5392.;
    e.b = 5399.;
    e.output.format = ExportFormat::Mkv;
    let out = render(&e, &dir.0, false);
    sync(&out, 7, 433);
}

#[test]
#[ignore = "isolated FFmpeg hardware probe; inspect encoder in log"]
fn automatic_encoder_with_decoded_output() {
    let dir = sandbox("hardware");
    let file = fixture(&dir.0, 4);
    let mut e = Edit::open(&file);
    e.mode = "wide".into();
    e.output.resolution = Resolution::Hd;
    let out = render(&e, &dir.0, true);
    println!(
        "hardware probe={:?} notice={}",
        ff::gpu_known(),
        ff::gpu_why()
    );
    sync(&out, 4, 433);
}

#[test]
#[ignore = "isolated local FFmpeg and project files"]
fn unavailable_corrupt_and_exclusively_locked_source() {
    let dir = sandbox("source-errors");
    let file = fixture(&dir.0, 2);
    let mut e = Edit::open(&file);
    e.mode = "frame".into();
    let out = dir.0.join("Не публиковать.mp4");
    let check = |e: &Edit, case: &str| {
        let import = PreparedMedia::read(&e.path, false, &AtomicBool::new(false))
            .err()
            .expect("bad input admitted");
        let p = Progress::default();
        p.allow_gpu(false);
        let err = e.export_tracked(&out, &|_| {}, &p).unwrap_err();
        println!("{case}: open={import} export={err}");
        assert!(!out.exists());
    };
    let bad = dir.0.join("Ошибка.mp4");
    e.path = bad.to_string_lossy().into_owned();
    check(&e, "missing");
    fs::write(&bad, b"not a media file").unwrap();
    check(&e, "corrupt");
    assert_eq!(fs::read(&bad).unwrap(), b"not a media file");
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        e.path = file.clone();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(file)
            .unwrap();
        check(&e, "exclusive lock");
        drop(lock);
        let out = render(&e, &dir.0, false);
        sync(&out, 2, 433);
    }
}

// Exercise the missing-tool branch in a *separate* process without editing
// the parent PATH, changing an installation or moving any application files.
#[test]
#[ignore = "isolated missing-FFmpeg child process"]
fn missing_ffmpeg_does_not_publish() {
    let dir = sandbox("no-tool");
    let key = "FC_QA_CHILD_INPUT";
    if let Some(path) = std::env::var_os(key) {
        let path = PathBuf::from(path).canonicalize().unwrap();
        assert!(path.starts_with(std::env::current_dir().unwrap().canonicalize().unwrap()));
        assert!(
            ff::ffmpeg().is_none(),
            "run test binary away from bundled FFmpeg"
        );
        assert!(ff::ensure_ffmpeg(&|_| {}).unwrap_err().contains("FFmpeg"));
        let e = Edit {
            path: path.to_str().unwrap().into(),
            mode: "frame".into(),
            size: (320, 180),
            b: 2.,
            dur: 2.,
            ..Default::default()
        };
        let out = dir.0.join("Без FFmpeg.mp4");
        let p = Progress::default();
        p.allow_gpu(false);
        let err = e.export_tracked(&out, &|_| {}, &p).unwrap_err();
        println!("missing engine: {err}");
        assert!(err.contains("FFmpeg") && !out.exists());
        return;
    }
    let file = fixture(&dir.0, 2);
    let child = ff::hide(&mut std::process::Command::new(
        std::env::current_exe().unwrap(),
    ))
    .args([
        "--ignored",
        "--nocapture",
        "--test-threads=1",
        "media_output_qa::missing_ffmpeg_does_not_publish",
    ])
    .env(key, file)
    .env("PATH", &dir.0)
    .env_remove("FASTCLIPPER_EXPORT_FFMPEG")
    .output()
    .unwrap();
    let log = String::from_utf8_lossy(&child.stdout);
    println!("{log}");
    assert!(
        child.status.success() && log.contains("missing engine:"),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
}
