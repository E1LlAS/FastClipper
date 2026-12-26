//! Isolated, opt-in field test for the native editor recognition, matching and export path.
//! Mount under editor_ui in the test build only, never in the release build.
use super::*;
use std::time::{Duration, Instant};

#[test]
#[ignore = "Requires an isolated TTS fixture, verified speech tools, model and FFmpeg."]
fn asr_censor_export_native_editor() {
    let profile = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    let root = profile.parent().unwrap().canonicalize().unwrap();
    assert!(root.join("synthetic-only.flag").is_file());
    assert_eq!(profile, store::app_dir());
    assert!(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .starts_with(&root)
    );
    let work = PathBuf::from(std::env::var_os("FC_CENSOR_CASE").unwrap());
    let checked = work.canonicalize().unwrap();
    assert!(checked.starts_with(&root) && checked != root);
    let media = work.join("source.mp4");
    assert!(media.canonicalize().unwrap().starts_with(&checked));
    let lang = std::env::var("FC_CENSOR_LANG").unwrap();
    let direct = std::env::var_os("FC_CENSOR_FIND_ONLY").is_some();
    let (tx, rx) = crossbeam_channel::unbounded();
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let store = Arc::new(std::sync::Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(store.clone(), Engine::new(store, tx), ctx);
    crate::ff::GPU_ON.store(false, Ordering::Relaxed);
    crate::store::set_neural(true, true);
    ed.e = Edit::open(media.to_str().unwrap());
    assert!(ed.e.has_audio && ed.e.dur > 3.0);
    ed.e.mode = "frame".into();
    ed.e.a = 0.4;
    ed.e.b = ed.e.dur - 0.4;
    if let Ok(track) = std::env::var("FC_CENSOR_TRACK") {
        ed.e.audio_track = Some(track.parse().unwrap());
    }
    if let Ok(speed) = std::env::var("FC_CENSOR_SPEED") {
        ed.e.speed = speed.parse().unwrap();
    }
    ed.sub_lang = subs::LANGS.iter().position(|v| v.1 == lang).unwrap();
    ed.sub_quality = 1;
    ed.sub_per = 0; // one word per caption lets the decoded image identify word boundaries
    assert!(
        subs::ready(subs::MODELS[ed.sub_quality].0),
        "model or speech CLI not present"
    );
    let started = Instant::now();
    ed.start_recognition(direct);
    assert!(ed.sub_busy, "{:?}", ed.sub_note);
    while ed.sub_busy {
        let event = rx
            .recv_timeout(Duration::from_secs(420))
            .expect("timed out waiting for ASR");
        let _ = ed.event(event);
        println!("{} {:.3}s", ed.sub_note.0, started.elapsed().as_secs_f64());
    }
    assert!(!ed.sub_note.1, "{:?}", ed.sub_note);
    let words = ed.words_for_censor().to_vec();
    assert!(!words.is_empty(), "no verified speech");
    let original = ed.e.clone();
    assert_eq!(original.subs.is_empty(), direct);
    ed.beep_sound = Sound::Classic;
    let count = ed.censor_count();
    ed.apply_suggested_beeps();
    assert_eq!(ed.e.ranges.len(), count);
    assert_eq!(ed.e.speech_signals.len(), count);
    assert_eq!(ed.e.subs, original.subs);
    assert_eq!(ed.e.words, original.words);
    assert_eq!(ed.censor_count(), 0, "repeat would add duplicate ranges");
    let info = serde_json::json!({
        "lang":lang,"source_duration":ed.e.dur,"a":ed.e.a,"b":ed.e.b,"speed":ed.e.speed,
        "track":ed.e.audio_track,"direct":direct,"words":words,"subtitles":ed.e.subs,
        "ranges":ed.e.ranges,"signal_count":count,"asr_seconds":started.elapsed().as_secs_f64(),
        "preview":crate::censor::filter(&ed.e.ranges,0.,ed.e.span())
    });
    std::fs::write(
        work.join("observed.json"),
        serde_json::to_vec_pretty(&info).unwrap(),
    )
    .unwrap();
    for (name, edit) in [("control.mp4", &original), ("censored.mp4", &ed.e)] {
        let file = work.join(name);
        let duration = edit
            .export_new(&file, &|s| println!("{name}: {s}"))
            .unwrap();
        assert!(file.is_file() && (duration - edit.span() / edit.speed).abs() < 0.1);
        println!("{name} {duration:.3}s");
    }
}
