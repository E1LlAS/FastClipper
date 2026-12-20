//! Migrate only known profile entries and media for which we have a creation receipt.
use super::{Clip, OWNED_MEDIA_KEY, OwnedMedia, path_key, safe_name};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn category<'a>(cat: &'a str, login: &str) -> &'a str {
    match cat {
        "Клипы" if crate::kick::is(login) => "Kick",
        "Клипы" if crate::youtube_live::is(login) => "YouTube",
        "Клипы" => "Twitch",
        _ => cat,
    }
}

pub fn named(login: &str, stem: &str) -> String {
    let name = safe_name(crate::kick::slug(login));
    let legacy = safe_name(login);
    let normalized;
    let stem = if name != legacy
        && stem
            .strip_prefix(&legacy)
            .is_some_and(|s| s.starts_with('_'))
    {
        normalized = format!("{name}{}", &stem[legacy.len()..]);
        normalized.as_str()
    } else {
        stem
    };
    let prefix = stem
        .get(..name.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(&name))
        && stem[name.len()..].starts_with(['_', ' ', '-', '.']);
    if login.trim().is_empty() || prefix || name.eq_ignore_ascii_case(stem) {
        stem.to_owned()
    } else {
        format!("{name}_{stem}")
    }
}

fn plain(p: &Path, dir: bool) -> bool {
    let Ok(m) = p.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    if dir { m.is_dir() } else { m.is_file() }
}
fn folder(root: &Path, relative: &Path, create: bool) -> bool {
    if !root.is_absolute() || !plain(root, true) {
        return false;
    }
    let mut p = root.to_owned();
    for c in relative.components() {
        let std::path::Component::Normal(c) = c else {
            return false;
        };
        p.push(c);
        if create && !p.exists() {
            let _ = fs::create_dir(&p);
        }
        if !plain(&p, true) {
            return false;
        }
    }
    true
}

fn relocate(root: &Path, old: &Path, new: &Path, dir: bool) {
    let src = root.join(old);
    let dst = root.join(new);
    if folder(root, old.parent().unwrap(), false)
        && plain(&src, dir)
        && folder(root, new.parent().unwrap(), true)
        && matches!(dst.try_exists(), Ok(false))
    {
        let _ = super::move_file(&src, &dst);
    }
}

pub fn prepare(root: &Path) {
    for name in ["diagnostics.log", "diagnostics.previous.log"] {
        relocate(root, Path::new(name), &Path::new("logs").join(name), false);
    }
    for name in [
        "nudenet-320n-ir9.onnx",
        "nudenet-640m-ir9.onnx",
        "ultraface-rfb640-8f4c6592.onnx",
    ] {
        relocate(
            root,
            &Path::new("tools").join(name),
            &Path::new("models").join(name),
            false,
        );
    }
    for (_, name, _, _) in crate::subs::MODELS {
        relocate(
            root,
            &Path::new("tools/whisper").join(name),
            &Path::new("models/whisper").join(name),
            false,
        );
    }
    for (old, new) in [
        ("thumbs", "cache/thumbs"),
        ("tools/blur-cache-v3", "cache/blur-cache-v3"),
    ] {
        relocate(root, Path::new(old), Path::new(new), true);
    }
    for old in ["Шрифты", "tools", "tools/whisper", "tools/imported"] {
        if !folder(root, Path::new(old), false) {
            continue;
        }
        for e in fs::read_dir(root.join(old)).into_iter().flatten().flatten() {
            let name = e.file_name();
            let dest = if old == "Шрифты" {
                if !matches!(
                    e.path()
                        .extension()
                        .and_then(|v| v.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "ttf" | "otf" | "ttc"
                ) {
                    continue;
                }
                "fonts"
            } else if name.to_string_lossy().starts_with(".fc-backup-") {
                "backups"
            } else {
                continue;
            };
            relocate(
                root,
                &Path::new(old).join(&name),
                &Path::new(dest).join(name),
                e.file_type().is_ok_and(|t| t.is_dir()),
            );
        }
    }
}

// Old cinema keys are opaque. Resolve them only once we know the actual title type.
// Preserve the original name for drafts pointing at the downloaded recording.
pub fn cinema_path(root: &Path, series: bool, id: &str) -> PathBuf {
    let rel = Path::new(if series {
        "Сериалы"
    } else {
        "Фильмы"
    })
    .join(id);
    let new = root.join(&rel).join("source.mkv");
    let old_rel = Path::new("Записи/Для редактора").join(id);
    let old = root.join(&old_rel).join("source.mkv");
    if !new.exists()
        && folder(root, &old_rel, false)
        && plain(&old, false)
        && (!folder(root, &rel, true) || fs::hard_link(&old, &new).is_err())
    {
        return old;
    }
    new
}

// Link first so both catalog versions stay valid across a crash. Never copy a large
// recording or replace an unrelated file. Only retire names after the catalog commit.
pub fn migrate_clips(profile: &Path, root: &Path, clips: &mut Vec<Clip>) -> io::Result<()> {
    if clips.is_empty() || !folder(root, Path::new("Клипы"), false) {
        return Ok(());
    }
    let catalog = profile.join("clips.json");
    if !plain(&catalog, false) {
        return Ok(());
    }
    let old_root = root.join("Клипы").to_string_lossy().into_owned();
    if !clips.iter().any(|c| {
        c.files
            .iter()
            .chain([&c.src])
            .any(|s| Path::new(s).starts_with(&old_root))
    }) {
        return Ok(());
    }
    let mut next = clips.clone();
    let mut retired = Vec::new();
    for c in &mut next {
        if c.login.is_empty() || c.edited() || c.home() != "Клипы" {
            continue;
        }
        let mut own = c.owned_media();
        if own.is_empty() {
            continue;
        }
        let login = safe_name(&c.login);
        let from = Path::new("Клипы").join(&login);
        let to = Path::new(category("Клипы", &c.login)).join(&login);
        if !folder(root, &from, false) {
            continue;
        }
        let mut changed = false;
        for entry in &mut own {
            let p = Path::new(&entry.path);
            let Some(name) = p.file_name() else { continue };
            let Some(parent) = p.parent() else { continue };
            let mut src = from.clone();
            let mut dest = to.clone();
            if parent.ends_with("исходники") {
                src.push("исходники");
                dest.push("исходники");
            }
            if !folder(root, &src, false)
                || path_key(parent) != path_key(&root.join(src))
                || !entry.still_owned().unwrap_or(false)
                || !folder(root, &dest, true)
            {
                continue;
            }
            let new = root.join(dest).join(name);
            if !new.exists() && fs::hard_link(p, &new).is_err() {
                continue;
            }
            let Ok(proof) = OwnedMedia::inspect(&new) else {
                continue;
            };
            if proof.identity != entry.identity
                || proof.size != entry.size
                || proof.modified != entry.modified
            {
                continue;
            }
            for value in c.files.iter_mut().chain(std::iter::once(&mut c.src)) {
                if !value.is_empty() && path_key(Path::new(value)) == path_key(p) {
                    *value = new.to_string_lossy().into_owned();
                }
            }
            retired.push((entry.clone(), proof.clone()));
            *entry = proof;
            changed = true;
        }
        if changed {
            c.rest
                .insert(OWNED_MEDIA_KEY.into(), serde_json::to_value(own)?);
        }
    }
    if retired.is_empty() {
        return Ok(());
    }
    if !folder(profile, Path::new("backups"), true) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let backup = profile.join("backups").join(format!(
        "clips-before-layout-{:016x}.json",
        rand::random::<u64>()
    ));
    let mut file = fs::File::create_new(backup)?;
    io::copy(&mut fs::File::open(&catalog)?, &mut file)?;
    file.sync_all()?;
    super::write_json(&catalog, &next)?;
    *clips = next;
    // Keep aliases used as sources in drafts, history, linked projects or other clips.
    let mut refs = std::collections::HashSet::new();
    fn remember(value: &serde_json::Value, refs: &mut std::collections::HashSet<String>) {
        match value {
            serde_json::Value::Object(o) => {
                for item in o.values() {
                    remember(item, refs)
                }
            }
            serde_json::Value::Array(a) => {
                for item in a {
                    remember(item, refs)
                }
            }
            serde_json::Value::String(s) => {
                let normalized = s.replace('\\', "/").to_lowercase();
                if let Some((_, tail)) = normalized.rsplit_once("/клипы/") {
                    refs.insert(tail.to_string());
                }
            }
            _ => {}
        }
    }
    for clip in clips.iter() {
        remember(&serde_json::to_value(clip)?, &mut refs);
    }
    for dir in [profile.to_owned(), profile.join("drafts")] {
        if !dir.exists() {
            continue;
        }
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path == catalog || path.extension().is_none_or(|s| s != "json") {
                continue;
            }
            if !plain(&path, false) {
                return Ok(());
            }
            let Some(data) = super::read_json::<serde_json::Value>(&path) else {
                return Ok(());
            };
            remember(&data, &mut refs);
        }
    }
    let path_key_base = root.join("Клипы").canonicalize()?;
    for (old, new) in retired {
        let path = Path::new(&old.path);
        if let Ok(relative) = path.strip_prefix(path_key_base.as_path())
            && !refs.contains(&relative.to_string_lossy().to_lowercase().replace('\\', "/"))
            && new.still_owned().unwrap_or(false)
            && old.still_owned().unwrap_or(false)
        {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> std::sync::Arc<crate::live::SessionDir> {
        crate::live::SessionDir::new("layout").unwrap()
    }
    fn put(root: &Path, rel: &str) -> PathBuf {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"data").unwrap();
        p
    }
    #[test]
    fn layout_is_repeatable_and_keeps_conflicts() {
        let d = session();
        let r = &d.0;
        for (src, dst) in [
            (
                "tools/nudenet-640m-ir9.onnx",
                "models/nudenet-640m-ir9.onnx",
            ),
            (
                "tools/whisper/ggml-large-v3-turbo-q5_0.bin",
                "models/whisper/ggml-large-v3-turbo-q5_0.bin",
            ),
            ("diagnostics.log", "logs/diagnostics.log"),
            ("Шрифты/name.ttf", "fonts/name.ttf"),
            ("thumbs/a.jpg", "cache/thumbs/a.jpg"),
            ("tools/blur-cache-v3/example", "cache/blur-cache-v3/example"),
            (
                "tools/imported/.fc-backup-ffmpeg-101",
                "backups/.fc-backup-ffmpeg-101",
            ),
        ] {
            put(r, src);
            prepare(r);
            prepare(r);
            assert_eq!(fs::read(r.join(dst)).unwrap(), b"data");
            assert!(!r.join(src).exists());
        }
        let src = put(r, "diagnostics.log");
        fs::write(&src, b"other").unwrap();
        prepare(r);
        assert_eq!(fs::read(src).unwrap(), b"other");
        assert_eq!(fs::read(r.join("logs/diagnostics.log")).unwrap(), b"data");
    }
    #[test]
    fn old_movie_and_series_resolve_without_redownload() {
        let d = session();
        let r = &d.0;
        let old = put(r, "Записи/Для редактора/cinema-test/source.mkv");
        let p = cinema_path(r, true, "cinema-test");
        assert_eq!(p, r.join("Сериалы/cinema-test/source.mkv"));
        assert_eq!(fs::read(p).unwrap(), fs::read(old).unwrap());
        assert_eq!(
            cinema_path(r, false, "cinema-two"),
            r.join("Фильмы/cinema-two/source.mkv")
        );
    }
    #[test]
    fn nicknames_lead_exports() {
        let d = session();
        for (login, stem, expected) in [
            ("bob", "a", "bob_a"),
            ("bob", "bob_test", "bob_test"),
            ("bob@kick", "bob@kick_test", "bob_test"),
            ("yt:@bob", "clip", "bob_clip"),
        ] {
            for format in [
                super::super::ExportFormat::Mp4,
                super::super::ExportFormat::Mov,
                super::super::ExportFormat::Mkv,
            ] {
                let p = super::super::new_edit_path(&d.0, login, stem, format).unwrap();
                assert_eq!(
                    p.file_stem().unwrap().to_str().unwrap(),
                    format!("{expected}_edit1")
                );
            }
        }
    }
    #[test]
    fn only_move_owned_and_preserve_draft() {
        let d = session();
        let r = &d.0;
        let mut clips = vec![];
        for (login, name) in [
            ("bob", "one"),
            ("alice@kick", "two"),
            ("bob", "draft"),
            ("bob", "foreign"),
            ("bob", "conflict"),
            ("bob", "changed"),
        ] {
            let path = put(r, &format!("Клипы/{login}/{name}.mp4"));
            let src = path.to_string_lossy().to_string();
            let mut c = Clip {
                login: login.into(),
                files: vec![src.clone()],
                src: src.clone(),
                ..Default::default()
            };
            if name != "foreign" {
                c.claim_created_file(&path).unwrap();
            }
            if name == "changed" {
                fs::write(path, b"different").unwrap();
            }
            if name == "draft" {
                super::super::write_json(&put(r, "drafts/a.json"), &src).unwrap();
            }
            clips.push(c);
        }
        let collision = put(r, "Twitch/bob/conflict.mp4");
        fs::write(&collision, b"keep").unwrap();
        let cat = r.join("clips.json");
        super::super::write_json(&cat, &clips).unwrap();
        for _ in 0..2 {
            migrate_clips(r, r, &mut clips).unwrap();
        }
        let saved: Vec<Clip> = super::super::read_json(&cat).unwrap();
        assert!(Path::new(&saved[0].src).ends_with("Twitch/bob/one.mp4"));
        assert!(Path::new(&saved[1].src).ends_with("Kick/alice@kick/two.mp4"));
        assert!(saved[0].owned_media()[0].still_owned().unwrap());
        assert!(!r.join("Клипы/bob/one.mp4").exists());
        for name in ["draft", "changed", "foreign", "conflict"] {
            assert!(r.join(format!("Клипы/bob/{name}.mp4")).is_file());
        }
        assert_eq!(fs::read(collision).unwrap(), b"keep");
        assert_eq!(fs::read_dir(r.join("backups")).unwrap().count(), 1);
    }
}
