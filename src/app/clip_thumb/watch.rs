//! One small read-only batch for the currently visible local videos.
//! No filesystem work in the UI thread, no timer for a hidden library, and
//! no FFmpeg/texture upload unless a file's identity or timestamps change.
use super::super::task::Job;
use crate::store::{Clip, OwnedMedia};
use std::{
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(2);

pub(super) struct Probe {
    pub id: String,
    pub revision: String,
    path: String,
    alternate: Option<String>,
}

/// The primary and alternate are two shapes of one clip. Once the primary
/// returns it takes precedence again, just as when opening the editor.
pub(super) fn playback<'a>(
    primary: &'a String,
    alternate: Option<&'a String>,
) -> std::io::Result<(&'a String, OwnedMedia)> {
    match OwnedMedia::inspect(Path::new(primary)) {
        Ok(media) => Ok((primary, media)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && alternate.is_some() => {
            let other = alternate.ok_or(error)?;
            Ok((other, OwnedMedia::inspect(Path::new(other))?))
        }
        Err(error) => Err(error),
    }
}

impl Probe {
    fn changed(&self) -> bool {
        match playback(&self.path, self.alternate.as_ref()) {
            Ok((_, file)) => file.video_revision() != self.revision,
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

#[derive(Default)]
pub(in crate::app) struct Watch {
    due: Option<Instant>,
    pending: Vec<Probe>,
    checking: Option<Job<Vec<Probe>>>,
}

impl Watch {
    pub(super) fn visible(&mut self, ctx: &egui::Context, clip: &Clip, revision: &str) {
        let Some(path) = clip.tracked_video() else {
            return;
        };
        let id = &clip.id;
        if self.checking.is_some() {
            return;
        }
        let now = Instant::now();
        let due = *self.due.get_or_insert(now + INTERVAL);
        if now < due {
            ctx.request_repaint_after(due - now);
        } else if !self.pending.iter().any(|entry| &entry.id == id) {
            self.pending.push(Probe {
                id: id.clone(),
                path: path.clone(),
                alternate: clip.alternate_video().cloned(),
                revision: revision.into(),
            });
            // Dispatch all visible cards together at the start of the next frame.
            if self.pending.len() == 1 {
                ctx.request_repaint();
            }
        }
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context) -> Vec<Probe> {
        if let Some(result) = Job::take(&mut self.checking) {
            self.due = None;
            return result.unwrap_or_default();
        }
        if self.checking.is_none() && !self.pending.is_empty() {
            let batch = std::mem::take(&mut self.pending);
            self.checking = Some(Job::run(ctx, move |stop| {
                Ok(batch
                    .into_iter()
                    .take_while(|_| !stop.load(Ordering::Acquire))
                    .filter(Probe::changed)
                    .collect())
            }));
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_formats_follow_the_source_and_recover_if_it_disappears_or_returns() {
        let dir = crate::live::SessionDir::new("card-pair").unwrap();
        let main = dir.0.join("part.mp4");
        let tall = dir.0.join("part_9x16.mp4");
        std::fs::write(&main, b"red").unwrap();
        std::fs::write(&tall, b"blue").unwrap();
        let wide = main.to_string_lossy().to_string();
        let portrait = tall.to_string_lossy().to_string();
        let mut c = Clip {
            id: "pair".into(),
            src: wide.clone(),
            files: vec![portrait.clone(), wide.clone()],
            source: "Нарезка".into(),
            score: 55,
            duration: 1.6,
            ..Default::default()
        };
        c.claim_created_file(&tall).unwrap();
        assert_eq!(c.video_revision(), None);
        c.claim_created_file(&main).unwrap();
        let first = c.video_revision().unwrap().to_owned();
        let mut probe = Probe {
            id: c.id.clone(),
            path: c.tracked_video().unwrap().clone(),
            alternate: c.alternate_video().cloned(),
            revision: first.clone(),
        };
        assert!(!probe.changed());
        // Replacing an unplayed variant must not invalidate the active picture.
        std::fs::write(&tall, b"new portrait").unwrap();
        assert!(!probe.changed());
        std::fs::rename(&main, dir.0.join("saved.mp4")).unwrap();
        assert!(probe.changed());
        let (actual, alt) = playback(&wide, Some(&portrait)).unwrap();
        assert_eq!(*actual, portrait);
        probe.revision = alt.video_revision();
        assert!(!probe.changed());
        assert!(c.refresh_video(&probe.revision, 5.5));
        assert_eq!(c.score, 0);
        std::fs::write(&main, b"new landscape").unwrap();
        assert!(probe.changed());
        let (actual, now) = playback(&wide, Some(&portrait)).unwrap();
        assert_eq!(*actual, wide);
        assert!(c.refresh_video(&now.video_revision(), 4.25));
        assert_eq!(c.duration, 4.25);
        assert_ne!(c.video_revision(), Some(first.as_str()));

        c.files.pop();
        assert!(c.tracked_video().is_none());
        c.src = dir.0.join("исходники").join("part.mp4").to_string_lossy().into();
        assert_eq!(c.tracked_video(), Some(&c.src));
        assert_eq!(c.alternate_video(), Some(&portrait));
        c.source = "Редактор".into();
        assert_eq!(c.tracked_video(), Some(&portrait));
        assert_eq!(c.alternate_video(), None);
    }

    #[test]
    fn visible_cards_check_once_and_detect_same_size_replacement() {
        let root = crate::live::SessionDir::new("card-watch").unwrap();
        let path = root.0.join("ready.mp4");
        std::fs::write(&path, b"blue").unwrap();
        let old = OwnedMedia::inspect(&path).unwrap().video_revision();
        let ctx = egui::Context::default();
        let mut watch = Watch::default();
        let name = path.to_string_lossy().to_string();
        let clip = Clip {
            id: "id".into(),
            files: vec![name.clone()],
            src: name,
            ..Default::default()
        };
        watch.visible(&ctx, &clip, &old);
        assert!(watch.pending.is_empty());
        watch.due = Some(Instant::now());
        for _ in 0..3 {
            watch.visible(&ctx, &clip, &old);
        }
        assert_eq!(watch.pending.len(), 1);
        assert!(!watch.pending[0].changed());
        std::fs::rename(&path, root.0.join("original.mp4")).unwrap();
        std::fs::write(&path, b"pink").unwrap();
        assert!(watch.pending[0].changed());
        std::fs::remove_file(&path).unwrap();
        assert!(watch.pending[0].changed());
    }
}
