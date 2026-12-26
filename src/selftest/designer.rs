//! Offline library tour for debug builds. Run with the isolated designerQA
//! profile at the default window size and 100% application scale.
use super::S;
use crate::app::App;

fn blur(ctx: &egui::Context) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

fn report(a: &mut App, _: &egui::Context, log: &mut Vec<String>) {
    log.push(a.test_library_state());
}

/// First visit to Settings → OBS Studio. The isolated test profile contains
/// no vault, clips or watched channels. FC_TEST also suppresses the OBS worker.
pub(super) const OBS_FIRST: &[S] = &[
    S::Wait(0.65),
    S::Do(|app, _, _| {
        app.test_preferences(7);
        app.test_scroll(0.);
    }),
    S::Wait(1.4),
    S::Do(|_, ctx, log| {
        let size = ctx.content_rect().size() * ctx.pixels_per_point();
        log.push(format!("obs-first px={:.0}x{:.0}", size.x, size.y));
    }),
    S::Shot("01-obs-first"),
    S::Wait(0.4),
];

pub(super) const PLAN: &[S] = &[
    S::Wait(2.),
    S::Do(|a, _, log| log.push(a.test_clip_thumbs())),
    S::Shot("01-clips"),
    S::Pointer(356., 185., None),
    S::Wait(0.18),
    S::Shot("02-hover"),
    S::Pointer(356., 185., Some(true)),
    S::Pointer(356., 185., Some(false)),
    S::Wait(0.52),
    S::Do(report),
    S::Shot("03-single"),
    S::Pointer(603., 185., Some(true)),
    S::Pointer(603., 185., Some(false)),
    S::Pointer(320., 60., None),
    S::Wait(0.4),
    S::Do(report),
    S::Shot("04-batch"),
    S::Do(|_, ctx, _| ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100., 680.)))),
    S::Wait(0.55),
    S::Shot("05-compact"),
    S::Do(|a, _, _| a.test_library_filter(true, "")),
    S::Wait(0.42),
    S::Shot("06-rows"),
    S::Do(|a, _, _| a.test_library_filter(false, "чего точно нет в библиотеке")),
    S::Wait(0.36),
    S::Shot("07-no-results"),
    S::Do(|a, ctx, _| {
        a.test_library_filter(false, "");
        blur(ctx);
    }),
    S::Wait(0.25),
    S::Paste("https://clips.twitch.tv/DesignerLocalFixture"),
    S::Wait(0.42),
    S::Do(report),
    S::Shot("08-clip-url"),
    S::Do(|a, ctx, _| {
        blur(ctx);
        a.test_local_recordings(false);
    }),
    S::Wait(0.5),
    S::Shot("09-recordings"),
    S::Do(|a, _, _| a.test_local_recordings(true)),
    S::Wait(0.42),
    S::Shot("10-recording-rows"),
    S::Paste("https://www.twitch.tv/videos/123456789"),
    S::Wait(0.42),
    S::Do(report),
    S::Shot("11-recording-url"),
    S::Do(|a, ctx, _| {
        blur(ctx);
        a.test_local_recordings(false);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360., 820.)));
    }),
    S::Wait(0.6),
    S::Shot("12-recordings-wide"),
    S::Do(|a, _, _| a.go_tab(0, a.now())),
    S::Wait(0.55),
    S::Do(|_, _, _| crate::logo::milestones::exports(3, 0)),
    S::Wait(0.55),
    S::Shot("13-export"),
    S::Wait(1.8),
    S::Do(|_, _, _| crate::logo::milestones::analyzed(std::time::Duration::from_secs(31))),
    S::Wait(0.55),
    S::Shot("14-analysis"),
    S::Wait(1.8),
    S::Do(|_, _, _| {
        crate::logo::milestones::clip(&crate::store::Clip {
            score: 97,
            ..Default::default()
        })
    }),
    S::Wait(0.55),
    S::Shot("15-highlight"),
    S::Do(|_, ctx, _| ctx.set_zoom_factor(1.35)),
    S::Wait(0.65),
    S::Shot("16-zoom"),
    S::Do(|_, ctx, _| ctx.set_zoom_factor(1.65)),
    S::Wait(0.65),
    S::Shot("17-narrow"),
    S::Do(|a, _, _| a.test_local_recordings(false)),
    S::Wait(0.65),
    S::Shot("18-recordings-narrow"),
    S::Do(|_, ctx, _| ctx.set_zoom_factor(1.)),
    S::Wait(0.6),
];

/// No saved credentials, socket, hotkey registration or user media.
pub(super) const OBS_DOCK:&[S]=&[
    S::Wait(0.7), S::Shot("01-obs-first"),
    S::Pointer(125.,27.,Some(true)),S::Pointer(125.,27.,Some(false)),
    S::Wait(0.42), S::Shot("02-obs-connect"),
    S::Do(|a,_,_|a.test_obs_dock(false,true)), S::Wait(0.46), S::Shot("03-obs-start"),
    S::Do(|a,_,_|a.test_obs_dock(true,false)), S::Pointer(520.,32.,None),
    S::Wait(0.54), S::Shot("04-obs-ready"),
    S::Do(|a,_,_|a.test_obs_dock(true,true)), S::Wait(0.52), S::Shot("05-obs-controls"),
    S::Do(|a,c,log|{
        let size=c.content_rect().size()*c.pixels_per_point();
        log.push(format!("obs-first px={:.0}x{:.0}",size.x,size.y));
        a.test_obs_finish();
    }),
    S::Wait(0.25),
];
