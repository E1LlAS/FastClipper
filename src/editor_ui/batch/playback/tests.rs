use super::*;
use std::process::Command;

fn decode(path: &Path, options: &[&str]) -> Vec<u8> {
    let output = Command::new(crate::ff::ffmpeg().unwrap())
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-threads",
            "2",
            "-i",
        ])
        .arg(path)
        .args(options)
        .arg("pipe:1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// Runs with the real exporter. A sample with speech and dark, solid
/// background lets the test identify burnt-in glyph colours after H.264.
#[test]
#[ignore = "Requires isolated FC_PROFILE_DIR and FC_TEST_BATCH_VIDEO with >= 8s of audio"]
fn native_preview_has_edited_length_audio_and_speaker_ink_and_deletes_its_file() {
    let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    assert!(root.is_absolute() && root == store::app_dir());
    let path = std::env::var("FC_TEST_BATCH_VIDEO").unwrap();
    let media = PreparedMedia::read(&path, false, &AtomicBool::new(false)).unwrap();
    let mut e = media.opened.clone();
    assert!(e.dur > 7.5);
    e.a = 1.;
    e.b = 7.;
    e.mode = "frame".into();
    e.speaker_colors = true;
    e.sub.size = 78.;
    e.sub.anim.clear();
    e.sub.font = crate::paint::available()
        .into_iter()
        .next()
        .unwrap()
        .to_string();
    e.subs = (0..3)
        .map(|i| subs::Phrase {
            translation: None,
            t0: 1. + 2. * i as f64,
            t1: 3. + 2. * i as f64,
            text: format!("Голос номер {}", i + 1),
            speaker: i + 1,
        })
        .collect();
    e.save_scene();
    let req = Request {
        clip: Clip {
            src: path.clone(),
            files: vec![path],
            ..Default::default()
        },
        source: media.source().clone(),
        stamp: draft_stamp(&e, ""),
        description: String::new(),
        edit: e,
        directory: root.join("never-export"),
        gpu: false,
        exact_directory: false,
        paired: false,
    };
    let cancelled = Progress::default();
    cancelled.cancel();
    assert!(render(req.clone(), &cancelled).is_err());
    let preview = render(req.clone(), &Progress::default()).unwrap();
    let temp = preview.file.path().to_path_buf();
    let (length, size, _) = crate::ff::editor_info(temp.to_str().unwrap());
    assert!((length - 6.).abs() < 0.15, "{length} {size:?}");
    assert!(size.0.min(size.1) <= 720);
    let sound = decode(&temp, &["-vn", "-ac", "1", "-ar", "16000", "-f", "s16le"]);
    let samples = sound.len() / 2;
    assert!((94000..100000).contains(&samples), "{samples}");
    assert!(
        sound
            .chunks_exact(2)
            .filter(|v| i16::from_le_bytes([v[0], v[1]]).unsigned_abs() > 70)
            .count()
            > 1500
    );
    for (i, frame) in ["1", "3", "5"].iter().enumerate() {
        let rgb = decode(
            &temp,
            &[
                "-ss",
                frame,
                "-frames:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
            ],
        );
        let wanted = crate::paint::color(req.edit.caption_color(i as u8 + 1));
        let count = rgb
            .chunks_exact(3)
            .filter(|v| v.iter().zip(wanted).all(|(&x, c)| x.abs_diff(c) < 27))
            .count();
        eprintln!("frame={frame}s ink={wanted:?} pixels={count} samples={samples} size={size:?}");
        assert!(count > 50);
    }
    assert!(media.is_current() && !req.directory.exists());
    drop(preview);
    assert!(!temp.exists());
}
