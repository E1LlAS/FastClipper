//! Сценарий монтажа, экспорта и проверки звука без окна.
use crate::{ff, paint, score, twitch};

pub(super) fn edit_test(video: &str, dir: &std::path::Path) {
    use crate::edit::{Edit, Presets, Text};
    let _ = std::fs::create_dir_all(dir);
    let mut lines = vec![];
    let fonts = paint::list();
    lines.push(format!(
        "шрифтов: {}, свои: {}, без кириллицы: {}",
        fonts.len(),
        fonts.iter().filter(|f| f.group == 1).count(),
        fonts.iter().filter(|f| !f.cyr).count()
    ));
    lines.push(format!(
        "первые: {:?}",
        fonts.iter().take(12).map(|f| f.name.clone()).collect::<Vec<_>>()
    ));
    let pick = |want: &str| {
        fonts
            .iter()
            .find(|f| f.name.contains(want) && f.cyr)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| fonts[0].name.clone())
    };
    let mut e = Edit::open(video);
    e.b = e.dur.min(6.0);
    e.mode = "split".into();
    e.refit();
    let before = e.rects.clone();
    let regs = e.footage_at(1080.0, 1920.0, 540.0, 1500.0);
    lines.push(format!("футаж под точкой: {:?}", regs.map(|x| (x.0, x.2))));
    if let Some((i, dst, src)) = regs {
        e.zoom_footage(i, 0.7);
        let src2 = e.rects[i].rect;
        e.move_footage(i, src2, dst, -120.0, 40.0);
        lines.push(format!(
            "рамка {i}: было {:?}, после колеса {:?}, после сдвига {:?}",
            src, src2, e.rects[i].rect
        ));
    }
    lines.push(format!(
        "рамки до: {:?}",
        before.iter().map(|r| r.rect).collect::<Vec<_>>()
    ));
    let anims = ["Выскакивает", "Печатается", "Выезжает сбоку", "Пульсирует"];
    for (k, a) in anims.iter().enumerate() {
        e.texts.push(Text {
            chat: None,
            text: format!("{a} ТЕСТ"),
            font: pick(["Times New Roman", "Georgia", "Impact", "Comic"][k]),
            size: 80.0,
            color: "Жёлтый".into(),
            x: 0.5,
            y: 0.12 + 0.12 * k as f64,
            anim: a.to_string(),
            out: "Без анимации".into(),
            at: k as f64 * 0.5,
            length: None,
        });
    }
    e.sub.anim = "Печатается".into();
    e.sub.font = pick("Georgia");
    e.subs = vec![
        crate::subs::Phrase {
            translation: None,
            speaker: 0,
            t0: 0.3,
            t1: 2.5,
            text: "привет это печатается".into(),
        },
        crate::subs::Phrase {
            translation: None,
            speaker: 0,
            t0: 2.5,
            t1: 5.0,
            text: "а это едет сбоку".into(),
        },
    ];
    // пресет: сохранить, прочитать из файла, поставить на чистый клип
    let pr = e.to_preset("Тест пресет");
    let json = serde_json::to_string(&Presets {
        list: vec![pr],
        auto: None,
    })
    .unwrap();
    let back: Presets = serde_json::from_str(&json).unwrap();
    let mut e2 = Edit::open(video);
    e2.b = e2.dur.min(6.0);
    let miss = e2.apply_preset(&back.list[0]);
    lines.push(format!(
        "пресет: вид {} рамки {:?} надписей {} шрифт субтитров {} не нашлось {:?}",
        e2.mode,
        e2.rects.iter().map(|r| r.rect).collect::<Vec<_>>(),
        e2.texts.len(),
        e2.sub.font,
        miss
    ));
    lines.push(format!(
        "рамки совпали: {}",
        e2.rects.iter().zip(&e.rects).all(|(a, b)| a
            .rect
            .iter()
            .zip(b.rect)
            .all(|(x, y)| (x - y).abs() < 1e-6))
    ));
    e2.subs = e.subs.clone();
    e2.sub = e.sub.clone();
    // баннеры-картинки со всеми анимациями появления, по очереди
    let png = dir.join("banner_test.png");
    let mut im = image::RgbaImage::from_pixel(400, 120, image::Rgba([230, 40, 200, 255]));
    for x in 0..400 {
        for y in 0..10 {
            im.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
        }
    }
    let _ = im.save(&png);
    for (k, a) in crate::edit::BANNER_ANIMS.iter().enumerate() {
        e2.banners.push(crate::edit::Banner {
            path: png.to_string_lossy().into(),
            x: 0.5,
            y: 0.3 + 0.08 * k as f64,
            w: 0.5,
            t: 0.2 + 0.8 * k as f64,
            d: 1.5,
            max: 60.0,
            video: false,
            pause: false,
            aspect: 400.0 / 120.0,
            anim: a.to_string(),
            out: crate::edit::BANNER_OUTS[k % 3].into(),
            vol: 1.0,
            sound: false,
            blur: false,
            chroma: None,
        });
    }
    e2.b = e2.dur.min(6.0);
    lines.push(format!(
        "без кириллицы, примеры: {:?}",
        fonts
            .iter()
            .filter(|f| !f.cyr)
            .take(25)
            .map(|f| f.name.clone())
            .collect::<Vec<_>>()
    ));
    let t1 = std::time::Instant::now();
    let n = paint::rescan();
    lines.push(format!(
        "сканирование шрифтов: {n} за {:.2} с",
        t1.elapsed().as_secs_f64()
    ));
    let out = dir.join("edit.mp4");
    let t0 = std::time::Instant::now();
    lines.push(format!(
        "сохранение: {:?} за {:.1} с",
        e2.export(&out),
        t0.elapsed().as_secs_f64()
    ));
    // вторая сборка: свободная рамка с размытым зеркалом, остановка с размытием фона, уход баннера, звук видео-баннера
    let mut e3 = Edit::open(video);
    e3.b = e3.dur.min(6.0);
    e3.mode = "split".into();
    e3.refit();
    e3.rects[0].free = true;
    e3.rects[0].rect = [0.30, 0.05, 0.55, 0.95];
    e3.banners.push(crate::edit::Banner {
        path: png.to_string_lossy().into(),
        x: 0.5,
        y: 0.5,
        w: 0.6,
        t: 1.0,
        d: 1.6,
        max: 60.0,
        video: false,
        pause: true,
        aspect: 400.0 / 120.0,
        anim: "Выскакивает".into(),
        out: crate::edit::BANNER_OUTS[0].into(),
        vol: 1.0,
        sound: false,
        blur: true,
        chroma: None,
    });
    let snd = dir.join("banner_sound.webm");
    if snd.exists() {
        let p = snd.to_string_lossy().to_string();
        let (d, sz, has_a) = ff::probe(&p);
        e3.banners.push(crate::edit::Banner {
            path: p,
            x: 0.5,
            y: 0.85,
            w: 0.9,
            t: 3.0,
            d: d.min(3.0),
            max: d,
            video: true,
            pause: false,
            aspect: sz.0 as f64 / sz.1.max(1) as f64,
            anim: "Выезжает снизу".into(),
            out: "Растворяется".into(),
            vol: 1.5,
            sound: has_a,
            blur: false,
            chroma: None,
        });
        lines.push(format!("видео-баннер: {:.1} с, {:?}, звук {}", d, sz, has_a));
    }
    lines.push(format!(
        "участки со свободной рамкой: {:?}",
        e3.regions(1080.0, 1920.0)
            .iter()
            .map(|(d, s)| (
                d.map(|v| v.round()),
                format!("{s:?}").chars().take(6).collect::<String>()
            ))
            .collect::<Vec<_>>()
    ));
    let out3 = dir.join("edit2.mp4");
    let t3 = std::time::Instant::now();
    lines.push(format!(
        "сохранение 2: {:?} за {:.1} с",
        e3.export(&out3),
        t3.elapsed().as_secs_f64()
    ));
    // монтаж: вырезанный участок, участок без звука и своё аудио поверх прежнего набора (остановка под медиа,
    // субтитры и надписи после вырезки должны сдвинуться раньше)
    let mut e4 = e3.clone();
    e4.subs = vec![
        crate::subs::Phrase {
            translation: None,
            speaker: 0,
            t0: 0.2,
            t1: 1.0,
            text: "до вырезки".into(),
        },
        crate::subs::Phrase {
            translation: None,
            speaker: 0,
            t0: 4.2,
            t1: 5.5,
            text: "после вырезки".into(),
        },
    ];
    e4.ranges = vec![
        crate::edit::Range {
            t0: 2.0,
            t1: 3.5,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
        crate::edit::Range {
            t0: 4.0,
            t1: 5.0,
            cut: false,
            beep: 0.0,
            sound: Default::default(),
        },
    ];
    let music = dir.join("music_test.wav");
    let _ = ff::run(&[
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=2",
        &music.to_string_lossy(),
    ]);
    e4.music = Some(crate::edit::Music {
        path: music.to_string_lossy().into(),
        vol: 0.5,
        at: 0.5,
        from: 0.0,
        dur: 2.0,
        repeat: true,
        length: None,
    });
    lines.push(format!(
        "монтаж: вырезано {:.1} с, cm(1)={:.2} cm(3)={:.2} cm(5)={:.2}, длина готового {:.2}",
        e4.cut_total(),
        e4.cm(1.0),
        e4.cm(3.0),
        e4.cm(5.0),
        e4.out_dur()
    ));
    let out4 = dir.join("edit3_montage.mp4");
    let t4 = std::time::Instant::now();
    let r4 = e4.export(&out4);
    let real = ff::probe(&out4.to_string_lossy());
    lines.push(format!(
        "сохранение 3 (монтаж): {:?} за {:.1} с, в файле {:.2} с, звук {}",
        r4,
        t4.elapsed().as_secs_f64(),
        real.0,
        real.2
    ));
    // без повтора двухсекундное аудио звучит один раз: с 0.5 до 2.5 с готового клипа
    let mut e6 = e4.clone();
    if let Some(m) = e6.music.as_mut() {
        m.repeat = false;
    }
    let out6 = dir.join("edit5_audio_once.mp4");
    let r6 = e6.export(&out6);
    lines.push(format!(
        "сохранение 5 (аудио без повтора): {:?}, в файле {:.2} с",
        r6,
        ff::probe(&out6.to_string_lossy()).0
    ));
    // три вырезки подряд: картинка и звук должны остаться одной длины, расхождение не копится
    let mut e7 = e4.clone();
    e7.music = None;
    e7.ranges = vec![
        crate::edit::Range {
            t0: 0.5,
            t1: 1.0,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
        crate::edit::Range {
            t0: 2.0,
            t1: 2.5,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
        crate::edit::Range {
            t0: 3.5,
            t1: 4.0,
            cut: true,
            beep: 0.0,
            sound: Default::default(),
        },
    ];
    let out7 = dir.join("edit6_three_cuts.mp4");
    let r7 = e7.export(&out7);
    lines.push(format!(
        "сохранение 6 (три вырезки): {:?}, ждём {:.2} с, в файле {:.2} с",
        r7,
        e7.out_dur(),
        ff::probe(&out7.to_string_lossy()).0
    ));
    // без звука в исходнике своё аудио становится единственной дорожкой
    let mut e5 = e4.clone();
    e5.has_audio = false;
    e5.banners.retain(|b| !b.video);
    let out5 = dir.join("edit4_music_only.mp4");
    let r5 = e5.export(&out5);
    let real5 = ff::probe(&out5.to_string_lossy());
    lines.push(format!(
        "сохранение 4 (только своё аудио): {:?}, в файле {:.2} с, звук {}",
        r5, real5.0, real5.2
    ));
    // «Картинка»: цвет и сглаживание кожи в виде «Вебка + игра», и то же в «На весь экран»
    let mut e8 = e7.clone();
    e8.ranges.clear();
    e8.look = crate::edit::Look {
        bright: 20,
        contrast: 30,
        sat: 40,
        warm: 30,
        skin: true,
        skin_k: 70,
        sharp: false,
    };
    let out8 = dir.join("edit7_look.mp4");
    let r8 = e8.export(&out8);
    lines.push(format!("сохранение 7 (цвет и кожа, вид {}): {:?}", e8.mode, r8));
    let mut e9 = e8.clone();
    e9.mode = "fill".into();
    let out9 = dir.join("edit8_look_fill.mp4");
    let r9 = e9.export(&out9);
    lines.push(format!("сохранение 8 (цвет и кожа, вид fill): {:?}", r9));
    let mut fast = e3.clone();
    fast.speed = 2.0;
    fast.texts = e2.texts.clone();
    let fast_out = dir.join("edit_speed_with_pause.mp4");
    let rapid = fast.export(&fast_out);
    lines.push(format!(
        "скорость 2× с остановкой и надписями: {:?}, ждём {:.2} с, в файле {:.2} с",
        rapid,
        fast.out_dur(),
        ff::video_duration(&fast_out.to_string_lossy())
    ));
    // FC_SHARP=1: ещё и чёткость нейросетью (нужен скачанный инструмент и видеокарта)
    if std::env::var_os("FC_SHARP").is_some() {
        let mut e10 = e8.clone();
        e10.look.sharp = true;
        e10.b = (e10.a + 3.0).min(e10.b);
        let out10 = dir.join("edit9_sharp.mp4");
        let t0 = std::time::Instant::now();
        let r10 = e10.export_with(&out10, &|s| eprintln!("{s}"));
        lines.push(format!(
            "сохранение 9 (чёткость, 3 с): {:?} за {:.0} с",
            r10,
            t0.elapsed().as_secs_f32()
        ));
    }
    // границы клипа с учётом контекста: тишина на 68-й и 127-й секундах
    let mut lv = vec![-20.0f64; 200];
    lv[68] = -45.0;
    lv[127] = -45.0;
    lines.push(format!(
        "контекст: {:?}, без него: {:?}",
        score::context_bounds(Some(&lv), 100, 25, 15, 8, 200, true),
        score::context_bounds(Some(&lv), 100, 25, 15, 8, 200, false)
    ));
    // клип Twitch по ссылке
    for link in [
        "https://www.twitch.tv/buster/clip/AbcDef-123_xyz",
        "https://clips.twitch.tv/AbcDef-123_xyz?tt=1",
        "просто текст",
    ] {
        lines.push(format!("слаг из «{link}»: {:?}", twitch::parse_clip_slug(link)));
    }
    if let Ok(v) = twitch::top_clips("buster", "LAST_MONTH", 1)
        && let Some(c) = v.first()
    {
        lines.push(format!(
            "клип по слагу: {:?}",
            twitch::clip_info(&c.slug).map(|x| x.map(|(c, login)| (
                login,
                c.title.chars().take(30).collect::<String>(),
                c.duration
            )))
        ));
    }
    let _ = std::fs::write(dir.join("report.txt"), lines.join("\n"));
}
