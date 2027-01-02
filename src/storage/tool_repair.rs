//! Replace only FastClipper's flat, pinned VIDEO/LINKS distributions.
//! Download and verification run while the old package stays in service.
use super::{R, checked};
use crate::review::install::{LINKS, VIDEO};
use checked::{Identity, Stamp};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn occupied() -> String {
    crate::t("Папка компонентов уже занята. Проверь файлы.").into()
}

#[derive(PartialEq, Eq)]
struct Inventory {
    root: Identity,
    marker: Stamp,
    runtime: Option<Identity>,
    members: BTreeMap<String, Stamp>,
}

pub(crate) struct Target {
    dst: PathBuf,
    marker: &'static str,
    name: String,
    allowed: BTreeMap<&'static str, u64>,
    previous: Option<Inventory>,
    parent: Identity,
    // Keep the verified directory from being renamed during a Windows install.
    _lock: fs::File,
}

impl Target {
    pub(crate) fn prepare(
        tools: &Path,
        name: &str,
        marker: &'static str,
        pins: impl Iterator<Item = (&'static str, &'static str, u64)>,
    ) -> R<Self> {
        let parent = tools.join("verified");
        if !matches!(name, VIDEO | LINKS) || !checked::local(&parent) {
            return Err(occupied());
        }
        let allowed = pins
            .map(|(p, _, len)| p.strip_prefix("runtime/").map(|file| (file, len)))
            .collect::<Option<BTreeMap<_, _>>>()
            .filter(|files| !files.is_empty())
            .ok_or_else(occupied)?;
        // Check the whole route before creating a child beneath any existing
        // directory. create_dir_all alone would follow a junction.
        for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if checked::absent(dir) {
                fs::create_dir(dir).map_err(|e| crate::store::disk_hint(&e))?;
            }
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir() && checked::safe_kind(&m)) {
                return Err(occupied());
            }
        }
        let id = checked::directory(&parent).map_err(|_| occupied())?;
        let mut target = Self {
            dst: parent.join(name),
            marker,
            name: name.into(),
            allowed,
            previous: None,
            parent: id,
            _lock: checked::locked_directory(&parent, id)?,
        };
        if !checked::absent(&target.dst) {
            target.previous = Some(target.inventory(&target.dst)?);
        }
        Ok(target)
    }

    fn inventory(&self, dir: &Path) -> R<Inventory> {
        let root = checked::directory(dir).map_err(|_| occupied())?;
        let (receipt, marker) = checked::bytes(&dir.join(self.marker), self.name.len() as u64)
            .map_err(|_| occupied())?;
        if receipt != self.name.as_bytes() {
            return Err(occupied());
        }
        let mut runtime = None;
        let mut members = BTreeMap::new();
        for item in fs::read_dir(dir).map_err(|_| occupied())? {
            let item = item.map_err(|_| occupied())?;
            if item.file_name() == self.marker {
                continue;
            }
            if item.file_name() != "runtime" {
                return Err(occupied());
            }
            runtime = Some(checked::directory(&item.path()).map_err(|_| occupied())?);
            for entry in fs::read_dir(item.path()).map_err(|_| occupied())? {
                let entry = entry.map_err(|_| occupied())?;
                let file = entry.file_name().into_string().map_err(|_| occupied())?;
                let limit = self.allowed.get(file.as_str()).ok_or_else(occupied)?;
                // checked::read also rejects hard links and reparse points.
                let (_, stamp) = checked::read(&entry.path()).map_err(|_| occupied())?;
                if stamp.size > *limit {
                    return Err(occupied());
                }
                members.insert(file, stamp);
            }
        }
        Ok(Inventory { root, marker, runtime, members })
    }

    pub(crate) fn publish(
        self,
        stage: &Path,
        stop: &AtomicBool,
        verify: impl FnOnce() -> R<()>,
    ) -> R<Option<PathBuf>> {
        self.publish_with(stage, stop, verify, |src, dst| fs::rename(src, dst))
    }

    fn publish_with(
        self,
        stage: &Path,
        stop: &AtomicBool,
        verify: impl FnOnce() -> R<()>,
        commit: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> R<Option<PathBuf>> {
        let parent = self.dst.parent().unwrap();
        let same_parent = || checked::directory(parent).ok() == Some(self.parent);
        if stage.parent() != Some(parent) || stage == self.dst || !same_parent() {
            return Err(occupied());
        }
        let fresh = self.inventory(stage)?;
        if self.allowed.iter().any(|(file, size)| {
            fresh.members.get(*file).is_none_or(|stamp| stamp.size != *size)
        }) {
            return Err(occupied());
        }
        verify()?;
        checked::check(stop)?;
        if !same_parent() || self.inventory(stage)? != fresh {
            return Err(occupied());
        }
        let Some(old) = &self.previous else {
            if !checked::absent(&self.dst) {
                return Err(occupied());
            }
            commit(stage, &self.dst).map_err(|e| crate::store::disk_hint(&e))?;
            return Ok(None);
        };
        let backup = parent.join(format!(".fc-backup-{}-{:032x}", self.name, rand::random::<u128>()));
        if !checked::absent(&backup) || &self.inventory(&self.dst)? != old {
            return Err(occupied());
        }
        checked::check(stop)?;
        fs::rename(&self.dst, &backup).map_err(|e| crate::store::disk_hint(&e))?;
        // Windows cannot exchange two populated directories in one rename.
        // Keep both moves on one volume and put the original back on failure.
        let saved = || same_parent() && self.inventory(&backup).as_ref().ok() == Some(old);
        let result = (|| {
            if !saved() || !checked::absent(&self.dst) || self.inventory(stage)? != fresh {
                return Err(occupied());
            }
            checked::check(stop)?;
            commit(stage, &self.dst).map_err(|e| crate::store::disk_hint(&e))
        })();
        if let Err(reason) = result {
            if saved() && checked::absent(&self.dst) && fs::rename(&backup, &self.dst).is_ok() {
                return Err(reason);
            }
            return Err(crate::tf!("Не удалось вернуть прежний комплект. Резервная копия в {}", backup.display()));
        }
        Ok(Some(backup))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    const MARKER: &str = ".fastclipper-package";
    const MEMBERS: [&str; 4] = [
        "runtime/ffmpeg.exe", "runtime/ffprobe.exe", "runtime/ffplay.exe", "runtime/LICENSE",
    ];

    fn members(name: &str) -> &'static [&'static str] {
        if name == VIDEO { &MEMBERS } else { &["runtime/yt-dlp.exe"] }
    }

    fn target(tools: &Path, name: &str) -> R<Target> {
        Target::prepare(tools, name, MARKER, members(name).iter().map(|&file| (file, "", 3)))
    }

    fn fixture(tools: &Path, name: &str) -> (PathBuf, PathBuf) {
        let parent = tools.join("verified");
        let old = parent.join(name);
        let stage = parent.join(".fc-model-test");
        for dir in [&old, &stage] {
            fs::create_dir_all(dir.join("runtime")).unwrap();
            fs::write(dir.join(MARKER), name).unwrap();
        }
        for &file in members(name) {
            fs::write(stage.join(file), b"abc").unwrap();
        }
        fs::write(old.join(members(name)[0]), b"a").unwrap();
        (old, stage)
    }

    #[test]
    fn repaired_video_and_links_keep_an_exact_backup_of_the_partial_package() {
        for name in [VIDEO, LINKS] {
            let tmp = crate::export_queue::testkit::temporary();
            let (dst, stage) = fixture(&tmp.0, name);
            let first = members(name)[0];
            let backup = target(&tmp.0, name).unwrap().publish(&stage, &AtomicBool::new(false), || {
                assert_eq!(fs::read(dst.join(first)).unwrap(), b"a");
                Ok(())
            }).unwrap().unwrap();
            assert_eq!(backup.parent(), dst.parent());
            assert_eq!(fs::read(backup.join(first)).unwrap(), b"a");
            assert_eq!(fs::read(backup.join(MARKER)).unwrap(), name.as_bytes());
            assert!(!stage.exists());
            for &file in members(name) {
                assert_eq!(fs::read(dst.join(file)).unwrap(), b"abc");
            }
        }
    }

    #[test]
    fn interrupted_or_failed_verification_never_moves_the_old_video_package() {
        let tmp = crate::export_queue::testkit::temporary();
        let (dst, stage) = fixture(&tmp.0, VIDEO);
        let stop = AtomicBool::new(false);
        for fail in [true, false] {
            let result = target(&tmp.0, VIDEO).unwrap().publish(&stage, &stop, || {
                if fail { return Err("invalid digest".into()); }
                stop.store(true, Ordering::Release);
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(fs::read(dst.join(MEMBERS[0])).unwrap(), b"a");
            assert_eq!(fs::read_dir(dst.parent().unwrap()).unwrap().count(), 2);
        }
    }

    #[test]
    fn repair_refuses_unmarked_unknown_changed_and_linked_files() {
        let tmp = crate::export_queue::testkit::temporary();
        let (dst, stage) = fixture(&tmp.0, VIDEO);
        let make = || target(&tmp.0, VIDEO);
        fs::write(dst.join(MARKER), b"other").unwrap();
        assert!(make().is_err());
        fs::write(dst.join(MARKER), VIDEO).unwrap();
        let original = make().unwrap();
        fs::write(dst.join("runtime/notes.txt"), b"keep").unwrap();
        assert!(make().is_err());
        assert!(original.publish(&stage, &AtomicBool::new(false), || Ok(())).is_err());
        assert_eq!(fs::read(dst.join("runtime/notes.txt")).unwrap(), b"keep");
        fs::remove_file(dst.join("runtime/notes.txt")).unwrap();
        let other = tmp.0.join("other");
        fs::write(&other, b"abc").unwrap();
        fs::hard_link(&other, dst.join(MEMBERS[1])).unwrap();
        assert!(make().is_err());
        assert_eq!(fs::read(other).unwrap(), b"abc");
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn repair_does_not_follow_a_redirected_tools_directory() {
        let tmp = crate::export_queue::testkit::temporary();
        let real = tmp.0.join("real");
        let tools = tmp.0.join("tools");
        fs::create_dir(&real).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &tools).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_dir(&real, &tools) {
            if e.raw_os_error() == Some(1314) { return; } // Developer Mode not enabled.
            panic!("{e}");
        }
        assert!(target(&tools, VIDEO).is_err());
        assert!(!real.join("verified").exists());
    }

    #[test]
    fn failed_repair_rolls_back_without_overwriting_an_intervening_directory() {
        for conflict in [false, true] {
            let tmp = crate::export_queue::testkit::temporary();
            let (dst, stage) = fixture(&tmp.0, LINKS);
            let error = target(&tmp.0, LINKS).unwrap().publish_with(
                &stage, &AtomicBool::new(false), || Ok(()), |_, dest| {
                    assert!(!dest.exists());
                    if conflict {
                        fs::create_dir(dest)?;
                        fs::write(dest.join("keep.txt"), b"keep")?;
                    }
                    Err(io::ErrorKind::PermissionDenied.into())
                },
            ).unwrap_err();
            let saved = if conflict {
                assert_eq!(fs::read(dst.join("keep.txt")).unwrap(), b"keep");
                let backup = fs::read_dir(dst.parent().unwrap()).unwrap().flatten()
                    .find(|f| f.file_name().to_string_lossy().starts_with(".fc-backup-"))
                    .unwrap().path();
                assert!(error.contains(&backup.display().to_string()));
                backup
            } else {
                dst
            };
            assert_eq!(fs::read(saved.join(members(LINKS)[0])).unwrap(), b"a");
        }
    }
}
