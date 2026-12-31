//! Windows ML and its native drivers run outside the editor. Each operation
//! owns one process and one WinRT apartment, reusing its session for every
//! frame. The only transport is this child's inherited anonymous pipes.
use super::{Model, Native, Result};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::AtomicBool,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};

const ARG: &str = "--fc-local-model-v1";
const READY: &[u8] = b"FCMLv1\n";
const DEAD: &str = "Windows ML прервала расчёт. Проверь доступную память и драйверы.";
const INVALID: &str = "Некорректный формат данных модели.";
const WORKER_ERROR: &str = "Не удалось запустить локальный обработчик Windows ML.";
pub(super) const CPU: u32 = u32::MAX;
pub(super) const AUTO: u32 = u32::MAX - 1;

/// Bound both sides of the protocol to the pinned networks.
fn dimensions(model: Model, h: u32, w: u32) -> Option<(usize, usize, [i64; 4])> {
    let (channels, outputs) = match model {
        Model::Voice if (h, w) == (2048, 512) => (4, 4 * 2048 * 512),
        Model::Yamnet if (h, w) == (96, 64) => (1, 521),
        Model::Speaker if (48..=300).contains(&h) && w == 80 => (1, 256),
        Model::UltraFace if (h, w) == (480, 640) => (3, 17640 * 6),
        Model::Person if (h, w) == (416, 416) => (3, 3549 * 85),
        Model::Portrait
            if (32..=512).contains(&h) && (32..=512).contains(&w) && h % 32 == 0 && w.is_multiple_of(32) =>
        {
            (3, (h * w) as usize)
        }
        _ => return None,
    };
    Some((
        (channels * h * w) as usize,
        outputs,
        [1, i64::from(channels), i64::from(h), i64::from(w)],
    ))
}
fn number(input: &mut impl Read) -> Result<u32> {
    let mut b = [0; 4];
    input.read_exact(&mut b).map_err(|_| DEAD)?;
    Ok(u32::from_le_bytes(b))
}
fn response(input: &mut impl Read) -> Result<usize> {
    let n = number(input)? as usize;
    if n != 0 {
        return Ok(n);
    }
    let len = number(input)? as usize;
    if len > 2048 {
        return Err(INVALID.into());
    }
    let mut buffer = vec![0; len];
    input.read_exact(&mut buffer).map_err(|_| DEAD)?;
    Err(String::from_utf8_lossy(&buffer).into_owned())
}
fn write_u32(out: &mut impl Write, n: u32) -> Result<()> {
    out.write_all(&n.to_le_bytes())
        .map_err(|_| DEAD.to_string())
}
fn send(out: &mut impl Write, data: &[f32]) -> Result<()> {
    // SAFETY: f32 has no padding and the byte slice borrows the entire
    // initialized input immutably for this synchronous write.
    let bytes = unsafe {
        std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), std::mem::size_of_val(data))
    };
    out.write_all(bytes)
        .and_then(|_| out.flush())
        .map_err(|_| DEAD.to_string())
}
fn read(input: &mut impl Read, len: usize) -> Result<Vec<f32>> {
    let mut data = vec![0f32; len];
    // SAFETY: len is checked by dimensions() above. All bit patterns are
    // valid for f32. No alias to the buffer is used before the read ends.
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(
            data.as_mut_ptr().cast::<u8>(),
            std::mem::size_of_val(data.as_slice()),
        )
    };
    input.read_exact(bytes).map_err(|_| DEAD)?;
    Ok(data)
}
fn local(mut input: impl Read, output: &mut impl Write) -> Result<()> {
    let model = match number(&mut input)? {
        0 => Model::Person,
        1 => Model::Portrait,
        2 => Model::Voice,
        3 => Model::Yamnet,
        4 => Model::UltraFace,
        5 => Model::Speaker,
        _ => return Err(INVALID.into()),
    };
    let device = number(&mut input)?;
    let len = number(&mut input)? as usize;
    if !(1..=32767).contains(&len) {
        return Err(INVALID.into());
    }
    let mut bytes = vec![0; 2 * len];
    input.read_exact(&mut bytes).map_err(|_| DEAD)?;
    let wide: Vec<_> = bytes
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    if wide.contains(&0) {
        return Err(INVALID.into());
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&wide));
    // Keep write and delete sharing disabled through model construction.
    if !path.is_absolute() || path.file_name() != Some(std::ffi::OsStr::new(model.file())) {
        return Err(INVALID.into());
    }
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .map_err(|_| crate::t("Файл модели недоступен."))?;
    if !model.valid(&path) {
        return Err(crate::t("Проверь целостность модели в настройках.").into());
    }
    let network = Native::load(model, &path, device)?;
    drop(lock);
    write_u32(output, 1)?;
    output.flush().map_err(|_| DEAD)?;
    loop {
        let Ok(h) = number(&mut input) else {
            return Ok(());
        };
        let w = number(&mut input)?;
        let (n, out, shape) = dimensions(model, h, w).ok_or(INVALID)?;
        let data = read(&mut input, n)?;
        let result = network.predict(&data, shape, out)?;
        write_u32(output, out as u32)?;
        send(output, &result)?;
    }
}
fn run() {
    let mut output = std::io::stdout().lock();
    if output
        .write_all(READY)
        .and_then(|_| output.flush())
        .is_err()
    {
        return;
    }
    if let Err(note) = local(std::io::stdin().lock(), &mut output) {
        let _ = write_u32(&mut output, 0);
        let len = note.len().min(2048);
        let _ = write_u32(&mut output, len as u32);
        let _ = output.write_all(&note.as_bytes()[..len]);
        let _ = output.flush();
    }
}
pub(crate) fn run_worker() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    run();
    true
}

#[cfg(test)]
#[test]
#[ignore = "internal Windows ML worker entry"]
fn local_winml_child() {
    if std::env::var_os("FC_INTERNAL_ML_TEST").as_deref() == Some(std::ffi::OsStr::new("1")) {
        run();
    }
}

struct Request {
    h: u32,
    w: u32,
    data: Vec<f32>,
    expected: usize,
}
struct Worker {
    child: Child,
    _job: OwnedHandle,
    queue: Sender<Request>,
    replies: Receiver<Result<Vec<f32>>>,
    _slot: std::sync::Arc<crate::performance::Slot>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn launch() -> Result<(Child, OwnedHandle)> {
    // SAFETY: the job is owned exactly once, and its limit structure stays
    // alive throughout SetInformationJobObject. Only our own child is added.
    let job = unsafe {
        let handle =
            CreateJobObjectW(None, windows::core::PCWSTR::null()).map_err(|_| WORKER_ERROR)?;
        let job = OwnedHandle::from_raw_handle(handle.0 as _);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
        .map_err(|_| WORKER_ERROR)?;
        job
    };
    let mut cmd = Command::new(std::env::current_exe().map_err(|_| WORKER_ERROR)?);
    #[cfg(not(test))]
    cmd.arg(ARG);
    #[cfg(test)]
    cmd.env("FC_INTERNAL_ML_TEST", "1").args([
        "--exact",
        "edit::studio::models::worker::local_winml_child",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]);
    crate::ff::ai_priority(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| WORKER_ERROR)?;
    // SAFETY: parent and child are alive, and the worker is still waiting
    // for the first command. Closing the parent releases the job handle.
    if unsafe {
        AssignProcessToJobObject(
            HANDLE(job.as_raw_handle() as _),
            HANDLE(child.as_raw_handle() as _),
        )
    }
    .is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(WORKER_ERROR.into());
    }
    Ok((child, job))
}
impl Worker {
    fn start(model: Model, path: &Path, device: u32, slot: std::sync::Arc<crate::performance::Slot>) -> Result<Self> {
        let (child, job) = launch()?;
        let (queue, requests) = mpsc::channel::<Request>();
        let (tx, replies) = mpsc::channel();
        let mut worker = Self {
            child,
            _job: job,
            queue,
            replies,
            _slot: slot,
        };
        let mut input = worker.child.stdin.take().ok_or(WORKER_ERROR)?;
        let mut output = worker.child.stdout.take().ok_or(WORKER_ERROR)?;
        let path: Vec<_> = path.as_os_str().encode_wide().collect();
        if path.len() > 32767 {
            return Err(crate::t("Слишком длинный путь к модели.").into());
        }
        // All potentially blocking pipe operations run here. On cancellation
        // Drop terminates the child even when native Evaluate is stuck.
        std::thread::Builder::new()
            .name("fc-model-io".into())
            .spawn(move || {
                let result = (|| -> Result<()> {
                    // libtest prepends a short test header. A production child
                    // writes this exact marker at byte zero.
                    let mut header = [0u8; READY.len()];
                    for _ in 0..1024 {
                        header.rotate_left(1);
                        output
                            .read_exact(&mut header[READY.len() - 1..])
                            .map_err(|_| DEAD)?;
                        if header == READY {
                            break;
                        }
                    }
                    if header != READY {
                        return Err(WORKER_ERROR.into());
                    }
                    let model = match model {
                        Model::Person => 0,
                        Model::Portrait => 1,
                        Model::Voice => 2,
                        Model::Yamnet => 3,
                        Model::UltraFace => 4,
                        Model::Speaker => 5,
                    };
                    write_u32(&mut input, model)?;
                    write_u32(&mut input, device)?;
                    write_u32(&mut input, path.len() as u32)?;
                    let encoded: Vec<u8> = path.into_iter().flat_map(u16::to_le_bytes).collect();
                    input
                        .write_all(&encoded)
                        .and_then(|_| input.flush())
                        .map_err(|_| DEAD)?;
                    if response(&mut output)? != 1 {
                        return Err(INVALID.into());
                    }
                    for req in requests {
                        write_u32(&mut input, req.h)?;
                        write_u32(&mut input, req.w)?;
                        send(&mut input, &req.data)?;
                        drop(req.data);
                        let n = response(&mut output)?;
                        if n != req.expected {
                            return Err(INVALID.into());
                        }
                        let data = read(&mut output, n)?;
                        if tx.send(Ok(data)).is_err() {
                            break;
                        }
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    let _ = tx.send(Err(e));
                }
            })
            .map_err(|_| WORKER_ERROR)?;
        Ok(worker)
    }
    fn request(&self, req: Request, current: &dyn Fn() -> bool) -> Result<Vec<f32>> {
        let start = Instant::now();
        self.queue.send(req).map_err(|_| DEAD)?;
        loop {
            ensure_active(current)?;
            match self.replies.recv_timeout(Duration::from_millis(75)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => return Err(DEAD.into()),
                Err(RecvTimeoutError::Timeout) if start.elapsed() > Duration::from_secs(180) => {
                    return Err(crate::t("Модель не отвечает.").into());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn ensure_active(current: &dyn Fn() -> bool) -> Result<()> {
    if !current() {
        return Err("Остановлено.".into());
    }
    crate::store::require_neural()
}

pub(crate) struct Network {
    model: Model,
    path: PathBuf,
    device: u32,
    requested: u32,
    worker: Option<Worker>,
}
impl Network {
    pub(crate) fn new(model: Model, stop: &AtomicBool, step: &dyn Fn(String)) -> Result<Self> {
        crate::store::require_neural()?;
        let path = model.download(stop, step)?;
        let network = Self::load(model, &path, crate::performance::allow_gpu());
        step(format!("Запускаю {} · {}", model.label(), network.device()));
        Ok(network)
    }
    fn target(accelerate: bool) -> u32 {
        if accelerate {crate::performance::gpu_index().unwrap_or(AUTO)} else {CPU}
    }
    pub(crate) fn load(model: Model, path: &Path, accelerate: bool) -> Self {
        let device = Self::target(accelerate);
        Self {model, path: path.to_owned(), device, requested: device, worker: None}
    }
    fn select(&mut self, requested: u32) {
        // Keep a known failed adapter on its CPU fallback. A genuine change
        // of preference should be picked up by the next live segment.
        if self.requested != requested {
            self.requested = requested;
            self.device = requested;
        }
    }
    pub(crate) fn release(&mut self) {
        self.worker = None;
    }
    pub(crate) fn device(&self) -> &'static str {
        if self.device == CPU { "CPU" } else { "DirectX" }
    }
    pub(crate) fn predict(
        &mut self,
        data: &[f32],
        shape: [i64; 4],
        expected: usize,
        stop: &AtomicBool,
    ) -> Result<Vec<f32>> {
        self.predict_while(data, shape, expected, &|| {
            !stop.load(std::sync::atomic::Ordering::Relaxed)
        })
    }
    pub(crate) fn predict_while(
        &mut self,
        data: &[f32],
        shape: [i64; 4],
        expected: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>> {
        let (h, w) = (shape[2] as u32, shape[3] as u32);
        if dimensions(self.model, h, w) != Some((data.len(), expected, shape)) {
            return Err(INVALID.into());
        }
        loop {
            if let Err(note) = ensure_active(current) {
                self.worker = None;
                return Err(note);
            }
            if self.worker.is_none() {
                let ai = crate::performance::acquire_ai_while(current)?;
                if self.model == Model::Yamnet {
                    self.select(Self::target(crate::performance::allow_gpu()));
                }
                self.worker = Some(Worker::start(self.model, &self.path, self.device, ai.0.clone())?);
            }
            let req = Request {
                h,
                w,
                data: data.to_vec(),
                expected,
            };
            let result = self.worker.as_ref().unwrap().request(req, current);
            if result.is_ok() {
                return result;
            }
            self.worker = None;
            ensure_active(current)?;
            if self.device == CPU {
                return result;
            }
            self.device = CPU;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_segments_keep_cpu_fallback_until_the_selected_device_changes() {
        let mut network = Network::load(Model::Yamnet, Path::new("unused.onnx"), false);
        network.select(1);
        assert_eq!(network.device,1);
        network.device = CPU;
        network.select(1);
        assert_eq!(network.device,CPU);
        network.select(2);
        assert_eq!(network.device,2);
        network.select(CPU);
        assert_eq!(network.device,CPU);
    }
    #[test]
    fn cancellation_and_invalid_input_do_not_launch_a_process() {
        let missing = Path::new("missing.onnx");
        let mut network = Network::load(Model::Yamnet, missing, false);
        let x = vec![0.; 96 * 64];
        let stop = AtomicBool::new(true);
        assert_eq!(
            network.predict(&x, [1, 1, 96, 64], 521, &stop).unwrap_err(),
            "Остановлено."
        );
        assert_eq!(
            network
                .predict(&x, [1, 1, i64::MAX, 64], 521, &stop)
                .unwrap_err(),
            INVALID
        );
        assert!(network.worker.is_none());
        assert!(dimensions(Model::Voice, 1, 1).is_none());
        assert!(dimensions(Model::Portrait, 513, 128).is_none());
        assert!(dimensions(Model::Portrait, 32, 127).is_none());
    }
    #[test]
    #[ignore = "requires pinned local YAMNet and Windows ML"]
    fn worker_exit_restarts_on_cpu_and_cancel_releases_process() {
        let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"));
        let path = root.join("models").join(Model::Yamnet.file());
        assert!(Model::Yamnet.valid(&path));
        let stop = AtomicBool::new(false);
        let x = vec![-5.; 96 * 64];
        let mut net = Network::load(Model::Yamnet, &path, true);
        let shape = [1, 1, 96, 64];
        let a = net.predict(&x, shape, 521, &stop).unwrap();
        let child = &mut net.worker.as_mut().unwrap().child;
        child.kill().unwrap();
        child.wait().unwrap();
        // Exercise the same recovery branch even on CPU-only machines.
        net.device = AUTO;
        let b = net.predict(&x, shape, 521, &stop).unwrap();
        assert_eq!(net.device, CPU);
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.03));
        let cancelled = AtomicBool::new(true);
        assert!(net.predict(&x, shape, 521, &cancelled).is_err());
        assert!(net.worker.is_none());
    }
}
