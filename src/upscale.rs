//! Чёткость нейросетью: Real-ESRGAN (сборка ncnn для Vulkan) увеличивает каждый кадр отрезка вдвое.
//! Работает на любой видеокарте с Vulkan: NVIDIA, AMD, Intel. Инструмент докачивается один раз.
use std::path::{Path, PathBuf};
use crate::export_progress::{Progress,Stage};
use std::io::Read;
use std::time::{Duration, Instant};

const URL: &str = "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip";
const EXE: &str = "realesrgan-ncnn-vulkan.exe";
/// модель для видео: быстрая, увеличивает вдвое
const MODEL: &str = "realesr-animevideov3";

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

/// С прошлого запуска известна фактическая скорость и высота исходного кадра.
/// Старые speed.txt хранили только скорость без привязки к разрешению.
fn predicted_seconds(frames:f64, height:u32, history:&str) -> f64 {
    let mut fields=history.split_whitespace();
    let spf=fields.next().and_then(|v|v.parse::<f64>().ok()).filter(|v|v.is_finite() && *v>0.);
    let base=fields.next().and_then(|v|v.parse::<u32>().ok()).filter(|&v|v>0).unwrap_or(height);
    frames * match spf {
        Some(seconds) => seconds*(height.max(1) as f64 / base.max(1) as f64).powi(2),
        None if height<=480 => 0.15,
        None if height<=720 => 0.3,
        None => 0.7,
    }
}

pub fn estimate(frames: f64, height: u32) -> f64 {
    let history=std::fs::read_to_string(dir().join("speed.txt")).unwrap_or_default();
    predicted_seconds(frames,height,&history)
}

/// Докачивает инструмент (около 45 МБ), если его ещё нет.
fn ensure(step: &dyn Fn(String), progress:&Progress) -> Result<PathBuf, String> {
    progress.check()?;
    if let Some(e) = exe() {
        return Ok(e);
    }
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    progress.begin(Stage::Download);
    step("Скачиваю нейросеть для чёткости, один раз, около 45 МБ…".into());
    // Чтение из сети может блокироваться до таймаута. После отмены редактор
    // не ждёт соединения. У каждой попытки свой временный файл, и только
    // действующее задание имеет право приступить к распаковке.
    let stop=progress.stop.clone();
    let (tx,rx)=std::sync::mpsc::channel();
    let task=std::thread::spawn(move || -> Result<crate::store::PendingFile,String> {
        let (zip_file,handle)=crate::store::PendingFile::create(&dir().join("realesrgan.zip"),"zip")
            .map_err(|e|crate::store::disk_hint(&e))?;
        drop(handle);
        crate::twitch::download(URL,zip_file.path(),Some(&stop),|part| { let _=tx.send(part); })?;
        Ok(zip_file)
    });
    loop {
        progress.check()?;
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(part)=>progress.fraction(part),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)=>break,
        }
    }
    let archive=task.join().map_err(|_|"не удалось загрузить нейросеть")??;
    progress.check()?;
    progress.begin(Stage::Unpack);
    let f = std::fs::File::open(archive.path()).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    z.extract(dir()).map_err(|e| e.to_string())?;
    drop(z);
    progress.check()?;
    exe().ok_or("в архиве нет программы для чёткости".into())
}

fn count(d: &Path) -> u32 {
    std::fs::read_dir(d).map(|r| r.flatten().filter(|entry| {
        entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("jpg"))
    }).count() as u32).unwrap_or(0)
}

// Дочерний процесс может остановиться на записи в полный канал. Вычитываем
// сообщения сразу, сохраняя для диагностики только последние 16 КиБ.
fn error_tail(mut pipe:impl Read) -> String {
    const KEEP:usize = 16*1024;
    let mut bytes=Vec::with_capacity(KEEP);
    let mut buf=[0u8;8192];
    loop {
        match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len()+n>KEEP { bytes.drain(..bytes.len()+n-KEEP); }
                bytes.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind()==std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Делает отрезок `[ss, ss+t]` исходника вдвое чётче. Возвращает файл со звуком, его ширину и высоту.
pub fn segment(src: &str, ss: f64, t: f64, work: &Path, step: &dyn Fn(String), progress:&Progress) -> Result<(PathBuf, u32, u32), String> {
    let exe = ensure(step, progress)?;
    progress.check()?;
    let (fin, fout) = (work.join("up_in"), work.join("up_out"));
    let _ = std::fs::remove_dir_all(&fin);
    let _ = std::fs::remove_dir_all(&fout);
    std::fs::create_dir_all(&fin).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&fout).map_err(|e| e.to_string())?;
    step("Чёткость: разбираю клип на кадры…".into());
    let (sss, ts) = (format!("{ss:.3}"), format!("{t:.3}"));
    let pat_in = fin.join("%06d.jpg").to_string_lossy().to_string();
    let r = progress.ffmpeg(Stage::Extract,t,&["-ss", &sss, "-t", &ts, "-i", src, "-vf", "fps=30", "-q:v", "2", pat_in.as_str()]);
    progress.check()?;
    let n = count(&fin);
    if !crate::ff::ok(&r) || n == 0 {
        return Err(format!("кадры не достались: {}", crate::ff::err_text(&r)));
    }
    progress.begin(Stage::Enhance);
    progress.frames(0,n);
    step("Улучшаю кадры нейросетью…".into());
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
    let errors=child.stderr.take().map(|pipe|std::thread::spawn(move ||error_tail(pipe)));
    let status = loop {
        if progress.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            break Err("остановлено".into());
        }
        // Последний файл может ещё записываться. Подтверждаем его при выходе процесса.
        progress.frames(count(&fout).min(n-1),n);
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => std::thread::sleep(Duration::from_millis(300)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(e.to_string());
            }
        }
    };
    let err=errors.and_then(|worker|worker.join().ok()).unwrap_or_default();
    let status=status?;
    progress.check()?;
    let done = count(&fout);
    if !status.success() || done < n {
        let low = err.to_lowercase();
        return Err(if low.contains("vulkan") || low.contains("gpu") || low.contains("device") {
            "нужна видеокарта с поддержкой Vulkan, а её не нашлось".into()
        } else {
            format!("нейросеть не справилась ({} из {n} кадров)", done.min(n))
        });
    }
    progress.frames(n,n);
    let spf = t0.elapsed().as_secs_f32() / n as f32;
    step("Чёткость: собираю клип обратно…".into());
    let up = work.join("up.mp4");
    let pat_out = fout.join("%06d.jpg").to_string_lossy().to_string();
    let (v, _) = crate::ff::video_args(14, true, true);
    let mut a: Vec<String> = ["-framerate", "30", "-i", pat_out.as_str(), "-ss", sss.as_str(), "-t", ts.as_str(), "-i", src, "-map", "0:v", "-map", "1:a?"].map(String::from).to_vec();
    a.extend(v);
    a.extend(["-c:a", "aac", "-b:a", "192k", "-shortest", &up.to_string_lossy()].map(String::from));
    let r = progress.ffmpeg(Stage::Assemble,t,&a);
    progress.check()?;
    let _ = std::fs::remove_dir_all(&fin);
    let _ = std::fs::remove_dir_all(&fout);
    if !crate::ff::ok(&r) || !up.is_file() {
        return Err(format!("клип не собрался обратно: {}", crate::ff::err_text(&r)));
    }
    let (w, h) = crate::ff::export_probe(&up.to_string_lossy(),&progress.stop).1;
    progress.check()?;
    if w == 0 || h == 0 {
        return Err("у улучшенного клипа не прочитался размер".into());
    }
    let _ = std::fs::write(dir().join("speed.txt"), format!("{spf:.6} {}",h/2));
    Ok((up, w, h))
}

#[cfg(test)]
mod tests {
    #[test]
    fn preflight_does_not_scale_a_measured_frame_twice() {
        assert_eq!(super::predicted_seconds(100.,2160,"0.5 2160"),50.);
        assert_eq!(super::predicted_seconds(100.,1080,"0.5 2160"),12.5);
        assert_eq!(super::predicted_seconds(100.,1080,"0.5"),50.);
    }

    #[test]
    fn large_diagnostics_are_drained_and_bounded() {
        let mut bytes=vec![b'x';1_048_576];
        bytes.extend_from_slice(b"Vulkan device error");
        let text=super::error_tail(bytes.as_slice());
        assert_eq!(text.len(),16*1024);
        assert!(text.ends_with("Vulkan device error"));
    }
}
