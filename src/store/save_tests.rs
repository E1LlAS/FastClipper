use super::*;
use std::fs;

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fc_save_{:016x}", rand::random::<u64>()));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn repeated_json_saves_replace_only_their_destination() {
    let dir = temp();
    let stale = dir.join("config.json.tmp");
    fs::write(&stale, b"unrelated").unwrap();
    for name in ["config.json", "clips.json"] {
        let path = dir.join(name);
        for n in 1..=3 {
            let expected = serde_json::json!({"version": n, "name": "Проверка"});
            write_json(&path, &expected).unwrap();
            assert_eq!(read_json::<serde_json::Value>(&path).unwrap(), expected);
        }
    }
    assert_eq!(fs::read(&stale).unwrap(), b"unrelated");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(windows)]
#[test]
fn locked_settings_survive_failed_save() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = temp();
    let path = dir.join("config.json");
    write_json(&path, &1u32).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let err = write_json(&path, &2u32).unwrap_err();
    assert!(!disk_hint(&err).contains("config.json"));
    drop(lock);
    assert_eq!(read_json::<u32>(&path).unwrap(), 1);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    write_json(&path, &3u32).unwrap();
    assert_eq!(read_json::<u32>(&path).unwrap(), 3);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn export_skips_existing_files_and_reserved_windows_names() {
    assert_eq!(safe_name("CON.txt"), "_CON.txt");
    assert_eq!(safe_name("lpt³.mp4"), "_lpt³.mp4");
    assert_eq!(safe_name("NUL"), "NUL_");
    assert_eq!(safe_name(".."), "_");
    let dir = temp();
    let stem = "🎬 Ролик".repeat(75);
    let next = || new_edit_path(&dir, "aux.txt", &stem, ExportFormat::Mp4).unwrap();
    let first = next();
    assert!(first.to_string_lossy().encode_utf16().count() <= 250);
    let notes = first.with_extension("txt");
    write_description(&notes, "original").unwrap();
    assert!(write_description(&notes, "replacement").is_err());
    assert_eq!(fs::read_to_string(&notes).unwrap(), "original");
    let second = next();
    assert_ne!(second, first);
    let (tmp, mut file) = PendingFile::create(&second, "mp4").unwrap();
    file.write_all(b"new").unwrap();
    drop(file);
    fs::write(&second, b"original").unwrap();
    assert!(tmp.publish_new(&second).is_err());
    assert_eq!(fs::read(&second).unwrap(), b"original");
    assert_ne!(next(), second);
    assert_eq!(fs::read_dir(second.parent().unwrap()).unwrap().count(), 2);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn both_formats_publish_together_and_a_late_conflict_preserves_the_other_file() {
    let dir = temp();
    let wide = dir.join("wide.mp4");
    let tall = dir.join("tall.mp4");
    let stage = || {
        let a = PendingFile::video(&wide).unwrap();
        let b = PendingFile::video(&tall).unwrap();
        fs::write(a.path(), b"landscape").unwrap();
        fs::write(b.path(), b"portrait").unwrap();
        (a, b)
    };
    // Source changed or cancellation before publication.
    drop(stage());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

    let (a, b) = stage();
    fs::write(&tall, b"preexisting").unwrap();
    assert!(a.publish_video(&wide, Some((b, &tall))).is_err());
    assert_eq!(fs::read(&tall).unwrap(), b"preexisting");
    assert!(!wide.exists());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_file(&tall).unwrap();

    let (a, b) = stage();
    a.publish_video(&wide, Some((b, &tall))).unwrap();
    assert_eq!(fs::read(&wide).unwrap(), b"landscape");
    assert_eq!(fs::read(&tall).unwrap(), b"portrait");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    fs::remove_dir_all(&dir).unwrap();
}
