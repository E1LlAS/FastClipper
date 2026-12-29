//! A clip and its parent recording are different files. The parent is
//! read-only. Its revision may be compared, never used to delete anything.
use super::Clip;
use crate::history::Source;
use sha2::{Digest, Sha256};

const KEY: &str = "recording_revision";
const CHANGED: &str = "Исходная запись изменилась. Верни прежний файл или добавь новую запись отдельно.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordingVersion(String);

impl RecordingVersion {
    /// Use the same file identity, size and timestamps as analysis, including
    /// its fallback for volumes without a stable file index. Do not copy
    /// the canonical full path from the transcription cache into provenance.
    pub(crate) fn from_cache_id(key: &str) -> Self {
        Self(format!("{:x}", Sha256::digest(key.as_bytes())))
    }

    pub(crate) fn capture(path: &str) -> Result<Self, String> {
        let version = crate::transcript::Source::FileOrUrl(path.to_owned()).cache_id()?;
        Ok(Self::from_cache_id(&version))
    }

    pub(crate) fn verify(&self, path: &str) -> Result<(), String> {
        if Self::capture(path)? == *self {
            Ok(())
        } else {
            Err(CHANGED.into())
        }
    }
}

pub(crate) enum RecordingCheck {
    Ready,
    Legacy(String),
    Blocked(String),
}

impl RecordingCheck {
    pub(crate) fn notice(&self) -> Option<&str> {
        match self {
            Self::Ready => None,
            Self::Legacy(msg) | Self::Blocked(msg) => Some(msg),
        }
    }

    pub(crate) fn allowed(&self) -> bool {
        !matches!(self, Self::Blocked(_))
    }
}

impl Clip {
    pub(crate) fn remember_recording(&mut self, version: &RecordingVersion) {
        self.rest.insert(KEY.into(), version.0.clone().into());
    }

    pub(crate) fn check_recording(&self, path: &str) -> Result<RecordingVersion, String> {
        let current = RecordingVersion::capture(path)?;
        if let Some(recorded) = self.rest.get(KEY)
            && recorded.as_str() != Some(current.0.as_str())
        {
            return Err(CHANGED.into());
        }
        Ok(current)
    }

    /// Pin exactly the file shown to the user on the *dialog copy*. An old
    /// entry has no evidence, so require a visible choice before accepting it.
    /// The catalog only receives the revision after a successful operation.
    pub(crate) fn check_for_dialog(&mut self, source: &Source) -> RecordingCheck {
        let Source::Local(path, ..) = source else {
            return RecordingCheck::Ready;
        };
        let current = match self.check_recording(path) {
            Ok(version) => version,
            Err(error) => return RecordingCheck::Blocked(format!("{error}\n{path}")),
        };
        if self.rest.contains_key(KEY) {
            return RecordingCheck::Ready;
        }
        self.remember_recording(&current);
        RecordingCheck::Legacy(crate::tf!(
            "Для этого клипа нет данных о прежней записи. Убедись, что это исходный файл.\n{path}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn history_rejects_another_recording_of_the_same_size_in_the_same_location() {
        let d = crate::live::SessionDir::new("source-identity").unwrap();
        let file = d.0.join("recording.mp4");
        fs::write(&file, b"original").unwrap();
        let path = file.to_str().unwrap();
        let source = Source::Local(path.into(), 2., 5.);
        let mut clip = Clip {
            id: "fragment".into(),
            ..Default::default()
        };
        clip.rest.insert("source_path".into(), path.into());
        let mut working = clip.clone();
        let state = working.check_for_dialog(&source);
        assert!(matches!(state, RecordingCheck::Legacy(_)));
        assert!(state.notice().unwrap().contains(path));
        assert!(!clip.rest.contains_key(KEY));
        let saved = working.check_recording(path).unwrap();
        assert!(matches!(working.check_for_dialog(&source), RecordingCheck::Ready));
        fs::rename(&file, d.0.join("backup.mp4")).unwrap();
        fs::write(&file, b"replaced").unwrap();
        assert!(saved.verify(path).is_err());
        assert!(working.check_recording(path).is_err());
        assert!(!working.check_for_dialog(&source).allowed());
    }
}
