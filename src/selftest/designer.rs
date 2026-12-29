//! Offline library tour for debug builds. Run with the isolated designerQA
//! profile at the default window size and 100% application scale.
use super::S;
use crate::app::App;

pub(super) const LANGUAGE: &[S] = &[
    S::Wait(0.5),
    S::Do(|a,_,_|a.test_language(true, 7)), S::Wait(0.52), S::Shot("en-welcome"),
    S::Do(|a,ctx,_| { a.test_language(false, 7); a.test_theme(ctx, "oled"); }),
    S::Wait(0.4), S::Shot("ru-welcome"),
    S::Do(|a,ctx,_| { a.test_onboarding(true); ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1100.,680.))); }),
    S::Wait(0.6), S::Shot("ru-welcome-more"),
    S::Do(|a,ctx,_| { a.test_language(true, 7); a.test_theme(ctx, "glass_dark"); ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(860.,620.))); }),
    S::Wait(0.7), S::Shot("en-welcome-glass"),
    S::Do(|a,ctx,_| { a.test_onboarding(false); a.test_theme(ctx, "dark"); ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360.,820.))); }),
    S::Do(|a,_,_|a.test_language(true, 0)), S::Wait(0.52), S::Shot("en-home"),
    S::Do(|a,_,_|a.test_language(true, 2)), S::Wait(0.52), S::Shot("en-vod"),
    S::Do(|a,_,_|a.test_language(true, 4)), S::Wait(0.52), S::Shot("en-desktop"),
    S::Do(|a,_,_|a.test_language(true, 3)), S::Wait(0.52), S::Shot("en-videos"),
    S::Do(|a,_,_|a.test_language(true, 6)), S::Wait(0.52), S::Shot("en-history"),
    S::Do(|a,_,_|a.test_language(true, 1)), S::Wait(0.52), S::Shot("en-editor"),
    S::Do(|a,_,_|a.test_preferences(0)), S::Wait(0.52), S::Shot("en-saving"),
    S::Do(|a,_,_|a.test_preferences(1)), S::Wait(0.52), S::Shot("en-live"),
    S::Do(|a,_,_|a.test_preferences(2)), S::Wait(0.52), S::Shot("en-appearance"),
    S::Do(|_,ctx,_|ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1650.,910.)))),
    S::Wait(0.72), S::Shot("en-appearance-wide"),
    S::Do(|_,ctx,_|ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360.,820.)))),
    S::Do(|a,_,_|a.test_preferences(4)), S::Wait(0.52), S::Shot("en-models"),
    S::Do(|a,_,_|a.test_preferences(3)), S::Wait(0.52), S::Shot("en-app"),
    S::Do(|a,_,_|a.test_preferences(5)), S::Wait(0.52), S::Shot("en-performance"),
    S::Do(|a,_,_|a.test_preferences(6)), S::Wait(0.52), S::Shot("en-storage"),
    S::Do(|a,_,_|a.test_preferences(7)), S::Wait(0.52), S::Shot("en-obs"),
    S::Do(|a,_,_|a.test_preferences(8)), S::Wait(0.52), S::Shot("en-shortcuts"),
    S::Do(|a,_,_|a.test_reset_prompt(1)), S::Wait(0.32), S::Shot("en-reset-confirm"),
    S::Do(|a,_,_|a.test_reset_prompt(2)), S::Wait(0.32), S::Shot("en-reset-undo"),
    S::Do(|a,_,_|a.test_reset_prompt(0)),
    S::Do(|a,_,_|a.test_language(false, 0)), S::Wait(0.55), S::Shot("ru-home"),
    S::Do(|a,ctx,_| { a.test_theme(ctx, "oled"); a.test_preferences(8); }),
    S::Wait(0.65), S::Shot("ru-shortcuts"),
    S::Do(|a,_,_|a.test_preferences(3)), S::Wait(0.6), S::Shot("ru-program"),
    S::Do(|a,ctx,_| { a.test_theme(ctx, "dark"); a.test_preferences(0); }),
    S::Wait(0.7), S::Shot("ru-saving"),
    S::Do(|a,_,_|a.test_language(true, 0)), S::Wait(0.3),
];

// Exercise the real inspector, which isn't laid out on the empty editor screen.
pub(super) const EDITOR_LANGUAGE: &[S] = &[
    S::Do(|a,ctx,_| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360., 820.)));
        let src = std::env::var("FC_TEST_LOCALE_VIDEO").unwrap();
        let clip = crate::store::Clip {
            id: "qa-inspector".into(),
            title: "Test recording".into(),
            src,
            ..Default::default()
        };
        a.open_editor(Some(clip), a.now());
        a.editor.tool_top_test(0);
    }),
    S::Wait(1.0), S::WaitEditor, S::Wait(0.35), S::Shot("en-frames"),
    S::Do(|a,_,_|a.editor.tool_top_test(1)), S::Wait(0.42), S::Shot("en-titles"),
    S::Do(|a,_,_|a.editor.tool_top_test(2)), S::Wait(0.42), S::Shot("en-captions"),
    S::Do(|a,_,_|a.editor.tool_top_test(3)), S::Wait(0.42), S::Shot("en-media"),
    S::Do(|a,_,_|a.editor.tool_top_test(4)), S::Wait(0.42), S::Shot("en-background"),
    S::Do(|a,_,_|a.editor.tool_top_test(5)), S::Wait(0.42), S::Shot("en-picture"),
    S::Do(|a,_,_|a.editor.tool_top_test(6)), S::Wait(0.42), S::Shot("en-blur"),
    S::Do(|a,_,_|a.editor.survey_test(7)), S::Wait(0.48), S::Shot("en-audio"),
    S::Do(|a,_,_|a.editor.survey_test(8)), S::Wait(0.48), S::Shot("en-more"),
    S::Do(|a,_,_|a.editor.survey_test(9)), S::Wait(0.48), S::Shot("en-director"),
    S::Do(|a,_,_|a.editor.survey_test(10)), S::Wait(0.48), S::Shot("en-export"),
    S::Do(|a,_,_|a.editor.survey_test(11)), S::Wait(0.48), S::Shot("en-tracks"),
    S::Do(|a,_,_|a.editor.survey_test(12)), S::Wait(0.65), S::Shot("en-sequence"),
    S::Do(|a,_,_|a.editor.survey_test(0)),
    S::Wait(0.3),
];

pub(super) fn record_ui_text(ctx: &egui::Context, dir: &std::path::Path, name: &str) {
    // Debug fixtures only. List the text actually laid out by egui, including custom painters.
    let layers = ctx.memory(|m| m.layer_ids().collect::<Vec<_>>());
    let mut labels = Vec::new();
    ctx.graphics(|g| {
        for id in layers {
            if let Some(list) = g.get(id) {
                for entry in list.all_entries() {
                    if let egui::Shape::Text(t) = &entry.shape {
                        let bounds = t.galley.rect.translate(t.pos.to_vec2());
                        if entry.clip_rect.intersects(bounds) {
                            labels.push(t.galley.text().to_owned());
                        }
                    }
                }
            }
        }
    });
    let _ = std::fs::write(dir.join(format!("{name}.txt")), labels.join("\n"));
}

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
    S::Do(|a, ctx, _| {
        if let Ok(theme) = std::env::var("FC_TEST_WINTER_LIBRARY")
            && matches!(theme.as_str(), "ny" | "ny_dark")
        {
            a.test_theme(ctx, &theme);
        }
    }),
    S::Wait(2.),
    S::Do(|a, _, log| log.push(a.test_clip_thumbs())),
    S::Shot("01-clips"),
    // Inside the first two 36 pt selection targets in both the spaced and winter layouts.
    S::Pointer(372., 188., None),
    S::Wait(0.18),
    S::Shot("02-hover"),
    S::Pointer(372., 188., Some(true)),
    S::Pointer(372., 188., Some(false)),
    S::Wait(0.52),
    S::Do(report),
    S::Shot("03-single"),
    S::Pointer(618., 188., Some(true)),
    S::Pointer(618., 188., Some(false)),
    S::Pointer(320., 60., None),
    S::Wait(0.4),
    S::Do(report),
    S::Shot("04-batch"),
    S::Do(|a, _, _| a.test_library_renders(true)),
    S::Wait(0.35),
    S::Do(report),
    S::Shot("04-ready-batch"),
    S::Pointer(800., 185., None),
    S::Wait(0.18),
    S::Shot("04-ready-hover"),
    S::Pointer(320., 60., None),
    S::Do(|a, _, _| a.test_library_renders(false)),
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
    // A fixed FC_TEST_METRICS scale overrides the interactive zoom. Resize
    // too, so both captures exercise a different layout in either mode.
    S::Do(|_, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280., 790.)));
        ctx.set_zoom_factor(1.15);
    }),
    S::Wait(0.65),
    S::Do(|_, ctx, log| log.push(format!("cards-zoom {:?} ppp={:.3}", ctx.content_rect().size(), ctx.pixels_per_point()))),
    S::Shot("16-zoom"),
    S::Do(|_, ctx, _| ctx.set_zoom_factor(1.)),
    S::Wait(0.25),
    S::Do(|_, ctx, _| ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(990., 612.)))),
    S::Wait(0.65),
    S::Do(|_, ctx, log| log.push(format!("cards-narrow {:?} ppp={:.3}", ctx.content_rect().size(), ctx.pixels_per_point()))),
    S::Shot("17-narrow"),
    S::Do(|a, _, _| a.test_local_recordings(false)),
    S::Wait(0.65),
    S::Shot("18-recordings-narrow"),
    S::Do(|_, ctx, _| ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1360., 820.)))),
    S::Wait(0.6),
];

/// No saved credentials, socket, hotkey registration or user media.
pub(super) const OBS_DOCK:&[S]=&[
    S::Wait(0.7), S::Shot("01-obs-first"),
    S::Do(|a,_,_|{a.test_preferences(7); a.test_scroll(0.);}),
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
