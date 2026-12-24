//! Проверка без человека: окно стоит за краем экрана, снимки делает сам egui, журнал пишется в папку FC_TEST.
//! Каждый шаг либо меняет состояние, либо снимает экран, но не оба сразу: снимок берётся со следующего кадра.
use crate::app::App;

pub struct Test {
    pub dir: std::path::PathBuf,
    pub step: usize,
    pub wait_until: f64,
    pub log: Vec<String>,
    pub t0: std::time::Instant,
    pub emoji: bool,                                 // FC_EMOJI: вместо тура снимаем кадры эмодзи
    pub got: std::sync::Arc<std::sync::atomic::AtomicUsize>, // сколько снимков уже записано
    pub asked: usize,
    pub input: Vec<egui::Event>,
}

impl Test {
    pub fn new(dir: String) -> Self {
        Self { dir: dir.into(), step: 0, wait_until: 0.0, log: vec![], t0: std::time::Instant::now(), emoji: std::env::var_os("FC_EMOJI").is_some(), got: Default::default(), asked: 0, input: vec![] }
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
    Type(&'static str),
    Do(fn(&mut App, &egui::Context, &mut Vec<String>)),
    WaitExport,
    Pointer(f32,f32,Option<bool>),
    WaitCam,
    WaitCinema,
}

// Реальный путь открытия и применения фонового результата. Фиксированная
// пауза пропускает медленные машины и не гарантирует, что рамки уже видны.
const CLIP_THUMBS_PLAN: &[S] = &[
    S::Wait(2.0),
    S::Do(|a,_,log| log.push(a.test_clip_thumbs())),
    S::Shot("clip-thumbs-wide"),
    S::Do(|_,ctx,_| ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)))),
    S::Wait(0.7),
    S::Shot("clip-thumbs-compact"),
    S::Do(|a,_,log| { a.test_select_first(); log.push(a.test_clip_thumbs()); }),
    S::Wait(0.7),
    S::Shot("clip-thumbs-selected"),
];

const START_PLAN: &[S] = &[
    S::Wait(0.7), S::Shot("start"),
    S::Pointer(445.,410.,Some(true)), S::Pointer(445.,410.,Some(false)),
    S::Wait(0.5), S::Shot("add-channel"),
    S::Type("Example"), S::Wait(0.45), S::Shot("nickname"), S::Wait(0.4)
];
const LINK_PLAN: &[S] = &[
    S::Wait(0.7), S::Pointer(685.,523.,Some(true)), S::Pointer(685.,523.,Some(false)),
    S::Wait(0.5), S::Shot("add-link"),
    S::Type("example.org"), S::Wait(0.4), S::Shot("link-text"), S::Wait(0.4)
];
const SETUP_PLAN: &[S] = &[
    S::Wait(0.8), S::Shot("welcome"),
    S::Do(|a,ctx,_| { a.test_onboarding(true); ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.))); }),
    S::Wait(0.9), S::Shot("welcome-more"), S::Wait(0.4)
];
const GLASS_PLAN: &[S] = &[
    S::Wait(0.65), S::Shot("clips"),
    S::Do(|a,_,_|a.test_preferences(2)), S::Wait(0.65), S::Shot("appearance"),
    S::Pointer(444.,240.,None), S::Wait(0.2),
    S::Pointer(462.,240.,None), S::Pointer(478.,240.,None), S::Pointer(493.,240.,None),
    S::Shot("reflection"), S::Wait(0.36), S::Shot("settled"),
    S::Pointer(680.,92.,None),S::Wait(0.3), S::Shot("rest"),S::Wait(0.3),
];

const COPY_PLAN: &[S] = &[
    S::Wait(0.7), S::Do(|a,_,_|a.test_preferences(1)), S::Wait(0.6), S::Shot("live"),
    S::Do(|a,_,_|a.test_preferences(2)), S::Wait(0.6), S::Shot("appearance"),
    S::Do(|a,_,_|a.test_preferences(3)), S::Wait(0.6), S::Shot("program"),
    S::Do(|a,_,_| {a.go_tab(0,a.now());a.test_kind(1);}), S::Wait(0.65), S::Shot("drafts-empty"),
    S::Do(|a,_,_|a.test_kind(2)), S::Wait(0.4), S::Shot("ready-empty"),
    S::Do(|a,_,_| {a.test_kind(0);a.test_ready(true);}), S::Wait(0.5), S::Shot("viewer-clips"),
    S::Do(|a,_,_| {a.test_ready(false);a.test_recording(0,false,true);}), S::Wait(0.6), S::Shot("find"),
    S::Do(|a,_,_| {a.test_close_recording(); a.go_tab(0,a.now());a.test_live_profile();}),
    S::Wait(0.7),S::Shot("streamer-profile"),S::Wait(0.4)
];

const CINEMA_ONLINE: &[S] = &[
    S::Wait(0.65),
    S::Do(|a,c,l|a.test_cinema(c,0,l)), S::Wait(0.5),
    S::Do(|a,c,l|a.test_cinema(c,11,l)), S::WaitCinema, S::Wait(0.5), S::Shot("movie"),
    S::Do(|a,c,l|a.test_cinema(c,12,l)), S::Wait(0.2), S::WaitCinema, S::Wait(0.4), S::Shot("range"),
    S::Do(|a,c,l|a.test_cinema(c,13,l)), S::WaitCinema, S::Wait(1.0),
    S::Do(|a,c,l|a.test_cinema(c,14,l)), S::WaitCinema, S::Wait(0.45),
    S::Do(|a,c,l|a.test_cinema(c,15,l)), S::WaitCinema, S::Wait(0.35),
    S::Do(|a,c,l|a.test_cinema(c,12,l)), S::Wait(0.2), S::WaitCinema, S::Wait(0.4), S::Shot("episode"),
    S::Do(|a,c,l|a.test_cinema(c,13,l)), S::WaitCinema, S::Wait(1.0),
    S::Do(|a,c,l|a.test_cinema(c,16,l)), S::WaitCinema, S::Wait(0.65), S::Shot("switch"),
    S::Do(|a,c,l|a.test_cinema(c,12,l)), S::Wait(0.3),
    S::Do(|a,c,l|a.test_cinema(c,13,l)), S::WaitCinema, S::Wait(1.0),
    S::Do(|a,c,l|a.test_cinema(c,10,l)), S::Wait(0.85), S::Shot("shelf"), S::Wait(0.5),
];

const CINEMA_PLAN: &[S] = &[
    S::Wait(0.65),
    S::Do(|a,c,l|a.test_cinema(c,0,l)), S::Wait(0.6), S::Shot("cinema"),
    S::Do(|a,c,l|a.test_cinema(c,1,l)), S::WaitCinema, S::Wait(0.5), S::Shot("results"),
    S::Do(|a,c,l|a.test_cinema(c,2,l)), S::WaitCinema, S::Wait(0.4), S::Shot("movie"),
    S::Do(|a,c,l|a.test_cinema(c,3,l)), S::WaitCinema, S::Wait(0.4), S::Shot("anime"),
    S::Do(|a,c,l|a.test_cinema(c,4,l)), S::WaitCinema, S::Wait(0.3), S::Shot("folder"),
    S::Do(|a,c,l|a.test_cinema(c,5,l)), S::WaitCinema, S::Wait(0.65), S::Shot("episode-one"),
    S::Do(|a,c,l|a.test_cinema(c,6,l)), S::Wait(0.7), S::Shot("dubbing"),
    S::Do(|a,c,l|a.test_cinema(c,7,l)), S::WaitCinema, S::Wait(0.7), S::Shot("episode-two"),
    S::Do(|a,c,l|a.test_cinema(c,8,l)), S::WaitCinema, S::Wait(0.7), S::Shot("resume"),
    S::Do(|a,c,l|a.test_cinema(c,9,l)), S::WaitCinema, S::Wait(0.6), S::Shot("select"),
    S::Do(|a,c,l|a.test_cinema(c,10,l)), S::Wait(0.8), S::Shot("shelf"), S::Wait(0.8),
];

const VIDEO_PLAN: &[S] = &[
    S::Wait(0.6),
    S::Do(|a,_,log|{a.go_tab(crate::app::VIDEO_TAB,a.now());a.test_video_library(0,log);}),
    S::Wait(0.7), S::Shot("all"),
    S::Do(|a,_,log|a.test_video_library(1,log)), S::Wait(0.45), S::Shot("youtube"),
    S::Do(|a,_,log|a.test_video_library(3,log)), S::Wait(0.45), S::Shot("web"),
    S::Do(|a,_,log|a.test_video_library(2,log)), S::Wait(0.7), S::Shot("file"),
    S::Do(|a,ctx,_|a.test_yt_preview(ctx,"offline")), S::Wait(0.7), S::Shot("preview"),
    S::Do(|a,ctx,_|a.test_video_input("лучшие моменты матча",false,ctx)), S::Wait(0.5), S::Shot("query"),
    S::Do(|a,ctx,_|a.test_video_input("https://rutube.ru/video/example/",false,ctx)), S::Wait(0.45), S::Shot("url"),
    S::Do(|a,ctx,_|a.test_video_input("X:/Видео/Нет такого ролика.mp4",true,ctx)), S::Wait(0.45), S::Shot("missing"),
    S::Do(|a,ctx,_|a.test_video_file(ctx)), S::Wait(0.7), S::Shot("import"),
    S::Do(|a,ctx,_|{a.test_close_recording(); a.test_video_input("",false,ctx); a.test_edit_video();}),
    S::Wait(1.7), S::Shot("editor"),
    S::Do(|a,_,_|a.editor.want_clips=true), S::Wait(0.7),S::Shot("return"),
    S::Do(|a,ctx,log|{
        log.push(a.test_history(9));
        a.test_video_library(0,log);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        a.test_theme(ctx,"light");
    }), S::Wait(0.8), S::Shot("small"),
    S::Do(|a,_,_|a.go_tab(0,a.now())), S::Wait(0.6), S::Shot("separate"), S::Wait(0.6),
];

const DRAG_PLAN:&[S]=&[
    S::Wait(0.5),S::Do(|a,_,_|a.go_tab(crate::app::DESKTOP_TAB,0.)),S::Wait(1.),
    S::Pointer(752.,198.,Some(true)),S::Pointer(720.,225.,None),S::Pointer(428.,352.,None),S::Wait(0.3),
    S::Shot("drag"),S::Pointer(428.,352.,Some(false)),S::Wait(0.45),S::Shot("moved"),
    S::Pointer(428.,352.,Some(true)),S::Pointer(400.,320.,None),S::Pointer(270.,191.,None),S::Wait(0.25),
    S::Pointer(270.,191.,Some(false)),S::Wait(0.5),S::Shot("dropped"),
    S::Pointer(270.,191.,Some(true)),S::Pointer(270.,191.,Some(false)),S::Wait(0.6),S::Shot("inside"),
    S::Pointer(1270.,90.,Some(true)),S::Pointer(1270.,90.,Some(false)),S::Wait(0.5),S::Shot("picker"),S::Wait(0.4)
];

const DESK_PLAN: &[S] = &[
    S::Wait(0.9), S::Shot("home"),
    S::Do(|a,_,_|a.test_select_first()),S::Wait(0.5),S::Shot("selected"),
    S::Do(|a,_,_|a.go_tab(crate::app::DESKTOP_TAB,0.)), S::Wait(1.3), S::Shot("desktop"),
    S::Do(|a,_,_|a.go_tab(5,0.)), S::Wait(0.7), S::Shot("preferences"),
    S::Do(|a,_,_|a.go_tab(2,0.)), S::Wait(0.6), S::Shot("recordings"),
    S::Do(|a,_,_|a.go_tab(crate::app::VIDEO_TAB,0.)), S::Wait(0.6), S::Shot("video"),
    S::Do(|a,_,_|a.go_tab(6,0.)), S::Wait(0.6), S::Shot("history"),
    S::Wait(0.4)
];

const FOLD_PLAN: &[S] = &[
    S::Wait(0.7), S::Shot("cards"),
    S::Do(|a,_,_|{let mut s=a.store.lock().unwrap();s.cfg.folded_cards.clear();}),S::Wait(0.2),
    S::Pointer(85.,216.,Some(true)), S::Pointer(85.,216.,Some(false)),
    S::Wait(0.35), S::Shot("group_folded"),
    S::Pointer(82.,285.,Some(true)), S::Pointer(82.,285.,Some(false)),
    S::Pointer(430.,470.,None), S::Wait(0.5), S::Shot("both_folded"), S::Wait(0.5),
];

const FRAME_SCENES: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,ctx,log|{
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.,800.)));
        log.push(a.test_cam_open());
    }),
    S::WaitCam,
    S::Do(|a,_,_|{
        let e=&mut a.editor.e;
        e.mode="split".into();
        e.default_rects();
        e.split_scene(e.dur/2.);
        e.active=1;
        e.remove_rect();
        e.select_scene(0.);
        e.add_rect();
        a.editor.tool_top_test(0);
    }),
    S::Wait(0.8),S::Shot("frames"),
    S::Do(|a,_,_|{a.editor.preview_test_scene(2);a.editor.tool_top_test(2);a.editor.preview_test_scene(3);}),
    S::Wait(1.),S::Shot("times"),S::Wait(0.8),
];

const CAMERA_PLAN: &[S] = &[
    S::Wait(0.5),
    S::Do(|a, ctx, log| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280., 800.)));
        log.push(a.test_cam_open());
        a.editor.tool_top_test(0);
    }),
    S::WaitCam,
    S::Wait(0.5),
    S::Do(|a, _, log| log.push(a.editor.cam_state_test())),
    S::Shot("camera"),
    S::Wait(1.0),
];

const MASK_PLAN: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,ctx,log|{
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        log.push(a.test_cam_open()); a.editor.tool_top_test(0);
    }),
    S::WaitCam,S::Wait(0.8),S::Shot("plain"),
    S::Do(|a,_,_|a.editor.test_frame_option(crate::edit::FrameShape::RoundedAt(32))),
    S::Wait(0.7),S::Shot("rounded"),
    S::Do(|a,_,_|a.editor.test_frame_option(crate::edit::FrameShape::Circle)),
    S::Wait(0.7),S::Shot("circle"),
    S::Do(|a,ctx,_|{ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.,800.)));
        a.editor.test_frame_option(crate::edit::FrameShape::Portrait);}),
    S::Wait(1.),S::Shot("portrait"),
    S::Do(|a,_,_|a.editor.test_frame_option(crate::edit::FrameShape::Oval)),
    S::Wait(0.7),S::Shot("oval"), S::Wait(0.6),
];

const TEXTFIT_PLAN: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.,800.)));
        a.test_features(7);
    }),
    S::WaitCam, S::Wait(0.6),
    S::Do(|a,_,_| a.editor.overlay_test_scene(0)), S::Wait(0.7),
    S::Do(|a,_,_| {
        for step in [1, 2, 3, 10] { a.editor.overlay_test_scene(step); }
    }), S::Wait(0.9), S::Shot("overlap"),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1440.,960.)));
        a.editor.overlay_test_scene(11);
    }), S::Wait(0.9), S::Shot("long"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(12)), S::Wait(0.7), S::Shot("corner"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(13)), S::Wait(0.7), S::Shot("landscape"),
    S::Wait(0.5),
];

const OVERLAY_PLAN: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        a.test_features(7);
    }),
    S::WaitCam, S::Wait(0.6),
    S::Do(|a,_,_| a.editor.overlay_test_scene(0)), S::Wait(0.8), S::Shot("text"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(1)), S::Wait(0.8), S::Shot("blur"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(6)), S::Wait(0.8), S::Shot("large"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(7)), S::Wait(0.3),
    S::Do(|a,_,_| a.editor.overlay_test_scene(2)), S::Wait(0.8), S::Shot("expanded"),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.,800.)));
        a.editor.overlay_test_scene(3);
    }), S::Wait(0.8), S::Shot("overlap"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(4)), S::Wait(0.8), S::Shot("after"),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1440.,960.)));
        a.editor.overlay_test_scene(5);
        a.editor.overlay_test_scene(8);
    }), S::Wait(1.2), S::Shot("under"),
    S::Do(|a,_,_| a.editor.overlay_test_scene(9)), S::Wait(0.7), S::Shot("above"),
    S::Do(|a,_,_| {a.editor.overlay_test_scene(5); a.editor.timeline_test_scene();}),
    S::Wait(0.7), S::Shot("subtitles"),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        a.editor.tool_top_test(3);
    }), S::Wait(0.7), S::Shot("media"),
    S::Do(|a,_,_| a.editor.tool_top_test(4)), S::Wait(0.6), S::Shot("background"),
    S::Do(|a,_,_| a.editor.tool_top_test(5)), S::Wait(0.6), S::Shot("look"),
    S::Do(|a,_,_| a.editor.tool_top_test(0)), S::Wait(0.6), S::Shot("frames"),
    S::Do(|a,_,_| {a.go_tab(5,a.now());a.test_preferences(4);}), S::Wait(0.7), S::Shot("neural"),
    S::Do(|a,_,_| a.test_page(2,a.now())), S::Wait(0.7), S::Shot("log"),
    S::Do(|a,_,_| a.test_page(0,a.now())), S::Wait(0.6), S::Shot("settings"),
    S::Do(|a,_,_| a.go_tab(0,a.now())), S::Wait(0.6), S::Shot("clips"),
    S::Do(|a,_,_| a.go_tab(2,a.now())), S::Wait(0.6), S::Shot("recordings"),
    S::Do(|a,_,_| a.go_tab(3,a.now())), S::Wait(0.6), S::Shot("youtube"),
    S::Do(|a,_,_| a.go_tab(crate::app::VIDEO_TAB,a.now())), S::Wait(0.6), S::Shot("files"),
    S::Do(|a,_,_| a.go_tab(6,a.now())), S::Wait(0.6), S::Shot("history"), S::Wait(0.6),
];

// Узкая панель с предложенными и уже добавленными сигналами на том же клипе.
const CENSOR_PLAN: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        a.test_kind(3);
        a.test_open_first(a.now());
        a.editor.tool_top_test(2);
    }),
    S::Wait(1.3), S::Shot("words"),
    S::Do(|a,ctx,_|{
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360.,840.)));
        a.editor.e.words=vec![
            crate::subs::Word {t0:1.4,t1:1.8,text:"хуйня".into()},
            crate::subs::Word {t0:2.2,t1:2.7,text:"орбита".into()},
            crate::subs::Word {t0:3.1,t1:3.7,text:"сюрприз".into()},
        ];
        a.editor.e.speech_origin=crate::editor_ui::SpeechOrigin::capture(&a.editor.e);
        a.editor.seek_test(3.0);
    }),
    S::Wait(0.9), S::Shot("proposed"),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        a.editor.test_bleep();
    }),
    S::Wait(1.2), S::Shot("signals"),
    S::Wait(0.7),
];

const CATALOG_PLAN: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,ctx,_| {ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));a.test_features(7);}),
    S::Wait(0.7),
    S::Do(|a,_,_|a.editor.test_catalog(2,"https://t.me/addstickers/HotCherry")),
    S::Wait(9.0), S::Shot("stickers"),
    S::Do(|a,_,_|a.editor.test_catalog(2,"https://t.me/addemoji/EmojiStatus")),
    S::Wait(9.0), S::Shot("emoji"),
    S::Do(|a,_,_|a.editor.test_catalog(0,"кот")),
    S::Wait(18.0), S::Shot("gif"),
    S::Do(|a,_,_|a.editor.test_catalog(0,"Giphy stickers")),
    S::Wait(18.0), S::Shot("gif-art"), S::Wait(1.0),
];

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
    S::Do(|a, _, _| a.go_tab(crate::app::VIDEO_TAB, a.now())),
    S::Wait(0.7),
    S::Shot("03m_movies"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.go_tab(5, a.now())),
    S::Wait(0.7),
    S::Shot("04_settings"),
    S::Wait(0.2),
    S::Do(|a, _, _| a.test_preferences(4)),
    S::Wait(0.7),
    S::Shot("05_neural"),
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
        e.texts.push(crate::edit::Text { text: "ЧАТ В ШОКЕ".into(), font: crate::paint::available()[0].clone(), size: 90.0, color: "Жёлтый".into(), x: 0.5, y: 0.2, anim: "Выскакивает".into(), out: "Без анимации".into(), at: 0.0, length: None });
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
        a.test_kind(2);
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
    // несколько клипов в редакторе: открыть два, поправить первый, перейти ко второму и вернуться
    S::Do(|a, _, log| {
        let r = a.test_open_two(a.now());
        log.push(r);
    }),
    S::Wait(1.0),
    S::Do(|a, _, log| log.push(a.editor.queue_test(0))),
    S::Wait(0.3),
    S::Shot("17_queue_first"),
    S::Wait(0.2),
    S::Do(|a, _, log| log.push(a.editor.queue_test(1))),
    S::Wait(1.0),
    S::Shot("18_queue_second"),
    S::Wait(0.2),
    S::Do(|a, _, log| log.push(a.editor.queue_test(2))),
    S::Wait(0.8),
    // автопоиск вебки при первом открытии клипа: ждём поиск в фоне, смотрим рамки
    S::Do(|a, _, log| log.push(a.test_cam_open())),
    S::Wait(8.0),
    S::Do(|a, _, log| {
        log.push(a.editor.cam_state_test());
        log.push(format!("строка состояния: {}", a.test_status()));
    }),
    S::Shot("19c_cam_auto"),
    S::Wait(0.3),
    // стример в эфире встаёт первым в списке слева
    S::Do(|a, _, log| log.push(a.test_live_second())),
    S::Wait(1.0),
    S::Shot("19d_live_first"),
    S::Wait(0.3),
    // вкладка «Картинка»: цвет, кожа и чёткость у сохранения
    S::Do(|a, _, _| {
        a.editor.look_test();
        a.editor.tool_top_test(5);
    }),
    S::Wait(1.2),
    S::Shot("19l_look"),
    S::Wait(0.2),
    // окно «Собрать клипы зрителей» в обычном окне и в самом маленьком
    S::Do(|a, _, _| a.test_ready(true)),
    S::Wait(0.8),
    S::Shot("19_ready"),
    S::Wait(0.2),
    S::Do(|_, ctx, _| ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 680.0)))),
    S::Wait(1.0),
    S::Shot("20_ready_small"),
    S::Wait(0.2),
    S::Do(|a, ctx, _| {
        a.test_ready(false);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360.0, 820.0)));
    }),
    S::Wait(0.5),
];

// Два запуска с одной тестовой библиотекой. Второй должен открыть проект с диска.
// Изолированный профиль содержит черновик с коротким тестовым видео.
fn survey_size() -> egui::Vec2 {
    if std::env::var("FC_TEST_SURVEY").as_deref()==Ok("wide"){egui::vec2(1480.,900.)}else{egui::vec2(1100.,680.)}
}
// Isolated sample library. The test driver provides the local files and a
// public channel with watching turned off. This plan never starts an export.
const LIBRARY: &[S] = &[
    S::Do(|a,ctx,_|{
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1331.,798.)));
        a.go_tab(0,a.now());
    }),
    S::Wait(2.2), S::Shot("clips"), S::Wait(0.15),
    S::Do(|a,_,_|a.go_tab(2,a.now())), S::Wait(5.2), S::Shot("records"), S::Wait(0.15),
    S::Do(|a,_,_|a.go_tab(6,a.now())), S::Wait(0.5), S::Shot("history"), S::Wait(0.15),
    S::Do(|a,_,_|a.go_tab(3,a.now())), S::Wait(0.5), S::Shot("video"), S::Wait(0.15),
    S::Do(|a,_,_|a.test_preferences(2)), S::Wait(0.5), S::Shot("style"), S::Wait(0.15),
    S::Do(|a,_,_|a.test_preferences(4)), S::Wait(0.5), S::Shot("models"), S::Wait(0.15),
    S::Do(|a,_,_| {
        a.go_tab(0,a.now());
        a.test_kind(3);
        let fixture=a.visible(0).into_iter().find(|c|c.id=="qa-first")
            .expect("QA library requires the local qa-first clip");
        a.open_editor(Some(fixture),a.now());
    }),
    S::Wait(1.0), S::Do(|a,_,_|{
        a.editor.survey_test(0);
        a.editor.e.mode="split".into();
        a.editor.e.default_rects();
    }),
    S::Wait(0.6), S::Shot("frames"), S::Wait(0.2),
    S::Pointer(1284.,88.,None), S::Wait(0.15),
    S::Pointer(1284.,88.,Some(true)), S::Wait(0.04), S::Pointer(1284.,88.,Some(false)),
    S::Wait(0.3), S::Shot("clicked"), S::Wait(0.18),
    S::Do(|_,ctx,log|{
        let id=egui::Id::unique("export_container_picker");
        log.push(format!("format picker by click: {}",egui::Popup::is_id_open(ctx,id)));
        egui::Popup::open_id(ctx,id);
    }),
    S::Wait(0.4), S::Shot("formats"), S::Wait(0.18),
];

const SURVEY: &[S] = &[
    S::Do(|_,ctx,_|ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(survey_size()))),
    S::Do(|a,_,_| a.go_tab(0,a.now())), S::Wait(0.45), S::Shot("clips"), S::Wait(0.12),
    S::Pointer(1024.,28.,None), S::Wait(0.08), S::Shot("gear1"),
    S::Wait(0.21), S::Shot("gear2"), S::Pointer(1024.,28.,Some(true)),
    S::Wait(0.10), S::Shot("press"), S::Wait(0.15), S::Pointer(455.,28.,Some(false)),
    S::Wait(0.4), S::Shot("gear3"),
    S::Do(|a,_,_| a.go_tab(2,a.now())), S::Wait(0.45), S::Shot("records"), S::Wait(0.12),
    S::Do(|a,_,_| a.go_tab(4,a.now())), S::Wait(0.45), S::Shot("desk"), S::Wait(0.12),
    S::Do(|a,_,_| a.go_tab(3,a.now())), S::Wait(0.45), S::Shot("video"), S::Wait(0.12),
    S::Do(|a,_,_| a.go_tab(6,a.now())), S::Wait(0.45), S::Shot("history"), S::Wait(0.12),
    S::Do(|a,_,_| a.test_preferences(0)), S::Wait(0.45), S::Shot("save"), S::Wait(0.12),
    S::Do(|a,_,_| a.test_preferences(1)), S::Wait(0.45), S::Shot("live"), S::Wait(0.12),
    S::Do(|a,_,_| a.test_preferences(2)), S::Wait(0.45), S::Shot("style"), S::Wait(0.12),
    S::Do(|a,_,_| a.test_preferences(3)), S::Wait(0.45), S::Shot("program"), S::Wait(0.12),
    S::Do(|a,_,_| a.test_preferences(4)), S::Wait(0.45), S::Shot("models"), S::Wait(0.12),
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(survey_size()));
        a.test_yt_clips();
        a.go_tab(crate::app::VIDEO_TAB,a.now());
        a.test_kind(3);
        let fixture = a.visible(crate::app::VIDEO_LIST).into_iter().find(|c|c.id=="qa-first")
            .expect("QA export needs local qa-first in isolated Video library");
        a.open_editor(Some(fixture),a.now());
        assert!(!a.editor.e.path.is_empty(), "QA export could not open the local fixture");
    }),
    S::Wait(0.9),
    S::Do(|a,_,_| a.editor.survey_test(0)), S::Wait(0.45), S::Shot("frames"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(12)), S::Wait(1.), S::Shot("splice"), S::Wait(0.18),
    S::Do(|a,_,_| a.editor.survey_test(1)), S::Wait(0.45), S::Shot("text"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(2)), S::Wait(0.45), S::Shot("subs"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(3)), S::Wait(0.45), S::Shot("media"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(4)), S::Wait(0.45), S::Shot("background"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(5)), S::Wait(0.45), S::Shot("picture"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(6)), S::Wait(0.45), S::Shot("blur"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(7)), S::Wait(0.45), S::Shot("sound"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(8)), S::Wait(0.45), S::Shot("more"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(9)), S::Wait(0.45), S::Shot("director"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(10)), S::Wait(0.45), S::Shot("publish"), S::Wait(0.12),
    S::Do(|a,_,_| a.editor.survey_test(11)), S::Wait(0.45), S::Shot("tracks"), S::Wait(0.12),
];

const EXPORT_PROGRESS_PLAN: &[S] = &[
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));
        a.test_yt_clips();
        a.go_tab(crate::app::VIDEO_TAB,a.now());
        a.test_kind(3);
        let fixture = a.visible(crate::app::VIDEO_LIST).into_iter().find(|c|c.id=="qa-first")
            .expect("QA export needs local qa-first in isolated Video library");
        a.open_editor(Some(fixture),a.now());
        assert!(!a.editor.e.path.is_empty(), "QA export could not open the local fixture");
    }),
    S::Wait(1.0), S::Shot("before"),
    S::Do(|a,_,_| a.editor.export_test()),
    S::Wait(3.2), S::Shot("progress"),
    S::Wait(2.2), S::Shot("progress_later"),
    S::Do(|a,_,_| {
        if std::env::var("FC_TEST_EXPORT_PROGRESS").as_deref()==Ok("stop") {
            a.editor.stop_export_test();
        }
    }),
    S::WaitExport, S::Wait(0.5), S::Shot("result"),
    S::Do(|a,_,log| {
        log.push(format!("Черновик {} · экспорт {:?}",a.editor.has_draft("qa-first"),a.test_edited_file()));
    }),
    S::Wait(0.4), S::Do(|a,_,_| a.editor.test_output_options()),
    S::Wait(0.4), S::Shot("publication"), S::Wait(0.35),
];

const DRAFT_PLAN: &[S] = &[
    S::Do(|a, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 680.0)));
        a.test_yt_clips();
        a.go_tab(3, a.now());
        a.test_kind(1);
    }),
    S::Wait(0.7),
    S::Shot("work_before"),
    S::Do(|a, _, log| {
        log.push(format!("Черновиков при запуске: {}", a.visible(crate::app::VIDEO_LIST).len()));
        a.test_kind(3);
        let clips = a.visible(crate::app::VIDEO_LIST);
        let Some(clip) = clips.iter().find(|c| c.id == "qa-first") else { return };
        a.open_editor(Some(clip.clone()), a.now());
        if std::env::var("FC_TEST_DRAFTS").as_deref() == Ok("create") {
            a.editor.e.volume = 0.63;
            a.editor.e.speed = 1.25;
            a.editor.e.subs = vec![crate::subs::Phrase { t0: 0.2, t1: 1.8, text: "Субтитры в черновике".into() }];
            a.editor.seek_test(0.7);
        }
    }),
    S::Wait(1.2),
    S::Do(|a, _, log| {
        log.push(format!("Правки: {} ×{}, {:?}", a.editor.e.volume, a.editor.e.speed, a.editor.e.subs));
        log.push(a.editor.clock_test());
        if std::env::var("FC_TEST_DRAFTS").as_deref() == Ok("resume") {
            a.editor.export_test();
        } else {
            let second = a.visible(crate::app::VIDEO_LIST).into_iter().find(|c| c.id == "qa-second");
            a.open_editor(second, a.now());
        }
    }),
    S::WaitExport,
    S::Do(|a, _, log| {
        a.go_tab(3, a.now());
        a.test_kind(1);
        log.push(format!("Черновиков после: {}, без правок: {}", a.visible(crate::app::VIDEO_LIST).len(), !a.editor.has_draft("qa-second")));
        if std::env::var("FC_TEST_DRAFTS").as_deref() == Ok("resume") {
            a.test_kind(2);
            log.push(format!("Экспорт: {:?}", a.test_edited_file()));
        }
    }),
    S::Wait(0.9),
    S::Shot("work_after"),
    S::Wait(0.7),
];

const SPEED_PLAN: &[S] = &[
    S::Do(|a, ctx, log| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 680.0)));
        log.push(a.test_history(1));
        a.editor.speed_test(1.25, 1.0);
    }),
    S::Wait(1.2),
    S::Shot("narrow"),
    S::Do(|a, _, _| a.editor.speed_test(3.75, 0.6)),
    S::Wait(0.7),
    S::Shot("custom"),
    S::Do(|a, _, _| a.editor.speed_track_test(true)),
    S::Wait(0.7),
    S::Shot("zoom_audio"),
    S::Do(|a, _, _| a.editor.timeline_test_scene()),
    S::Wait(0.7),
    S::Shot("tracks"),
    // Тянем конец последней фразы до соседнего края медиа (5 с).
    S::Pointer(274.,389.,Some(true)),
    S::Pointer(198.,389.,None), S::Wait(0.25), S::Shot("snap"),
    S::Pointer(198.,389.,Some(false)), S::Pointer(6.,48.,None), S::Wait(0.15),
    S::Do(|a,_,_| a.editor.timeline_test_scene()),
    S::Do(|a,_,_| a.editor.preview_test_scene(0)), S::Wait(0.7), S::Shot("big_result"),
    S::Do(|a,_,_| a.editor.preview_test_scene(1)), S::Wait(0.7), S::Shot("big_source"),
    S::Do(|a,_,_| a.editor.preview_test_scene(2)), S::Wait(0.8), S::Shot("phrase_end"),
    S::Do(|a,_,_| a.editor.preview_test_scene(3)), S::Wait(0.8), S::Shot("phrase_start"),
    S::Do(|a, ctx, _| {
        a.editor.timeline_test_scene();
        a.editor.speed_track_test(false);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.0, 720.0)));
        a.editor.speed_test(1.5, 0.6);
    }),
    S::Wait(0.8),
    S::Shot("medium"),
    S::Do(|a, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1500.0, 880.0)));
        a.editor.speed_test(5.0, 1.0);
    }),
    S::Wait(0.8),
    S::Shot("wide"),
    S::Wait(1.0),
];

const HISTORY_PLAN: &[S] = &[
    S::Do(|a, ctx, log| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 680.0)));
        log.push(a.test_history(0));
    }),
    S::Wait(1.0),
    S::Shot("history_before"),
    S::Do(|a, _, log| log.push(a.test_history(1))),
    S::Wait(1.1),
    S::Shot("history_open"),
    S::Do(|a, _, log| log.push(a.test_history(3))),
    S::Wait(2.5),
    S::Do(|a, _, log| log.push(a.test_history(4))),
    S::Do(|a, _, log| log.push(a.test_history(2))),
    S::Wait(0.7),
    S::Do(|a, _, log| log.push(a.test_history(0))),
    S::Wait(1.1),
    S::Shot("history_after"),
    S::Wait(0.7),
];

const FEATURES: &[S] = &[
    S::Do(|a,ctx,_| {ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.)));a.test_features(0);}),
    S::Wait(1.0), S::Shot("clips"),
    S::Do(|a,_,_|a.test_features(1)), S::Wait(0.7), S::Shot("compilation"),
    S::Do(|a,_,_|a.test_features(2)), S::Wait(0.7), S::Shot("live"),
    S::Do(|a,_,_|a.test_features(3)), S::Wait(0.6), S::Shot("recording"),
    S::Do(|a,_,_|a.test_features(4)), S::Wait(0.7), S::Shot("modes"),
    S::Do(|a,_,_|a.test_features(5)), S::Wait(0.6), S::Shot("speech"),
    S::Do(|a,_,_|a.test_features(6)), S::Wait(7.5), S::Shot("search"),
    S::Do(|a,_,_|a.test_features(7)), S::Wait(1.1), S::Shot("media"),
    S::Do(|a,_,_|a.test_features(8)), S::Wait(4.0), S::Shot("library"), S::Wait(0.8),
    S::Do(|a,_,_|a.test_features(9)), S::Wait(0.7), S::Shot("full"),
    S::Do(|a,_,_|a.test_features(10)), S::Wait(1.7), S::Shot("original"),
    S::Do(|a,_,_|a.test_features(14)), S::Wait(0.8), S::Shot("shapes"),
    S::Do(|a,_,_|a.test_features(15)), S::Wait(0.5), S::Shot("undo-shapes"),
    S::Do(|a,_,_|a.test_features(11)), S::Wait(1.5), S::Shot("expanded"),
    S::Do(|a,_,_|a.test_features(12)), S::Wait(0.7), S::Shot("drafts"),
    S::Do(|a,_,_|a.test_features(13)), S::Wait(0.7), S::Shot("history"),
];

const PREVIEW_PLAN: &[S] = &[
    S::Do(|a, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 680.0)));
        a.go_tab(3, a.now());
        a.test_yt_preview(ctx, &std::env::var("FC_TEST_PREVIEW").unwrap_or_default());
    }),
    S::Wait(1.0),
    S::Shot("loading"),
    S::Wait(8.0),
    S::Do(|a, _, log| log.push(a.test_yt_status())),
    S::Shot("results"),
    S::Wait(6.0),
    S::Do(|a, _, log| log.push(a.test_yt_status())),
    S::Shot("final"),
    S::Wait(0.8),
];

const RECORDING_PLAN: &[S] = &[
    S::Do(|a, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.0, 680.0)));
        a.test_recording(0, true, true);
    }),
    S::Wait(1.0),
    S::Shot("recording_moments"),
    S::Wait(0.5),
    S::Do(|a, _, _| a.test_recording(1, true, false)),
    S::Wait(0.6),
    S::Shot("recording_slices_online"),
    S::Wait(0.5),
    S::Do(|a, _, _| a.test_recording(1, false, false)),
    S::Wait(0.6),
    S::Shot("recording_slices_local"),
    S::Wait(0.5),
    S::Do(|a, _, _| {
        a.test_close_recording();
        let Ok(src) = std::env::var("FC_TEST_RECORDING_MEDIA") else { return };
        let clip = crate::store::Clip {
            id: "timeline-test".into(),
            src,
            title: "Таймкод момента и субтитры".into(),
            rest: serde_json::Map::from_iter([("moment_offset".into(), 1790u64.into())]),
            ..Default::default()
        };
        a.open_editor(Some(clip), a.now());
        a.editor.e.b = a.editor.e.dur.min(8.0);
        a.editor.e.subs = vec![
            crate::subs::Phrase { t0: 0.5, t1: 2.0, text: "Субтитры можно править здесь".into() },
            crate::subs::Phrase { t0: 2.6, t1: 3.8, text: "Начало и конец рядом с фразой".into() },
        ];
        let _ = a.editor.sub_drag_test();
        a.editor.tool_top_test(2);
    }),
    S::Wait(1.0),
    S::Shot("recording_editor"),
    S::Do(|a, _, log| {
        if std::env::var_os("FC_TEST_RECORDING_MEDIA").is_some() {
            log.push(a.editor.add_banner_test().unwrap_or_default());
            a.editor.play_test(0.0);
        }
    }),
    S::Wait(1.3),
    S::Shot("recording_banner_early"),
    S::Do(|a, _, log| {
        a.editor.play_test(0.0);
        log.push(format!("Пауза: {}", a.editor.clock_test()));
    }),
    S::Wait(0.45),
    S::Do(|a, _, log| {
        log.push(format!("Пауза через 0,45 с: {}", a.editor.clock_test()));
        a.editor.play_test(0.0);
    }),
    S::Wait(0.6),
    S::Shot("recording_banner_late"),
    S::Do(|a, _, log| log.push(format!("После продолжения: {}", a.editor.clock_test()))),
    S::Wait(2.0),
    S::Do(|a, _, log| log.push(format!("После медиа: {}", a.editor.clock_test()))),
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
    let plan = if std::env::var_os("FC_TEST_LIBRARY").is_some() { LIBRARY }
        else if std::env::var_os("FC_TEST_CLIP_THUMBS").is_some() { CLIP_THUMBS_PLAN }
        else if std::env::var_os("FC_TEST_GLASS").is_some() { GLASS_PLAN }
        else if std::env::var_os("FC_TEST_START").is_some() { START_PLAN }
        else if std::env::var_os("FC_TEST_CINEMA").is_some() && std::env::var_os("FC_TEST_CINEMA_REMOTE").is_some() { CINEMA_ONLINE }
        else if std::env::var_os("FC_TEST_CINEMA").is_some() { CINEMA_PLAN }
        else if std::env::var_os("FC_TEST_VIDEO").is_some() { VIDEO_PLAN }
        else if std::env::var_os("FC_TEST_LINK").is_some() { LINK_PLAN }
        else if std::env::var_os("FC_TEST_WELCOME").is_some() { SETUP_PLAN }
        else if std::env::var_os("FC_TEST_COPY").is_some() { COPY_PLAN }
        else if std::env::var_os("FC_TEST_DRAG").is_some(){DRAG_PLAN}
        else if std::env::var_os("FC_TEST_DESK").is_some() { DESK_PLAN }
        else if std::env::var_os("FC_TEST_FOLD").is_some() { FOLD_PLAN }
        else if std::env::var_os("FC_TEST_SCENES").is_some() { FRAME_SCENES }
        else if std::env::var_os("FC_TEST_CENSOR").is_some() { CENSOR_PLAN }
        else if std::env::var_os("FC_TEST_FEATURES").is_some() { FEATURES }
        else if std::env::var_os("FC_TEST_TEXTFIT").is_some() { TEXTFIT_PLAN }
        else if std::env::var_os("FC_TEST_OVERLAYS").is_some() { OVERLAY_PLAN }
        else if std::env::var_os("FC_TEST_MASKS").is_some() { MASK_PLAN }
        else if std::env::var_os("FC_TEST_CAMERA").is_some() { CAMERA_PLAN }
        else if std::env::var_os("FC_TEST_CATALOG").is_some() { CATALOG_PLAN }
        else if std::env::var_os("FC_TEST_SPEED").is_some() { SPEED_PLAN }
        else if std::env::var_os("FC_TEST_HISTORY").is_some() { HISTORY_PLAN }
        else if std::env::var_os("FC_TEST_PREVIEW").is_some() { PREVIEW_PLAN }
        else if std::env::var_os("FC_TEST_SURVEY").is_some() { SURVEY }
        else if std::env::var_os("FC_TEST_EXPORT_PROGRESS").is_some() { EXPORT_PROGRESS_PLAN }
        else if std::env::var_os("FC_TEST_DRAFTS").is_some() { DRAFT_PLAN }
        else if std::env::var_os("FC_TEST_RECORDING").is_some() { RECORDING_PLAN } else { PLAN };
    let Some(s) = plan.get(t.step) else {
        let _ = std::fs::write(t.dir.join("log.txt"), t.log.join("\n"));
        return true;
    };
    match s {
        S::Wait(sec) => t.wait_until = now + sec,
        S::Shot(name) => shot(ctx, &t.dir, name),
        S::Type(text) => t.input.push(egui::Event::Text((*text).to_owned())),
        S::Do(f) => f(app, ctx, &mut t.log),
        S::Pointer(x,y,button) => {
            let pos = egui::pos2(*x,*y);
            t.input.push(egui::Event::PointerMoved(pos));
            if let Some(pressed) = *button {
                t.input.push(egui::Event::PointerButton { pos, button:egui::PointerButton::Primary, pressed, modifiers:Default::default() });
            }
        }
        S::WaitCam if app.editor.cam_pending_test() => {
            if now < 150.0 {
                t.wait_until = now + 0.1;
                return false;
            }
            t.log.push("Автопоиск не завершился за отведённое время".into());
        }
        S::WaitCam => {}
        S::WaitCinema => {
            if app.test_cinema_waiting() && now<120. {
                t.wait_until=now+0.12;
                return false;
            }
        }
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

/// FC_EMOJI: кадры эмодзи с Фастиком. Клетки по 8 штук на снимке, каждый кадр дважды: на чёрном и на белом,
/// из пары потом восстанавливается прозрачность. Возвращает true, когда всё снято.
pub fn emoji(ui: &mut egui::Ui, t: &mut Test) -> bool {
    use crate::logo::{emoji_frame, EMOJI};
    use std::sync::atomic::Ordering;
    const PER: usize = 8; // 4 x 2 клетки
    const FPS: f32 = 30.0;
    const PT: f32 = 80.0; // шаг сетки в точках; клетка эмодзи меньше и стоит по центру
    let ctx = ui.ctx().clone();
    let scale = 320.0 / PT; // 80 точек = 320 пикселей
    if (ctx.pixels_per_point() - scale).abs() > 0.01 {
        ctx.set_pixels_per_point(scale);
        ctx.request_repaint();
        return false;
    }
    let frames = EMOJI.iter().map(|e| (e.dur * FPS).round() as usize).max().unwrap_or(1);
    let batches = EMOJI.len().div_ceil(PER);
    let total = batches * 2 * frames;
    // снимок предыдущего шага ещё не записан: рисуем тот же кадр и ждём
    let done = t.got.load(Ordering::Relaxed);
    let cur = if t.asked > done { t.asked - 1 } else { t.asked };
    if cur >= total {
        let list: Vec<String> = EMOJI.iter().enumerate().map(|(k, e)| format!("{k} {} {} {}", e.name, e.cell, (e.dur * FPS).round() as usize)).collect();
        let _ = std::fs::write(t.dir.join("emoji.txt"), list.join("\n"));
        return true;
    }
    let (batch, rest) = (cur / (2 * frames), cur % (2 * frames));
    let (white, f) = (rest / frames == 1, rest % frames);
    let bg = if white { egui::Color32::WHITE } else { egui::Color32::BLACK };
    let mut p = crate::w::palette("dark");
    p.dark = false; // «z» во сне с тёмной обводкой: видны и на светлой теме
    let pnt = ctx.layer_painter(egui::LayerId::background());
    pnt.rect_filled(ctx.content_rect(), 0.0, bg);
    for n in 0..PER {
        let k = batch * PER + n;
        let Some(e) = EMOJI.get(k) else { break };
        let c = egui::pos2((n % 4) as f32 * PT + PT / 2.0, (n / 4) as f32 * PT + PT / 2.0);
        let cell = egui::Rect::from_center_size(c, egui::vec2(e.cell, e.cell));
        let tt = (f as f32 / FPS).min(e.dur - 1.0 / FPS);
        emoji_frame(&pnt, cell, &p, k, tt);
    }
    if t.asked == done {
        let path = t.dir.join(format!("b{batch}_{}_{f:03}.png", if white { "w" } else { "k" }));
        let got = t.got.clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
            let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if let Some(im) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, raw) {
                let _ = im.save(&path);
            }
            got.fetch_add(1, Ordering::Relaxed);
        })));
        t.asked += 1;
    }
    ctx.request_repaint();
    false
}
