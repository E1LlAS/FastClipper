use super::{
    keys::{Curve, Key, Param, Target},
    *,
};
use crate::{
    edit::{Banner, BlurRegion, Text},
    ff,
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let dir = std::env::var_os("FC_PROFILE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("fc-editor-test-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn pair(e: &mut Edit, target: Target, param: Param, a: f64, b: f64) {
    for (at, value) in [(0., a), (0.5, b)] {
        e.studio.put_key(
            target,
            param,
            Key {
                at,
                value,
                curve: Curve::Smooth,
            },
        );
    }
}
#[test]
fn editor_graph_renders_animation_and_timed_redaction() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let dir = Scratch::new();
    let path = dir.0.join("source.mkv").to_string_lossy().into_owned();
    let source = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=white:size=160x96:r=30:duration=1",
        "-c:v",
        "ffv1",
        "-threads",
        "1",
        &path,
    ]);
    assert!(
        ff::ok(&source),
        "{}",
        String::from_utf8_lossy(&source.stderr)
    );
    let image = dir.0.join("banner.png");
    image::RgbaImage::from_pixel(32, 32, image::Rgba([0, 0, 0, 255]))
        .save(&image)
        .unwrap();
    let file = image.to_string_lossy().into_owned();
    let mut e = Edit {
        path: path.clone(),
        mode: "frame".into(),
        size: (160, 96),
        dur: 1.,
        a: 0.,
        b: 1.,
        has_audio: false,
        ..Default::default()
    };
    e.banners.push(Banner {
        path: file.clone(),
        x: 0.2,
        y: 0.8,
        w: 0.16,
        t: 0.,
        d: 1.,
        max: 1.,
        video: false,
        pause: false,
        aspect: 1.,
        anim: "Без анимации".into(),
        out: "Без анимации".into(),
        vol: 0.,
        sound: false,
        blur: false,
        chroma: None,
    });
    e.blurs.push(BlurRegion {
        rect: [0.05, 0.06, 0.4, 0.35],
        strength: 65.,
        feather: false,
        auto: false,
        review: false,
        at: 0.,
        length: None,
    });
    if let Some(font) = crate::paint::available()
        .into_iter()
        .find(|f| crate::paint::font(f).is_some())
    {
        e.texts.push(Text {
            chat: None,
            text: "A".into(),
            font,
            size: 42.,
            color: "Белый".into(),
            x: 0.4,
            y: 0.15,
            anim: "Без анимации".into(),
            out: "Без анимации".into(),
            at: 0.,
            length: None,
        });
        pair(&mut e, Target::Label(0), Param::X, -10., 10.);
    }
    pair(&mut e, Target::Frame(0), Param::Opacity, 100., 55.);
    pair(&mut e, Target::Banner(0), Param::X, 0., 60.);
    pair(&mut e, Target::Blur(0), Param::Strength, 2., 100.);
    e.studio.privacy.style = privacy::Style::Fill;
    e.studio
        .privacy
        .areas
        .push(privacy::Area::custom([0.38, 0.4, 0.62, 0.6], 0.2, 0.7));
    let (graph, inputs, _) = e
        .try_graph_studio(&dir.0, &[Some(file)], &AtomicBool::new(false), &|_| {})
        .unwrap();
    let mut args = vec!["-filter_complex_threads", "1", "-i", &path];
    args.extend(inputs.iter().map(String::as_str));
    args.extend([
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-an",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    let output = ff::run(&args);
    assert!(
        ff::ok(&output),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout.len(), 30 * 160 * 96);
    let sample = |f: usize, x: usize, y: usize| output.stdout[(f * 96 + y) * 160 + x];
    assert!(sample(0, 80, 48) > 230);
    assert!(sample(8, 80, 48) < 15 && sample(19, 80, 48) < 15);
    assert!((105..165).contains(&sample(25, 80, 48)));
    assert!(sample(0, 32, 77) < 20 && sample(0, 128, 77) > 210);
    assert!(sample(25, 128, 77) < 20 && sample(25, 32, 77) > 100);
}

#[test]
fn animated_volume_uses_trimmed_source_clock_and_keeps_sample_count() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let mut e = Edit {
        dur: 4.,
        a: 1.,
        b: 2.,
        has_audio: true,
        ..Default::default()
    };
    for (at, value) in [(1., 100.), (1.5, 0.)] {
        e.studio.put_key(
            Target::Sound,
            Param::Volume,
            Key {
                at,
                value,
                curve: Curve::Linear,
            },
        );
    }
    let mut graph = "[0:v]null[v]".to_string();
    let mut map = String::new();
    e.studio_audio(&mut graph, &mut map).unwrap();
    let output = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=size=16x16:d=1[out0];aevalsrc=0.5:s=44100:d=1[out1]",
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-f",
        "null",
        "-",
        "-map",
        &map,
        "-f",
        "f32le",
        "-",
    ]);
    assert!(
        ff::ok(&output),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout.len(), 4 * 44100);
    let sample = |i: usize| f32::from_le_bytes(output.stdout[4 * i..4 * i + 4].try_into().unwrap());
    assert!((sample(0) - 0.5).abs() < 0.001);
    assert!((sample(11025) - 0.25).abs() < 0.001);
    assert!(sample(22051).abs() < 0.001);
}

#[test]
#[ignore = "uses the pinned local CPU/GPU model and isolated synthetic fixture"]
fn voice_cache_round_trip_and_interval_edges() {
    let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"));
    assert!(models::Model::Voice.verify());
    let e = Edit {
        path: root.join("fixture.mp4").to_string_lossy().into_owned(),
        dur: 2.,
        a: 0.,
        b: 2.,
        has_audio: true,
        ..Default::default()
    };
    let stop = AtomicBool::new(false);
    let step = |text| eprintln!("{text}");
    let work = Work {
        stop: &stop,
        step: &step,
        start: Instant::now(),
    };
    let mut mix = stems::separate(&e, 0.25, 1.75, &work).unwrap();
    mix.validate(&e).unwrap();
    assert_eq!(mix, stems::separate(&e, 0.25, 1.75, &work).unwrap());
    mix.voice = 0.;
    let filter = mix.filter(0., 2.).unwrap().unwrap();
    let output = ff::run(&[
        "-i", &e.path, "-af", &filter, "-vn", "-t", "2", "-ac", "2", "-ar", "44100", "-f", "f32le",
        "-",
    ]);
    assert!(
        ff::ok(&output),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout.len(), 2 * 8 * 44100);
    assert!(
        output
            .stdout
            .chunks_exact(4)
            .all(|p| f32::from_le_bytes(p.try_into().unwrap()).is_finite())
    );
    let rms = |a: usize, b: usize| {
        output.stdout[a * 8..b * 8]
            .chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()).abs())
            .sum::<f32>()
            / (2 * (b - a)) as f32
    };
    assert!(rms(2000, 8000) > 0.01 && rms(80000, 84000) > 0.01);
    assert!(rms(14000, 76000) < 0.0001);
}

#[test]
#[ignore = "uses the pinned local person and portrait models and an isolated public detector fixture"]
fn choose_one_of_several_people_and_matte_only_that_region() {
    let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"));
    assert!(models::Model::Person.verify() && models::Model::Portrait.verify());
    let mut e = Edit {
        path: root.join("people.mp4").to_string_lossy().into_owned(),
        mode: "frame".into(),
        size: (648, 864),
        dur: 1.,
        a: 0.,
        b: 1.,
        has_audio: false,
        ..Default::default()
    };
    let stop = AtomicBool::new(false);
    let step = |text| eprintln!("{text}");
    let work = Work {
        stop: &stop,
        step: &step,
        start: Instant::now(),
    };
    let settings = follow::Settings {
        focus: follow::Focus::Torso,
        ..Default::default()
    };
    let picks = follow::candidates(&e, 0, 0.3, &settings, &work).unwrap();
    assert!(picks.boxes.len() >= 2, "expected multiple people");
    let i = picks
        .boxes
        .iter()
        .position(|b| b[0] > 0.01 && b[2] < 0.99)
        .unwrap_or(0);
    let motion = follow::analyze(&e, &picks, i, 0., 0.6, &settings, &work).unwrap();
    let first = motion.at(0.).unwrap();
    let last = motion.at(0.5).unwrap();
    assert!(first.iter().zip(last).all(|(a, b)| (a - b).abs() < 0.06));
    let person = picks.boxes[i];
    let mut rect = person;
    rect[3] = rect[1] + (rect[3] - rect[1]) * 0.62;
    e.crop = Some(rect);
    let options = portrait::Options {
        quality: 0,
        ..Default::default()
    };
    let cutout = portrait::remove(&e, 0, 0., 0.3, &options, &work).unwrap();
    cutout.validate().unwrap();
    let mut reader = portrait::MatteReader::open(&cutout).unwrap();
    for at in [0., 0.16, 0.06] {
        let matte = reader.get(&cutout, at).unwrap();
        assert!(matte.alpha.iter().any(|a| *a > 150) && matte.alpha.iter().any(|a| *a < 75));
    }
    drop(reader);
    let source = ff::run(&[
        "-i",
        &e.path,
        "-frames:v",
        "1",
        "-vf",
        "scale=144:192",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-",
    ]);
    assert!(ff::ok(&source));
    let frame = (144, 192, source.stdout);
    let mut preview = render::Renderer::new(true).unwrap();
    let mut export = render::Renderer::new(false).unwrap();
    let mut previous = None;
    use portrait::Background::*;
    for (bg, path) in [
        (Transparent, ""),
        (Color, ""),
        (Blur, ""),
        (Image, "ocr.png"),
        (Video, "fixture.mp4"),
    ] {
        let mut c = cutout.clone();
        c.options.bg = bg;
        c.options.file = root.join(path).to_string_lossy().into_owned();
        c.options.color = [71, 137, 231];
        c.options.padding = 3.;
        c.options.outline = 2.;
        e.studio.cutouts = vec![c];
        let saved = render::Scene::new(&e, 0.12, (144, 192), false);
        let shown = render::Scene::new(&e, 0.12, (144, 192), true);
        let a = preview.frame(&shown, &frame, None, &stop).unwrap();
        let b = export.frame(&saved, &frame, None, &stop).unwrap();
        assert!(a == b, "preview/export mismatch for {bg:?}");
        if let Some(last) = previous {
            assert!(a != last, "background unchanged for {bg:?}");
        }
        previous = Some(a);
    }
}

#[test]
#[ignore = "uses a 23 s isolated speech synthesizer fixture over a 617 Hz probe tone"]
fn speech_across_three_mdx_chunks_stays_aligned_on_seek() {
    let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"));
    assert!(models::Model::Voice.verify());
    let e = Edit {
        path: root.join("voice.mp4").to_string_lossy().into_owned(),
        dur: 23.,
        a: 0.,
        b: 23.,
        has_audio: true,
        ..Default::default()
    };
    let work = Work {
        stop: &AtomicBool::new(false),
        step: &|text| eprintln!("{text}"),
        start: Instant::now(),
    };
    let mix = stems::separate(&e, 0., 23., &work).unwrap();
    mix.validate(&e).unwrap();
    let decode = |start: usize, len: usize, filter: &str| {
        let seek = start.to_string();
        let duration = len.to_string();
        let mut args = Vec::new();
        if start > 0 {
            args.extend(["-ss", seek.as_str()]);
        }
        args.extend([
            "-i", &e.path, "-af", filter, "-vn", "-t", &duration, "-ac", "1", "-ar", "44100", "-f",
            "f32le", "-",
        ]);
        let output = ff::run(&args);
        assert!(
            ff::ok(&output),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout.len(), len * 44100 * 4);
        output
            .stdout
            .chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()) as f64)
            .collect::<Vec<_>>()
    };
    let original = decode(0, 23, "anull");
    let vocal = decode(0, 23, &mix.filter(0., 23.).unwrap().unwrap());
    let seek = decode(9, 4, &mix.filter(9., 13.).unwrap().unwrap());
    // The edit preview may start inside a cross-fade. No inserted
    // samples or time shift at a seek or at either MDX boundary.
    let max_error = seek
        .iter()
        .zip(&vocal[9 * 44100..])
        .map(|(x, y)| (x - y).abs())
        .fold(0., f64::max);
    assert!(max_error < 1e-4, "seek peak error {max_error}");
    let amplitude = |data: &[f64]| {
        let w = std::f64::consts::TAU * 617. / 44100.;
        let (mut a, mut b) = (0., 0.);
        for (i, s) in data.iter().enumerate() {
            let (sin, cos) = (w * i as f64).sin_cos();
            a += s * sin;
            b += s * cos;
        }
        2. * a.hypot(b) / data.len() as f64
    };
    let (a, b) = (amplitude(&original), amplitude(&vocal));
    let rms = (vocal.iter().map(|x| x * x).sum::<f64>() / vocal.len() as f64).sqrt();
    eprintln!(
        "617 Hz amplitude {a:.6} → {b:.6}, voice RMS {rms:.6}, seek peak error {max_error:.7}"
    );
    assert!(a > 0.02 && b < a * 0.8 && rms > 0.005);
    for boundary in [447 * 1024, 894 * 1024] {
        assert!((vocal[boundary] - vocal[boundary - 1]).abs() < 0.1);
    }
}

#[test]
#[ignore = "uses isolated synthetic OCR video and Windows OCR"]
fn privacy_scan_maps_video_and_round_trips_only_geometry() {
    use privacy::Kind;
    let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"));
    let e = Edit {
        path: root.join("fixture.mp4").to_string_lossy().into_owned(),
        mode: "frame".into(),
        size: (1280, 720),
        dur: 2.,
        a: 0.,
        b: 2.,
        ..Default::default()
    };
    let work = Work {
        stop: &AtomicBool::new(false),
        step: &|text| eprintln!("{text}"),
        start: Instant::now(),
    };
    let results = privacy::scan(&e, 0.25, 1.25, &privacy::Options::default(), &work).unwrap();
    for kind in [Kind::Email, Kind::Phone, Kind::Ip, Kind::Bank] {
        assert!(
            results
                .iter()
                .any(|a| a.kind == kind && a.active(0.75).is_some()),
            "missing {kind:?}"
        );
    }
    assert!(
        results
            .iter()
            .all(|a| a.from >= 0.25 && a.to <= 1.25 && a.active(1.3).is_none())
    );
    let json = serde_json::to_string(&results).unwrap();
    let restored: Vec<privacy::Area> = serde_json::from_str(&json).unwrap();
    assert_eq!(results.len(), restored.len());
    assert!(!json.contains('@'));
}

#[path = "motion_qa.rs"]
mod motion_qa;
