//! Чёткость нейросетью: Real-ESRGAN (сборка ncnn для Vulkan) увеличивает каждый кадр отрезка вдвое.
//! Работает на любой видеокарте с Vulkan: NVIDIA, AMD, Intel. Инструмент докачивается один раз.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

const URL: &str = "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip";
const EXE: &str = "realesrgan-ncnn-vulkan.exe";
/// модель для видео: быстрая, увеличивает вдвое
const MODEL: &str = "realesr-animevideov3";

/// Сколько кадров уже готово и сколько всего: редактор показывает это, пока идёт сохранение.
pub static DONE: AtomicU32 = AtomicU32::new(0);
pub static TOTAL: AtomicU32 = AtomicU32::new(0);
/// «Отмена» во время улучшения кадров.
pub static STOP: AtomicBool = AtomicBool::new(false);

fn dir() -> PathBuf {
    crate::store::tools_dir().join("realesrgan")
}

fn find(d: &Path) -> Option<PathBuf> {
    for e in std::fs::read_dir(d).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(x) = find(&p) {
                return Some(x);
            }
        } else if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE)) {
            return Some(p);
        }
    }
    None
}

pub fn exe() -> Option<PathBuf> {
    find(&dir())
}

/// Секунд на кадр в прошлый раз на этом компьютере (0 – ещё не запускали).
pub fn last_speed() -> f32 {
    std::fs::read_to_string(dir().join("speed.txt")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0)
}

/// Примерно сколько секунд займёт отрезок: по прошлому запуску или грубо по высоте кадра.
pub fn estimate(frames: f64, height: u32) -> f64 {
    let spf = last_speed() as f64;
    let spf = if spf > 0.0 {
        spf * (height.max(240) as f64 / 720.0).powi(2).max(0.2)
    } else if height <= 480 {
        0.15
    } else if height <= 720 {
        0.3
    } else {
        0.7
    };
    frames * spf
}

/// Докачивает инструмент (около 45 МБ), если его ещё нет.
pub fn ensure(step: &dyn Fn(String)) -> Result<PathBuf, String> {
    if let Some(e) = exe() {
        return Ok(e);
    }
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    step("Скачиваю нейросеть для чёткости, один раз, около 45 МБ…".into());
    let zip_path = dir().join("realesrgan.zip");
    crate::twitch::download(URL, &zip_path, Some(&STOP), |_| {})?;
    let f = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    z.extract(dir()).map_err(|e| e.to_string())?;
    drop(z);
    let _ = std::fs::remove_file(&zip_path);
    exe().ok_or("в архиве нет программы для чёткости".into())
}

fn count(d: &Path) -> u32 {
    std::fs::read_dir(d).map(|r| r.flatten().count() as u32).unwrap_or(0)
}

/// Делает отрезок `[ss, ss+t]` исходника вдвое чётче. Возвращает файл со звуком, его ширину и высоту.
pub fn segment(src: &str, ss: f64, t: f64, work: &Path, step: &dyn Fn(String)) -> Result<(PathBuf, u32, u32), String> {
    STOP.store(false, Ordering::SeqCst);
    DONE.store(0, Ordering::SeqCst);
    TOTAL.store(0, Ordering::SeqCst);
    let exe = ensure(step)?;
    let (fin, fout) = (work.join("up_in"), work.join("up_out"));
    let _ = std::fs::remove_dir_all(&fin);
    let _ = std::fs::remove_dir_all(&fout);
    std::fs::create_dir_all(&fin).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&fout).map_err(|e| e.to_string())?;
    step("Чёткость: разбираю клип на кадры…".into());
    let (sss, ts) = (format!("{ss:.3}"), format!("{t:.3}"));
    let pat_in = fin.join("%06d.jpg").to_string_lossy().to_string();
    let r = crate::ff::run(&["-ss", &sss, "-t", &ts, "-i", src, "-vf", "fps=30", "-q:v", "2", pat_in.as_str()]);
    let n = count(&fin);
    if !crate::ff::ok(&r) || n == 0 {
        return Err(format!("кадры не достались: {}", crate::ff::err_text(&r)));
    }
    TOTAL.store(n, Ordering::SeqCst);
    let t0 = Instant::now();
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(["-i", &fin.to_string_lossy(), "-o", &fout.to_string_lossy(), "-n", MODEL, "-s", "2", "-f", "jpg"])
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("нейросеть не запустилась: {e}"))?;
    let status = loop {
        if STOP.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("остановлено".into());
        }
        DONE.store(count(&fout).min(n), Ordering::SeqCst);
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(Duration::from_millis(300)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut err);
    }
    let done = count(&fout);
    DONE.store(done.min(n), Ordering::SeqCst);
    if !status.success() || done < n {
        let low = err.to_lowercase();
        return Err(if low.contains("vulkan") || low.contains("gpu") || low.contains("device") {
            "нужна видеокарта с поддержкой Vulkan, а её не нашлось".into()
        } else {
            format!("нейросеть не справилась ({} из {n} кадров)", done.min(n))
        });
    }
    let spf = t0.elapsed().as_secs_f32() / n as f32;
    let _ = std::fs::write(dir().join("speed.txt"), format!("{spf:.3}"));
    step("Чёткость: собираю клип обратно…".into());
    let up = work.join("up.mp4");
    let pat_out = fout.join("%06d.jpg").to_string_lossy().to_string();
    let (v, _) = crate::ff::video_args(14, true, true);
    let mut a: Vec<String> = ["-framerate", "30", "-i", pat_out.as_str(), "-ss", sss.as_str(), "-t", ts.as_str(), "-i", src, "-map", "0:v", "-map", "1:a?"].map(String::from).to_vec();
    a.extend(v);
    a.extend(["-c:a", "aac", "-b:a", "192k", "-shortest", &up.to_string_lossy()].map(String::from));
    let r = crate::ff::run(&a);
    let _ = std::fs::remove_dir_all(&fin);
    let _ = std::fs::remove_dir_all(&fout);
    if !crate::ff::ok(&r) || !up.is_file() {
        return Err(format!("клип не собрался обратно: {}", crate::ff::err_text(&r)));
    }
    let (w, h) = crate::ff::probe(&up.to_string_lossy()).1;
    if w == 0 {
        return Err("у улучшенного клипа не прочитался размер".into());
    }
    Ok((up, w, h))
}
