//! Работа с ffmpeg: запуск, громкость по секундам, вырезка клипов, движение чата на картинке.
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};


#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const NO_WINDOW: u32 = 0x0800_0000;
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
/// Сколько ffmpeg ждёт данных из сети, в микросекундах (30 с). Без предела он висит на оборванном соединении вечно.
pub const RW_TIMEOUT: &str = "30000000";

pub fn hide(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    cmd
}

fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

/// ffmpeg рядом с программой, в папке инструментов или в PATH. Пока не найден, ищется заново:
/// его могут докачать уже во время работы программы.
pub fn ffmpeg() -> Option<PathBuf> {
    static F: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    let mut g = F.lock().unwrap();
    if g.is_none() {
        *g = [exe_dir().join("ffmpeg.exe"), crate::store::tools_dir().join("ffmpeg.exe")]
            .into_iter()
            .find(|c| c.is_file())
            .or_else(|| which("ffmpeg.exe"));
    }
    g.clone()
}

/// Если ffmpeg нет, скачивает сборку для Windows (около 100 МБ) в папку инструментов программы, один раз.
pub fn ensure_ffmpeg(step: &dyn Fn(String)) -> Result<PathBuf, String> {
    if let Some(f) = ffmpeg() {
        return Ok(f);
    }
    let dir = crate::store::tools_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip_path = dir.join("ffmpeg_download.zip");
    let urls = [
        "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip",
        "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
    ];
    let mut last = String::new();
    for url in urls {
        step("Скачиваю ffmpeg для работы с видео, один раз, около 200 МБ…".into());
        let r = crate::twitch::download(url, &zip_path, None, |f| step(format!("Скачиваю ffmpeg, один раз… {:.0}%", f * 100.0)));
        if let Err(e) = r {
            last = e;
            continue;
        }
        step("Распаковываю ffmpeg…".into());
        let got = (|| -> Result<(), String> {
            let f = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
            let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut found = false;
            for i in 0..z.len() {
                let mut e = z.by_index(i).map_err(|e| e.to_string())?;
                let name = e.name().map_err(|x| x.to_string())?.replace('\\', "/");
                let base = name.rsplit('/').next().unwrap_or("").to_lowercase();
                if (base == "ffmpeg.exe" || base == "ffplay.exe") && name.contains("/bin/") {
                    let out = dir.join(&base);
                    let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
                    std::io::copy(&mut e, &mut w).map_err(|e| e.to_string())?;
                    found |= base == "ffmpeg.exe";
                }
            }
            if found { Ok(()) } else { Err("в архиве нет ffmpeg.exe".into()) }
        })();
        let _ = std::fs::remove_file(&zip_path);
        match got {
            Ok(()) => {
                if let Some(f) = ffmpeg() {
                    step("ffmpeg установлен".into());
                    return Ok(f);
                }
                last = "ffmpeg не запустился после распаковки".into();
            }
            Err(e) => last = e,
        }
    }
    Err(format!("ffmpeg не скачался ({last}). Проверь интернет и перезапусти программу."))
}

pub fn ffplay() -> Option<PathBuf> {
    let f = ffmpeg()?;
    let p = f.with_file_name("ffplay.exe");
    if p.is_file() { Some(p) } else { which("ffplay.exe") }
}

fn base_cmd() -> Command {
    let mut c = Command::new(ffmpeg().unwrap_or_else(|| PathBuf::from("ffmpeg")));
    hide(&mut c);
    c.args(["-hide_banner", "-loglevel", "error", "-y"]);
    c
}

pub fn run<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Output {
    let mut c = base_cmd();
    c.args(args).stdin(Stdio::null());
    c.output().unwrap_or_else(|e| Output {
        status: std::process::ExitStatus::default(),
        stdout: vec![],
        stderr: format!("ffmpeg не запустился: {e}").into_bytes(),
    })
}

/// Статус «не получилось» для случаев, когда процесс не запустился или его не дождались.
fn failed_status() -> std::process::ExitStatus {
    #[cfg(windows)]
    return std::os::windows::process::ExitStatusExt::from_raw(1);
    #[cfg(not(windows))]
    return std::os::unix::process::ExitStatusExt::from_raw(256);
}

/// Как run, но ffmpeg завершается по флагу остановки или когда вышло время max:
/// для вырезки из сети, где он может ждать данных сколько угодно.
pub fn run_stoppable<S: AsRef<std::ffi::OsStr>>(args: &[S], stop: &AtomicBool, max: Duration) -> Output {
    let mut c = base_cmd();
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return Output { status: failed_status(), stdout: vec![], stderr: format!("ffmpeg не запустился: {e}").into_bytes() },
    };
    // ошибки читаются в отдельном потоке: иначе при длинном выводе ffmpeg встанет, упёршись в полный канал
    let reader = child.stderr.take().map(|mut s| {
        std::thread::spawn(move || {
            let mut b = vec![];
            let _ = s.read_to_end(&mut b);
            b
        })
    });
    let began = Instant::now();
    let mut note = "";
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(_) => note = "ffmpeg перестал отвечать",
        }
        if stop.load(Ordering::Relaxed) {
            note = "остановлено";
        } else if began.elapsed() > max {
            note = "ffmpeg не уложился в отведённое время и был остановлен";
        }
        if !note.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            break failed_status();
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let mut stderr = reader.and_then(|t| t.join().ok()).unwrap_or_default();
    if !note.is_empty() {
        stderr.extend_from_slice(format!("
{note}").as_bytes());
    }
    Output { status, stdout: vec![], stderr }
}

pub fn ok(o: &Output) -> bool {
    o.status.success() && o.status.code() == Some(0)
}

pub fn err_text(o: &Output) -> String {
    let s = String::from_utf8_lossy(&o.stderr);
    let s = s.trim();
    s.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect()
}

pub fn spawn<S: AsRef<std::ffi::OsStr>>(args: &[S], stdout: bool) -> std::io::Result<Child> {
    let mut c = base_cmd();
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    c.stdout(if stdout { Stdio::piped() } else { Stdio::null() });
    c.spawn()
}

/// Как spawn без stdout, но ошибки ffmpeg можно прочитать: по ним видно, почему он завершился.
/// Читать stderr нужно обязательно, иначе ffmpeg встанет на полном канале.
pub fn spawn_logged<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> std::io::Result<Child> {
    let mut c = base_cmd();
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    c.spawn()
}

fn in_args(src: &str) -> Vec<String> {
    if src.starts_with("http") {
        vec!["-rw_timeout".into(), RW_TIMEOUT.into(), "-user_agent".into(), UA.into(), "-i".into(), src.into()]
    } else {
        vec!["-i".into(), src.into()]
    }
}

/// Длительность, размер кадра и есть ли звук.
pub fn probe(path: &str) -> (f64, (u32, u32), bool) {
    let mut c = Command::new(ffmpeg().unwrap_or_else(|| PathBuf::from("ffmpeg")));
    hide(&mut c);
    let out = c.args(["-hide_banner", "-i", path]).stdin(Stdio::null()).output();
    let err = out.map(|o| String::from_utf8_lossy(&o.stderr).to_string()).unwrap_or_default();
    let dur = regex::Regex::new(r"Duration: (\d+):(\d+):([\d.]+)")
        .unwrap()
        .captures(&err)
        .map(|m| m[1].parse::<f64>().unwrap_or(0.0) * 3600.0 + m[2].parse::<f64>().unwrap_or(0.0) * 60.0 + m[3].parse::<f64>().unwrap_or(0.0))
        .unwrap_or(0.0);
    let size = regex::Regex::new(r"Video:.*?, (\d{2,5})x(\d{2,5})")
        .unwrap()
        .captures(&err)
        .map(|m| (m[1].parse().unwrap_or(1280), m[2].parse().unwrap_or(720)))
        .unwrap_or((1280, 720));
    let audio = regex::Regex::new(r"Stream #.*Audio:").unwrap().is_match(&err);
    (dur, size, audio)
}

pub fn media_duration(path: &str) -> f64 {
    probe(path).0
}

/// Читает строки ffmpeg с метаданными и собирает числа после `key=`.
fn read_values(args: Vec<String>, key: &str, stop: Option<&AtomicBool>, mut each: impl FnMut(usize)) -> Vec<f64> {
    let Ok(mut child) = spawn(&args, true) else { return vec![] };
    let mut out = vec![];
    if let Some(so) = child.stdout.take() {
        for line in BufReader::new(so).split(b'\n').map_while(Result::ok) {
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                break;
            }
            let line = String::from_utf8_lossy(&line);
            if let Some(v) = line.split_once(key).map(|(_, v)| v.trim()) {
                out.push(v.parse::<f64>().unwrap_or(f64::NAN));
                each(out.len());
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    out
}

/// Громкость по секундам в дБ (0 — максимум, -90 — тишина).
pub fn levels(src: &str, start: Option<f64>, duration: Option<f64>, stop: Option<&AtomicBool>, on_second: impl FnMut(usize)) -> Vec<f64> {
    let mut a: Vec<String> = vec![];
    if let Some(s) = start.filter(|s| *s > 0.0) {
        a.extend(["-ss".into(), format!("{s}")]);
    }
    if let Some(d) = duration {
        a.extend(["-t".into(), format!("{d}")]);
    }
    a.extend(in_args(src));
    a.extend(
        ["-vn", "-ac", "1", "-ar", "8000", "-af",
         "aresample=8000,asetnsamples=8000,astats=metadata=1:reset=1,ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-",
         "-f", "null", "-"].map(String::from),
    );
    read_values(a, "RMS_level=", stop, on_second)
        .into_iter()
        .map(|v| if v.is_finite() { v.max(-90.0) } else { -90.0 })
        .collect()
}

/// Сколько раз в секунду меняется сцена (склейки монтажа). Нужна для фильмов: в экшене склейки идут чаще.
pub fn scene_cuts(src: &str, length: usize, stop: Option<&AtomicBool>, mut on_second: impl FnMut(usize)) -> Vec<u32> {
    let mut a = in_args(src);
    a.extend(["-an", "-sn", "-vf", "fps=3,scale=128:-2,select='gt(scene,0.25)',metadata=print:file=-", "-f", "null", "-"].map(String::from));
    let times = read_values(a, "pts_time:", stop, |_| {});
    let mut out = vec![0u32; length.max(1)];
    let mut last = 0usize;
    for t in times.into_iter().filter(|t| t.is_finite() && *t >= 0.0) {
        let i = (t as usize).min(out.len() - 1);
        out[i] += 1;
        if i / 30 > last / 30 {
            on_second(i);
        }
        last = i;
    }
    out
}

const VERTICAL: &str = "[0:v]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,boxblur=6:2,scale=1080:1920:flags=bilinear,eq=brightness=-0.08[bg];[0:v]scale=1080:-2[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,fps=30,format=yuv420p[v]";
const VERTICAL_FILL: &str = "[0:v]crop=trunc(ih*9/16/2)*2:ih,scale=1080:1920:flags=lanczos,fps=30,format=yuv420p[v]";

/// Сохраняет клип. fmt: vertical, horizontal, both. Возвращает список файлов.
pub fn make_clip(src: &str, out_base: &Path, fmt: &str, start: Option<f64>, duration: Option<f64>, mode: &str) -> Result<Vec<String>, String> {
    let mut pre: Vec<String> = vec![];
    if let Some(s) = start {
        pre.extend(["-ss".into(), format!("{:.2}", s.max(0.0))]);
    }
    if let Some(d) = duration {
        pre.extend(["-t".into(), format!("{d:.2}")]);
    }
    let horiz = format!("{}.mp4", out_base.to_string_lossy());
    let mut a = pre.clone();
    a.extend(in_args(src));
    a.extend(["-c", "copy", "-movflags", "+faststart", "-avoid_negative_ts", "make_zero"].map(String::from));
    a.push(horiz.clone());
    let r = run(&a);
    let size = std::fs::metadata(&horiz).map(|m| m.len()).unwrap_or(0);
    if !ok(&r) || size < 20_000 {
        return Err(format!("ffmpeg не смог вырезать клип: {}", err_text(&r)));
    }
    let mut files = vec![];
    if fmt == "vertical" || fmt == "both" {
        let vert = format!("{}_9x16.mp4", out_base.to_string_lossy());
        let graph = if mode == "fill" { VERTICAL_FILL } else { VERTICAL };
        let enc_run = |gpu: bool| {
            let (v, used) = video_args(19, true, gpu);
            let mut a: Vec<String> = ["-i", horiz.as_str(), "-filter_complex", graph, "-map", "[v]", "-map", "0:a?"].map(String::from).to_vec();
            a.extend(v);
            a.extend(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", vert.as_str()].map(String::from));
            (run(&a), used)
        };
        let (mut r, used) = enc_run(true);
        // видеокарта отказалась (драйвер, занята, нет поддержки размера) – тот же клип на процессоре
        if used && (!ok(&r) || !Path::new(&vert).exists()) {
            r = enc_run(false).0;
        }
        if !ok(&r) || !Path::new(&vert).exists() {
            return Err(format!("ffmpeg не смог сделать вертикальный клип: {}", err_text(&r)));
        }
        files.push(vert);
        if fmt == "vertical" {
            let _ = std::fs::remove_file(&horiz);
        } else {
            files.push(horiz);
        }
    } else {
        files.push(horiz);
    }
    Ok(files)
}

/// Насколько меняется область чата на видео, по секундам («условные сообщения» в секунду).
pub fn chat_motion(src: &str, rect: [f32; 4], stop: Option<&AtomicBool>, mut on_second: impl FnMut(usize)) -> Vec<u32> {
    let [x0, y0, x1, y1] = rect;
    let crop = format!(
        "crop=trunc(iw*{:.4}/2)*2:trunc(ih*{:.4}/2)*2:trunc(iw*{x0:.4}):trunc(ih*{y0:.4})",
        x1 - x0,
        y1 - y0
    );
    let mut a = in_args(src);
    a.extend([
        "-an".into(),
        "-vf".into(),
        format!("fps=4,{crop},scale=96:-2,format=gray,tblend=all_mode=difference,signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=-"),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]);
    let frames: Vec<f64> = read_values(a, "YAVG=", stop, |n| {
        if n % 4 == 0 {
            on_second(n / 4)
        }
    })
    .into_iter()
    .map(|v| if v.is_finite() { v } else { 0.0 })
    .collect();
    if frames.is_empty() {
        return vec![];
    }
    let quiet = crate::score::median(&frames);
    frames.chunks(4).map(|c| (c.iter().map(|f| (f - quiet).max(0.0)).sum::<f64>() * 2.0).round() as u32).collect()
}

/// Путь для параметра фильтра ffmpeg: прямые слэши, двоеточие и кавычка экранированы.
pub fn filter_path(p: &str) -> String {
    p.replace('\\', "/").replace(':', "\\:").replace('\'', "\\'")
}


// ---------- кодирование на видеокарте ----------

/// Сохранять на видеокарте, если она умеет (переключатель в настройках).
pub static GPU_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Какой кодировщик H.264 видеокарты реально работает на этом компьютере: проверяется один раз коротким пробным кадром.
static GPU_ENC: std::sync::Mutex<Option<Option<&'static str>>> = std::sync::Mutex::new(None);
/// почему видеокарта не подошла, если причина понятна (например, старый драйвер)
static GPU_WHY: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn gpu_why() -> String {
    GPU_WHY.lock().unwrap().clone()
}

pub fn gpu_encoder() -> Option<&'static str> {
    if let Some(v) = *GPU_ENC.lock().unwrap() {
        return v;
    }
    // ffmpeg ещё не скачан: проверять нечем, ответ не запоминаем
    ffmpeg()?;
    let mut found = None;
    for enc in ["h264_nvenc", "h264_amf", "h264_qsv"] {
        let r = run(&["-hide_banner", "-f", "lavfi", "-i", "color=black:s=320x240:d=0.3", "-pix_fmt", "yuv420p", "-c:v", enc, "-f", "null", "-"]);
        if ok(&r) {
            found = Some(enc);
            break;
        }
        // карта есть, но драйвер старше, чем нужно этой сборке ffmpeg: это стоит сказать человеку
        let e = String::from_utf8_lossy(&r.stderr);
        if let Some(i) = e.find("minimum required Nvidia driver for nvenc is ") {
            let v: String = e[i + 44..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            *GPU_WHY.lock().unwrap() = format!("NVIDIA: нужен драйвер {} или новее", v.trim_end_matches(".00").trim_end_matches('.'));
        }
    }
    *GPU_ENC.lock().unwrap() = Some(found);
    found
}

/// Уже известный ответ без проверки: None – ещё не проверяли.
pub fn gpu_known() -> Option<Option<&'static str>> {
    *GPU_ENC.lock().unwrap()
}

/// Название видеокарты для подписи в настройках.
pub fn gpu_name(enc: &str) -> &'static str {
    match enc {
        "h264_nvenc" => "NVIDIA",
        "h264_amf" => "AMD",
        "h264_qsv" => "Intel",
        _ => "",
    }
}

/// Ключи кодирования видео: видеокарта, если включено и она есть, иначе процессор. `crf` – качество как у x264,
/// `fast` – быстрый пресет процессора. Второе значение – true, если это видеокарта (при сбое повторяем на процессоре).
pub fn video_args(crf: u32, fast: bool, gpu: bool) -> (Vec<String>, bool) {
    let enc = if gpu && GPU_ON.load(std::sync::atomic::Ordering::Relaxed) { gpu_encoder() } else { None };
    let q = crf.to_string();
    let v: Vec<&str> = match enc {
        Some("h264_nvenc") => vec!["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", &q, "-b:v", "0", "-pix_fmt", "yuv420p"],
        Some("h264_amf") => vec!["-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", &q, "-qp_p", &q, "-pix_fmt", "yuv420p"],
        Some("h264_qsv") => vec!["-c:v", "h264_qsv", "-global_quality", &q, "-pix_fmt", "nv12"],
        _ => vec!["-c:v", "libx264", "-preset", if fast { "veryfast" } else { "fast" }, "-crf", &q, "-pix_fmt", "yuv420p"],
    };
    (v.into_iter().map(String::from).collect(), enc.is_some())
}
