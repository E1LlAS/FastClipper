//! Optional Windows pack managed by FastClipper. No shell, system service, login,
//! changes to the user's Ollama folders or service on their normal port.
//! The fixed distribution is checked on the background worker, never on a UI frame.
use super::ollama::Local;
use crate::{ff, store::OwnedMedia};
use ring::digest::{Context, SHA256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
pub(super) const MANIFEST: &str =
    "models/manifests/registry.ollama.ai/library/qwen3-vl/2b-instruct";
pub(super) const PINS: &str = include_str!("portable.pins");
const INCOMPLETE: &str = "Не удалось проверить файлы компонента. Проверь установку в настройках FastClipper.";
const INTERRUPTED: &str = "Оценка остановлена.";
const FAILED: &str =
    "Не удалось запустить локальную Ollama. Проверь доступную память и файлы модели.";

pub(super) fn bundled() -> bool {
    let base = super::install::path(super::install::QWEN);
    cfg!(windows)
        && base.join(".fastclipper-package").is_file()
        && base.join(MANIFEST).is_file()
        && base.join("runtime/ollama.exe").is_file()
}
pub(super) fn regular(p: &Path) -> Result<fs::Metadata, &'static str> {
    let m = p.symlink_metadata().map_err(|_| INCOMPLETE)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(INCOMPLETE);
        }
    }
    if m.is_symlink() {
        Err(INCOMPLETE)
    } else {
        Ok(m)
    }
}
fn check_tree(path: &Path, allowed: &HashSet<PathBuf>) -> Result<(), &'static str> {
    if !regular(path)?.is_dir() {
        return Err(INCOMPLETE);
    }
    for f in fs::read_dir(path).map_err(|_| INCOMPLETE)? {
        let file = f.map_err(|_| INCOMPLETE)?.path();
        if regular(&file)?.is_dir() {
            if !allowed.iter().any(|a| a.starts_with(&file)) {
                return Err(INCOMPLETE);
            }
            check_tree(&file, allowed)?;
        } else if !allowed.contains(&file) {
            return Err(INCOMPLETE);
        }
    }
    Ok(())
}
pub(super) fn verify(root: &Path, pins: &str, stop: &AtomicBool) -> Result<(), &'static str> {
    verify_reporting(root, pins, stop, &|_, _| {})
}

pub(super) fn verify_reporting(
    root: &Path,
    pins: &str,
    stop: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<(), &'static str> {
    static CHECKED: Mutex<Vec<(String, OwnedMedia)>> = Mutex::new(Vec::new());
    let mut files = HashMap::new();
    if !regular(root)?.is_dir() {
        return Err(INCOMPLETE);
    }
    for row in pins.lines() {
        let (hash, rest) = row.split_once(' ').ok_or(INCOMPLETE)?;
        let (size, name) = rest.split_once(' ').ok_or(INCOMPLETE)?;
        let path = root.join(name);
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != root) {
            if !regular(d)?.is_dir() {
                return Err(INCOMPLETE);
            }
            dir = d.parent();
        }
        let m = regular(&path)?;
        if !m.is_file() || m.len() != size.parse::<u64>().map_err(|_| INCOMPLETE)? {
            return Err(INCOMPLETE);
        }
        files.insert(path, (hash, m.len()));
    }
    check_tree(&root.join("runtime"), &files.keys().cloned().collect())?;
    let total = files.values().try_fold(0u64, |sum, &(_, size)| sum.checked_add(size)).ok_or(INCOMPLETE)?;
    let mut done = 0u64;
    progress(0, total);
    let mut cache = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
    let mut buf = vec![0u8; 1024 * 1024];
    for (path, (digest, size)) in files {
        if stop.load(Ordering::Acquire) {
            return Err(INTERRUPTED);
        }
        let stamp = OwnedMedia::inspect(&path).map_err(|_| INCOMPLETE)?;
        if cache.iter().any(|(hash, old)| {
            hash == digest && old.path == stamp.path && old.still_owned().unwrap_or(false)
        }) {
            done += size;
            if done < total {
                progress(done, total);
            }
            continue;
        }
        let mut file = fs::File::open(&path).map_err(|_| INCOMPLETE)?;
        let mut sha = Context::new(&SHA256);
        loop {
            if stop.load(Ordering::Acquire) {
                return Err(INTERRUPTED);
            }
            let n = file.read(&mut buf).map_err(|_| INCOMPLETE)?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
            done = done.checked_add(n as u64).filter(|v| *v <= total).ok_or(INCOMPLETE)?;
            // Reserve completion for a successful integrity and ownership check.
            if done < total {
                progress(done, total);
            }
        }
        let mut actual = String::with_capacity(64);
        for byte in sha.finish().as_ref() {
            use std::fmt::Write;
            write!(&mut actual, "{byte:02x}").map_err(|_| INCOMPLETE)?;
        }
        if actual != digest || !stamp.still_owned().unwrap_or(false) {
            return Err(INCOMPLETE);
        }
        cache.retain(|(_, c)| c.path != stamp.path);
        cache.push((digest.into(), stamp));
    }
    drop(cache);
    if stop.load(Ordering::Acquire) {
        return Err(INTERRUPTED);
    }
    progress(total, total);
    Ok(())
}

pub(super) struct Session {
    pub model: Local,
    #[cfg(windows)]
    _child: Option<WindowsHost>,
}
impl Session {
    pub fn open(local: Local, stop: &AtomicBool) -> Result<Self, String> {
        Self::open_reporting(local, stop, &|_, _| {})
    }

    pub(super) fn open_reporting(
        local: Local,
        stop: &AtomicBool,
        progress: &dyn Fn(u64, u64),
    ) -> Result<Self, String> {
        #[cfg(not(windows))]
        let _ = (stop, progress);
        #[cfg(windows)]
        if local.0 == Local::default().0 && bundled() {
            let (model, child) =
                WindowsHost::launch(super::install::QWEN, stop, progress)?;
            return Ok(Self {
                model,
                _child: Some(child),
            });
        }
        Ok(Self {
            model: local,
            #[cfg(windows)]
            _child: None,
        })
    }
}
/// A search owns its own loopback runtime until the last batch is done.
/// Listing available features never starts a service or downloads a file.
pub(crate) struct EmbeddingSession {
    port: u16,
    #[cfg(windows)]
    _child: Option<WindowsHost>,
}
impl EmbeddingSession {
    pub(crate) fn installed() -> bool {
        cfg!(windows) && super::install::installed(&crate::store::tools_dir(),super::install::BGE).is_some()
    }
    pub(crate) fn open(stop:&AtomicBool) -> Result<Self,String> {
        if stop.load(Ordering::Acquire) {return Err(INTERRUPTED.into())}
        #[cfg(windows)]
        if Self::installed() {
            let (model,child)=WindowsHost::launch(super::install::BGE, stop, &|_, _| {})?;
            return Ok(Self{port:model.0,_child:Some(child)});
        }
        Ok(Self{port:Local::default().0,#[cfg(windows)] _child:None})
    }
    pub(crate) fn url(&self,op:&str)->String{
        format!("http://127.0.0.1:{}/api/{op}",self.port)
    }
}
#[cfg(windows)]
struct WindowsHost {
    // Closing this job on normal exit, cancellation or process termination also
    // releases any child inference runners and their GPU memory.
    _job: std::os::windows::io::OwnedHandle,
    _work: std::sync::Arc<crate::live::SessionDir>,
}
#[cfg(windows)]
impl WindowsHost {
    fn launch(
        pack: &str,
        stop: &AtomicBool,
        progress: &dyn Fn(u64, u64),
    ) -> Result<(Local, Self), String> {
        use std::{
            net::{Ipv4Addr, TcpListener},
            os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};
        let root = super::install::path(pack);
        super::install::verify_at_reporting(&root, pack, stop, progress)?;
        let job = unsafe {
            let handle =
                CreateJobObjectW(None, windows::core::PCWSTR::null()).map_err(|_| FAILED)?;
            // This process owns the handle returned by CreateJobObjectW exactly once.
            let owned = OwnedHandle::from_raw_handle(handle.0 as _);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
            .map_err(|_| FAILED)?;
            owned
        };
        let work = crate::live::SessionDir::new("clip-model")?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| FAILED)?;
        let addr = listener.local_addr().map_err(|_| FAILED)?;
        let runtime = root.join("runtime");
        let mut cmd = Command::new(runtime.join("ollama.exe"));
        ff::ai_priority(&mut cmd);
        for (k, _) in std::env::vars_os() {
            let key = k.to_string_lossy().to_ascii_uppercase();
            if key.starts_with("OLLAMA_") || key.starts_with("GGML_") || key.ends_with("_PROXY") {
                cmd.env_remove(k);
            }
        }
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .ok_or(FAILED)?;
        cmd.arg("serve")
            .current_dir(&runtime)
            .env(
                "PATH",
                std::env::join_paths([runtime.clone(), system.join("System32"), system])
                    .map_err(|_| FAILED)?,
            )
            .env("OLLAMA_HOST", addr.to_string())
            .env("OLLAMA_MODELS", root.join("models"))
            .env("OLLAMA_NO_CLOUD", "1")
            .env("OLLAMA_NOPRUNE", "1")
            .env("OLLAMA_NUM_PARALLEL", "1")
            .env("OLLAMA_CONTEXT_LENGTH", "4096")
            .env("OLLAMA_MAX_LOADED_MODELS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for v in [
            "USERPROFILE",
            "HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "TMP",
            "TEMP",
        ] {
            cmd.env(v, &work.0);
        }
        if stop.load(Ordering::Acquire) {
            return Err(INTERRUPTED.into());
        }
        drop(listener);
        let mut child = cmd
            .spawn()
            .map_err(|err| crate::tf!("Не удалось запустить локальную Ollama. {err}"))?;
        // Both handles stay live for the duration of this call. The job initially has no members.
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
            return Err(crate::t("Не удалось изолировать локальную Ollama. Запуск остановлен.").into());
        }
        let host = Self {
            _job: job,
            _work: work,
        };
        let model = Local(addr.port());
        let since = Instant::now();
        // A cold GPU probe can outlast the first few HTTP timeouts, in
        // particular while the PC is recording, exporting or under CPU load.
        // Poll while this exact child is alive and let Stop interrupt the wait.
        let mut last_error = None;
        while since.elapsed() < Duration::from_secs(60) {
            if stop.load(Ordering::Acquire) {
                return Err(INTERRUPTED.into());
            }
            if let Some(status) = child.try_wait().map_err(|_| FAILED)? {
                return Err(crate::tf!(
                    "Локальная Ollama завершилась при запуске ({status})."
                ));
            }
            if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(180)).is_ok() {
                let ready = if pack == super::install::BGE {
                    (crate::edit::clip_review::bge_at(model.0) == Some(true))
                        .then_some(()).ok_or_else(||crate::t("Не удалось открыть BGE-M3. Проверь файлы модели.").to_owned())
                } else {
                    model.ready()
                };
                match ready {
                    Ok(()) if child.try_wait().map_err(|_| FAILED)?.is_none() => {
                        return Ok((model, host));
                    }
                    Ok(()) => return Err(FAILED.into()),
                    Err(reason) => last_error = Some(reason),
                }
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        Err(last_error.unwrap_or_else(|| {
            crate::t("Локальная Ollama не успела запуститься за минуту. Повтори попытку, когда нагрузка снизится.").into()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_translation_verification_tracks_actual_bytes_and_respects_cancellation() {
        let d = crate::live::SessionDir::new("pins-progress").unwrap();
        let base = &d.0;
        std::fs::create_dir(base.join("runtime")).unwrap();
        let path = base.join("runtime/demo.bin");
        let bytes = vec![23u8; 3 * 1024 * 1024 + 19];
        let size = bytes.len() as u64;
        std::fs::write(&path, &bytes).unwrap();
        let digest: String = ring::digest::digest(&SHA256, &bytes).as_ref().iter()
            .map(|b| format!("{b:02x}")).collect();
        let pins = format!("{digest} {size} runtime/demo.bin");
        let stop = AtomicBool::new(false);
        let cancelled = verify_reporting(base, &pins, &stop, &|done, total| {
            assert_eq!(total, size);
            if done > 0 && done < total {
                stop.store(true, Ordering::Release);
            }
        });
        assert_eq!(cancelled, Err(INTERRUPTED));
        stop.store(false, Ordering::Release);
        for cached in [false, true] {
            let samples = std::cell::RefCell::new(Vec::new());
            verify_reporting(base, &pins, &stop, &|done, total| {
                assert_eq!(total, size);
                samples.borrow_mut().push(done);
            }).unwrap();
            let samples = samples.into_inner();
            assert_eq!(samples.first(), Some(&0));
            assert_eq!(samples.last(), Some(&size));
            assert!(samples.windows(2).all(|s| s[0] <= s[1]));
            assert_eq!(samples.iter().any(|&v| v > 0 && v < size), !cached);
        }
        let bad = format!("{} {size} runtime/demo.bin", "0".repeat(64));
        assert_eq!(verify_reporting(base, &bad, &stop, &|n, size| assert!(n < size)), Err(INCOMPLETE));
    }

    #[test]
    fn only_a_complete_unmodified_pack_is_a_candidate() {
        let d = crate::live::SessionDir::new("pins").unwrap();
        let base = &d.0;
        let r = base.join("runtime");
        std::fs::create_dir(&r).unwrap();
        let stop = AtomicBool::new(false);
        let fixture =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad 3 runtime/demo.bin";
        assert!(verify(base, fixture, &stop).is_err());
        let p = r.join("demo.bin");
        std::fs::write(&p, b"abc").unwrap();
        assert!(verify(base, fixture, &stop).is_ok());
        let rogue = r.join("other.dll");
        std::fs::write(&rogue, b"abc").unwrap();
        assert!(verify(base, fixture, &stop).is_err());
        std::fs::remove_file(rogue).unwrap();
        std::fs::remove_file(&p).unwrap();
        std::fs::write(&p, b"def").unwrap();
        assert!(verify(base, fixture, &stop).is_err());
        std::fs::write(&p, b"abc").unwrap();
        stop.store(true, Ordering::Release);
        assert!(verify(base, fixture, &stop).is_err());
    }
    #[test]
    fn pin_list_contains_one_instruction_model_and_only_relative_paths() {
        let mut names = std::collections::BTreeSet::new();
        for row in PINS.lines() {
            let (h, rest) = row.split_once(' ').unwrap();
            let (len, path) = rest.split_once(' ').unwrap();
            assert!(
                h.len() == 64
                    && h.bytes().all(|c| c.is_ascii_hexdigit())
                    && len.parse::<u64>().unwrap() > 0
            );
            assert!(path.starts_with("runtime/") || path.starts_with("models/"));
            assert!(
                path.split('/')
                    .all(|c| c != "." && c != ".." && !c.is_empty() && !c.contains([':', '\\']))
            );
            assert!(names.insert(path));
        }
        assert!(names.contains("runtime/ollama.exe"));
        assert!(names.contains(MANIFEST));
        assert!(names.iter().all(|name| !name.ends_with("/2b")));
    }
}
