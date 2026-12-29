//! Short-lived render frames are independent of resumable queue fragments.
//! A crashed process leaves its lock file in the profile's temp directory.
use super::{Path, PathBuf, Write, checked, fs, io, store};
use std::io::Read;

const OWNER: &str = ".fc-frames-v1";

pub(crate) struct RenderWork {
    pub(crate) path: PathBuf,
    lease: Option<fs::File>,
}

fn root() -> PathBuf {
    store::tmp_dir().join("frames")
}

impl RenderWork {
    pub(crate) fn new() -> Result<Self, String> {
        Self::create(&root()).map_err(|e| {
            crate::tf!(
                "Не удалось создать временную папку экспорта. {}",
                store::disk_hint(&e)
            )
        })
    }

    fn create(parent: &Path) -> io::Result<Self> {
        fs::create_dir_all(parent)?;
        let path = parent.join(format!("{:032x}", rand::random::<u128>()));
        fs::create_dir(&path)?;
        let marker = path.join(OWNER);
        let acquire = || -> io::Result<fs::File> {
            let identity = checked::directory(&path)?;
            let mut file = fs::File::create_new(&marker)?;
            file.try_lock().map_err(|err| match err {
                fs::TryLockError::WouldBlock => io::Error::from(io::ErrorKind::WouldBlock),
                fs::TryLockError::Error(err) => err,
            })?;
            file.write_all(&serde_json::to_vec(&identity)?)?;
            Ok(file)
        };
        match acquire() {
            Ok(lease) => Ok(Self {
                path,
                lease: Some(lease),
            }),
            Err(error) => {
                let _ = fs::remove_dir(&path);
                Err(error)
            }
        }
    }

    /// Release the expanded frames as soon as the intermediate movie exists.
    /// Drop retries interrupted releases and also owns the smaller intermediate.
    pub(crate) fn release_upscale_frames(&self) {
        for name in ["up_in", "up_out"] {
            let _ = retire_upscale_dir(&self.path.join(name));
        }
    }

    pub(crate) fn recover() {
        let path = root();
        if path.is_dir() {
            // A large interrupted upscale must not block opening the library.
            let _ = std::thread::Builder::new()
                .name("fc-retire-frames".into())
                .spawn(move || sweep(&path));
        }
    }
}

impl Drop for RenderWork {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            drop(lease);
            retire(&self.path);
        }
    }
}

fn sweep(parent: &Path) {
    let Ok(items) = fs::read_dir(parent) else { return };
    for entry in items.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            retire(&entry.path());
        }
    }
}

fn digits(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit())
}

fn is_frame_asset(name: &str) -> bool {
    if matches!(
        name,
        "camera.mkv"
            | "privacy.mkv"
            | "graph.txt"
            | "graph-opencl.txt"
            | "up.mp4"
            | "subs.txt"
            | "sub_empty.png"
    ) {
        return true;
    }
    if let Some(list) = name.strip_suffix(".txt") {
        return ["texts", "pop", "mask"]
            .iter()
            .any(|prefix| list.strip_prefix(prefix).is_some_and(digits));
    }
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    if let Some(frame) = stem.strip_prefix("sub") {
        return digits(frame);
    }
    let Some((group, frame)) = stem.split_once('_') else {
        return false;
    };
    [("txt", None), ("pop", Some("full")), ("mask", Some("empty"))]
        .iter()
        .any(|(prefix, special)| {
            group.strip_prefix(prefix).is_some_and(digits) && (digits(frame) || Some(frame) == *special)
        })
}

// Real-ESRGAN and FFmpeg use %06d.jpg in these two directories. Other
// files, links and nested folders must survive even a crash and a retry.
fn retire_upscale_dir(path: &Path) -> io::Result<()> {
    let id = checked::directory(path)?;
    let dir = checked::locked_directory(path, id).map_err(io::Error::other)?;
    for item in fs::read_dir(path)? {
        let item = item?;
        let meta = item.path().symlink_metadata()?;
        if meta.is_file()
            && checked::safe_kind(&meta)
            && item
                .file_name()
                .to_str()
                .and_then(|s| s.strip_suffix(".jpg"))
                .is_some_and(|s| s.len() >= 6 && digits(s))
        {
            fs::remove_file(item.path())?;
        }
    }
    drop(dir);
    checked::remove_empty(path, id);
    if !checked::absent(path) {
        return Err(io::ErrorKind::DirectoryNotEmpty.into());
    }
    Ok(())
}

fn retire(path: &Path) {
    // A name alone is never proof. Check the original directory identity,
    // a regular lock file and the absence of a live writer, including on restart.
    let marker = path.join(OWNER);
    let Ok((mut file, stamp)) = checked::read(&marker) else {
        return;
    };
    if stamp.size > 256 || file.try_lock().is_err() {
        return;
    }
    let mut saved = Vec::new();
    if Read::by_ref(&mut file).take(257).read_to_end(&mut saved).is_err() {
        return;
    }
    let Ok(id) = serde_json::from_slice::<checked::Identity>(&saved) else {
        return;
    };
    let Ok(dir) = checked::locked_directory(path, id) else {
        return;
    };
    let Ok(files) = fs::read_dir(path) else { return };
    for item in files {
        let Ok(item) = item else { return };
        let child = item.path();
        if child == marker {
            continue;
        }
        let Ok(meta) = child.symlink_metadata() else {
            return;
        };
        if !checked::safe_kind(&meta) {
            return;
        }
        let result = if meta.is_file() && item.file_name().to_str().is_some_and(is_frame_asset) {
            fs::remove_file(child)
        } else if meta.is_dir() && matches!(item.file_name().to_str(), Some("up_in" | "up_out")) {
            retire_upscale_dir(&child)
        } else {
            return;
        };
        if result.is_err() {
            return;
        }
    }
    drop(file);
    if fs::remove_file(&marker).is_ok() {
        drop(dir);
        checked::remove_empty(path, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_names_survive_export_cleanup_changes() {
        for file in [
            "mask1_empty.png",
            "mask0_57.png",
            "sub_empty.png",
            "sub102.png",
            "txt12_15.png",
            "pop1_full.png",
            "pop1_000.png",
            "texts12.txt",
            "pop0.txt",
            "mask0.txt",
            "subs.txt",
        ] {
            assert!(is_frame_asset(file), "{file}");
        }
        for file in [
            "subject.png",
            "mask.png",
            "subtitles.png",
            "pop.txt",
            "texts_local.txt",
            "txt3_.png",
            "txt0_full.png",
            "mask2_full.png",
            "pop_1.png",
            "sub.png",
        ] {
            assert!(!is_frame_asset(file), "{file}");
        }
    }

    #[test]
    fn upscale_cleanup_preserves_unrelated_files() {
        let fixture = crate::live::SessionDir::new("recover-upscale").unwrap();
        let work = RenderWork::create(&fixture.0).unwrap();
        let frames = work.path.join("up_out");
        fs::create_dir(&frames).unwrap();
        let first = frames.join("000001.jpg");
        fs::write(&first, b"frame").unwrap();
        let photo = frames.join("family.jpg");
        fs::write(&photo, b"photo").unwrap();
        work.release_upscale_frames();
        assert!(!first.exists());
        drop(work);
        sweep(&fixture.0);
        assert_eq!(fs::read(photo).unwrap(), b"photo");
    }

    #[test]
    fn unrelated_files_in_a_render_folder_are_preserved() {
        let fixture = crate::live::SessionDir::new("recover-unknown").unwrap();
        let work = RenderWork::create(&fixture.0).unwrap();
        let foreign = work.path.join("user.mp4");
        fs::write(&foreign, b"unrelated").unwrap();
        drop(work);
        sweep(&fixture.0);
        assert_eq!(fs::read(foreign).unwrap(), b"unrelated");
    }

    #[test]
    fn only_reap_abandoned_frames_in_the_original_directory() {
        let fixture = crate::live::SessionDir::new("recover-frames").unwrap();
        let parent = &fixture.0;
        let mut work = RenderWork::create(parent).unwrap();
        let other = parent.join("a".repeat(32));
        fs::create_dir(&other).unwrap();
        let frame = work.path.join("sub0.png");
        fs::write(&frame, b"frame").unwrap();
        let foreign = other.join("sub0.png");
        fs::write(&foreign, b"unrelated").unwrap();
        sweep(parent);
        assert!(frame.is_file() && foreign.is_file());
        // Simulate process death, then a different directory with a copied marker.
        drop(work.lease.take());
        fs::copy(work.path.join(OWNER), other.join(OWNER)).unwrap();
        sweep(parent);
        assert!(!work.path.exists());
        assert_eq!(fs::read(foreign).unwrap(), b"unrelated");
        let normal = RenderWork::create(parent).unwrap();
        let path = normal.path.clone();
        fs::create_dir(path.join("up_in")).unwrap();
        fs::write(path.join("up_in/000001.jpg"), b"frame").unwrap();
        drop(normal);
        assert!(!path.exists());
    }
}
