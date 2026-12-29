//! Deletion is a separate operation from checking ownership for display.
//! Pin the object while taking the final proof. Never fall back to unlinking
//! by name on Windows, even if the drive cannot apply a disposition.
use super::{Path, io, media_identity};
use std::fs::File;
use std::time::SystemTime;

#[cfg(windows)]
use {
    std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    windows::Win32::{
        Foundation::{BOOLEAN, HANDLE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FileDispositionInfo, GetFileInformationByHandle,
            SetFileInformationByHandle,
        },
    },
};

/// Staging files change in size and timestamp as an encoder writes to them.
/// Capture the stable portion from create_new itself, before releasing the file.
#[derive(PartialEq, Eq)]
pub(super) struct Origin {
    id: (u64, u64),
    created: SystemTime,
}

impl Origin {
    pub(super) fn capture(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        #[cfg(windows)]
        let created = meta.created()?;
        #[cfg(not(windows))]
        let created = meta.created().unwrap_or(SystemTime::UNIX_EPOCH);
        Ok(Self {
            id: media_identity(file, &meta)?,
            created,
        })
    }

    pub(super) fn discard(&self, path: &Path) {
        let _ = checked(path, |file| Ok(Self::capture(file)? == *self));
    }
}

#[cfg(windows)]
fn plain(file: &File, links: u32) -> io::Result<bool> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the File owns the handle throughout the call and info is writable.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle() as _), &mut info) }
        .map_err(|_| io::Error::last_os_error())?;
    Ok(info.nNumberOfLinks == links
        && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        && file.metadata()?.is_file())
}

pub(super) fn checked(
    path: &Path,
    verify: impl FnOnce(&File) -> io::Result<bool>,
) -> io::Result<bool> {
    checked_links(path, 1, verify)
}

/// The legacy layout migration intentionally creates a second link before
/// publishing the new catalogue. Only retire the old name if both receipts
/// are current and point to the same file under two distinct names.
pub(super) fn retire_link(old: &super::OwnedMedia, new: &super::OwnedMedia) -> io::Result<bool> {
    let path = Path::new(&old.path);
    checked_links(path, 2, |file| {
        Ok(old.identity == new.identity
            && super::path_key(path) != super::path_key(Path::new(&new.path))
            && super::OwnedMedia::from_handle(file, old.path.clone())? == *old
            && new.still_owned()?)
    })
}

fn open_locked(path: &Path) -> io::Result<File> {
    let mut opts = File::options();
    #[cfg(windows)]
    {
        // Read-only checks on a JSON file or model can still read its contents.
        // Exclude writers and renames before checking the final ID and version.
        opts.access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    #[cfg(not(windows))]
    opts.read(true);

    opts.open(path)
}

#[cfg(windows)]
fn mark(file: &File, delete: bool) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: BOOLEAN(delete as u8),
    };
    // SAFETY: use the very same live handle whose identity was verified.
    // A later rename of any parent directory cannot redirect this call.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle() as _),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    }
    .map_err(|_| io::Error::last_os_error())?;
    Ok(())
}

fn checked_links(
    path: &Path,
    links: u32,
    verify: impl FnOnce(&File) -> io::Result<bool>,
) -> io::Result<bool> {
    let file = open_locked(path)?;
    #[cfg(windows)]
    {
        if !plain(&file, links)? || !verify(&file)? {
            return Ok(false);
        }
        mark(&file, true)?;
    }
    #[cfg(not(windows))]
    {
        // The portable publisher links the stage to the final name. Only
        // unlink its private name after checking the ID one last time.
        #[cfg(unix)]
        if links == 2 {
            use std::os::unix::fs::MetadataExt;
            if file.metadata()?.nlink() != 2 {
                return Ok(false);
            }
        }
        let first = Origin::capture(&file)?;
        if !file.metadata()?.is_file()
            || !verify(&file)?
            || !path.symlink_metadata()?.is_file()
            || first != Origin::capture(&File::open(path)?)?
        {
            return Ok(false);
        }
        std::fs::remove_file(path)?;
    }
    Ok(true)
}

/// Check the whole installed package under a single set of held file handles.
/// No disposition takes effect before the final member and the package
/// contents have been checked. The OS does not provide a group transaction.
pub(crate) fn remove_verified_group(
    paths: &[std::path::PathBuf],
    verify: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let busy = crate::t("Файл занят или защищён от записи. Останови обработку и повтори удаление.");
    let changed = crate::t("Состав модели изменился. Проверь файлы комплекта.");
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let file = open_locked(path).map_err(|_| busy)?;
        let meta = file.metadata().map_err(|_| busy)?;
        if meta.permissions().readonly() {
            return Err(busy.into());
        }
        #[cfg(windows)]
        if !plain(&file, 1).map_err(|_| busy)? {
            return Err(changed.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err(changed.into());
            }
        }
        let stamp = super::OwnedMedia::from_handle(&file, path.to_str().ok_or(changed)?.into())
            .map_err(|_| changed)?;
        files.push((file, stamp));
    }
    verify()?;
    // The verifier reads by name. Check all names before the first deletion.
    if files
        .iter()
        .any(|(_, stamp)| !stamp.still_owned().unwrap_or(false))
    {
        return Err(changed.into());
    }
    #[cfg(windows)]
    for (i, (file, _)) in files.iter().enumerate() {
        if mark(file, true).is_err() {
            // Best effort only. Keep all handles alive until we have tried
            // to undo pending dispositions in case a drive rejects a member.
            for (prev, _) in files[..i].iter().rev() {
                let _ = mark(prev, false);
            }
            return Err(crate::t("Не удалось удалить комплект полностью. Проверь файлы модели.").into());
        }
    }
    #[cfg(not(windows))]
    for (_, stamp) in files {
        if !stamp.remove_owned().map_err(|_| busy)? {
            return Err(changed.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::store::{OwnedMedia, PendingFile};
    use std::{fs, io::Write};

    #[test]
    fn replacement_survives_even_when_size_and_time_match() {
        let dir = crate::live::SessionDir::new("remove-stale-proof").unwrap();
        let path = dir.0.join("video.mp4");
        let archive = dir.0.join("previous.mp4");
        fs::write(&path, b"clip").unwrap();
        let owner = OwnedMedia::inspect(&path).unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();
        fs::rename(&path, &archive).unwrap();
        fs::write(&path, b"mine").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
        assert!(!owner.remove_owned().unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"mine");
        assert_eq!(fs::read(&archive).unwrap(), b"clip");
    }

    #[test]
    fn staged_drop_accepts_encoder_writes_and_spares_replacement() {
        let dir = crate::live::SessionDir::new("remove-stage-id").unwrap();
        let path = dir.0.join("video.mp4");
        let (stage, mut writer) = PendingFile::create(&path, "mp4").unwrap();
        writer.write_all(b"encoded").unwrap();
        drop(writer);
        let staged = stage.path().to_owned();
        drop(stage);
        assert!(!staged.exists());

        let (stage, writer) = PendingFile::create(&path, "mp4").unwrap();
        drop(writer);
        let staged = stage.path().to_owned();
        fs::rename(&staged, &path).unwrap();
        fs::write(&staged, b"new file").unwrap();
        drop(stage);
        assert_eq!(fs::read(&staged).unwrap(), b"new file");
        assert!(path.exists());
        drop(PendingFile(staged.clone(), None));
        assert_eq!(fs::read(&staged).unwrap(), b"new file");
    }

    #[cfg(windows)]
    #[test]
    fn proof_holds_the_object_during_validation_and_protects_linked_files() {
        use crate::store::{read_user_json, remove_document, remove_matching};
        let dir = crate::live::SessionDir::new("remove-liveness").unwrap();
        let path = dir.0.join("draft.json");
        let other = dir.0.join("copy.json");
        fs::write(&path, b"23").unwrap();
        assert_eq!(read_user_json::<u32>(&path), Some(23));
        let media = OwnedMedia::inspect(&path).unwrap();
        fs::hard_link(&path, &other).unwrap();
        assert!(!media.remove_owned().unwrap());
        assert!(!remove_matching(&path, |_| true).unwrap());
        assert!(remove_document(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"23");
        assert_eq!(fs::read(&other).unwrap(), b"23");
        fs::remove_file(&other).unwrap();
        assert!(!remove_matching(&path, |_| false).unwrap());
        assert!(
            remove_matching(&path, |p| {
                assert!(fs::rename(p, &other).is_err());
                assert!(fs::File::options().write(true).open(p).is_err());
                fs::read(p).as_deref().is_ok_and(|s| s == b"23")
            })
            .unwrap()
        );
        assert!(!path.exists() && !other.exists());
        remove_document(&path).unwrap();
    }

    #[test]
    fn migration_keeps_both_paths_until_the_new_name_is_verified() {
        let dir = crate::live::SessionDir::new("remove-stale-migration").unwrap();
        let path = dir.0.join("old.mp4");
        let target = dir.0.join("new.mp4");
        let backup = dir.0.join("replaced.mp4");
        fs::write(&path, b"mine").unwrap();
        fs::hard_link(&path, &target).unwrap();
        let old = OwnedMedia::inspect(&path).unwrap();
        let new = OwnedMedia::inspect(&target).unwrap();
        assert!(!super::retire_link(&old, &old).unwrap());
        fs::rename(&target, &backup).unwrap();
        fs::write(&target, b"mine").unwrap();
        assert!(!super::retire_link(&old, &new).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"mine");
        assert_eq!(fs::read(&target).unwrap(), b"mine");
        let other = OwnedMedia::inspect(&backup).unwrap();
        assert!(super::retire_link(&old, &other).unwrap());
        assert!(!path.exists());
        assert_eq!(fs::read(&target).unwrap(), b"mine");
        assert_eq!(fs::read(&backup).unwrap(), b"mine");
    }

    #[cfg(windows)]
    #[test]
    fn last_busy_package_file_leaves_all_earlier_members_intact() {
        use super::remove_verified_group;
        let dir = crate::live::SessionDir::new("remove-locked-package").unwrap();
        let paths: Vec<_> = (0..66).map(|i| dir.0.join(format!("member-{i}"))).collect();
        for path in &paths {
            fs::write(path, b"verified").unwrap();
        }
        let writer = fs::File::options()
            .write(true)
            .open(paths.last().unwrap())
            .unwrap();
        assert!(remove_verified_group(&paths, || panic!("a lock was missed")).is_err());
        assert!(paths.iter().all(|p| fs::read(p).unwrap() == b"verified"));
        drop(writer);
        assert!(remove_verified_group(&paths, || Err("failed digest".into())).is_err());
        assert!(paths.iter().all(|p| fs::read(p).unwrap() == b"verified"));
        remove_verified_group(&paths, || {
            for path in &paths {
                assert!(fs::File::options().write(true).open(path).is_err());
                assert_eq!(fs::read(path).unwrap(), b"verified");
            }
            Ok(())
        })
        .unwrap();
        assert!(paths.iter().all(|p| !p.exists()));
    }

    #[cfg(windows)]
    #[test]
    fn busy_writer_blocks_deletion_until_retry() {
        let dir = crate::live::SessionDir::new("remove-busy-writer").unwrap();
        let path = dir.0.join("asset.mov");
        fs::write(&path, b"movie").unwrap();
        let owner = OwnedMedia::inspect(&path).unwrap();
        // Writer permits deletion on its side. We must still not unlink a
        // live target while its contents can change behind the version proof.
        let writer = fs::File::options().write(true).open(&path).unwrap();
        assert!(owner.remove_owned().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"movie");
        drop(writer);
        assert!(owner.remove_owned().unwrap());
        assert!(!path.exists());
    }
}
