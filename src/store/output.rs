//! Pin only the generated media in a publication. The editable source and
//! imported assets may be user-owned and must never be treated as outputs.
use super::*;

impl Clip {
    // At publication keep file handles open through the atomic catalog commit.
    // On Windows a second process cannot replace these files between our
    // identity check and the commit. Untracked inputs stay outside this path.
    pub(super) fn pin_outputs(&self) -> io::Result<Vec<std::fs::File>> {
        let proofs = self.owned_media();
        if proofs.is_empty() || !(self.edited() || self.generated()) {
            return Ok(vec![]);
        }
        let mut locked = vec![];
        // A vertical-only search clip also has a generated horizontal source.
        // Include it only when the producer supplied its own creation proof.
        // Never pin arbitrary editable originals or external source paths.
        let original = (!self.src.is_empty() && self.generated() && !self.edited())
            .then(|| path_key(Path::new(&self.src)));
        let extra = original.filter(|key| {
            proofs.iter().any(|proof| path_key(Path::new(&proof.path)) == *key)
                && self.files.iter().all(|path| path_key(Path::new(path)) != *key)
        }).map(|_| &self.src);
        for name in self.files.iter().chain(extra) {
            let path = Path::new(name);
            let key = path_key(path);
            let Some(proof) = proofs.iter().find(|p| path_key(Path::new(&p.path)) == key) else {
                return Err(io::ErrorKind::ResourceBusy.into());
            };
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                opts.share_mode(1);
            }
            let handle = opts.open(path)?;
            if OwnedMedia::inspect(path)? != *proof {
                return Err(io::ErrorKind::ResourceBusy.into());
            }
            locked.push(handle);
        }
        Ok(locked)
    }
}

/// A completed catalog commit can precede a failure to write its description.
/// Revisit only explicitly pending jobs, and never write beside a replacement
/// video or overwrite a pre-existing description.
pub(super) fn repair_descriptions(dir: &Path, clips: &mut Vec<Clip>) -> io::Result<()> {
    if !clips
        .iter()
        .any(|clip| clip.edited() && clip.sidecar_pending())
    {
        return Ok(());
    }
    let path = dir.join("clips.json");
    verify_document(&path)?;
    let mut repaired = Vec::new();
    for (index, clip) in clips
        .iter()
        .enumerate()
        .filter(|(_, c)| c.edited() && c.sidecar_pending())
    {
        let Ok(_pins) = clip.pin_outputs() else {
            continue;
        };
        if _pins.is_empty() {
            continue;
        }
        let mut next = clip.clone();
        recover_description(&mut next);
        if !next.sidecar_pending() {
            repaired.push((index, next));
        }
    }
    if repaired.is_empty() {
        return Ok(());
    }
    let mut next = clips.clone();
    for (i, c) in repaired {
        next[i] = c;
    }
    write_json(&path, &next)?;
    *clips = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_horizontal_companion_is_checked_without_pinning_a_user_source() {
        let root = crate::live::SessionDir::new("source-pin").unwrap();
        let vertical = root.0.join("vertical.mp4");
        let horizontal = root.0.join("horizontal.mp4");
        std::fs::write(&vertical,b"v").unwrap();
        std::fs::write(&horizontal,b"h").unwrap();
        let mut clip = Clip {
            id: "qa-companion".into(), source: "Карта активности".into(),
            src: horizontal.display().to_string(), files: vec![vertical.display().to_string()],
            ..Default::default()
        };
        clip.claim_created_file(&vertical).unwrap();
        assert_eq!(clip.pin_outputs().unwrap().len(),1);
        clip.claim_created_file(&horizontal).unwrap();
        assert_eq!(clip.pin_outputs().unwrap().len(),2);
        std::fs::rename(&horizontal, root.0.join("old.mp4")).unwrap();
        std::fs::write(&horizontal, b"replacement").unwrap();
        assert!(clip.pin_outputs().is_err());
        clip.source = "Редактор".into();
        assert_eq!(clip.pin_outputs().unwrap().len(),1);
        assert_eq!(std::fs::read(horizontal).unwrap(),b"replacement");
    }
    #[test]
    fn cataloged_pending_text_is_repaired_only_next_to_original_video() {
        let root = crate::live::SessionDir::new("repair-text").unwrap();
        let mut clips = vec![];
        for i in 0..5 {
            let out = root.0.join(format!("{i}.mp4"));
            std::fs::write(&out, b"approved").unwrap();
            let mut clip = Clip {
                id: format!("{i:016x}"),
                source: "Редактор".into(),
                src: "external-user-source.mp4".into(),
                files: vec![out.display().to_string()],
                desc: "Клип\nАвтор фонового видео".into(),
                ..Default::default()
            };
            if i != 4 {
                clip.rest.insert("sidecar_pending".into(), true.into());
            }
            if i != 3 {
                clip.claim_created_file(&out).unwrap();
            }
            match i {
                1 => std::fs::write(out.with_extension("txt"), b"private notes").unwrap(),
                2 => std::fs::write(&out, b"replacement").unwrap(),
                _ => {}
            }
            clips.push(clip);
        }
        let catalog = root.0.join("clips.json");
        write_json(&catalog, &clips).unwrap();
        repair_descriptions(&root.0, &mut clips).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.0.join("0.txt")).unwrap(),
            clips[0].desc
        );
        assert!(!clips[0].sidecar_pending());
        assert_eq!(
            std::fs::read(root.0.join("1.txt")).unwrap(),
            b"private notes"
        );
        assert!(clips[1..4].iter().all(Clip::sidecar_pending));
        for n in 2..5 {
            assert!(!root.0.join(format!("{n}.txt")).exists());
        }
        let first = OwnedMedia::inspect(&catalog).unwrap();
        repair_descriptions(&root.0, &mut clips).unwrap();
        assert!(first.still_owned().unwrap());
        assert_eq!(read_json::<Vec<Clip>>(&catalog).unwrap(), clips);
    }
}
