//! Small, atomic commits for the two files shared with the UI.
//! Formatting JSON and flushing a staging file must not pin the library lock.
use super::*;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, TrySendError};
use std::time::{Duration, Instant};

fn access(store: &Shared) -> io::Result<std::sync::MutexGuard<'_, Store>> {
    store
        .lock()
        .map_err(|_| io::Error::other(crate::t("Ошибка доступа к библиотеке")))
}

fn writable(path: &Path) -> io::Result<()> {
    document::check_profile(path)?;
    if NO_SAVE.load(Ordering::Acquire) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if UNREAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|p| p == path)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(crate) fn publish_render(store: &Shared, clip: Clip) -> io::Result<Clip> {
    let dir = app_dir();
    let path = dir.join("clips.json");
    writable(&path)?;
    std::fs::create_dir_all(&dir)?;
    let saved = publish_at(store, clip, &path, || {})?;
    let _ = retire_publication(&dir, &saved);
    Ok(saved)
}

// Do not rely on IDs alone: completing a review or changing a title does
// not change the length or order of the library. Concurrent changes win.
fn publish_at(
    store: &Shared,
    clip: Clip,
    path: &Path,
    mut staged: impl FnMut(),
) -> io::Result<Clip> {
    for _ in 0..3 {
        let (mut original, (at, added)) = {
            let state = access(store)?;
            if let Some(existing) = state.published(&clip)? {
                drop(state);
                let _pins = clip.pin_outputs()?;
                return Ok(existing);
            }
            (state.clips.clone(), state.prepared_clip(clip.clone()))
        };
        original.insert(at, added);
        let (tmp, target) = stage_json(path, &original)?;
        let added = original.remove(at);
        staged();
        let _pins = added.pin_outputs()?;
        let mut state = access(store)?;
        if state.clips != original {
            continue;
        }
        writable(path)?;
        target.commit(&tmp)?;
        state.clips.insert(at, added.clone());
        drop(state);
        sync_parent(path)?;
        return Ok(added);
    }
    // A very active library still makes forward progress via its normal
    // serialized commit. No unbounded render retries or stale snapshots.
    let mut state = access(store)?;
    writable(path)?;
    state.add_clip_checked_at(clip, path)
}

fn save_current(store: &Shared, path: &Path, mut staged: impl FnMut()) -> io::Result<()> {
    writable(path)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    for _ in 0..3 {
        let next = access(store)?.cfg.config_document()?;
        let (tmp, target) = stage_json(path, &next)?;
        staged();
        let guard = access(store)?;
        // Includes the sealed credential envelope and retained unknown
        // settings. Never restore an old account on a background write.
        if guard.cfg.config_document()? != next {
            continue;
        }
        writable(path)?;
        target.commit(&tmp)?;
        drop(guard);
        return sync_parent(path);
    }
    let guard = access(store)?;
    writable(path)?;
    guard.cfg.save_config(path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PreferenceState {
    Clean,
    Pending,
    Failed(u64, String),
}

#[derive(Default)]
struct Writes {
    requested: u64,
    completed: u64,
    failure: Option<String>,
}

impl Writes {
    fn request(&mut self) {
        self.requested = self.requested.wrapping_add(1);
        self.failure = None;
    }
    fn finish(&mut self, ticket: u64, result: io::Result<()>) {
        if self.requested != ticket {
            return;
        }
        self.completed = ticket;
        self.failure = result.err().map(|error| disk_hint(&error));
    }
    fn state(&self) -> PreferenceState {
        if self.requested != self.completed {
            PreferenceState::Pending
        } else if let Some(reason) = &self.failure {
            PreferenceState::Failed(self.completed, reason.clone())
        } else {
            PreferenceState::Clean
        }
    }
}

type Progress = Arc<Mutex<Writes>>;

pub(crate) struct Preferences {
    tx: Option<mpsc::SyncSender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
    shared: Shared,
    progress: Progress,
    path: PathBuf,
}

fn publish_settings(shared: &Shared, path: &Path, progress: &Progress) {
    let ticket = progress.lock().unwrap_or_else(|e| e.into_inner()).requested;
    let mut result = save_current(shared, path, || {});
    // A virus scanner may briefly deny the rename. Never loop indefinitely
    // and never relax a replacement/version check for the sake of a retry.
    if result.as_ref().is_err_and(|e| {
        matches!(
            e.kind(),
            io::ErrorKind::PermissionDenied
                | io::ErrorKind::Interrupted
                | io::ErrorKind::WouldBlock
        )
    }) {
        std::thread::sleep(Duration::from_millis(180));
        if progress.lock().unwrap_or_else(|e| e.into_inner()).requested != ticket {
            return;
        }
        result = save_current(shared, path, || {});
    }
    let mut writes = progress.lock().unwrap_or_else(|e| e.into_inner());
    writes.finish(ticket, result);
    if let PreferenceState::Failed(_, reason) = writes.state()
        && !NO_SAVE.load(Ordering::Acquire)
    {
        *SAVE_ERROR.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(crate::tf!("Настройки не сохранились. {reason}"));
    }
}

impl Preferences {
    pub(crate) fn start(store: &Shared) -> Self {
        Self::at(store, app_dir().join("config.json"))
    }
    fn at(store: &Shared, path: PathBuf) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        let shared = store.clone();
        let progress = Progress::default();
        let worker_progress = progress.clone();
        let destination = path.clone();
        let worker = std::thread::Builder::new()
            .name("fc-settings".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    let started = Instant::now();
                    while started.elapsed() < Duration::from_secs(1)
                        && rx.recv_timeout(Duration::from_millis(150)).is_ok()
                    {}
                    if !NO_SAVE.load(Ordering::Acquire) {
                        publish_settings(&shared, &destination, &worker_progress);
                    }
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            worker,
            shared: store.clone(),
            progress,
            path,
        }
    }

    pub(crate) fn request(&self) {
        let Some(tx) = &self.tx else { return };
        if NO_SAVE.load(Ordering::Acquire) {
            return;
        }
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request();
        if let Err(TrySendError::Disconnected(_)) = tx.try_send(()) {
            publish_settings(&self.shared, &self.path, &self.progress);
        }
    }

    pub(crate) fn state(&self) -> PreferenceState {
        if NO_SAVE.load(Ordering::Acquire) {
            return PreferenceState::Clean;
        }
        let writes = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        if writes.state() == PreferenceState::Pending
            && self.worker.as_ref().is_none_or(|w| w.is_finished())
        {
            return PreferenceState::Failed(
                writes.requested,
                crate::t("Служба сохранения остановлена. Повтори запись.").into(),
            );
        }
        writes.state()
    }

    pub(crate) fn stop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Preferences {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn library() -> Shared {
        Arc::new(Mutex::new(Store {
            cfg: Config::default(),
            clips: vec![Clip {
                id: "original".into(),
                title: "before".into(),
                ..Default::default()
            }],
        }))
    }
    #[test]
    fn swapping_published_video_during_staging_cannot_retire_a_draft() {
        let root = crate::live::SessionDir::new("fc-mp4-replaced").unwrap();
        let path = root.0.join("clips.json");
        let file = root.0.join("render.mp4");
        let store = library();
        std::fs::write(&file, b"render").unwrap();
        let mut clip = Clip {
            id: "0000000000000001".into(),
            source: "Редактор".into(),
            files: vec![file.to_string_lossy().into_owned()],
            src: "untouched.mkv".into(),
            ..Default::default()
        };
        clip.claim_created_file(&file).unwrap();
        let err = publish_at(&store, clip.clone(), &path, || {
            std::fs::write(&file, b"replacement").unwrap();
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ResourceBusy);
        assert!(
            store
                .lock()
                .unwrap()
                .add_clip_checked_at(clip, &path)
                .is_err()
        );
        assert_eq!(store.lock().unwrap().clips.len(), 1);
        assert!(!path.exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"replacement");
    }
    #[test]
    fn concurrent_rename_is_present_in_memory_and_committed_json() {
        let root = crate::live::SessionDir::new("fc-publish-race").unwrap();
        let path = root.0.join("clips.json");
        let store = library();
        let _: Option<Vec<Clip>> = read_user_json(&path);
        let mut passes = 0;
        publish_at(
            &store,
            Clip {
                id: "new".into(),
                ..Default::default()
            },
            &path,
            || {
                passes += 1;
                let mut edit = store
                    .try_lock()
                    .expect("UI can change a title during the flush");
                edit.clips[0].title = "updated".into();
            },
        )
        .unwrap();
        assert_eq!(passes, 2);
        let disk: Vec<Clip> = read_json(&path).unwrap();
        assert_eq!(disk, store.lock().unwrap().clips);
        assert_eq!(disk[1].title, "updated");
    }
    #[test]
    fn settings_and_library_reject_external_changes_during_staging() {
        let root = crate::live::SessionDir::new("fc-store-replaced").unwrap();
        let store = library();
        let path = root.0.join("clips.json");
        let external = r#"[{"id":"other"}]"#;
        let _: Option<Vec<Clip>> = read_user_json(&path);
        assert!(
            publish_at(
                &store,
                Clip {
                    id: "new".into(),
                    ..Default::default()
                },
                &path,
                || {
                    std::fs::write(&path, external).unwrap();
                    store.lock().unwrap().clips[0].title = "updated".into();
                }
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        assert_eq!(store.lock().unwrap().clips.len(), 1);

        let prefs = root.0.join("config.json");
        let _: Option<Value> = read_user_json(&prefs);
        save_current(&store, &prefs, || {}).unwrap();
        let other = root.0.join("incoming");
        let external = r#"{"theme":"ny_light","third_party":true}"#;
        std::fs::write(&other, external).unwrap();
        assert!(
            save_current(&store, &prefs, || {
                replace_file(&other, &prefs).unwrap();
            })
            .is_err()
        );
        assert!(store.lock().unwrap().cfg.save_config(&prefs).is_err());
        assert_eq!(std::fs::read_to_string(&prefs).unwrap(), external);
    }
    #[test]
    fn locked_publication_leaves_original_catalog_and_discards_stage() {
        let root = crate::live::SessionDir::new("fc-publish-blocked").unwrap();
        let path = root.0.join("clips.json");
        let store = library();
        std::fs::create_dir(&path).unwrap();
        assert!(publish_at(&store, Clip::default(), &path, || {}).is_err());
        assert_eq!(store.lock().unwrap().clips.len(), 1);
        assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
    }
    #[test]
    fn dirty_settings_survive_a_failed_flush_and_only_clear_on_a_successful_retry() {
        let root = crate::live::SessionDir::new("fc-prefs-dirty").unwrap();
        let path = root.0.join("config.json");
        let store = library();
        let _: Option<Value> = read_user_json(&path);
        let mut writer = Preferences::at(&store, path.clone());
        std::fs::create_dir(&path).unwrap();
        writer.request();
        let done = || {
            let since = Instant::now();
            while writer.state() == PreferenceState::Pending
                && since.elapsed() < Duration::from_secs(8)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            writer.state()
        };
        assert!(matches!(done(), PreferenceState::Failed(..)));
        std::fs::remove_dir(&path).unwrap();
        store.lock().unwrap().cfg.last_seen = 313;
        writer.request();
        assert_eq!(done(), PreferenceState::Clean);
        writer.stop();
        assert_eq!(read_json::<Value>(&path).unwrap()["last_seen"], 313);
        let mut writes = Writes::default();
        writes.request();
        writes.request();
        writes.finish(1, Ok(()));
        assert_eq!(writes.state(), PreferenceState::Pending);
    }
    #[test]
    fn cleanup_drains_pending_writes_and_cancelled_cleanup_can_save_again() {
        let root = crate::live::SessionDir::new("fc-prefs-cleanup").unwrap();
        let path = root.0.join("config.json");
        let store = library();
        let mut writer = Preferences::at(&store, path.clone());
        writer.request();
        writer.stop();
        assert!(writer.worker.is_none() && writer.tx.is_none());
        std::fs::remove_file(&path).unwrap();
        writer.request();
        drop(writer);
        assert!(!path.exists());
        let mut writer = Preferences::at(&store, path.clone());
        store.lock().unwrap().cfg.theme = "ny_dark".into();
        writer.request();
        writer.stop();
        assert_eq!(read_json::<Value>(&path).unwrap()["theme"], "ny_dark");
    }

    #[test]
    fn preference_signals_coalesce_and_cannot_revert_an_update() {
        let root = crate::live::SessionDir::new("fc-prefs-race").unwrap();
        let path = root.0.join("config.json");
        let store = library();
        let _: Option<Value> = read_user_json(&path);
        let mut writer = Preferences::at(&store, path.clone());
        for i in 0..128 {
            store.lock().unwrap().cfg.last_seen = i;
            writer.request();
        }
        writer.stop();
        assert_eq!(read_json::<Value>(&path).unwrap()["last_seen"], 127);
        assert!(!root.0.join("clips.json").exists());
        save_current(&store, &path, || {
            store.try_lock().unwrap().cfg.last_seen = 128;
        })
        .unwrap();
        assert_eq!(read_json::<Value>(&path).unwrap()["last_seen"], 128);
    }
}
