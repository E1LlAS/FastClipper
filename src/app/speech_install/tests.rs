use super::*;
fn frame(
    app: &mut App,
    ctx: &egui::Context,
    width: f32,
    at: Option<(egui::Pos2, bool)>,
) -> Vec<(String, egui::Rect)> {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, 460.),
        )),
        ..Default::default()
    };
    if let Some((pos, pressed)) = at {
        input.events.push(egui::Event::PointerMoved(pos));
        input.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
    }
    let p = w::palette("dark");
    w::apply_style(ctx, &p);
    let mut frame = ctx.run_ui(input, |ui| {
        app.take_speech_request(ctx);
        if app.speech_install.is_some() {
            app.show_speech_install(ui, &p);
        }
    });
    frame.textures_delta.clear();
    frame
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.job.text.clone(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect()
}
#[test]
fn speech_confirmation_shows_real_totals_and_cancel_does_not_change_live_settings() {
    isolated_app(|mut app, ctx| {
        let old = app.cfg(|c| serde_json::to_value(&c.live).unwrap());
        assert!(!app.components.tasks());
        app.compact_streamers_open = true;
        for width in [820., 336.] {
            request_speech_install(&ctx, 1);
            for _ in 0..4 {
                frame(&mut app, &ctx, width, None);
            }
            assert!(app.speech_install.is_some(), "missing request");
            let labels = frame(&mut app, &ctx, width, None);
            let name = "Whisper";
            let has_cli = crate::subs::whisper_cli_available();
            let download = components::model_size(
                crate::subs::WHISPER_BYTES
                    + if has_cli {
                        0
                    } else {
                        crate::review::install::speech_download_bytes()
                    },
            );
            let disk = components::model_size(
                crate::subs::WHISPER_BYTES
                    + if has_cli {
                        0
                    } else {
                        crate::review::install::bytes(crate::review::install::SPEECH)
                    },
            );
            for wanted in [
                name,
                &download,
                &disk,
                crate::t("Скачать и установить"),
                crate::t("Отмена"),
            ] {
                assert!(
                    labels.iter().any(|(s, _)| s.contains(wanted)),
                    "{wanted} / {labels:?}"
                );
            }
            assert!(
                labels
                    .iter()
                    .all(|(_, r)| r.left() >= 0. && r.right() <= width + 0.5),
                "{labels:?}"
            );
            assert!(!app.components.tasks());
            let cancel = labels
                .iter()
                .find(|(s, _)| s == crate::t("Отмена"))
                .unwrap()
                .1
                .center();
            frame(&mut app, &ctx, width, Some((cancel, true)));
            frame(&mut app, &ctx, width, Some((cancel, false)));
            assert!(app.speech_install.is_none());
            assert!(app.compact_streamers_open);
            assert!(!app.components.tasks());
            assert_eq!(app.cfg(|c| serde_json::to_value(&c.live).unwrap()), old);
        }
    });
}

#[test]
fn speech_confirmation_consumes_one_request_and_keeps_modal_owner() {
    isolated_app(|mut app, ctx| {
        app.speech_setup = true;
        request_speech_install(&ctx, usize::MAX);
        app.take_speech_request(&ctx);
        assert!(app.speech_install.is_none());
        request_speech_install(&ctx, 0);
        app.take_speech_request(&ctx);
        assert_eq!(app.speech_install.as_ref().map(|d| d.index), Some(0));
        app.speech_install = None;
        app.take_speech_request(&ctx);
        assert!(app.speech_install.is_none() && app.speech_setup);
        assert!(!app.components.tasks());
    });
}

#[test]
#[ignore = "Downloads the Whisper pack in an empty disposable Windows profile only"]
fn speech_confirmation_install_whisper_in_disposable_profile() {
    use crate::{review::install as packages, subs};
    let root = std::path::PathBuf::from(std::env::var_os("FC_TEST_PACKAGES").unwrap());
    assert!(root.is_absolute() && root.join("synthetic-only.flag").is_file());
    assert_eq!(
        std::env::var_os("FC_UI_ISOLATED").as_deref(),
        Some(root.as_os_str())
    );
    assert_eq!(
        std::env::var_os("FC_TEST").as_deref(),
        Some(root.as_os_str())
    );
    assert_eq!(store::app_dir(), root.join("profile"));
    assert!(store::models_dir().starts_with(&root) && store::tools_dir().starts_with(&root));
    assert!(!subs::whisper_cli_available() && !subs::have_model(subs::WHISPER));
    isolated_app(|mut app, ctx| {
        let before = app.cfg(|c| serde_json::to_value(&c.live).unwrap());
        request_speech_install(&ctx, 1);
        for _ in 0..4 {
            frame(&mut app, &ctx, 336., None);
        }
        let labels = frame(&mut app, &ctx, 336., None);
        let confirm = labels
            .iter()
            .find(|(s, _)| s == crate::t("Скачать и установить"))
            .expect("visible confirmation")
            .1
            .center();
        assert!(!app.components.tasks());
        assert!(!subs::whisper_cli_available() && !subs::have_model(subs::WHISPER));
        frame(&mut app, &ctx, 336., Some((confirm, true)));
        frame(&mut app, &ctx, 336., Some((confirm, false)));
        assert!(app.speech_install.as_ref().is_some_and(|d| d.started));
        assert!(app.components.model_active());
        let start = std::time::Instant::now();
        while app.components.model_active() {
            if start.elapsed().as_secs() > 900 {
                app.components.stop_download();
                panic!("Whisper setup timed out");
            }
            app.components.model_poll();
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(app.components.take_model_failure(), None);
        assert!(subs::have_model(subs::WHISPER) && subs::whisper_cli_available());
        assert_eq!(
            std::fs::metadata(subs::model_path(subs::WHISPER))
                .unwrap()
                .len(),
            subs::WHISPER_BYTES
        );
        let tools = store::tools_dir();
        packages::verify_installed(
            &tools,
            packages::SPEECH,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        for other in [packages::BGE, packages::QWEN, packages::UPSCALE] {
            assert!(packages::installed(&tools, other).is_none());
        }
        for _ in 0..4 {
            frame(&mut app, &ctx, 336., None);
        }
        let finished = frame(&mut app, &ctx, 336., None);
        assert!(
            finished.iter().any(|(s, _)| s == crate::t("Готово")),
            "{finished:?}"
        );
        assert_eq!(app.cfg(|c| serde_json::to_value(&c.live).unwrap()), before);
        assert!(!app.components.tasks());
    });
}
