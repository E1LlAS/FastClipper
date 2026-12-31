//! Unfinished recording tasks can include private links. Store only an
//! authenticated current-user envelope, with a binding separate from logins.
use super::{
    Path, Write,
    credential::{Protector, System},
    document, io,
};

fn binding(path: &Path) -> std::path::PathBuf {
    path.with_file_name("recording-queue-v1")
}
pub(crate) fn load<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let Some(bytes) = document::observed_connection(path)? else {
        return Ok(None);
    };
    let clear = System.unprotect(&binding(path), &bytes)?;
    Ok(Some(serde_json::from_slice(&clear)?))
}
pub(crate) fn save<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if super::NO_SAVE.load(std::sync::atomic::Ordering::Acquire) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let bytes = System.protect(&binding(path), &serde_json::to_vec(value)?)?;
    let (pending, target) = super::stage_document(path, |file| file.write_all(&bytes))?;
    target.commit(&pending)?;
    super::sync_parent(path)
}

#[cfg(all(test, windows))]
#[test]
fn private_recording_list_roundtrips_and_rejects_an_external_replacement() {
    let root = super::tmp_dir().join(format!("queue-test-{:016x}", rand::random::<u64>()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("queue.bin");
    assert!(load::<String>(&path).unwrap().is_none());
    let link = "https://example.invalid/video?token=sample-only";
    save(&path, &link).unwrap();
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.windows(link.len()).any(|w| w == link.as_bytes()));
    assert_eq!(load::<String>(&path).unwrap().as_deref(), Some(link));
    std::fs::write(&path, b"other").unwrap();
    assert!(load::<String>(&path).is_err());
    assert!(save(&path, &link).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"other");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(root).unwrap();
}
