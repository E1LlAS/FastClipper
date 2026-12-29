//! File identity and no-follow checks used for every destructive operation.
//! On Windows, the final unlink refers to the verified handle, not a second
//! pathname lookup. Reject hard links as well as symlinks and junctions.
use super::*;
use std::collections::BTreeMap;
use std::io::{Read, Seek};

pub(super) fn check(stop: &AtomicBool) -> R<()> {
    if stop.load(Relaxed) {
        Err(crate::t("Операция остановлена.").into())
    } else {
        Ok(())
    }
}

pub(super) fn safe_kind(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub(super) fn local(path: &Path) -> bool {
    use std::path::Component;
    path.is_absolute()
        && path.components().all(|c| match c {
            Component::ParentDir => false,
            #[cfg(windows)]
            Component::Prefix(prefix) => matches!(
                prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
            ),
            #[cfg(windows)]
            Component::Normal(name) => name
                .to_str()
                .is_some_and(|s| !s.contains(':') && !s.ends_with(['.', ' '])),
            _ => true,
        })
}

pub(super) fn plain(path: &Path) -> bool {
    local(path)
        && path
            .ancestors()
            .all(|a| a.symlink_metadata().is_ok_and(|m| safe_kind(&m)))
}

pub(super) fn absent(path: &Path) -> bool {
    matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub(super) struct Identity {
    volume: u64,
    index: u64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Stamp {
    pub id: Identity,
    pub size: u64,
    pub modified: SystemTime,
}

#[cfg(windows)]
fn identity(file: &fs::File, is_dir: bool) -> io::Result<Identity> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct Info {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(h: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    let mut info = std::mem::MaybeUninit::uninit();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.index_high) << 32) | u64::from(info.index_low);
    if index == 0 || (!is_dir && info.links != 1) || info.attributes & 0x400 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(Identity {
        volume: u64::from(info.volume),
        index,
    })
}

#[cfg(unix)]
fn identity(file: &fs::File, is_dir: bool) -> io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    if m.ino() == 0 || (!is_dir && m.nlink() != 1) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(Identity {
        volume: m.dev(),
        index: m.ino(),
    })
}

#[cfg(not(any(windows, unix)))]
fn identity(_: &fs::File, _: bool) -> io::Result<Identity> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(super) fn stamp(file: &fs::File) -> io::Result<Stamp> {
    let m = file.metadata()?;
    if !safe_kind(&m) || !m.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(Stamp {
        id: identity(file, false)?,
        size: m.len(),
        modified: m.modified()?,
    })
}

fn open(path: &Path, dir: bool, delete: bool) -> io::Result<fs::File> {
    if !plain(path) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let access = if dir { 0x80 } else { 0x8000_0000 };
        options
            .access_mode(access | if delete { 0x10000 } else { 0 })
            .share_mode(if dir { 3 } else { 1 })
            .custom_flags(0x0020_0000 | if dir { 0x0200_0000 } else { 0 });
    }
    #[cfg(not(windows))]
    let _ = delete;
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !safe_kind(&meta) || meta.is_dir() != dir || !plain(path) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

pub(super) fn read(path: &Path) -> io::Result<(fs::File, Stamp)> {
    let file = open(path, false, false)?;
    let mark = stamp(&file)?;
    Ok((file, mark))
}

pub(super) fn directory(path: &Path) -> io::Result<Identity> {
    identity(&open(path, true, false)?, true)
}

pub(super) fn locked_directory(path: &Path, expected: Identity) -> R<fs::File> {
    let file = open(path, true, false).map_err(|e| store::disk_hint(&e))?;
    if identity(&file, true).ok() != Some(expected) {
        return Err(crate::t("Папка или диск изменились. Проверь подключение.").into());
    }
    Ok(file)
}

pub(super) fn bytes(path: &Path, max: u64) -> R<(Vec<u8>, Stamp)> {
    let (mut file, mark) = read(path).map_err(|e| store::disk_hint(&e))?;
    if mark.size > max {
        return Err(crate::t("Размер служебного файла не соответствует формату.").into());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| store::disk_hint(&e))?;
    if mark.size != bytes.len() as u64 || stamp(&file).ok() != Some(mark) {
        return Err(crate::t("Служебный файл изменился.").into());
    }
    Ok((bytes, mark))
}

pub(super) fn digest(file: &mut fs::File, stop: &AtomicBool) -> R<String> {
    file.rewind().map_err(|e| store::disk_hint(&e))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    loop {
        check(stop)?;
        let n = file.read(&mut buf).map_err(|e| store::disk_hint(&e))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(windows)]
fn unlink_handle(file: &fs::File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(
            h: *mut std::ffi::c_void,
            class: u32,
            data: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    // FileDispositionInfo. Mark for deletion while the same handle still
    // excludes writes and renames. No path-based fallback on unsupported FS.
    let delete = 1u32;
    if unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&delete as *const u32).cast(), 4) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn remove(path: &Path, expected: Stamp, sum: &str, stop: &AtomicBool) -> R<()> {
    let mut file = open(path, false, true).map_err(|e| store::disk_hint(&e))?;
    if stamp(&file).ok() != Some(expected)
        || digest(&mut file, stop)? != sum
        || stamp(&file).ok() != Some(expected)
        || !plain(path)
    {
        return Err(crate::t("Файл изменился после проверки. Он оставлен на диске.").into());
    }
    check(stop)?;
    #[cfg(windows)]
    {
        unlink_handle(&file).map_err(|e| store::disk_hint(&e))
    }
    #[cfg(not(windows))]
    {
        if read(path).map(|p| p.1).ok() != Some(expected) {
            return Err(crate::t("Файл подменён.").into());
        }
        fs::remove_file(path).map_err(|e| store::disk_hint(&e))
    }
}

pub(super) fn remove_empty(path: &Path, expected: Identity) {
    let Ok(file) = open(path, true, true) else { return };
    if identity(&file, true).ok() != Some(expected) {
        return;
    }
    #[cfg(windows)]
    let _ = unlink_handle(&file);
    #[cfg(not(windows))]
    let _ = fs::remove_dir(path);
}

/// Own the newly created file until it is flushed. A short write or a
/// cancellation releases only this handle. A foreign file is never replaced.
pub(super) struct Output {
    pub file: fs::File,
    #[cfg(not(windows))]
    path: PathBuf,
    id: Identity,
    sealed: bool,
}
impl Output {
    pub fn create(path: &Path) -> R<Self> {
        if !path.parent().is_some_and(plain) {
            return Err(crate::t("Недоступна папка назначения.").into());
        }
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.access_mode(0xC001_0000).share_mode(1).custom_flags(0x0020_0000);
        }
        let file = options.open(path).map_err(|e| store::disk_hint(&e))?;
        let id = stamp(&file).map_err(|e| store::disk_hint(&e))?.id;
        Ok(Self {
            file,
            #[cfg(not(windows))]
            path: path.into(),
            id,
            sealed: false,
        })
    }

    pub fn finish(mut self) -> R<Identity> {
        self.file.sync_all().map_err(|e| store::disk_hint(&e))?;
        self.sealed = true;
        Ok(self.id)
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        if self.sealed || stamp(&self.file).ok().map(|s| s.id) != Some(self.id) {
            return;
        }
        #[cfg(windows)]
        {
            let _ = unlink_handle(&self.file);
        }
        #[cfg(not(windows))]
        {
            if read(&self.path).is_ok_and(|(_, s)| s.id == self.id) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub dirs: BTreeMap<PathBuf, Identity>,
    pub files: BTreeMap<PathBuf, Stamp>,
    pub skipped: usize,
}

/// Overview may count inaccessible objects as skipped. A move requires an
/// exact manifest, including empty directories and every directory entry.
pub(super) fn scan(root: &Path, strict: bool, stop: &AtomicBool) -> R<Snapshot> {
    let mut found = Snapshot::default();
    let mut dirs = vec![root.to_path_buf()];
    let failure = |path: &Path| {
        crate::tf!(
            "Не удалось прочитать {}. Проверь доступ и отсутствие ссылок.",
            path.display()
        )
    };
    while let Some(dir) = dirs.pop() {
        check(stop)?;
        let Ok((id, entries)) = directory(&dir).and_then(|id| fs::read_dir(&dir).map(|entries| (id, entries)))
        else {
            if strict {
                return Err(failure(&dir));
            }
            found.skipped += 1;
            continue;
        };
        found.dirs.insert(dir.clone(), id);
        for entry in entries {
            check(stop)?;
            let Ok(entry) = entry else {
                if strict {
                    return Err(failure(&dir));
                }
                found.skipped += 1;
                continue;
            };
            let path = entry.path();
            if let Ok(meta) = path.symlink_metadata()
                && safe_kind(&meta)
                && local(&path)
            {
                if meta.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if meta.is_file()
                    && let Ok((_, mark)) = read(&path)
                {
                    found.files.insert(path, mark);
                    continue;
                }
            }
            if strict {
                return Err(failure(&path));
            }
            found.skipped += 1;
        }
    }
    Ok(found)
}
