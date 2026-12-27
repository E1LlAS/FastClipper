#![windows_subsystem = "windows"]
//! FastClipper: находит лучшие моменты стримов Twitch и YouTube, режет клипы и даёт их отредактировать.
mod app;
mod audio;
mod blur_preview;
mod camfind;
mod censor;
mod cinema;
mod user_words;
mod compilation;
mod library;
mod live;
mod moments;
mod transcript;
mod extend;
mod youtube_live;
mod edit;
mod editor_ui;
mod export_progress;
mod export_queue;
mod engine;
mod extra;
mod logo;
mod ff;
mod diagnostics;
mod frame_ui;
mod full_recording;
mod history;
mod kick;
mod proxy;
mod performance;
mod storage;
mod maintenance;
mod bindings;
mod studio_link;
mod paint;
mod player;
mod score;
mod review;
mod scroll;
mod selftest;
mod display;
mod store;
mod subs;
mod tgs;
mod twitch;
mod upscale;
mod update;
mod w;
mod yt_preview;

/// Use the same supplied artwork for the executable and the initial viewport.
/// Display installs the hand-tuned small variants once the window has a DPI.
fn icon() -> egui::IconData {
    let image = image::load_from_memory_with_format(
        include_bytes!("../assets/icon.ico"), image::ImageFormat::Ico,
    ).expect("bundled application icon").into_rgba8();
    let (width, height) = image.dimensions();
    egui::IconData { rgba: image.into_raw(), width, height }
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

struct Root(app::App, Option<selftest::Test>, Option<scroll::AutoScroll>, Option<std::path::PathBuf>, display::Display);

impl eframe::App for Root {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        #[cfg(windows)]
        self.4.update_icons(_f, ui.ctx());
        let closing = ui.ctx().input(|i| i.viewport().close_requested());
        if closing || self.0.closing_after_jobs() {
            if !self.0.finish_auxiliary_jobs(ui.ctx()) || self.0.editor.batch_running() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.0.editor.is_exporting() || self.0.eng.exports.is_busy() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.0.notice_export_before_exit();
            } else if self.0.update_blocks_shutdown() || !self.0.editor.prepare_close() || !self.0.allow_preferences_exit(ui.ctx()) || !self.0.seal_obs_exit(ui.ctx()) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if !closing {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.0.editor.seal_exit();
                // Do not process another click, a periodic write or a new job
                // after the successful close decision.
                return;
            }
        }
        if let Some(t) = self.1.as_mut().filter(|t| t.emoji) {
            if selftest::emoji(ui, t) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let viewport = self.1.as_ref().and_then(|v|v.viewport);
        if self.4.adapt(ui.ctx(), viewport) && !closing { return; }
        if let Some(scroll) = &self.2 { scroll.apply(ui.ctx()); }
        self.0.frame(ui);
        self.0.editor.close_dialog(ui.ctx());
        w::paint_overlay_surfaces(ui.ctx(), &self.0.pal);
        if let Some(marker) = self.3.take() {
            if update::acknowledge_ready(&marker).is_err() {
                diagnostics::record(format_args!("Не удалось подтвердить запуск после обновления"));
            }
        }
        if let Some(scroll) = &self.2 { scroll.draw(ui.ctx()); }
        if let Some(t) = self.1.as_mut() {
            ui.ctx().request_repaint();
            if selftest::step(&mut self.0, ui.ctx(), t) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(t) = self.1.as_mut() {
            if ["FC_TEST_GLASS","FC_TEST_START","FC_TEST_LINK","FC_TEST_WINTER"].iter().any(|k|std::env::var_os(k).is_some()) {
                raw.focused = true;
            }
            raw.events.append(&mut t.input);
            #[cfg(debug_assertions)]
            t.send_input(raw);
        }
        scroll::capture(&mut self.2, raw);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl)=gl {w::shutdown_glass(gl);}
        self.0.stop_preference_writer();
        self.0.eng.stop_all();
        self.0.editor.leave();
        self.0.flush_history();
        self.0.save_at_exit();
        // запись эфира завершает свой ffmpeg сама, когда видит флаг остановки: даём ей на это время,
        // иначе ffmpeg останется работать без программы и будет писать во временную папку
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}

fn startup_error(text: &str) {
    #[cfg(windows)]
    rfd::MessageDialog::new().set_title("FastClipper").set_description(text)
        .set_level(rfd::MessageLevel::Warning).show();
    eprintln!("{text}");
}

fn open_profile_writer() -> Option<store::ProfileWriter> {
    open_profile_or_report(true)
}

fn open_profile_or_report(interactive: bool) -> Option<store::ProfileWriter> {
    let report = |text: &str| if interactive { startup_error(text); } else { eprintln!("{text}"); };
    match store::ProfileWriter::acquire() {
        Ok(writer) => Some(writer),
        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
            report("Этот профиль FastClipper уже открыт. Закрой другое окно или используй отдельный профиль.");
            None
        }
        Err(err) => { report(&format!("Не удалось открыть профиль FastClipper: {err}")); None }
    }
}

fn window_advice(error: &str) -> &'static str {
    // OS messages can include machine and user paths. Keep only the error category.
    let lowercase = error.to_ascii_lowercase();
    if ["opengl","glutin","graphics","pixel format","gl context","renderer","wgl"].iter().any(|key| lowercase.contains(key)) {
        "Не удалось запустить графику FastClipper. Проверь драйвер видеокарты и запусти приложение на основном экране компьютера."
    } else {
        "Не удалось открыть окно FastClipper. Проверь подключение дисплея и повтори запуск в локальном сеансе Windows."
    }
}

#[test]
fn window_failure_reports_advice_without_driver_paths() {
    let message=window_advice("OpenGL: failure C:/private/driver.dll");
    assert!(message.contains("драйвер") && !message.contains("private"));
    let message=window_advice("event loop C:/private/profile");
    assert!(message.contains("окно") && !message.contains("private"));
}

fn main() -> eframe::Result {
    if edit::studio::models::run_worker(){return Ok(())}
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
    // --edittest ролик папка: надписи с анимацией, субтитры, пресет, сдвиг футажа и сохранение клипа без окна
    if args.len() > 3 && args[1] == "--edittest" {
        edit_test(&args[2], std::path::Path::new(&args[3]));
        return Ok(());
    }
    if args.len() > 2 && args[1] == "--selftest" {
        selftest(&args[2], args.get(3));
        return Ok(());
    }
    // --subtest ролик качество файл: только распознавание речи, слова и фразы со временем пишутся в файл
    // --camrender папка файл...: как клип выйдет после автоматических рамок (по секунде из середины)
    if args.len() > 3 && args[1] == "--camrender" {
        let dir = std::path::PathBuf::from(&args[2]);
        let _ = std::fs::create_dir_all(&dir);
        for f in &args[3..] {
            let mut e = edit::Edit::open(f);
            let l = camfind::analyze(f, e.dur);
            e.apply_layout(&l);
            e.a = (e.dur * 0.5).max(0.0);
            e.b = (e.a + 1.0).min(e.dur);
            let name = std::path::Path::new(f).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            let out = dir.join(format!(".fc_cam_{:016x}.mp4", rand::random::<u64>()));
            let r = e.export_new(&out,&|_|{});
            if r.is_ok() {
                let _ = ff::run(&["-y", "-v", "error", "-i", &out.to_string_lossy(), "-frames:v", "1", "-vf", "scale=360:640", &dir.join(format!("{name}.jpg")).to_string_lossy()]);
                let _ = std::fs::remove_file(&out);
            }
            println!("{name}: {:?} {} {:?}", l, e.mode, r.map(|_| ()));
        }
        return Ok(());
    }
    // --camtest отчёт.json файл...: где вебка на каждом клипе
    if args.len() > 3 && args[1] == "--camtest" {
        let mut out = vec![];
        for f in &args[3..] {
            let t0 = std::time::Instant::now();
            let d = ff::probe(f).0;
            let r = camfind::analyze(f, d);
            out.push(format!("{{\"file\": {:?}, \"sec\": {:.1}, \"res\": {:?}}}", f, t0.elapsed().as_secs_f32(), format!("{r:?}")));
        }
        let _ = std::fs::write(&args[2], format!("[{}]", out.join(",
")));
        return Ok(());
    }
    // --grabclips папка ник...: самый просматриваемый клип недели у каждого стримера, 720p (для проверок)
    if args.len() > 3 && args[1] == "--grabclips" {
        let dir = std::path::PathBuf::from(&args[2]);
        let _ = std::fs::create_dir_all(&dir);
        let mut out = vec![];
        for l in &args[3..] {
            let r = twitch::top_clips(l, "LAST_WEEK", 1).and_then(|v| v.into_iter().next().ok_or("нет клипов".into())).and_then(|c| {
                let p = dir.join(format!("{l}.mp4"));
                twitch::clip_download_url_q(&c.slug, 720).and_then(|u| twitch::download(&u, &p, None, |_| {})).map(|_| c.title)
            });
            out.push(format!("{l}: {r:?}"));
        }
        let _ = std::fs::write(dir.join("grab.txt"), out.join("
"));
        return Ok(());
    }
    // --titleflow отчёт.txt файл: клип добавляется как обычно, в отчёт пишется, когда и на что менялось название
    if args.len() > 3 && args[1] == "--titleflow" {
        let Some(_profile) = open_profile_writer() else { return Ok(()); };
        let store: store::Shared = std::sync::Arc::new(std::sync::Mutex::new(store::Store::load()));
        let (tx, _rx) = crossbeam_channel::unbounded();
        let eng = engine::Engine::new(store.clone(), tx);
        let d = ff::probe(&args[3]).0;
        let c = store::Clip { files: vec![args[3].clone()], login: "test".into(), source: "Эфир".into(), title: "Название стрима".into(), desc: "Название стрима
#test".into(), duration: d, ..Default::default() };
        let t0 = std::time::Instant::now();
        let id = match eng.add_clip(c) {
            Ok(clip) => clip.id,
            Err(error) => { let _=std::fs::write(&args[2],error); return Ok(()); }
        };
        let mut out = vec![format!("0.0 с: {}", "Название стрима")];
        let mut last = "Название стрима".to_string();
        while t0.elapsed().as_secs() < 400 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let t = store.lock().unwrap().clips.iter().find(|k| k.id == id).map(|k| k.title.clone()).unwrap_or_default();
            if t != last {
                out.push(format!("{:.1} с: {t}", t0.elapsed().as_secs_f32()));
                last = t;
                if out.len() >= 3 {
                    break;
                }
            }
        }
        let desc = store.lock().unwrap().clips.iter().find(|k| k.id == id).map(|k| k.desc.clone()).unwrap_or_default();
        out.push(format!("описание: {desc:?}"));
        store.lock().unwrap().clips.retain(|k| k.id != id);
        store.lock().unwrap().save();
        let _ = std::fs::write(&args[2], out.join("
"));
        return Ok(());
    }
    // --titletest отчёт.txt файл...: название клипа по речи для каждого файла
    if args.len() > 3 && args[1] == "--titletest" {
        let never = std::sync::atomic::AtomicBool::new(false);
        let mut out = vec![];
        for f in &args[3..] {
            let d = ff::probe(f).0;
            let q = std::env::var("FC_TITLE_Q").unwrap_or("Точнее".into());
            let r = subs::transcribe(f, 0.0, d, &q, "auto", &never, &|_| {});
            let line = match r {
                Ok(w) => format!("{f}
  речь: {}
  название: {:?}", w.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" "), subs::title_from(&w)),
                Err(e) => format!("{f}
  ошибка: {e}"),
            };
            out.push(line);
        }
        let _ = std::fs::write(&args[2], out.join("
"));
        return Ok(());
    }
    if args.len() > 4 && args[1] == "--subtest" {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let d = ff::media_duration(&args[2]);
        let t0 = std::time::Instant::now();
        let mut lines = vec![];
        match subs::transcribe(&args[2], 0.0, d, &args[3], "Русский", &stop, &|_| {}) {
            Ok(w) => {
                lines.push(format!("заняло {:.1} с, слов {}", t0.elapsed().as_secs_f64(), w.len()));
                lines.push(w.iter().map(|x| format!("{:.2}-{:.2}|{}", x.t0, x.t1, x.text)).collect::<Vec<_>>().join("  "));
                lines.push(subs::chunk(&w, 3).iter().map(|x| format!("{:.2}-{:.2}|{}", x.t0, x.t1, x.text)).collect::<Vec<_>>().join("\n"));
            }
            Err(e) => lines.push(format!("ошибка: {e}")),
        }
        let _ = std::fs::write(&args[4], lines.join("\n"));
        return Ok(());
    }
    // --movietest ссылка_или_файл файл_отчёта: только поиск моментов в фильме, без нарезки
    if args.len() > 3 && args[1] == "--movietest" {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let t0 = std::time::Instant::now();
        let mut lines = vec![];
        let mut src = args[2].clone();
        if src.starts_with("http") {
            let work = store::tmp_dir().join("movietest");
            let _ = std::fs::create_dir_all(&work);
            match extra::movie_low(&src, &work, &stop, |_| {}) {
                Ok(p) => src = p.to_string_lossy().to_string(),
                Err(e) => lines.push(format!("скачивание: {e}")),
            }
            lines.push(format!("скачано за {:.0} с", t0.elapsed().as_secs_f64()));
        }
        let (dur, size, audio) = ff::probe(&src);
        lines.push(format!("длина {dur:.0} с, кадр {size:?}, звук {audio}"));
        let t1 = std::time::Instant::now();
        let lv = ff::levels(&src, None, None, Some(&stop), |_| {});
        lines.push(format!("звук за {:.0} с, секунд {}", t1.elapsed().as_secs_f64(), lv.len()));
        let t2 = std::time::Instant::now();
        let cuts = ff::scene_cuts(&src, dur as usize, Some(&stop), |_| {});
        lines.push(format!("склейки за {:.0} с, всего {}", t2.elapsed().as_secs_f64(), cuts.iter().sum::<u32>()));
        for sens in [3u32, 5] {
            let m = score::find_movie_moments(dur as usize, &cuts, &lv, sens, 35, 15, (10,10,true));
            lines.push(format!("чувствительность {sens}: моментов {}", m.len()));
            for (sc, t, why) in m {
                lines.push(format!("  {:02}:{:02}:{:02} оценка {sc} | {why}", t / 3600, t % 3600 / 60, t % 60));
            }
        }
        let _ = std::fs::write(&args[3], lines.join("\n"));
        return Ok(());
    }
    // --movierun / --ytrun источник отчёт; --slicerun источник отчёт секунд_в_части.
    if args.len() > 3 && matches!(args[1].as_str(), "--movierun" | "--ytrun" | "--slicerun") {
        let Some(_profile) = open_profile_writer() else { return Ok(()); };
        let seconds = if args[1] == "--slicerun" {
            let Some(seconds) = args.get(4).and_then(|s| s.parse::<u32>().ok()).filter(|&n| n > 0) else {
                let _ = std::fs::write(&args[3], "Нужна длительность части в секундах.");
                return Ok(());
            };
            Some(seconds)
        } else {
            None
        };
        let store = std::sync::Arc::new(std::sync::Mutex::new(store::Store::load()));
        let (tx, rx) = crossbeam_channel::unbounded();
        let eng = engine::Engine::new(store.clone(), tx);
        let source = if args[1] == "--ytrun" {
            engine::RecordingSource::YouTube(args[2].clone())
        } else {
            engine::RecordingSource::FileOrUrl(args[2].clone())
        };
        let cfg = eng.cfg();
        store::set_neural(cfg.neural_enabled,cfg.neural_cpu);
        ff::GPU_ON.store(cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
        eng.cut_recording(source, cfg, seconds);
        let mut lines = vec![];
        let mut seen_busy = false;
        while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_secs(900)) {
            match ev {
                engine::Event::Log(t) => lines.push(t),
                engine::Event::Progress(t, p) if seconds.is_some() => lines.push(format!("{p:.4} {t}")),
                engine::Event::Busy(b) => {
                    if b {
                        seen_busy = true;
                    } else if seen_busy {
                        break;
                    }
                }
                _ => {}
            }
        }
        for c in store.lock().unwrap().clips.iter().filter(|c| matches!(c.source.as_str(), "Фильм" | "YouTube" | "Нарезка")) {
            lines.push(format!("клип: {} | {} | {:?}", c.title, c.score, c.files));
        }
        let _ = std::fs::write(&args[3], lines.join("\n"));
        return Ok(());
    }
    // --kicktest ник папка: проверка Kick на живом канале – канал, клипы, скачивание клипа, плейлист эфира, чат
    if args.len() > 3 && args[1] == "--kicktest" {
        let dir = std::path::PathBuf::from(&args[3]);
        let _ = std::fs::create_dir_all(&dir);
        let mut lines = vec![];
        let login = twitch::parse_login(&format!("kick.com/{}", args[2])).unwrap_or_default();
        lines.push(format!("логин: {login}"));
        let info = twitch::user_info(&login);
        lines.push(format!("канал: {info:?}"));
        let clips = twitch::top_clips(&login, "LAST_WEEK", 3);
        lines.push(format!("клипы недели: {:?}", clips.as_ref().map(|v| v.iter().map(|c| (c.slug.clone(), c.views, c.duration)).collect::<Vec<_>>())));
        if let Ok(Some(c)) = clips.map(|v| v.into_iter().next()) {
            lines.push(format!("слаг из ссылки: {:?}", twitch::parse_clip_slug(&c.url)));
            lines.push(format!("клип по слагу: {:?}", twitch::clip_info(&c.slug).map(|x| x.map(|(c, l)| (l, c.title)))));
            let out = dir.join("clip.mp4");
            let t0 = std::time::Instant::now();
            let r = twitch::clip_download_url(&c.slug).and_then(|u| twitch::download(&u, &out, None, |_| {}));
            lines.push(format!("скачивание клипа: {r:?}, {} байт за {:.1} с", std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0), t0.elapsed().as_secs_f32()));
        }
        if info.as_ref().is_ok_and(|i| i.as_ref().is_some_and(|i| i.live)) {
            lines.push(format!("эфир: {:?}", twitch::live_urls(&login, 1080).map(|(v, a)| (v.map(|u| u.chars().take(60).collect::<String>()), a.is_some()))));
            let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let g2 = got.clone();
            twitch::live_chat(login.clone(), stop.clone(), move |t| g2.lock().unwrap().push(t.to_string()));
            std::thread::sleep(std::time::Duration::from_secs(20));
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let g = got.lock().unwrap();
            lines.push(format!("чат за 20 с: {} сообщений, примеры: {:?}", g.len(), g.iter().take(5).collect::<Vec<_>>()));
            if let Ok(Some(i)) = &info {
                lines.push(format!("смайлики 7TV: {}", twitch::seventv_emotes(&i.id).len()));
            }
        } else {
            lines.push("эфир: канал не в эфире, плейлист и чат не проверены".into());
        }
        lines.push(format!("через curl: {}", kick::VIA_CURL.load(std::sync::atomic::Ordering::Relaxed)));
        let _ = std::fs::write(dir.join("report.txt"), lines.join("
"));
        return Ok(());
    }
    // --nettest файл_отчёта: проверка связи со всеми серверами, с которых программа что-то качает.
    // Людям она доступна кнопкой «Проверить сеть» в журнале работы.
    if args.len() > 2 && args[1] == "--nettest" {
        let _ = std::fs::write(&args[2], nettest());
        return Ok(());
    }
    // --dltest ссылка файл_отчёта: скорость скачивания
    if args.len() > 3 && args[1] == "--dltest" {
        let t0 = std::time::Instant::now();
        let out = std::env::temp_dir().join("fc_dltest.bin");
        let r = twitch::download(&args[2], &out, None, |_| {});
        let n = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::write(&args[3], format!("скачано={} {} байт за {:.1} с, прокси={}", r.is_ok(), n, t0.elapsed().as_secs_f64(), proxy.is_some()));
        return Ok(());
    }
    // --ffmpegtest файл_отчёта: поставить ffmpeg, если его нет
    if args.len() > 2 && args[1] == "--ffmpegtest" {
        let t0 = std::time::Instant::now();
        let r = ff::ensure_ffmpeg(&|t| eprintln!("{t}"));
        let _ = std::fs::write(&args[2], format!("{:?} за {:.0} с", r, t0.elapsed().as_secs_f64()));
        return Ok(());
    }
    // --stocktest тема папка файл_отчёта: скачать один сток и замерить время
    if args.len() > 4 && args[1] == "--stocktest" {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let t0 = std::time::Instant::now();
        let r = extra::stock_download(&args[2], std::path::Path::new(&args[3]), &stop, |_| {});
        let _ = std::fs::write(&args[4], format!("{:?} за {:.0} с", r, t0.elapsed().as_secs_f64()));
        return Ok(());
    }
    let update_marker = update::ready_marker(&args);
    let interactive = update_marker.is_none() && std::env::var_os("FC_TEST").is_none();
    let Some(profile) = open_profile_or_report(interactive) else { return Ok(()); };
    // FC_TEST=папка: проверка по сценарию, окно за краем экрана, снимки и журнал в эту папку
    let test = std::env::var("FC_TEST").ok().map(selftest::Test::new);
    let mut vb = egui::ViewportBuilder::default().with_title("FastClipper").with_inner_size([1360.0, 820.0]).with_min_inner_size([540.0, 325.0]).with_icon(icon());
    if let Some(t) = test.as_ref() {
        vb = vb.with_position([-11000.0, -11000.0]).with_taskbar(false);
        if let Some((size,_))=t.viewport {
            vb = vb.with_inner_size(size).with_clamp_size_to_monitor_size(false);
        }
    }
    let opts = eframe::NativeOptions { viewport: vb, ..Default::default() };
    let result = eframe::run_native("FastClipper", opts, Box::new(|cc| Ok(Box::new(Root(app::App::new(cc), test, None, update_marker, display::Display::default())))));
    if let Err(err) = &result {
        let advice=window_advice(&err.to_string());
        let recorded=diagnostics::record_startup_failure(advice);
        if interactive {
            let mut message = advice.to_owned();
            if recorded {
                let log=store::app_dir().join("logs").join("diagnostics.log");
                message.push_str(&format!("\n\nЖурнал запуска\n{}", log.display()));
            }
            startup_error(&message);
        }
    }
    diagnostics::record(format_args!("Закрытие окна | штатно={}", result.is_ok()));
    drop(profile);
    if !update::RESTART_REQUESTED.load(std::sync::atomic::Ordering::Acquire) || result.is_err() {
        update::discard_prepared();
    } else {
        if let Err(message) = update::restart() { startup_error(&message); }
    }
    result
}

/// Проверка сборки без окна: ffmpeg, шрифты, Twitch, при желании распознавание речи на файле.
fn selftest(out: &str, speech: Option<&String>) {
    let mut lines = vec![];
    lines.push(format!("ffmpeg: {:?}", ff::ffmpeg()));
    lines.push(format!("шрифты: {:?}", paint::available()));
    lines.push(format!("twitch: {:?}", twitch::user_info("buster").map(|u| u.map(|x| x.login))));
    lines.push(format!("клипы зрителей: {:?}", twitch::top_clips("buster", "LAST_WEEK", 2).map(|v| v.len())));
    lines.push(format!("youtube: {:?}", extra::ensure_ytdlp(&|_| {}).and_then(|_| extra::yt_search("buster нарезка", 2)).map(|v| v.iter().map(|x| x.title.clone()).collect::<Vec<_>>())));
    if let Some(p) = speech {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let d = ff::media_duration(p);
        let r = subs::transcribe(p, 0.0, d, "Быстро", "Русский", &stop, &|_| {});
        lines.push(format!("речь: {:?}", r.map(|w| w.iter().map(|x| x.text.clone()).collect::<Vec<_>>().join(" "))));
    }
    let _ = std::fs::write(out, lines.join("\n"));
}

fn edit_test(video: &str, dir: &std::path::Path) {
    use crate::edit::{Edit, Presets, Text};
    let _ = std::fs::create_dir_all(dir);
    let mut lines = vec![];
    let fonts = paint::list();
    lines.push(format!("шрифтов: {}, свои: {}, без кириллицы: {}", fonts.len(), fonts.iter().filter(|f| f.group == 1).count(), fonts.iter().filter(|f| !f.cyr).count()));
    lines.push(format!("первые: {:?}", fonts.iter().take(12).map(|f| f.name.clone()).collect::<Vec<_>>()));
    let pick = |want: &str| fonts.iter().find(|f| f.name.contains(want) && f.cyr).map(|f| f.name.clone()).unwrap_or_else(|| fonts[0].name.clone());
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
        lines.push(format!("рамка {i}: было {:?}, после колеса {:?}, после сдвига {:?}", src, src2, e.rects[i].rect));
    }
    lines.push(format!("рамки до: {:?}", before.iter().map(|r| r.rect).collect::<Vec<_>>()));
    let anims = ["Выскакивает", "Печатается", "Выезжает сбоку", "Пульсирует"];
    for (k, a) in anims.iter().enumerate() {
        e.texts.push(Text { text: format!("{a} ТЕСТ"), font: pick(["Times New Roman", "Georgia", "Impact", "Comic"][k]), size: 80.0, color: "Жёлтый".into(), x: 0.5, y: 0.12 + 0.12 * k as f64, anim: a.to_string(), out: "Без анимации".into(), at: k as f64 * 0.5, length: None });
    }
    e.sub.anim = "Печатается".into();
    e.sub.font = pick("Georgia");
    e.subs = vec![crate::subs::Phrase { t0: 0.3, t1: 2.5, text: "привет это печатается".into() }, crate::subs::Phrase { t0: 2.5, t1: 5.0, text: "а это едет сбоку".into() }];
    // пресет: сохранить, прочитать из файла, поставить на чистый клип
    let pr = e.to_preset("Тест пресет");
    let json = serde_json::to_string(&Presets { list: vec![pr], auto: None }).unwrap();
    let back: Presets = serde_json::from_str(&json).unwrap();
    let mut e2 = Edit::open(video);
    e2.b = e2.dur.min(6.0);
    let miss = e2.apply_preset(&back.list[0]);
    lines.push(format!("пресет: вид {} рамки {:?} надписей {} шрифт субтитров {} не нашлось {:?}", e2.mode, e2.rects.iter().map(|r| r.rect).collect::<Vec<_>>(), e2.texts.len(), e2.sub.font, miss));
    lines.push(format!("рамки совпали: {}", e2.rects.iter().zip(&e.rects).all(|(a, b)| a.rect.iter().zip(b.rect).all(|(x, y)| (x - y).abs() < 1e-6))));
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
        e2.banners.push(crate::edit::Banner { path: png.to_string_lossy().into(), x: 0.5, y: 0.3 + 0.08 * k as f64, w: 0.5, t: 0.2 + 0.8 * k as f64, d: 1.5, max: 60.0, video: false, pause: false, aspect: 400.0 / 120.0, anim: a.to_string(), out: crate::edit::BANNER_OUTS[k % 3].into(), vol: 1.0, sound: false, blur: false, chroma: None });
    }
    e2.b = e2.dur.min(6.0);
    lines.push(format!("без кириллицы, примеры: {:?}", fonts.iter().filter(|f| !f.cyr).take(25).map(|f| f.name.clone()).collect::<Vec<_>>()));
    let t1 = std::time::Instant::now();
    let n = paint::rescan();
    lines.push(format!("сканирование шрифтов: {n} за {:.2} с", t1.elapsed().as_secs_f64()));
    let out = dir.join("edit.mp4");
    let t0 = std::time::Instant::now();
    lines.push(format!("сохранение: {:?} за {:.1} с", e2.export(&out), t0.elapsed().as_secs_f64()));
    // вторая сборка: свободная рамка с размытым зеркалом, остановка с размытием фона, уход баннера, звук видео-баннера
    let mut e3 = Edit::open(video);
    e3.b = e3.dur.min(6.0);
    e3.mode = "split".into();
    e3.refit();
    e3.rects[0].free = true;
    e3.rects[0].rect = [0.30, 0.05, 0.55, 0.95];
    e3.banners.push(crate::edit::Banner { path: png.to_string_lossy().into(), x: 0.5, y: 0.5, w: 0.6, t: 1.0, d: 1.6, max: 60.0, video: false, pause: true, aspect: 400.0 / 120.0, anim: "Выскакивает".into(), out: crate::edit::BANNER_OUTS[0].into(), vol: 1.0, sound: false, blur: true, chroma: None });
    let snd = dir.join("banner_sound.webm");
    if snd.exists() {
        let p = snd.to_string_lossy().to_string();
        let (d, sz, has_a) = ff::probe(&p);
        e3.banners.push(crate::edit::Banner { path: p, x: 0.5, y: 0.85, w: 0.9, t: 3.0, d: d.min(3.0), max: d, video: true, pause: false, aspect: sz.0 as f64 / sz.1.max(1) as f64, anim: "Выезжает снизу".into(), out: "Растворяется".into(), vol: 1.5, sound: has_a, blur: false, chroma: None });
        lines.push(format!("видео-баннер: {:.1} с, {:?}, звук {}", d, sz, has_a));
    }
    lines.push(format!("участки со свободной рамкой: {:?}", e3.regions(1080.0, 1920.0).iter().map(|(d, s)| (d.map(|v| v.round()), format!("{s:?}").chars().take(6).collect::<String>())).collect::<Vec<_>>()));
    let out3 = dir.join("edit2.mp4");
    let t3 = std::time::Instant::now();
    lines.push(format!("сохранение 2: {:?} за {:.1} с", e3.export(&out3), t3.elapsed().as_secs_f64()));
    // монтаж: вырезанный участок, участок без звука и своё аудио поверх прежнего набора (остановка под медиа,
    // субтитры и надписи после вырезки должны сдвинуться раньше)
    let mut e4 = e3.clone();
    e4.subs = vec![crate::subs::Phrase { t0: 0.2, t1: 1.0, text: "до вырезки".into() }, crate::subs::Phrase { t0: 4.2, t1: 5.5, text: "после вырезки".into() }];
    e4.ranges = vec![crate::edit::Range { t0: 2.0, t1: 3.5, cut: true, beep: 0.0, sound: Default::default() }, crate::edit::Range { t0: 4.0, t1: 5.0, cut: false, beep: 0.0, sound: Default::default() }];
    let music = dir.join("music_test.wav");
    let _ = ff::run(&["-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2", &music.to_string_lossy()]);
    e4.music = Some(crate::edit::Music { path: music.to_string_lossy().into(), vol: 0.5, at: 0.5, from: 0.0, dur: 2.0, repeat: true, length: None });
    lines.push(format!("монтаж: вырезано {:.1} с, cm(1)={:.2} cm(3)={:.2} cm(5)={:.2}, длина готового {:.2}", e4.cut_total(), e4.cm(1.0), e4.cm(3.0), e4.cm(5.0), e4.out_dur()));
    let out4 = dir.join("edit3_montage.mp4");
    let t4 = std::time::Instant::now();
    let r4 = e4.export(&out4);
    let real = ff::probe(&out4.to_string_lossy());
    lines.push(format!("сохранение 3 (монтаж): {:?} за {:.1} с, в файле {:.2} с, звук {}", r4, t4.elapsed().as_secs_f64(), real.0, real.2));
    // без повтора двухсекундное аудио звучит один раз: с 0.5 до 2.5 с готового клипа
    let mut e6 = e4.clone();
    if let Some(m) = e6.music.as_mut() {
        m.repeat = false;
    }
    let out6 = dir.join("edit5_audio_once.mp4");
    let r6 = e6.export(&out6);
    lines.push(format!("сохранение 5 (аудио без повтора): {:?}, в файле {:.2} с", r6, ff::probe(&out6.to_string_lossy()).0));
    // три вырезки подряд: картинка и звук должны остаться одной длины, расхождение не копится
    let mut e7 = e4.clone();
    e7.music = None;
    e7.ranges = vec![crate::edit::Range { t0: 0.5, t1: 1.0, cut: true, beep: 0.0, sound: Default::default() }, crate::edit::Range { t0: 2.0, t1: 2.5, cut: true, beep: 0.0, sound: Default::default() }, crate::edit::Range { t0: 3.5, t1: 4.0, cut: true, beep: 0.0, sound: Default::default() }];
    let out7 = dir.join("edit6_three_cuts.mp4");
    let r7 = e7.export(&out7);
    lines.push(format!("сохранение 6 (три вырезки): {:?}, ждём {:.2} с, в файле {:.2} с", r7, e7.out_dur(), ff::probe(&out7.to_string_lossy()).0));
    // без звука в исходнике своё аудио становится единственной дорожкой
    let mut e5 = e4.clone();
    e5.has_audio = false;
    e5.banners.retain(|b| !b.video);
    let out5 = dir.join("edit4_music_only.mp4");
    let r5 = e5.export(&out5);
    let real5 = ff::probe(&out5.to_string_lossy());
    lines.push(format!("сохранение 4 (только своё аудио): {:?}, в файле {:.2} с, звук {}", r5, real5.0, real5.2));
    // «Картинка»: цвет и сглаживание кожи в виде «Вебка + игра», и то же в «На весь экран»
    let mut e8 = e7.clone();
    e8.ranges.clear();
    e8.look = crate::edit::Look { bright: 20, contrast: 30, sat: 40, warm: 30, skin: true, skin_k: 70, sharp: false };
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
    lines.push(format!("скорость 2× с остановкой и надписями: {:?}, ждём {:.2} с, в файле {:.2} с", rapid, fast.out_dur(), ff::video_duration(&fast_out.to_string_lossy())));
    // FC_SHARP=1: ещё и чёткость нейросетью (нужен скачанный инструмент и видеокарта)
    if std::env::var_os("FC_SHARP").is_some() {
        let mut e10 = e8.clone();
        e10.look.sharp = true;
        e10.b = (e10.a + 3.0).min(e10.b);
        let out10 = dir.join("edit9_sharp.mp4");
        let t0 = std::time::Instant::now();
        let r10 = e10.export_with(&out10, &|s| eprintln!("{s}"));
        lines.push(format!("сохранение 9 (чёткость, 3 с): {:?} за {:.0} с", r10, t0.elapsed().as_secs_f32()));
    }
    // границы клипа с учётом контекста: тишина на 68-й и 127-й секундах
    let mut lv = vec![-20.0f64; 200];
    lv[68] = -45.0;
    lv[127] = -45.0;
    lines.push(format!("контекст: {:?}, без него: {:?}", score::context_bounds(Some(&lv), 100, 25, 15, 8, 200, true), score::context_bounds(Some(&lv), 100, 25, 15, 8, 200, false)));
    // клип Twitch по ссылке
    for link in ["https://www.twitch.tv/buster/clip/AbcDef-123_xyz", "https://clips.twitch.tv/AbcDef-123_xyz?tt=1", "просто текст"] {
        lines.push(format!("слаг из «{link}»: {:?}", twitch::parse_clip_slug(link)));
    }
    if let Ok(v) = twitch::top_clips("buster", "LAST_MONTH", 1) {
        if let Some(c) = v.first() {
            lines.push(format!("клип по слагу: {:?}", twitch::clip_info(&c.slug).map(|x| x.map(|(c, login)| (login, c.title.chars().take(30).collect::<String>(), c.duration)))));
        }
    }
    let _ = std::fs::write(dir.join("report.txt"), lines.join("
"));
}

/// Проверка связи: для каждого сервера — адреса, прямое соединение, запрос программы и запрос через curl.
pub fn nettest() -> String {
    let proxy = ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
    use std::net::ToSocketAddrs;
    use std::time::{Duration, Instant};
    let clip = twitch::top_clips("evelone2004", "LAST_WEEK", 1).ok().and_then(|v| v.into_iter().next()).and_then(|c| twitch::clip_download_url(&c.slug).ok());
    let mut list: Vec<(&str, String)> = vec![
        ("Twitch, запросы", "https://gql.twitch.tv/".into()),
        ("Twitch, эфир", "https://usher.ttvnw.net/".into()),
        ("Модель распознавания речи", "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin".into()),
        ("GitHub (ffmpeg, yt-dlp, обновления)", "https://github.com/".into()),
        ("YouTube (фоновые видео)", "https://www.youtube.com/".into()),
        ("Kick", "https://kick.com/".into()),
    ];
    match clip {
        Some(u) => list.insert(1, ("Twitch, файлы клипов", u)),
        None => list.insert(1, ("Twitch, файлы клипов", "https://production.assets.clips.twitchcdn.net/".into())),
    }
    let host = |u: &str| u.split("://").nth(1).unwrap_or(u).split(['/', '?', ':']).next().unwrap_or("").to_string();
    let jobs: Vec<_> = list
        .into_iter()
        .map(|(name, url)| {
            std::thread::spawn(move || {
                let h = host(&url);
                let mut out = String::new();
                if !proxy::configured() {
                    let t0 = Instant::now();
                    let addrs: Vec<std::net::SocketAddr> = (h.as_str(), 443).to_socket_addrs().map(|a| a.collect()).unwrap_or_default();
                    out += &format!("  прямой маршрут: {} адресов за {:.1} с\n", addrs.len(), t0.elapsed().as_secs_f64());
                    for a in addrs.iter().take(4) {
                        let t = Instant::now();
                        let r = std::net::TcpStream::connect_timeout(a, Duration::from_secs(6));
                        out += &format!("  напрямую: {} за {} мс\n", if r.is_ok() { "есть связь" } else { "нет связи" }, t.elapsed().as_millis());
                    }
                } else {
                    out += "  Прямой маршрут не проверялся: настроен прокси.\n";
                }
                let t = Instant::now();
                let r = twitch::agent_long().get(&url).header("Range", "bytes=0-65535").call();
                // любой ответ сервера, даже отказ с кодом 400 или 403, значит, что связь с ним есть
                let own_ok = r.is_ok();
                out += &format!("  программа: {} за {:.1} с\n", match r { Ok(mut r) => { let code = r.status().as_u16(); let n = r.body_mut().read_to_vec().map(|v| v.len()).unwrap_or(0); format!("сервер ответил (код {code}, {n} байт)") } Err(_) => "нет связи".into() }, t.elapsed().as_secs_f64());
                let t = Instant::now();
                let mut c = std::process::Command::new(kick::curl_exe());
                c.args(["-sS", "-L", "-o", "NUL", "-r", "0-65535", "--connect-timeout", "15", "-m", "30", "-w", "код %{http_code}, %{size_download} байт, адрес %{remote_ip}", &url]);
                let r = ff::hide(&mut c).output();
                let curl_ok = r.as_ref().is_ok_and(|o| { let s = String::from_utf8_lossy(&o.stdout); s.contains("код ") && !s.contains("код 000") });
                out += &format!("  curl: {} за {:.1} с\n", match r { Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(), Err(e) => format!("не запустился ({e})") }, t.elapsed().as_secs_f64());
                let verdict = match (own_ok, curl_ok) {
                    (true, _) => "РАБОТАЕТ",
                    (false, true) => "РАБОТАЕТ ТОЛЬКО ЗАПАСНЫМ ПУТЁМ (curl)",
                    (false, false) => "НЕТ СВЯЗИ",
                };
                format!("== {name} ({h}): {verdict}\n{out}")
            })
        })
        .collect();
    let mut text = format!("FastClipper {} — проверка сети, {}\n", update::VERSION, chrono::Local::now().format("%d.%m.%Y %H:%M"));
    // в адресе прокси могут быть логин и пароль: в отчёт только то, что после «@»
    text += &format!("Прокси: {}\n", if proxy.is_some() { "включён" } else { "не настроен" });
    let parts: Vec<String> = jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| "== проверка сорвалась\n".into())).collect();
    let bad = parts.iter().filter(|p| p.lines().next().is_some_and(|l| l.ends_with("НЕТ СВЯЗИ"))).count();
    // итог одной строкой: остальное нужно только тому, кто будет разбираться
    text += &match bad {
        0 => "Итог: связь со всеми серверами есть.\n\n".to_string(),
        n if n == parts.len() && proxy.is_some() => "Итог: через прокси нет связи ни с одним сервером. Похоже, VPN-программа, через которую идёт интернет, не запущена: запусти её или выключи прокси в настройках Windows.\n\n".to_string(),
        n if n == parts.len() => "Итог: нет связи ни с одним сервером. Проверь интернет.\n\n".to_string(),
        n => format!("Итог: нет связи с {n} из {} серверов (ниже помечены «НЕТ СВЯЗИ»). Обычно их не пускает провайдер: помогает VPN для всей системы.\n\n", parts.len()),
    };
    for p in parts {
        text += &p;
        text += "\n";
    }
    text
}
