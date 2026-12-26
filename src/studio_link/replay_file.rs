//! A replay path comes from another process. Keep a readable handle for the
//! import and reject network shares, redirected directories and stale events.
use std::{
    fs::{File, OpenOptions},
    io::Read,
    path::{Component, Path},
    time::{Duration, Instant, SystemTime},
};
#[cfg(windows)]
fn local_disk(path: &Path) -> bool {
    use std::path::Prefix;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    // Removable, fixed and RAM disks. Reject mapped network drives as well as UNC.
    matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6)
}
#[cfg(not(windows))]
fn local_disk(path: &Path) -> bool {
    !path.to_string_lossy().starts_with("//")
}

fn media_header(ext: &str, signature: [u8; 8]) -> bool {
    match ext {
        "mp4" | "m4v" | "mov" => matches!(
            &signature[4..],
            b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free"
        ),
        "mkv" | "webm" => signature.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "flv" => signature.starts_with(b"FLV"),
        "ts" => signature[0] == 0x47,
        _ => false,
    }
}
pub(super) fn open(path: &Path, request: Instant) -> Option<File> {
    if !path.is_absolute() || !local_disk(path) {
        return None;
    }
    for component in path.components() {
        match component {
            Component::ParentDir => return None,
            Component::Normal(name)
                if name.to_str()?.contains(':') || name.to_str()?.ends_with(['.', ' ']) =>
            {
                return None;
            }
            _ => {}
        }
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "flv" | "ts"
    ) {
        return None;
    }
    // Check ancestors from root down before touching a descendant of a link.
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let m = part.symlink_metadata().ok()?;
        if m.is_symlink() || part == path && !m.is_file() {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Deny replacement or writes until FFmpeg finishes reading this file.
        options.share_mode(1);
    }
    let mut file = options.open(path).ok()?;
    let modified = file.metadata().ok()?.modified().ok()?;
    let start = SystemTime::now().checked_sub(request.elapsed())?;
    if start
        .duration_since(modified)
        .is_ok_and(|age| age > Duration::from_secs(3))
    {
        return None;
    }
    let mut signature = [0u8; 8];
    file.read_exact(&mut signature).ok()?;
    media_header(&ext, signature).then_some(file)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_containers_only() {
        assert!(media_header("mp4", *b"\0\0\0 ftyp"));
        assert!(media_header("mkv", [0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0, 0]));
        assert!(media_header("ts", [0x47, 0, 0, 0, 0, 0, 0, 0]));
        for ext in ["mp4", "mkv", "ts", "flv", "webm", "m4v", "mov"] {
            assert!(!media_header(ext, *b"#EXTM3U\n"));
        }
        assert!(open(Path::new("relative.mp4"), Instant::now()).is_none());
        #[cfg(windows)]
        {
            assert!(!local_disk(Path::new(r"\\example.invalid\test\clip.mkv")));
            assert!(!local_disk(Path::new(
                r"\\?\UNC\example.invalid\test\clip.mkv"
            )));
        }
    }
}
