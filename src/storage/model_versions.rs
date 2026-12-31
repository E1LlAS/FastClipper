//! Read-only model catalogue shared by the storage and neural settings pages.
//! Version identifiers come from the shipping pins, never from a loose filename.
use super::*;
use crate::edit::studio::models::Model;

// Previous FastClipper speech presets (subs::OLD_MODELS before 3dfc292).
// Only LFS SHA-256 values, not Xet IDs, from the official file list:
// https://huggingface.co/api/models/ggerganov/whisper.cpp/tree/main
#[derive(Clone, Copy)]
pub(crate) struct Legacy {
    pub(crate) file: &'static str,
    pub(crate) version: &'static str,
    pub(crate) bytes: u64,
    pub(crate) hash: &'static str,
}
pub(crate) const EARLIER: &[Legacy] = &[
    Legacy {
        file: "ggml-small-q5_1.bin",
        version: "Whisper small Q5_1",
        bytes: 190_085_487,
        hash: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
    },
    Legacy {
        file: "ggml-small.bin",
        version: "Whisper small",
        bytes: 487_601_967,
        hash: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    },
    Legacy {
        file: "ggml-base.bin",
        version: "Whisper base",
        bytes: 147_951_465,
        hash: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
    },
];

/// The model root may live on a removable disk. A temporary fallback
/// directory must not be mistaken for an empty installation.
pub(crate) fn checked_root(tools: &Path) -> R<PathBuf> {
    if tools == store::tools_dir() {
        let state = roots::current();
        state.ready(true)?;
        Ok(state.root(true))
    } else {
        Ok(roots::for_tools(tools))
    }
}

/// Read and hash one local, regular file through the same no-follow handle.
/// Do not cache a positive result using just a filename or timestamp.
pub(crate) fn matches(path: &Path, hash: &str, exact: Option<u64>, stop: &AtomicBool) -> bool {
    if stop.load(Relaxed) || hash.len() != 64 {
        return false;
    }
    let Ok((mut file, stamp)) = checked::read(path) else {
        return false;
    };
    stamp.size <= 1_000_000_000
        && exact.is_none_or(|bytes| bytes == stamp.size)
        && checked::digest(&mut file, stop).is_ok_and(|sum| sum == hash)
        && checked::stamp(&file).ok() == Some(stamp)
        && checked::read(path).is_ok_and(|(_, final_stamp)| final_stamp == stamp)
        && !stop.load(Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Revision {
    pub(crate) label: &'static str,
    pub(crate) file: &'static str,
    pub(crate) hash: &'static str,
}

impl Revision {
    pub(crate) fn editor(model: Model) -> Self {
        let label = match model {
            Model::Person => "YOLOX Tiny · 0.1.1rc0",
            Model::Portrait => "MODNet · Photographic Portrait",
            Model::Voice => "MDX-Net A · Vocals",
            Model::Speaker => "WeSpeaker · ResNet34 LM",
            Model::Yamnet => "YAMNet · FP16",
            Model::UltraFace => "UltraFace RFB 640",
        };
        Self { label, file: model.file(), hash: model.digest() }
    }

    pub(crate) fn previous(old: Legacy) -> Self {
        Self { label: old.version, file: old.file, hash: old.hash }
    }

    fn caption(&self) -> String {
        if let Some(prefix) = self.hash.get(..12) {
            format!("{} · SHA-256 {prefix}…", self.label)
        } else {
            // The multi-file speech and Qwen packs are verified using their
            // complete manifests. There is no single file digest for a pack.
            crate::tf!("{} · комплект", self.label)
        }
    }

    pub(crate) fn group(ui: &mut egui::Ui, p: &w::Pal, heading: &str, items: &[Self]) {
        if items.is_empty() {
            return;
        }
        w::title(ui, p, heading, w::T_TEXT);
        for item in items {
            let details = if item.hash.is_empty() {
                item.file.to_string()
            } else {
                format!("{}\nSHA-256 · {}", item.file, item.hash)
            };
            w::label(ui, p, item.caption(), w::T_HINT, true).on_hover_text(details);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_versions_reference_shipping_digests_without_fabricated_numbers() {
        let all = crate::edit::studio::models::ALL;
        for model in all.iter().copied().chain([Model::Yamnet, Model::UltraFace]) {
            let release = Revision::editor(model);
            assert_eq!(release.file, model.file());
            assert_eq!(release.hash, model.digest());
            assert_eq!(release.hash.len(), 64);
            assert!(release.caption().contains(&model.digest()[..12]));
        }
        assert!(Revision::editor(Model::Person).caption().contains("0.1.1rc0"));
        assert!(Revision::editor(Model::Yamnet).caption().contains("FP16"));
        let pack = Revision { label: "Модули речи b5907", file: "speech-tools-b5907", hash: "" };
        assert!(pack.caption().contains("b5907"));
        assert!(!pack.caption().contains("SHA-256"));
    }

    #[test]
    fn old_whisper_files_are_distinct_from_current_pins() {
        let mut files = std::collections::HashSet::new();
        for &previous in EARLIER {
            assert!(files.insert(previous.file));
            assert_eq!(previous.hash.len(), 64);
            assert!(previous.hash.bytes().all(|c| c.is_ascii_hexdigit()));
            assert!(previous.bytes > 0);
            assert!(
                !crate::subs::MODEL_SHA
                    .iter()
                    .any(|&(file, hash)| previous.file == file || previous.hash == hash)
            );
        }
    }

    #[test]
    fn only_a_matching_regular_file_is_accepted_and_cancellation_is_read_only() {
        const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let dir = crate::live::SessionDir::new("versions-identity").unwrap();
        let path = dir.0.join("weights.bin");
        let stop = AtomicBool::new(false);
        fs::write(&path, b"abc").unwrap();
        assert!(matches(&path, HASH, Some(3), &stop));
        assert!(!matches(&path, HASH, Some(4), &stop));
        fs::write(&path, b"abd").unwrap();
        assert!(!matches(&path, HASH, Some(3), &stop));
        fs::write(&path, b"abc").unwrap();
        stop.store(true, Relaxed);
        assert!(!matches(&path, HASH, Some(3), &stop));
        stop.store(false, Relaxed);
        let alias = dir.0.join("alias.bin");
        if fs::hard_link(&path, &alias).is_ok() {
            assert!(!matches(&path, HASH, Some(3), &stop));
            assert_eq!(fs::read(&alias).unwrap(), b"abc");
        }
        assert_eq!(fs::read(&path).unwrap(), b"abc");
    }
}
