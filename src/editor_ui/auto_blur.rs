use windows::{
    AI::MachineLearning::{
        LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind,
        LearningModelSession, TensorFloat,
    },
    core::{HSTRING, Interface},
};

struct Apartment;
impl Apartment {
    fn open()->windows::core::Result<Self> {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)?; }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::WinRT::RoUninitialize() }
    }
}

const CPU: usize = 1;
const GPU: usize = 2;
const BENCHMARK: usize = 3;
const FALLBACK: usize = 4;

struct Detector {
    cpu: LearningModelSession,
    gpu: Option<LearningModelSession>,
    choice: Option<usize>,
    until_recheck: usize,
    pairs: Option<bool>,
    model: LearningModel,
    _apartment: Apartment,
}

fn faster(cpu: std::time::Duration, gpu: std::time::Duration) -> bool {
    gpu.as_secs_f64() < cpu.as_secs_f64() * 0.95
}

impl Detector {
    fn load(path: &std::path::Path) -> windows::core::Result<Self> {
        let apartment = Apartment::open()?;
        let model = LearningModel::LoadFromFilePath(&HSTRING::from(path.as_os_str()))?;
        let device = LearningModelDevice::Create(LearningModelDeviceKind::Cpu)?;
        let cpu = LearningModelSession::CreateFromModelOnDevice(&model, &device)?;
        Ok(Self {
            cpu,
            gpu: None,
            choice: None,
            until_recheck: 0,
            pairs: None,
            model,
            _apartment: apartment,
        })
    }

    fn choose(&mut self, image: &[f32]) -> windows::core::Result<()> {
        let gpu = match self.gpu.take() {
            Some(session) => session,
            None => {
                let device = match crate::performance::gpu_index() {
                    Some(index) => crate::edit::studio::models::selected_device(index)?,
                    None => LearningModelDevice::Create(LearningModelDeviceKind::DirectXHighPerformance)?,
                };
                LearningModelSession::CreateFromModelOnDevice(&self.model, &device)?
            }
        };
        // Verify correctness on the same input before trusting a GPU session.
        let reference=Self::evaluate(&self.cpu,image)?;
        let output=Self::evaluate(&gpu,image)?;
        if compatible(&reference,&output) {
            self.gpu=Some(gpu);
            self.choice=Some(GPU);
        } else {
            self.choice=Some(FALLBACK);
        }
        // About five minutes of source footage at six samples per second.
        self.until_recheck = 1800;
        Ok(())
    }

    fn predict(&mut self, image: &[f32], progress: &Progress) -> windows::core::Result<Vec<f32>> {
        if crate::store::neural_gpu() {
            if self.choice.is_none() || (self.gpu.is_some() && self.until_recheck == 0) {
                progress.device.store(BENCHMARK, Relaxed);
                if self.choose(image).is_err() {
                    self.choice = Some(FALLBACK);
                }
            }
            self.until_recheck = self.until_recheck.saturating_sub(1);
            if let Some(gpu) = self.gpu.as_ref().filter(|_| self.choice == Some(GPU)) {
                if let Ok(data) = Self::evaluate(gpu, image)
                    && data.len() == 22 * 2100 * (image.len() / FRAME_BYTES)
                    && data.iter().all(|v| v.is_finite())
                {
                    progress.device.store(GPU, Relaxed);
                    return Ok(data);
                }
                // Retry the same frame and stop using the failed device.
                self.gpu = None;
                self.choice = Some(FALLBACK);
            }
            progress.device.store(self.choice.unwrap_or(CPU), Relaxed);
        } else {
            progress.device.store(CPU, Relaxed);
        }
        Self::evaluate(&self.cpu, image)
    }

    // A dynamic input shape does not guarantee efficient batch execution.
    // Compare both outputs with single predictions before enabling pairs.
    fn base_pass(&mut self, images: &[f32], progress: &Progress) -> Result<Vec<f32>, String> {
        if images.len() == FRAME_BYTES * 2
            && crate::performance::batch() > 1
            && self.pairs == Some(true)
            && self.choice == Some(GPU)
            && self.until_recheck > 1
            && crate::store::neural_gpu()
            && let Some(gpu) = &self.gpu
        {
            if let Ok(data) = Self::evaluate(gpu, images)
                && data.len() == 2 * BASE_OUTPUT
                && data.iter().all(|v| v.is_finite())
            {
                self.until_recheck -= 2;
                progress.device.store(GPU, Relaxed);
                return Ok(data);
            }
            self.pairs = Some(false);
        }
        let mut output = Vec::new();
        for input in images.as_chunks::<FRAME_BYTES>().0 {
            output.extend(self.predict(input, progress).map_err(|e| e.to_string())?);
        }
        if images.len() == FRAME_BYTES * 2
            && crate::performance::batch() > 1
            && self.pairs.is_none()
            && self.choice == Some(GPU)
            && crate::store::neural_gpu()
            && let Some(gpu) = &self.gpu
        {
            let time = |pair: bool| -> Option<(std::time::Duration, Vec<f32>)> {
                let start = std::time::Instant::now();
                let mut result = Vec::new();
                for chunk in images.chunks_exact(if pair { images.len() } else { FRAME_BYTES }) {
                    result.extend(Self::evaluate(gpu, chunk).ok()?);
                }
                Some((start.elapsed(), result))
            };
            self.pairs = Some(false);
            if let Some((_, both)) = time(true)
                && both.len() == output.len()
                && output
                    .as_chunks::<BASE_OUTPUT>().0.iter()
                    .zip(both.chunks_exact(BASE_OUTPUT))
                    .all(|(a, b)| compatible(a, b))
                && let Some((single, _)) = time(false)
                && let Some((batch, _)) = time(true)
            {
                self.pairs = Some(crate::performance::batch()>1 && faster(single, batch));
                #[cfg(test)]
                eprintln!(
                    "pairs single={single:?} batch={batch:?} enabled={:?}",
                    self.pairs
                );
            }
        }
        Ok(output)
    }

    fn evaluate(session: &LearningModelSession, image: &[f32]) -> windows::core::Result<Vec<f32>> {
        let batch = if image.len() == FRAME_BYTES * 2 { 2 } else { 1 };
        let side = if image.len() <= FRAME_BYTES * 2 {
            320
        } else {
            640
        };
        let input = TensorFloat::CreateFromShapeArrayAndDataArray(&[batch, 3, side, side], image)?;
        let binding = LearningModelBinding::CreateFromSession(session)?;
        binding.Bind(&HSTRING::from("images"), &input)?;
        let result = session.Evaluate(&binding, &HSTRING::new())?;
        let output: TensorFloat = result
            .Outputs()?
            .Lookup(&HSTRING::from("output0"))?
            .cast()?;
        let values = output.GetAsVectorView()?;
        let mut data = vec![0.; values.Size()? as usize];
        let n = values.GetMany(0, &mut data)?;
        data.truncate(n as usize);
        Ok(data)
    }
}

fn compatible(cpu: &[f32], gpu: &[f32]) -> bool {
    // First four planes are coordinates in pixels, the others are class scores.
    matches!(cpu.len(), 46200 | 184800)
        && gpu.len() == cpu.len()
        && cpu
            .iter()
            .zip(gpu)
            .enumerate()
            .all(|(i, (a, b))| (a - b).abs() <= if i < 4 * (cpu.len() / 22) { 2. } else { 0.03 })
}

#[test]
fn gpu_selection_requires_speed_and_valid_predictions() {
    use std::time::Duration as D;
    assert!(faster(D::from_millis(20), D::from_millis(10)));
    assert!(!faster(D::from_millis(20), D::from_millis(20)));
    let cpu = vec![0.; 22 * 2100];
    assert!(compatible(&cpu, &cpu));
    let mut bad = cpu.clone();
    bad[9000] = f32::NAN;
    assert!(!compatible(&cpu, &bad));
    bad[9000] = 0.5;
    assert!(!compatible(&cpu, &bad));
}

// A direct Detector::load on the test harness thread can tear down the
// last WinML apartment between tests. Run even uncached probes on the
// actual scanner thread, and propagate assertions back to the harness.
#[cfg(test)]
fn run_detector_probe(probe: fn()) {
    let _ai = crate::performance::acquire_ai(&AtomicBool::new(false)).unwrap();
    if let Err(panic) = on_blur_worker(move || std::panic::catch_unwind(probe)).unwrap() {
        std::panic::resume_unwind(panic);
    }
}

#[test]
#[ignore = "FC_MODEL and FC_BENCH_VIDEO, isolated CPU/DirectX comparison"]
fn compare_blur_devices() {
    run_detector_probe(compare_blur_devices_on_worker);
}

#[cfg(test)]
fn compare_blur_devices_on_worker() {
    let path = PathBuf::from(std::env::var_os("FC_MODEL").unwrap());
    let mut detector = Detector::load(&path).unwrap();
    let video = std::env::var("FC_BENCH_VIDEO").unwrap();
    let (dur, size, _) = crate::ff::export_probe(&video, &AtomicBool::new(false));
    let span = dur.min(52.);
    assert!(span >= 1.);
    let e = Edit {
        path: video,
        size,
        a: 0.,
        b: span,
        dur,
        mode: "frame".into(),
        ..Default::default()
    };
    let progress = Progress {
        mode: Mode::Quick,
        ..Default::default()
    };
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::store::set_neural(true, self.0);
        }
    }
    assert!(crate::store::neural());
    let _restore = Restore(!crate::store::neural_gpu());
    let mut run = |gpu: bool| {
        let start = std::time::Instant::now();
        crate::store::set_neural(true, !gpu);
        let samples = scan_chunk(&e, &progress, &mut detector, None, 0., span);
        let samples = samples.unwrap();
        eprintln!(
            "Video auto={gpu} device={} frames={} hits={} elapsed={:?}",
            progress.device.load(Relaxed),
            samples.len(),
            samples.iter().filter(|v| !v.hits.is_empty()).count(),
            start.elapsed()
        );
        samples
    };
    let cpu = run(false);
    assert_eq!(progress.device.load(Relaxed), CPU);
    let auto = run(true);
    assert_eq!(cpu.len(), auto.len());
    let warm = run(true);
    assert_eq!(warm.len(), auto.len());
    let changed = cpu
        .iter()
        .zip(&auto)
        .filter(|(a, b)| a.hits.len() != b.hits.len())
        .count();
    eprintln!("Video changed detections on {changed} frames");
}

#[test]
#[ignore = "requires local NudeNet model"]
fn detector_smoke() {
    run_detector_probe(detector_smoke_on_worker);
}

#[cfg(test)]
fn detector_smoke_on_worker() {
    let path = std::env::var("FC_MODEL").unwrap();
    let mut det = Detector::load(std::path::Path::new(&path)).unwrap();
    let progress = Progress::default();
    let factor = if path.contains("640") { 4 } else { 1 };
    let input: Vec<f32> = (0..FRAME_BYTES * factor)
        .map(|i| (i % 251) as f32 / 250.)
        .collect();
    let data = det.predict(&input, &progress).unwrap();
    eprintln!("Selected device {}", progress.device.load(Relaxed));
    assert_eq!(data.len(), 22 * 2100 * factor);
}

use super::{EditorUi, Kind, Pal, Ui, w};
use crate::edit::{BlurRegion, Edit, Layer, Rect4};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
};

use super::analysis_scope::{VisualCoverage, VisualMode as Mode, sample_count};

impl Mode {
    fn cache_family(self) -> String {
        if self == Self::Strict {
            // Chunk sample indexes are positional; never read earlier 6 Hz Strict data as 15 Hz.
            format!("blur-cache-v3/{self:?}-{}hz-{LARGE_HASH}", self.sample_hz())
        } else {
            format!("blur-cache-v3/{self:?}-{LARGE_HASH}")
        }
    }
}

pub(crate) const LARGE_HASH: &str = "5fd488c39acfb268efb4a92bce4fbc95967c059bd7ee1c01026fcaf81aec5c9e";
pub(crate) fn large_model(dir: &std::path::Path, stop: &AtomicBool) -> Result<PathBuf, String> {
    large_model_progress(dir,stop,&|_|{})
}
pub(crate) fn large_model_progress(dir:&std::path::Path,stop:&AtomicBool,step:&dyn Fn(String))->Result<PathBuf,String> {
    let path = dir.join("nudenet-640m-ir9.onnx");
    let valid = |data: &[u8]| format!("{:x}", Sha256::digest(data)) == LARGE_HASH;
    if fs::read(&path).is_ok_and(|v| valid(&v)) {
        return Ok(path);
    }
    if dir==crate::store::models_dir(){return Err(crate::t("Проверь NudeNet 640 в настройках программы.").into());}
    step("Подключаюсь к GitHub".into());
    let mut response = crate::twitch::model_agent()
        .get("https://api.github.com/repos/notAI-tech/NudeNet/releases/assets/176832019")
        .header("Accept", "application/octet-stream")
        .header("User-Agent", "FastClipper")
        .call()
        .map_err(|e| crate::tf!("Ошибка загрузки NudeNet 640: {e}. Доступен быстрый режим."))?;
    if !response.status().is_success() {return Err(format!("GitHub · HTTP {}",response.status().as_u16()))}
    let mut stream = response.body_mut().as_reader().take(103538691);
    let mut bytes = Vec::with_capacity(103538690);
    let mut block = [0; 65536];
    while !stop.load(Relaxed) {
        let n = stream.read(&mut block).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&block[..n]);
        step(format!("Скачиваю · {:.1} из 98,7 МБ · {:.0}%",bytes.len() as f64/1048576.,bytes.len() as f64*100./103538690.));
    }
    step("Проверяю модель".into());
    if stop.load(Relaxed) {
        return Err(crate::t("Проверка отменена.").into());
    }
    if bytes.starts_with(&[8, 10]) {
        bytes[1] = 9;
    }
    if !valid(&bytes) {
        return Err(crate::t("Проверка модели 640 не прошла.").into());
    }
    let tmp = dir.join(format!("640-{}.part", rand::random::<u64>()));
    if let Err(e) = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, &path)) {
        let _ = fs::remove_file(tmp);
        return Err(e.to_string());
    }
    Ok(path)
}

const URL: &str = "https://files.pythonhosted.org/packages/1c/ee/1aa02d44ba958cc77e16ff1e41a0aac5e721037db7bf62b9c9d124917f87/nudenet-3.4.2-py3-none-any.whl";
pub(crate) const HASH: &str = "776773dd37d99aa2ffe63bec9f92a835d82f3e40d627ffb47d9c3455aec600aa";
pub(crate) fn model(dir: PathBuf, stop: &AtomicBool) -> Result<PathBuf, String> {
    model_progress(dir,stop,&|_|{})
}
pub(crate) fn model_progress(dir:PathBuf,stop:&AtomicBool,step:&dyn Fn(String))->Result<PathBuf,String> {
    let file = dir.join("nudenet-320n-ir9.onnx");
    let checked = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes)) == HASH;
    if fs::read(&file).is_ok_and(|b| checked(&b)) {
        return Ok(file);
    }
    if dir==crate::store::models_dir(){return Err(crate::t("Проверь NudeNet 320 в настройках программы.").into());}
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("model-{}.part", rand::random::<u64>()));
    let result = (|| -> Result<(), String> {
        crate::twitch::fetch_model(URL, &tmp, stop, step)
            .map_err(|e| crate::tf!("Ошибка загрузки модели: {e}"))?;
        step("Проверяю и распаковываю модель".into());
        let wheel = fs::read(&tmp).map_err(|e| e.to_string())?;
        if format!("{:x}", Sha256::digest(&wheel))
            != "5937dbd84e5d8e5de038f08ffea5a1bb50a08475776bf2b4795914ce0eaf0331"
        {
            return Err(crate::t("Проверка архива модели не прошла.").into());
        }
        let mut archive =
            zip::ZipArchive::new(std::io::Cursor::new(wheel)).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        archive
            .by_name("nudenet/320n.onnx")
            .map_err(|e| e.to_string())?
            .take(12150159)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        // This pinned graph uses no IR 10 features. WinML on Windows 11 accepts IR 9.
        if bytes.starts_with(&[8, 10]) {
            bytes[1] = 9;
        }
        if !checked(&bytes) {
            return Err(crate::t("Проверка модели не прошла.").into());
        }
        fs::write(&tmp, bytes)
            .and_then(|_| fs::rename(&tmp, &file))
            .map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map(|_| file)
}

pub(crate) fn project(r: Rect4, uv: [f32; 4], dst: [f32; 4], size: (u32, u32)) -> Option<Rect4> {
    let mut out = [0.; 4];
    for i in 0..4 {
        let j = i % 2;
        let width = (uv[j + 2] - uv[j]) as f64;
        if width <= 0. {
            return None;
        }
        let f = ((r[i] - uv[j] as f64) / width).clamp(0., 1.);
        let dim = if j == 0 { size.0 } else { size.1 };
        out[i] = ((dst[j] as f64 + f * (dst[j + 2] - dst[j]) as f64) / dim as f64).clamp(0., 1.);
    }
    (out[2] > out[0] && out[3] > out[1]).then_some(out)
}

fn area(r: Rect4) -> f64 {
    (r[2] - r[0]).max(0.) * (r[3] - r[1]).max(0.)
}
fn overlap(a: Rect4, b: Rect4) -> f64 {
    let common = area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    common / (area(a) + area(b) - common).max(1e-10)
}
fn boxes(data: &[f32], size: (u32, u32), threshold: f32) -> Result<Vec<Rect4>, String> {
    let n = if data.len() == 22 * 8400 { 8400 } else { 2100 };
    if data.len() != 22 * n || size.0 == 0 || size.1 == 0 {
        return Err(crate::t("Не удалось определить координаты.").into());
    }
    let scale = (if n == 8400 { 640. } else { 320. }) / size.0.max(size.1) as f64;
    let (w, h) = (size.0 as f64 * scale, size.1 as f64 * scale);
    let mut hits = vec![];
    for i in 0..n {
        let score = [2, 3, 4, 6, 14]
            .into_iter()
            .map(|k: usize| data[(4 + k) * n + i])
            .fold(0., f32::max);
        if score < threshold {
            continue;
        }
        let (x, y, dx, dy) = (
            data[i] as f64,
            data[n + i] as f64,
            data[2 * n + i] as f64 * 0.68,
            data[3 * n + i] as f64 * 0.68,
        );
        let r = [(x - dx) / w, (y - dy) / h, (x + dx) / w, (y + dy) / h].map(|v| v.clamp(0., 1.));
        if area(r) > 0. {
            hits.push((score, r))
        }
    }
    hits.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut result = vec![];
    for (_, r) in hits {
        if !result.iter().any(|&a| overlap(a, r) > 0.42) {
            result.push(r)
        }
    }
    Ok(result)
}
#[cfg(test)]
fn track(out: &mut Vec<BlurRegion>, r: Rect4, t: f64, span: f64) -> Result<(), String> {
    follow(out, r, t, span, 0., false);
    Ok(())
}
fn follow(out: &mut Vec<BlurRegion>, r: Rect4, t: f64, span: f64, start: f64, review: bool) {
    let end = (t + 0.34).min(span);
    // Keep a short overlapping trail when the subject moves instead of
    // expanding one rectangle over its entire path.
    for b in out.iter_mut().rev() {
        if b.at + b.length.unwrap_or_default() + 0.05 < t || overlap(b.rect, r) < 0.28 {
            continue;
        }
        let union = [
            b.rect[0].min(r[0]),
            b.rect[1].min(r[1]),
            b.rect[2].max(r[2]),
            b.rect[3].max(r[3]),
        ];
        if area(union) > area(r) * 1.65 {
            continue;
        }
        b.rect = union;
        b.length = Some((end - b.at).max(b.length.unwrap_or_default()));
        b.review &= review;
        return;
    }
    let at = (t - 0.22).max(start);
    out.push(BlurRegion {
        auto: true,
        review,
        feather: true,
        rect: r,
        at,
        length: Some(end - at),
        strength: 100.,
    });
}

#[derive(Default)]
struct Progress {
    decoder: std::sync::OnceLock<Decode>,
    decode_failed: AtomicBool,
    mode: Mode,
    device: AtomicUsize,
    stop: Arc<AtomicBool>,
    frames: AtomicUsize,
    reused: AtomicUsize,
}
pub(super) struct ScanOutput {
    pub(super) coverage: VisualCoverage,
    pub(super) zones: Vec<BlurRegion>,
}
type ScanResult = Result<ScanOutput, String>;

/// Use the depth selected in the editor, including Strict, with no quiet
/// downgrade. Keeping previous authored masks is handled by the caller.
pub(super) fn analyze_for_director(e: Edit, mode: Mode, stop: Arc<AtomicBool>) -> ScanResult {
    let progress = Arc::new(Progress { stop, mode, ..Default::default() });
    scan(e, &progress, crate::store::models_dir())
}

// Keep WinML and its apartment on one thread for the process lifetime.
// Reinitializing WinML between clips can crash inside the native runtime.
type BlurJob = Box<dyn FnOnce() + Send>;
static BLUR_WORKER: std::sync::OnceLock<mpsc::Sender<BlurJob>> = std::sync::OnceLock::new();

fn on_blur_worker<R: Send + 'static>(
    task: impl FnOnce() -> R + Send + 'static,
) -> Result<R, &'static str> {
    let worker = BLUR_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<BlurJob>();
        std::thread::spawn(move || {
            let _runtime = Apartment::open();
            for job in rx {
                job();
            }
        });
        tx
    });
    let (reply, rx) = mpsc::channel();
    let error = crate::t("Проверка прервалась.");
    worker
        .send(Box::new(move || {
            // Drop this task's model sessions before releasing the caller's slot.
            let result = task();
            let _ = reply.send(result);
        }))
        .map_err(|_| error)?;
    rx.recv().map_err(|_| error)
}

#[test]
fn blur_worker_survives_changes_of_caller_and_reply_type() {
    let first = on_blur_worker(|| std::thread::current().id()).unwrap();
    assert_ne!(first, std::thread::current().id());
    let same_worker = std::thread::spawn(move || {
        on_blur_worker(move || std::thread::current().id() == first).unwrap()
    });
    assert!(same_worker.join().unwrap());
}

fn scan(e: Edit, progress: &Arc<Progress>, dir: PathBuf) -> ScanResult {
    crate::store::require_neural()?;
    if dir == crate::store::models_dir() && (!dir.join("nudenet-320n-ir9.onnx").is_file()
        || (progress.mode!=Mode::Quick && !dir.join("nudenet-640m-ir9.onnx").is_file())) {
        return Err(crate::t("Установи NudeNet 320 в «Настройки → Нейросети». Для точного и строгого режимов нужна также NudeNet 640.").into());
    }
    if progress.stop.load(Relaxed) || VisualCoverage::capture(&e,progress.mode).is_none() {
        return Err(crate::t("Исходник недоступен или границы отрезка некорректны.").into());
    }
    let cache = if dir == crate::store::models_dir() { crate::store::cache_dir() } else { dir.clone() }.join(progress.mode.cache_family());
    let large = if progress.mode != Mode::Quick {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Some(large_model(&dir, &progress.stop)?)
    } else {
        None
    };
    let path = model(dir, &progress.stop)?;
    // Reserve on the caller before submitting to the serial WinML worker.
    // The caller can already own a slot and waits for the reply below.
    let _ai = crate::performance::acquire_ai(&progress.stop)?;
    let progress = Arc::clone(progress);
    on_blur_worker(move || {
        if progress.stop.load(Relaxed) {
            return Err(crate::t("Проверка отменена.").into());
        }
        crate::store::require_neural()?;
        let mut detector = Detector::load(&path)
            .map_err(|err| crate::tf!("Windows не смогла открыть модель: {err}"))?;
        let mut verifier = large.as_deref().map(Detector::load).transpose()
            .map_err(|err| crate::tf!("Windows не открыла модель 640: {err}"))?;
        scan_video(e, &progress, &mut detector, verifier.as_mut(), &cache)
    })?
}

const BASE_OUTPUT: usize = 22 * 2100;
const FRAME_BYTES: usize = 320 * 320 * 3;
// Preserve the final fractional sample instead of rounding it away. The
// filter still consumes real decoded frames; no tail padding is allowed.
const FULL: &str =
    "fps=6:round=up:start_time=0:eof_action=pass,scale=320:320:force_original_aspect_ratio=decrease,pad=320:320:0:0:black";
fn views(size: (u32, u32)) -> (String, Vec<Rect4>) {
    let (w, h) = (size.0 as f64, size.1 as f64);
    let ratio = w.min(h) / w.max(h);
    if !(0.0..0.90).contains(&ratio) || ratio == 0. {
        return (FULL.into(), vec![]);
    }
    let (windows, scale, far) = if w > h {
        (
            vec![[0., 0., ratio, 1.], [1. - ratio, 0., 1., 1.]],
            "scale=-1:320",
            "iw-320:0",
        )
    } else {
        (
            vec![[0., 0., 1., ratio], [0., 1. - ratio, 1., 1.]],
            "scale=320:-1",
            "0:ih-320",
        )
    };
    let filter = format!(
        "fps=6:round=up:start_time=0:eof_action=pass,split[f][s];[f]scale=320:320:force_original_aspect_ratio=decrease,pad=320:320:0:0:black,format=rgb24,setsar=1[base];[s]{scale},format=rgb24,setsar=1,split[a][b];[a]crop=320:320:0:0[left];[b]crop=320:320:{far}[right];[base][left][right]vstack=inputs=3"
    );
    (filter, windows)
}
fn scan_view(size: (u32, u32), mode: Mode) -> (String, Vec<Rect4>) {
    if mode == Mode::Quick {
        return views(size);
    }
    let full = FULL.replace("320", "640");
    let filter = full.replacen("fps=6:", &format!("fps={}:", mode.sample_hz()), 1);
    (filter, vec![])
}

fn restore_tile(r: Rect4, window: Rect4) -> Rect4 {
    std::array::from_fn(|i| {
        let a = i % 2;
        window[a] + r[i] * (window[a + 2] - window[a])
    })
}

#[test]
fn edge_coordinates() {
    let (_, tiles) = views((1920, 1080));
    assert_eq!(
        restore_tile([0., 0., 1., 1.], tiles[1]),
        [0.4375, 0., 1., 1.]
    );
    let (_, tiles) = views((1080, 1920));
    assert_eq!(
        restore_tile([0., 0., 1., 1.], tiles[1]),
        [0., 0.4375, 1., 1.]
    );
    assert!(views((512, 512)).1.is_empty());
}

const CHUNK: f64 = 30.;
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Sample {
    hits: Vec<(Rect4, bool)>,
    signature: Vec<u8>,
}
type Samples = Vec<Sample>;
fn signature(rgb: &[u8], size: (u32, u32)) -> Vec<u8> {
    let side = size.0.max(size.1) as usize;
    let w = 320 * size.0 as usize / side;
    let h = 320 * size.1 as usize / side;
    (0..256)
        .map(|i| {
            let j = 3 * ((i / 16 * 2 + 1) * h / 32 * 320 + (i % 16 * 2 + 1) * w / 32);
            ((rgb[j] as u16 + 2 * rgb[j + 1] as u16 + rgb[j + 2] as u16) / 4) as u8
        })
        .collect()
}
fn hard_cut(a: &[u8], b: &[u8]) -> bool {
    a.len() == 256
        && b.len() == 256
        && a.iter()
            .zip(b)
            .map(|(&x, &y)| x.abs_diff(y) as usize)
            .sum::<usize>()
            > 256 * 39
}
fn bridge(last: &[(Rect4, f64)], r: Rect4, t: f64) -> Option<(Rect4, f64)> {
    last.iter()
        .copied()
        .filter(|(a, time)| t - *time <= 0.68 && overlap(*a, r) > 0.12)
        .max_by(|a, b| overlap(a.0, r).total_cmp(&overlap(b.0, r)))
}

fn cache_key(e: &Edit, mode: Mode) -> Result<String, String> {
    let meta = fs::metadata(&e.path).map_err(|err| err.to_string())?;
    let time = meta.modified().map_err(|err| err.to_string())?;
    let mut key = format!("{}|{}|{:?}|{:?}|{}|{}",e.path,meta.len(),time,e.size,e.a.to_bits(),HASH);
    if mode == Mode::Strict {
        key.push_str("|focused-v1:");
        key.push_str(&super::analysis_scope::visual_layout_key(e));
    }
    Ok(format!("{:x}", Sha256::digest(key)))
}
fn valid_chunk(samples: &Samples, duration: f64, hz: u32) -> bool {
    !samples.is_empty()
        && samples.len() == sample_count(duration,hz)
        && samples.iter().all(|s| {
            s.signature.len() == 256
                && s.hits
                    .iter()
                    .all(|(r, _)| area(*r) > 0. && r.iter().all(|v| (0.0..=1.).contains(v)))
        })
}
fn scan_video(
    mut e: Edit,
    progress: &Progress,
    detector: &mut Detector,
    mut verifier: Option<&mut Detector>,
    cache: &std::path::Path,
) -> ScanResult {
    let span = e.span();
    if !span.is_finite() || span <= 0. {
        return Err(crate::t("Проверь границы видео.").into());
    }
    let rate=progress.mode.sample_hz();
    let hz = f64::from(rate);
    let coverage=VisualCoverage::capture(&e,progress.mode)
        .ok_or(crate::t("Не удалось подтвердить версию исходного файла."))?;
    let root = cache.join(cache_key(&e, progress.mode)?);
    fs::create_dir_all(&root).map_err(|err| crate::tf!("Не удалось сохранить анализ: {err}"))?;
    let mut out = vec![];
    let mut offset = 0.;
    let mut checked=0usize;
    let size = e.out_size();
    let mut pending: Vec<BlurRegion> = Vec::new();
    let mut scene = None;
    let mut previous = Vec::new();
    let mut shot = 0.;
    let mut history: Vec<(Rect4, f64)> = vec![];
    while offset < span {
        if progress.stop.load(Relaxed) {
            return Err(crate::t("Проверка отменена.").into());
        }
        let remaining = span - offset;
        let duration = if remaining < CHUNK + 1. / hz {
            remaining
        } else {
            CHUNK
        };
        let base = (offset * hz) as usize;
        let file = root.join(format!("{base}-{}.json", duration.to_bits()));
        let cached = fs::File::open(&file).ok()
            .filter(|f|f.metadata().is_ok_and(|m|m.len()<=8*1024*1024))
            .and_then(|f| serde_json::from_reader::<_,Samples>(std::io::BufReader::new(f)).ok())
            .filter(|v| valid_chunk(v, duration, rate));
        crate::store::require_neural()?;
        let samples = if let Some(v) = cached {
            progress.reused.fetch_add(v.len(), Relaxed);
            v
        } else {
            let v = scan_chunk(
                &e,
                progress,
                detector,
                verifier.as_deref_mut(),
                offset,
                duration,
            )?;
            if !valid_chunk(&v,duration,rate) || !coverage.matches_input(&e,progress.mode) {
                return Err(crate::t("Не подтверждено покрытие отрезка или изменился исходник.").into());
            }
            // A disk error prevents reuse next time, not applying a finished
            // scan. Nothing trusts the uncommitted or partial entry.
            if crate::store::write_json(&file, &v).is_ok(){crate::storage::remember(&file);}
            v
        };
        checked=checked.checked_add(samples.len()).ok_or(crate::t("Слишком длинная проверка."))?;
        for (i, sample) in samples.into_iter().enumerate() {
            let t = offset + i as f64 / hz;
            let source_at=e.a+t;
            e.select_scene(source_at);
            let cut = hard_cut(&previous, &sample.signature);
            previous = sample.signature;
            let changed_shot=scene.is_none_or(|old| !e.same_camera_shot(old,e.scene));
            scene=Some(e.scene);
            if changed_shot || cut {
                shot = t;
                history.clear();
                for b in &mut pending {
                    b.length = Some(b.length.unwrap().min(t - b.at));
                }
                out.append(&mut pending);
            }
            let mut j = 0;
            while j < pending.len() {
                if pending[j].at + pending[j].length.unwrap_or_default() + 0.36 < t {
                    out.push(pending.remove(j));
                } else {
                    j += 1;
                }
            }
            let layout = crate::edit::studio::render::Scene::new(&e,source_at,(size.0 as usize,size.1 as usize),true);
            history.retain(|(_, time)| t - *time <= 0.68);
            let mut current = vec![];
            for (r, review) in sample.hits {
                for rect in layout.project(r,0.) {
                        if let Some((old, time)) = bridge(&history, rect, t) {
                            let steps = ((t - time) * 12.).round() as usize;
                            for k in 1..steps {
                                let f = k as f64 / steps as f64;
                                let inter =
                                    std::array::from_fn(|j| old[j] + (rect[j] - old[j]) * f);
                                follow(
                                    &mut pending,
                                    inter,
                                    time + f * (t - time),
                                    span,
                                    shot,
                                    review,
                                );
                            }
                        }
                        follow(&mut pending, rect, t, span, shot, review);
                        current.push((rect, t));
                }
            }
            history.retain(|(r, _)| !current.iter().any(|(c, _)| overlap(*r, *c) > 0.12));
            history.extend(current);
            progress.frames.fetch_max(base + i + 1, Relaxed);
        }
        offset += duration;
    }
    out.append(&mut pending);
    // A single unconfirmed flash is often a face or a prop. Strict mode
    // deliberately preserves even these for manual inspection.
    if progress.mode == Mode::Accurate {
        out.retain(|b| !b.review || b.length.unwrap_or_default() > 0.56001 || span <= 0.56);
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    if progress.stop.load(Relaxed) || !coverage.matches_input(&e,progress.mode) {
        return Err(crate::t("Проверка отменена или исходник изменился.").into());
    }
    let coverage=coverage.confirm(checked).ok_or(crate::t("Отрезок проверен не полностью."))?;
    Ok(ScanOutput {coverage,zones:out})
}

fn downsample(buf: &[u8]) -> Vec<u8> {
    let mut out = vec![0; FRAME_BYTES];
    for (i, pixel) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let j = (i / 320 * 1280 + i % 320 * 2) * 3;
        for c in 0..3 {
            pixel[c] = ((buf[j + c] as u16
                + buf[j + 3 + c] as u16
                + buf[j + 1920 + c] as u16
                + buf[j + 1923 + c] as u16)
                / 4) as u8;
        }
    }
    out
}
fn detail_crop(buf: &[u8], size: (u32, u32), r: Rect4) -> Option<(Vec<u8>, Rect4)> {
    let scale = 640. / size.0.max(size.1) as f64;
    let w = (size.0 as f64 * scale).floor();
    let h = (size.1 as f64 * scale).floor();
    let side = (((r[2] - r[0]) * w).max((r[3] - r[1]) * h) * 2.1)
        .max(160.)
        .min(w.min(h))
        .floor();
    if side < 64. {
        return None;
    }
    let left = (((r[0] + r[2]) * w - side) / 2.)
        .clamp(0., w - side)
        .floor();
    let top = (((r[1] + r[3]) * h - side) / 2.)
        .clamp(0., h - side)
        .floor();
    let window = [left / w, top / h, (left + side) / w, (top + side) / h];
    let view = image::RgbImage::from_raw(640, 640, buf.to_vec())?;
    let crop = image::imageops::crop_imm(&view, left as u32, top as u32, side as u32, side as u32);
    Some((
        image::imageops::resize(
            &crop.to_image(),
            640,
            640,
            image::imageops::FilterType::Triangle,
        )
        .into_raw(),
        window,
    ))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decode {
    Cpu,
    D3d,
    Cuda,
    Qsv,
    CudaScale,
    QsvScale,
}
impl Decode {
    fn device(self)->Option<String> {
        let card = crate::performance::encoder_target();
        match self {
            Self::Cuda | Self::CudaScale => card.nvenc.map(|id|id.to_string()),
            Self::D3d => card.index.map(|id|id.to_string()),
            _ => None,
        }
    }
    fn args(self) -> Vec<&'static str> {
        match self {
            Self::Cpu => vec![],
            Self::D3d => vec!["-hwaccel", "d3d11va"],
            Self::Cuda => vec!["-hwaccel", "cuda"],
            Self::Qsv => vec!["-hwaccel", "qsv", "-hwaccel_output_format", "nv12"],
            Self::CudaScale => vec!["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"],
            Self::QsvScale => vec!["-hwaccel", "qsv", "-hwaccel_output_format", "qsv"],
        }
    }
    fn filter(self, normal: &str, size: (u32, u32), hz: u32) -> String {
        let scale = match self {
            Self::CudaScale => "scale_cuda",
            Self::QsvScale => "scale_qsv",
            _ => return normal.into(),
        };
        let h = 640u64 * size.1 as u64 / size.0.max(1) as u64;
        format!(
            "fps={hz}:round=up:start_time=0:eof_action=pass,{scale}=w=640:h={h}:format=nv12,hwdownload,format=nv12,pad=640:640:0:0:black"
        )
    }
}
fn similar(a: &[u8], b: &[u8]) -> bool {
    !a.is_empty()
        && a.len() == b.len()
        && a.chunks(12288).zip(b.chunks(12288)).all(|(a, b)| {
            a.iter()
                .zip(b)
                .step_by(23)
                .map(|(&x, &y)| x.abs_diff(y) as usize)
                .sum::<usize>()
                <= a.len().div_ceil(23) * 2
        })
}
// All candidates produce the same two seconds. A slower probe cannot win,
// but timing out a plain decoder says nothing about its on-device scaler.
const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(4);

fn probe_budget(best: std::time::Duration) -> std::time::Duration {
    best.min(PROBE_LIMIT)
}

fn decoder_failed(elapsed: std::time::Duration, limit: std::time::Duration, empty: bool) -> bool {
    empty && (elapsed < limit || limit == PROBE_LIMIT)
}

#[test]
fn decode_probe_keeps_scalers_available_after_a_slow_trial() {
    use std::time::Duration as D;
    for ms in [1, 25, 167, 750, 1500, 3999, 4000, 6100] {
        let best = D::from_millis(ms);
        let budget = probe_budget(best);
        assert!(budget <= PROBE_LIMIT);
        assert!(!decoder_failed(budget, budget, false));
        assert!(decoder_failed(budget / 2, budget, true));
        if best < PROBE_LIMIT {
            assert!(!faster(best, budget));
            assert!(!decoder_failed(budget + D::from_millis(8), budget, true));
        } else {
            assert_eq!(budget, PROBE_LIMIT);
            assert!(decoder_failed(budget, budget, true));
        }
    }
}

fn choose_decode(e: &Edit, progress: &Progress, normal: &str, offset: f64) -> Decode {
    use Decode::*;
    if !crate::performance::decode() || e.span() - offset < 15. {
        return Cpu;
    }
    let start = (e.a + offset).to_string();
    let hz = progress.mode.sample_hz();
    let probe_frames = (2 * hz).to_string();
    let probe = |mode: Decode, limit: std::time::Duration| {
        let device = mode.device();
        let mut args = mode.args();
        if let Some(ref id) = device {args.extend(["-hwaccel_device",id.as_str()]);}
        let vf = mode.filter(normal, e.size, hz);
        args.extend([
            "-ss",
            &start,
            "-t",
            "2",
            "-i",
            &e.path,
            "-an",
            "-vf",
            &vf,
            "-frames:v",
            &probe_frames,
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        let now = std::time::Instant::now();
        let Ok(mut child) = crate::ff::spawn_analysis(&args) else {
            return (now.elapsed(), vec![]);
        };
        let mut pipe = child.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes).ok().map(|_| bytes)
        });
        let success = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if now.elapsed() < limit && !progress.stop.load(Relaxed) => {
                    std::thread::sleep(std::time::Duration::from_millis(8))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let bytes = reader.join().ok().flatten().unwrap_or_default();
        (now.elapsed(), if success { bytes } else { vec![] })
    };
    let (mut best, reference) = probe(Cpu, PROBE_LIMIT);
    if reference.is_empty() {
        return Cpu;
    }
    let mut selected = Cpu;
    let (w, h) = (e.size.0 as u64, e.size.1 as u64);
    let can_scale = !crate::performance::gaming() && progress.mode != Mode::Quick && w >= h && h > 0 && 640 * h % (2 * w) == 0;
    let mut no_cuda = false;
    let mut no_qsv = false;
    let preferred = crate::performance::encoder_target().codec;
    for candidate in [D3d, Cuda, Qsv, CudaScale, QsvScale] {
        if matches!(candidate,Cuda|CudaScale) && preferred.is_some_and(|c|c!="h264_nvenc")
            || matches!(candidate,Qsv|QsvScale) && preferred.is_some_and(|c|c!="h264_qsv") {continue;}
        if (candidate == CudaScale && no_cuda) || (candidate == QsvScale && no_qsv) {
            continue;
        }
        if progress.stop.load(Relaxed) {
            break;
        }
        if matches!(candidate, CudaScale | QsvScale) && !can_scale {
            continue;
        }
        let limit = probe_budget(best);
        let (time, data) = probe(candidate, limit);
        if candidate == Cuda {
            no_cuda = decoder_failed(time, limit, data.is_empty());
        }
        if candidate == Qsv {
            no_qsv = decoder_failed(time, limit, data.is_empty());
        }
        #[cfg(test)]
        eprintln!(
            "decode {candidate:?} {time:?} limit={limit:?} valid={}",
            similar(&reference, &data)
        );
        if faster(best, time) && similar(&reference, &data) {
            selected = candidate;
            best = time
        }
    }
    #[cfg(test)]
    eprintln!("selected decoder {selected:?} {best:?}");
    selected
}
fn scan_chunk(
    e: &Edit,
    progress: &Progress,
    detector: &mut Detector,
    mut verifier: Option<&mut Detector>,
    offset: f64,
    span: f64,
) -> Result<Samples, String> {
    let (normal, _) = scan_view(e.size, progress.mode);
    let mode = if progress.decode_failed.load(Relaxed) || !crate::performance::decode() {
        Decode::Cpu
    } else {
        *progress
            .decoder
            .get_or_init(|| choose_decode(e, progress, &normal, offset))
    };
    if progress.stop.load(Relaxed) {
        return Err(crate::t("Проверка отменена.").into());
    }
    let result = decode_chunk(
        e,
        progress,
        detector,
        verifier.as_deref_mut(),
        offset,
        span,
        mode,
    );
    if result.is_err() && mode != Decode::Cpu && !progress.stop.load(Relaxed) && crate::store::neural() {
        progress.decode_failed.store(true, Relaxed);
        return decode_chunk(e, progress, detector, verifier, offset, span, Decode::Cpu);
    }
    result
}
fn pack_rgb(rgb: &[u8], image: &mut [f32]) {
    let plane = rgb.len() / 3;
    for (i, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            image[c * plane + i] = pixel[c] as f32 / 255.;
        }
    }
}
struct Prepared {
    buf: Vec<u8>,
    sig: Vec<u8>,
}
struct Batch {
    frames: Vec<Prepared>,
    tensor: Vec<f32>,
}
fn read_batch(
    pipe: &mut impl Read,
    bytes: usize,
    detailed: bool,
    size: (u32, u32),
) -> std::io::Result<Batch> {
    let mut frames = Vec::with_capacity(2);
    let mut tensor = Vec::with_capacity(2 * FRAME_BYTES);
    for _ in 0..2 {
        let mut buf = vec![0; bytes];
        if pipe.read(&mut buf[..1])? == 0 {
            break;
        }
        pipe.read_exact(&mut buf[1..])?;
        let small;
        let rgb = if detailed {
            small = downsample(&buf);
            &small[..]
        } else {
            &buf[..FRAME_BYTES]
        };
        let sig = signature(rgb, size);
        let start = tensor.len();
        tensor.resize(start + FRAME_BYTES, 0.);
        pack_rgb(rgb, &mut tensor[start..]);
        frames.push(Prepared { buf, sig });
    }
    Ok(Batch { frames, tensor })
}
fn decode_chunk(
    e: &Edit,
    progress: &Progress,
    detector: &mut Detector,
    mut verifier: Option<&mut Detector>,
    offset: f64,
    span: f64,
    mode: Decode,
) -> Result<Samples, String> {
    let start = (e.a + offset).to_string();
    let duration = span.to_string();
    let detailed = progress.mode != Mode::Quick;
    let rate = progress.mode.sample_hz();
    let hz = f64::from(rate);
    let (filter, tiles) = scan_view(e.size, progress.mode);
    let filter = mode.filter(&filter, e.size, rate);
    let device = mode.device();
    let mut args = mode.args();
    if let Some(ref id) = device {args.extend(["-hwaccel_device",id.as_str()]);}
    if e.a + offset > 0. {
        args.extend(["-ss", start.as_str()]);
    }
    args.extend([
        "-t", &duration, "-i", &e.path, "-an", "-vf", &filter, "-pix_fmt", "rgb24", "-f",
        "rawvideo", "pipe:1",
    ]);
    let mut child = crate::ff::spawn_analysis(&args).map_err(|e| e.to_string())?;
    let result = (|| {
        let mut pipe = child.stdout.take().unwrap();
        let bytes = FRAME_BYTES * (if detailed { 4 } else { 1 + tiles.len() });
        let size = e.size;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            loop {
                let b = read_batch(&mut pipe, bytes, detailed, size);
                let done = b.as_ref().map_or(true, |v| v.frames.len() < 2);
                if tx.send(b).is_err() || done {
                    break;
                }
            }
        });
        let mut image = vec![0f32; FRAME_BYTES];
        let mut out: Samples = vec![];
        let mut previous = Vec::new();
        let mut previous_focus = None;
        let mut n = 0;
        let strict = progress.mode == Mode::Strict;
        let mut pipe_activity=std::time::Instant::now();
        loop {
            if progress.stop.load(Relaxed) { break; }
            crate::store::require_neural()?;
            let batch=match rx.recv_timeout(std::time::Duration::from_millis(120)) {
                Ok(batch)=>batch,
                Err(mpsc::RecvTimeoutError::Disconnected)=>break,
                Err(mpsc::RecvTimeoutError::Timeout) if pipe_activity.elapsed()<std::time::Duration::from_secs(30)=>continue,
                Err(mpsc::RecvTimeoutError::Timeout)=>return Err(crate::t("Чтение кадров остановилось. Отрезок не проверен.").into()),
            };
            let Batch { frames, tensor } = batch.map_err(|e| e.to_string())?;
            let repeated = frames.iter().enumerate().all(|(k,f)| f.buf == previous
                && (!strict || super::blur_focus::focus(e,e.a+offset+(n+k) as f64/hz) == previous_focus));
            let outputs = if repeated {
                vec![]
            } else {
                detector.base_pass(&tensor, progress)?
            };
            for (k, Prepared { buf, sig }) in frames.into_iter().enumerate() {
                if progress.stop.load(Relaxed) {
                    break;
                }
                let mut predict = |detector: &mut Detector, rgb: &[u8]| {
                    image.resize(rgb.len(), 0.);
                    pack_rgb(rgb, &mut image);
                    detector
                        .predict(&image, progress)
                        .map_err(|e| e.to_string())
                };
                let t = n as f64 / hz;
                if n >= sample_count(span,rate) {
                    continue;
                }

                let focus = if strict { super::blur_focus::focus(e,e.a+offset+t) } else { None };
                if buf == previous && focus == previous_focus {
                    out.push(out.last().unwrap().clone());
                    n += 1;
                    progress.frames.store((offset * hz) as usize + n, Relaxed);
                    continue;
                }
                let base = &outputs[k * BASE_OUTPUT..(k + 1) * BASE_OUTPUT];
                let mut hits = vec![];
                if detailed {
                    let candidates = boxes(base, e.size, 0.045)?;
                    let recent = out.last().is_some_and(|s| !s.hits.is_empty());
                    if strict || recent || !candidates.is_empty() || n % 3 == 0 {
                        let large = verifier.as_deref_mut().ok_or(crate::t("Модель 640 недоступна"))?;
                        let data = predict(large, &buf)?;
                        let sure = boxes(&data, e.size, 0.5)?;
                        let threshold = if strict { 0.22 } else { 0.40 };
                        for r in boxes(&data, e.size, threshold)? {
                            let confirmed = sure.iter().any(|&v| overlap(v, r) > 0.42)
                                && candidates.iter().any(|&v| overlap(v, r) > 0.15);
                            hits.push((r, !confirmed));
                        }
                        // A small region rendered as the whole output can be missed by both
                        // full-frame passes. Inspect that view even without a base candidate.
                        if let Some((crop, crop_size, window)) = focus.and_then(|r|super::blur_focus::crop(&buf,e.size,r)) {
                            let focused = predict(large,&crop)?;
                            for r in boxes(&focused,crop_size,0.26)? {
                                let rect=restore_tile(r,window);
                                if !hits.iter().any(|&(v,_)|overlap(v,rect)>0.42) {
                                    hits.push((rect,true));
                                }
                            }
                        }
                        // Verify small borderline regions at higher magnification.
                        for r in candidates.iter().take(2) {
                            if hits.iter().any(|&(v, _)| overlap(v, *r) > 0.2) || area(*r) > 0.22 {
                                continue;
                            }
                            if let Some((crop, window)) = detail_crop(&buf, e.size, *r) {
                                for found in boxes(
                                    &predict(large, &crop)?,
                                    (640, 640),
                                    if strict { 0.34 } else { 0.52 },
                                )? {
                                    let region = restore_tile(found, window);
                                    if overlap(region, *r) > 0.18
                                        && !hits.iter().any(|&(v, _)| overlap(v, region) > 0.42)
                                    {
                                        hits.push((region, true));
                                    }
                                }
                            }
                        }
                    }
                } else {
                    hits = boxes(base, e.size, 0.30)?
                        .into_iter()
                        .map(|r| (r, true))
                        .collect();
                    if !hits.is_empty() {
                        for (window, rgb) in tiles
                            .iter()
                            .zip(buf[FRAME_BYTES..].chunks_exact(FRAME_BYTES))
                        {
                            for r in boxes(&predict(detector, rgb)?, (320, 320), 0.18)? {
                                let region = restore_tile(r, *window);
                                if !hits.iter().any(|&(v, _)| overlap(v, region) > 0.42) {
                                    hits.push((region, true));
                                }
                            }
                        }
                    }
                }
                out.push(Sample {
                    hits,
                    signature: sig,
                });
                previous = buf;
                previous_focus = focus;
                n += 1;
                progress.frames.store((offset * hz) as usize + n, Relaxed);
            }
            pipe_activity=std::time::Instant::now();
        }
        if progress.stop.load(Relaxed) {
            return Err(crate::t("Проверка отменена.").into());
        }
        if !valid_chunk(&out,span,rate) {
            return Err(crate::t("Не удалось проверить последние кадры отрывка. Старые области сохранены.").into());
        }
        Ok(out)
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if result.is_ok() && !status.success() {
        return Err(crate::t("Ошибка чтения видео.").into());
    }
    result
}

fn clock(seconds: f64) -> String {
    let s = seconds.round() as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

struct Job {
    rx: mpsc::Receiver<ScanResult>,
    progress: Arc<Progress>,
    intent: VisualCoverage,
    stamp: String,
    path: String,
    span: f64,
    started: std::time::Instant,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Scan {
    mode: Mode,
    job: Option<Job>,
    message: String,
}

impl Scan {
    pub(super) fn requested_mode(&self)->Mode { self.mode }
    pub(super) fn is_running(&self)->bool { self.job.is_some() }
}

impl EditorUi {
    pub(super) fn poll_auto_blur(&mut self) {
        if self.is_exporting() {
            return;
        }
        let Some(job) = self.auto_blur.job.as_ref() else {
            return;
        };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(crate::t("Проверка прервалась.").into()),
        };
        let job = self.auto_blur.job.take().unwrap();
        self.auto_blur.message = if job.progress.stop.load(Relaxed) {
            crate::t("Проверка остановлена. Запусти снова, чтобы продолжить.").into()
        } else if self.e.path != job.path || super::stamp(&self.e) != job.stamp || !job.intent.matches_input(&self.e,job.progress.mode) {
            crate::t("Монтаж изменился. Запусти проверку заново.").into()
        } else {
            match result {
                Err(msg) => msg,
                Ok(ScanOutput {coverage,zones}) if coverage.is_current(&self.e,job.progress.mode) => {
                    self.blur_drag = None;
                    self.line_drag = None;
                    self.track_drag = None;
                    self.commit_step();
                    let mut new_index = vec![None; self.e.blurs.len()];
                    let mut next = 0;
                    let mut current = 0;
                    self.e.blurs.retain(|b| {
                        let keep = !b.auto;
                        if keep {
                            new_index[next] = Some(current);
                            current += 1;
                        }
                        next += 1;
                        keep
                    });
                    self.e.studio.remap_blurs(&new_index);
                    use crate::edit::VideoTrack;
                    self.e.track_order.retain_mut(|t| {
                        if let VideoTrack::Blur(i) = t {
                            let Some(Some(j)) = new_index.get(*i) else {
                                return false;
                            };
                            *i = *j;
                        }
                        true
                    });
                    if let Some(Layer::Blur(i)) = self.e.layer {
                        self.e.layer = new_index.get(i).copied().flatten().map(Layer::Blur);
                    }
                    let first = self.e.blurs.len();
                    let count = zones.len();
                    if count > 0 { crate::logo::job_scenes::shield(); }
                    self.e.blurs.extend(zones);
                    self.e.visual_coverage=Some(coverage);
                    if count > 0 && self.tool == super::BLUR_TOOL {
                        self.select_overlay(Layer::Blur(first));
                        self.jump_overlay(Layer::Blur(first), false);
                    }
                    self.commit_step();
                    if count == 0 {
                        crate::tf!("{}: в этом отрезке модель ничего не отметила. Перед экспортом просмотри клип полностью.",job.progress.mode.label())
                    } else {
                        crate::tf!("{}: добавлено областей {count}. Проверь границы и просмотри клип целиком.",job.progress.mode.label())
                    }
                }
                Ok(_) => crate::t("Исходник или режим изменился. Результат не применён.").into(),
            }
        };
    }
    pub(super) fn auto_blur_ui(&mut self, ui: &mut Ui, p: &Pal) {
        if let Some(job) = &self.auto_blur.job {
            let n = job.progress.frames.load(Relaxed);
            let hz = f64::from(job.progress.mode.sample_hz());
            let f = (n as f64 / (job.span * hz)).min(1.) as f32;
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(f)
                        .desired_width(150.)
                        .text(if n == 0 {
                            crate::t("Подготовка…").into()
                        } else {
                            format!("{:.0}%", f * 100.)
                        }),
                );
                if w::button(ui, p, "Остановить", Kind::Soft).clicked() {
                    job.progress.stop.store(true, Relaxed);
                }
            });
            let reused = job.progress.reused.load(Relaxed);
            let fresh = n.saturating_sub(reused);
            let mut info = crate::tf!("Проверено {} из {}", clock(n as f64 / hz), clock(job.span));
            info += match job.progress.device.load(Relaxed) {
                GPU => crate::t(" · Видеокарта"),
                CPU => crate::t(" · Процессор"),
                BENCHMARK => crate::t(" · Проверяю GPU…"),
                FALLBACK => crate::t(" · Процессор (видеокарта недоступна)"),
                _ => "",
            };
            if job.progress.decode_failed.load(Relaxed) {
                info += crate::t(" · Чтение на процессоре после сбоя GPU");
            } else if let Some(mode) = job.progress.decoder.get() {
                info += match mode {
                    Decode::Cpu => crate::t(" · Чтение на CPU"),
                    Decode::CudaScale | Decode::QsvScale => crate::t(" · Чтение и масштаб на GPU"),
                    _ => crate::t(" · Чтение на GPU"),
                };
            }
            if fresh as f64 >= 2. * hz {
                let left = (job.span * hz - n as f64).max(0.) * job.started.elapsed().as_secs_f64()
                    / fresh as f64;
                info += &crate::tf!(" · Осталось ≈ {}", clock(left));
            }
            if reused > 0 {
                info += &crate::tf!(" · Из кэша {}", clock(reused as f64 / hz));
            }
            w::wrap(ui, p, info, w::T_HINT, true);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(150));
        } else {
            let modes = [Mode::Quick, Mode::Accurate, Mode::Strict];
            let mut index = modes
                .iter()
                .position(|m| *m == self.auto_blur.mode)
                .unwrap();
            w::seg(
                ui,
                p,
                "moderation_mode",
                &["Быстрый", "Точный", "Строгий"],
                &mut index,
            );
            if self.auto_blur.mode!=modes[index] {
                self.auto_blur.message.clear();
            }
            self.auto_blur.mode = modes[index];
            w::wrap(
                ui,
                p,
                match modes[index] {
                    Mode::Quick => crate::t("Предварительная проверка · 12 МБ"),
                    Mode::Accurate => crate::t("Для фильмов и сериалов · две модели, 111 МБ"),
                    Mode::Strict => {
                        crate::t("До 15 кадров/с, две модели и дополнительная проверка увеличенной области. Дольше, возможны ложные срабатывания · 111 МБ")
                    }
                },
                w::T_HINT,
                true,
            );
            if self.e.blurs.iter().any(|b| b.auto) {
                w::wrap(
                    ui,
                    p,
                    crate::t("Новый анализ заменит дорожку 18+ вместе с правками. Ручные области останутся."),
                    w::T_HINT,
                    true,
                );
            }
            let valid = self.e.span().is_finite() && self.e.span() >= 0.01;
            if w::button_dim(
                ui,
                p,
                "Авторазмытие 18+",
                Kind::Soft,
                valid && !self.is_exporting() && !self.director.running(),
                false,
            )
            .clicked()
            {
                self.commit_step();
                let (tx, rx) = mpsc::channel();
                let progress = Arc::new(Progress {
                    mode: self.auto_blur.mode,
                    ..Default::default()
                });
                let e = self.e.clone();
                let Some(intent)=VisualCoverage::capture(&e,progress.mode) else {
                    self.auto_blur.message=crate::t("Исходник недоступен. Старые области сохранены.").into();
                    return;
                };
                let ctx = ui.ctx().clone();
                self.auto_blur = Scan {
                    mode: progress.mode,
                    job: Some(Job {
                        rx,
                        progress: progress.clone(),
                        intent,
                        stamp: super::stamp(&e),
                        path: e.path.clone(),
                        span: e.span(),
                        started: std::time::Instant::now(),
                    }),
                    message: String::new(),
                };
                std::thread::spawn(move || {
                    let _ = tx.send(scan(e, &progress, crate::store::models_dir()));
                    ctx.request_repaint();
                });
            }
            if !valid {
                w::wrap(ui, p, crate::t("Выбери отрывок для проверки."), w::T_HINT, true);
            }
        }
        let mut ids: Vec<_> = self
            .e
            .blurs
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.auto.then_some(i))
            .collect();
        if !ids.is_empty() {
            ids.sort_by(|&a, &b| self.e.blurs[a].at.total_cmp(&self.e.blurs[b].at));
            let pos = ids
                .iter()
                .position(|&i| self.e.layer == Some(Layer::Blur(i)));
            let total = ids.len();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("18+  {} / {total}", pos.map_or(0, |n| n + 1)));
                for (label, forward) in [("←", false), ("→", true)] {
                    if w::button(ui, p, label, Kind::Soft)
                        .on_hover_text(if forward {
                            crate::t("Следующая область")
                        } else {
                            crate::t("Предыдущая область")
                        })
                        .clicked()
                    {
                        let index = if forward {
                            pos.map_or(0, |n| (n + 1) % total)
                        } else {
                            (pos.unwrap_or(0) + total - 1) % total
                        };
                        let layer = Layer::Blur(ids[index]);
                        self.select_overlay(layer);
                        self.jump_overlay(layer, false);
                    }
                }
                let count = ids.iter().filter(|&&i| self.e.blurs[i].review).count();
                if count > 0
                    && w::button(ui, p, &crate::tf!("Проверить · {count}"), Kind::Soft).clicked()
                {
                    let &i = ids
                        .iter()
                        .cycle()
                        .skip(pos.map_or(0, |n| n + 1))
                        .take(total)
                        .find(|&&i| self.e.blurs[i].review)
                        .unwrap();
                    self.select_overlay(Layer::Blur(i));
                    self.jump_overlay(Layer::Blur(i), false);
                }
            });
            if let Some(Layer::Blur(i)) = self.e.layer
                && self.e.blurs.get(i).is_some_and(|b| b.review)
            {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(220, 146, 40), crate::t("Нужна проверка"));
                    if w::button(ui, p, "Проверено", Kind::Soft).clicked() {
                        self.commit_step();
                        self.e.blurs[i].review = false;
                        self.commit_step();
                    }
                });
            }
        }
        ui.horizontal_top(|ui| {
            let (icon, _) = ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
            let center = icon.center();
            let painter = ui.painter();
            painter.circle_stroke(center, 7.5, egui::Stroke::new(1.4, p.danger));
            painter.circle_filled(center - egui::vec2(0., 3.5), 1.1, p.danger);
            painter.line_segment(
                [center - egui::vec2(0., 1.), center + egui::vec2(0., 4.)],
                egui::Stroke::new(2., p.danger),
            );
            w::wrap(ui, p, crate::t("Возможны пропуски и ложные срабатывания. Перед экспортом просмотри всё видео, даже если модель ничего не нашла."), w::T_TEXT, false);
        });
        w::wrap(
            ui,
            p,
            crate::t("Сначала выбери формат кадра. Анализ сохраняется каждые 30 с видео. Модели доступны в «Настройки → Нейросети»."),
            w::T_HINT,
            true,
        );
        let mode=self.auto_blur.requested_mode();
        if self.auto_blur.job.is_none()
            && let Some(note)=self.visual_review_note(mode) { w::wrap(ui,p,note,w::T_HINT,true); }
        if !self.auto_blur.message.is_empty() {
            w::wrap(ui, p, &self.auto_blur.message, w::T_TEXT, false);
        }
        ui.separator();
    }
}

#[test]
fn track_crosses_chunk_boundary_without_growing_indefinitely() {
    let mut zones = vec![];
    for i in 0..15 {
        let x = 0.1 + i as f64 * 0.035;
        track(
            &mut zones,
            [x, 0.2, x + 0.15, 0.4],
            30. + (i as f64 - 1.) / 6.,
            7200.,
        )
        .unwrap();
        if i == 1 {
            assert_eq!(zones.len(), 1);
        }
    }
    assert!(zones.len() > 1 && zones.len() < 15);
    for pair in zones.windows(2) {
        assert!(pair[0].at + pair[0].length.unwrap() >= pair[1].at);
        assert!(pair[0].rect[2] - pair[0].rect[0] < 0.25);
    }
}

#[test]
fn rejects_partial_or_invalid_cache() {
    let mut chunk = vec![
        Sample {
            hits: vec![],
            signature: vec![0; 256]
        };
        180
    ];
    assert!(valid_chunk(&chunk, 30., 6));
    assert!(!valid_chunk(&chunk, 30., 15));
    chunk[1].hits.push(([0., 0., 1.5, 1.], true));
    assert!(!valid_chunk(&chunk, 30., 6));
    chunk[1].hits.clear();
    assert!(valid_chunk(&chunk,30.,6));
    chunk.truncate(179);
    assert!(!valid_chunk(&chunk, 30., 6)); // Not even one missing sample is a complete chunk.
}

#[test]
fn strict_sample_rate_is_consistent_across_decoders_and_cached_chunks() {
    let size = (1280, 720);
    let strict = Mode::Strict;
    let (filter, _) = scan_view(size, strict);
    for decode in [Decode::Cpu, Decode::D3d, Decode::Cuda, Decode::Qsv, Decode::CudaScale, Decode::QsvScale] {
        assert!(decode.filter(&filter, size, strict.sample_hz()).starts_with("fps=15:"));
    }
    for mode in [Mode::Quick, Mode::Accurate] {
        assert!(scan_view(size, mode).0.starts_with("fps=6:"));
        assert_eq!(mode.cache_family(), format!("blur-cache-v3/{mode:?}-{LARGE_HASH}"));
    }
    assert!(strict.cache_family().contains("Strict-15hz-"));
    let chunk = vec![Sample { hits: vec![], signature: vec![0; 256] }; 450];
    assert!(valid_chunk(&chunk, CHUNK, strict.sample_hz()));
    assert!(!valid_chunk(&chunk, CHUNK, 6));
}

#[test]
fn detects_maps_and_groups() {
    let mut data = vec![0.; 2100 * 22];
    for (i, v) in [(0, 160.), (1, 90.), (2, 32.), (3, 18.), (7, 0.8)] {
        data[i * 2100] = v;
    }
    let hits = boxes(&data, (1920, 1080), 0.30).unwrap();
    assert_eq!(hits.len(), 1);
    let r = project(hits[0], [0., 0., 1., 1.], [0., 0., 100., 100.], (100, 200)).unwrap();
    assert!((r[0] - 0.432).abs() < 0.001 && (r[1] - 0.216).abs() < 0.001);
    assert!(project(hits[0], [0., 0., 0.2, 1.], [0., 0., 100., 100.], (100, 200)).is_none());
    let mut zones = vec![];
    for t in [0., 0.17, 0.9] {
        track(&mut zones, r, t, 1.).unwrap();
    }
    assert_eq!(zones.len(), 2);
    assert_eq!(zones[0].at, 0.);
    assert_eq!(zones[1].at + zones[1].length.unwrap(), 1.);
}
#[test]
#[ignore = "downloads model into isolated test directory, requires FFmpeg"]
fn detector_smoke_video() {
    let dir = PathBuf::from(std::env::var_os("FC_BLUR_TEST").unwrap());
    let mut e = Edit::default();
    e.path = dir.join("sample.mp4").to_string_lossy().into_owned();
    e.size = (320, 180);
    e.a = 0.;
    e.b = 2.;
    let progress = Arc::new(Progress::default());
    assert!(scan(e, &progress, dir).unwrap().zones.is_empty());
    assert_eq!(progress.frames.load(Relaxed), 12);
}

#[test]
#[ignore = "requires local test media and model cache"]
fn check_scene_media() {
    let dir = PathBuf::from(std::env::var_os("FC_BLUR_TEST").unwrap());
    let cases = fs::read_to_string(dir.join("cases.txt")).unwrap();
    for line in cases.lines() {
        let mut fields = line.split('|');
        let id = fields.next().unwrap();
        let path = fields.next().unwrap().to_string();
        let size = (
            fields.next().unwrap().parse().unwrap(),
            fields.next().unwrap().parse().unwrap(),
        );
        let a: f64 = fields.next().unwrap().parse().unwrap();
        let b: f64 = fields.next().unwrap().parse().unwrap();
        let mut e = Edit {
            path,
            size,
            a,
            b,
            dur: b,
            mode: "frame".into(),
            has_audio: false,
            ..Default::default()
        };
        let progress = Arc::new(Progress::default());
        e.blurs = scan(e.clone(), &progress, dir.clone()).unwrap().zones;
        println!(
            "CASE {id} reused={} frames={} zones={}",
            progress.reused.load(Relaxed),
            progress.frames.load(Relaxed),
            serde_json::to_string(&e.blurs).unwrap()
        );
        let action = fields.next();
        if action == Some("resume") {
            let next = Arc::new(Progress::default());
            let loaded = scan(e.clone(), &next, dir.clone()).unwrap().zones;
            assert_eq!(loaded.len(), e.blurs.len());
            for (fresh, cached) in e.blurs.iter().zip(loaded) {
                assert_eq!((fresh.at, fresh.length), (cached.at, cached.length));
                assert!(
                    fresh
                        .rect
                        .into_iter()
                        .zip(cached.rect)
                        .all(|(a, b)| (a - b).abs() < 1e-10)
                );
            }
            assert_eq!(next.reused.load(Relaxed), progress.frames.load(Relaxed));
            println!("REUSED {}", next.reused.load(Relaxed));
        }
        if action == Some("control") {
            assert!(e.blurs.is_empty());
            for n in 6..12 {
                track(
                    &mut e.blurs,
                    [0.25, 0.25, 0.75, 0.75],
                    n as f64 / 6.,
                    e.b - e.a,
                )
                .unwrap();
            }
        }
        if matches!(action, Some("control" | "export")) && !e.blurs.is_empty() {
            assert!(id.chars().all(|c| c.is_ascii_alphanumeric()));
            e.export(&dir.join(format!("{id}.mp4"))).unwrap();
        }
    }
}

#[test]
fn moderation_cut_and_short_dropout() {
    assert!(hard_cut(&[15; 256], &[100; 256]));
    assert!(!hard_cut(&[24; 256], &[32; 256]));
    let a = [0.1, 0.2, 0.3, 0.4];
    let b = [0.18, 0.2, 0.38, 0.4];
    assert!(bridge(&[(a, 2.)], b, 2.5).is_some());
    assert!(bridge(&[(a, 2.)], b, 2.9).is_none());
    let mut zones = vec![];
    follow(&mut zones, a, 2., 4., 2., true);
    assert_eq!(zones[0].at, 2.);
    assert!(zones[0].review && zones[0].auto);
    follow(&mut zones, a, 2.2, 4., 2., false);
    assert!(!zones[0].review);
}
#[test]
fn large_prediction_shape_and_coordinates() {
    let mut data = vec![0.; 22 * 8400];
    data[0] = 320.;
    data[8400] = 180.;
    data[16800] = 64.;
    data[25200] = 36.;
    data[6 * 8400] = 0.7;
    let r = boxes(&data, (1280, 720), 0.4).unwrap()[0];
    assert!((r[0] - 0.432).abs() < 0.001 && (r[1] - 0.432).abs() < 0.001);
    assert!(compatible(&data, &data));
}

#[test]
fn rejects_broken_acceleration() {
    assert!(similar(&[10; 500], &[11; 500]));
    assert!(!similar(&[10; 500], &[20; 500]));
    assert!(!similar(&[10; 500], &[10; 499]));
    assert!(!similar(&[], &[]));
}
#[test]
#[ignore]
fn profile_decoder() {
    let e = Edit {
        path: std::env::var("FC_BENCH_VIDEO").unwrap(),
        size: (1920, 1080),
        a: 0.,
        b: 120.,
        dur: 120.,
        ..Default::default()
    };
    choose_decode(&e, &Progress::default(), &FULL.replace("320", "640"), 0.);
}

#[test]
fn paired_frames_handle_short_reads_and_tail() {
    let rgb = vec![31; FRAME_BYTES * 3];
    let mut stream = &rgb[..];
    let batch = read_batch(&mut stream, FRAME_BYTES, false, (320, 320)).unwrap();
    assert_eq!(batch.frames.len(), 2);
    assert_eq!(batch.tensor.len(), FRAME_BYTES * 2);
    assert_eq!(
        read_batch(&mut stream, FRAME_BYTES, false, (320, 320))
            .unwrap()
            .frames
            .len(),
        1
    );
    assert!(read_batch(&mut &rgb[..10], FRAME_BYTES, false, (320, 320)).is_err());
}
