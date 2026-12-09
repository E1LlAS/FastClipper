#![windows_subsystem = "windows"]
//! FastClipper: находит лучшие моменты стримов Twitch и YouTube, режет клипы и даёт их отредактировать.
mod app;
mod audio;
mod edit;
mod editor_ui;
mod engine;
mod extra;
mod logo;
mod ff;
mod kick;
mod paint;
mod player;
mod score;
mod selftest;
mod store;
mod subs;
mod twitch;
mod update;
mod w;

/// Иконка окна: те же два глаза, что в лого.
fn icon() -> egui::IconData {
    let s = 64u32;
    let mut px = vec![0u8; (s * s * 4) as usize];
    let r = s as f32 * 0.28;
    for y in 0..s {
        for x in 0..s {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = fx.clamp(r, s as f32 - r);
            let cy = fy.clamp(r, s as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let a = (r - d + 0.5).clamp(0.0, 1.0);
            let i = ((y * s + x) * 4) as usize;
            let mut c = [0x91u8, 0x46, 0xff];
            let ew = s as f32 * 0.13;
            let eh = s as f32 * 0.36;
            for ex in [0.38, 0.64] {
                let ecx = s as f32 * ex;
                let ecy = s as f32 / 2.0;
                let qx = (fx - ecx).abs() - ew / 2.0 + ew / 2.0;
                let qy = ((fy - ecy).abs() - (eh / 2.0 - ew / 2.0)).max(0.0);
                if (qx * qx + qy * qy).sqrt() <= ew / 2.0 {
                    c = [255, 255, 255];
                }
            }
            px[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], (a * 255.0) as u8]);
        }
    }
    egui::IconData { rgba: px, width: s, height: s }
}

struct Root(app::App, Option<selftest::Test>, Option<egui::Pos2>);

impl eframe::App for Root {
    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        self.0.frame(ui);
        if let Some(t) = self.1.as_mut() {
            ui.ctx().request_repaint();
            if selftest::step(&mut self.0, ui.ctx(), t) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Зажатое колёсико прокручивает то, что под курсором, а не работает как левая кнопка.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let mut out = Vec::with_capacity(raw.events.len());
        let mods = egui::Modifiers::default();
        for ev in raw.events.drain(..) {
            match ev {
                egui::Event::PointerButton { button: egui::PointerButton::Middle, pressed, pos, .. } => {
                    self.2 = pressed.then_some(pos);
                }
                egui::Event::PointerMoved(pos) => {
                    if let Some(last) = self.2 {
                        let delta = pos - last;
                        self.2 = Some(pos);
                        out.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers: mods });
                    }
                    out.push(egui::Event::PointerMoved(pos));
                }
                egui::Event::PointerGone | egui::Event::WindowFocused(false) => {
                    self.2 = None;
                    out.push(ev);
                }
                ev => out.push(ev),
            }
        }
        raw.events = out;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.0.eng.stop_all();
        self.0.editor.leave();
        self.0.store.lock().unwrap().save();
        // запись эфира завершает свой ffmpeg сама, когда видит флаг остановки: даём ей на это время,
        // иначе ffmpeg останется работать без программы и будет писать во временную папку
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}

fn main() -> eframe::Result {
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
            let m = score::find_movie_moments(dur as usize, &cuts, &lv, sens, 35, 15);
            lines.push(format!("чувствительность {sens}: моментов {}", m.len()));
            for (sc, t, why) in m {
                lines.push(format!("  {:02}:{:02}:{:02} оценка {sc} | {why}", t / 3600, t % 3600 / 60, t % 60));
            }
        }
        let _ = std::fs::write(&args[3], lines.join("\n"));
        return Ok(());
    }
    // --movierun ссылка_или_файл файл_отчёта: весь разбор фильма с нарезкой, как из вкладки «Фильмы»
    if args.len() > 3 && (args[1] == "--movierun" || args[1] == "--ytrun") {
        let store = std::sync::Arc::new(std::sync::Mutex::new(store::Store::load()));
        let (tx, rx) = crossbeam_channel::unbounded();
        let eng = engine::Engine::new(store.clone(), tx);
        if args[1] == "--ytrun" {
            eng.analyze_youtube(args[2].clone(), String::new());
        } else {
            eng.analyze_movie(args[2].clone());
        }
        let mut lines = vec![];
        let mut seen_busy = false;
        while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_secs(900)) {
            match ev {
                engine::Event::Log(t) => lines.push(t),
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
        for c in store.lock().unwrap().clips.iter().filter(|c| c.source == "Фильм" || c.source == "YouTube") {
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
    // --dltest ссылка файл_отчёта: скорость скачивания
    if args.len() > 3 && args[1] == "--dltest" {
        let t0 = std::time::Instant::now();
        let out = std::env::temp_dir().join("fc_dltest.bin");
        let r = twitch::download(&args[2], &out, None, |_| {});
        let n = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::write(&args[3], format!("{:?} {} байт за {:.1} с", r, n, t0.elapsed().as_secs_f64()));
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
    update::cleanup();
    // FC_TEST=папка: проверка по сценарию, окно за краем экрана, снимки и журнал в эту папку
    let test = std::env::var("FC_TEST").ok().map(selftest::Test::new);
    let mut vb = egui::ViewportBuilder::default().with_title("FastClipper").with_inner_size([1360.0, 820.0]).with_min_inner_size([1100.0, 680.0]).with_icon(icon());
    if test.is_some() {
        vb = vb.with_position([-4000.0, -4000.0]).with_taskbar(false);
    }
    let opts = eframe::NativeOptions { viewport: vb, ..Default::default() };
    eframe::run_native("FastClipper", opts, Box::new(|cc| Ok(Box::new(Root(app::App::new(cc), test, None)))))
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
        e.texts.push(Text { text: format!("{a} ТЕСТ"), font: pick(["Times New Roman", "Georgia", "Impact", "Comic"][k]), size: 80.0, color: "Жёлтый".into(), x: 0.5, y: 0.12 + 0.12 * k as f64, anim: a.to_string(), at: k as f64 * 0.5 });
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
        e2.banners.push(crate::edit::Banner { path: png.to_string_lossy().into(), x: 0.5, y: 0.3 + 0.08 * k as f64, w: 0.5, t: 0.2 + 0.8 * k as f64, d: 1.5, max: 60.0, video: false, pause: false, aspect: 400.0 / 120.0, anim: a.to_string(), out: crate::edit::BANNER_OUTS[k % 3].into(), vol: 1.0, sound: false, blur: false });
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
    e3.banners.push(crate::edit::Banner { path: png.to_string_lossy().into(), x: 0.5, y: 0.5, w: 0.6, t: 1.0, d: 1.6, max: 60.0, video: false, pause: true, aspect: 400.0 / 120.0, anim: "Выскакивает".into(), out: crate::edit::BANNER_OUTS[0].into(), vol: 1.0, sound: false, blur: true });
    let snd = dir.join("banner_sound.webm");
    if snd.exists() {
        let p = snd.to_string_lossy().to_string();
        let (d, sz, has_a) = ff::probe(&p);
        e3.banners.push(crate::edit::Banner { path: p, x: 0.5, y: 0.85, w: 0.9, t: 3.0, d: d.min(3.0), max: d, video: true, pause: false, aspect: sz.0 as f64 / sz.1.max(1) as f64, anim: "Выезжает снизу".into(), out: "Растворяется".into(), vol: 1.5, sound: has_a, blur: false });
        lines.push(format!("видео-баннер: {:.1} с, {:?}, звук {}", d, sz, has_a));
    }
    lines.push(format!("участки со свободной рамкой: {:?}", e3.regions(1080.0, 1920.0).iter().map(|(d, s)| (d.map(|v| v.round()), format!("{s:?}").chars().take(6).collect::<String>())).collect::<Vec<_>>()));
    let out3 = dir.join("edit2.mp4");
    let t3 = std::time::Instant::now();
    lines.push(format!("сохранение 2: {:?} за {:.1} с", e3.export(&out3), t3.elapsed().as_secs_f64()));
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
