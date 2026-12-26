//! The encoder writes beside the final movie so publication stays atomic.
//! The queue owns a small proof, not a directory or a wildcard. Never adopt
//! staging files just because their name, size or output folder looks right.
use super::{Record, render, store};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Copy)]
pub(crate) struct Attempt<'a> {
    pub folder: &'a Path,
    pub publication: &'a str,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Proof {
    publication: String,
    name: String,
    identity: (u64, u64),
    created: (u64, u32),
    directory: (u64, u64),
}

fn identifier(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn regular(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x0400 != 0 {
            return false;
        }
    }
    metadata.file_type().is_file()
}

fn fingerprint(handle: &File) -> io::Result<((u64, u64), (u64, u32))> {
    let meta = handle.metadata()?;
    if !regular(&meta) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let id = store::media_identity(handle, &meta)?;
    #[cfg(windows)]
    let time = meta.created()?;
    #[cfg(not(windows))]
    let time = meta.created().unwrap_or(UNIX_EPOCH);
    let elapsed = time
        .duration_since(UNIX_EPOCH)
        .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok((id, (elapsed.as_secs(), elapsed.subsec_nanos())))
}

impl Attempt<'_> {
    fn receipt(self) -> Option<PathBuf> {
        identifier(self.publication).then(|| {
            self.folder
                .join(format!("pending-{}.json", self.publication))
        })
    }

    /// The empty file is still open. Commit its stable identity before
    /// ffmpeg can write a single frame, without persisting an arbitrary path.
    pub(crate) fn track(self, pending: &store::PendingFile, handle: &File) -> io::Result<()> {
        let receipt = self.receipt().ok_or(io::ErrorKind::InvalidInput)?;
        let path = pending.path();
        let directory = store::folder_id(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        let (identity, created) = fingerprint(handle)?;
        let proof = Proof {
            publication: self.publication.into(),
            identity,
            created,
            directory,
            name: path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or(io::ErrorKind::InvalidInput)?
                .into(),
        };
        let (ticket, mut f) = store::PendingFile::create(&receipt, "tmp")?;
        f.write_all(&serde_json::to_vec(&proof).map_err(io::Error::other)?)?;
        drop(f);
        ticket.publish_new(&receipt)
    }

    fn lookup(self, out: &Path) -> Option<(PathBuf, PathBuf, Proof)> {
        let receipt = self.receipt()?;
        let meta = receipt.symlink_metadata().ok()?;
        if !regular(&meta) || meta.len() > 1024 {
            return None;
        }
        let proof: Proof = serde_json::from_slice(&std::fs::read(&receipt).ok()?).ok()?;
        let ext = out.extension()?.to_str()?;
        if !matches!(ext, "mp4" | "mov" | "mkv") || proof.publication != self.publication {
            return None;
        }
        let token = proof
            .name
            .strip_prefix(".fc-")?
            .strip_suffix(&format!(".{ext}"))?;
        if !identifier(token) {
            return None;
        }
        let parent = out.parent()?;
        if store::folder_id(parent).ok()? != proof.directory {
            return None;
        }
        let path = parent.join(&proof.name);
        if store::path_key(&path) == store::path_key(out) {
            return None;
        }
        Some((receipt, path, proof))
    }

    // Return an error only when access failed. A different file is left
    // alone forever, even if it happens to have exactly the requested name.
    pub(super) fn retire(self, out: &Path) -> io::Result<()> {
        let Some((receipt, path, proof)) = self.lookup(out) else {
            return Ok(());
        };
        let removed = match path.symlink_metadata() {
            Ok(meta) if regular(&meta) => remove_if_ours(&path, &proof)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => true,
            Err(err) => return Err(err),
            _ => false,
        };
        if removed {
            let _ = store::remove_matching(&receipt, |p| {
                std::fs::read(p)
                    .ok()
                    .and_then(|v| serde_json::from_slice::<Proof>(&v).ok())
                    .as_ref()
                    == Some(&proof)
            });
        }
        Ok(())
    }
}

fn remove_if_ours(path: &Path, proof: &Proof) -> io::Result<bool> {
    let mut opts = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        };
        // An encoder still holding this file must finish first.
        opts.access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    #[cfg(not(windows))]
    opts.read(true);
    let file = opts.open(path)?;
    if fingerprint(&file)? != (proof.identity, proof.created) {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::{BOOLEAN, HANDLE},
            Storage::FileSystem::{
                FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
            },
        };
        let info = FILE_DISPOSITION_INFO {
            DeleteFile: BOOLEAN(1),
        };
        // SAFETY: this is the same exclusively opened handle whose identity
        // was checked above. A name change cannot redirect the disposition.
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle() as _),
                FileDispositionInfo,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of_val(&info) as u32,
            )
        }
        .map_err(|_| io::Error::last_os_error())?;
    }
    #[cfg(not(windows))]
    {
        if !regular(&path.symlink_metadata()?)
            || fingerprint(&File::open(path)?)? != (proof.identity, proof.created)
        {
            return Ok(false);
        }
        std::fs::remove_file(path)?;
    }
    Ok(true)
}

pub(super) fn recover(root: &Path, row: &Record) -> io::Result<()> {
    let (Some(out), Some(publication), Some(_)) = (&row.output, &row.publication, &row.project)
    else {
        return Ok(());
    };
    let folder = row.folder(root);
    let attempt = Attempt {
        folder: &folder,
        publication,
    };
    if !attempt.receipt().is_some_and(|p| p.is_file()) {
        return Ok(());
    }
    // Only the verified request can authorize its output folder. Do not
    // trust an edited queue index or a moved job folder on its own.
    let Ok((saved, _)) = render::Stored::load(&folder, row) else {
        return Ok(());
    };
    let Ok(destination) =
        store::edit_directory(&saved.request.directory, &saved.request.clip.login)
    else {
        return Ok(());
    };
    if out
        .parent()
        .is_some_and(|dir| store::path_key(dir) == store::path_key(&destination))
        && out.extension().and_then(|s| s.to_str())
            == Some(saved.request.edit.output.format.extension())
    {
        attempt.retire(out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_proven_incomplete_output_is_removed() {
        let dir =
            std::env::temp_dir().join(format!("fc-queue-recovery-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let out = dir.join("result.mp4");
        let control = dir.join(".fc-12356789aabbccdd.mp4");
        std::fs::write(&out, b"published").unwrap();
        std::fs::write(&control, b"unrelated").unwrap();
        let attempt = Attempt {
            folder: &dir,
            publication: "0123456789abcdef",
        };
        let receipt = attempt.receipt().unwrap();
        let (staged, mut handle) = store::PendingFile::create(&out, "mp4").unwrap();
        attempt.track(&staged, &handle).unwrap();
        // Encoding changes both the length and modification time.
        handle.write_all(b"partial output").unwrap();
        let path = staged.path().to_path_buf();
        #[cfg(windows)]
        {
            assert!(attempt.retire(&out).is_err());
            assert!(
                receipt.is_file() && path.is_file(),
                "never touch a live writer"
            );
        }
        drop(handle);
        attempt.retire(&out.with_extension("mov")).unwrap();
        assert!(path.is_file() && receipt.is_file());
        let moved = dir.join("old.mp4");
        std::fs::rename(&path, &moved).unwrap();
        std::fs::write(&path, b"partial output").unwrap();
        attempt.retire(&out).unwrap();
        assert!(path.is_file() && moved.is_file() && receipt.is_file());
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&moved, &path).unwrap();
        attempt.retire(&out).unwrap();
        assert!(!path.exists() && !receipt.exists());
        drop(staged);
        assert_eq!(std::fs::read(&out).unwrap(), b"published");
        assert_eq!(std::fs::read(&control).unwrap(), b"unrelated");
        std::fs::remove_file(out).unwrap();
        std::fs::remove_file(control).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn scope_cannot_be_a_path_or_an_unrelated_publication() {
        for value in [
            "../other",
            "C:\\temp\\sample",
            "ABCD123456789012",
            "0123",
            "",
            "abcdefghijklmno0",
        ] {
            assert!(
                Attempt {
                    folder: Path::new("."),
                    publication: value
                }
                .receipt()
                .is_none()
            );
        }
    }
}
