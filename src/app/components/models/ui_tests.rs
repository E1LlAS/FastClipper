use super::*;

fn click_only_model(
    ctx: &egui::Context,
    panel: &mut Panel,
    p: &Pal,
    name: &str,
    action: &str,
    enabled: bool,
) {
    let frame = |panel: &mut Panel, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(566., 450.),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                panel.model_rows(ui, p, enabled, |k| k == name);
            },
        );
        out.textures_delta.clear();
    };
    frame(panel, vec![]);
    frame(panel, vec![]);
    let rect =
        w::test_button_rect(ctx, action).unwrap_or_else(|| panic!("{action} not shown for {name}"));
    let pos = rect.center();
    frame(panel, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(
            panel,
            vec![egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            }],
        );
    }
}

#[test]
#[ignore = "Optional real downloads in a disposable FC_TEST_PACKAGES directory only"]
fn model_buttons_install_on_demand_and_confirm_removal() {
    let home = PathBuf::from(std::env::var_os("FC_TEST_PACKAGES").unwrap());
    assert!(home.is_absolute() && home.join("synthetic-only.flag").is_file());
    assert_eq!(store::app_dir(), home.join("profile"));
    let root = store::tools_dir();
    assert!(root.starts_with(&home) && store::models_dir().starts_with(&home));
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    w::apply_style(&ctx, &p);
    let mut panel = Panel::default();
    let wait = |panel: &mut Panel| {
        let start = std::time::Instant::now();
        while panel.model_active() {
            if start.elapsed().as_secs() > 1800 {
                panel.stop_download();
                panic!("Model install timed out.");
            }
            panel.model_poll();
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    let rows = catalog();
    let spec = |name: &str| rows.iter().find(|m| m.spec.name == name).unwrap().spec;
    assert!(installed(&root, spec(FACE)).is_none());
    click_only_model(&ctx, &mut panel, &p, FACE, "Установить", false);
    assert!(!panel.tasks() && installed(&root, spec(FACE)).is_none());
    store::set_neural(true, true);
    for name in [
        FACE,
        subs::tiny::FILE,
        pack::UPSCALE,
        "nudenet-320n-ir9.onnx",
        "nudenet-640m-ir9.onnx",
        subs::MODELS[1].1,
        pack::BGE,
    ] {
        assert!(installed(&root, spec(name)).is_none(), "{name}");
        let button = if matches!(name, FACE | subs::tiny::FILE) {
            "Установить"
        } else {
            "Скачать"
        };
        click_only_model(&ctx, &mut panel, &p, name, button, true);
        assert!(panel.model_active());
        assert_eq!(panel.models.origin, Some(name));
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(500.);
            panel.model_rows(ui, &p, true, |k| k == name);
        });
        frame.textures_delta.clear();
        assert!(w::test_button_rect(&ctx, "Остановить").is_some(), "{name}");
        wait(&mut panel);
        assert!(
            installed(&root, spec(name)).is_some(),
            "{name}: {}",
            panel.models.message
        );
        if name == subs::MODELS[1].1 {
            assert!(installed(&root, spec(SPEECH)).is_some());
        }
        eprintln!("{name} · {}", panel.models.message);
        assert!(installed(&root, spec(QWEN)).is_none());
    }
    // Only the local, test-created UltraFace copy may be deleted by this test.
    click_only_model(&ctx, &mut panel, &p, FACE, "Удалить…", true);
    assert!(!panel.tasks() && installed(&root, spec(FACE)).is_some());
    click_only_model(&ctx, &mut panel, &p, FACE, "Отмена", true);
    assert!(panel.models.confirm.is_empty() && installed(&root, spec(FACE)).is_some());
    click_only_model(&ctx, &mut panel, &p, FACE, "Удалить…", true);
    click_only_model(&ctx, &mut panel, &p, FACE, "Да, удалить", true);
    wait(&mut panel);
    assert!(installed(&root, spec(FACE)).is_none());
    click_only_model(&ctx, &mut panel, &p, FACE, "Установить", true);
    wait(&mut panel);
    assert!(installed(&root, spec(FACE)).is_some());
}

#[test]
fn active_row_shows_cancel_even_when_header_is_offscreen() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    w::apply_style(&ctx, &p);
    for width in [760., 424., 280.] {
        let mut panel = Panel::default();
        let progress = Arc::new(Progress::default());
        let (_tx, rx) = mpsc::channel();
        *progress.current.lock().unwrap() = "1 / 1 · Real-ESRGAN AnimeVideo v3 · 17 / 46 MB".into();
        panel.models.job = Some((progress.clone(), rx));
        panel.models.origin = Some(pack::UPSCALE);
        let mut edge = 0.;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width + 32., 450.),
                )),
                ..Default::default()
            },
            |ui| {
                ui.set_width(width);
                edge = ui.available_rect_before_wrap().right();
                panel.model_rows(ui, &p, true, |k| k == pack::UPSCALE);
            },
        );
        out.textures_delta.clear();
        let cancel = w::test_button_rect(&ctx, "Остановить").unwrap();
        assert!((edge - cancel.right()).abs() < 1.1, "{edge} {cancel:?}");
        assert!(!progress.stop.load(Relaxed));
        click_only_model(&ctx, &mut panel, &p, pack::UPSCALE, "Остановить", true);
        assert!(progress.stop.load(Relaxed));
    }
}
