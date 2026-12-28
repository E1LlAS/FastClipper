//! Opt-in offline regression. Run just this ignored test in a fresh scratch
//! directory with FC_TEST set to the cwd, FC_PROFILE_DIR=./profile, TEMP/TMP=./tmp
//! (all absolute). The two words are fixture annotations, not model output.
use super::{EditorUi, SpeechOrigin, stamp};
use crate::{
    engine::Engine,
    export_progress::Progress,
    ff,
    store::{self, Clip},
    subs::Word,
    w,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

fn scratch() -> PathBuf {
    let cwd = env::current_dir().unwrap().canonicalize().unwrap();
    for (name, relative) in [("FC_TEST", ""), ("FC_PROFILE_DIR", "profile"), ("TEMP", "tmp"), ("TMP", "tmp")]
    {
        let path = PathBuf::from(env::var_os(name).expect("run in a fresh test directory"));
        assert!(path.is_absolute() && path.is_dir());
        assert_eq!(path.canonicalize().unwrap(), cwd.join(relative), "{name}");
    }
    let profile = store::app_dir();
    assert_eq!(profile.canonicalize().unwrap(), cwd.join("profile"));
    assert!(fs::read_dir(profile).unwrap().next().is_none(), "profile must be empty");
    let media = env::current_dir().unwrap().join("media");
    fs::create_dir(&media).expect("never overwrite a previous test");
    media
}

fn ffmpeg(args: &[&str]) -> Vec<u8> {
    let out = ff::run(args);
    assert!(ff::ok(&out), "{}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn editor(dir: &Path) -> EditorUi {
    // Default track is continuous and louder. Only the selected track has
    // a two-second gap. The white stripe starts half-way through this gap.
    let path = dir.join("source.mp4").to_str().unwrap().to_owned();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x180:r=30:d=7,drawbox=w=iw:h=40:c=black:t=fill,drawbox=w=iw:h=40:c=white:t=fill:enable='gte(t,3.5)'",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=210:sample_rate=48000:duration=7",
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=exprs='0.04*(sin(2*PI*440*t)*lt(t,2.5)+sin(2*PI*880*t)*gt(t,4.5))':s=48000:d=7",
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
        "ultrafast",
        "-threads:v",
        "1",
        "-c:a",
        "aac",
        "-threads:a",
        "1",
        &path,
    ]);
    let clip = Clip {
        id: "local-project-director-flow".into(),
        duration: 7.,
        src: path.clone(),
        files: vec![path],
        ..Default::default()
    };
    let mut cfg = store::Config::default();
    cfg.out_dir = dir.to_string_lossy().into_owned();
    cfg.format = "horizontal".into();
    cfg.gpu_encode = false;
    cfg.neural_enabled = false;
    let shared = Arc::new(Mutex::new(store::Store { cfg, clips: vec![clip.clone()] }));
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    w::apply_style(&ctx, &w::palette("dark"));
    let mut ed = EditorUi::new(shared.clone(), Engine::new(shared, crossbeam_channel::unbounded().0), ctx);
    ed.load(&clip).unwrap();
    assert_eq!(ed.e.audio_track, Some(0));
    ed.select_voice(1);
    ed.e.mode = "frame".into();
    ed.e.a = 0.5;
    ed.e.b = 6.5;
    ed.e.words =
        vec![Word { alignment: None, t0: 1., t1: 1.5, text: "До".into() }, Word { alignment: None, t0: 5., t1: 5.5, text: "После".into() }];
    ed.e.speech_origin = SpeechOrigin::capture(&ed.e);
    ed.commit_step();
    ed
}

// Exercise the actual editor, including modal hit testing and the header's Undo.
// No window, OS input, playback, fabricated proposals or injected worker events.
fn frame(ed: &mut EditorUi, events: Vec<egui::Event>) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440., 880.))),
        events,
        ..Default::default()
    };
    let mut out = ed.ctx.clone().run_ui(input, |ui| ed.show(ui, &w::palette("dark"), false));
    out.textures_delta.clear();
    out
}

fn visible(out: &egui::FullOutput, label: &str) -> egui::Pos2 {
    out.shapes
        .iter()
        .rev()
        .find_map(|s| {
            let egui::Shape::Text(t) = &s.shape else { return None };
            let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
            (t.galley.job.text == label && s.clip_rect.expand(1.).contains_rect(ink)).then_some(ink.center())
        })
        .unwrap_or_else(|| panic!("missing or clipped label: {label}"))
}

fn settled(ed: &mut EditorUi) -> egui::FullOutput {
    for _ in 0..3 {
        frame(ed, vec![]);
    }
    frame(ed, vec![])
}

fn click(ed: &mut EditorUi, label: &str) {
    let output = settled(ed);
    let pos = if label == "Отменить" {
        // The compact header paints a glyph. Hit the actual, visible button
        // in this pass and keep the same pointer-down/up and undo assertions.
        let bounds = w::test_button_rect(&ed.ctx, label).expect("undo button not visible");
        assert!(bounds.width() >= w::CTL_H && bounds.height() >= w::CTL_H - 1.);
        bounds.center()
    } else {
        visible(&output, label)
    };
    for pressed in [true, false] {
        frame(
            ed,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

fn direct(ed: &mut EditorUi, captions: bool) {
    click(ed, "Режиссёр");
    assert!(ed.director.choosing);
    let dialog = settled(ed);
    visible(&dialog, "Выровнять громкость");
    visible(&dialog, "Вырезать паузы между фразами");
    if ed.director.choices.visual {
        let visual = format!("Размыть 18+ · {}", ed.auto_blur.requested_mode().label());
        click(ed, &visual);
    }
    if ed.director.choices.beeps {
        click(ed, "Запикать слова из списка");
    }
    if ed.director.choices.captions != captions {
        click(ed, "Создать субтитры");
    }
    let opts = ed.director.choices;
    assert!(!opts.visual && !opts.beeps && opts.volume && opts.pauses);
    assert_eq!(opts.captions, captions);
    assert_eq!(ed.verified_words().len(), 2);
    assert!(!store::neural());

    click(ed, "Запустить");
    assert!(ed.director.running() && ed.director.report.is_empty());
    let deadline = Instant::now() + Duration::from_secs(100);
    while ed.director.running() {
        assert!(Instant::now() < deadline, "analysis timeout");
        std::thread::sleep(Duration::from_millis(15));
        ed.poll_director();
    }
    let mut expected = Vec::new();
    if captions {
        expected.push("субтитры: 2");
    }
    expected.extend(["Вырезано пауз: 1", "Громкость: +8.0 дБ"]);
    println!("report={:?}", ed.director.report);
    assert!(ed.director.reporting, "{}", ed.director.note);
    assert_eq!(ed.director.report, expected);
    let report = settled(ed);
    visible(&report, "Отчёт режиссёра");
    for line in expected {
        visible(&report, line);
    }
    assert_eq!(ed.e.subs.len(), if captions { 2 } else { 0 });
    assert_eq!(ed.e.ranges.len(), 1);
    let gap = &ed.e.ranges[0];
    assert!(gap.cut && (gap.t0 - 2.18).abs() < 0.035 && (gap.t1 - 3.82).abs() < 0.035);
    assert!((ed.e.volume - 10f32.powf(0.4)).abs() < 0.01);
    assert!(ed.e.blurs.is_empty() && ed.e.audio_track == Some(1));
    click(ed, "Закрыть");
    assert!(!ed.director.reporting);
}

fn render_and_check(ed: &EditorUi, dir: &Path) {
    let output = dir.join("result.mp4");
    let progress = Progress::default();
    progress.allow_gpu(false);
    let duration = ed.e.export_tracked(&output, &|msg| println!("{msg}"), &progress).unwrap();
    let path = output.to_str().unwrap();
    let (actual, size, voices) = ff::editor_info(path);
    assert_eq!(size, (320, 180));
    assert_eq!(voices.len(), 1);
    // Independent of out_dur(): two 2s tones plus 180ms at both edges of the cut.
    assert!((duration - 4.36).abs() < 0.06 && (actual - 4.36).abs() < 0.09, "{duration} vs {actual}");
    let stripe = ffmpeg(&[
        "-xerror",
        "-i",
        path,
        "-an",
        "-vf",
        "fps=30,crop=iw:24:0:0,scale=2:2:flags=area,format=gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    let frames = stripe.chunks_exact(4);
    assert!(frames.len().abs_diff(131) <= 3);
    let change = frames.clone().position(|p| p[0] > 170).expect("missing second scene");
    assert!(change.abs_diff(65) <= 2, "wrong transition frame: {change}");
    assert!(frames.skip(change + 1).all(|p| p[0] > 170));
    let bytes = ffmpeg(&[
        "-xerror", "-i", path, "-map", "0:a:0", "-vn", "-ac", "1", "-ar", "8000", "-f", "f32le", "-",
    ]);
    let audio: Vec<_> = bytes.chunks_exact(4).map(|p| f32::from_le_bytes(p.try_into().unwrap())).collect();
    assert!(audio.len().abs_diff(34880) < 720);
    assert!(audio.iter().all(|v| v.is_finite() && v.abs() < 1.));
    for (at, expected_hz) in [(8000, 440), (24000, 880)] {
        let signal = &audio[at..at + 4000];
        let hz = 2 * signal.windows(2).filter(|p| p[0] < 0. && p[1] >= 0.).count();
        let rms = (signal.iter().map(|x| x * x).sum::<f32>() / signal.len() as f32).sqrt();
        let db = 20. * (rms * std::f32::consts::SQRT_2 / 0.04).log10();
        println!("tone={hz}Hz gain={db:.2}dB");
        assert!(hz.abs_diff(expected_hz) <= 6 && (db - 8.).abs() < 0.8);
    }
    let silence = &audio[16800..18080]; // 2.10s..2.26s, crossing the actual join
    assert!(silence.iter().all(|x| x.abs() < 0.005));
    println!("decoded={path} duration={actual:.3}s transition_frame={change}");
}

#[test]
#[ignore = "isolated scratch profile, single test process and local FFmpeg required"]
fn director_clicks_analyze_undo_restart_and_decode() {
    let dir = scratch();
    store::set_neural(false, true);
    let mut ed = editor(&dir);
    let source = fs::read(&ed.e.path).unwrap();
    settled(&mut ed);
    let baseline = stamp(&ed.e);
    let words = ed.e.words.clone();
    let history = ed.undo.len();

    direct(&mut ed, true);
    assert_eq!(ed.undo.len(), history + 1);
    click(&mut ed, "Отменить");
    assert_eq!(ed.undo.len(), history);
    assert_eq!(ed.redo.len(), 1);
    assert_eq!(stamp(&ed.e), baseline);
    assert_eq!(ed.verified_words(), words.as_slice());
    assert!(ed.e.subs.is_empty() && ed.e.ranges.is_empty() && ed.e.volume == 1.);
    println!("single undo restored trim, selected voice, volume, ranges and captions");

    // Re-open with a changed selection. Redo or a stale report would keep the captions.
    direct(&mut ed, false);
    assert_eq!(ed.undo.len(), history + 1);
    assert!(ed.redo.is_empty());
    assert_eq!(ed.verified_words(), words.as_slice());
    ed.stop_player();
    render_and_check(&ed, &dir);
    assert!(fs::read(&ed.e.path).unwrap() == source, "source media changed during editing");
}
