//! Speech titles run after a clip is published. Each engine owns its queue.
//! Use one local recognizer per clip, without re-running Whisper on a quick title.
use super::{Clip, Engine, Event, store};
use crate::store::Store;
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub(super) struct Queue {
    pending: VecDeque<Clip>,
    running: bool,
}

impl Queue {
    fn next(&mut self) -> Option<Clip> {
        let next = self.pending.pop_front();
        if next.is_none() {
            self.running = false;
        }
        next
    }
}

impl Engine {
    pub(super) fn title_queue(&self, clip: Clip) {
        let Some(files) = self.files.processing() else {
            return;
        };
        let mut queue = self.titles.lock().unwrap();
        if self.shutdown.load(Ordering::Acquire) {
            return;
        }
        queue.pending.push_back(clip);
        if queue.running {
            return;
        }
        queue.running = true;
        let worker = self.clone();
        let launch = std::thread::Builder::new()
            .name("clip-titles".into())
            .spawn(move || {
                let _files = files;
                worker.run_titles();
            });
        if let Err(error) = launch {
            *queue = Queue::default();
            drop(queue);
            self.log_worker_issue(crate::tf!(
                "Не удалось запустить распознавание названий. {error}"
            ));
        }
    }

    pub(crate) fn titles_running(&self) -> bool {
        self.titles.lock().unwrap().running
    }

    fn titles_enabled(&self) -> bool {
        !self.shutdown.load(Ordering::Acquire)
            && store::neural()
            && self.store.lock().unwrap().cfg.speech_title
    }

    fn run_titles(&self) {
        loop {
            let Some(mut clip) = self.titles.lock().unwrap().next() else {
                return;
            };
            if !self.titles_enabled() || clip.rest.contains_key("speech_fast") {
                continue;
            }
            if let Some(model) = crate::subs::available_model() {
                self.transcribe_title(&mut clip, model);
            }
        }
    }

    fn transcribe_title(&self, expected: &mut Clip, quality: &str) {
        let Some(path) = title_source(expected) else {
            return;
        };
        let Ok(file) = store::OwnedMedia::inspect(Path::new(path)) else {
            return;
        };
        let Ok(words) = crate::subs::transcribe(
            path,
            0.,
            expected.duration.max(1.),
            quality,
            "auto",
            &self.shutdown,
            &|_| {},
        ) else {
            return;
        };
        let Some(title) = crate::subs::title_from(&words) else {
            return;
        };
        if !self.titles_enabled() || !file.still_owned().unwrap_or(false) {
            return;
        }

        let mut catalog = self.store.lock().unwrap();
        if self.shutdown.load(Ordering::Acquire)
            || !catalog.cfg.speech_title
            || !catalog.cfg.neural_enabled
        {
            return;
        }
        match commit_title(&mut catalog, expected, &title, Store::save_catalog) {
            Ok(TitleUpdate::Stale) => {}
            Ok(change) => {
                if change == TitleUpdate::WithDescription {
                    // Only publish notes for a committed row, and never replace
                    // a user's existing sidecar.
                    for file in &expected.files {
                        let notes = Path::new(file).with_extension("txt");
                        if let Err(error) = store::write_description(&notes, &expected.desc)
                            && error.kind() != io::ErrorKind::AlreadyExists
                        {
                            let message = crate::tf!("Описание клипа не сохранено. {}", store::disk_hint(&error));
                            self.report_worker_issue(&message);
                            crate::diagnostics::record(format_args!("{message}"));
                        }
                    }
                }
                drop(catalog);
                self.emit(Event::Clips);
            }
            Err(error) => {
                drop(catalog);
                self.log_worker_issue(crate::tf!(
                    "Заголовок не сохранился на диске. {}",
                    store::disk_hint(&error)
                ));
            }
        }
    }
}

fn title_source(clip: &Clip) -> Option<&str> {
    if !clip.src.is_empty() && Path::new(&clip.src).is_file() {
        Some(&clip.src)
    } else {
        clip.files.first().map(String::as_str)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TitleUpdate {
    Stale,
    TitleOnly,
    WithDescription,
}

/// Keep user edits to any other fields. Only a description containing the
/// original title as its own first line can be regenerated.
fn commit_title(
    catalog: &mut Store,
    expected: &mut Clip,
    title: &str,
    save: impl FnOnce(&Store) -> io::Result<()>,
) -> io::Result<TitleUpdate> {
    let Some(i) = catalog.clips.iter().position(|row| row.id == expected.id) else {
        return Ok(TitleUpdate::Stale);
    };
    let row = &catalog.clips[i];
    if row.title == title
        || row.title != expected.title
        || row.src != expected.src
        || row.files != expected.files
        || row.video_revision() != expected.video_revision()
        || row.edited()
    {
        return Ok(TitleUpdate::Stale);
    }
    let mut next = row.clone();
    let suffix = row.desc.strip_prefix(&row.title).filter(|suffix| {
        !row.title.is_empty()
            && row.desc == expected.desc
            && (suffix.is_empty() || suffix.starts_with('\n') || suffix.starts_with("\r\n"))
    });
    if let Some(suffix) = suffix {
        next.desc = format!("{title}{suffix}");
    }
    next.title = title.into();
    let update_description = suffix.is_some();
    catalog.commit_row_with(i, next, save)?;
    expected.title = title.into();
    if update_description {
        expected.desc.clone_from(&catalog.clips[i].desc);
    }
    Ok(if update_description {
        TitleUpdate::WithDescription
    } else {
        TitleUpdate::TitleOnly
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Store, Clip) {
        let clip = Clip {
            id: "x".into(),
            title: "Тест".into(),
            desc: "Тест\n\n#канал".into(),
            src: "исходник.mp4".into(),
            files: vec!["момент.mp4".into()],
            ..Clip::default()
        };
        (
            Store {
                cfg: Default::default(),
                clips: vec![clip.clone()],
            },
            clip,
        )
    }

    #[test]
    fn speech_job_does_not_replace_edits_and_cannot_retarget_another_video() {
        let (mut catalog, mut expected) = fixture();
        let saved = commit_title(&mut catalog, &mut expected, "Первый", |_| Ok(())).unwrap();
        assert_eq!(saved, TitleUpdate::WithDescription);
        assert_eq!(expected.desc, "Первый\n\n#канал");
        catalog.clips[0].desc = "Первый текст от автора".into();
        let saved = commit_title(&mut catalog, &mut expected, "Второй", |_| Ok(())).unwrap();
        assert_eq!(saved, TitleUpdate::TitleOnly);
        assert_eq!(catalog.clips[0].desc, "Первый текст от автора");
        catalog.clips[0].title = "Своё".into();
        assert_eq!(
            commit_title(&mut catalog, &mut expected, "Поздний", |_| panic!()).unwrap(),
            TitleUpdate::Stale
        );
        catalog.clips[0].title.clone_from(&expected.title);
        catalog.clips[0].src = "другой.mp4".into();
        assert_eq!(
            commit_title(&mut catalog, &mut expected, "Поздний", |_| panic!()).unwrap(),
            TitleUpdate::Stale
        );
    }

    #[test]
    fn failed_title_write_rolls_back_both_passes_and_preserves_a_manual_prefix() {
        let (mut catalog, mut expected) = fixture();
        let result = commit_title(&mut catalog, &mut expected, "Новый", |_| {
            Err(io::Error::other("disk"))
        });
        assert!(result.is_err());
        assert_eq!(expected.title, "Тест");
        assert_eq!(catalog.clips[0].title, expected.title);
        assert_eq!(catalog.clips[0].desc, expected.desc);
        expected.desc = "Тестовое описание".into();
        catalog.clips[0].desc.clone_from(&expected.desc);
        assert_eq!(
            commit_title(&mut catalog, &mut expected, "Новый", |_| Ok(())).unwrap(),
            TitleUpdate::TitleOnly
        );
        assert_eq!(catalog.clips[0].desc, "Тестовое описание");
    }

    #[test]
    fn each_queued_clip_is_processed_once_in_order() {
        let (_, clip) = fixture();
        let mut q = Queue {
            running: true,
            ..Default::default()
        };
        let mut second = clip.clone();
        second.id.push_str("-2");
        q.pending.push_back(clip.clone());
        q.pending.push_back(second.clone());
        assert_eq!(q.next().unwrap().id, clip.id);
        assert_eq!(q.next().unwrap().id, second.id);
        assert!(q.next().is_none());
        assert!(!q.running);
    }
}
