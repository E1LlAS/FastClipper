//! Opt in with an isolated cwd, FC_TEST, FC_PROFILE_DIR, TEMP and TMP.
//! Set FC_OUTPUT_QA inside the same directory to keep the two media files.
use super::{editor_info, import_video_duration, ok, run};
use crate::{edit::Edit, editor_ui::PreparedMedia, export_progress::Progress, store};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

const SECONDS: usize = 5404;

fn checked(args: &[&str]) -> Vec<u8> {
    let output = run(args);
    assert!(
        ok(&output),
        "FFmpeg: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn fixture(path: &str) {
    // A 13-bit counter identifies every second, even across the hour mark.
    // The last three cells light up from 400 to 600 ms, aligned to both tones.
    let mut image =
        format!("testsrc2=s=128x72:r=5:d={SECONDS},drawbox=w=iw:h=16:color=black:t=fill");
    for bit in 0..13 {
        image += &format!(
            ",drawbox=x={}:w=8:h=16:color=white:t=fill:enable='mod(floor(n/{}),2)'",
            8 * bit,
            5 << bit
        );
    }
    image += ",drawbox=x=104:w=24:h=16:color=white:t=fill:enable='eq(mod(n,5),2)'";
    let tone = |hz: u32| {
        format!(
            "sine=frequency={hz}:sample_rate=8000:duration={SECONDS}:samples_per_frame=800,volume='between(mod(n,10),4,5)':eval=frame"
        )
    };
    checked(&[
        "-xerror",
        "-filter_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        &image,
        "-f",
        "lavfi",
        "-i",
        &tone(433),
        "-f",
        "lavfi",
        "-i",
        &tone(907),
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:a",
        "-disposition:a:0",
        "default",
        "-disposition:a:1",
        "0",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-threads:v",
        "1",
        "-g",
        "10",
        "-c:a",
        "flac",
        "-threads:a",
        "1",
        path,
    ]);
}

fn verify_output(path: &str) {
    // Fully decode both streams. Retain only 16 grayscale bytes per frame.
    let pixels = checked(&[
        "-xerror",
        "-abort_on",
        "empty_output",
        "-threads",
        "1",
        "-filter_threads",
        "1",
        "-i",
        path,
        "-map",
        "0:v:0",
        "-vf",
        "crop=128:16:0:0,scale=16:1:flags=neighbor,format=gray",
        "-fps_mode",
        "passthrough",
        "-threads:v",
        "1",
        "-f",
        "rawvideo",
        "pipe:1",
        "-map",
        "0:a:0",
        "-f",
        "null",
        "-",
    ]);
    assert_eq!(pixels.len(), SECONDS * 30 * 16);
    for (n, row) in pixels.chunks_exact(16).enumerate() {
        let stamp = row[..13]
            .iter()
            .enumerate()
            .fold(0usize, |v, (bit, &x)| v | (usize::from(x > 127) << bit));
        assert_eq!(stamp, n / 30, "second counter, frame {n}");
        assert_eq!(
            row[14] > 127,
            (12..18).contains(&(n % 30)),
            "flash, frame {n}"
        );
    }
    println!(
        "full decode: frames={} flashes={SECONDS}",
        pixels.len() / 16
    );
    for sec in [0, SECONDS / 2, SECONDS - 1] {
        let raw = checked(&[
            "-xerror",
            "-threads",
            "1",
            "-ss",
            &sec.to_string(),
            "-i",
            path,
            "-map",
            "0:a:0",
            "-t",
            "1",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-f",
            "s16le",
            "-",
        ]);
        let pcm: Vec<_> = raw
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect();
        assert!(pcm.len() >= 7900, "short audio at {sec}");
        let tone = &pcm[3280..4720];
        let crossings = tone.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count();
        let hz = crossings as f64 * 8000. / tone.len() as f64;
        assert!(tone.iter().any(|&v| v.unsigned_abs() > 1500));
        assert!((hz - 907.).abs() < 12., "wrong voice at {sec}: {hz}");
        println!(
            "second={sec} stamp={sec} tone={hz:.2}Hz samples={}",
            pcm.len()
        );
    }
}

#[test]
#[ignore = "full 90-minute local FFmpeg render; run in isolated scratch profile"]
fn export_entire_recording_with_second_voice() {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let inside = |key| {
        let dir = PathBuf::from(std::env::var_os(key).expect("isolated test directory required"));
        assert!(dir.is_absolute() && dir.is_dir() && dir.canonicalize().unwrap().starts_with(&cwd));
        dir
    };
    assert_eq!(store::app_dir(), inside("FC_PROFILE_DIR"));
    for key in ["TEMP", "TMP", "FC_TEST"] {
        inside(key);
    }
    let scratch = crate::live::SessionDir::new("long-film").unwrap();
    let dir = if std::env::var_os("FC_OUTPUT_QA").is_some() {
        let dir =
            inside("FC_OUTPUT_QA").join(format!("Длинная запись {:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        dir
    } else {
        scratch.0.clone()
    };
    let src = dir.join("Две дорожки.mkv");
    let dst = dir.join("Вторая дорожка.mp4");
    let path = src.to_str().unwrap();
    println!("case={} seconds={SECONDS}", dir.display());
    fixture(path);
    let bytes = src.metadata().unwrap().len();
    assert_eq!(import_video_duration(path), Some(SECONDS as f64));
    let prepared = PreparedMedia::read(path, false, &AtomicBool::new(false)).unwrap();
    assert_eq!(prepared.duration(), SECONDS as f64);
    let (mut edit, voices) = Edit::open_with_voices(path);
    assert_eq!(voices.len(), 2);
    assert_eq!(edit.audio_track, Some(0));
    assert_eq!(edit.size, (128, 72));
    assert_eq!((edit.a, edit.b), (0., SECONDS as f64));
    println!(
        "input_bytes={bytes} voices={} duration={}",
        voices.len(),
        prepared.duration()
    );
    edit.audio_track = Some(1);
    edit.mode = "frame".into();
    edit.output.format = store::ExportFormat::Mp4;
    let progress = Progress::default();
    progress.allow_gpu(false);
    let start = Instant::now();
    let duration = edit
        .export_tracked(&dst, &|msg| println!("{msg}"), &progress)
        .unwrap();
    assert_eq!(duration, SECONDS as f64);
    let encoder = progress.snapshot().encoder.unwrap();
    assert_eq!(encoder, "CPU");
    let result = dst.to_str().unwrap();
    let (actual, size, tracks) = editor_info(result);
    println!(
        "export_seconds={:.2} encoder={encoder} output_duration={actual} output_bytes={} tracks={}",
        start.elapsed().as_secs_f64(),
        dst.metadata().unwrap().len(),
        tracks.len()
    );
    assert!((actual - duration).abs() < 0.05);
    assert_eq!(size, (128, 72));
    assert_eq!(tracks.len(), 1);
    assert_eq!(src.metadata().unwrap().len(), bytes);
    verify_output(result);
}
