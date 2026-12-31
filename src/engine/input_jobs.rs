//! Сохранение найденных моментов и разбиение источника на части.
use super::*;
impl Engine {
    /// Без длины части запускает поиск моментов. Настройки относятся только к этой работе.
    pub fn cut_recording(&self, source: RecordingSource, cfg: store::Config, part_seconds: Option<u32>) {
        self.cut_recording_on_track(source, cfg, part_seconds, None);
    }

    pub(crate) fn cut_recording_on_track(
        &self,
        source: RecordingSource,
        cfg: store::Config,
        part_seconds: Option<u32>,
        track: Option<usize>,
    ) {
        self.start_recording(source, cfg, part_seconds, track, None);
    }

    pub(crate) fn start_recording(
        &self,
        source: RecordingSource,
        cfg: store::Config,
        part_seconds: Option<u32>,
        track: Option<usize>,
        resume: Option<Resume>,
    ) {
        self.start(move |e| {
            let report = e.run_recording(source, cfg, part_seconds, track, resume);
            e.emit(Event::ClipJobFinished(report));
        });
    }

    pub(super) fn run_recording(&self, source: RecordingSource, cfg: store::Config,
        part_seconds: Option<u32>, track: Option<usize>, resume: Option<Resume>) -> ClipReport {
        let e = self;
        #[cfg(fc_creator)]
        if let Err(message) = source.check_import() {
            e.log(message);
            return ClipReport::new(Destination::for_source(&source)).resolved(e, Err(message.into()));
        }
        if let Some(seconds) = part_seconds {
            return self.slice_report(source, &cfg, seconds);
        }
        let mut report = ClipReport::new(Destination::for_source(&source));
        let began = Instant::now();
        let work = store::tmp_dir()
            .join("recording")
            .join(format!("{:032x}", rand::random::<u128>()));
        let outcome = (|| -> Result<usize, String> {
            std::fs::create_dir_all(&work).map_err(|why| store::disk_hint(&why))?;
            let continuing = resume.is_some();
            let mut cp = checkpoint::Checkpoint::begin(&source, &cfg, track, resume)?;
            if continuing {
                e.log(crate::t("Продолжаю разбор записи с сохранённого этапа."));
            }
            let before = cp.count();
            let result = match &source {
                RecordingSource::Twitch(id) => recording::vod(e, id, &cfg, &mut cp, &work),
                RecordingSource::YouTube(url) => recording::youtube(e, url, &cfg, &mut cp, &work),
                RecordingSource::FileOrUrl(path) => {
                    recording::movie(e, path, &cfg, track, &mut cp, &work)
                }
            };
            // A resumed analysis can already own clips from an earlier run.
            report.saved = cp.count().saturating_sub(before);
            let count = result?;
            if e.stopped() {
                return Err("остановлено".into());
            }
            cp.complete()?;
            Ok(count)
        })();
        let _ = std::fs::remove_dir_all(&work);
        match &outcome {
            Ok(count) => {
                e.log(crate::tf!("Разбор завершён. Сохранено клипов: {count}."));
                crate::logo::milestones::analyzed(began.elapsed());
            }
            Err(_) if e.stopped() => {
                if checkpoint::find(&source).is_some() {
                    e.log(crate::t("Разбор остановлен. Открой эту запись и нажми «Продолжить разбор»."));
                }
            }
            Err(reason) => {
                e.log(crate::tf!("Не удалось завершить разбор. {reason}"));
            }
        }
        report.resolved(e, outcome.map(|_| ()))
    }

    pub(crate) fn slice_recording(&self, source: RecordingSource, cfg: &store::Config, seconds: u32) {
        let report = self.slice_report(source, cfg, seconds);
        self.emit(Event::ClipJobFinished(report));
    }

    fn slice_report(&self, source: RecordingSource, cfg: &store::Config, seconds: u32) -> ClipReport {
        let mut report = ClipReport::new(Destination::for_source(&source));
        let batch = format!("{:016x}", rand::random::<u64>());
        let work = store::tmp_dir().join("slice").join(&batch);
        let result = std::fs::create_dir_all(&work)
            .map_err(|err| err.to_string())
            .and_then(|_| self.slice_job(source, cfg, seconds.max(1), &batch, &work, &mut report))
            // A probe can fail before the number of parts is known.
            .map_err(|why| crate::tf!("Нарезка: {why}"));
        if let Err(err) = &result
            && !self.stopped()
        {
            self.log(err);
        }
        let _ = std::fs::remove_dir_all(&work);
        report.resolved(self, result)
    }

    fn report_slice_error(&self, report: &mut ClipReport, detail: String) {
        let reason = crate::tf!("Нарезка: {detail}");
        self.log(&reason);
        report.problem(reason);
    }

    fn slice_job(
        &self,
        source: RecordingSource,
        cfg: &store::Config,
        seconds: u32,
        batch: &str,
        work: &Path,
        report: &mut ClipReport,
    ) -> Result<(), String> {
        self.progress(crate::t("Нарезка: открываю видео"), 0.02);
        let download = |url: &str| {
            extra::download_video(url, work, cfg.quality, &self.stop, |p| {
                self.downloading(crate::t("Нарезка: скачиваю видео…"), p, 0.02, 0.33);
            })
        };
        let (file, title, login, home, page) = match source {
            RecordingSource::Twitch(id) => {
                let info = twitch::vod_info(&id)?.ok_or(crate::t("запись не найдена"))?;
                let file = work.join("source.mkv");
                self.progress(
                    if crate::kick::is_vod(&id) {
                        crate::t("Нарезка: скачиваю запись Kick")
                    } else {
                        crate::t("Нарезка: скачиваю запись Twitch")
                    },
                    0.05,
                );
                recording::download_vod(self, &id, cfg.quality, &file, info.length)?;
                (file, info.title, info.login, "Клипы", twitch::vod_page(&id))
            }
            RecordingSource::YouTube(url) => {
                let info = extra::yt_info(&url)?;
                let file = download(&url)?;
                (file, info.title, info.channel, "YouTube", url)
            }
            RecordingSource::FileOrUrl(src) if src.starts_with("http") => {
                let info = extra::yt_info(&src)?;
                let file = download(&src)?;
                let title = info.title;
                let login = title.chars().take(30).collect();
                (file, title, login, "Фильмы", src)
            }
            RecordingSource::FileOrUrl(src) => {
                let file = PathBuf::from(src);
                let title = file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(crate::t("Видео"))
                    .to_string();
                let login = title.chars().take(30).collect();
                (file, title, login, "Фильмы", String::new())
            }
        };
        let src = file.to_string_lossy();
        let recording = page
            .is_empty()
            .then(|| store::RecordingVersion::capture(&src))
            .transpose()?;
        let duration = ff::video_duration_stoppable(&src, &self.stop);
        if duration <= 0.0 {
            return Err(crate::t("не удалось определить длительность видео").into());
        }
        let total = slice_count(duration, seconds);
        let digits = total.to_string().len().max(2);
        let short_title: String = title.chars().take(70).collect();
        let login: String = login.chars().take(30).collect();
        let progress_start = if page.is_empty() { 0.02 } else { 0.35 };
        let vertical = matches!(cfg.format.as_str(), "vertical" | "both");
        let mut gpu = cfg.gpu_encode;
        let began = Instant::now();
        let mut copy = if cfg.format == "horizontal" {
            ff::SliceCopy::plan(&file, seconds, total, duration, &self.stop)
        } else {
            None
        };
        report.planned = Some(total);
        for i in 0..total {
            if self.stopped() {
                break;
            }
            if let Some(original) = &recording {
                original.verify(&src)?;
            }
            let (start, len) = slice_range(duration, seconds, i);
            let number = i + 1;
            let base = Self::output_base(cfg, "Нарезки", &login, &format!("{batch}_{number:0digits$}"));
            let horiz = if cfg.format == "vertical" {
                let keep = base.parent().unwrap_or(Path::new(".")).join("исходники");
                std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
                keep.join(format!(
                    "{}.mp4",
                    base.file_name().unwrap_or_default().to_string_lossy()
                ))
            } else {
                PathBuf::from(format!("{}.mp4", base.display()))
            };
            let vert = PathBuf::from(format!("{}_9x16.mp4", base.display()));
            let wide = store::PendingFile::video(&horiz).map_err(|e| store::disk_hint(&e))?;
            let tall = vertical
                .then(|| store::PendingFile::video(&vert))
                .transpose()
                .map_err(|e| store::disk_hint(&e))?;
            let mut last = 0.0_f64;
            let mut show_progress = |fraction: f64| {
                last = last.max(fraction);
                let done = (start + last * len) / duration;
                let elapsed = began.elapsed().as_secs_f64();
                let eta = if elapsed >= 4.0 && done > 0.01 && done < 0.999 {
                    let left = (elapsed * (1.0 - done) / done).ceil() as u64;
                    crate::tf!(" · осталось ≈ {}:{:02}", left / 60, left % 60)
                } else {
                    String::new()
                };
                self.progress(
                    crate::tf!("Нарезка: часть {number} из {total} · {:.0}%{eta}", last * 100.0),
                    progress_start + (1.0 - progress_start) * done,
                );
            };
            show_progress(0.0);
            let was_gpu = gpu;
            let result = if copy.as_ref().is_some_and(|plan| {
                plan.try_part(i, (start, len), wide.path(), &self.stop, &mut show_progress)
            }) {
                Ok(())
            } else {
                if self.stopped() {
                    break;
                }
                if copy.take().is_some() {
                    self.log(
                        crate::t("Нарезка: не удалось подтвердить точность копирования, продолжаю с перекодированием."),
                    );
                }
                ff::slice_exact(
                    &src,
                    (start, len),
                    wide.path(),
                    tall.as_ref().map(|p| (p.path(), cfg.vertical_mode.as_str())),
                    &mut gpu,
                    &self.stop,
                    &mut show_progress,
                )
            };
            if was_gpu && !gpu {
                self.log(crate::t("Нарезка: аппаратный кодировщик не принял видео, продолжаю на процессоре."));
            }
            match result {
                Ok(()) => {
                    let duration_of = |p: &store::PendingFile| {
                        ff::video_duration_stoppable(&p.path().to_string_lossy(), &self.stop)
                    };
                    let out_duration = duration_of(&wide);
                    let invalid = out_duration <= 0.0 || tall.as_ref().is_some_and(|p| duration_of(p) <= 0.0);
                    if self.stopped() {
                        break;
                    }
                    if invalid {
                        self.report_slice_error(report, crate::tf!("в части {number} нет кадров видео"));
                        continue;
                    }
                    let src = horiz.to_string_lossy().into_owned();
                    let mut files = vec![];
                    if vertical {
                        files.push(vert.to_string_lossy().into_owned());
                    }
                    if cfg.format != "vertical" {
                        files.push(src.clone());
                    }
                    show_progress(1.0);
                    let part_title = crate::tf!("Часть {number:0digits$}/{total} · {short_title}");
                    let mut part = Clip {
                        files,
                        src,
                        login: login.clone(),
                        source: "Нарезка".into(),
                        title: part_title.clone(),
                        desc: part_title,
                        duration: out_duration,
                        url: page.clone(),
                        rest: serde_json::Map::from_iter([
                            ("slice_batch".into(), batch.into()),
                            ("source_offset".into(), start.into()),
                            ("recording_duration".into(), duration.into()),
                            ("recording_quality".into(), cfg.quality.into()),
                            ("source_length".into(), len.into()),
                            (
                                "source_path".into(),
                                if page.is_empty() {
                                    file.to_string_lossy().into_owned()
                                } else {
                                    String::new()
                                }
                                .into(),
                            ),
                            ("movie".into(), (home == "Фильмы").into()),
                            ("home".into(), home.into()),
                        ]),
                        ..Default::default()
                    };
                    if let Some(original) = &recording {
                        original.verify(&file.to_string_lossy())?;
                        part.remember_recording(original);
                    }
                    if self.stopped() {
                        break;
                    }
                    // Never expose a part made from an input that changed on us.
                    // On cancellation or a failed check the staging guards clean up.
                    wide.publish_video(&horiz, tall.map(|p| (p, vert.as_path())))
                        .map_err(|e| store::disk_hint(&e))?;
                    self.add_owned_clip(part)?;
                    report.saved += 1;
                }
                Err(err) if !self.stopped() => {
                    self.report_slice_error(report, crate::tf!("часть {number} не сохранилась ({err})"))
                }
                Err(_) => break,
            }
        }
        let msg = crate::tf!("Нарезка: сохранено {} из {total}", report.saved);
        self.log(&msg);
        Ok(())
    }
}
