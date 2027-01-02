use super::*;
use crate::subs::Translation;

fn cue(source: &str, target: &str) -> Phrase {
    Phrase {
        speaker: 1,
        t0: 0.,
        t1: 2.,
        text: source.into(),
        translation: Some(Translation {
            source: source.into(),
            text: target.into(),
            language: "en".into(),
            manual: false,
        }),
    }
}

#[test]
fn caption_translation_roundtrips_both_lines_without_rewriting_imported_text() {
    let old = r#"{"t0":0.0,"t1":4.0,"text":"Раз\nдва"}"#;
    let original: Phrase = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_string(&original).unwrap(), old);
    let mut legacy = serde_json::to_value(Edit::default()).unwrap();
    legacy["subs"] = serde_json::json!([original]);
    assert!(legacy.get("caption_language").is_none() && legacy.get("caption_mode").is_none());
    let mut e: Edit = serde_json::from_value(legacy).unwrap();
    assert_eq!(e.caption_mode, CaptionMode::Original);
    e.sub.upper = false;
    e.caption_language = "en".into();
    e.subs[0].translation = cue("Раз\nдва", "One\ntwo").translation;
    e.caption_mode = CaptionMode::Both;
    let mut e: Edit = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
    let p = &e.subs[0];
    assert_eq!(e.sub_text(p), "Раз\nдва\nOne\ntwo");
    e.caption_mode = CaptionMode::Translated;
    assert_eq!(e.sub_text(p), "One\ntwo");
    e.caption_mode = CaptionMode::Original;
    assert_eq!(e.sub_text(p), "Раз\nдва");
    assert_eq!(p.text, "Раз\nдва");
    assert_eq!((p.t0, p.t1), (0., 4.));
}

#[test]
fn caption_translation_rejects_stale_text_wrong_language_and_empty_results() {
    let mut e = Edit {
        caption_mode: CaptionMode::Translated,
        caption_language: "en".into(),
        ..Default::default()
    };
    let mut p = cue("Вперёд", "Go");
    assert_eq!(e.current_translation(&p), Some("Go"));
    p.text.push('!');
    assert_eq!(e.current_translation(&p), None);
    assert_eq!(e.visible_caption(&p), "Вперёд!");
    p.text.pop();
    e.caption_language = "uk".into();
    assert_eq!(e.current_translation(&p), None);
    e.caption_language = "en".into();
    p.translation.as_mut().unwrap().text = " \t\n".into();
    assert_eq!(e.current_translation(&p), None);
    assert_eq!(e.visible_caption(&p), "Вперёд");
}

#[test]
fn caption_translation_join_keeps_the_manual_pair_and_never_uses_half_a_translation() {
    let mut e = Edit {
        caption_mode: CaptionMode::Both,
        caption_language: "en".into(),
        subs: vec![cue("Раз", "One"), cue("два", "two")],
        ..Default::default()
    };
    e.subs[1].translation.as_mut().unwrap().manual = true;
    e.subs[1].speaker = 2;
    e.subs[1].t0 = 1.;
    e.subs[1].t1 = 1.5;
    let mut partial = e.clone();
    assert!(e.join_captions(0));
    assert_eq!(e.subs.len(), 1);
    let p = &e.subs[0];
    assert_eq!((p.t0, p.t1, p.speaker), (0., 2., 0));
    assert_eq!(e.visible_caption(p), "Раз два\nOne two");
    assert!(p.translation.as_ref().unwrap().manual);
    assert!(!e.join_captions(0));
    partial.subs[0].translation = None;
    assert!(partial.join_captions(0));
    assert_eq!(partial.current_translation(&partial.subs[0]), None);
}

#[test]
#[ignore = "Needs an isolated FC_PROFILE_DIR, FFmpeg and FFprobe"]
fn caption_translation_exports_both_modes_with_real_ffmpeg() {
    use crate::{edit::Range, ff, paint, subs::Word};
    let profile =
        std::path::PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    assert_eq!(profile, crate::store::app_dir());
    let dir = crate::live::SessionDir::new("caption_translation").unwrap();
    let input = dir.0.join("source.mp4");
    let made = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=black:s=640x360:r=30:d=1.2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=1.2",
        "-c:v",
        "libx264",
        "-threads",
        "2",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        &input.to_string_lossy(),
    ]);
    assert!(ff::ok(&made), "{}", ff::err_text(&made));
    let mut edit = Edit::open(&input.to_string_lossy());
    assert!(edit.has_audio && edit.dur >= 1.19);
    edit.b = 1.2;
    edit.mode = "frame".into();
    edit.sub.font = paint::available()
        .into_iter()
        .find(|name| paint::font(name).is_some())
        .expect("readable font");
    edit.sub.anim = "Без анимации".into();
    edit.sub.color = "#FFFFFF".into();
    edit.sub.size = 80.;
    edit.sub.y = 0.5;
    edit.sub.plate = false;
    edit.caption_language = "en".into();
    edit.mask_subtitles = true;
    edit.ranges.push(Range {
        t0: 0.4,
        t1: 0.7,
        cut: false,
        beep: 0.5,
        sound: Default::default(),
    });
    edit.remember_caption_word(Word {
        t0: 0.5,
        t1: 0.6,
        text: "secret".into(),
        alignment: None,
    });
    let mut line = cue("WWWW ******", "OK ******");
    line.t0 = 0.2;
    line.t1 = 1.;
    line.text = "WWWW secret".into();
    edit.subs.push(line);
    let (w, h) = edit.out_size();
    assert_eq!((w, h), (640, 360));
    let frame_size = (w * h) as usize;
    for (mode, expected) in [
        (CaptionMode::Translated, "OK ******"),
        (CaptionMode::Both, "WWWW ******\nOK ******"),
    ] {
        edit.caption_mode = mode;
        // The reference is an ordinary, untranslated caption with the expected
        // text spelled out independently of the mode and masking logic.
        let mut reference = edit.clone();
        reference.caption_mode = CaptionMode::Original;
        reference.mask_subtitles = false;
        let plain = Phrase {
            text: expected.to_owned(),
            translation: None,
            ..edit.subs[0].clone()
        };
        let image = reference.sub_image(&plain, w, reference.sub_state(&plain, None));
        let top = (h - image.height()) / 2;
        let ink: Vec<_> = image
            .enumerate_pixels()
            .filter(|(_, _, px)| u16::from(px[0]) * u16::from(px[3]) > 120 * 255)
            .map(|(x, y, _)| ((top + y) * w + x) as usize)
            .collect();
        assert!(ink.len() > 100);
        let out = dir.0.join(format!("{mode:?}.mp4"));
        let duration = edit.export_new(&out, &|_| {}).unwrap();
        assert!((duration - 1.2).abs() < 0.04);
        let gray = ff::run(&[
            "-threads",
            "1",
            "-i",
            &out.to_string_lossy(),
            "-an",
            "-threads",
            "1",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        assert!(ff::ok(&gray), "{}", ff::err_text(&gray));
        assert_eq!(gray.stdout.len(), 36 * frame_size, "{mode:?}");
        for (frame, pixels) in gray.stdout.chunks_exact(frame_size).enumerate() {
            let bright = pixels.iter().filter(|&&level| level > 120).count();
            if !(6..30).contains(&frame) {
                assert_eq!(bright, 0, "{mode:?} outside cue at frame {frame}");
                continue;
            }
            // Compare glyph positions while tolerating lossy H.264 edges.
            let overlap = ink.iter().filter(|&&i| pixels[i] > 120).count();
            let union = ink.len() + bright - overlap;
            assert!(
                overlap * 100 >= union * 80,
                "{mode:?} frame {frame}: {overlap}/{union}"
            );
        }
    }
}

#[test]
#[ignore = "Needs an isolated FC_PROFILE_DIR, FFmpeg and FFprobe"]
fn caption_translation_exports_one_frame_cues_on_the_output_clock() {
    use crate::{ff, paint};
    let profile =
        std::path::PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    assert_eq!(profile, crate::store::app_dir());
    let dir = crate::live::SessionDir::new("caption_clock").unwrap();
    // A one-frame cue on every other tick exposes both drops and duplicates.
    // The small square in the corner is independent of the subtitle track.
    for (fps, speed) in [(24, 1.), (25, 1.), (30, 1.), (50, 1.5), (60, 0.5)] {
        let input = dir.0.join(format!("black{fps}.mp4"));
        let made = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=black:s=640x360:r={fps}:d=1"),
            "-vf",
            "drawbox=x=0:y=0:w=24:h=24:color=white:t=fill:enable='eq(mod(n,2),1)'",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-pix_fmt",
            "yuv420p",
            &input.to_string_lossy(),
        ]);
        assert!(ff::ok(&made), "{}", ff::err_text(&made));
        let mut edit = Edit::open(&input.to_string_lossy());
        edit.mode = "frame".into();
        edit.b = 1.;
        edit.speed = speed;
        edit.sub.font = paint::available()
            .into_iter()
            .find(|name| paint::font(name).is_some())
            .expect("readable font");
        edit.sub.anim = "Без анимации".into();
        edit.sub.size = 80.;
        edit.sub.y = 0.5;
        edit.sub.color = "#FFFFFF".into();
        edit.caption_language = "en".into();
        edit.caption_mode = CaptionMode::Both;
        for i in (1..30).step_by(2) {
            let mut line = cue("Да", "Yes");
            line.t0 = f64::from(i) / 30.;
            line.t1 = f64::from(i + 1) / 30.;
            edit.subs.push(line);
        }
        let out = dir.0.join(format!("out{fps}.mp4"));
        edit.export_new(&out, &|_| {}).unwrap();
        let gray = ff::run(&[
            "-threads",
            "1",
            "-i",
            &out.to_string_lossy(),
            "-an",
            "-threads",
            "1",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        assert!(ff::ok(&gray), "{}", ff::err_text(&gray));
        let expected_frames = (30. / speed).round() as usize;
        let frame_size = 640 * 360;
        assert_eq!(gray.stdout.len(), expected_frames * frame_size, "{fps} fps");
        for (frame, pixels) in gray.stdout.chunks_exact(frame_size).enumerate() {
            let visible = pixels[640 * 40..].iter().filter(|&&px| px > 128).count() > 80;
            assert_eq!(
                visible,
                (frame as f64 * speed).floor() as usize % 2 == 1,
                "{fps} fps cue at frame {frame}"
            );
            if fps == 60 {
                assert_eq!(
                    pixels[12 * 640 + 12] > 128,
                    frame % 2 == 1,
                    "original frame {frame}"
                );
            }
        }
    }
}
