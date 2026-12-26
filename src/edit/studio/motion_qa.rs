//! Optional local motion benchmarks. Only explicit test profiles are used.
//! walk.mp4 is a 540x276 crop (192,80) of the first 8 seconds of OpenCV
//! vtest.avi. sign.mp4 is the first 4 s of the Xiph Silent CIF test sequence,
//! with a -0.13 brightness step between 1.25s and 2.25s.
use super::*;

fn sample(name: &str, size: (u32, u32), duration: f64) -> Edit {
    let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    assert!(root.starts_with(std::env::temp_dir()));
    let file = root.join(name);
    assert!(file.is_file());
    Edit {
        path: file.to_string_lossy().into_owned(),
        mode: "frame".into(),
        size,
        dur: duration,
        a: 0.,
        b: duration,
        has_audio: false,
        ..Default::default()
    }
}

#[test]
#[ignore = "uses the public OpenCV crossing sample and the pinned YOLOX model"]
fn track_while_pedestrians_overlap() {
    let e = sample("walk.mp4", (540, 276), 8.);
    let stop = AtomicBool::new(false);
    let work = Work {
        stop: &stop,
        step: &|_| {},
        start: Instant::now(),
    };
    let settings = follow::Settings {
        focus: follow::Focus::Body,
        automatic: false,
        zoom: 260.,
        dead: 2.,
        sensitivity: 92.,
        ..Default::default()
    };
    let picks = follow::candidates(&e, 0, 0.2, &settings, &work).unwrap();
    eprintln!("Initial rectangles {:?}", picks.boxes);
    let choice = picks
        .boxes
        .iter()
        .position(|b| b[0] > 0.70 && b[1] > 0.45)
        .expect("rightmost walker");
    let track = follow::analyze(&e, &picks, choice, 0., 8., &settings, &work).unwrap();
    // Manually marked torso centres in 320x164 reference frames. Transient
    // occlusion behind the sign at 2-3 s is intentionally part of this test.
    let target = [
        (271, 120),
        (241, 120),
        (210, 119),
        (176, 117),
        (150, 111),
        (134, 109),
        (134, 106),
        (145, 96),
        (155, 86),
        (157, 79),
        (146, 76),
        (121, 75),
        (101, 76),
        (81, 76),
        (60, 76),
        (48, 76),
    ];
    let mut hits = 0;
    let mut peak_step = 0.0_f64;
    let mut previous: Option<[f64; 4]> = None;
    for tick in 0..80 {
        let r = track.at(tick as f64 / 10.).unwrap();
        if let Some(last) = previous {
            peak_step = peak_step.max((r[0] - last[0]).abs());
        }
        previous = Some(r);
    }
    for (i, (x, y)) in target.iter().enumerate() {
        let at = i as f64 * 0.5 + 0.2;
        let r = track.at(at).unwrap();
        let px = *x as f64 / 320.;
        let py = *y as f64 / 164.;
        let inside = (r[0]..=r[2]).contains(&px) && (r[1]..=r[3]).contains(&py);
        hits += usize::from(inside);
        eprintln!(
            "{at:.2}s expected {px:.3},{py:.3} view {:.3},{:.3} inside={inside}",
            (r[0] + r[2]) * 0.5,
            (r[1] + r[3]) * 0.5
        );
    }
    eprintln!("walk hits={hits}/{} peak_step={peak_step:.4}", target.len());
    assert!(hits >= 14 && peak_step < 0.15);
}

#[test]
#[ignore = "uses the Xiph Silent motion sample plus the pinned MODNet model"]
fn signer_motion_hair_hands_and_lighting_step() {
    let e = sample("sign.mp4", (352, 288), 4.);
    let stop = AtomicBool::new(false);
    let work = Work {
        stop: &stop,
        step: &|_| {},
        start: Instant::now(),
    };
    let cutout = portrait::remove(
        &e,
        0,
        0.,
        4.,
        &portrait::Options {
            quality: 0,
            ..Default::default()
        },
        &work,
    )
    .unwrap();
    cutout.validate().unwrap();
    let mut reader = portrait::MatteReader::open(&cutout).unwrap();
    let mut face = 0;
    let mut hair = 0;
    let mut clear = 0;
    for tick in 0..40 {
        let m = reader.get(&cutout, tick as f64 * 0.1).unwrap();
        let sample =
            |x: usize, y: usize| m.alpha[(m.height * y / 210) * m.width + m.width * x / 256];
        face += usize::from(sample(120, 58) > 180 && sample(120, 130) > 175);
        hair += usize::from(sample(124, 29) > 120 || sample(105, 65) > 120);
        clear += usize::from(sample(12, 66) < 45 && sample(235, 130) < 45);
    }
    // Visible hand or foreground arm anchors during three different gestures.
    let mut hits = 0;
    for (at, x, y) in [
        (0.75, 96, 59),
        (1.25, 99, 95),
        (1.75, 95, 115),
        (2.25, 97, 135),
        (2.75, 83, 120),
        (3.25, 122, 98),
    ] {
        let m = reader.get(&cutout, at).unwrap();
        let a = m.alpha[(m.height * y / 210) * m.width + m.width * x / 256];
        eprintln!("gesture {at}s: alpha={a}");
        hits += usize::from(a > 128);
    }
    eprintln!("foreground={face}/40 hair={hair}/40 background={clear}/40 gestures={hits}/6");
    assert!(face >= 38 && hair >= 34 && clear >= 38 && hits >= 5);
}
