//! Make saving a document conditional on the file that the app actually
//! opened. A removable profile may reappear under the same name, and a
//! sync client can replace a JSON file without taking the profile lock.
use super::{Path, PathBuf, PendingFile, io, media_identity, move_file, replace_file, sync_parent};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Version {
    id: (u64, u64),
    size: u64,
    modified: SystemTime,
}
type Current = Option<Version>;
type Document = Arc<Mutex<Current>>;

// User documents are few and long-lived. Derived caches and the many
// short-lived queue files do not register here.
static DOCUMENTS: LazyLock<Mutex<HashMap<PathBuf, Document>>> = LazyLock::new(Default::default);
static PROFILE: OnceLock<(PathBuf, (u64, u64))> = OnceLock::new();

pub(super) fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::ResourceBusy,
        crate::t("Файл или папка изменены другой программой. Копия на диске сохранена без изменений."),
    )
}

pub(crate) fn folder_id(path: &Path) -> io::Result<(u64, u64)> {
    let mut opts = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS allows a regular directory handle.
        opts.custom_flags(0x0200_0000).access_mode(0x80);
    }
    #[cfg(not(windows))]
    opts.read(true);
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_dir() {
        return Err(changed());
    }
    media_identity(&file, &meta)
}

pub(super) fn bind_profile(dir: &Path) -> io::Result<()> {
    let token = (dir.to_owned(), folder_id(dir)?);
    if PROFILE.get_or_init(|| token.clone()) != &token {
        return Err(changed());
    }
    Ok(())
}

pub(super) fn check_profile(target: &Path) -> io::Result<()> {
    if let Some((dir, before)) = PROFILE.get()
        && target.starts_with(dir)
        && folder_id(dir)? != *before
    {
        return Err(changed());
    }
    Ok(())
}

fn inspect(file: &File) -> io::Result<Version> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(changed());
    }
    Ok(Version {
        id: media_identity(file, &meta)?,
        size: meta.len(),
        modified: meta.modified()?,
    })
}

fn open(path: &Path) -> io::Result<Option<File>> {
    match path.symlink_metadata() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
        Ok(meta) if !meta.is_file() || meta.is_symlink() => Err(changed()),
        Ok(_) => File::open(path).map(Some),
    }
}

fn current(path: &Path) -> io::Result<Current> {
    open(path)?.as_ref().map(inspect).transpose()
}

fn watch(path: &Path, version: Current) -> Document {
    DOCUMENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(path.to_owned())
        .or_insert_with(|| Arc::new(Mutex::new(version)))
        .clone()
}

pub(super) fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    read_inner(path, None, false)
}

/// A deliberate reload of the OBS panel takes ownership of this observed
/// version only. Even a damaged envelope can subsequently be reset by the
/// user, but a file changed after the reload is never unlinked.
pub(crate) fn read_connection(path: &Path) -> io::Result<Option<Vec<u8>>> {
    read_inner(path, Some(65_536), true)
}
pub(crate) fn observed_connection(path: &Path) -> io::Result<Option<Vec<u8>>> {
    read_inner(path, Some(65_536), false)
}
fn read_inner(path: &Path, reload_limit: Option<u64>, reload: bool) -> io::Result<Option<Vec<u8>>> {
    read_with(path, reload, |file| {
        let mut bytes = Vec::new();
        if let Some(max) = reload_limit {
            if file.metadata()?.len() > max {
                return Err(io::ErrorKind::InvalidData.into());
            }
            file.take(max + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > max {
                return Err(io::ErrorKind::InvalidData.into());
            }
        } else {
            file.read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    })
}

/// Stream larger documents without first allocating a buffer for the whole
/// file. The same identity checks surround both streaming and ordinary reads.
pub(super) fn read_with<T>(
    path: &Path,
    reload: bool,
    read: impl FnOnce(&mut File) -> io::Result<T>,
) -> io::Result<Option<T>> {
    check_profile(path)?;
    let mut file = open(path)?;
    let before = file.as_ref().map(inspect).transpose()?;
    let doc = watch(path, before);
    let mut expected = doc.lock().unwrap_or_else(|e| e.into_inner());
    if reload {
        if current(path)? != before {
            return Err(changed());
        }
        *expected = before;
    }
    if *expected != before {
        return Err(changed());
    }
    let Some(file) = file.as_mut() else {
        return Ok(None);
    };
    let value = read(file)?;
    if Some(inspect(file)?) != before || current(path)? != before {
        return Err(changed());
    }
    Ok(Some(value))
}

// Existing drafts were registered when the editor opened them. A draft
// that appeared after that scan cannot safely be overwritten or removed.
pub(crate) fn expect_draft(path: &Path) {
    watch(path, None);
}

pub(crate) fn verify_document(path: &Path) -> io::Result<()> {
    check_profile(path)?;
    let tracked = DOCUMENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(path)
        .cloned();
    if let Some(doc) = tracked {
        let version = doc.lock().unwrap_or_else(|e| e.into_inner());
        if current(path)? != *version {
            return Err(changed());
        }
    }
    Ok(())
}

/// Destructive media cleanup requires a complete, current list of references.
/// Loading a new or replaced draft here would silently adopt an unseen project.
pub(crate) fn verify_project_files(root: &Path) -> io::Result<()> {
    for name in ["history.json","presets.json","clips.json","config.json","cinema.json"] {
        verify_document(&root.join(name))?;
    }
    let dir = root.join("drafts");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|v| !v.eq_ignore_ascii_case("json")) { continue; }
        if !DOCUMENTS.lock().unwrap_or_else(|e|e.into_inner()).contains_key(&path) {
            return Err(changed());
        }
        verify_document(&path)?;
    }
    Ok(())
}

#[test]
fn deletion_gate_rejects_unseen_replaced_or_busy_project_references() {
    let tmp=crate::live::SessionDir::new("reference-gate").unwrap();
    let dir=tmp.0.join("drafts");
    std::fs::create_dir(&dir).unwrap();
    let path=dir.join("other.json");
    std::fs::write(&path,br#"{"clip":"a.mp4"}"#).unwrap();
    assert!(verify_project_files(&tmp.0).is_err());
    read(&path).unwrap().unwrap();
    verify_project_files(&tmp.0).unwrap();
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        let _held=File::options().read(true).share_mode(0).open(&path).unwrap();
        assert!(verify_project_files(&tmp.0).is_err());
    }
    verify_project_files(&tmp.0).unwrap();
    std::fs::rename(&path,dir.join("backup.old")).unwrap();
    std::fs::write(&path,br#"{"clip":"b.mp4"}"#).unwrap();
    assert!(verify_project_files(&tmp.0).is_err());
}

pub(crate) fn remove_document(path: &Path) -> io::Result<()> {
    check_profile(path)?;
    let doc = watch(path, None);
    let mut before = doc.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = current(path)? {
        if Some(found) != *before {
            return Err(changed());
        }
        if !super::unlink::checked(path, |file| Ok(inspect(file)? == found))? {
            return Err(changed());
        }
    }
    *before = None;
    sync_parent(path)
}

/// One-shot cleanup of a known file. Never adopt a later version in an
/// existing document watcher. An untracked item only lives for this call.
pub(crate) fn remove_matching(path: &Path, verify: impl FnOnce(&Path) -> bool) -> io::Result<bool> {
    check_profile(path)?;
    let tracked = DOCUMENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(path)
        .cloned();
    let mut watch = tracked
        .as_ref()
        .map(|d| d.lock().unwrap_or_else(|e| e.into_inner()));
    let Some(found) = current(path)? else {
        return Ok(false);
    };
    if watch.as_deref().is_some_and(|seen| *seen != Some(found)) {
        return Err(changed());
    }
    let removed = super::unlink::checked(path, |file| {
        if inspect(file)? != found {
            return Err(changed());
        }
        if !verify(path) {
            return Ok(false);
        }
        check_profile(path)?;
        if current(path)? != Some(found) || inspect(file)? != found {
            return Err(changed());
        }
        Ok(true)
    })?;
    if !removed {
        return Ok(false);
    }
    if let Some(before) = watch.as_deref_mut() {
        *before = None;
    }
    sync_parent(path)?;
    Ok(true)
}

pub(super) struct Target {
    path: PathBuf,
    doc: Document,
    before: Current,
}

impl Target {
    pub(super) fn begin(path: &Path) -> io::Result<Self> {
        check_profile(path)?;
        let known = DOCUMENTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .cloned();
        let doc = match known {
            Some(doc) => doc,
            None => Arc::new(Mutex::new(current(path)?)),
        };
        let before = *doc.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Self {
            path: path.to_owned(),
            doc,
            before,
        })
    }
    pub(super) fn commit_new(self, temp: &PendingFile) -> io::Result<()> {
        if self.before.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.commit(temp)
    }

    pub(super) fn commit(self, temp: &PendingFile) -> io::Result<()> {
        let path = &self.path;
        let mut known = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        check_profile(path)?;
        if *known != self.before || current(path)? != self.before {
            return Err(changed());
        }
        let staged = inspect(&File::open(temp.path())?)?;
        // Never use replace semantics if the original did not exist.
        if self.before.is_none() {
            #[cfg(windows)]
            move_file(temp.path(), path)?;
            #[cfg(not(windows))]
            std::fs::hard_link(temp.path(), path)?;
        } else {
            replace_file(temp.path(), path)?;
        }
        *known = Some(staged);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{read_user_json, write_json};
    #[test]
    fn bounded_connection_ignores_external_replacement_until_explicit_reload() {
        let root = crate::live::SessionDir::new("connection-replaced").unwrap();
        let path = root.0.join("obs-connection.dat");
        assert!(read_connection(&path).unwrap().is_none());
        std::fs::write(&path, b"other").unwrap();
        assert!(observed_connection(&path).is_err());
        assert!(remove_matching(&path, |_| true).is_err());
        assert!(remove_document(&path).is_err());
        assert!(write_json(&path, &"local").is_err());
        assert_eq!(read_connection(&path).unwrap().unwrap(), b"other");
        std::fs::write(&path, [0u8; 65537]).unwrap();
        assert!(remove_document(&path).is_err());
        assert_eq!(
            read_connection(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        remove_document(&path).unwrap();
        assert!(!path.exists());
    }
    #[test]
    fn unrelated_replacement_survives_write_retry_and_draft_deletion() {
        let directory = crate::live::SessionDir::new("document-replaced").unwrap();
        let path = directory.0.join("draft.json");
        expect_draft(&path);
        write_json(&path, &"local").unwrap();
        write_json(&path, &"edit").unwrap();
        assert_eq!(read_user_json::<String>(&path).as_deref(), Some("edit"));
        let other = directory.0.join("other");
        std::fs::write(&other, b"\"next\"").unwrap();
        replace_file(&other, &path).unwrap();
        for _ in 0..2 {
            assert!(write_json(&path, &"edit").is_err());
            assert!(remove_document(&path).is_err());
        }
        assert_eq!(std::fs::read(path).unwrap(), b"\"next\"");
    }
    #[test]
    fn never_overwrites_appeared_or_removed_catalog() {
        let directory = crate::live::SessionDir::new("document-new").unwrap();
        let path = directory.0.join("clips.json");
        assert!(read_user_json::<Vec<String>>(&path).is_none());
        std::fs::write(&path, "[\"external\"]").unwrap();
        assert!(write_json(&path, &vec!["internal"]).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\"external\"]");
        std::fs::remove_file(&path).unwrap();
        write_json(&path, &vec!["internal"]).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(write_json(&path, &vec!["next"]).is_err());
        assert!(!path.exists());
    }
    #[test]
    fn cleanup_can_create_a_new_draft_after_a_deliberate_removal() {
        let directory = crate::live::SessionDir::new("document-reuse").unwrap();
        let path = directory.0.join("draft.json");
        expect_draft(&path);
        write_json(&path, &"draft A").unwrap();
        remove_document(&path).unwrap();
        assert!(!path.exists());
        write_json(&path, &"draft B").unwrap();
        assert_eq!(read_user_json::<String>(&path).as_deref(), Some("draft B"));
    }
}
