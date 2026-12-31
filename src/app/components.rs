use crate::{
    editor_ui::auto_blur,
    ff, store, subs,
    w::{self, Kind, Pal},
};
use egui::Ui;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
};
type R<T> = Result<T, String>;
mod models;
mod downloads;
mod welcome;
const REAL: &str = "realesrgan-ncnn-vulkan.exe";
const REAL_FILES: [&str; 2] = [
    "models/realesr-animevideov3-x2.bin",
    "models/realesr-animevideov3-x2.param",
];
const FFMPEG: &str = "https://ffmpeg.org/download.html#build-windows";
#[derive(Clone, Copy)]
struct Spec {
    label: &'static str,
    name: &'static str,
    hash: &'static str,
    url: &'static str,
}
fn specs() -> Vec<Spec> {
    let mut out = vec![];
    for (label, name, url) in [
        ("FFmpeg", "ffmpeg.exe", FFMPEG),
        ("FFprobe", "ffprobe.exe", FFMPEG),
        ("FFplay", "ffplay.exe", FFMPEG),
        (
            "yt-dlp",
            "yt-dlp.exe",
            "https://github.com/yt-dlp/yt-dlp/releases",
        ),
        (
            "Whisper CLI",
            "whisper-cli.exe",
            "https://github.com/ggml-org/whisper.cpp/releases",
        ),
        ("Real-ESRGAN", REAL, crate::upscale::SETUP_URL),
    ] {
        out.push(Spec {
            label,
            name,
            hash: "",
            url,
        })
    }
    out.push(models::tiny_spec());
    for &(name, hash) in subs::MODEL_SHA {
        out.push(Spec {
            label: crate::t("Речь · Whisper"),
            name,
            hash,
            url: "",
        });
    }
    out.push(Spec {
        label: "NudeNet 320",
        name: "nudenet-320n-ir9.onnx",
        hash: auto_blur::HASH,
        url: "",
    });
    out.push(Spec {
        label: "NudeNet 640",
        name: "nudenet-640m-ir9.onnx",
        hash: auto_blur::LARGE_HASH,
        url: "",
    });
    out
}
impl Spec {
    fn model(self) -> bool {
        !self.hash.is_empty()
    }
    fn target(self, root: &Path) -> PathBuf {
        if self.model() {
            let models = crate::storage::for_tools(root);
            if self.name.ends_with(".bin") {
                models.join("whisper")
            } else {
                models
            }
            .join(self.name)
        } else {
            root.join("imported")
                .join(self.name.trim_end_matches(".exe"))
        }
    }
    fn matches(self, name: &str) -> bool {
        name == self.name
            || matches!(
                (self.name, name),
                ("nudenet-320n-ir9.onnx", "320n.onnx") | ("nudenet-640m-ir9.onnx", "640m.onnx")
            )
    }
    fn download(self, dir: &Path, stop: &AtomicBool, step: &dyn Fn(String)) -> R<PathBuf> {
        fs::create_dir_all(dir).map_err(err)?;
        if self.name == subs::tiny::FILE {
            check(stop)?;
            step(crate::t("Устанавливаю TinyASR с этого компьютера…").into());
            let path = dir.join(self.name);
            let mut out = fs::File::create_new(&path).map_err(err)?;
            let digest = if subs::tiny::INSTALLER.is_empty() {
                let source = subs::tiny::bundled();
                if !source.is_file() {
                    return Err(crate::t("Для установки нужен speech-tools/tinyasr-cli.exe рядом с FastClipper.").into());
                }
                stream(&source, &mut out, false, stop)?
            } else {
                let data = zstd::stream::read::Decoder::new(subs::tiny::INSTALLER).map_err(err)?;
                hash_copy(data.take(subs::tiny::BYTES + 1), &mut out, false, stop)?
            };
            if digest != self.hash {
                return Err(crate::t("Файл TinyASR не прошёл проверку SHA-256.").into());
            }
            out.sync_all().map_err(err)?;
            return Ok(path);
        }
        if self.name == models::FACE {
            let path=dir.join(self.name);
            fs::File::create_new(&path).map_err(err)?.write_all(include_bytes!("../../assets/ultraface-rfb640.onnx")).map_err(err)?;
            return Ok(path);
        }
        if self.hash == auto_blur::HASH {
            auto_blur::model_progress(dir.to_owned(), stop, step)
        } else if self.hash == auto_blur::LARGE_HASH {
            auto_blur::large_model_progress(dir, stop, step)
        } else {
            let quality = subs::MODELS
                .iter()
                .find(|m| m.1 == self.name)
                .ok_or(crate::t("Неизвестная модель"))?
                .0;
            subs::download_model(quality, dir.join(self.name), stop, step)
        }
    }
}
fn err(e: std::io::Error) -> String {
    e.to_string()
}
fn local(p: &Path) -> bool {
    let Ok(m) = p.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            return false;
        }
    }
    !m.is_symlink()
}
fn check(stop: &AtomicBool) -> R<()> {
    if stop.load(Relaxed) {
        Err(crate::t("Остановлено").into())
    } else {
        Ok(())
    }
}
fn stream(p: &Path, dst: impl Write, onnx: bool, stop: &AtomicBool) -> R<String> {
    if !local(p) || !p.is_file() {
        return Err(crate::t("Нет локального файла").into());
    }
    hash_copy(fs::File::open(p).map_err(err)?, dst, onnx, stop)
}
fn hash_copy(mut file: impl Read, mut dst: impl Write, onnx: bool, stop: &AtomicBool) -> R<String> {
    let mut buf = vec![0; 256 * 1024];
    let mut hash = Sha256::new();
    let mut first = true;
    loop {
        check(stop)?;
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        if first && onnx && buf[..n].starts_with(&[8, 10]) {
            buf[1] = 9;
        }
        first = false;
        hash.update(&buf[..n]);
        dst.write_all(&buf[..n]).map_err(err)?;
    }
    if first {
        return Err(crate::t("Пустой файл").into());
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn pe64(path: &Path) -> bool {
    fn inspect(p: &Path) -> std::io::Result<bool> {
        let mut f = fs::File::open(p)?;
        let mut header = [0; 64];
        f.read_exact(&mut header)?;
        let offset = u32::from_le_bytes(header[60..].try_into().unwrap());
        f.seek(SeekFrom::Start(offset as u64))?;
        let mut pe = [0; 26];
        f.read_exact(&mut pe)?;
        Ok(&header[..2] == b"MZ"
            && &pe[..6] == b"PE\0\0\x64\x86"
            && pe[24..] == [11, 2]
            && f.metadata()?.len() > offset as u64 + 256)
    }
    inspect(path).unwrap_or(false)
}
#[derive(Clone)]
struct Candidate {
    version: Option<String>,
    path: PathBuf,
    files: Vec<(String, String)>,
}
fn inspect(spec: Spec, path: &Path, stop: &AtomicBool, installed: bool) -> R<Candidate> {
    let base = path.parent().ok_or(crate::t("Нет папки"))?;
    let mut files = vec![];
    if spec.model() {
        let digest = stream(
            path,
            std::io::sink(),
            !installed && spec.name.ends_with(".onnx"),
            stop,
        )?;
        if digest != spec.hash {
            return Err(crate::t("Не совпала SHA-256").into());
        }
        files.push((spec.name.to_string(), digest));
    } else {
        if !local(path) || !pe64(path) {
            return Err(crate::t("Нужна сборка Windows x64").into());
        }
        let mut names = vec![spec.name.to_owned()];
        if spec.name == REAL {
            if !local(&base.join("models")) {
                return Err(crate::t("Нет папки models").into());
            }
            names.extend(REAL_FILES.map(str::to_string));
        }
        if spec.name != "yt-dlp.exe" {
            for entry in fs::read_dir(base).map_err(err)?.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                let allowed = if spec.name.starts_with("ff") {
                    &[
                        "avcodec-",
                        "avformat-",
                        "avfilter-",
                        "avdevice-",
                        "avutil-",
                        "swresample-",
                        "swscale-",
                        "postproc-",
                        "sdl2.",
                    ][..]
                } else {
                    &[
                        "ggml",
                        "whisper.",
                        "libomp",
                        "libgcc",
                        "libstdc++",
                        "libwinpthread",
                        "vcomp",
                        "vcruntime",
                        "msvcp",
                        "cublas",
                        "cudart",
                        "vcomp",
                        "ncnn.",
                    ][..]
                };
                if name.ends_with(".dll")
                    && allowed.iter().any(|a| name.starts_with(a))
                    && !name.contains(['/', '\\', ':'])
                {
                    if names.len() > 64 || !local(&entry.path()) || !pe64(&entry.path()) {
                        return Err(crate::t("Не удалось проверить DLL").into());
                    }
                    names.push(name);
                }
            }
        }
        names.sort();
        for name in names {
            files.push((
                name.clone(),
                stream(&base.join(&name), std::io::sink(), false, stop)?,
            ))
        }
        if installed {
            let receipt: Vec<(String, String)> =
                store::read_json(&base.join("files.json")).ok_or(crate::t("Нет отчёта установки"))?;
            if receipt != files {
                return Err(crate::t("Компонент изменился").into());
            }
        }
    }
    Ok(Candidate {
        version: if spec.model() { None } else { version(path) },
        path: path.to_owned(),
        files,
    })
}

#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    count: AtomicUsize,
    skipped: AtomicUsize,
    copying: AtomicBool,
    copied: AtomicUsize,
    current: std::sync::Mutex<String>,
    failed: AtomicUsize,
    active: AtomicUsize,
    skip: AtomicUsize,
}
#[derive(Clone)]
struct Row {
    spec: Spec,
    found: Vec<Candidate>,
    idx: usize,
    chosen: bool,
    installed: bool,
    repair: bool,
    status: String,
}
// Exact standalone builds only. An extra DLL or an unrecognized variant
// requires explicit approval of the entire package in the report.
fn trusted_local(spec: Spec, candidate: &Candidate) -> bool {
    let [(name, digest)] = candidate.files.as_slice() else {
        return false;
    };
    if name != spec.name {
        return false;
    }
    if spec.name.starts_with("ff") && crate::review::install::video_digest(spec.name)==Some(digest.as_str()) {
        return true;
    }
    let expected = if spec.model() {
        spec.hash
    } else {
        match spec.name {
            // Gyan.FFmpeg 9.0.2 full_build, checked against the WinGet archive.
            "ffmpeg.exe" => "589e50b766d251afdf181dd664d40bd94407e200b019989fd7468c7d118a28d0",
            "ffplay.exe" => "6de07c2f9e5580f6250220341a449b62e03b7b6619848011d9178b1f7599630e",
            "ffprobe.exe" => "02264dfa4f56baaa31e443ece8aa16d397f6b008200e7fd184d22b9009e75fd3",
            "yt-dlp.exe" => crate::extra::YTDLP_SHA256,
            _ => return false,
        }
    };
    digest == expected
}

impl Row {
    fn choose_verified(&mut self) {
        self.chosen = false;
        if !self.installed
            && !self.repair
            && let Some(i) = self.found.iter().position(|c| trusted_local(self.spec, c))
        {
            self.idx = i;
            self.chosen = true;
        }
    }

    fn new(spec: Spec, root: &Path, progress: &Progress) -> Self {
        let target = spec.target(root);
        let file = if spec.model() {
            target.clone()
        } else {
            target.join(spec.name)
        };
        let installed = if target.exists() {
            local(&target) && inspect(spec, &file, &progress.stop, true).is_ok()
        } else {
            crate::review::install::package_for(spec.name).is_some_and(|pack|{
                crate::review::install::installed(root,pack).is_some()
                    && crate::review::install::verify_installed(root,pack,&progress.stop).is_ok()
            })
        };
        let repair = !installed && target.exists();
        let status = if installed {
            crate::t("Установлено и проверено")
        } else if repair {
            crate::t("Нужно восстановление")
        } else {
            crate::t("Не найдено")
        };
        Self {
            spec,
            found: vec![],
            idx: 0,
            chosen: false,
            installed,
            repair,
            status: status.into(),
        }
    }
}
fn scan(root: &Path, roots: Vec<(PathBuf, usize)>, progress: &Progress) -> Vec<Row> {
    let mut rows: Vec<_> = specs()
        .into_iter()
        .map(|s| Row::new(s, root, progress))
        .collect();
    let mut visited = std::collections::HashMap::new();
    let mut queue = VecDeque::from(roots);
    let mut seen = HashSet::new();
    while let Some((dir, depth)) = queue.pop_front() {
        if progress.stop.load(Relaxed) {
            break;
        }
        if !dir.is_absolute() || dir == root.join("imported") || dir == root.join("verified") || !local(&dir) {
            continue;
        }
        if visited.get(&dir).is_some_and(|d| *d >= depth) {
            continue;
        }
        visited.insert(dir.clone(), depth);
        progress.count.fetch_add(1, Relaxed);
        let Ok(entries) = fs::read_dir(&dir) else {
            progress.skipped.fetch_add(1, Relaxed);
            continue;
        };
        for entry in entries.flatten() {
            if progress.stop.load(Relaxed) {
                break;
            }
            let Ok(ty) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if ty.is_dir() {
                if depth > 0
                    && !matches!(
                        name.as_str(),
                        "windows"
                            | "$recycle.bin"
                            | "system volume information"
                            | ".git"
                            | "node_modules"
                            | "winsxs"
                            | "recovery"
                            | "cache"
                            | "temp"
                    )
                    && !name.starts_with(".fc-")
                {
                    queue.push_back((entry.path(), depth - 1));
                }
                continue;
            }
            if !ty.is_file()
                || !(name.ends_with(".exe") || name.ends_with(".bin") || name.ends_with(".onnx"))
            {
                continue;
            }
            if let Some(row) = rows
                .iter_mut()
                .find(|r| !r.installed && r.found.len() < 8 && r.spec.matches(&name))
            {
                let path = entry.path();
                if path == row.spec.target(root) || !seen.insert(path.clone()) || !local(&path) {
                    continue;
                }
                match inspect(row.spec, &path, &progress.stop, false) {
                    Ok(c) => {
                        if !row.found.iter().any(|v| v.files == c.files) {
                            row.found.push(c);
                        }
                        row.chosen = row.spec.model();
                        row.status = if row.repair {
                            crate::t("Для восстановления")
                        } else if row.spec.model() {
                            crate::t("Проверена SHA-256")
                        } else {
                            crate::t("Найдена другая сборка · выбери, только если доверяешь источнику")
                        }
                        .into();
                    }
                    Err(e) if row.found.is_empty() => row.status = crate::tf!("Пропущено · {e}"),
                    _ => {}
                }
            }
        }
    }
    rows
}
fn roots(full: bool) -> Vec<(PathBuf, usize)> {
    let mut dirs = vec![(store::tools_dir(), 6), (ff::exe_dir(), 1)];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).map(|p| (p, 0)))
    }
    for key in [
        "LOCALAPPDATA",
        "ProgramFiles",
        "ProgramW6432",
        "ProgramData",
    ] {
        if let Some(root) = std::env::var_os(key) {
            for folder in [
                "Programs",
                "Microsoft/WinGet/Packages",
                "ffmpeg",
                "FastClipper",
                "chocolatey/lib",
            ] {
                dirs.push((PathBuf::from(&root).join(folder), 5));
            }
        }
    }
    for folder in [
        "Downloads",
        "Desktop",
        "Documents",
        "scoop/apps",
        ".cache/huggingface",
    ] {
        dirs.push((store::home().join(folder), 5));
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        for disk in b'A'..=b'Z' {
            let path = format!("{}:\\", disk as char);
            let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
            if unsafe { GetDriveTypeW(wide.as_ptr()) } == 3 {
                let p = PathBuf::from(path);
                dirs.push((p.join("ffmpeg"), 3));
                dirs.push((p.join("Tools"), 4));
                dirs.push((p, if full { usize::MAX } else { 1 }));
            }
        }
    }
    dirs.retain(|(p, _)| !p.to_string_lossy().starts_with(r"\\"));
    dirs
}
#[cfg(test)]
fn install(root: &Path, row: &Row, stop: &AtomicBool) -> R<Option<PathBuf>> {
    install_tracked(root, row, stop, &|_| {}, &|| false)
}
// Only the queue may publish. A slow worker owns its private staging directory
// until it finishes, even when the queue has already skipped that component.
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn prepare_bounded<T: Send + 'static>(
    stop: &AtomicBool,
    skip: &dyn Fn() -> bool,
    step: &dyn Fn(String),
    idle: std::time::Duration,
    work: impl FnOnce(&AtomicBool, &dyn Fn(String)) -> R<T> + Send + 'static,
) -> R<T> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let token = cancelled.clone();
    let (tx, rx) = mpsc::channel();
    let (done, result) = mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let value = work(&token, &|msg| {
                let _ = tx.send(msg);
            });
            let _ = done.send(value);
        })
        .map_err(err)?;
    let mut last = std::time::Instant::now();
    let mut previous = String::new();
    loop {
        if stop.load(Relaxed) || skip() {
            cancelled.store(true, Relaxed);
            return Err(if stop.load(Relaxed) {
                crate::t("Остановлено")
            } else {
                crate::t("Пропущено")
            }
            .into());
        }
        for detail in rx.try_iter() {
            if detail != previous {
                last = std::time::Instant::now();
                previous = detail.clone();
                step(detail);
            }
        }
        match result.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(value) => return value,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(crate::t("Проверка прервалась").into()),
            Err(_) if last.elapsed() >= idle => {
                cancelled.store(true, Relaxed);
                return Err(crate::t("Нет прогресса. Повтори установку этого компонента").into());
            }
            Err(_) => {}
        }
    }
}

fn install_tracked(
    root: &Path,
    row: &Row,
    stop: &AtomicBool,
    step: &dyn Fn(String),
    skip: &dyn Fn() -> bool,
) -> R<Option<PathBuf>> {
    check(stop)?;
    let spec = row.spec;
    let target = spec.target(root);
    let parent = target.parent().ok_or(crate::t("Нет папки"))?;
    fs::create_dir_all(parent).map_err(err)?;
    let base = if spec.model() {
        crate::storage::for_tools(root)
    } else {
        root.to_owned()
    };
    if !local(&base) || !local(parent) {
        return Err(crate::t("Папка компонентов недоступна").into());
    }
    let stage = parent.join(format!(".fc-{:016x}", rand::random::<u64>()));
    let candidate = row.found.get(row.idx).cloned();
    let prepared = prepare_bounded(
        stop,
        skip,
        step,
        std::time::Duration::from_secs(120),
        move |stop, step| {
            fs::create_dir(&stage).map_err(err)?;
            let guard = Stage(stage);
            let stage = &guard.0;
            if let Some(src) = candidate {
                for (name, expected) in &src.files {
                    step(crate::tf!("Копирую {name}"));
                    let input = if spec.model() {
                        src.path.clone()
                    } else {
                        src.path.with_file_name(name)
                    };
                    let out = stage.join(name);
                    fs::create_dir_all(out.parent().unwrap()).map_err(err)?;
                    let mut dest = fs::File::create_new(&out).map_err(err)?;
                    let hash = stream(&input, &mut dest, spec.name.ends_with(".onnx"), stop)?;
                    if &hash != expected {
                        return Err(crate::t("Файлы изменились. Повтори поиск").into());
                    }
                    dest.sync_all().map_err(err)?;
                }
                if !spec.model() {
                    store::write_json(&stage.join("files.json"), &src.files).map_err(err)?;
                }
            } else if spec.model() {
                spec.download(stage, stop, step)?;
            } else {
                return Err(crate::t("Нужен проверенный источник").into());
            }
            step(crate::t("Проверяю SHA-256").into());
            inspect(spec, &stage.join(spec.name), stop, true)?;
            check(stop)?;
            Ok(guard)
        },
    )?;
    check(stop)?;
    if skip() {
        return Err(crate::t("Пропущено").into());
    }
    let stage = &prepared.0;
    let source = if spec.model() {
        stage.join(spec.name)
    } else {
        stage.clone()
    };
    let backup = if target.exists() {
        if !row.repair || !local(&target) || target.is_file() != spec.model() {
            return Err(crate::t("Путь занят. Повтори поиск").into());
        }
        let file = if spec.model() {
            target.clone()
        } else {
            target.join(spec.name)
        };
        if inspect(spec, &file, stop, true).is_ok() {
            return Err(crate::t("Компонент уже восстановлен").into());
        }
        check(stop)?;
        let backups = root.with_file_name("backups");
        fs::create_dir_all(&backups).map_err(err)?;
        if !local(&backups) {
            return Err(crate::t("Папка резервных копий недоступна").into());
        }
        let old = backups.join(format!(
            ".fc-backup-{}-{:016x}",
            spec.name,
            rand::random::<u64>()
        ));
        fs::rename(&target, &old).map_err(err)?;
        Some(old)
    } else {
        None
    };
    // A file can appear between inspection and publication. A normal model
    // install must never replace it, including an optional catalogue upgrade.
    let publish = if spec.model() && backup.is_none() {
        store::publish_created(&source, &target)
    } else {
        fs::rename(&source, &target)
    };
    if let Err(e) = publish {
        if let Some(old) = &backup
            && fs::rename(old, &target).is_err()
        {
            return Err(crate::tf!("Старая копия в {}", old.display()));
        }
        return Err(err(e));
    }
    Ok(backup)
}

#[derive(Default)]
pub(super) struct Panel {
    welcome: welcome::Setup,
    models: models::Manager,
    rows: Vec<Row>,
    job: Option<(Arc<Progress>, mpsc::Receiver<Vec<Row>>, bool)>,
    summary: String,
    failed: bool,
    full: bool,
    download_report: bool,
    individual: bool,
    programs: Option<(std::time::Instant, downloads::Programs)>,
}
impl Panel {
    pub(super) fn tasks(&self)->bool{self.job.is_some()||self.model_active()}
    fn start(&mut self, ctx: egui::Context, installing: bool, folder: Option<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        self.download_report=false;
        self.programs = None;
        self.job = Some((progress.clone(), rx, installing));
        let mut rows = std::mem::take(&mut self.rows);
        self.models.confirm.clear();
        let full = self.full;
        self.summary.clear();
        std::thread::spawn(move || {
            let root = store::tools_dir();
            if !installing {
                let locations = folder
                    .map(|dir| vec![(dir, usize::MAX)])
                    .unwrap_or_else(|| roots(full));
                rows = scan(&root, locations, &progress);
                for row in &mut rows {
                    row.choose_verified();
                }
            }
            if !progress.stop.load(Relaxed) {
                progress.copying.store(true, Relaxed);
                let total = rows.iter().filter(|r| r.chosen).count();
                for (index, row) in rows.iter_mut().filter(|r| r.chosen).enumerate() {
                    if progress.stop.load(Relaxed) {
                        break;
                    }
                    let label = row.spec.label;
                    let step = |detail: String| {
                        if let Ok(mut current) = progress.current.lock() {
                            *current = crate::tf!("{} из {total} · {label} · {detail}", index + 1);
                        }
                    };
                    step(crate::t("Подготовка").into());
                    crate::diagnostics::record(format_args!(
                        "Компоненты | {label} | начало | загрузка={}",
                        row.found.is_empty()
                    ));
                    progress.active.store(index + 1, Relaxed);
                    let skipped = || progress.skip.load(Relaxed) == index + 1;
                    row.status = match install_tracked(&root, row, &progress.stop, &step, &skipped)
                    {
                        Ok(old) => {
                            progress.copied.fetch_add(1, Relaxed);
                            row.installed = true;
                            row.chosen = false;
                            row.repair = false;
                            row.found.clear();
                            ff::refresh_path();
                            old.map_or_else(
                                || crate::t("Установлено и проверено").into(),
                                |path| crate::tf!("Восстановлено · копия в {}", path.display()),
                            )
                        }
                        Err(e) => {
                            if !progress.stop.load(Relaxed) && !skipped() {
                                progress.failed.fetch_add(1, Relaxed);
                            }
                            crate::tf!("Не установлено · {e}")
                        }
                    };
                    progress.active.store(0, Relaxed);
                    crate::diagnostics::record(format_args!(
                        "Компоненты | {label} | установлен={}",
                        row.installed
                    ));
                    ctx.request_repaint();
                }
            }
            let _ = tx.send(rows);
            ctx.request_repaint();
        });
    }
    pub(super) fn show(&mut self, ui: &mut Ui, p: &Pal) -> bool {
        if self.models.busy(ui,p) {return false;}
        self.progress_ui(ui,p,false)
    }
    // A user can close the import prompt while a requested search is still
    // running. Collect its report even when no tools panel is visible.
    pub(super) fn take_install_failure(&mut self) -> Option<String> {
        let tools = std::mem::take(&mut self.failed).then(|| self.summary.clone());
        self.take_model_failure().or(tools)
    }
    pub(super) fn poll_tools(&mut self)->bool {
        let mut refresh = false;
        if let Some((progress, rx, installing)) = &self.job {
            let count = progress.count.load(Relaxed);
            let stopped = progress.stop.load(Relaxed);
            match rx.try_recv() {
                Ok(rows) => {
                    if stopped && !*installing && !progress.copying.load(Relaxed) {
                        self.summary = crate::t("Поиск остановлен. Файлы не изменены.").into();
                        self.job = None;
                        return false;
                    }
                    let ready = rows.iter().filter(|r| r.installed).count();
                    let found = rows.iter().filter(|r| !r.found.is_empty()).count();
                    let copied = progress.copied.load(Relaxed);
                    self.summary = if self.download_report {
                        crate::tf!("Готово программ · {ready} из {}. Установлено сейчас · {copied}.",rows.len())
                    } else if *installing {
                        crate::tf!(
                            "Установлено сейчас · {copied}. Всего в FastClipper · {ready} из {}.",
                            rows.len()
                        )
                    } else {
                        crate::tf!(
                            "Проверено папок · {count}. Недоступно · {}. Установлено автоматически · {copied}. Всего готово · {ready}. Требуют внимания · {found}.",
                            progress.skipped.load(Relaxed)
                        )
                    };
                    let failed = progress.failed.load(Relaxed);
                    self.failed = failed > 0;
                    if failed > 0 {
                        self.summary
                            .push_str(&crate::tf!(" Ошибок · {failed}. Подробности ниже."));
                    }
                    if stopped {
                        self.summary.insert_str(0, crate::t("Остановлено. "))
                    }
                    self.welcome.settle(!stopped && failed == 0 && !rows.is_empty() && ready == rows.len());
                    self.rows = rows;
                    self.programs = None;
                    self.job = None;
                    refresh = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.failed = true;
                    self.summary = crate::t("Проверка прервалась. Повтори поиск.").into();
                    self.welcome.settle(false);
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        refresh
    }

    fn progress_ui(&mut self,ui:&mut Ui,p:&Pal,models_only:bool)->bool {
        let refresh=self.poll_tools();
        if let Some((progress, _, installing)) = &self.job {
            let stopped = progress.stop.load(Relaxed);
            let count = progress.count.load(Relaxed);
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(if stopped {
                    crate::t("Останавливаю…").to_string()
                } else if *installing || progress.copying.load(Relaxed) {
                    progress
                        .current
                        .lock()
                        .ok()
                        .filter(|v| !v.is_empty())
                        .map(|v| v.clone())
                        .unwrap_or_else(|| crate::t("Подготовка…").to_string())
                } else {
                    crate::tf!("Проверяю папки · {count}")
                });
                let active = progress.active.load(Relaxed);
                if active > 0
                    && !stopped
                    && w::button(ui, p, "Пропустить", Kind::Soft).clicked()
                {
                    progress.skip.store(active, Relaxed);
                }
                if w::button(ui, p, "Остановить", Kind::Soft).clicked() {
                    progress.stop.store(true, Relaxed);
                }
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
            return false;
        }
        if models_only {return refresh;}
        self.quick_choices(ui,p);
        if self.job.is_some(){return refresh}
        ui.add_space(w::GAP_S);
        ui.separator();
        w::title(ui,p,crate::t("На компьютере"),w::T_TEXT);
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Найти на ПК", Kind::Soft).clicked()
            {
                self.start(ui.ctx().clone(), false, None);
            }
            if w::button(ui, p, "Выбрать папку…", Kind::Soft).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.start(ui.ctx().clone(), false, Some(path));
            }
            w::check(ui, p, &mut self.full, "Глубокий поиск по дискам");
        });
        if self.job.is_some() {
            return refresh;
        }
        if self.rows.is_empty() || self.download_report {
            w::wrap(
                ui,
                p,
                crate::t("Уже скачал файлы? Поиск подключит проверенные копии без интернета. Остальные можно выбрать в отчёте."),
                w::T_HINT,
                true,
            );
        }
        if self.download_report {return refresh}
        if !self.summary.is_empty() {
            w::wrap(ui, p, &self.summary, w::T_HINT, true);
        }
        if !self.rows.is_empty() {
            if self.rows.iter().any(|r| r.repair) {
                w::wrap(
                    ui,
                    p,
                    crate::t("Отметь компоненты для восстановления. Старые копии сохранятся в папке backups."),
                    w::T_HINT,
                    true,
                );
            }
            w::wrap(
                ui,
                p,
                crate::t("Автоматически устанавливаются только проверенные по SHA-256 файлы. Вручную выбирай только знакомые EXE и библиотеки. Поиск ничего не запускает."),
                w::T_HINT,
                true,
            );
            for row in &mut self.rows {
                let spec = row.spec;
                ui.push_id(spec.name, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if row.installed || (row.found.is_empty() && !spec.model()) {
                            ui.strong(spec.label).on_hover_text(
                                spec.target(&store::tools_dir()).display().to_string(),
                            );
                        } else {
                            w::check(ui, p, &mut row.chosen, spec.label);
                        }
                        w::label(ui, p, &row.status, w::T_HINT, true);
                        if !row.installed && row.found.is_empty() {
                            if spec.model() {
                                ui.label(match spec.name {
                                    "nudenet-320n-ir9.onnx" => crate::t("Скачать · 12 МБ"),
                                    "nudenet-640m-ir9.onnx" => crate::t("Скачать · 104 МБ"),
                                    subs::tiny::FILE => crate::t("Локально · 46,2 МБ"),
                                    _ => crate::t("Скачать · 574 МБ"),
                                });
                            } else {
                                w::setup_hyperlink(ui, p, "Сайт проекта", spec.url);
                            }
                        }
                    });
                    if row.found.len() > 1 {
                        use crate::w::{GlassCombo as _, GlassUi as _};
                        egui::ComboBox::from_id_salt(spec.name)
                            .selected_text(crate::tf!("Копия {} из {}", row.idx + 1, row.found.len()))
                            .show_combo(ui, |ui| {
                                for (i, c) in row.found.iter().enumerate() {
                                    if ui
                                        .fc_value(
                                            &mut row.idx,
                                            i,
                                            c.path.display().to_string(),
                                        )
                                        .changed()
                                    {
                                        row.chosen = spec.model();
                                    }
                                }
                            });
                    }
                    if let Some(c) = row.found.get(row.idx) {
                        if let Some(v) = &c.version {
                            ui.label(crate::tf!("Версия {v}"));
                        }
                        w::wrap(ui, p, c.path.display().to_string(), w::T_HINT, true);
                        if !spec.model() {
                            ui.collapsing(
                                crate::tf!("Состав и SHA-256 · {}", c.files.len()),
                                |ui| {
                                    for (name, hash) in &c.files {
                                        ui.label(name);
                                        ui.monospace(hash);
                                    }
                                },
                            );
                        }
                    }
                });
            }
            let count = self.rows.iter().filter(|r| r.chosen).count();
            let downloads = self
                .rows
                .iter()
                .filter(|r| r.chosen && r.found.is_empty())
                .count();
            if count > 0 {
                w::wrap(
                    ui,
                    p,
                    crate::tf!(
                        "Выбрано · {count}. Скачать · {downloads}. Инструменты · {} · Модели · {}",
                        store::tools_dir().display(),
                        store::models_dir().display()
                    ),
                    w::T_HINT,
                    true,
                );
            }
            ui.horizontal_wrapped(|ui| {
                let label = if self.rows.iter().any(|r| !r.installed && r.repair) {
                    crate::t("Восстановить компоненты")
                } else {
                    crate::t("Установить выбранное")
                };
                if w::button_dim(ui, p, label, Kind::Accent, count > 0, false).clicked()
                    && count > 0
                {
                    self.start(ui.ctx().clone(), true, None);
                }
                if w::button(ui, p, "Скрыть отчёт", Kind::Soft).clicked() {
                    self.rows.clear();
                    self.summary.clear();
                }
            });
        }
        refresh
    }
}

#[cfg(windows)]
fn version(path: &Path) -> Option<String> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    #[link(name = "version")]
    unsafe extern "system" {
        fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(file: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
        fn VerQueryValueW(
            data: *const c_void,
            key: *const u16,
            value: *mut *const u32,
            len: *mut u32,
        ) -> i32;
    }
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // Read the fixed resource only. No process or library from the candidate is loaded.
    unsafe {
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), std::ptr::null_mut());
        if size == 0 || size > 4 * 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        let data = buf.as_mut_ptr().cast();
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, data) == 0 {
            return None;
        }
        let mut ptr = std::ptr::null();
        let mut len = 0;
        if VerQueryValueW(data, [92, 0].as_ptr(), &mut ptr, &mut len) == 0
            || len < 16
            || ptr.is_null()
        {
            return None;
        }
        let offset = (ptr as usize).checked_sub(data as usize)?;
        if offset % 4 != 0 {
            return None;
        }
        let info = buf.get(offset / 4..offset / 4 + 4)?;
        if info[0] != 0xfeef04bd {
            return None;
        }
        Some(format!(
            "{}.{}.{}.{}",
            info[2] >> 16,
            info[2] & 65535,
            info[3] >> 16,
            info[3] & 65535
        ))
    }
}
#[cfg(not(windows))]
fn version(_: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Arc<crate::live::SessionDir> {
        crate::live::SessionDir::new("component-tests").unwrap()
    }
    #[test]
    fn hidden_tools_panel_collects_one_report_without_restarting_search() {
        let mut panel=Panel::default();
        let (tx,rx)=mpsc::channel();
        panel.job=Some((Arc::new(Progress::default()),rx,false));
        assert!(!panel.poll_tools() && panel.tasks());
        tx.send(Vec::new()).unwrap();
        assert!(panel.poll_tools());
        assert!(!panel.tasks() && !panel.poll_tools());
        assert!(panel.summary.contains("Проверено папок"));
    }

    #[test]
    fn batch_continues_after_eighth_stalls() {
        use std::time::Duration;
        let stop = AtomicBool::new(false);
        let mut completed = vec![];
        let (tx, rx) = mpsc::channel();
        for index in 1..=11 {
            let tx = tx.clone();
            let result = prepare_bounded(
                &stop,
                &|| false,
                &|_| {},
                Duration::from_millis(150),
                move |cancel, step| {
                    if index == 8 {
                        for _ in 0..60 {
                            step(crate::transfer::file_progress(crate::t("Скачиваю"), 0, 0));
                            std::thread::sleep(Duration::from_millis(15));
                            if cancel.load(Relaxed) {
                                tx.send(index).unwrap();
                                break;
                            }
                        }
                    }
                    Ok(index)
                },
            );
            if index == 8 {
                assert!(result.unwrap_err().contains("Нет прогресса"))
            } else {
                completed.push(result.unwrap())
            }
        }
        assert_eq!(completed, [1, 2, 3, 4, 5, 6, 7, 9, 10, 11]);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), 8);
    }

    #[test]
    fn automatic_selection_requires_verified_local_files() {
        let d = fixture();
        let root = d.0.join("tools");
        let p = Progress::default();
        let spec = specs()[0];
        let mut row = Row::new(spec, &root, &p);
        let mut file = Candidate {
            path: d.0.join(spec.name),
            version: None,
            files: vec![(spec.name.into(), "unknown".into())],
        };
        row.found.push(file.clone());
        row.choose_verified();
        assert!(!row.chosen);
        file.files[0].1 = "589e50b766d251afdf181dd664d40bd94407e200b019989fd7468c7d118a28d0".into();
        row.found.push(file.clone());
        row.choose_verified();
        assert!(row.chosen && row.idx == 1);
        row.repair = true;
        row.choose_verified();
        assert!(!row.chosen);
        file.files
            .push(("avcodec-62.dll".into(), "unverified".into()));
        assert!(!trusted_local(spec, &file));
        let mut model = Row::new(*specs().last().unwrap(), &root, &p);
        model.choose_verified();
        assert!(!model.chosen);
    }
    #[test]
    fn component_model_repair_and_cancel() {
        let dir = fixture();
        let root = dir.0.join("tools");
        let progress = Progress::default();
        let spec = Spec {
            label: "test",
            name: "test.onnx",
            hash: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            url: "",
        };
        let input = dir.0.join("test.onnx");
        fs::write(&input, b"abc").unwrap();
        let mut row = Row::new(spec, &root, &progress);
        row.found
            .push(inspect(spec, &input, &progress.stop, false).unwrap());
        row.choose_verified();
        assert!(row.chosen);
        install(&root, &row, &progress.stop).unwrap();
        let target = spec.target(&root);
        assert_eq!(fs::read(&input).unwrap(), b"abc");
        assert!(Row::new(spec, &root, &progress).installed);
        fs::write(&target, b"partial").unwrap();
        row.repair = true;
        fs::write(&input, b"changed").unwrap();
        assert!(install(&root, &row, &progress.stop).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"partial");
        fs::write(&input, b"abc").unwrap();
        let backup = install(&root, &row, &progress.stop).unwrap().unwrap();
        assert_eq!(fs::read(backup).unwrap(), b"partial");
        assert_eq!(fs::read(&target).unwrap(), b"abc");
        progress.stop.store(true, Relaxed);
        assert!(install(&root, &row, &progress.stop).is_err());
    }
    #[test]
    fn component_search_rejects_bad_files() {
        let dir = fixture();
        for name in ["ffmpeg.exe", "320n.onnx", "ggml-large-v3-turbo-q5_0.bin"] {
            fs::write(dir.0.join(name), b"incomplete").unwrap();
        }
        let rows = scan(
            &dir.0.join("tools"),
            vec![(dir.0.clone(), 1)],
            &Progress::default(),
        );
        assert!(rows.iter().all(|r| !r.chosen && r.found.is_empty()));
        assert_eq!(
            rows.iter()
                .filter(|r| r.status.contains("Пропущено"))
                .count(),
            3
        );
    }
    #[test]
    #[ignore = "requires isolated empty profile and a pinned FFmpeg toolset on PATH"]
    fn one_click_verified_tools() {
        let dir = fixture();
        if std::env::var_os("FC_ONE_CLICK_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "app::components::tests::one_click_verified_tools",
                    "--ignored",
                ])
                .env("FC_PROFILE_DIR", dir.0.join("profile"))
                .env("FC_ONE_CLICK_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let exe = ff::which("ffmpeg.exe").unwrap();
        let folder = exe.parent().unwrap();
        let mut panel = Panel::default();
        for expected in [3, 0] {
            panel.start(egui::Context::default(), false, Some(folder.to_owned()));
            let (progress, rx, _) = panel.job.take().unwrap();
            let rows = rx
                .recv_timeout(std::time::Duration::from_secs(120))
                .unwrap();
            assert_eq!(progress.copied.load(Relaxed), expected);
            for row in rows.iter().filter(|r| r.spec.name.starts_with("ff")) {
                assert!(row.installed && !row.chosen);
                assert!(folder.join(row.spec.name).is_file());
                assert!(ff::imported(row.spec.name).is_file());
            }
            assert!(rows.iter().filter(|r| r.spec.model()).all(|r| !r.installed));
        }
    }
    #[test]
    #[ignore = "requires trusted local FFmpeg on PATH"]
    fn component_ffmpeg_roundtrip() {
        let dir = fixture();
        let root = dir.0.join("tools");
        let exe = ff::which("ffmpeg.exe").unwrap();
        let p = Progress::default();
        let rows = scan(&root, vec![(exe.parent().unwrap().to_path_buf(), 0)], &p);
        for row in rows.iter().filter(|r| r.spec.name.starts_with("ff")) {
            assert!(!row.chosen);
            if row.spec.name != "ffmpeg.exe" && row.found.is_empty() {
                continue;
            }
            assert!(!row.found.is_empty());
            install(&root, row, &p.stop).unwrap();
            assert!(Row::new(row.spec, &root, &p).installed);
            let path = row.spec.target(&root).join(row.spec.name);
            let out = ff::hide(std::process::Command::new(path).arg("-version"))
                .output()
                .unwrap();
            assert!(out.status.success());
            println!(
                "{}",
                String::from_utf8_lossy(&out.stdout).lines().next().unwrap()
            );
        }
    }
}
