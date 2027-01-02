//! Работа с ffmpeg: запуск, громкость по секундам, вырезка клипов, движение чата на картинке.
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// The bundled FFmpeg 9.1 AAC two-loop search can stall at 384 ms on a
// normalized mono track with short transients. The native fast search
// preserves the channel layout, sample rate and target bitrate. This is
// for newly encoded output only. Stream copies must not get codec options.
pub(crate) const EXPORT_AAC: [&str; 6] = ["-c:a", "aac", "-aac_coder", "fast", "-b:a", "192k"];

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
mod lifetime;
#[cfg(windows)]
pub(crate) mod scheduling;

#[cfg(test)]
mod long_qa;

pub(crate) fn spawn_owned(command:&mut Command)->std::io::Result<Child> {
    let child=command.spawn()?;
    #[cfg(windows)]
    lifetime::attach(&child);
    Ok(child)
}

pub const NO_WINDOW: u32 = 0x0800_0000;
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
/// Сколько ffmpeg ждёт данных из сети, в микросекундах (30 с). Без предела он висит на оборванном соединении вечно.
pub const RW_TIMEOUT: &str = "30000000";

/// В каждом звене меняем темп не более чем вдвое, чтобы не пропускать куски звука.
pub fn tempo_filter(mut speed: f64) -> String {
    let mut chain = String::new();
    while speed.is_finite() && speed > 2.0 {
        chain.push_str("atempo=2,");
        speed *= 0.5;
    }
    format!("{chain}atempo={speed:.6}")
}

pub fn hide(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    cmd
}

/// Lower only analysis processes. Live capture and its stream reader keep
/// normal scheduling even while the game mode throttles background work.
pub(crate) fn ai_priority(cmd: &mut Command) {
    hide(cmd);
    #[cfg(windows)]
    if crate::performance::ai_background() {
        cmd.creation_flags(NO_WINDOW | 0x4000); // BELOW_NORMAL_PRIORITY_CLASS
    }
}

pub(crate) fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
}

/// Check the image format and section extents without running the file.
/// Package and checksum verification are separate.
pub(crate) fn pe_image(path: &Path) -> Option<(u16, u16)> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0; 64];
    file.read_exact(&mut header).ok()?;
    let offset = u32::from_le_bytes(header[60..].try_into().unwrap()) as u64;
    let len = file.metadata().ok()?.len();
    if &header[..2] != b"MZ" || offset < 64 || len <= offset + 256 {
        return None;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut pe = [0; 26];
    file.read_exact(&mut pe).ok()?;
    if &pe[..4] != b"PE\0\0" { return None; }
    let machine = u16::from_le_bytes([pe[4], pe[5]]);
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    let magic = u16::from_le_bytes([pe[24], pe[25]]);
    let optional = u16::from_le_bytes([pe[20], pe[21]]) as u64;
    match (machine, magic) {
        (0x8664, 0x20b) if optional >= 112 => {}
        (0x14c, 0x10b) if optional >= 96 => {}
        _ => return None,
    }

    // A partial download can have a valid header and still be missing most
    // of the tool. Windows images have at most 96 section records of 40 bytes.
    let count = u16::from_le_bytes([pe[6], pe[7]]) as usize;
    let table = offset + 24 + optional;
    let end = table + (count * 40) as u64;
    if !(1..=96).contains(&count) || end > len { return None; }
    let mut records = [0; 96 * 40];
    file.seek(SeekFrom::Start(table)).ok()?;
    file.read_exact(&mut records[..count * 40]).ok()?;
    let mut present = false;
    for record in records[..count * 40].chunks_exact(40) {
        let size = u32::from_le_bytes(record[16..20].try_into().unwrap()) as u64;
        if size == 0 { continue; } // Uninitialised data has no on-disk bytes.
        let start = u32::from_le_bytes(record[20..24].try_into().unwrap()) as u64;
        if start < end || start + size > len { return None; }
        present = true;
    }
    // The pinned yt-dlp is a PyInstaller bundle. Its small PE loader can
    // be complete even when the appended application is missing. Do not
    // impose this package's size or layout on unrelated user builds.
    if path.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("yt-dlp.exe"))
        && len >= 1024 && len <= crate::review::install::bytes(crate::review::install::LINKS)
    {
        use sha2::{Digest, Sha256};
        let mut prefix = [0; 1024];
        file.rewind().ok()?;
        file.read_exact(&mut prefix).ok()?;
        if format!("{:x}", Sha256::digest(prefix)) == crate::extra::YTDLP_HEADER_SHA256 {
            if len < crate::review::install::bytes(crate::review::install::LINKS) { return None; }
            // A transfer can also preallocate the final size.
            file.seek(SeekFrom::End(-88)).ok()?;
            let mut marker = [0; 8];
            file.read_exact(&mut marker).ok()?;
            if &marker != b"MEI\x0c\x0b\x0a\x0b\x0e" { return None; }
        }
    }
    present.then_some((machine, flags))
}

pub(crate) fn executable(path: &Path) -> bool {
    if !path.is_file() { return false; }
    #[cfg(windows)]
    return pe_image(path).is_some_and(|(_, flags)| flags & 0x2002 == 0x0002);
    #[cfg(not(windows))]
    true
}

pub(crate) fn first_executable(paths: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    paths.into_iter().find(|p| executable(p))
}

#[test]
#[cfg(windows)]
fn interrupted_video_tool_installation_does_not_shadow_the_working_copy() {
    let temp = crate::live::SessionDir::new("tools-test").unwrap();
    let file = temp.0.join("ffmpeg.exe");
    let good = std::env::current_exe().unwrap();
    for data in [vec![], b"not an executable".to_vec(), vec![0u8; 2048]] {
        std::fs::write(&file, &data).unwrap();
        assert_eq!(first_executable([file.clone(), good.clone()]), Some(good.clone()));
        assert_eq!(first_executable([file.clone()]), None);
        assert_eq!(std::fs::read(&file).unwrap(), data);
    }
}

#[test]
#[cfg(windows)]
#[ignore = "Needs the pinned yt-dlp archive. Its PE sections fit in a partial download."]
fn audit_tool_archive_truncated_after_the_last_section_never_shadows_the_verified_copy() {
    use sha2::{Digest, Sha256};
    let temp = crate::live::SessionDir::new("tools-archive").unwrap();
    let good = PathBuf::from(std::env::var_os("FC_TEST_YTDLP_QA").unwrap());
    let original = std::fs::read(&good).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&original)), crate::extra::YTDLP_SHA256);
    assert_eq!(original.len() as u64, crate::review::install::bytes(crate::review::install::LINKS));
    assert_eq!(format!("{:x}", Sha256::digest(&original[..1024])), crate::extra::YTDLP_HEADER_SHA256);
    assert!(executable(&good));
    let broken = temp.0.join("YT-DLP.exe");
    for len in [1024 * 1024, original.len() - 1] {
        std::fs::write(&broken, &original[..len]).unwrap();
        assert_eq!(first_executable([broken.clone(), good.clone()]), Some(good.clone()));
        assert!(pe_image(&broken).is_none());
        assert_eq!(std::fs::metadata(&broken).unwrap().len(), len as u64);
    }
    std::fs::write(&broken, &original[..1024 * 1024]).unwrap();
    std::fs::OpenOptions::new().write(true).open(&broken).unwrap().set_len(original.len() as u64).unwrap();
    assert_eq!(first_executable([broken.clone(), good.clone()]), Some(good));
    // A different, complete Windows executable is still eligible by format.
    let another = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/where.exe");
    std::fs::copy(&another, &broken).unwrap();
    assert!(executable(&broken));
}

#[test]
#[cfg(windows)]
fn interrupted_video_tool_with_real_headers_requires_complete_sections() {
    let temp = crate::live::SessionDir::new("tools-prefix").unwrap();
    let partial = temp.0.join("ffmpeg.exe");
    let good = std::env::current_exe().unwrap();
    let mut prefix = vec![0; 4096];
    std::fs::File::open(&good).unwrap().read_exact(&mut prefix).unwrap();
    std::fs::write(&partial, &prefix).unwrap();
    assert!(executable(&good));
    assert!(!executable(&partial));
    assert_eq!(first_executable([partial.clone(), good.clone()]), Some(good));
    assert_eq!(std::fs::read(partial).unwrap(), prefix);
}

pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    first_executable(std::env::split_paths(&path).map(|d| d.join(name)))
}

/// Each explicitly imported package has a separate directory for its own DLLs.
pub(crate) fn imported(name:&str)->PathBuf {
    crate::store::tools_dir().join("imported").join(name.trim_end_matches(".exe")).join(name)
}

struct VideoTool {
    path: PathBuf,
    size: u64,
    changed: std::time::SystemTime,
}

impl VideoTool {
    fn read(path: &Path) -> Option<Self> {
        let info = path.metadata().ok()?;
        Some(Self { path: path.into(), size: info.len(), changed: info.modified().ok()? })
    }

    fn current(&self) -> bool {
        self.path.metadata().is_ok_and(|info| {
            info.is_file() && info.len() == self.size && info.modified().ok() == Some(self.changed)
        })
    }
}

static FFMPEG_PATH: std::sync::Mutex<Option<VideoTool>> = std::sync::Mutex::new(None);
pub(crate) fn refresh_path() { *FFMPEG_PATH.lock().unwrap() = None; reset_gpu(); }
pub fn ffmpeg() -> Option<PathBuf> {
    let mut g = FFMPEG_PATH.lock().unwrap();
    if let Some(cached) = g.as_ref().filter(|tool| tool.current()) {
        return Some(cached.path.clone());
    }
    let path = first_executable([imported("ffmpeg.exe"), exe_dir().join("ffmpeg.exe"), crate::store::tools_dir().join("manual").join("ffmpeg.exe")])
        .or_else(|| crate::review::install::tool("ffmpeg.exe").filter(|p| executable(p)))
        .or_else(|| which("ffmpeg.exe"));
    *g = path.as_deref().and_then(VideoTool::read);
    path
}

/// Existing bundled or explicitly installed copies only. Never run a
/// binary from the old mutable-release cache without a publisher pin.
pub fn ensure_ffmpeg(_step: &dyn Fn(String)) -> Result<PathBuf, String> {
    ffmpeg().ok_or_else(||crate::t("Нужен FFmpeg. Открой «Настройки → Программа» и нажми «Скачать для видео».").into())
}

pub(crate) fn ffprobe() -> Option<PathBuf> {
    companion("ffprobe.exe")
}

pub fn ffplay() -> Option<PathBuf> {
    companion("ffplay.exe")
}
fn companion(name:&str)->Option<PathBuf>{
    let direct = imported(name);
    if executable(&direct) { return Some(direct); }
    ffmpeg().map(|p|p.with_file_name(name)).filter(|p|executable(p))
        .or_else(||first_executable([exe_dir().join(name),crate::store::tools_dir().join("manual").join(name)]))
        .or_else(||crate::review::install::tool(name).filter(|p|executable(p)))
        .or_else(||which(name))
}

pub(crate) fn base_cmd() -> Command { base_cmd_with(None) }

fn base_cmd_with(exe: Option<&Path>) -> Command {
    let mut c = Command::new(exe.map(Path::to_path_buf).or_else(ffmpeg).unwrap_or_else(|| PathBuf::from("ffmpeg")));
    hide(&mut c);
    c.args(["-hide_banner", "-loglevel", "error", "-y"]);
    c
}

pub fn run<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Output {
    let mut c = base_cmd();
    c.args(args).stdin(Stdio::null());
    c.output().unwrap_or_else(|e| Output {
        status: failed_status(),
        stdout: vec![],
        stderr: crate::tf!("ffmpeg не запустился: {e}").into_bytes(),
    })
}

#[cfg(windows)]
fn export_memory(child: &Child) -> (String, bool) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    }};
    let mut mem = MEMORYSTATUSEX::default();
    mem.dwLength = std::mem::size_of_val(&mem) as u32;
    let mut proc = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of_val(&proc) as u32;
    // Both buffers live through these calls. The borrowed process handle stays owned by Child.
    let mut info = String::new();
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        info.push_str(&crate::tf!("свободно ОЗУ={} МиБ, резерв commit={} МиБ", mem.ullAvailPhys >> 20, mem.ullAvailPageFile >> 20));
    }
    if unsafe { K32GetProcessMemoryInfo(HANDLE(child.as_raw_handle() as isize), &mut proc, size) }.as_bool() {
        info.push_str(&crate::tf!(" | FFmpeg ОЗУ={} МиБ, пик={} МиБ, commit={} МиБ", proc.WorkingSetSize >> 20, proc.PeakWorkingSetSize >> 20, proc.PagefileUsage >> 20));
    }
    // Only interrupt a large job when the system is close to its commit limit.
    let critical = mem.ullTotalPageFile > 0 && mem.ullAvailPageFile < 512 * 1024 * 1024
        && proc.PagefileUsage >= 1024 * 1024 * 1024;
    (info, critical)
}

#[cfg(not(windows))]
fn export_memory(_: &Child) -> (String, bool) { (String::new(), false) }

const STALLED: &str = "FastClipper: нет прогресса FFmpeg";
const MEMORY_STOP: &str = "FastClipper: мало доступной памяти";
const PROCESS_TIMEOUT: &str = "ffmpeg не уложился в отведённое время и был остановлен";

pub(crate) fn memory_error(code: Option<i32>, stderr: &[u8]) -> bool {
    if matches!(code, Some(-12 | 244)) { return true; }
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    ["cannot allocate memory", "out of memory", "error_out_of_memory", "not enough memory"]
        .iter().any(|needle| text.contains(needle)) || text.contains("мало доступной памяти")
}

pub(crate) fn stalled(output: &Output) -> bool {
    output.stderr.ends_with(STALLED.as_bytes())
}

fn error_tail(mut pipe: impl Read) -> Vec<u8> {
    // Drain even after the cap, otherwise a full stderr pipe blocks FFmpeg.
    const LIMIT: usize = 128 * 1024;
    let mut buffer = [0; 8192];
    let mut tail = Vec::new();
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                if tail.len() + n > LIMIT { tail.drain(..LIMIT/2); }
                tail.extend_from_slice(&buffer[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    tail
}

#[test]
fn noisy_ffmpeg_keeps_final_error_only_in_bounded_buffer() {
    let mut data = vec![b'x'; 1024 * 1024];
    data.extend_from_slice(b"Cannot allocate memory");
    let tail = error_tail(&data[..]);
    assert!(tail.len() <= 128 * 1024);
    assert!(memory_error(Some(1), &tail));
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
    run_monitored(args, stop, max, None)
}

/// D3D11VA accepts the DXGI adapter number for NVIDIA, AMD and Intel.
/// Request it explicitly so unsupported inputs can be retried on CPU.
pub(crate) fn decode_options()->Vec<String> {
    if !cfg!(windows) || !crate::performance::decode() {return Vec::new();}
    let mut args = vec!["-hwaccel".into(),"d3d11va".into(),"-xerror".into()];
    if let Some(id) = crate::performance::gpu_index() {
        args.extend(["-hwaccel_device".into(),id.to_string()]);
    }
    args
}
pub(crate) fn run_video_analysis(args:&[&str],stop:&AtomicBool,max:Duration)->Output {
    let mut hw = decode_options();
    let began = Instant::now();
    if !hw.is_empty() && !stop.load(Ordering::Acquire) {
        hw.extend(args.iter().copied().map(String::from));
        let out = run_stoppable(&hw,stop,max);
        if ok(&out) || stop.load(Ordering::Acquire) || began.elapsed() >= max
            || memory_error(out.status.code(),&out.stderr) {return out;}
        crate::diagnostics::record(format_args!("Анализ кадров | D3D11VA недоступен, повтор на CPU"));
    }
    run_stoppable(args,stop,max.saturating_sub(began.elapsed()))
}

pub(crate) fn spawn_analysis<S:AsRef<std::ffi::OsStr>>(args:&[S])->std::io::Result<Child> {
    let mut c = base_cmd();
    ai_priority(&mut c);
    spawn_owned(c.args(args).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()))
}

// HLS reports a refused or skipped *segment* at warning level and can still
// exit successfully. Keep only a fixed diagnostic, never the signed URL.
pub(crate) const VOD_LOST: &str = "Поток прерван.";
pub(crate) const VOD_DENIED_SEGMENT: &str = "Сервис не отдал часть записи. Проверь, открывается ли она на сайте.";
pub(crate) const VOD_DISK_FULL: &str = "Для записи не хватает места на диске.";
pub(crate) fn vod_error(stderr: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if text.contains("no space left on device") {
        return Some(VOD_DISK_FULL);
    }
    for (code, message) in [(401, "HTTP 401"), (403, "HTTP 403"), (404, "HTTP 404"), (410, "HTTP 410")] {
        if text.contains(&format!("http error {code}")) || text.contains(&format!("server returned {code}")) {
            return Some(message);
        }
    }
    if ["connection reset", "connection refused", "connection timed out", "connection aborted",
        "network is unreachable", "input/output error", "failed to resolve hostname", "end of file",
        "http error 5", "http error 429", "http error 408", "error reading http response",
        "stream ends prematurely", "error during demuxing", "error in the pull function"]
        .iter().any(|needle| text.contains(needle)) {
        return Some(VOD_LOST);
    }
    // FFmpeg can suppress an HTTP authentication challenge for nested HLS
    // requests. Do not retry an unexplained refusal or guess a status code.
    ["failed to open segment", "failed too many times, skipping", "error when loading first segment"]
        .iter().any(|needle| text.contains(needle)).then_some(VOD_DENIED_SEGMENT)
}

pub(crate) fn spawn_vod_audio<S: AsRef<std::ffi::OsStr>>(
    args: &[S],
) -> std::io::Result<(Child, std::thread::JoinHandle<Option<&'static str>>)> {
    let mut command = base_cmd();
    ai_priority(&mut command);
    let mut child = spawn_owned(command.args(["-loglevel","warning"]).args(args)
        .stdin(Stdio::null()).stderr(Stdio::piped()).stdout(Stdio::piped()))?;
    let stderr = child.stderr.take().unwrap();
    let report = std::thread::spawn(move || vod_error(&error_tail(stderr)));
    Ok((child, report))
}

pub(crate) fn run_monitored<S: AsRef<std::ffi::OsStr>>(
    args: &[S], stop: &AtomicBool, max: Duration, progress: Option<(f64, &mut dyn FnMut(f64))>,
) -> Output {
    run_monitored_with(None, args, stop, max, progress)
}

/// Keep the entire bounded analysis log, not a diagnostic suffix.  If the
/// event budget is exhausted the result is unusable, never a partial success.
pub(crate) fn run_for_audio_analysis<S: AsRef<std::ffi::OsStr>>(args: &[S], stop: &AtomicBool, max: Duration) -> Output {
    run_with_log(None, args, stop, max, None, true, None, None)
}

fn analysis_log(mut pipe: impl Read) -> std::io::Result<Vec<u8>> {
    const LIMIT: usize = 2 * 1024 * 1024;
    let mut buffer = [0; 8192];
    let mut log = Vec::new();
    let mut exceeded = false;
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) if !exceeded && log.len() + n <= LIMIT => log.extend_from_slice(&buffer[..n]),
            Ok(_) => exceeded = true, // keep draining so FFmpeg is never blocked
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    if exceeded { return Err(std::io::Error::other(crate::t("Журнал анализа звука превысил лимит. Выбери меньший отрезок."))); }
    Ok(log)
}

pub(crate) fn run_monitored_with<S: AsRef<std::ffi::OsStr>>(
    exe: Option<&Path>, args: &[S], stop: &AtomicBool, max: Duration,
    progress: Option<(f64, &mut dyn FnMut(f64))>,
) -> Output {
    run_with_log(exe, args, stop, max, progress, false, None, None)
}

/// One matched media timestamp and muxer byte count per FFmpeg report.
/// total_size measures the local output, not the incoming network traffic.
pub(crate) fn run_transfer<S: AsRef<std::ffi::OsStr>>(
    args: &[S], stop: &AtomicBool, max: Duration, update: &mut dyn FnMut(f64, Option<u64>),
) -> Output {
    run_with_log(None, args, stop, max, None, false, None, Some(update))
}

/// Read actual encoded frame counts from the same progress pipe as out_time_us.
pub(crate) fn run_with_frames<S: AsRef<std::ffi::OsStr>>(
    exe: Option<&Path>, args: &[S], stop: &AtomicBool, seconds: f64,
    progress: &mut dyn FnMut(f64), frames: &mut dyn FnMut(u64),
) -> Output {
    run_with_log(exe, args, stop, Duration::MAX, Some((seconds, progress)), false, Some(frames), None)
}

fn run_with_log<S: AsRef<std::ffi::OsStr>>(
    exe: Option<&Path>, args: &[S], stop: &AtomicBool, max: Duration,
    mut progress: Option<(f64, &mut dyn FnMut(f64))>, whole_log: bool,
    mut frames: Option<&mut dyn FnMut(u64)>,
    mut transfer: Option<&mut dyn FnMut(f64, Option<u64>)>,
) -> Output {
    let monitored = progress.is_some() || transfer.is_some();
    let output_dir=if frames.is_some() {
        args.last().map(|arg|Path::new(arg.as_ref())).filter(|path|path.is_absolute()).and_then(Path::parent)
    } else {None};
    let export = args.iter().any(|a| a.as_ref() == "-filter_complex_threads")
        && args.iter().any(|a| matches!(a.as_ref().to_str(), Some("[v]" | "[slice]" | "[resized]"))) && progress.is_some();
    let mut c = base_cmd_with(exe);
    #[cfg(windows)]
    if monitored && crate::performance::background() {
        c.creation_flags(NO_WINDOW | 0x4000); // BELOW_NORMAL_PRIORITY_CLASS
    }
    if monitored {
        c.args(["-progress", "pipe:1", "-stats_period", "0.5", "-nostats"]);
    }
    c.args(args).stdin(Stdio::null()).stderr(Stdio::piped())
        .stdout(if monitored { Stdio::piped() } else { Stdio::null() });
    let mut child = match spawn_owned(&mut c) {
        Ok(c) => c,
        Err(e) => return Output { status: failed_status(), stdout: vec![], stderr: crate::tf!("ffmpeg не запустился: {e}").into_bytes() },
    };
    // ошибки читаются в отдельном потоке: иначе при длинном выводе ffmpeg встанет, упёршись в полный канал
    let reader = child.stderr.take().map(|s| std::thread::spawn(move || {
        if whole_log { analysis_log(s) } else { Ok(error_tail(s)) }
    }));
    let (progress_tx, progress_rx) = std::sync::mpsc::channel();
    let progress_reader = child.stdout.take().map(|stdout| std::thread::spawn(move || {
        let mut sample = (0., 0u64, None);
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(n) = line.strip_prefix("frame=").and_then(|v| v.trim().parse::<u64>().ok()) {
                sample.1 = n;
            }
            if let Some(value) = line.strip_prefix("total_size=") {
                sample.2 = value.trim().parse::<u64>().ok();
            }
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()) {
                sample.0 = us / 1e6;
            }
            if line.starts_with("progress=") {
                let _ = progress_tx.send(sample);
                sample = (0., 0, None);
            }
        }
        // Preserve the last frame/time even if FFmpeg exits mid-report.
        if sample != (0., 0, None) { let _ = progress_tx.send(sample); }
    }));
    let began = Instant::now();
    let mut note = "";
    let mut next_log = began;
    let mut next_check = began;
    let mut advanced = began;
    let mut high_water = (0., 0u64);
    #[cfg(windows)]
    let mut budget = scheduling::Background::default();
    let status = loop {
        // This is the monitored offline worker, never the live ingest process.
        #[cfg(windows)]
        if monitored {
            budget.update(&child, crate::performance::in_tray());
        }
        if record_progress(&progress_rx, &mut high_water, &mut progress, export, &mut transfer) {
            advanced = Instant::now();
            if let Some(cb) = frames.as_mut() { cb(high_water.1); }
        }

        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(_) => note = crate::t("ffmpeg перестал отвечать"),
        }
        if stop.load(Ordering::Relaxed) {
            note = "остановлено";
        } else if began.elapsed() > max {
            note = PROCESS_TIMEOUT;
        } else if note.is_empty() && monitored && Instant::now() >= next_check {
            next_check = Instant::now() + Duration::from_secs(1);
            let (memory, critical) = export_memory(&child);
            if critical || (export && Instant::now() >= next_log) {
                next_log = Instant::now() + Duration::from_secs(10);
                crate::diagnostics::record(format_args!("FFmpeg | кадр={} время={:.2}с | {memory}", high_water.1, high_water.0));
            }
            if critical {
                note = MEMORY_STOP;
            } else if output_dir.is_some_and(|dir|crate::twitch::download_space::available_on(dir).ok().flatten().is_some_and(|free|free<4*1024*1024)) {
                note = "No space left on device";
            } else if (export || frames.is_some()) && advanced.elapsed() >= Duration::from_secs(300) {
                note = STALLED;
            }
            if !note.is_empty() { crate::diagnostics::record(format_args!("{note}")); }
        }
        if !note.is_empty() {
            let _ = child.kill();
            let _ = child.wait();
            break failed_status();
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    // Stop taking PID samples as soon as the process exits, before draining its pipes.
    if let Some(reader) = progress_reader {
        let _ = reader.join();
    }
    // try_wait can see exit before the stdout reader delivers its final report.
    // Finish counting it before the editor decides whether fallback is safe.
    record_progress(&progress_rx, &mut high_water, &mut progress, export, &mut transfer);
    if let Some(cb) = frames.as_mut() { cb(high_water.1); }
    let mut stderr = match reader.and_then(|t| t.join().ok()) {
        Some(Ok(log)) => log,
        Some(Err(e)) => return Output{status:failed_status(),stdout:vec![],stderr:e.to_string().into_bytes()},
        None if whole_log => return Output{status:failed_status(),stdout:vec![],stderr:crate::t("Не удалось прочитать анализ звука.").as_bytes().into()},
        None => vec![],
    };
    if !note.is_empty() {
        stderr.extend_from_slice(format!("
{note}").as_bytes());
    }
    Output { status, stdout: vec![], stderr }
}

fn record_progress(
    rx: &std::sync::mpsc::Receiver<(f64, u64, Option<u64>)>,
    high_water: &mut (f64, u64),
    progress: &mut Option<(f64, &mut dyn FnMut(f64))>,
    export: bool,
    transfer: &mut Option<&mut dyn FnMut(f64, Option<u64>)>,
) -> bool {
    if let Some(update) = transfer {
        let mut moved = false;
        for (seconds, _, bytes) in rx.try_iter() {
            let new_time = high_water.0.max(seconds);
            moved |= new_time > high_water.0;
            high_water.0 = new_time;
            update(new_time, bytes);
        }
        return moved;
    }
    let Some((duration, callback)) = progress else { return false; };
    let before = *high_water;
    let mut latest = None;
    for sample in rx.try_iter() {
        high_water.0 = high_water.0.max(sample.0);
        high_water.1 = high_water.1.max(sample.1);
        latest = Some(sample.0);
    }
    let moved = *high_water != before;
    if export {
        if moved { callback((high_water.0 / *duration).clamp(0.0, 0.99)); }
    } else if let Some(seconds) = latest {
        callback((seconds / *duration).clamp(0.0, 0.99));
    }
    moved
}

#[test]
fn export_progress_drains_all_reports_and_keeps_frame_only_activity() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut high_water = (0., 0);
    let mut fractions = Vec::new();
    let mut callback = |part| fractions.push(part);
    let mut progress: Option<(f64, &mut dyn FnMut(f64))> = Some((120., &mut callback));
    tx.send((0., 1, None)).unwrap(); // First frame can precede positive timestamps.
    assert!(record_progress(&rx, &mut high_water, &mut progress, true, &mut None));
    tx.send((119., 3500, Some(40_000))).unwrap();
    tx.send((0., 0, None)).unwrap(); // Do not lose progress to a final empty report.
    assert!(record_progress(&rx, &mut high_water, &mut progress, true, &mut None));
    assert!(!record_progress(&rx, &mut high_water, &mut progress, true, &mut None));
    assert_eq!(high_water, (119., 3500));
    assert_eq!(fractions, [0., 0.99]);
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
    spawn_owned(&mut c)
}

/// Как spawn без stdout, но ошибки ffmpeg можно прочитать: по ним видно, почему он завершился.
/// Читать stderr нужно обязательно, иначе ffmpeg встанет на полном канале.
pub fn spawn_logged<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> std::io::Result<Child> {
    let mut c = base_cmd();
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    spawn_owned(&mut c)
}

fn in_args(src: &str) -> Vec<String> {
    if src.starts_with("http") {
        vec!["-rw_timeout".into(), RW_TIMEOUT.into(), "-user_agent".into(), UA.into(), "-i".into(), src.into()]
    } else {
        vec!["-i".into(), src.into()]
    }
}

#[cfg(test)]
/// Перекодирует границы с точностью до кадра, включая клипы между ключевыми кадрами.
pub fn cut_exact(src: &str, start: f64, duration: f64, out: &Path, stop: &AtomicBool) -> Output {
    cut_exact_on_track(src, start, duration, out, stop, None)
}

pub(crate) fn cut_vod(src: &str, start: f64, duration: f64, out: &Path, stop: &AtomicBool) -> Output {
    let mut args = vec![String::from("-loglevel"), String::from("warning")];
    args.extend(exact_args(src, start, duration, out, video_args(19, true, false).0, &clip_audio_map(None)));
    run_stoppable(&args, stop, Duration::from_secs(1800))
}

// Only the historical automatic selection permits a silent input. A missing
// explicit stream must not turn a microphone clip into a silent/game clip.
fn clip_audio_map(track: Option<usize>) -> String {
    track.map_or_else(|| "0:a:0?".to_owned(), |i| format!("0:a:{i}"))
}

pub(crate) fn cut_exact_on_track(src: &str, start: f64, duration: f64, out: &Path, stop: &AtomicBool, track: Option<usize>) -> Output {
    let args = exact_args(src, start, duration, out, video_args(19, true, false).0, &clip_audio_map(track));
    run_stoppable(&args, stop, Duration::from_secs(1800))
}

/// OBS can skip video frames or stop writing audio before the last video PTS.
/// Preserve all optional tracks, including their offsets, on one bounded timeline.
pub(crate) fn cut_obs_replay(src: &str, start: f64, duration: f64, out: &Path, stop: &AtomicBool) -> Output {
    if stop.load(Ordering::Acquire) || !start.is_finite() || start < 0. || !duration.is_finite() || duration < 0.001 {
        return Output { status: failed_status(), stdout: vec![], stderr: b"Invalid or cancelled OBS replay".to_vec() };
    }
    let length = format!("{duration:.6}");
    let mut args = vec!["-ss".into(), format!("{start:.6}")];
    args.extend(["-threads:v", "2", "-filter_threads", "2", "-filter_complex_threads", "2",
        "-protocol_whitelist", "file", "-i", src, "-t", &length,
        "-map", "0:v:0", "-map", "0:a?", "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2",
        // A VFR source can report the muxer's clock (e.g. 1000 Hz) as its frame rate.
        "-fps_mode:v", "cfr", "-fpsmax:v", "120",
    ].map(String::from));
    args.extend(video_args(19, true, false).0);
    args.push("-af".into());
    args.push(format!("aresample=async=1:first_pts=0,apad=whole_dur={length},atrim=duration={length}"));
    args.extend(EXPORT_AAC.map(String::from));
    args.extend(["-movflags", "+faststart"].map(String::from));
    args.push(out.to_string_lossy().into_owned());
    run_stoppable(&args, stop, Duration::from_secs(1800))
}

fn exact_args(src: &str, start: f64, duration: f64, out: &Path, video: Vec<String>, audio_map: &str) -> Vec<String> {
    let mut args = vec!["-ss".into(), format!("{start:.3}")];
    args.extend(["-threads:v", "2", "-filter_threads", "2", "-filter_complex_threads", "2"].map(String::from));
    args.extend(in_args(src));
    args.extend(["-t".into(), format!("{duration:.3}")]);
    args.extend(["-map", "0:v:0", "-map", audio_map, "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2"].map(String::from));
    args.extend(video);
    args.extend(EXPORT_AAC.map(String::from));
    args.extend(["-movflags", "+faststart"].map(String::from));
    args.push(out.to_string_lossy().into_owned());
    args
}

/// Копируем только горизонтальный AVC с независимым первым кадром каждой части.
/// По одному пакету на разрез, без сканирования записи целиком.
#[derive(serde::Deserialize)]
struct SlicePacket {
    pts: u64, dts: u64, duration: u64, size: String, pos: String, flags: String,
}

impl SlicePacket {
    fn read_from(&self, file: &mut std::fs::File) -> Option<Vec<u8>> {
        use std::io::{Seek, SeekFrom};
        let size = self.size.parse::<usize>().ok()?;
        if size > 8 * 1024 * 1024 { return None; }
        let mut data = vec![0; size];
        file.seek(SeekFrom::Start(self.pos.parse().ok()?)).ok()?;
        file.read_exact(&mut data).ok()?;
        Some(data)
    }
}

#[derive(serde::Deserialize)]
struct SliceProbe {
    packets: Vec<SlicePacket>,
    streams: Vec<serde_json::Value>,
    format: serde_json::Value,
}

fn slice_probe(file: &Path, intervals: &str, stop: &AtomicBool) -> Option<SliceProbe> {
    if stop.load(Ordering::Relaxed) { return None; }
    let exe = ffprobe()?;
    let mut child = crate::ff::spawn_owned(hide(&mut Command::new(exe)).args([
        "-v", "error", "-protocol_whitelist", "file", "-select_streams", "v:0",
        "-read_intervals", intervals, "-show_entries",
        "packet=pts,dts,duration,size,pos,flags:stream=codec_name,codec_tag_string,start_pts,time_base,duration_ts,nb_frames,field_order,has_b_frames,nal_length_size,is_avc,pix_fmt:format=format_name,start_time",
        "-of", "json", "-i",
    ]).arg(file).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())).ok()?;
    let stdout = child.stdout.take()?;
    let mut stderr = child.stderr.take()?;
    let reader = std::thread::spawn(move || {
        serde_json::from_reader::<_, SliceProbe>(BufReader::new(stdout.take(16 * 1024 * 1024))).ok()
    });
    let errors = std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()).ok());
    let began = Instant::now();
    while !matches!(child.try_wait(), Ok(Some(_))) {
        if stop.load(Ordering::Relaxed) || began.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if !child.wait().ok()?.success() || errors.join().ok()?? != 0 || stop.load(Ordering::Relaxed) {
        return None;
    }
    reader.join().ok()?
}

/// Флаг K бывает и у точки восстановления. Для начала отдельного файла нужен IDR.
fn slice_idr(mut packet: &[u8]) -> bool {
    while packet.len() >= 5 {
        let n = u32::from_be_bytes(packet[..4].try_into().unwrap()) as usize;
        if n == 0 || n > packet.len() - 4 || packet[4] & 0x80 != 0 { return false; }
        match packet[4] & 31 {
            5 => return n > 1 && packet[4] & 0x60 != 0,
            6..=9 | 12 => packet = &packet[4 + n..],
            _ => return false,
        }
    }
    false
}

pub(crate) struct SliceCopy {
    source: PathBuf,
    keys: Vec<SlicePacket>,
    timescale: u64,
    step: u64,
}

impl SliceCopy {
    pub(crate) fn plan(src: &Path, seconds: u32, total: usize, duration: f64, stop: &AtomicBool) -> Option<Self> {
        if !src.extension()?.eq_ignore_ascii_case("mp4") || !src.is_file()
            || !(2..=256).contains(&total) || seconds == 0 || !duration.is_finite() { return None; }
        let intervals = (0..total).map(|i| format!("{}%+#1", i as u64 * u64::from(seconds)))
            .collect::<Vec<_>>().join(",");
        let probe = slice_probe(src, &intervals, stop)?;
        let track = probe.streams.first()?;
        if probe.packets.len() != total || probe.format["start_time"] != "0.000000"
            || !probe.format["format_name"].as_str()?.split(',').any(|s| s == "mp4")
            || track["codec_name"] != "h264" || track["codec_tag_string"] != "avc1"
            || track["has_b_frames"] != 0 || track["start_pts"] != 0
            || track["field_order"] != "progressive" || track["pix_fmt"] != "yuv420p"
            || track["is_avc"] != "true" || track["nal_length_size"] != "4" { return None; }
        let timescale = track["time_base"].as_str()?.strip_prefix("1/")?.parse::<u64>().ok()?;
        let step = probe.packets.first()?.duration;
        let frames = track["nb_frames"].as_str()?.parse::<u64>().ok()?;
        let ticks = track["duration_ts"].as_u64()?;
        let stride = timescale.checked_mul(u64::from(seconds))?;
        if timescale == 0 || step == 0 || stride % step != 0 || stride / step > 24_000
            || step.checked_mul(frames)? != ticks || (ticks as f64 / timescale as f64 - duration).abs() > 0.000001 {
            return None;
        }
        let mut file = std::fs::File::open(src).ok()?;
        for (i, p) in probe.packets.iter().enumerate() {
            if stop.load(Ordering::Relaxed) || !matches!(p.flags.as_str(), "K__" | "K_")
                || p.pts != stride.checked_mul(i as u64)? || p.pts != p.dts || p.duration != step
                || p.pts >= ticks || !slice_idr(&p.read_from(&mut file)?) { return None; }
        }
        Some(Self { source: src.to_owned(), keys: probe.packets, timescale, step })
    }

    fn verify(&self, out: &Path, first: &SlicePacket, ticks: u64, stop: &AtomicBool) -> Option<()> {
        // Проверяем только готовую часть. Один лишний пакет, преролл или пропуск → перекодирование.
        let count = ticks / self.step;
        if count == 0 || count > 24_000 || !ticks.is_multiple_of(self.step) { return None; }
        let result = slice_probe(out, &format!("%+#{}", count + 1), stop)?;
        let track = result.streams.first()?;
        if track["time_base"] != format!("1/{}", self.timescale) || track["start_pts"] != 0
            || track["duration_ts"] != ticks || track["nb_frames"].as_str()?.parse::<u64>().ok()? != count
            || result.packets.len() as u64 != count
            || result.packets.first()?.flags != first.flags { return None; }
        // Сравниваем сам IDR побайтно. Остальные пакеты проверяем по времени без хеширования записи.
        let original = first.read_from(&mut std::fs::File::open(&self.source).ok()?)?;
        let copied = result.packets.first()?.read_from(&mut std::fs::File::open(out).ok()?)?;
        if original != copied || !slice_idr(&copied) { return None; }
        for (i, p) in result.packets.iter().enumerate() {
            if p.pts != i as u64 * self.step || p.pts != p.dts || p.duration != self.step
                || !matches!(p.flags.as_str(), "K__" | "K_" | "___" | "__") { return None; }
        }
        Some(())
    }

    pub(crate) fn try_part(&self, index: usize, range: (f64, f64), out: &Path,
        stop: &AtomicBool, progress: &mut dyn FnMut(f64)) -> bool {
        let (start, duration) = range;
        let Some(first) = self.keys.get(index) else { return false; };
        let ticks = (duration * self.timescale as f64).round() as u64;
        if stop.load(Ordering::Relaxed) || start != first.pts as f64 / self.timescale as f64
            || (duration - ticks as f64 / self.timescale as f64).abs() > 0.000001 { return false; }
        // Аудиопакеты не обязаны совпадать с границами видео. Обрезаем звук по сэмплам.
        let mut args = [
            "-xerror", "-ss", &format!("{start:.6}"), "-i", &self.source.to_string_lossy(), "-t", &format!("{duration:.6}"),
            "-map", "0:v:0", "-map", "0:a:0?", "-map_chapters", "-1", "-map_metadata", "-1",
            "-c:v", "copy", "-af", &format!("atrim=0:{duration:.6}"),
        ].map(String::from).to_vec();
        args.extend(EXPORT_AAC.map(String::from));
        args.extend(["-movflags", "+faststart", &out.to_string_lossy()].map(String::from));
        let result = run_monitored(&args, stop, Duration::from_secs(1800), Some((duration, progress)));
        if ok(&result) && result.stderr.is_empty() && self.verify(out, first, ticks, stop).is_some() {
            return true;
        }
        // The caller owns a reserved staging file. Keep its file identity
        // through a retry that re-encodes instead of copying packets.
        false
    }
}

#[cfg(test)]
mod slice_copy_tests {
    use super::*;

    #[test]
    fn only_avc_idr_can_start_a_part() {
        assert!(slice_idr(&[0, 0, 0, 2, 0x65, 1]));
        assert!(slice_idr(&[0, 0, 0, 2, 0x06, 1, 0, 0, 0, 2, 0x65, 1]));
        assert!(!slice_idr(&[0, 0, 0, 2, 0x41, 1]));
        assert!(!slice_idr(&[0, 0, 0, 9, 0x65, 1]));
        assert!(!slice_idr(&[0, 0, 0, 0]));
    }

    fn decoded_frames(path: &Path) -> Vec<String> {
        let result = run(&["-i", &path.to_string_lossy(), "-map", "0:v:0", "-f", "framemd5", "-"]);
        assert!(ok(&result), "{}", err_text(&result));
        String::from_utf8_lossy(&result.stdout).lines().filter(|s| !s.starts_with('#'))
            .map(|s| s.rsplit(',').next().unwrap().trim().to_owned()).collect()
    }

    #[test]
    #[ignore = "Локальный прогон с ffmpeg, ffprobe и libx264"]
    fn aligned_and_misaligned_cuts() {
        let work = std::env::temp_dir().join(format!("fc-copy-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&work).unwrap();
        let stop = AtomicBool::new(false);
        let source = work.join("source.mp4");
        let src = source.to_string_lossy();
        let generate = |b_frames: &str| {
            let video = run(&["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=30",
                "-f", "lavfi", "-i", "sine=sample_rate=48000:frequency=420", "-c:v", "libx264",
                "-preset", "ultrafast", "-threads", "1", "-g", "60", "-keyint_min", "60", "-sc_threshold", "0",
                "-bf", b_frames, "-c:a", "aac", "-t", "5.3", &src]);
            assert!(ok(&video), "{}", err_text(&video));
        };
        generate("0");
        let plan = SliceCopy::plan(&source, 2, 3, 5.3, &stop).expect("разрезы точно по IDR");
        let output = work.join("part.mp4");
        let mut frames = vec![];
        for (i, range) in [(0., 2.), (2., 2.), (4., 1.3)].into_iter().enumerate() {
            assert!(plan.try_part(i, range, &output, &stop, &mut |_| {}));
            assert!(probe(&output.to_string_lossy()).2);
            frames.extend(decoded_frames(&output));
        }
        assert_eq!(frames.len(), 159);
        assert_eq!(frames, decoded_frames(&source));
        assert!(plan.verify(&output, &plan.keys[0], 39 * plan.step, &stop).is_none());
        assert!(plan.verify(&output, &plan.keys[2], 38 * plan.step, &stop).is_none());
        assert!(SliceCopy::plan(&source, 1, 6, 5.3, &stop).is_none());
        let mut gpu = false;
        slice_exact(&src, (1., 1.), &output, None, &mut gpu, &stop, |_| {}).unwrap();
        assert_eq!(decoded_frames(&output).len(), 30);
        generate("2");
        assert!(SliceCopy::plan(&source, 2, 3, 5.3, &stop).is_none());
        std::fs::remove_dir_all(&work).unwrap();
    }
}

/// Один декодер на оба файла. Вертикальный кадр берём из оригинала, до сжатия исходника для редактора.
pub fn slice_exact(src: &str, range: (f64, f64), out: &Path, vertical: Option<(&Path, &str)>, gpu: &mut bool, stop: &AtomicBool, progress: impl FnMut(f64)) -> Result<(), String> {
    slice_exact_on_track(src, range, out, vertical, gpu, stop, None, progress)
}

pub(crate) fn slice_exact_on_track(
    src: &str, range: (f64, f64), out: &Path, vertical: Option<(&Path, &str)>,
    gpu: &mut bool, stop: &AtomicBool, track: Option<usize>, mut progress: impl FnMut(f64),
) -> Result<(), String> {
    let (start, duration) = range;
    let audio_map = clip_audio_map(track);
    let mut render = |gpu| {
        let (video, hardware) = video_args(19, true, gpu);
        let mut args = exact_args(src, start, duration, out, video.clone(), &audio_map);
        if let Some((path, mode)) = vertical {
            // Ограничиваем и вход, иначе после окончания первой дорожки вторая прочитает весь ролик.
            args.splice(2..2, ["-t".into(), format!("{duration:.3}")]);
            let graph = if mode == "fill" { VERTICAL_FILL } else { VERTICAL };
            args.extend(["-filter_complex", graph, "-map", "[v]", "-map", &audio_map].map(String::from));
            args.extend(video);
            args.extend(EXPORT_AAC.map(String::from));
            args.extend(["-movflags", "+faststart"].map(String::from));
            args.push(path.to_string_lossy().into_owned());
        }
        let result = run_monitored(&args, stop, Duration::from_secs(2 * 60 * 60), Some((duration, &mut progress)));
        (result, hardware)
    };
    let (mut result, hardware) = render(*gpu);
    if hardware && !ok(&result) && !stop.load(Ordering::Relaxed)
        && !stalled(&result) && !memory_error(result.status.code(), &result.stderr) {
        *gpu = false; // Не пробуем снова на каждой части этой же записи.
        result = render(false).0;
    }
    if ok(&result) {
        Ok(())
    } else {
        let _ = std::fs::remove_file(out);
        if let Some((path, _)) = vertical {
            let _ = std::fs::remove_file(path);
        }
        Err(err_text(&result))
    }
}

/// Длительность, размер кадра и есть ли звук.
pub fn probe(path: &str) -> (f64, (u32, u32), bool) {
    probe_info(&probe_log(path),(1280,720))
}

pub(crate) fn probe_for_analysis(path: &str, track: Option<usize>) -> Result<(f64, (u32, u32), bool), String> {
    let Some(index) = track else { return Ok(probe(path)); };
    let (duration, size, voices) = editor_info(path);
    if voices.get(index).is_none() {
        return Err(crate::t("Не удалось прочитать выбранную звуковую дорожку. Открой запись заново.").into());
    }
    Ok((duration, size, true))
}

pub(crate) fn import_video_duration(path:&str)->Option<f64> {
    let log=probe_log(path);
    let streams=log.lines().filter(|l| l.trim_start().starts_with("Stream #") && !l.contains("attached pic"))
        .collect::<Vec<_>>().join("\n");
    let (w,h)=probe_info(&streams,(0,0)).1;
    (w>0 && h>0).then(||probe_info(&log,(0,0)).0)
}

fn probe_log(path: &str) -> String {
    let out = run_stoppable(&["-loglevel", "info", "-i", path], &AtomicBool::new(false), Duration::from_secs(8));
    String::from_utf8_lossy(&out.stderr).into_owned()
}

pub fn editor_info(path: &str) -> (f64, (u32, u32), Vec<crate::cinema::Voice>) {
    editor_info_tracked(path, &AtomicBool::new(false))
}

// Undo runs on the UI thread. Keep its original single bounded read.
pub(crate) fn restored_voices(path: &str) -> Vec<crate::cinema::Voice> {
    crate::cinema::voices(&probe_log(path))
}

pub(crate) fn editor_info_tracked(path: &str, stop: &AtomicBool) -> (f64, (u32, u32), Vec<crate::cinema::Voice>) {
    read_editor_info(stop, |limit| run_stoppable(&["-loglevel", "info", "-i", path], stop, limit))
}

fn clean_timeout(out: &Output) -> bool {
    out.stderr.strip_suffix(PROCESS_TIMEOUT.as_bytes()) == Some(b"\n")
}

// A normal 'ffmpeg -i <file>' has no output target and exits with code 1.
// Retry only our own empty timeout, never a silent video or a decoder error.
fn read_editor_info(stop: &AtomicBool, mut probe: impl FnMut(Duration) -> Output)
    -> (f64, (u32, u32), Vec<crate::cinema::Voice>)
{
    for seconds in [8, 24] {
        if stop.load(Ordering::Acquire) { break; }
        let out = probe(Duration::from_secs(seconds));
        if stop.load(Ordering::Acquire) { break; }
        if clean_timeout(&out) {
            crate::diagnostics::record(format_args!(
                "Чтение дорожек | истекло время проверки {seconds} с | повтор={}", seconds == 8));
            continue;
        }
        let log = String::from_utf8_lossy(&out.stderr);
        let (len, size, _) = probe_info(&log, (1280, 720));
        return (len, size, crate::cinema::voices(&log));
    }
    (0., (0, 0), vec![])
}

#[test]
fn editor_metadata_only_retries_an_empty_timeout_and_honors_cancel() {
    let stop = AtomicBool::new(false);
    let output = |message: &str| Output {
        status: failed_status(), stdout: vec![], stderr: message.as_bytes().to_vec(),
    };
    let timeout = format!("\n{PROCESS_TIMEOUT}");
    let movie = "Duration: 00:00:04.00\nStream #0:0: Video: h264, yuv420p, 1280x720";
    let mut limits = Vec::new();
    let (len, size, voices) = read_editor_info(&stop, |limit| {
        limits.push(limit.as_secs());
        if limits.len() == 1 { return output(&timeout); }
        output(&format!("{movie}\nStream #0:1(rus): Audio: aac (default)\nStream #0:2(eng): Audio: aac"))
    });
    assert_eq!(limits, [8, 24]);
    assert_eq!((len, size, voices.len()), (4., (1280, 720), 2));
    assert!(voices[0].default && voices[1].language == "eng");
    for err in [movie, "Invalid data", "Cannot allocate memory", &format!("corrupt packet{timeout}")] {
        let mut calls = 0;
        let info = read_editor_info(&stop, |_| { calls += 1; output(err) });
        assert_eq!(calls, 1);
        assert!(info.2.is_empty());
        if err == movie { assert_eq!(info.0, 4.); }
    }
    let mut count = 0;
    assert_eq!(read_editor_info(&stop, |_| { count += 1; output(&timeout) }).0, 0.);
    assert_eq!(count, 2);
    assert_eq!(read_editor_info(&stop, |_| {
        stop.store(true, Ordering::Release);
        output(&timeout)
    }).0, 0.);
    assert_eq!(read_editor_info(&stop, |_| panic!("already cancelled")).0, 0.);
}

pub fn export_probe(path:&str, stop:&AtomicBool) -> (f64,(u32,u32),bool) {
    if stop.load(Ordering::Acquire) { return (0.,(0,0),false); }
    let out = run_stoppable(&["-loglevel","info","-i",path],stop,Duration::from_secs(30));
    // Для экспорта размеры обязательны. Не подставляем размер превью при сбое.
    probe_info(&String::from_utf8_lossy(&out.stderr),(0,0))
}

pub(crate) fn probe_info(err:&str, fallback:(u32,u32)) -> (f64,(u32,u32),bool) {
    let dur = regex::Regex::new(r"Duration: (\d+):(\d+):([\d.]+)")
        .unwrap()
        .captures(err)
        .map(|m| m[1].parse::<f64>().unwrap_or(0.0) * 3600.0 + m[2].parse::<f64>().unwrap_or(0.0) * 60.0 + m[3].parse::<f64>().unwrap_or(0.0))
        .unwrap_or(0.0);
    let size = regex::Regex::new(r"Video:.*?, (\d{2,5})x(\d{2,5})")
        .unwrap()
        .captures(err)
        .and_then(|m| Some((m[1].parse().ok()?, m[2].parse().ok()?)))
        .unwrap_or(fallback);
    let audio = regex::Regex::new(r"Stream #.*Audio:").unwrap().is_match(err);
    (dur, size, audio)
}

#[test]
fn export_does_not_invent_video_dimensions_on_probe_failure() {
    assert_eq!(probe_info("timeout",(0,0)).1,(0,0));
    assert_eq!(probe_info("Stream #0: Video: h264, yuv420p, 3840x2160",(0,0)).1,(3840,2160));
}

pub fn media_duration(path: &str) -> f64 {
    probe(path).0
}

/// У libvpx сохраняется альфа WebM. Для WebM с другим кодеком оставляем обычный декодер.
pub fn webm_decoder(path: &str) -> Option<&'static str> {
    if !path.to_ascii_lowercase().ends_with(".webm") {
        return None;
    }
    webm_codec(&probe_log(path))
}

pub(crate) fn webm_codec(info: &str) -> Option<&'static str> {
    if info.contains("Video: vp9") {
        Some("libvpx-vp9")
    } else if info.contains("Video: vp8") {
        Some("libvpx")
    } else {
        None
    }
}

/// Длина видеодорожки из заголовка файла, если она там указана.
pub fn video_duration_hint(path: &str) -> Option<f64> {
    duration_hint(path,None)
}

/// The process monitor can stop a perfectly good file. Report that as a
/// resource or time limit rather than evidence of broken media.
pub(crate) fn inspection_failure(out: &Output) -> Option<&'static str> {
    if memory_error(out.status.code(), &out.stderr) {
        Some(crate::t("Не хватило памяти для проверки видео. Снизь число одновременных экспортов и повтори попытку."))
    } else if out.stderr.starts_with(crate::t("ffmpeg не запустился").as_bytes()) {
        Some(crate::t("Не удалось запустить FFmpeg для проверки. Проверь установку FFmpeg."))
    } else if stalled(out) || out.stderr.ends_with(PROCESS_TIMEOUT.as_bytes()) {
        Some(crate::t("Время проверки видео истекло. Файл не опубликован. Дождись завершения других задач и повтори экспорт."))
    } else {
        None
    }
}

pub(crate) fn export_duration(path: &str, stop: &AtomicBool) -> Result<f64, String> {
    if let Some(duration) = duration_hint(path, Some(stop)) {
        return Ok(duration);
    }
    if stop.load(Ordering::Acquire) { return Err("остановлено".into()); }
    let out = run_stoppable(&["-loglevel", "info", "-i", path], stop, Duration::from_secs(30));
    if let Some(error) = inspection_failure(&out) { return Err(error.into()); }
    // With no destination FFmpeg exits unsuccessfully even for a valid header.
    let seconds = probe_info(&String::from_utf8_lossy(&out.stderr), (0, 0)).0;
    (seconds.is_finite() && seconds > 0.).then_some(seconds)
        .ok_or_else(|| crate::t("Не удалось прочитать длительность сохранённого видео.").into())
}

/// Check the declared bounds of our seekable, non-fragmented FFmpeg exports.
fn bounded_mp4(mut reader: impl Read + std::io::Seek, bytes: u64, stop: &AtomicBool) -> bool {
    let (mut offset, mut file_type, mut movie, mut media) = (0_u64, false, false, false);
    for _ in 0..256 {
        if stop.load(Ordering::Acquire) { return false; }
        if offset == bytes { return file_type && movie && media; }
        if bytes - offset < 8 || reader.seek(std::io::SeekFrom::Start(offset)).is_err() { return false; }
        let mut header = [0; 8];
        if reader.read_exact(&mut header).is_err() { return false; }
        let (size, width) = match u32::from_be_bytes(header[..4].try_into().unwrap()) {
            0 => return false, // Size-to-EOF cannot establish completeness after truncation.
            1 => {
                let mut extended = [0; 8];
                if bytes - offset < 16 || reader.read_exact(&mut extended).is_err() { return false; }
                (u64::from_be_bytes(extended), 16)
            }
            n => (u64::from(n), 8),
        };
        if size < width || size > bytes - offset { return false; }
        match &header[4..] {
            b"ftyp" => file_type = size > width,
            b"moov" => movie = size > width,
            b"mdat" => media |= size > width,
            _ => {}
        }
        offset += size;
    }
    false
}

// FFmpeg writes a finite Matroska Segment size on closing a seekable output.
fn complete_mkv(mut file: std::fs::File, bytes: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    fn size(file: &mut std::fs::File) -> Option<u64> {
        let mut first = [0];
        file.read_exact(&mut first).ok()?;
        let n = first[0].leading_zeros() as usize;
        if n >= 8 { return None; }
        let mut buf = [0u8; 8];
        buf[7-n] = first[0] & (0x7f >> n);
        file.read_exact(&mut buf[8-n..]).ok()?;
        let value = u64::from_be_bytes(buf);
        (value < (1u64 << (7*(n+1)))-1).then_some(value)
    }
    let mut tag = [0; 4];
    if file.read_exact(&mut tag).is_err() || tag != [0x1a,0x45,0xdf,0xa3] { return false; }
    let Some(header) = size(&mut file) else { return false; };
    if file.seek(SeekFrom::Current(header as i64)).is_err()
        || file.read_exact(&mut tag).is_err() || tag != [0x18,0x53,0x80,0x67] { return false; }
    let Some(segment) = size(&mut file) else { return false; };
    segment > 0 && file.stream_position().ok().and_then(|p|p.checked_add(segment)) == Some(bytes)
}

pub(crate) fn complete_container(path: &Path, stop: &AtomicBool) -> bool {
    if stop.load(Ordering::Acquire) { return false; }
    let Ok(file) = std::fs::File::open(path) else { return false; };
    let Ok(metadata) = file.metadata() else { return false; };
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mkv")) {
        complete_mkv(file, metadata.len())
    } else {
        bounded_mp4(file, metadata.len(), stop)
    }
}

#[test]
fn inspection_failure_distinguishes_time_and_resource_limits_from_corruption() {
    let check = |stderr: &str| inspection_failure(&Output {
        status: failed_status(), stdout: vec![], stderr: stderr.as_bytes().to_vec(),
    });
    for note in [PROCESS_TIMEOUT, STALLED] {
        assert!(check(&format!("\n{note}")).unwrap().contains("Время проверки"));
    }
    assert!(check("Cannot allocate memory").unwrap().contains("памяти"));
    assert!(check("ffmpeg не запустился").unwrap().contains("запустить"));
    assert_eq!(check("Invalid data found"), None);
}

#[test]
fn container_rejects_faststart_mp4_with_missing_payload() {
    let Some(probe)=ffprobe() else { return; };
    let dir = crate::live::SessionDir::new("mp4-integrity").unwrap();
    let clean=dir.0.join("clean.mp4");
    let torn=dir.0.join("torn.mp4");
    let missing_tail=dir.0.join("missing-tail.mp4");
    let r=run(&["-f","lavfi","-i","testsrc2=s=320x180:r=30:d=3",
        "-c:v","libx264","-preset","ultrafast","-movflags","+faststart",&clean.to_string_lossy()]);
    assert!(ok(&r),"{}",err_text(&r));
    let bytes=std::fs::read(&clean).unwrap();
    std::fs::write(&torn,&bytes[..bytes.len()*55/100]).unwrap();
    // Cut cleanly at a packet boundary, leaving both old sample locations decodable.
    let index=Command::new(probe).args(["-v","error","-select_streams","v:0","-show_packets",
        "-show_entries","packet=pos,size","-of","json",&clean.to_string_lossy()]).output().unwrap();
    assert!(ok(&index),"{}",err_text(&index));
    let index:serde_json::Value=serde_json::from_slice(&index.stdout).unwrap();
    let packets=index["packets"].as_array().unwrap();
    let last=&packets[packets.len()-4];
    let end=last["pos"].as_str().unwrap().parse::<usize>().unwrap()
        + last["size"].as_str().unwrap().parse::<usize>().unwrap();
    std::fs::write(&missing_tail,&bytes[..end]).unwrap();
    let stop=AtomicBool::new(false);
    let secs=export_duration(&clean.to_string_lossy(), &stop).unwrap();
    assert!((secs-3.0).abs()<0.01);
    assert!((export_duration(&torn.to_string_lossy(), &stop).unwrap()-secs).abs()<0.01);
    assert!(complete_container(&clean,&stop));
    assert!(!complete_container(&torn,&stop));
    assert!((export_duration(&missing_tail.to_string_lossy(), &stop).unwrap()-secs).abs()<0.01);
    let sample=run(&["-xerror","-abort_on","empty_output","-threads","2","-ss","2.75","-i",&missing_tail.to_string_lossy(),
        "-map","0:v:0","-frames:v","1","-f","null","-"]);
    assert!(ok(&sample),"old video sample was meant to succeed: {}", err_text(&sample));
    assert!(!complete_container(&missing_tail,&stop));
    stop.store(true,Ordering::Release);
    assert!(!complete_container(&clean,&stop));
}

#[test]
fn export_mp4_bounds_support_extended_boxes_and_reject_open_ended_media() {
    let stop=AtomicBool::new(false);
    let mut boxes=Vec::new();
    for tag in [b"ftyp", b"moov"] {
        boxes.extend(9_u32.to_be_bytes());
        boxes.extend(tag);
        boxes.push(1);
    }
    let offset=boxes.len();
    boxes.extend(1_u32.to_be_bytes());
    boxes.extend(b"mdat");
    boxes.extend(17_u64.to_be_bytes());
    boxes.push(1);
    let n=boxes.len() as u64;
    assert!(bounded_mp4(std::io::Cursor::new(&boxes),n,&stop));
    assert!(!bounded_mp4(std::io::Cursor::new(&boxes[..boxes.len()-1]),n-1,&stop));
    boxes[offset..offset+4].copy_from_slice(&0_u32.to_be_bytes());
    assert!(!bounded_mp4(std::io::Cursor::new(&boxes),n,&stop));
}

fn duration_hint(path:&str, stop:Option<&AtomicBool>) -> Option<f64> {
    if let Some(exe) = ffprobe() {
        let mut cmd=Command::new(exe);
        hide(&mut cmd).args([
            "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=duration:stream_tags=duration",
            "-of", "default=noprint_wrappers=1:nokey=1", path,
        ]).stdin(Stdio::null());
        let bytes = if let Some(flag)=stop {
            if flag.load(Ordering::Acquire) { return None; }
            let mut child=spawn_owned(cmd.stderr(Stdio::null()).stdout(Stdio::piped())).ok()?;
            let mut pipe=child.stdout.take()?;
            let reader=std::thread::spawn(move || {
                let mut out=Vec::new();
                let _ = pipe.read_to_end(&mut out);
                out
            });
            let started=Instant::now();
            let ok=loop {
                match child.try_wait() {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) if !flag.load(Ordering::Acquire) && started.elapsed()<Duration::from_secs(30) =>
                        std::thread::sleep(Duration::from_millis(40)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                }
            };
            let output=reader.join().ok()?;
            if !ok { return None; }
            output
        } else { cmd.output().ok()?.stdout };
        return String::from_utf8_lossy(&bytes).lines().find_map(parse_video_duration);
    }

    None
}

fn parse_video_duration(line: &str) -> Option<f64> {
    // В MKV у самой дорожки часто стоит N/A, но в её теге DURATION уже есть точное время.
    let line = line.trim();
    let seconds = if let Ok(sec) = line.parse::<f64>() {
        sec
    } else {
        let mut parts = line.split(':');
        let hours = parts.next()?.parse::<u64>().ok()?;
        let minutes = parts.next()?.parse::<u64>().ok()?;
        let seconds = parts.next()?.parse::<f64>().ok()?;
        if parts.next().is_some() || minutes >= 60 || !(0.0..60.0).contains(&seconds) { return None; }
        hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds
    };
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

/// Длина видеодорожки. Контейнер может продолжаться после последнего кадра из-за звука.
pub fn video_duration(path: &str) -> f64 {
    video_duration_stoppable(path, &AtomicBool::new(false))
}

pub fn video_duration_stoppable(path: &str, stop: &AtomicBool) -> f64 {
    if stop.load(Ordering::Relaxed) { return 0.0; }
    if let Some(duration) = duration_hint(path,Some(stop)) {
        return duration;
    }
    if stop.load(Ordering::Acquire) {return 0.;}
    // В старой поставке может быть только FFmpeg. Сканируем пакеты без декодирования кадров.
    let Ok(mut child) = spawn(&["-i", path, "-map", "0:v:0", "-c:v", "copy", "-f", "framecrc", "-"], true) else {
        return 0.0;
    };
    let stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut time_base = 0.0;
        let mut last_end = 0.0f64;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some((num, den)) = line.strip_prefix("#tb 0: ").and_then(|s| s.split_once('/')) {
                if let (Ok(num), Ok(den)) = (num.trim().parse::<f64>(), den.trim().parse::<f64>()) {
                    time_base = num / den;
                }
            } else if !line.starts_with('#') {
                let mut fields = line.split(',').skip(2).map(str::trim);
                if let (Some(pts), Some(len)) = (fields.next(), fields.next())
                    && let (Ok(pts), Ok(len)) = (pts.parse::<f64>(), len.parse::<f64>()) {
                    last_end = last_end.max(pts + len);
                    }
            }
        }
        last_end * time_base
    });
    let started = Instant::now();
    while !reader.is_finished() {
        if stop.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(600) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let duration = reader.join().unwrap_or_default();
    if child.wait().is_ok_and(|status| status.success()) { duration } else { 0.0 }
}

/// Читает строки ffmpeg с метаданными и собирает числа после `key=`.
fn read_values(args: Vec<String>, key: &str, stop: Option<&AtomicBool>, mut each: impl FnMut(usize)) -> Vec<f64> {
    // A static film can run a long time without a scene change.
    let idle = Duration::from_secs(if key == "pts_time:" { 7200 } else { 120 });
    let key = key.to_owned();
    let mut out = vec![];
    let _ = read_metadata(args, stop, idle, false, move |line| {
        line.split_once(key.as_str()).map(|(_, raw)| raw.trim().parse::<f64>().unwrap_or(f64::NAN))
    }, |value| {
        out.push(value);
        each(out.len());
    });
    out
}

fn read_metadata<T: Send + 'static>(
    args: Vec<String>, stop: Option<&AtomicBool>, idle: Duration, remote: bool,
    mut parse: impl FnMut(&str) -> Option<T> + Send + 'static, mut consume: impl FnMut(T),
) -> Result<(), String> {
    use std::sync::mpsc::{sync_channel, RecvTimeoutError};
    let cancelled = || stop.is_some_and(|s| s.load(Ordering::Relaxed));
    if cancelled() { return Err("остановлено".into()); }
    let (mut child, report) = if remote {
        spawn_vod_audio(&args).map(|(child, report)| (child, Some(report)))
    } else {
        spawn(&args, true).map(|child| (child, None))
    }.map_err(|_| crate::t("Не удалось запустить FFmpeg."))?;
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = sync_channel(256);
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if let Some(value) = parse(&line)
                && tx.send(value).is_err() {
                break;
                }
        }
    });
    let mut last = Instant::now();
    let mut finished = false;
    while !cancelled() && last.elapsed() < idle {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => {
                last = Instant::now();
                consume(value);
            }
            Err(RecvTimeoutError::Disconnected) => { finished = true; break; }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    // Прерываем и запись в заполненный канал, и чтение пустой трубы.
    drop(rx);
    if !remote || !finished { let _ = child.kill(); }
    let status = child.wait();
    let _ = reader.join();
    if let Some(report) = report {
        if let Some(reason) = report.join().map_err(|_| crate::t("Не удалось проверить аудиопоток."))? {
            return Err(reason.into());
        }
        if !finished || !status.is_ok_and(|s| s.success()) { return Err(VOD_LOST.into()); }
    }
    Ok(())
}

#[test]
fn silent_ffmpeg_can_be_stopped_before_first_metadata_line() {
    if ffmpeg().is_none() { return; }
    let args = ["-re", "-f", "lavfi", "-i", "anullsrc", "-t", "5", "-f", "null", "-"].map(String::from);
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            stop.store(true, Ordering::Relaxed);
        });
        assert!(read_values(args.to_vec(), "RMS_level=", Some(&stop), |_| {}).is_empty());
    });
    assert!(start.elapsed() < Duration::from_secs(3));
}

/// Громкость по секундам в дБ (0 — максимум, -90 — тишина).
pub fn levels(src: &str, start: Option<f64>, duration: Option<f64>, stop: Option<&AtomicBool>, on_second: impl FnMut(usize)) -> Vec<f64> {
    levels_on_track(src, start, duration, None, stop, on_second)
}

pub(crate) fn levels_on_track(src: &str, start: Option<f64>, duration: Option<f64>, track: Option<usize>, stop: Option<&AtomicBool>, on_second: impl FnMut(usize)) -> Vec<f64> {
    read_values(levels_args(src, start, duration, track), "RMS_level=", stop, on_second)
        .into_iter()
        .map(|v| if v.is_finite() { v.max(-90.0) } else { -90.0 })
        .collect()
}

fn levels_args(src: &str, start: Option<f64>, duration: Option<f64>, track: Option<usize>) -> Vec<String> {
    let mut a: Vec<String> = vec![];
    if let Some(s) = start.filter(|s| *s > 0.0) {
        a.extend(["-ss".into(), format!("{s}")]);
    }
    if let Some(d) = duration {
        a.extend(["-t".into(), format!("{d}")]);
    }
    a.extend(in_args(src));
    if let Some(track) = track { a.extend(["-map".into(), format!("0:a:{track}")]); }
    a.extend(
        ["-vn", "-ac", "1", "-ar", "8000", "-af",
         "aresample=8000,asetnsamples=8000,astats=metadata=1:reset=1,ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-",
         "-f", "null", "-"].map(String::from),
    );
    a
}

/// Timestamped per-second RMS for a bounded VOD segment. Input seeking (without
/// -copyts) makes the filter PTS relative to the requested segment, not the VOD.
/// Missing audio frames must stay missing, not move every later event earlier.
pub(crate) fn vod_levels(src: &str, start: f64, duration: f64, stop: Option<&AtomicBool>, each: impl FnMut(usize)) -> Vec<f64> {
    vod_levels_checked(src, start, duration, stop, each).unwrap_or_default()
}

pub(crate) fn vod_levels_checked(src: &str, start: f64, duration: f64, stop: Option<&AtomicBool>, mut each: impl FnMut(usize)) -> Result<Vec<f64>, String> {
    const MAX_SECONDS: usize = 7 * 24 * 3600;
    if !start.is_finite() || start < 0.0 || !duration.is_finite() || duration <= 0.0 || duration > MAX_SECONDS as f64 {
        return Ok(vec![]);
    }
    let cap = duration.ceil() as usize;
    let mut levels: Vec<f64> = Vec::new();
    let mut stamp: Option<f64> = None;
    let remote = src.starts_with("https://") || src.starts_with("http://");
    read_metadata(levels_args(src, Some(start), Some(duration), None), stop, Duration::from_secs(120), remote, move |line| {
        if line.starts_with("frame:") {
            stamp = line.split_ascii_whitespace().find_map(|s| s.strip_prefix("pts_time:"))
                .and_then(|s| s.parse::<f64>().ok());
            return None;
        }
        let (_, rms) = line.split_once("lavfi.astats.Overall.RMS_level=")?;
        Some((stamp.take()?, rms.trim().parse::<f64>().unwrap_or(f64::NAN)))
    }, |(time, rms)| {
        // A 1 s RMS window belongs to the second with the greatest overlap.
        // Check before allocating: corrupted/discontinuous streams can report huge PTS.
        if !time.is_finite() || time < -0.5 || time >= duration { return; }
        let sec = time.round().max(0.0) as usize;
        if sec >= cap { return; }
        let fresh = sec >= levels.len();
        if fresh { levels.resize(sec + 1, -90.0); }
        if rms.is_finite() { levels[sec] = levels[sec].max(rms.clamp(-90.0, 0.0)); }
        if fresh { each(levels.len()); }
    })?;
    Ok(levels)
}

#[test]
fn vod_rms_does_not_shift_a_later_peak_across_a_timestamp_gap() {
    if !base_cmd().arg("-version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("FFmpeg unavailable: skipping native media fixture");
        return;
    }
    let path = std::env::temp_dir().join(format!("fc-vod-pts-{:016x}.mkv", rand::random::<u64>()));
    // Seconds 8 through 11 are absent in the container; a single tone starts
    // at 18. Counting decoded samples used to assign its RMS to silent second 14.
    let created = base_cmd().args(["-f", "lavfi", "-i",
        "aevalsrc='if(between(t,18,19),0.2*sin(2*PI*440*t),0)':s=8000:d=24",
        "-af", "asetnsamples=8000,aselect='not(between(t,8,11))'", "-c:a", "pcm_s16le"])
        .arg(&path).output().unwrap();
    assert!(created.status.success(), "{}", String::from_utf8_lossy(&created.stderr));
    let src = path.to_str().unwrap();
    let whole = vod_levels(src, 0.0, 24.0, None, |_| {});
    let chunk = vod_levels(src, 7.0, 13.0, None, |_| {});
    let _ = std::fs::remove_file(path);
    assert_eq!(whole.len(), 24);
    assert_eq!(chunk.len(), 13);
    assert!(whole[18] > -20.0 && chunk[11] > -20.0);
    assert_eq!(&whole[8..=14], &[-90.0; 7]);
    assert_eq!(&chunk[1..=7], &[-90.0; 7]);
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

const VERTICAL: &str = "[0:v]fps=30,split[back][front];[back]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,boxblur=6:2,scale=1080:1920:flags=bilinear,eq=brightness=-0.08[bg];[front]scale=1080:-2[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,format=yuv420p[v]";
const VERTICAL_FILL: &str = "[0:v]fps=30,crop='max(2,trunc(min(iw,ih*9/16)/2)*2)':'max(2,trunc(min(ih,iw*16/9)/2)*2)',scale=1080:1920:flags=bicubic,setsar=1,format=yuv420p[v]";

fn render_vertical(src: &str, out: &str, mode: &str, gpu: bool, stop: Option<&AtomicBool>) -> Result<(), String> {
    let graph = if mode == "fill" { VERTICAL_FILL } else { VERTICAL };
    let render = |gpu| {
        let (video, hardware) = video_args(19, true, gpu);
        let mut args: Vec<String> = ["-threads:v", "2", "-i", src, "-filter_complex_threads", "2", "-filter_complex", graph, "-map", "[v]", "-map", "0:a?"].map(String::from).to_vec();
        args.extend(video);
        args.extend(EXPORT_AAC.map(String::from));
        args.extend(["-movflags", "+faststart", out].map(String::from));
        let result = if let Some(flag) = stop {
            run_stoppable(&args, flag, Duration::from_secs(2 * 60 * 60))
        } else {
            run(&args)
        };
        (result, hardware)
    };
    let (mut result, hardware) = render(gpu);
    if hardware && !memory_error(result.status.code(), &result.stderr) && (!ok(&result) || !Path::new(out).is_file()) && !stop.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        result = render(false).0;
    }
    if !ok(&result) || !Path::new(out).is_file() {
        let _ = std::fs::remove_file(out);
        return Err(crate::tf!("ffmpeg не смог сделать вертикальный клип: {}", err_text(&result)));
    }
    Ok(())
}

/// Saves all requested formats and returns the measured source video length.
pub fn make_clip(src: &str, out_base: &Path, fmt: &str, trim: (Option<f64>, Option<f64>), mode: &str, stop: Option<&AtomicBool>) -> Result<(Vec<String>, f64), String> {
    let (start, duration) = trim;
    let encode = |a: &[String]| match stop {
        Some(flag) => run_stoppable(a, flag, Duration::from_secs(2 * 60 * 60)),
        None => run(a),
    };
    let mut pre: Vec<String> = vec![];
    if let Some(s) = start {
        pre.extend(["-ss".into(), format!("{:.2}", s.max(0.0))]);
    }
    if let Some(d) = duration {
        pre.extend(["-t".into(), format!("{d:.2}")]);
    }
    let horiz = PathBuf::from(format!("{}.mp4", out_base.to_string_lossy()));
    let vert = PathBuf::from(format!("{}_9x16.mp4", out_base.to_string_lossy()));
    let source = crate::store::PendingFile::video(&horiz).map_err(|e| e.to_string())?;
    let source_path = source.path().to_string_lossy().into_owned();
    let mut a = pre;
    a.extend(in_args(src));
    a.extend(["-c", "copy", "-movflags", "+faststart", "-avoid_negative_ts", "make_zero"].map(String::from));
    a.push(source_path.clone());
    let r = encode(&a);
    let seconds = if ok(&r) {
        video_duration_stoppable(&source_path, stop.unwrap_or(&AtomicBool::new(false)))
    } else {
        0.
    };
    if stop.is_some_and(|s| s.load(Ordering::Acquire)) {
        return Err("остановлено".into());
    }
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err(crate::tf!("ffmpeg не смог вырезать клип: {}", err_text(&r)));
    }
    let vertical = matches!(fmt, "vertical" | "both");
    let target_exists = |path: &Path| std::fs::symlink_metadata(path).is_ok();
    if (fmt != "vertical" && target_exists(&horiz)) || (vertical && target_exists(&vert)) {
        return Err(crate::t("Имя клипа уже занято. Исходный файл не изменён.").into());
    }
    let mut files = vec![];
    let portrait = if vertical {
        let output = crate::store::PendingFile::video(&vert).map_err(|e| e.to_string())?;
        render_vertical(&source_path, &output.path().to_string_lossy(), mode, true, stop)?;
        files.push(vert.to_string_lossy().into_owned());
        Some(output)
    } else {
        None
    };
    if stop.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err("остановлено".into());
    }
    match portrait {
        Some(output) if fmt == "vertical" => {
            output.publish_new(&vert).map_err(|e| crate::tf!("Не удалось сохранить вертикальный клип: {e}"))?;
        }
        other => {
            source.publish_video(&horiz, other.map(|output| (output, vert.as_path())))
                .map_err(|e| crate::tf!("Не удалось сохранить клип: {e}"))?;
            files.push(horiz.to_string_lossy().into_owned());
        }
    }
    Ok((files, seconds))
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


// ---------- кодирование на видеокарте ----------

/// Сохранять на видеокарте, если она умеет (переключатель в настройках).
pub static GPU_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Какой кодировщик H.264 видеокарты реально работает на этом компьютере: проверяется один раз коротким пробным кадром.
#[derive(Default)]
struct EncoderCache {
    epoch: u64,
    result: Option<(crate::performance::EncoderTarget, Option<&'static str>)>,
    why: String,
}
impl EncoderCache {
    fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.result = None;
        self.why.clear();
    }
    fn publish(&mut self, epoch:u64, target:crate::performance::EncoderTarget, codec:Option<&'static str>, why:String)->bool {
        if self.epoch != epoch {return false;}
        self.result = Some((target,codec));
        self.why = why;
        true
    }
    fn known(&self,target:crate::performance::EncoderTarget)->Option<Option<&'static str>> {
        self.result.filter(|(card,_)|*card==target).map(|(_,codec)|codec)
    }
}
static GPU_ENC: std::sync::LazyLock<std::sync::Mutex<EncoderCache>> = std::sync::LazyLock::new(Default::default);
fn gpu_cache()->std::sync::MutexGuard<'static,EncoderCache> {
    GPU_ENC.lock().unwrap_or_else(|e|e.into_inner())
}
pub(crate) fn gpu_epoch()->u64 {gpu_cache().epoch}
pub fn gpu_why() -> String {gpu_cache().why.clone()}

fn nvenc_driver_reason(stderr: &str) -> Option<String> {
    let numeric = |text: &str| text.trim_start().chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>().trim_end_matches('.').to_owned();
    for line in stderr.lines() {
        if let Some((_, rest)) = line.split_once("Required:")
            && let Some((required, found)) = rest.split_once("Found:")
        {
            let (required, found) = (numeric(required), numeric(found));
            if !required.is_empty() && !found.is_empty() {
                return Some(crate::tf!("Основному FFmpeg нужен NVENC {required}, а драйвер поддерживает {found}."));
            }
        }
    }
    let lower=stderr.to_ascii_lowercase();
    let version = numeric(lower.split_once("minimum required nvidia driver for nvenc is ")?.1);
    (!version.is_empty()).then(||crate::tf!("Для NVENC в основном FFmpeg нужен драйвер NVIDIA {version} или новее."))
}

pub(crate) fn known_hardware_init_failure(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).lines().any(|line| {
        let line = line.to_ascii_lowercase();
        if line.contains("h264_nvenc") {
            ["does not support the required nvenc api version", "minimum required nvidia driver",
             "cannot load nvcuda.dll", "cannot load nvencodeapi", "no nvenc capable devices",
             "openencodesessionex failed", "initializeencoder failed"].iter().any(|s|line.contains(s))
        } else if line.contains("h264_qsv") {
            ["error creating a mfx session", "error initializing an internal mfx session"].iter().any(|s|line.contains(s))
        } else if line.contains("h264_amf") || line.contains("h264_mf") {
            ["failed to initialise amf", "amf failed to initialise", "failed to initialize amf",
             "amf failed to initialize", "could not find suitable mft"].iter().any(|s|line.contains(s))
        } else { false }
    })
}

#[test]
fn hardware_startup_errors_do_not_match_general_pipeline_errors() {
    assert!(known_hardware_init_failure(b"[h264_nvenc @ addr] Driver does not support the required nvenc API version. Required: 13.1 Found: 13.0"));
    assert!(known_hardware_init_failure(b"[h264_qsv @ addr] Error creating a MFX session: -9."));
    assert!(!known_hardware_init_failure(b"[libx264 @ addr] Error initializing output stream"));
    assert!(!known_hardware_init_failure(b"[vost#0:0/h264_nvenc @ addr] Error submitting a packet to the muxer: No space left on device"));
}

pub(crate) fn editor_gpu_notice() -> Option<String> {
    if !GPU_ON.load(Ordering::Relaxed) {
        return Some(crate::t("Ускорение выключено. Экспорт работает на процессоре.").into());
    }
    let has_alternate=EXPORT_FFMPEG.lock().unwrap_or_else(|e|e.into_inner()).is_some()
        || std::env::var_os("FASTCLIPPER_EXPORT_FFMPEG").is_some();
    match (gpu_known(),has_alternate) {
        (Some(None),false) => {
            let why=gpu_why();
            Some(if why.is_empty() {crate::t("Аппаратный кодировщик не запустился. Экспорт работает на процессоре.").into()}
                else {crate::tf!("{why} Экспорт работает на процессоре.")})
        }
        (_,true) => Some(crate::t("Совместимый FFmpeg проверит NVENC перед экспортом. Если не подходит, останется обычный режим.").into()),
        _ => None,
    }
}

pub(crate) fn reset_gpu() {
    // Never block the UI on a driver probe, which may take seconds.
    gpu_cache().reset();
}

pub(crate) fn probe_in_background() {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true,Ordering::AcqRel) {return;}
    if std::thread::Builder::new().name("fc-video-probe".into()).spawn(||{
        let _ = gpu_encoder();
        RUNNING.store(false,Ordering::Release);
    }).is_err() {RUNNING.store(false,Ordering::Release);}
}

pub fn gpu_encoder() -> Option<&'static str> {
    probed_encoder().map(|(enc,_)|enc)
}

fn probed_encoder() -> Option<(&'static str,crate::performance::EncoderTarget)> {
    static PROBE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _probe=PROBE.lock().unwrap_or_else(|e|e.into_inner());
    let epoch = gpu_epoch();
    let target = crate::performance::encoder_target();
    if let Some(v) = gpu_cache().known(target) {
        return v.map(|codec|(codec,target));
    }
    let exe = ffmpeg()?;
    let card = target.nvenc.map(|id|id.to_string());
    let mut why = String::new();
    let mut found = None;
    for enc in ["h264_nvenc", "h264_amf", "h264_qsv", "h264_mf"] {
        if gpu_epoch()!=epoch {return None;}
        if target.codec.is_some_and(|want|want!=enc) {continue;}
        crate::diagnostics::record(format_args!("Тест кодировщика {enc}"));
        let mut args = vec!["-f", "lavfi", "-i", "color=black:s=320x240:d=0.3", "-c:v", enc];
        if enc == "h264_nvenc" && let Some(i)=card.as_deref(){ args.extend(["-gpu",i]); }
        if enc == "h264_mf" {
            args.extend(["-pix_fmt", "nv12", "-hw_encoding", "1", "-rate_control", "quality", "-quality", "75"]);
        } else {
            args.extend(["-pix_fmt", "yuv420p"]);
        }
        args.extend(["-f", "null", "-"]);
        let r = run_monitored_with(Some(&exe),&args,&AtomicBool::new(false),Duration::from_secs(6),None);
        crate::diagnostics::record(format_args!("Тест {enc} | код={:?}",r.status.code()));
        if ok(&r) {
            found = Some(enc);
            break;
        }
        // карта есть, но драйвер старше, чем нужно этой сборке ffmpeg: это стоит сказать человеку
        if enc == "h264_nvenc" && let Some(reason)=nvenc_driver_reason(&String::from_utf8_lossy(&r.stderr)) {
            why = reason;
        }
    }
    if crate::performance::encoder_target()!=target || !gpu_cache().publish(epoch,target,found,why) {return None;}
    found.map(|codec|(codec,target))
}

/// Уже известный ответ без проверки: None – ещё не проверяли.
pub fn gpu_known() -> Option<Option<&'static str>> {
    let target = crate::performance::encoder_target();
    gpu_cache().known(target)
}

/// Название видеокарты для подписи в настройках.
pub fn gpu_name(enc: &str) -> &'static str {
    match enc {
        "h264_nvenc" => "NVIDIA",
        "h264_amf" => "AMD",
        "h264_qsv" => "Intel",
        "h264_mf" => "Windows Media Foundation",
        _ => "",
    }
}

/// Ключи кодирования видео: видеокарта, если включено и она есть, иначе процессор. `crf` – качество как у x264,
/// `fast` – быстрый пресет процессора. Второе значение – true, если это видеокарта (при сбое повторяем на процессоре).
pub fn video_args(crf: u32, fast: bool, gpu: bool) -> (Vec<String>, bool) {
    if gpu && GPU_ON.load(Ordering::Relaxed) && let Some((enc,target)) = probed_encoder()
        && GPU_ON.load(Ordering::Relaxed) {
        return codec_for_card(crf,fast,Some(enc),target.nvenc);
    }
    codec_for_card(crf,fast,None,None)
}

#[cfg(test)]
fn codec_video_args(crf: u32, fast: bool, enc: Option<&str>) -> (Vec<String>, bool) {
    codec_for_card(crf,fast,enc,crate::performance::encoder_target().nvenc)
}

fn codec_for_card(crf: u32, fast: bool, enc: Option<&str>, nvenc:Option<usize>) -> (Vec<String>, bool) {
    let threads=crate::performance::threads().to_string();
    let q = crf.to_string();
    // У Media Foundation своя шкала 0–100. 55 близко к x264 CRF 19 по SSIM на тесте 1080p60.
    let mf_quality = (112i64 - 3 * crf as i64).clamp(1, 100).to_string();
    let v: Vec<&str> = match enc {
        Some("h264_nvenc") => vec!["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", &q, "-b:v", "0", "-pix_fmt", "yuv420p"],
        Some("h264_amf") => vec!["-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", &q, "-qp_p", &q, "-pix_fmt", "yuv420p"],
        Some("h264_qsv") => vec!["-c:v", "h264_qsv", "-global_quality", &q, "-pix_fmt", "nv12"],
        Some("h264_mf") => vec!["-c:v", "h264_mf", "-hw_encoding", "1", "-rate_control", "quality", "-quality", &mf_quality, "-pix_fmt", "nv12"],
        _ => vec!["-c:v", "libx264", "-threads:v", &threads, "-preset", if fast { "veryfast" } else { "fast" }, "-crf", &q, "-pix_fmt", "yuv420p"],
    };
    let mut args:Vec<_>=v.into_iter().map(String::from).collect();
    if enc==Some("h264_nvenc") && let Some(i)=nvenc {args.extend(["-gpu".into(),i.to_string()]);}
    (args, enc.is_some())
}

fn local_compat_path(path: &Path) -> bool {
    if !path.is_absolute() { return false; }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))) { return false; }
        if !path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe")) { return false; }
    }
    true
}

fn compat_probe_args(size: (u32, u32), codec: &[String]) -> Vec<String> {
    let source = format!("color=black:s={}x{}:r=30:d=0.4", size.0, size.1);
    let mut args = ["-f", "lavfi", "-i", &source, "-frames:v", "12", "-an"].map(str::to_owned).to_vec();
    args.extend_from_slice(codec);
    args.extend(["-f", "null", "-"].map(str::to_owned));
    args
}

static EXPORT_FFMPEG: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub(crate) fn set_export_ffmpeg_path(path: &str) {
    *EXPORT_FFMPEG.lock().unwrap_or_else(|e|e.into_inner()) =
        (!path.is_empty()).then(||PathBuf::from(path));
}

pub(crate) fn valid_export_ffmpeg_path(path: &Path) -> bool {
    local_compat_path(path) && path.canonicalize().is_ok_and(|p| local_compat_path(&p) && p.is_file())
}

/// Opt-in for the editor's NVENC render only. Other tools never consult this setting.
pub(crate) fn compat_export_encoder(size: (u32, u32), stop: &AtomicBool) -> Option<(PathBuf, Vec<String>)> {
    if !GPU_ON.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) { return None; }
    let epoch = gpu_epoch();
    let target = crate::performance::encoder_target();
    if target.codec.is_some_and(|enc|enc!="h264_nvenc") {return None;}
    let configured = EXPORT_FFMPEG.lock().unwrap_or_else(|e|e.into_inner()).clone();
    let requested = std::env::var_os("FASTCLIPPER_EXPORT_FFMPEG").map(PathBuf::from).or(configured)?;
    let actual = local_compat_path(&requested).then(|| requested.canonicalize().ok()).flatten();
    let Some(actual) = actual.filter(|p| local_compat_path(p) && p.is_file()) else {
        crate::diagnostics::record(format_args!("Совместимый FFmpeg: нужен абсолютный путь к локальному файлу. Использую обычный FFmpeg."));
        return None;
    };
    let codec=codec_for_card(18, false, Some("h264_nvenc"),target.nvenc).0;
    let args=compat_probe_args(size, &codec);
    let mut advanced=false;
    let result=run_monitored_with(Some(&actual), &args, stop, Duration::from_secs(6),
        Some((0.4, &mut |part| advanced |= part > 0.)));
    let success=ok(&result) && advanced && !stop.load(Ordering::Relaxed)
        && GPU_ON.load(Ordering::Relaxed) && gpu_epoch()==epoch && crate::performance::encoder_target()==target;
    crate::diagnostics::record(format_args!("Совместимый FFmpeg: проба NVENC {}", if success {"прошла"} else {"не прошла; использую обычный FFmpeg"}));
    success.then_some((actual,codec))
}

#[test]
fn old_encoder_probe_cannot_overwrite_a_new_selection_or_its_error() {
    use crate::performance::EncoderTarget;
    let a = EncoderTarget{index:Some(0),codec:Some("h264_nvenc"),nvenc:Some(0)};
    let b = EncoderTarget{index:Some(2),codec:Some("h264_nvenc"),nvenc:Some(1)};
    let mut cache = EncoderCache::default();
    let old = cache.epoch;
    cache.reset();
    assert!(cache.publish(cache.epoch,b,b.codec,String::new()));
    assert!(!cache.publish(old,a,None,"outdated".into()));
    assert_eq!(cache.known(b),Some(b.codec));
    assert_eq!(cache.known(a),None);
    assert!(cache.why.is_empty());
    let (args,_) = codec_for_card(18,false,b.codec,b.nvenc);
    assert_eq!(&args[args.len()-2..],&["-gpu","1"]);
    assert!(!codec_for_card(18,false,None,Some(1)).0.iter().any(|arg|arg=="-gpu"));
}

#[test]
fn compat_probe_reuses_exact_hardware_options_without_user_media() {
    assert!(!local_compat_path(Path::new("ffmpeg.exe")));
    let (codec, hardware)=codec_video_args(18,false,Some("h264_nvenc"));
    assert!(hardware);
    let args=compat_probe_args((1080,1920),&codec);
    assert_eq!(&args[..7], &["-f","lavfi","-i","color=black:s=1080x1920:r=30:d=0.4","-frames:v","12","-an"]);
    assert_eq!(&args[7..7+codec.len()],&codec);
    assert_eq!(&args[args.len()-3..], &["-f","null","-"]);
}

#[test]
fn gpu_notice_distinguishes_api_mismatch_from_unknown_hardware() {
    let reason=nvenc_driver_reason("[h264_nvenc] Driver does not support the required nvenc API version. Required: 13.1 Found: 13.0\n[h264_nvenc] The minimum required Nvidia driver for nvenc is 610.00 or newer").unwrap();
    assert!(reason.contains("13.1") && reason.contains("13.0"));
    assert!(nvenc_driver_reason("No NVENC capable devices found").is_none());
    assert!(nvenc_driver_reason("The minimum required Nvidia driver for nvenc is 610.00 or newer!").unwrap().contains("610.00"));
}


#[test]
fn sound_analysis_keeps_beginning_and_refuses_partial_results() {
    let first = b"[silencedetect @ local] silence_start: 2\n";
    let filler = vec![b'x'; 150_000];
    let bytes = [first.as_slice(), &filler].concat();
    assert!(analysis_log(bytes.as_slice()).unwrap().starts_with(first));
    assert!(analysis_log(std::io::repeat(0).take(2_100_000)).is_err());
}
