//! Чёткость нейросетью: Real-ESRGAN (сборка ncnn для Vulkan) увеличивает каждый кадр отрезка вдвое.
//! Работает на любой видеокарте с Vulkan: NVIDIA, AMD, Intel. Инструмент устанавливается отдельно; экспорт ничего не скачивает.
use std::path::{Path, PathBuf};
use crate::export_progress::{Progress,Stage};
use std::io::Read;
use std::time::{Duration, Instant};

#[cfg(windows)]
mod vulkan_probe;
#[cfg(windows)]
pub(crate) const VULKAN_PROBE_ARG: &str = vulkan_probe::ARG;
#[cfg(windows)]
pub(crate) fn run_vulkan_probe_worker() -> ! { vulkan_probe::worker() }
pub const SETUP_URL: &str = "https://github.com/xinntao/Real-ESRGAN/releases/tag/v0.2.5.0";
pub const DRIVER_URL: &str = "https://www.khronos.org/vulkan/";
const EXE: &str = "realesrgan-ncnn-vulkan.exe";
/// модель для видео: быстрая, увеличивает вдвое
const MODEL: &str = "realesr-animevideov3";

pub fn dir() -> PathBuf {
    crate::store::tools_dir().join("realesrgan")
}

fn find(d: &Path, depth: u8) -> Option<PathBuf> {
    if depth == 0 { return None; }
    for e in std::fs::read_dir(d).ok()?.flatten() {
        let p = e.path();
        let kind = match e.file_type() { Ok(kind) => kind, Err(_) => continue };
        if kind.is_dir() {
            if let Some(x) = find(&p, depth - 1) {
                return Some(x);
            }
        } else if kind.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE))
            && crate::ff::executable(&p)
            && p.parent().is_some_and(|base| ["realesr-animevideov3-x2.param", "realesr-animevideov3-x2.bin"]
                .iter().all(|model| base.join("models").join(model).is_file()))
        {
            return Some(p);
        }
    }
    None
}

pub fn exe() -> Option<PathBuf> {
    let exe = crate::ff::imported(EXE);
    if exe.is_file() && let Some(base)=exe.parent() && let Some(found)=find(base,2) { return Some(found); }
    find(&dir(), 8).or_else(||{
        let owned=crate::review::install::tool(EXE).filter(|p|crate::ff::executable(p))?;
        let base=owned.parent()?;
        ["realesr-animevideov3-x2.param","realesr-animevideov3-x2.bin"].iter()
            .all(|m|base.join("models").join(m).is_file()).then_some(owned)
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Availability { Checking, Ready, Unsupported, Missing, NoDevice, Unknown }

impl Availability {
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::Checking => Some(crate::t("Проверяю установку Real-ESRGAN и Vulkan.")),
            Self::Unsupported => Some(crate::t("В этой сборке чёткость доступна только в Windows.")),
            Self::Missing => Some(crate::t("Установи модель Real-ESRGAN в настройках нейросетей.")),
            Self::NoDevice => Some(crate::t("Vulkan не обнаружил совместимого устройства. Проверь драйвер видеокарты.")),
            Self::Unknown => Some(crate::t("Не удалось проверить доступность. Попробуй ещё раз.")),
        }
    }
}
const CHECK_LIMIT: Duration = Duration::from_secs(6);
const MISSING_RECHECK: Duration = Duration::from_secs(4);

struct Capability {
    state: Availability,
    installed: Option<bool>,
    at: Option<Instant>,
    generation: u64,
}
impl Capability {
    const fn new() -> Self {
        Self { state: Availability::Unknown, installed:None, at: None, generation: 0 }
    }

    fn expire(&mut self, now: Instant) {
        if self.state == Availability::Checking && self.at.is_some_and(|at| now.saturating_duration_since(at) >= CHECK_LIMIT) {
            self.generation = self.generation.wrapping_add(1);
            self.state = Availability::Unknown;
            self.at = Some(now);
        }
    }

    fn begin(&mut self, now: Instant) -> Option<u64> {
        self.expire(now);
        let missing_recheck=matches!(self.state, Availability::Missing|Availability::Ready)
            && self.at.is_some_and(|at| now.saturating_duration_since(at) >= MISSING_RECHECK);
        if self.at.is_some() && !missing_recheck { return None; }
        self.generation = self.generation.wrapping_add(1);
        self.state = Availability::Checking;
        self.at = Some(now);
        Some(self.generation)
    }

    fn complete(&mut self, generation: u64, state: Availability, now: Instant) {
        self.expire(now);
        if self.state == Availability::Checking && self.generation == generation {
            self.state = state;
            self.at = Some(now);
        }
    }

    fn retry(&mut self, now: Instant) {
        self.expire(now);
        if self.state != Availability::Checking {
            self.generation = self.generation.wrapping_add(1);
            self.state = Availability::Unknown;
            self.at = None;
        }
    }
}
static CAPABILITY: std::sync::Mutex<Capability> = std::sync::Mutex::new(Capability::new());

pub fn refresh_capability() {
    CAPABILITY.lock().unwrap().retry(Instant::now());
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct CapabilityStatus {
    pub(crate) state: Availability,
    pub(crate) installed: Option<bool>,
}
impl CapabilityStatus {
    pub(crate) fn offers_install(self) -> bool {
        self.state == Availability::Missing && self.installed == Some(false)
    }
}

pub fn availability(ctx: &egui::Context) -> Availability { capability_status(ctx).state }

pub(crate) fn capability_status(ctx: &egui::Context) -> CapabilityStatus {
    if !crate::store::neural() {return CapabilityStatus {state:Availability::Unsupported,installed:None};}
    if !cfg!(windows) { return CapabilityStatus { state:Availability::Unsupported, installed:None }; }
    let mut cached = CAPABILITY.lock().unwrap();
    if let Some(generation) = cached.begin(Instant::now()) {
        let ctx = ctx.clone();
        let task = std::thread::Builder::new().name("fc-check-realesrgan".into()).spawn(move || {
            // Keep installation separate from GPU response: a broken
            // driver is not evidence that these exact local assets vanished.
            let installed=exe().is_some();
            let state = if !installed {
                Availability::Missing
            } else {
                #[cfg(windows)]
                { vulkan_probe::checked(Duration::from_secs(4)) }
                #[cfg(not(windows))]
                { Availability::Unsupported }
            };
            let mut cached=CAPABILITY.lock().unwrap();
            let now=Instant::now();
            cached.expire(now);
            if cached.state==Availability::Checking && cached.generation==generation {
                cached.installed=Some(installed);
            }
            cached.complete(generation, state, now);
            drop(cached);
            ctx.request_repaint();
        });
        if task.is_err() { cached.complete(generation, Availability::Unknown, Instant::now()); }
    }
    if matches!(cached.state, Availability::Checking | Availability::Missing) {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
    CapabilityStatus {state:cached.state,installed:cached.installed}
}

fn no_ncnn_device(stderr: &str) -> bool {
    stderr.lines().any(|line| line.trim().eq_ignore_ascii_case("invalid gpu device"))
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
    crate::store::require_neural()?;
    if !cfg!(windows) { return Err(crate::t("Для чёткости нейросетью нужна сборка Windows.").into()); }
    let probe_generation = {
        let capability = CAPABILITY.lock().unwrap();
        if capability.state == Availability::NoDevice {
            return Err(crate::t("Не найдено устройство Vulkan. Проверь драйвер или отключи чёткость.").into());
        }
        capability.generation
    };
    let Some(exe)=exe() else {
            refresh_capability();
            return Err(crate::t("Установи Real-ESRGAN и модели вручную или отключи чёткость перед экспортом.").into());
        };
    progress.check()?;
    let (fin, fout) = (work.join("up_in"), work.join("up_out"));
    std::fs::create_dir(&fin).map_err(|e| e.to_string())?;
    std::fs::create_dir(&fout).map_err(|e| e.to_string())?;
    step("Чёткость: разбираю клип на кадры…".into());
    let (sss, ts) = (format!("{ss:.3}"), format!("{t:.3}"));
    let pat_in = fin.join("%06d.jpg").to_string_lossy().to_string();
    let r = progress.ffmpeg(Stage::Extract,t,&["-ss", &sss, "-t", &ts, "-i", src, "-vf", "fps=30", "-q:v", "2", pat_in.as_str()]);
    progress.check()?;
    let n = count(&fin);
    if !crate::ff::ok(&r) || n == 0 {
        return Err(crate::tf!("кадры не достались: {}", crate::ff::err_text(&r)));
    }
    progress.begin(Stage::Enhance);
    progress.frames(0,n);
    step("Жду свободное место для Real-ESRGAN…".into());
    let ai = crate::performance::acquire_ai(&progress.stop)?;
    step("Улучшаю кадры нейросетью…".into());
    let t0 = Instant::now();
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(["-i", &fin.to_string_lossy(), "-o", &fout.to_string_lossy(), "-n", MODEL, "-s", "2", "-f", "jpg"])
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    crate::ff::ai_priority(&mut cmd);
    let mut child = crate::ff::spawn_owned(&mut cmd).map_err(|e| crate::tf!("нейросеть не запустилась: {e}"))?;
    let errors=child.stderr.take().map(|pipe|std::thread::spawn(move ||error_tail(pipe)));
    let status = loop {
        if progress.cancelled() || !crate::store::neural() {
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
    drop(ai);
    let status=status?;
    progress.check()?;
    let done = count(&fout);
    if !status.success() || done < n {
        let low = err.to_lowercase();
        return Err(if no_ncnn_device(&err) {
            let mut capability = CAPABILITY.lock().unwrap();
            if capability.generation == probe_generation {
                // Ignore alerts from an export started before a manual retry.
                capability.state = Availability::NoDevice;
                capability.at = Some(Instant::now());
            }
            crate::t("Real-ESRGAN не нашёл устройство Vulkan. Проверь драйвер видеокарты.").into()
        } else if low.contains("vulkan") || low.contains("gpu") {
            crate::t("Real-ESRGAN не смог обработать кадры через Vulkan.").into()
        } else {
            crate::tf!("нейросеть не справилась ({} из {n} кадров)", done.min(n))
        });
    }
    progress.frames(n,n);
    let spf = t0.elapsed().as_secs_f32() / n as f32;
    step("Чёткость: собираю клип обратно…".into());
    let up = work.join("up.mp4");
    let pat_out = fout.join("%06d.jpg").to_string_lossy().to_string();
        let (v,hardware)=crate::ff::video_args(14,true,true);
    let mut a: Vec<String> = ["-framerate", "30", "-i", pat_out.as_str(), "-ss", sss.as_str(), "-t", ts.as_str(), "-i", src, "-map", "0:v", "-map", "1:a?"].map(String::from).to_vec();
        let start=a.len();a.extend(v);let end=a.len();
    a.extend(crate::ff::EXPORT_AAC.map(String::from));
    a.extend(["-shortest", &up.to_string_lossy()].map(String::from));
        let mut r=progress.ffmpeg(Stage::Assemble,t,&a);
        progress.check()?;
        if hardware && (!crate::ff::ok(&r) || !up.is_file()) && !crate::ff::memory_error(r.status.code(),&r.stderr){
            step("Чёткость: повторяю сборку кадров на процессоре…".into());
            a.splice(start..end,crate::ff::video_args(14,true,false).0);
            r=progress.ffmpeg(Stage::Assemble,t,&a);
        }
    progress.check()?;
    if !crate::ff::ok(&r) || !up.is_file() {
        return Err(crate::tf!("клип не собрался обратно: {}", crate::ff::err_text(&r)));
    }
    let (w, h) = crate::ff::export_probe(&up.to_string_lossy(),&progress.stop).1;
    progress.check()?;
    if w == 0 || h == 0 {
        return Err(crate::t("у улучшенного клипа не прочитался размер").into());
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
    fn timed_out_probe_can_be_retried_without_a_late_response_masking_it() {
        use super::{Availability::*, Capability, CHECK_LIMIT};
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut state = Capability::new();
        let first = state.begin(now).unwrap();
        state.retry(now + Duration::from_secs(1));
        assert_eq!(state.begin(now + Duration::from_secs(1)), None);
        assert_eq!(state.state, Checking);
        let expired = now + CHECK_LIMIT;
        assert_eq!(state.begin(expired), None);
        assert_eq!(state.state, Unknown);
        state.retry(expired);
        let next = state.begin(expired).unwrap();
        assert_ne!(next, first);
        state.complete(first, NoDevice, expired);
        assert_eq!(state.state, Checking);
        state.complete(next, Ready, expired);
        assert_eq!(state.state, Ready);
    }

    #[test]
    fn missing_installation_is_checked_again_without_a_manual_retry() {
        use super::{Availability::*, Capability, MISSING_RECHECK};
        use std::time::Instant;
        let now = Instant::now();
        let mut state = Capability::new();
        let first = state.begin(now).unwrap();
        state.complete(first, Missing, now);
        assert_eq!(state.state, Missing);
        assert_eq!(state.begin(now), None);
        assert!(state.begin(now + MISSING_RECHECK).is_some());
        assert_eq!(state.state, Checking);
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

#[test]
fn gpu_errors_do_not_conflate_ffmpeg_or_other_vulkan_failures() {
    assert!(no_ncnn_device("vulkan info\ninvalid gpu device\r\n"));
    assert!(!no_ncnn_device("could not load CUDA / NVENC"));
    assert!(!no_ncnn_device("Vulkan allocation failed after frame 10"));
    assert!(Availability::Ready.reason().is_none());
    for state in [Availability::Checking, Availability::Unsupported, Availability::Missing, Availability::NoDevice, Availability::Unknown] {
        assert!(state.reason().is_some());
    }
}


#[test]
fn settings_download_requires_absent_files_not_a_driver_error() {
    use Availability::*;
    for (state, installed, expected) in [(Ready,Some(true),false),(NoDevice,Some(true),false),
        (Unknown,Some(true),false),(Unknown,None,false),(Checking,None,false),
        (Missing,Some(false),true),(Missing,Some(true),false),(Unsupported,None,false)] {
        assert_eq!(CapabilityStatus {state,installed}.offers_install(),expected);
    }
}
