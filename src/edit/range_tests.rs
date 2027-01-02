use super::*;

#[test]
fn export_distinguishes_a_short_input_from_a_short_edit() {
    let mut e = Edit {
        dur: 0.47,
        a: 0.,
        b: 0.47,
        ..Default::default()
    };
    assert!(e.check_export_length().unwrap_err().starts_with("Исходник"));
    e.dur = 5.;
    assert!(e.check_export_length().unwrap_err().starts_with("После обрезки"));
    e.b = 0.5;
    assert!(e.check_export_length().is_ok());
    e.b = f64::NAN;
    assert!(e.check_export_length().is_err());
}

#[test]
fn fill_preview_and_export_share_pixel_bounds_without_moving_the_pan_control() {
    let mut e = Edit {
        size: (320, 180),
        fill_x: 0.63,
        shape: FrameShape::Rounded,
        ..Default::default()
    };
    let uv = [150. / 320., 0., 250. / 320., 1.];
    for placed in [false, true] {
        e.set_placement(0, placed.then_some([0.5, 0.5, 0.9]));
        let regions = e.regions_at(720., 1280., 0.);
        assert!(regions.iter().any(|(_, s)| matches!(s,Src::Frame(r) if *r==uv)));
        assert!(regions.iter().any(|(_, s)| matches!(s,Src::Mirror(r) if *r==uv)));
        assert_eq!(e.px(e.fill_rect()), "crop=100:180:150:0");
        assert_eq!(e.fill_x, 0.63);
    }
    e.fill_x = 0.632; // 151.615 px is the same chroma-aligned sample as 150.975.
    assert_eq!(e.px(e.fill_rect()), "crop=100:180:150:0");
    e.fill_x = 0.635;
    assert_eq!(e.px(e.fill_rect()), "crop=100:180:152:0");
    e.set_placement(0, None);
    e.shape = FrameShape::Rect;
    for (mode, size, canvas) in [
        ("wide", (320, 180), (1920, 1080)),
        ("wide", (1920, 1080), (1920, 1080)),
        ("frame", (640, 360), (640, 360)),
        ("fill", (360, 640), (1080, 1920)),
    ] {
        e.mode = mode.into();
        e.size = size;
        assert_eq!(e.out_size(), canvas);
        let (w, h) = (canvas.0 as f32, canvas.1 as f32);
        let regions = e.regions_at(w, h, 0.);
        assert!(
            regions
                .iter()
                .any(|(dst, s)| *dst == [0., 0., w, h] && matches!(s,Src::Frame(r) if *r==[0.,0.,1.,1.]))
        );
    }
}

#[test]
#[ignore = "тест выбора аудиодорожки в реальном FFmpeg"]
fn export_uses_selected_audio_track_not_first_track() {
    let dir = std::env::temp_dir().join(format!("fc_voices_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("two-voices.mp4");
    let done = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x180:r=30:d=2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=880:duration=2",
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-map",
        "2:a:0",
        "-metadata:s:a:0",
        "language=rus",
        "-metadata:s:a:1",
        "language=eng",
        "-disposition:a:0",
        "default",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-c:a",
        "aac",
        &input.to_string_lossy(),
    ]);
    assert!(ff::ok(&done), "{}", ff::err_text(&done));
    let (mut ed, voices) = Edit::open_with_voices(&input.to_string_lossy());
    assert_eq!(voices.len(), 2);
    assert!(voices[0].default);
    ed.audio_track = Some(1);
    for format in crate::store::ExportFormat::ALL {
        let output = dir.join(format!("chosen-voice.{}", format.extension()));
        ed.export(&output).unwrap();
        let decoded = ff::run(&[
            "-ss",
            "0.20",
            "-i",
            &output.to_string_lossy(),
            "-map",
            "0:a:0",
            "-t",
            "0.50",
            "-ar",
            "8000",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "-",
        ]);
        assert!(ff::ok(&decoded), "{}", ff::err_text(&decoded));
        let samples: Vec<_> = decoded
            .stdout
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect();
        let rising = samples.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count();
        let hz = 8000. * rising as f64 / samples.len() as f64;
        assert!((hz - 880.).abs() < 5., "дорожка: {hz:.2} Гц");
        let bytes = std::fs::read(&output).unwrap();
        match format {
            crate::store::ExportFormat::Mkv => assert!(bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])),
            crate::store::ExportFormat::Mov => assert_eq!(&bytes[4..12], b"ftypqt  "),
            _ => assert_eq!(&bytes[4..8], b"ftyp"),
        }
        std::fs::OpenOptions::new()
            .write(true)
            .open(&output)
            .unwrap()
            .set_len(bytes.len() as u64 - 1)
            .unwrap();
        assert!(!ff::complete_container(&output, &std::sync::atomic::AtomicBool::new(false)));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn background_height_is_valid_on_both_preview_and_render_paths() {
    for h in [0,1,633,634,1920,2000,u32::MAX] {
        let ed = Edit {sdvg:true,sdvg_h:h,mode:"fill".into(),..Default::default()};
        let (top, bottom) = ed.sdvg_box(1920.);
        assert!(ed.main_h() > 0 && ed.main_h().is_multiple_of(2));
        assert_eq!(ed.main_h() as f32 + bottom - top, 1920.);
    }
}

#[test]
#[ignore = "Локальный FFmpeg. Проверка последнего кадра в обеих компоновках"]
fn stock_video_does_not_consume_the_final_source_frame() {
    let dir = crate::live::SessionDir::new("stock-clock").unwrap();
    let bg = dir.0.join("stock.mp4");
    let r = ff::run(&["-f","lavfi","-i","color=red:s=160x90:r=30:d=1",
        "-c:v","libx264","-preset","ultrafast",bg.to_str().unwrap()]);
    assert!(ff::ok(&r),"{}",ff::err_text(&r));
    for (rate, top) in [(30,false), (15,true)] {
        let src = dir.0.join(format!("src{rate}.mp4"));
        // Only the very last source frame is white. A padded penultimate
        // frame cannot satisfy this check, even if the duration is right.
        let filter = format!("color=black:s=320x180:r={rate}:d=3,drawbox=c=white:t=fill:enable='eq(n,{})'", rate*3-1);
        let r = ff::run(&["-f","lavfi","-i",&filter,"-c:v","libx264","-preset","ultrafast",src.to_str().unwrap()]);
        assert!(ff::ok(&r),"{}",ff::err_text(&r));
        let mut ed = Edit::open(src.to_str().unwrap());
        ed.mode="fill".into();
        ed.sdvg=true;
        ed.stock=Some(bg.to_string_lossy().into_owned());
        ed.sdvg_top=top;
        ed.sdvg_h=634;
        ed.b=3.;
        let out=dir.0.join(format!("clip{rate}.mp4"));
        ed.export(&out).unwrap();
        let data=ff::run(&["-i",out.to_str().unwrap(),"-vf","scale=2:4:flags=neighbor",
            "-fps_mode","passthrough","-f","rawvideo","-pix_fmt","rgb24","-"]);
        assert!(ff::ok(&data),"{}",ff::err_text(&data));
        let frames=data.stdout.as_chunks::<24>().0;
        assert_eq!(frames.len(),90,"input fps {rate}");
        let (main,stock)=if top {(18,0)} else {(0,18)};
        assert!(frames[0][main]<25);
        assert!(frames[89][main..main+3].iter().all(|v|*v>224),"lost last frame at {rate} fps");
        assert!(frames.iter().all(|f| f[stock]>200 && f[stock+1]<40));
    }
}

#[test]
#[ignore = "Двухминутный экспорт с FFmpeg и ffprobe"]
fn export_two_minutes_with_looping_background() {
    let dir = std::env::temp_dir().join(format!("fc_loop_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("source.mp4");
    let bg = dir.join("stock.mp4");
    for (path, src) in [
        (&input, "color=navy:s=1280x720:r=30:d=120"),
        (&bg, "testsrc2=s=160x90:r=30:d=3"),
    ] {
        let r = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            src,
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440",
            "-shortest",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            &path.to_string_lossy(),
        ]);
        assert!(ff::ok(&r), "{}", ff::err_text(&r));
    }
    let mut ed = Edit::open(&input.to_string_lossy());
    ed.mode = "fill".into();
    ed.sdvg = true;
    ed.stock = Some(bg.to_string_lossy().into_owned());
    ed.sdvg_h = 640;
    ed.b = 120.;
    let out = dir.join("result.mp4");
    ed.export(&out).unwrap();
    let (duration, size, audio) = ff::probe(&out.to_string_lossy());
    assert_eq!(size, (1080, 1920));
    assert!(audio && (duration - 120.).abs() < 0.1, "{duration} audio={audio}");
    let last = ff::run(&[
        "-ss",
        "119.9",
        "-i",
        &out.to_string_lossy(),
        "-frames:v",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        "-",
    ]);
    assert_eq!(last.stdout.len(), 1080 * 1920);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn blur_times_geometry_and_preset_round_trip() {
    let mut edit: Edit = serde_json::from_str(r#"{"b":3.0,"dur":3.0}"#).unwrap();
    let old: Preset = serde_json::from_str(r#"{"name":"old"}"#).unwrap();
    assert!(old.blurs.is_empty() && edit.blurs.is_empty());
    assert!(old.track_order.is_empty() && edit.track_order.is_empty());
    assert_eq!(edit.video_tracks(), vec![VideoTrack::Subs]);
    let mut area = BlurRegion {
        auto: false,
        review: false,
        feather: false,
        rect: [-0.5, 0.1, 0.5, 1.1],
        strength: 150.,
        at: -0.5,
        length: Some(1.25),
    };
    assert_eq!(area.pixel_rect(320, 180), Some([0, 18, 160, 180]));
    assert_eq!(area.radius(1080, 1920), 60);
    assert_eq!(visible_interval(area.at, area.length, 3.), Some((0., 0.75)));
    assert_eq!(visible_interval(-3., Some(2.), 3.), None);
    assert_eq!(visible_interval(3., None, 3.), None);
    assert_eq!(visible_interval(2., Some(9.), 3.), Some((2., 3.)));
    edit.blurs.push(area.clone());
    edit.track_order = vec![
        VideoTrack::Blur(0),
        VideoTrack::Blur(0),
        VideoTrack::Banner(1),
        VideoTrack::Text(3),
    ];
    assert_eq!(edit.video_tracks(), vec![VideoTrack::Blur(0), VideoTrack::Subs]);
    area.rect = [0.8, 0., 0.4, 1.];
    assert_eq!(area.pixel_rect(320, 180), None);
    area.rect = [0., f64::NAN, 1., 1.];
    assert_eq!(area.pixel_rect(320, 180), None);
    area.rect = [0., 0., 2. / 320., 1.];
    assert_eq!(area.radius(320, 180), 0);
    area.rect = [0., 0., 4. / 320., 1.];
    assert_eq!(area.radius(320, 180), 1);
    let saved: Edit = serde_json::from_str(&serde_json::to_string(&edit).unwrap()).unwrap();
    let preset: Preset =
        serde_json::from_str(&serde_json::to_string(&saved.to_preset("blur")).unwrap()).unwrap();
    let mut reopened = Edit::default();
    reopened.apply_preset(&preset);
    assert_eq!(reopened.blurs, edit.blurs);
    assert_eq!(reopened.video_tracks(), edit.video_tracks());
}

#[test]
fn pause_at_start_keeps_censored_tail_after_silence() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let mut e = Edit {
        mode: "frame".into(),
        size: (160, 90),
        b: 1.0,
        dur: 1.0,
        has_audio: true,
        ..Default::default()
    };
    e.ranges.push(Range {
        t0: -0.2,
        t1: 0.02,
        cut: false,
        beep: crate::censor::DEFAULT,
        sound: crate::censor::Sound::Low,
    });
    e.banners.push(Banner {
        path: String::new(),
        x: 0.5,
        y: 0.5,
        w: 0.1,
        t: 0.0,
        d: 0.5,
        max: 60.,
        video: false,
        pause: true,
        aspect: 1.,
        anim: "Без анимации".into(),
        out: "Без анимации".into(),
        vol: 0.,
        sound: false,
        blur: false,
        chroma: None,
    });
    let (graph, _, audio) = e.graph(&std::env::temp_dir(), &[None]);
    let source = "color=s=160x90:r=30:d=1[out0];aevalsrc=0.25:s=48000:d=1[out1]";
    // Keep both graph outputs scheduled. FFmpeg 7.1 can assert with
    // a nullsink in this fixture when just its PCM output is mapped.
    let result = ff::run(&[
        "-filter_complex_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        source,
        "-filter_complex",
        &graph,
        "-map",
        &audio,
        "-f",
        "f32le",
        "-",
        "-map",
        "[v]",
        "-f",
        "null",
        "-",
    ]);
    assert!(ff::ok(&result), "{}", ff::err_text(&result));
    let pcm: Vec<_> = result
        .stdout
        .chunks_exact(4)
        .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
        .collect();
    assert_eq!(pcm.len(), 72_000);
    assert!(pcm[..24_000].iter().all(|v| v.abs() < 1e-6));
    let peak = pcm[24_000..24_960].iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    assert!((0.115..0.119).contains(&peak), "{peak}");
    assert!((pcm[25_000] - 0.25).abs() < 1e-6);
}

#[test]
fn wide_output_fits_original() {
    let e = Edit {
        mode: "wide".into(),
        size: (320, 240),
        a: 0.,
        b: 1.,
        dur: 1.,
        has_audio: false,
        ..Default::default()
    };
    assert_eq!(e.out_size(), (1920, 1080));
    assert_eq!(e.regions(1920., 1080.)[1].0, [240., 0., 1680., 1080.]);
    if ff::ffmpeg().is_none() {
        return;
    }
    let (graph, _, _) = e.graph(&std::env::temp_dir(), &[]);
    let result = ff::run(&[
        "-filter_complex_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x240:r=5:d=1",
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-frames:v",
        "1",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert!(ff::ok(&result), "{}", String::from_utf8_lossy(&result.stderr));
    assert_eq!(result.stdout.len(), 1920 * 1080);
}

#[test]
fn many_masks_share_one_track_and_follow_motion() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let work = std::env::temp_dir().join(format!("fc_masks_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&work).unwrap();
    let e = Edit {
        mode: "frame".into(),
        size: (160, 96),
        a: 0.,
        b: 3.,
        dur: 3.,
        has_audio: false,
        blurs: (0..48)
            .map(|i| BlurRegion {
                rect: if i < 24 {
                    [0.1, 0.2, 0.4, 0.8]
                } else {
                    [0.6, 0.2, 0.9, 0.8]
                },
                at: 0.4 + i as f64 / 30.,
                length: Some(1. / 30.),
                strength: 100.,
                auto: false,
                review: false,
                feather: true,
            })
            .collect(),
        ..Default::default()
    };
    let (graph, inputs, _) = e.graph(&work, &[]);
    assert_eq!(graph.matches("boxblur").count(), 1, "{graph}");
    let mut args = vec![
        "-filter_complex_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=160x96:r=30:d=3,geq=lum='if(mod(X,2),235,16)':cb=128:cr=128",
    ];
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
    let result = ff::run(&args);
    let _ = std::fs::remove_dir_all(&work);
    assert!(ff::ok(&result), "{}", String::from_utf8_lossy(&result.stderr));
    let px = |f: usize, x: usize| result.stdout[(f * 96 + 48) * 160 + x];
    assert!(
        px(5, 40) < 10
            && px(20, 40) > 100
            && px(20, 120) < 10
            && px(48, 120) > 100
            && px(48, 40) < 10
            && px(70, 120) < 10
    );
}

#[test]
fn soft_mask_fades_after_core_and_stops_with_layer() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let e = Edit {
        mode: "frame".into(),
        size: (96, 96),
        a: 0.,
        b: 1.,
        dur: 1.,
        has_audio: false,
        blurs: vec![BlurRegion {
            rect: [0.25, 0.25, 0.75, 0.75],
            strength: 100.,
            auto: false,
            review: false,
            feather: true,
            at: 0.2,
            length: Some(0.5),
        }],
        ..Default::default()
    };
    let (graph, _, _) = e.graph(&std::env::temp_dir(), &[]);
    let source = "nullsrc=s=96x96:r=30:d=1,geq=lum='if(mod(X,2),235,16)':cb=128:cr=128";
    let result = ff::run(&[
        "-filter_complex_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        source,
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
    assert!(ff::ok(&result), "{}", String::from_utf8_lossy(&result.stderr));
    let px = |f: usize, x: usize| result.stdout[(f * 96 + 48) * 96 + x];
    assert!(px(1, 24) < 5 && px(26, 24) < 5 && px(12, 8) < 5);
    assert!((40..90).contains(&px(12, 16)));
    assert!((110..145).contains(&px(12, 24)));
    assert_eq!(px(12, 24), px(12, 48));
}

#[test]
fn blur_render_clips_to_rectangle_and_obeys_cut_pause_and_speed() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("fc_blur_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let image = dir.join("square.png");
    image::RgbaImage::from_pixel(32, 32, image::Rgba([255; 4]))
        .save(&image)
        .unwrap();
    let mut e = Edit {
        mode: "frame".into(),
        size: (320, 180),
        a: 0.,
        b: 3.,
        dur: 3.,
        speed: 2.,
        has_audio: false,
        ..Default::default()
    };
    e.ranges.push(Range {
        t0: 0.4,
        t1: 0.8,
        cut: true,
        beep: 0.,
        sound: Default::default(),
    });
    e.banners.push(Banner {
        path: image.to_string_lossy().into_owned(),
        x: 0.5,
        y: 0.5,
        w: 0.1,
        t: 1.2,
        d: 0.6,
        max: 60.,
        video: false,
        pause: true,
        aspect: 1.,
        anim: "Без анимации".into(),
        out: "Без анимации".into(),
        vol: 0.,
        sound: false,
        blur: false,
        chroma: None,
    });
    let region = |rect, at, length| BlurRegion {
        auto: false,
        review: false,
        feather: false,
        rect,
        at,
        length: Some(length),
        strength: 100.,
    };
    e.blurs = vec![
        region([0.1, 0.2, 0.6, 0.8], 1., 0.7),
        region([0.4, 0.2, 0.9, 0.8], 1.2, 1.2),
        region([0., 0., 0.2, 0.2], -0.2, 0.5),
        region([0., 0., 4. / 320., 4. / 180.], 0., 3.),
        region([0., 0., 1., 1.], 0.5, 0.2), // полностью вырезано
    ];
    assert_eq!(e.mapped_time(-1.), 0.);
    assert!((e.mapped_time(1.2) - 0.8).abs() < 1e-8);
    assert!((e.mapped_time(1.7) - 1.9).abs() < 1e-8);
    assert!((e.mapped_time(4.) - 3.2).abs() < 1e-8);
    let (graph, inputs, _) = e.graph(&dir, &[Some(e.banners[0].path.clone())]);
    let source = "nullsrc=s=320x180:r=30:d=3,geq=lum='if(mod(floor(X/2),2),230,20)':cb=128:cr=128";
    let mut args = vec!["-filter_complex_threads", "1", "-f", "lavfi", "-i", source];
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
    let result = ff::run(&args);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ff::ok(&result), "{}", String::from_utf8_lossy(&result.stderr));
    let raw = &result.stdout;
    assert!((47 * 320 * 180..=49 * 320 * 180).contains(&raw.len()));
    let px = |f: usize, x: usize, y: usize| raw[(f * 180 + y) * 320 + x];
    let sharp = |f, x, y| px(f, x, y).abs_diff(px(f, x + 2, y)) > 160;
    // Две области пересекаются. С учётом скорости ×2 первая видна
    // с 0,30 до 0,95 с, вторая с 0,40 до 1,30 с. Кадр 16 внутри паузы.
    for (frame, left, right) in [
        (3, true, true),
        (11, false, true),
        (16, false, false),
        (24, false, false),
        (33, true, false),
        (43, true, true),
    ] {
        assert!(sharp(frame, 16, 90) && sharp(frame, 304, 90));
        assert_eq!(sharp(frame, 64, 90), left, "Слева, кадр {frame}");
        assert_eq!(sharp(frame, 240, 90), right, "Справа, кадр {frame}");
        assert_eq!(sharp(frame, 136, 90), left && right, "Пересечение, кадр {frame}");
    }
    assert!(!sharp(3, 32, 20) && sharp(11, 32, 20));
    // Белый баннер поверх двух размытий остаётся непрозрачным до края.
    assert!(px(16, 144, 90) > 240 && px(16, 143, 90) < 160);
}

#[test]
fn text_exit_preserves_legacy_titles_and_short_phrases() {
    let mut t: Text =
        serde_json::from_str(r#"{"text":"слово","font":"","size":60,"color":"Белый","x":0.5,"y":0.5}"#)
            .unwrap();
    assert_eq!(t.out, TEXT_OUTS[0]);
    assert_eq!(t.state(0.99, 1.), Some(TextSt::REST));
    for out in &TEXT_OUTS[1..] {
        t.out = out.to_string();
        for anim in TEXT_ANIMS {
            t.anim = anim.to_string();
            let mid = t.state(0.1, 0.2).unwrap();
            assert_eq!(mid.alpha, 1.);
            assert_eq!(mid.chars, -1);
            assert!(t.state(0.19, 0.2).unwrap().alpha < 1.);
            assert_eq!(t.state(0.2, 0.2).unwrap().alpha, 0.);
        }
        let saved = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<Text>(&saved).unwrap().out, *out);
    }
}

#[test]
#[ignore = "Renders all text exits with FFmpeg"]
fn export_text_exits() {
    let font = paint::available()
        .into_iter()
        .find(|f| f.contains("Arial") && paint::font(f).is_some())
        .or_else(|| paint::available().into_iter().find(|f| paint::font(f).is_some()))
        .unwrap();
    let temp = crate::live::SessionDir::new("text_out").unwrap();
    let count = TEXT_OUTS.len() - 1;
    let duration = count as f64 * 1.6;
    let texts = TEXT_OUTS
        .iter()
        .skip(1)
        .enumerate()
        .map(|(i, out)| Text {
            chat: None,
            text: out.to_string(),
            font: font.clone(),
            size: 96.,
            color: "Белый".into(),
            x: 0.5,
            y: 0.5,
            anim: "Проявляется".into(),
            out: out.to_string(),
            at: i as f64 * 1.6,
            length: Some(1.5),
        })
        .collect();
    let e = Edit {
        mode: "frame".into(),
        size: (640, 360),
        dur: duration,
        b: duration,
        texts,
        has_audio: false,
        ..Default::default()
    };
    let (graph, inputs, _) = e.graph(&temp.0, &[]);
    let source = format!("color=c=0x171323:s=640x360:r=30:d={duration}");
    let mut args = vec!["-filter_complex_threads", "1", "-f", "lavfi", "-i", &source];
    args.extend(inputs.iter().map(String::as_str));
    let path = temp.0.join("exit.mp4");
    args.extend([
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-an",
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "libx264",
        "-threads",
        "2",
        "-crf",
        "16",
        path.to_str().unwrap(),
    ]);
    let result = ff::run(&args);
    assert!(ff::ok(&result), "{}", ff::err_text(&result));
    let decode = ff::run(&[
        "-i",
        path.to_str().unwrap(),
        "-vf",
        "scale=320:180",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert!(ff::ok(&decode));
    let levels: Vec<usize> = decode
        .stdout
        .chunks_exact(320 * 180)
        .map(|p| p.iter().filter(|v| **v > 110).count())
        .collect();
    assert_eq!(levels.len(), count * 48);
    for (i, f) in levels.chunks_exact(48).enumerate() {
        println!("{}: {} {} {} {}", TEXT_OUTS[i + 1], f[27], f[39], f[44], f[45]);
        assert!(f[27] > 50 && f[44] < f[27] / 2 && f[45..].iter().all(|n| *n == 0));
    }
    if let Ok(dest) = std::env::var("FC_EXIT_DEMO") {
        std::fs::copy(path, dest).unwrap();
    }
}

#[test]
fn text_over_blur_renders_only_on_exact_frames() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let Some(font) = paint::available()
        .into_iter()
        .find(|name| paint::font(name).is_some())
    else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("fc_text_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let e = Edit {
        mode: "frame".into(),
        size: (320, 180),
        dur: 1.2,
        b: 1.2,
        has_audio: false,
        blurs: vec![BlurRegion {
            auto: false,
            review: false,
            feather: false,
            rect: [0.25, 0.2, 0.75, 0.8],
            strength: 100.,
            at: 0.,
            length: None,
        }],
        texts: vec![Text {
            chat: None,
            text: "TEST".into(),
            font,
            size: 124.,
            color: "Белый".into(),
            x: 0.5,
            y: 0.5,
            anim: no_anim(),
            out: "Без анимации".into(),
            at: 0.3,
            length: Some(0.6),
        }],
        ..Default::default()
    };
    let (graph, inputs, _) = e.graph(&dir, &[]);
    let source = "nullsrc=s=320x180:r=30:d=1.2,geq=lum='if(mod(floor(X/2),2),230,20)':cb=128:cr=128";
    let mut args = vec!["-filter_complex_threads", "1", "-f", "lavfi", "-i", source];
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
    let result = ff::run(&args);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ff::ok(&result), "{}", String::from_utf8_lossy(&result.stderr));
    assert_eq!(result.stdout.len(), 36 * 320 * 180);
    for (frame, px) in result.stdout.chunks_exact(320 * 180).enumerate() {
        let white = (52..128).any(|y| px[y * 320 + 100..y * 320 + 220].iter().any(|&v| v > 225));
        assert_eq!(white, (9..27).contains(&frame), "Надпись на кадре {frame}");
        assert!(px[90 * 320 + 16].abs_diff(px[90 * 320 + 18]) > 160);
        assert!((105..=150).contains(&px[48 * 320 + 160]));
    }
}

#[test]
fn banner_blur_follows_track_order_on_adjacent_pauses() {
    if ff::ffmpeg().is_none() {
        return;
    }
    let Some(font) = paint::available()
        .into_iter()
        .find(|name| paint::font(name).is_some())
    else {
        return;
    };
    use VideoTrack as V;
    let dir = std::env::temp_dir().join(format!("fc_tracks_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let square = dir.join("square.png");
    image::RgbaImage::from_pixel(32, 32, image::Rgba([255; 4]))
        .save(&square)
        .unwrap();
    let clip = dir.join("tone.mkv");
    let generated = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=white:s=32x32:r=30:d=0.3",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=0.3",
        "-c:v",
        "ffv1",
        "-c:a",
        "pcm_s16le",
        clip.to_str().unwrap(),
    ]);
    assert!(
        ff::ok(&generated),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let banner = |x, pause: bool, video: bool| Banner {
        path: (if video { &clip } else { &square })
            .to_string_lossy()
            .into_owned(),
        x,
        y: 0.5,
        w: 0.05,
        t: if pause { 0.3 } else { 0. },
        d: if pause { 0.3 } else { 1.8 },
        max: 60.,
        video,
        pause,
        aspect: 1.,
        anim: no_anim(),
        out: no_anim(),
        vol: 1.,
        sound: video,
        blur: pause,
        chroma: None,
    };
    let label = |x| Text {
        chat: None,
        text: "TEST".into(),
        font: font.clone(),
        size: 96.,
        color: "Белый".into(),
        x,
        y: 0.2,
        anim: no_anim(),
        out: "Без анимации".into(),
        at: 0.,
        length: None,
    };
    let mut e = Edit {
        mode: "frame".into(),
        size: (320, 180),
        dur: 1.2,
        b: 1.2,
        has_audio: false,
        banners: vec![
            banner(0.1, false, false),
            banner(0.4, true, true),
            banner(0.6, true, false),
            banner(0.9, false, false),
        ],
        texts: vec![label(0.25), label(0.75)],
        subs: vec![Phrase {
            translation: None,
            speaker: 0,
            t0: 0.,
            t1: 1.2,
            text: "SUB".into(),
        }],
        sub: SubStyle {
            font,
            y: 0.8,
            anim: no_anim(),
            size: 86.,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        e.video_tracks(),
        vec![
            V::Banner(3),
            V::Banner(2),
            V::Banner(1),
            V::Banner(0),
            V::Text(1),
            V::Text(0),
            V::Subs
        ]
    );
    // Переносим левую надпись и левый квадрат над обоими баннерами.
    e.track_order = vec![
        V::Text(0),
        V::Banner(0),
        V::Banner(2),
        V::Banner(1),
        V::Banner(3),
        V::Text(1),
        V::Subs,
    ];
    let imgs: Vec<_> = e.banners.iter().map(|b| Some(b.path.clone())).collect();
    let (graph, inputs, audio) = e.graph(&dir, &imgs);
    assert_eq!(audio, "[amx]");
    let sound = dir.join("out.pcm");
    let mut args = vec![
        "-filter_complex_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        "color=black:s=320x180:r=30:d=1.2",
    ];
    args.extend(inputs.iter().map(String::as_str));
    args.extend([
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-frames:v",
        "60",
        "-an",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
        "-map",
        &audio,
        "-vn",
        "-f",
        "s16le",
        sound.to_str().unwrap(),
    ]);
    let result = ff::run(&args);
    assert!(ff::ok(&result), "{}", String::from_utf8_lossy(&result.stderr));
    let pcm = std::fs::read(&sound).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(pcm[..28000].iter().all(|&b| b == 0) && pcm[30000..55000].iter().any(|&b| b != 0));
    assert_eq!(result.stdout.len(), 54 * 320 * 180);
    for (frame, px) in result.stdout.chunks_exact(320 * 180).enumerate() {
        let sharp = |x: usize, y: usize| {
            (y - 24..y + 24).any(|row| {
                px[row * 320 + x - 54..row * 320 + x + 54]
                    .iter()
                    .any(|&v| v > 225)
            })
        };
        let active = (9..27).contains(&frame);
        assert!(
            sharp(80, 36) && px[90 * 320 + 32] > 225,
            "Передний план, кадр {frame}"
        );
        assert_eq!(sharp(240, 36), !active, "Надпись, кадр {frame}");
        assert_eq!(sharp(160, 142), !active, "Субтитры, кадр {frame}");
        assert_eq!(px[90 * 320 + 288] > 225, !active, "Нижнее медиа, кадр {frame}");
        assert_eq!(
            px[90 * 320 + 128] > 225,
            (9..18).contains(&frame),
            "Первый баннер, кадр {frame}"
        );
        assert_eq!(
            px[90 * 320 + 192] > 225,
            (18..27).contains(&frame),
            "Второй баннер, кадр {frame}"
        );
    }
}

#[test]
fn failed_export_keeps_both_source_and_previous_result() {
    let dir = std::env::temp_dir().join(format!("fc_export_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("input.mp4");
    let out = dir.join("out.mp4");
    std::fs::write(&input, b"source").unwrap();
    std::fs::write(&out, b"previous").unwrap();
    let edit = Edit {
        path: input.to_string_lossy().to_string(),
        a: 0.0,
        b: 0.1,
        dur: 0.1,
        ..Default::default()
    };
    assert!(edit.export(&input).unwrap_err().contains("поверх исходника"));
    assert!(edit.export(&out).unwrap_err().contains("Исходник короче"));
    assert_eq!(std::fs::read(&input).unwrap(), b"source");
    assert_eq!(std::fs::read(&out).unwrap(), b"previous");
    let trimmed = Edit { dur: 2., ..edit };
    assert!(trimmed.export(&out).unwrap_err().contains("После обрезки"));
    assert_eq!(std::fs::read(&input).unwrap(), b"source");
    assert_eq!(std::fs::read(&out).unwrap(), b"previous");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn export_hints_never_echo_ffmpeg_input() {
    let msg = export_error(b"Permission denied: https://example.invalid/?token=test");
    assert!(msg.contains("занят"));
    assert!(!msg.contains("token"));
    assert!(export_error(b"No space left on device").contains("нет места"));
}

#[test]
fn frame_shapes_keep_old_files_and_independent_slots() {
    let mut old: Edit = serde_json::from_str(r#"{"mode":"split","rects":[{"name":"Камера","rect":[0,0,1,1],"weight":40},{"name":"Игра","rect":[0,0,1,1],"weight":60}]}"#).unwrap();
    assert_eq!(old.frame_shape(0), FrameShape::Rect);
    assert_eq!(old.shape, FrameShape::Rect);
    old.rects[0].shape = FrameShape::Circle;
    old.rects[1].shape = FrameShape::Rounded;
    old.shape = FrameShape::Oval;
    let saved: Edit = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
    let preset: Preset =
        serde_json::from_str(&serde_json::to_string(&saved.to_preset("test")).unwrap()).unwrap();
    let mut reopened = Edit::default();
    reopened.apply_preset(&preset);
    assert_eq!(reopened.frame_shape(0), FrameShape::Circle);
    assert_eq!(reopened.frame_shape(1), FrameShape::Rounded);
    reopened.mode = "fit".into();
    assert_eq!(reopened.frame_shape(0), FrameShape::Oval);
}

#[test]
#[ignore = "FFmpeg"]
fn scene_export_boundary() {
    let dir = std::env::temp_dir().join(format!("fc_scene_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("input.mp4");
    let out = dir.join("out.mp4");
    assert!(ff::ok(&ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=red:s=320x180:r=30:d=2,drawbox=x=160:y=0:w=160:h=180:c=blue:t=fill",
        "-c:v",
        "libx264",
        &input.to_string_lossy()
    ])));
    let mut e = Edit::open(&input.to_string_lossy());
    e.mode = "split".into();
    e.default_rects();
    e.active = 1;
    assert!(e.remove_rect());
    e.rects[0].rect = [0., 0., 0.5, 1.];
    assert!(e.split_scene(1.));
    e.rects[0].rect = [0.5, 0., 1., 1.];
    e.export(&out).unwrap();
    let raw = ff::run(&[
        "-i",
        &out.to_string_lossy(),
        "-vf",
        "scale=2:2",
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert_eq!(raw.stdout.len(), 60 * 12);
    assert!(raw.stdout[29 * 12] > 200 && raw.stdout[30 * 12 + 2] > 200);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "Проверка пикселей и длительности сохранённого видео через FFmpeg"]
fn frame_shapes_export_matches_preview() {
    let dir = std::env::temp_dir().join(format!("fc_shapes_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("input.mp4");
    let result = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=white:s=320x180:r=30:d=0.8",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        &input.to_string_lossy(),
    ]);
    assert!(ff::ok(&result));
    let mut edit = Edit::open(&input.to_string_lossy());
    use FrameShape::*;
    for (mode, shape) in [
        ("frame", Rect),
        ("frame", Rounded),
        ("frame", Circle),
        ("frame", Oval),
        ("frame", RoundedAt(42)),
        ("frame", Portrait),
        ("split", Circle),
        ("fit", Oval),
        ("fill", Rounded),
    ] {
        edit.mode = mode.to_string();
        edit.shape = shape;
        edit.rects[0].shape = Circle;
        edit.rects[0].free = true;
        edit.rects[1].shape = Rounded;
        let out = dir.join(format!("{mode}_{shape:?}.mp4"));
        edit.export(&out).unwrap();
        if mode == "frame" && shape == Rect {
            edit.export(&out).unwrap();
            let ui_out = dir.join("Готовый клип.mp4");
            edit.export_new(&ui_out, &|_| {}).unwrap();
            assert!((ff::media_duration(&ui_out.to_string_lossy()) - 0.8).abs() < 0.06);
        }
        let (duration, (w, h), _) = ff::probe(&out.to_string_lossy());
        assert_eq!((w, h), edit.out_size());
        assert!((duration - 0.8).abs() < 0.06, "{mode} {shape:?} {duration}");
        let raw = ff::run(&[
            "-ss",
            "0.25",
            "-i",
            &out.to_string_lossy(),
            "-frames:v",
            "1",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "-",
        ]);
        assert_eq!(raw.stdout.len(), (w * h) as usize);
        let bright = |x: u32, y: u32| raw.stdout[(y * w + x) as usize] > 245;
        assert_eq!(bright(1, 1), shape == Rect, "{mode} {shape:?}");
        if mode == "split" {
            assert!(bright(w / 2, h / 4) && bright(w / 2, h * 3 / 4));
            assert!(!bright(2, h / 2 + 2));
        } else {
            assert!(bright(w / 2, h / 2));
        }
        if mode == "frame" {
            assert_eq!(bright(40, 90), !matches!(shape, Circle | Portrait));
            assert_eq!(bright(19, 33), matches!(shape, Rect | Rounded | RoundedAt(_)));
            if shape == Portrait {
                assert!(!bright(80, 90) && bright(92, 90));
            }
            if shape == RoundedAt(42) {
                assert!(!bright(12, 12) && bright(42, 12));
            }
            if shape == Rounded {
                assert!(bright(12, 12));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tempo_preserves_every_speed_step() {
    assert_eq!(bounded_speed(0.0), 0.5);
    assert_eq!(bounded_speed(90.0), 5.0);
    assert_eq!(bounded_speed(f64::NAN), 1.0);
    for n in 50..=500 {
        let speed = n as f64 / 100.0;
        let tempo = ff::tempo_filter(speed);
        let product = tempo
            .split(',')
            .map(|s| {
                let part = s.strip_prefix("atempo=").unwrap().parse::<f64>().unwrap();
                assert!((0.5..=2.0).contains(&part));
                part
            })
            .product::<f64>();
        assert!((product - speed).abs() < 1e-8);
    }
}

// У дорожек заведомо разная частота. Проверяем сам экспорт, включая
// фильтры, а не только строку аргументов FFmpeg.
#[test]
#[ignore = "Требуется локальный ffmpeg"]
fn cinema_exports_selected_voice() {
    let dir = std::env::temp_dir().join(format!("fc_voice_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("voices.mkv");
    let create = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=180x320:r=30:d=2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=880:sample_rate=48000:duration=2",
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
        "-metadata:s:a:1",
        "title=Дубляж",
        "-disposition:a:0",
        "default",
        "-disposition:a:1",
        "0",
        "-c:v",
        "libx264",
        "-c:a",
        "aac",
        &input.to_string_lossy(),
    ]);
    assert!(ff::ok(&create), "{}", ff::err_text(&create));
    let (mut ed, voices) = Edit::open_with_voices(&input.to_string_lossy());
    assert_eq!(ed.audio_track, Some(0));
    assert_eq!(voices[1].label(1), "Русский · Дубляж");
    ed.audio_track = Some(1);
    for (i, speed) in [1.0, 1.35].into_iter().enumerate() {
        let out = dir.join(format!("result{i}.mp4"));
        ed.speed = speed;
        ed.export(&out).unwrap();
        let path = out.to_string_lossy();
        assert_eq!(ff::editor_info(&path).2.len(), 1);
        let audio = ff::run(&[
            "-ss", "0.25", "-i", &path, "-t", "1", "-vn", "-ac", "1", "-ar", "48000", "-f", "f32le", "-",
        ]);
        assert!(ff::ok(&audio));
        let samples: Vec<_> = audio
            .stdout
            .chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
            .collect();
        let hz = samples.windows(2).filter(|s| s[0] < 0. && s[1] >= 0.).count();
        println!("{speed}x: {hz} Hz");
        assert!((865..=895).contains(&hz), "{hz} Hz");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
#[ignore = "Требуются локальные ffmpeg и ffprobe"]
fn speed_export_audio_video() {
    let dir = std::env::temp_dir().join(format!("fc_tempo_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("input.mp4");
    let result = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=180x320:r=30:d=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=10",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        &input.to_string_lossy(),
    ]);
    assert!(ff::ok(&result));
    let mut e = Edit::open(&input.to_string_lossy());
    e.mode = "frame".into();
    {
        let mut player = crate::player::Player::default();
        player.set_volume(0.0);
        player.open(&e.path, e.size);
        let last = ff::run(&[
            "-i",
            &e.path,
            "-vf",
            "select=eq(n\\,299)",
            "-frames:v",
            "1",
            "-an",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ]);
        assert_eq!(last.stdout.len(), 180 * 320 * 3);
        player.seek(4.0);
        std::thread::sleep(std::time::Duration::from_millis(8));
        let started = std::time::Instant::now();
        for step in 0..=100 {
            player.seek(step as f64 / 10.0);
        }
        let submitted = started.elapsed();
        let end_frame = loop {
            if let Some(frame) = player.poll() {
                break frame;
            }
            assert!(
                player.pending_frame() && started.elapsed().as_secs_f64() < 5.0,
                "last frame missing"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        assert_eq!(end_frame.pos, 10.0);
        assert!(
            end_frame.rgb == last.stdout,
            "the preview should display the last frame"
        );
        println!(
            "101 seeks queued in {submitted:?}, exact last frame in {:?}",
            started.elapsed()
        );
        player.set_speed(5.0);
        player.play(0.0, 10.0);
        let start = std::time::Instant::now();
        let mut first: Option<f64> = None;
        let mut frames = 0;
        let mut drift = 0.0f64;
        while player.playing && start.elapsed().as_secs_f64() < 8.0 {
            if let Some(frame) = player.poll() {
                if let Some(base) = first {
                    drift = drift.max((start.elapsed().as_secs_f64() - base - frame.pos / 5.0f64).abs());
                } else {
                    first = Some(start.elapsed().as_secs_f64());
                }
                frames += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let elapsed = start.elapsed().as_secs_f64() - first.unwrap();
        println!(
            "preview 5x: {frames} frames in {elapsed:.3}s, {} max drift {drift:.3}s",
            player.clock_name()
        );
        assert!(player.ended && frames >= 40 && player.pos >= 9.8 && (elapsed - 2.0).abs() < 0.40);
        let slow = dir.join("one-fps.mp4");
        let slow = slow.to_string_lossy();
        assert!(ff::ok(&ff::run(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=180x320:r=1:d=3",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &slow
        ])));
        let reference = ff::run(&[
            "-i",
            &slow,
            "-vf",
            "select=eq(n\\,2)",
            "-frames:v",
            "1",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ]);
        player.open(&slow, e.size);
        player.seek(3.0);
        let begin = std::time::Instant::now();
        loop {
            if let Some(frame) = player.poll() {
                assert!(frame.pos == 3.0 && frame.rgb == reference.stdout);
                println!("1 fps: exact last frame in {:?}", begin.elapsed());
                break;
            }
            assert!(player.pending_frame() && begin.elapsed().as_secs_f64() < 5.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    for speed in [0.5, 1.0, 1.25, 1.5, 2.0, 3.75, 5.0] {
        e.speed = speed;
        let out = dir.join(format!("test_{speed}.mp4"));
        let target = e.export(&out).unwrap();
        assert!((target - 10.0 / speed).abs() < 0.001);
        let info = ff::hide(&mut std::process::Command::new("ffprobe"))
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,duration,nb_frames",
                "-of",
                "json",
            ])
            .arg(&out)
            .output()
            .unwrap();
        let streams = serde_json::from_slice::<serde_json::Value>(&info.stdout).unwrap();
        println!("{speed}× expected {target:.3} s, {}", streams["streams"]);
        for kind in ["video", "audio"] {
            let stream = streams["streams"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["codec_type"] == kind)
                .unwrap();
            let real: f64 = stream["duration"].as_str().unwrap().parse().unwrap();
            assert!(
                (real - target).abs() < 0.04,
                "{kind} at {speed}× {real} vs {target}"
            );
        }
    }
    // Те же ручки дорожек в одном проекте с паузой, вырезкой и звуком.
    e.speed = 5.0;
    e.ranges.push(Range {
        t0: 4.0,
        t1: 5.0,
        cut: true,
        beep: 0.0,
        sound: Default::default(),
    });
    e.music = Some(Music {
        path: e.path.clone(),
        vol: 0.2,
        at: 0.5,
        from: 0.0,
        dur: 10.0,
        repeat: false,
        length: Some(2.0),
    });
    e.banners.push(Banner {
        path: e.path.clone(),
        x: 0.5,
        y: 0.5,
        w: 0.4,
        t: 2.0,
        d: 1.0,
        max: 10.0,
        video: true,
        pause: true,
        aspect: 180.0 / 320.0,
        anim: "Без анимации".into(),
        out: "Без анимации".into(),
        vol: 0.4,
        sound: true,
        blur: true,
        chroma: None,
    });
    if let Some(font) = paint::available().into_iter().next() {
        e.texts.push(Text {
            chat: None,
            text: "Заголовок".into(),
            font,
            size: 28.0,
            color: "Белый".into(),
            x: 0.5,
            y: 0.15,
            anim: "Без анимации".into(),
            out: "Без анимации".into(),
            at: 0.5,
            length: Some(2.0),
        });
        e.subs.push(crate::subs::Phrase {
            translation: None,
            speaker: 0,
            t0: 1.0,
            t1: 3.0,
            text: "Проверка".into(),
        });
    }
    let out = dir.join("combined.mp4");
    let duration = e.export(&out).unwrap();
    let (actual, _, audio) = ff::probe(&out.to_string_lossy());
    println!("composite: {duration:.3} s, actual {actual:.3} s, audio {audio}");
    assert!(audio && (duration - 2.0).abs() < 0.001 && (actual - duration).abs() < 0.04);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn caption_generation_reports_real_visible_frames_and_accepts_cancellation() {
    let dir = std::env::temp_dir().join(format!("fc_caption_meter_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let mut edit = Edit {
        a: 3.,
        b: 4.,
        dur: 6.,
        ..Default::default()
    };
    for (t0, t1) in [(0., 1.5), (2.5, 3.8), (3.5, 3.9), (5., 6.)] {
        edit.subs.push(crate::subs::Phrase {
            translation: None,
            speaker: 0,
            t0,
            t1,
            text: "Кадр".into(),
        });
    }
    let log = std::cell::RefCell::new(Vec::new());
    let observer = |done, total| {
        log.borrow_mut().push((done, total));
        Ok(())
    };
    let list = edit
        .sub_frames(&dir, 180, 1., &|t| t, &observer)
        .unwrap()
        .unwrap();
    assert!(list.exists());
    assert_eq!(log.into_inner(), (0..=27).map(|i| (i, 27)).collect::<Vec<_>>());
    let cancel = |done, _| if done == 2 { Err("stop".into()) } else { Ok(()) };
    let err = edit.sub_frames(&dir, 180, 1., &|t| t, &cancel).unwrap_err();
    assert_eq!(err, "stop");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cuts_map_time() {
    let mut e = Edit {
        a: 10.0,
        b: 30.0,
        ..Default::default()
    };
    e.ranges = vec![
        Range {
            t0: 5.0,
            t1: 8.0,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
        Range {
            t0: 7.0,
            t1: 9.0,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
        Range {
            t0: 12.0,
            t1: 13.0,
            cut: false,
            beep: 0.0,
            sound: Default::default(),
        },
        Range {
            t0: 18.0,
            t1: 40.0,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
    ];
    // пересекающиеся склеены, выходящий за отрезок обрезан по его концу
    assert_eq!(e.cuts(), vec![(5.0, 9.0), (18.0, 20.0)]);
    assert_eq!(e.mutes(), vec![(12.0, 13.0)]);
    assert!((e.cut_total() - 6.0).abs() < 1e-9);
    assert!((e.cm(4.0) - 4.0).abs() < 1e-9);
    assert!((e.cm(7.0) - 5.0).abs() < 1e-9, "внутри вырезанного — на стык");
    assert!((e.cm(10.0) - 6.0).abs() < 1e-9);
    assert!((e.cm(20.0) - 14.0).abs() < 1e-9);
    assert_eq!(e.cut_at(6.0), Some(9.0));
    assert_eq!(e.cut_at(9.0), None);
    assert!(e.muted_at(12.5) && !e.muted_at(13.5));
    assert!((e.out_dur() - 14.0).abs() < 1e-9);
}
