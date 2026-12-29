#![windows_subsystem = "windows"]
//! FastClipper: находит лучшие моменты стримов Twitch и YouTube, режет клипы и даёт их отредактировать.
mod app;
mod audio;
mod bindings;
mod blur_preview;
mod camfind;
mod censor;
mod cinema;
mod cli;
mod compilation;
mod diagnostics;
mod display;
mod edit;
mod editor_ui;
mod engine;
mod export_progress;
mod export_queue;
mod extend;
mod extra;
mod ff;
mod frame_ui;
mod full_recording;
mod history;
mod i18n;
use fc_locale::tf;
use i18n::t;
mod kick;
mod library;
mod live;
mod logo;
mod maintenance;
mod moments;
mod paint;
mod performance;
mod player;
mod proxy;
mod review;
mod score;
mod scroll;
mod selftest;
mod storage;
mod store;
mod studio_link;
mod subs;
mod tgs;
mod transcript;
mod twitch;
mod update;
mod upscale;
mod user_words;
mod w;
mod youtube_live;
mod yt_preview;

/// Use the same supplied artwork for the executable and the initial viewport.
/// Display installs the hand-tuned small variants once the window has a DPI.
fn icon() -> egui::IconData {
    let image =
        image::load_from_memory_with_format(include_bytes!("../assets/icon.ico"), image::ImageFormat::Ico)
            .expect("bundled application icon")
            .into_rgba8();
    let (width, height) = image.dimensions();
    egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    }
}

#[test]
fn application_icon_shows_fastik_with_two_white_eyes() {
    let image = icon();
    assert_eq!((image.width, image.height), (256, 256));
    let pixel = |x: usize, y: usize| {
        let start = (y * image.width as usize + x) * 4;
        &image.rgba[start..start + 4]
    };
    for (x, y) in [(0, 0), (0, 255), (255, 0), (255, 255)] {
        assert_eq!(pixel(x, y)[3], 0);
    }
    for y in [110, 128, 150] {
        assert_eq!(pixel(97, y), &[255; 4]);
        assert_eq!(pixel(128, y), &[0x91, 0x46, 0xff, 0xff]);
        assert_eq!(pixel(162, y), &[255; 4]);
    }
}

struct Root {
    app: app::App,
    test: Option<selftest::Test>,
    scroll: Option<scroll::AutoScroll>,
    update_marker: Option<std::path::PathBuf>,
    display: display::Display,
}

impl eframe::App for Root {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        #[cfg(windows)]
        self.display.update_icons(_f, ui.ctx());
        let closing = ui.ctx().input(|i| i.viewport().close_requested());
        if closing || self.app.closing_after_jobs() {
            if !self.app.finish_auxiliary_jobs(ui.ctx()) || self.app.editor.batch_running() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.app.editor.is_exporting() || self.app.eng.exports.is_busy() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.app.notice_export_before_exit();
            } else if self.app.update_blocks_shutdown()
                || !self.app.editor.prepare_close()
                || !self.app.allow_preferences_exit(ui.ctx())
                || !self.app.seal_obs_exit(ui.ctx())
            {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if !closing {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !self.app.editor.seal_publications() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.app.notice_post_before_exit();
            } else {
                self.app.editor.seal_exit();
                // Do not process another click, a periodic write or a new job
                // after the successful close decision.
                return;
            }
        }
        if let Some(t) = self.test.as_mut().filter(|t| t.emoji) {
            if selftest::emoji(ui, t) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let viewport = self.test.as_ref().and_then(|v| v.viewport);
        if self.display.adapt(ui.ctx(), viewport) && !closing {
            return;
        }
        if let Some(scroll) = &self.scroll {
            scroll.apply(ui.ctx());
        }
        self.app.frame(ui);
        self.app.editor.close_dialog(ui.ctx());
        w::paint_overlay_surfaces(ui.ctx(), &self.app.pal);
        if let Some(marker) = self.update_marker.take()
            && update::acknowledge_ready(&marker).is_err()
        {
            diagnostics::record(format_args!("Не удалось подтвердить запуск после обновления"));
        }
        if let Some(scroll) = &self.scroll {
            scroll.draw(ui.ctx());
        }
        if let Some(t) = self.test.as_mut() {
            ui.ctx().request_repaint();
            if selftest::step(&mut self.app, ui.ctx(), t) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(t) = self.test.as_mut() {
            if ["FC_TEST_GLASS", "FC_TEST_START", "FC_TEST_LINK", "FC_TEST_WINTER"]
                .iter()
                .any(|k| std::env::var_os(k).is_some())
            {
                raw.focused = true;
            }
            raw.events.append(&mut t.input);
            #[cfg(debug_assertions)]
            t.send_input(raw);
        }
        scroll::capture(&mut self.scroll, raw);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            w::shutdown_glass(gl);
        }
        self.app.begin_exit();
        self.app.eng.stop_all();
        self.app.editor.leave();
        self.app.flush_history();
        self.app.save_at_exit();
        // запись эфира завершает свой ffmpeg сама, когда видит флаг остановки: даём ей на это время,
        // иначе ffmpeg останется работать без программы и будет писать во временную папку
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}

fn startup_error(text: &str) {
    #[cfg(windows)]
    rfd::MessageDialog::new()
        .set_title("FastClipper")
        .set_description(text)
        .set_level(rfd::MessageLevel::Warning)
        .show();
    eprintln!("{text}");
}

fn open_profile_writer() -> Option<store::ProfileWriter> {
    open_profile_or_report(true)
}

fn open_profile_or_report(interactive: bool) -> Option<store::ProfileWriter> {
    let report = |text: &str| {
        if interactive {
            startup_error(text);
        } else {
            eprintln!("{text}");
        }
    };
    match store::ProfileWriter::acquire() {
        Ok(writer) => Some(writer),
        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
            report(
                crate::t("Этот профиль FastClipper уже открыт. Закрой другое окно или используй отдельный профиль."),
            );
            None
        }
        Err(err) => {
            report(&crate::tf!("Не удалось открыть профиль FastClipper: {err}"));
            None
        }
    }
}

fn window_advice(error: &str) -> &'static str {
    // OS messages can include machine and user paths. Keep only the error category.
    let lowercase = error.to_ascii_lowercase();
    if [
        "opengl",
        "glutin",
        "graphics",
        "pixel format",
        "gl context",
        "renderer",
        "wgl",
    ]
    .iter()
    .any(|key| lowercase.contains(key))
    {
        crate::t("Не удалось запустить графику FastClipper. Проверь драйвер видеокарты и запусти приложение на основном экране компьютера.")
    } else {
        crate::t("Не удалось открыть окно FastClipper. Проверь подключение дисплея и повтори запуск в локальном сеансе Windows.")
    }
}

#[test]
fn window_failure_reports_advice_without_driver_paths() {
    let message = window_advice("OpenGL: failure C:/private/driver.dll");
    assert!(message.contains("драйвер") && !message.contains("private"));
    let message = window_advice("event loop C:/private/profile");
    assert!(message.contains("окно") && !message.contains("private"));
}

fn main() -> eframe::Result {
    if edit::studio::models::run_worker() {
        return Ok(());
    }
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(upscale::VULKAN_PROBE_ARG)) {
        // This process only queries Vulkan; never opens a profile, app window or network.
        upscale::run_vulkan_probe_worker();
    }
    // FC_NO_GPU: проверка сохранения на процессоре
    if std::env::var_os("FC_NO_GPU").is_some() {
        ff::GPU_ON.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    // системный прокси Windows: до любых потоков и запросов
    let proxy = proxy::init();
    let args: Vec<String> = std::env::args().collect();
    if cli::dispatch(&args, proxy.is_some()) {
        return Ok(());
    }
    let update_marker = update::ready_marker(&args);
    let interactive = update_marker.is_none() && std::env::var_os("FC_TEST").is_none();
    let Some(profile) = open_profile_or_report(interactive) else {
        return Ok(());
    };
    // FC_TEST=папка: проверка по сценарию, окно за краем экрана, снимки и журнал в эту папку
    let test = std::env::var("FC_TEST").ok().map(selftest::Test::new);
    let mut vb = egui::ViewportBuilder::default()
        .with_title("FastClipper")
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([540.0, 325.0])
        .with_icon(icon());
    if let Some(t) = test.as_ref() {
        vb = vb.with_position([-11000.0, -11000.0]).with_taskbar(false);
        if let Some((size, _)) = t.viewport {
            vb = vb.with_inner_size(size).with_clamp_size_to_monitor_size(false);
        }
    }
    let opts = eframe::NativeOptions {
        viewport: vb,
        ..Default::default()
    };
    let result = eframe::run_native(
        "FastClipper",
        opts,
        Box::new(|cc| {
            Ok(Box::new(Root {
                app: app::App::new(cc),
                test,
                scroll: None,
                update_marker,
                display: display::Display::default(),
            }))
        }),
    );
    if let Err(err) = &result {
        let advice = window_advice(&err.to_string());
        let recorded = diagnostics::record_startup_failure(advice);
        if interactive {
            let mut message = advice.to_owned();
            if recorded {
                let log = store::app_dir().join("logs").join("diagnostics.log");
                message.push_str(&crate::tf!("\n\nЖурнал запуска\n{}", log.display()));
            }
            startup_error(&message);
        }
    }
    diagnostics::record(format_args!("Закрытие окна | штатно={}", result.is_ok()));
    drop(profile);
    if !update::RESTART_REQUESTED.load(std::sync::atomic::Ordering::Acquire) || result.is_err() {
        update::discard_prepared();
    } else {
        if let Err(message) = update::restart() {
            startup_error(&message);
        }
    }
    result
}
