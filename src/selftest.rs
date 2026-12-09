//! Проверка без человека: окно стоит за краем экрана, снимки делает сам egui, журнал пишется в папку FC_TEST.
//! Каждый шаг либо меняет состояние, либо снимает экран, но не оба сразу: снимок берётся со следующего кадра.
use crate::app::App;

pub struct Test {
    pub dir: std::path::PathBuf,
    pub step: usize,
    pub wait_until: f64,
    pub log: Vec<String>,
    pub t0: std::time::Instant,
}

impl Test {
    pub fn new(dir: String) -> Self {
        Self { dir: dir.into(), step: 0, wait_until: 0.0, log: vec![], t0: std::time::Instant::now() }
    }
}

fn shot(ctx: &egui::Context, dir: &std::path::Path, name: &str) {
    let p = dir.join(format!("{name}.png"));
    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
        let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        if let Some(im) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, raw) {
            let _ = im.save(&p);
        }
    })));
}

enum S {
    Wait(f64),
    Shot(&'static str),
    Do(fn(&mut App, &egui::Context, &mut Vec<String>)),
    WaitExport,
}

const PLAN: &[S] = &[
    S::Wait(2.0),
    S::Shot("01_clips"),
    S::Wait(0.3),
    // FC_SETUP_NICK=ник: в приветственном окне вписать ник и нажать «Начать»; на снимке видно, что стример добавился
    S::Do(|a, _, _| {
        if let Ok(n) = std::env::var("FC_SETUP_NICK") {
            a.test_setup(&n);
        }
    }),
    S::Do(|a, _, _| a.go_tab(2, a.now())),
    S::Wait(0.1),
    S::Shot("02_transition_mid"),
    S::Wait(0.7),
    S::Shot("03_live"),
    S::Wait(0.2),
    S::Do(|a, _, _| {
        a.test_yt_clips();
        a.go_tab(3, a.now())
    }),
    S::Wait(0.7),
    S::Shot("03y_youtube_clips"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.go_tab(4, a.now())),
    S::Wait(0.7),
    S::Shot("03m_movies"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.go_tab(5, a.now())),
    S::Wait(0.7),
    S::Shot("04_settings"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.test_page(1, a.now())),
    S::Wait(0.7),
    S::Shot("05_base"),
    S::Wait(0.2),
    S::Do(|a, _, log| {
        a.test_page(2, a.now());
        a.go_tab(0, a.now());
        log.push(format!("клипов видно: {}", a.test_visible()));
        a.test_open_first(a.now());
    }),
    S::Wait(2.5),
    S::Shot("06_editor"),
    S::Wait(0.2),
    // просмотр с выключенным звуком: часы должны идти по звуку и совпадать с обычным временем
    S::Do(|a, _, log| {
        a.editor.play_test(0.0);
        log.push(format!("просмотр, старт: {}", a.editor.clock_test()));
    }),
    S::Wait(1.0),
    S::Do(|a, _, log| log.push(format!("просмотр, +1 с: {}", a.editor.clock_test()))),
    S::Wait(1.0),
    S::Do(|a, _, log| log.push(format!("просмотр, +2 с: {}", a.editor.clock_test()))),
    S::Wait(1.0),
    S::Do(|a, _, log| {
        log.push(format!("просмотр, +3 с: {}", a.editor.clock_test()));
        a.editor.stop_test();
    }),
    S::Wait(0.4),
    S::Do(|a, _, log| {
        let e = &mut a.editor.e;
        e.mode = "split".into();
        e.set_share(1, 70.0);
        log.push(format!("доли: {:?} высоты {:?}", e.shares().iter().map(|x| x.round()).collect::<Vec<_>>(), e.heights(1920)));
        e.texts.push(crate::edit::Text { text: "ЧАТ В ШОКЕ".into(), font: crate::paint::available()[0].clone(), size: 90.0, color: "Жёлтый".into(), x: 0.5, y: 0.2, anim: "Выскакивает".into(), at: 0.0 });
        e.subs = vec![
            crate::subs::Phrase { t0: 0.5, t1: 2.0, text: "Привет, чат".into() },
            crate::subs::Phrase { t0: 2.0, t1: 4.0, text: "сегодня мы играем".into() },
        ];
        for k in 0..10 {
            let t0 = 4.2 + k as f64 * 0.55;
            e.subs.push(crate::subs::Phrase { t0, t1: t0 + 0.5, text: format!("фраза номер {}", k + 3) });
        }
        e.sub.anim = "Подсветка слова".into();
        e.sub.plate = true;
        if let Some(f) = a.editor.add_banner_test() {
            log.push(f);
        }
        log.push(a.editor.sub_drag_test());
        a.editor.seek_test(2.6);
    }),
    S::Wait(1.5),
    S::Shot("07_editor_split"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.tool_top_test(2)),
    S::Wait(0.8),
    S::Shot("07s_substyle"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.tool_test(2, 0.6)),
    S::Wait(0.8),
    S::Shot("07a_subs"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.tool_test(3, 0.6)),
    S::Wait(0.8),
    S::Shot("07b_banner"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.tool_test(4, 0.6)),
    S::Wait(0.8),
    S::Shot("07c_sdvg"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.montage_test(0)),
    S::Wait(0.8),
    S::Shot("07g_cut"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.montage_test(1)),
    S::Wait(0.8),
    S::Shot("07h_audio"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.tool_test(1, 0.6)),
    S::Wait(0.8),
    S::Shot("07d_texts"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.e.layer = Some(crate::edit::Layer::Text(0))),
    S::Wait(0.8),
    S::Shot("07e_text_selected"),
    S::Wait(0.2),
    S::Do(|a, _, log| log.push(format!("пресет: {}", a.editor.preset_test()))),
    S::Wait(0.8),
    S::Shot("07f_preset"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.editor.tool_test(0, 1.0)),
    S::Wait(0.3),
    S::Do(|a, _, _| {
        a.editor.e.volume = 0.5;
        a.editor.export_test();
    }),
    S::WaitExport,
    S::Do(|a, _, log| {
        log.push(format!("статус после сохранения: {}", a.test_status()));
        if let Some(f) = a.test_edited_file() {
            log.push(format!("правка: {f} длина {:.2}", crate::ff::media_duration(&f)));
        }
        a.go_tab(0, a.now());
        a.test_kind(1);
    }),
    S::Wait(0.9),
    S::Shot("08_edited_list"),
    S::Wait(0.3),
    S::Do(|a, ctx, _| {
        a.test_theme(ctx, "light");
        a.test_kind(0);
    }),
    S::Wait(0.9),
    S::Shot("09_light"),
    S::Wait(0.5),
    // главное окно: полоса просмотра выбранного клипа, плашки, подтверждение у крестика, настройки ниже первого экрана, журнал
    S::Do(|a, _, _| {
        a.test_select_first();
        a.test_toast(0);
    }),
    S::Wait(2.0),
    S::Shot("10_preview_light"),
    S::Wait(0.2),
    S::Do(|a, ctx, _| {
        a.test_theme(ctx, "dark");
        a.test_toast(1);
        a.test_remove_ask();
    }),
    S::Wait(0.8),
    S::Shot("11_preview_toast"),
    S::Wait(0.2),
    S::Do(|a, _, _| {
        a.test_yt_more();
        a.go_tab(3, a.now());
        a.test_toast(2);
    }),
    S::Wait(0.8),
    S::Shot("12_youtube_more"),
    S::Wait(0.2),
    S::Do(|a, ctx, _| {
        // FC_SHOT_THEME: настройки снимаются в указанной теме, а не в тёмной (проверка кружков цвета по темам)
        if let Ok(t) = std::env::var("FC_SHOT_THEME") {
            a.test_theme(ctx, &t);
        }
        a.test_page(0, a.now());
        a.go_tab(5, a.now());
    }),
    S::Wait(0.8),
    S::Shot("13_settings_top"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.test_scroll(620.0)),
    S::Wait(0.5),
    S::Shot("14_settings_mid"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.test_scroll(5000.0)),
    S::Wait(0.5),
    S::Shot("15_settings_end"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.test_page(2, a.now())),
    S::Wait(0.8),
    S::Shot("16_log"),
    S::Wait(0.3),
];

/// Один шаг сценария. Возвращает true, когда пора закрыться.
pub fn step(app: &mut App, ctx: &egui::Context, t: &mut Test) -> bool {
    // FC_LOGO_DEMO: вместо тура снимаем лого в каждом состоянии показа, через секунду после его начала
    if std::env::var_os("FC_LOGO_DEMO").is_some() {
        const NAMES: [&str; 13] = ["watch", "peering", "away", "shy", "sad", "drowsy", "asleep", "happy", "surprised", "dizzy", "annoyed", "caught", "startled"];
        if t.step >= NAMES.len() {
            return app.now() > 20.0;
        }
        if app.now() >= t.step as f64 * 1.5 + 1.0 {
            shot(ctx, &t.dir, &format!("{:02}_{}", t.step, NAMES[t.step]));
            t.step += 1;
        }
        return false;
    }
    let now = t.t0.elapsed().as_secs_f64();
    if now < t.wait_until {
        return false;
    }
    let Some(s) = PLAN.get(t.step) else {
        let _ = std::fs::write(t.dir.join("log.txt"), t.log.join("\n"));
        return true;
    };
    match s {
        S::Wait(sec) => t.wait_until = now + sec,
        S::Shot(name) => shot(ctx, &t.dir, name),
        S::Do(f) => f(app, ctx, &mut t.log),
        S::WaitExport => {
            if app.editor.is_exporting() {
                t.wait_until = now + 0.3;
                return false;
            }
        }
    }
    t.step += 1;
    false
}
