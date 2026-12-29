//! Import the confirmed output of one OBS request. Retrying is local and
//! cannot request another save from OBS, send a Twitch clip or change scenes.
use super::*;
use crate::{ff, studio_link::replay_file};

pub(crate) struct ImportRetry {
    path: String,
    // Source identity is only a comparison token, never claimed by FastClipper.
    original: store::OwnedMedia,
    at: Instant,
    history: History,
    seconds: u32,
    login: String,
    webcam: String,
    signal: Option<Signal>,
    prepared: Option<Clip>,
    error: String,
}

pub(super) fn import(
    e: &Engine,
    config: &Obs,
    path: &str,
    history: History,
    at: Instant,
    mut request: Replay,
) -> Result<String, String> {
    let _permit = request.permit.take();
    let signal = request.signal.take();
    let file = replay_file::open(Path::new(path), at);
    let Some((file, original)) = file.and_then(|file| {
        store::OwnedMedia::inspect(Path::new(path))
            .ok()
            .map(|proof| (file, proof))
    }) else {
        request.answer(Reply::Uncertain);
        return Err(
            crate::t("Не удалось подтвердить новый локальный файл повтора. Проверь папку OBS.").into(),
        );
    };
    // A real replay exists. Even if the local import fails, another request
    // to Twitch would duplicate a moment the streamer already saved.
    request.answer(Reply::Saved);
    let job = Box::new(ImportRetry {
        path: path.into(),
        original,
        at,
        history,
        seconds: config.seconds,
        login: if config.login.trim().is_empty() {
            "OBS".into()
        } else {
            config.login.clone()
        },
        webcam: config.source.clone(),
        signal,
        prepared: None,
        error: String::new(),
    });
    job.attempt(e, Some(file))
}

impl ImportRetry {
    fn attempt(
        mut self: Box<Self>,
        e: &Engine,
        validated: Option<std::fs::File>,
    ) -> Result<String, String> {
        match self.run(e, validated) {
            Ok(msg) => Ok(msg),
            Err(error) => {
                let msg = crate::tf!("{error} Открой «Настройки → OBS Studio» и нажми «Повторить импорт».");
                self.error = error;
                e.emit(Event::ObsImportFailed(self));
                Err(msg)
            }
        }
    }

    fn run(&mut self, e: &Engine, validated: Option<std::fs::File>) -> Result<String, String> {
        if self.prepared.is_none() {
            // Hold the original open without sharing write/delete access during the cut.
            let file = match validated {
                Some(file) => file,
                None => self.reopen()?,
            };
            self.prepare(e)?;
            drop(file);
        }
        let clip = self
            .prepared
            .as_ref()
            .ok_or(crate::t("Не удалось подготовить повтор."))?;
        if !clip.intact_outputs() {
            return Err(crate::t("Готовый файл изменён или недоступен. Проверь папку клипов.").into());
        }
        let saved = e.add_clip(clip.clone())?;
        let latest = self
            .signal
            .as_ref()
            .filter(|s| s.viewers > 0)
            .and_then(|s| crate::live::marks::Mark::latest(&saved.login, s.at));
        let preview = crate::app::prepare_clip_preview(&saved);
        if let Some(mark) = latest {
            crate::live::marks::update_clip(e, &mark);
        }
        let actual = saved.duration;
        let mut message = if actual + 0.3 < self.seconds as f64 {
            crate::tf!(
                "Сохранено {actual:.1} с из {} с. В буфере было меньше видео.",
                self.seconds
            )
        } else {
            crate::tf!("Повтор OBS добавлен в «Клипы» · {actual:.1} с")
        };
        if !preview {
            message.push_str(crate::t(" Превью будет создано при открытии библиотеки."));
        }
        // Attach the catalogue id to the message. Multiple saves and renaming by
        // speech analysis must never redirect a click to a different replay.
        e.emit(Event::ObsImported { id: saved.id.clone(), message: message.clone() });
        Ok(message)
    }

    fn reopen(&self) -> Result<std::fs::File, String> {
        let path = Path::new(&self.path);
        let file = replay_file::open(path, self.at)
            .ok_or(crate::t("Не удалось открыть оригинал. Проверь папку OBS."))?;
        if store::OwnedMedia::inspect(path).ok().as_ref() != Some(&self.original) {
            return Err(crate::t("Вместо исходного повтора найден другой файл. Импорт остановлен.").into());
        }
        Ok(file)
    }

    fn prepare(&mut self, e: &Engine) -> Result<(), String> {
        let duration = ff::video_duration_stoppable(&self.path, &e.stop);
        if !duration.is_finite() || duration <= 0.01 {
            return Err(crate::t("Не удалось прочитать повтор OBS. Проверь FFmpeg.").into());
        }
        let len = duration.min(self.seconds as f64);
        let base = Engine::output_base(&e.cfg(), "Клипы", &self.login, "OBS");
        let final_path = base.with_added_extension("mp4");
        let (staged, handle) = store::PendingFile::create(&final_path, "mp4")
            .map_err(|err| crate::tf!("Папка клипов недоступна. {}", store::disk_hint(&err)))?;
        drop(handle);
        if !ff::ok(&ff::cut_obs_replay(
            &self.path,
            duration - len,
            len,
            staged.path(),
            &e.stop,
        )) {
            return Err(crate::t("Импорт не завершён. Оригинал остался в папке OBS.").into());
        }
        let actual = ff::video_duration_stoppable(&staged.path().to_string_lossy(), &e.stop);
        if e.stopped() || !actual.is_finite() || actual <= 0. || (actual - len).abs() > 1. {
            return Err(crate::t("Проверка повтора не пройдена. Исходная запись OBS сохранена.").into());
        }
        let name = final_path.to_string_lossy().to_string();
        let now = chrono::Local::now();
        let mut clip = Clip {
            id: format!("{:016x}", rand::random::<u64>()),
            title: crate::tf!("Повтор OBS · {}", now.format("%H:%M:%S")),
            source: "OBS".into(),
            duration: actual,
            files: vec![name.clone()],
            src: name,
            login: self.login.clone(),
            created: now.format("%Y-%m-%d %H:%M").to_string(),
            ..Default::default()
        };
        clip.rest.insert(
            "obs_scenes_v1".into(),
            json!(cues(&self.history, self.at, actual)),
        );
        if !self.webcam.is_empty() {
            clip.rest
                .insert("obs_webcam_source".into(), self.webcam.clone().into());
        }
        if let Some(source) = &self.signal {
            source.stamp(&mut clip);
        }
        clip.grade = crate::score::grade(clip.score).into();
        clip.claim_staged_output(staged.path(), &final_path)
            .map_err(|_| crate::t("Не удалось подтвердить файл повтора. Оригинал остался в папке OBS."))?;
        let recorded = clip.remember_publication().is_ok();
        if let Err(err) = staged.publish_new(&final_path) {
            if recorded {
                clip.abandon_publication();
            }
            return Err(crate::tf!(
                "Не удалось сохранить повтор в папке клипов. {}",
                store::disk_hint(&err)
            ));
        }
        // If only clips.json is locked, retry publication of this exact file.
        self.prepared = Some(clip);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Imports {
    queue: VecDeque<Box<ImportRetry>>,
    overflow: usize,
    saving: Arc<AtomicBool>,
}
impl Imports {
    pub(crate) fn retain(&mut self, failed: Box<ImportRetry>) {
        if self.queue.len() >= 32 {
            self.queue.pop_front();
            self.overflow = self.overflow.saturating_add(1);
        }
        self.queue.push_back(failed);
    }
    pub(crate) fn waiting(&self) -> bool {
        !self.queue.is_empty() || self.overflow > 0
    }
    pub(crate) fn busy(&self) -> bool {
        self.saving.load(std::sync::atomic::Ordering::Acquire)
    }
    pub(crate) fn controls(&mut self, ui: &mut egui::Ui, p: &Pal, eng: &Engine, enabled: bool) {
        if self.overflow > 0 {
            w::wrap(
                ui,
                p,
                crate::tf!(
                    "Ещё {} ранних повторов не поместились в список. Их можно открыть из папки OBS.",
                    self.overflow
                ),
                w::T_HINT,
                true,
            );
            if w::button(ui, p, "Скрыть сообщение", Kind::Ghost).clicked() {
                self.overflow = 0;
            }
        }
        let Some(next) = self.queue.front() else {
            return;
        };
        let file = Path::new(&next.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        w::title(
            ui,
            p,
            crate::tf!("Повтор ждёт импорта · {}", self.queue.len()),
            w::T_TEXT,
        );
        w::wrap(ui, p, format!("{file} · {}", next.error), w::T_HINT, true);
        let mut retry = false;
        let mut dismiss = false;
        ui.horizontal_wrapped(|ui| {
            retry = w::button_dim(ui, p, "Повторить импорт", Kind::Accent, enabled, false)
                .clicked()
                && enabled;
            dismiss = w::button_dim(ui, p, "Убрать из списка", Kind::Soft, enabled, false)
                .clicked()
                && enabled;
        });
        w::wrap(
            ui,
            p,
            crate::t("Список доступен до закрытия программы. Оригиналы остаются в папке OBS."),
            w::T_HINT,
            true,
        );
        ui.separator();
        if retry {
            self.retry(eng);
        } else if dismiss {
            self.queue.pop_front();
        }
    }
    fn retry(&mut self, eng: &Engine) {
        if self.busy() {
            return;
        }
        let Some(_lease) = eng.files.processing() else {
            eng.emit(Event::Notice(Notice::Warning(
                crate::t("Хранилище занято. Повтори импорт после окончания операции.").into(),
            )));
            return;
        };
        let Some(job) = self.queue.pop_front() else {
            return;
        };
        self.saving
            .store(true, std::sync::atomic::Ordering::Release);
        let guard = SavePermit(self.saving.clone());
        eng.start(move |e| {
            let _guard = guard;
            if let Err(message) = job.attempt(&e, None) {
                e.emit(Event::Notice(Notice::Error(message)));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    #[ignore = "Uses a disposable OBS profile and FFmpeg"]
    fn replay_catalog_retry_reuses_output_and_refuses_a_replaced_original() {
        let root = store::app_dir();
        assert_eq!(std::env::var("FC_OBS_QA").as_deref(), Ok("isolated"));
        assert!(
            std::env::var_os("FC_PROFILE_DIR").is_some() && std::env::var_os("FC_TEST").is_some()
        );
        assert!(root.starts_with(std::env::temp_dir()));
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("obs-")
        );
        let catalog = root.join("clips.json");
        let source = root.join("obs-file.mkv");
        assert!(!source.exists() && !catalog.exists());
        let src = source.to_str().unwrap();
        let generate = || {
            crate::ff::run(&[
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x180:r=15:d=2",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-threads",
                "1",
                "-c:a",
                "aac",
                src,
            ])
            .status
            .success()
        };
        assert!(generate());
        let old = fs::read(src).unwrap();
        store::set_neural(false, false);
        let mut cfg = store::Config::default();
        cfg.out_dir = root.join("media").to_string_lossy().into();
        cfg.speech_title = false;
        let (tx, rx) = crossbeam_channel::unbounded();
        let eng = Engine::new(
            Arc::new(Mutex::new(store::Store { cfg, clips: vec![] })),
            tx,
        );
        let cfg = Obs {
            login: "yt:@video.creator".into(),
            seconds: 1,
            ..Default::default()
        };
        let (tx, answer) = mpsc::channel();
        fs::create_dir(&catalog).unwrap();
        let at = Instant::now();
        let err = import(&eng, &cfg, src, VecDeque::new(), at, Replay::new(Some(tx))).unwrap_err();
        assert!(err.contains("Повторить импорт"));
        assert!(matches!(answer.try_recv(), Ok(Reply::Saved)));
        assert!(eng.store.lock().unwrap().clips.is_empty());
        let job = rx
            .try_iter()
            .find_map(|e| {
                if let Event::ObsImportFailed(job) = e {
                    Some(job)
                } else {
                    None
                }
            })
            .unwrap();
        let clip = job.prepared.as_ref().unwrap().clone();
        assert!(clip.intact_outputs());
        assert!(clip.src.contains("video.creator_OBS_"));
        assert!(
            !clip
                .owned_media()
                .iter()
                .any(|e| e.path.ends_with("obs-file.mkv"))
        );
        let original = root.join("unchanged.mkv");
        fs::rename(src, &original).unwrap();
        fs::write(src, &old).unwrap();
        assert!(job.reopen().is_err());
        let mut imports = Imports::default();
        imports.retain(job);
        let lock = eng.files.exclusive().unwrap();
        imports.retry(&eng);
        assert!(imports.queue.len() == 1 && !imports.busy());
        drop(lock);
        fs::remove_dir(&catalog).unwrap();
        imports.retry(&eng);
        let deadline = Instant::now() + Duration::from_secs(30);
        while imports.busy() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!imports.busy() && imports.queue.is_empty());
        let saved = eng.store.lock().unwrap().clips.clone();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].src, clip.src);
        assert_eq!(saved[0].id, clip.id);
        assert!(saved[0].intact_outputs());
        let events: Vec<_> = rx.try_iter().collect();
        assert_eq!(events.iter().filter(|e| matches!(e, Event::ObsImported { id, .. } if id == &clip.id)).count(), 1);
        assert_eq!(
            events.iter()
                .filter(|e| matches!(e, Event::ClipAdded))
                .count(),
            1
        );
        assert!(
            !root
                .join("published")
                .join(format!("{}.json", clip.id))
                .exists()
        );
        import(&eng, &cfg, src, VecDeque::new(), at, Replay::new(None)).unwrap();
        let clips = eng.store.lock().unwrap().clips.clone();
        assert_eq!(clips.len(), 2);
        assert_ne!(clips[0].src, clips[1].src);
        assert_eq!(fs::read(src).unwrap(), old);
        assert_eq!(fs::read(original).unwrap(), old);
    }
}
