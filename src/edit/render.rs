//! Подготовка, кодирование и проверка видео до публикации.
use super::*;

impl Edit {
    /// Сохраняет клип. Работает долго, вызывать в фоне. Возвращает путь и длину итогового клипа.
    pub fn export(&self, out: &Path) -> Result<f64, String> {
        self.export_with(out, &|_| {})
    }

    /// Сохранение со строкой хода работы: её видно, пока нейросеть улучшает кадры.
    pub fn export_with(&self, out: &Path, step: &dyn Fn(String)) -> Result<f64, String> {
        // CLI принимает явный путь и при повторном прогоне заменяет прежний
        // результат только после успешной сборки. Исходники всегда защищены.
        if let Ok(existing) = out.canonicalize() {
            let inputs = std::iter::once(self.path.as_str())
                .chain(self.music.iter().map(|m| m.path.as_str()))
                .chain(self.banners.iter().map(|b| b.path.as_str()))
                .chain(self.studio.cutouts.iter().filter_map(|c| c.external()))
                .chain(self.stock.as_deref());
            if inputs
                .into_iter()
                .any(|src| Path::new(src).canonicalize().is_ok_and(|p| p == existing))
                || self
                    .studio_assets()
                    .iter()
                    .any(|src| src.canonicalize().is_ok_and(|p| p == existing))
            {
                return Err(crate::t("нельзя сохранить клип поверх исходника. Выбери другое имя.").into());
            }
        }
        self.publish_export(out, step, true, &Progress::default(), None)
    }

    pub fn export_new(&self, out: &Path, step: &dyn Fn(String)) -> Result<f64, String> {
        self.export_tracked(out, step, &Progress::default())
    }

    pub fn export_tracked(
        &self,
        out: &Path,
        step: &dyn Fn(String),
        progress: &Progress,
    ) -> Result<f64, String> {
        self.publish_export(out, step, false, progress, None)
    }

    /// Expected timeline, independent of the streams found in the output.
    /// Music on a silent source is padded to the end by graph_layers. A video
    /// overlay with sound is allowed to end before the main picture.
    pub(crate) fn export_audio_end(&self, duration: f64) -> Option<f64> {
        let speed = bounded_speed(self.speed);
        if self.has_audio || self.audible_music().is_some() {
            return Some(duration);
        }
        self.banners
            .iter()
            .enumerate()
            .filter(|(_, b)| b.video && b.sound && b.vol > 0.01 && b.t < self.span() && !self.cut_inside(b.t))
            .map(|(i, b)| {
                let length = if b.max > 0. { b.d.min(b.max) } else { b.d };
                ((self.cm(b.t) + self.shift(i) + length) / speed).min(duration)
            })
            .filter(|t| *t > 0.)
            .max_by(f64::total_cmp)
    }

    fn publish_export(
        &self,
        out: &Path,
        step: &dyn Fn(String),
        replace: bool,
        progress: &Progress,
        fragments: Option<&crate::export_queue::fragments::Workspace>,
    ) -> Result<f64, String> {
        let (pending, duration) = self.verified_export(out, step, progress, fragments, None)?;
        if replace {
            std::fs::rename(pending.path(), out)
        } else {
            pending.publish_new(out)
        }
        .map_err(|e| {
            crate::tf!(
                "не удалось записать готовое видео. {}",
                crate::store::disk_hint(&e)
            )
        })?;
        crate::logo::job_scenes::screening(out);
        Ok(duration)
    }

    /// Keep the verified file private until its new name and identity are
    /// recorded by the queue. Direct exports publish it immediately.
    pub(crate) fn verified_export(
        &self,
        out: &Path,
        step: &dyn Fn(String),
        progress: &Progress,
        fragments: Option<&crate::export_queue::fragments::Workspace>,
        attempt: Option<crate::export_queue::staging::Attempt<'_>>,
    ) -> Result<(crate::store::PendingFile, f64), String> {
        crate::diagnostics::record(format_args!(
            "Подготовка | вход={:?} выход={:?} длина={:.2}с улучшение={}",
            self.size,
            self.out_size(),
            self.out_dur(),
            self.look.sharp
        ));
        progress.check()?;
        use crate::store::{PendingFile, disk_hint};
        if !self.path.starts_with("https://")
            && !self.path.starts_with("http://")
            && !Path::new(&self.path).is_file()
        {
            return Err(crate::t("исходный файл недоступен. Проверь папку или восстанови его через историю.").into());
        }
        self.validate_overlays(&progress.stop)?;
        if let Some(music) = &self.music {
            music.validate_start()?;
        }
        if self
            .audible_music()
            .is_some_and(|(m, _, _)| !Path::new(&m.path).is_file())
        {
            return Err(crate::t("добавленное аудио недоступно. Верни или замени файл.").into());
        }
        if self.has_sdvg() && self.stock.as_ref().is_none_or(|s| !Path::new(s).is_file()) {
            return Err(crate::t("фоновое видео недоступно. Выбери его заново.").into());
        }
        let ext = out.extension().and_then(|v| v.to_str()).unwrap_or_default();
        if !crate::store::ExportFormat::ALL
            .iter()
            .any(|f| f.extension() == ext)
        {
            return Err(crate::t("Неизвестный формат экспорта").into());
        }
        let (pending, handle) = PendingFile::create(out, ext)
            .map_err(|e| crate::tf!("не удалось создать файл в папке экспорта. {}", disk_hint(&e)))?;
        if let Some(job) = attempt {
            job.track(&pending, &handle)
                .map_err(|error| crate::tf!("Не удалось записать журнал экспорта. {}", disk_hint(&error)))?;
        }
        drop(handle);
        let duration = if let Some(workspace) = fragments {
            crate::export_queue::fragments::render(self, pending.path(), workspace, progress)?
        } else {
            self.render_to(pending.path(), step, progress)?
        };
        crate::export_queue::verification::verify_final(
            pending.path(),
            duration,
            fragments.is_some(),
            self.export_audio_end(duration),
            progress,
        )?;
        progress.begin(Stage::Publish);
        progress.check()?;
        Ok((pending, duration))
    }

    pub(crate) fn check_export_length(&self) -> Result<(), &'static str> {
        let kept = self.span() - self.cut_total();
        if kept.is_finite() && kept >= 0.5 {
            return Ok(());
        }
        Err(if self.dur < 0.5 {
            crate::t("Исходник короче 0,5 с. Для экспорта добавь видео на основную дорожку или выбери более длинный ролик.")
        } else {
            crate::t("После обрезки осталось меньше 0,5 с. Расширь отрезок или сократи вырезанные участки.")
        })
    }

    /// FFmpeg запускается с -y, поэтому ему передаётся только наш временный файл.
    pub(crate) fn render_to(
        &self,
        out: &Path,
        step: &dyn Fn(String),
        progress: &Progress,
    ) -> Result<f64, String> {
        progress.check()?;
        self.check_export_length()?;
        if !SPEED_RANGE.contains(&self.speed) {
            let mut corrected = self.clone();
            corrected.speed = bounded_speed(self.speed);
            return corrected.render_to(out, step, progress);
        }
        if self.src_ss.is_none()
            && let Some(mix) = &self.studio.mix
        {
            mix.validate(self)?;
        }
        if self.look.sharp {
            // сначала отрезок вдвое чётче, потом обычная сборка из него: рамки заданы долями кадра и не съезжают
            let scratch = crate::storage::RenderWork::new()?;
            let work = &scratch.path;
            let r = crate::upscale::segment(&self.path, self.a, self.span(), work, step, progress).and_then(
                |(up, w, h)| {
                    scratch.release_upscale_frames();
                    let mut e2 = self.clone();
                    e2.look.sharp = false;
                    e2.path = up.to_string_lossy().to_string();
                    e2.size = (w, h);
                    e2.src_ss = Some(0.0);
                    step("Сохраняю клип…".into());
                    e2.render_to(out, step, progress)
                },
            );
            return r.map_err(|e| {
                if e == "остановлено" {
                    e
                } else {
                    crate::tf!("чёткость нейросетью не получилась: {e}")
                }
            });
        }
        let scratch = crate::storage::RenderWork::new()?;
        let work = &scratch.path;
        // картинки баннеров: у видео-баннера своя дорожка, у картинки — сам файл
        let imgs: Vec<Option<String>> = self.banners.iter().map(|b| Some(b.path.clone())).collect();
        crate::diagnostics::record(format_args!("Сборка фильтров редактора"));
        let extra = self.studio.needs_frames() || !self.studio.privacy.areas.is_empty();
        progress.begin(if extra { Stage::Assemble } else { Stage::Prepare });
        let report = |i: usize, n: usize| {
            progress.frames(i.min(u32::MAX as usize) as u32, n.min(u32::MAX as usize) as u32)
        };
        let studio = studio::render::Export {
            work,
            stop: &progress.stop,
            step,
            frames: &report,
        };
        let (mut graph, inputs, amap) = self.graph_layers(&imgs, studio, Some(progress))?;
        let fragment = progress.fragment();
        let dur = fragment
            .map(|part| part.frames as f64 / 30.)
            .unwrap_or_else(|| self.out_dur());
        let target = self.output.size(self.out_size());
        if let Some(part) = fragment {
            // Keep at least one second of preroll before the fps filter. Only
            // the planned half-open frame interval is written to the fragment.
            graph += &format!(
                ";[v]trim=start_frame={}:end_frame={},setpts=N/(30*TB)[slice]",
                part.preroll,
                part.preroll + part.frames
            );
        }
        let video = if fragment.is_some() { "[slice]" } else { "[v]" };
        let video = if target != self.out_size() {
            graph += &format!(
                ";{video}scale={}:{}:flags=lanczos,setsar=1[resized]",
                target.0, target.1
            );
            "[resized]"
        } else {
            video
        };
        let gf = work.join("graph.txt");
        if let Err(e) = std::fs::write(&gf, &graph) {
            return Err(crate::store::disk_hint(&e));
        }
        let workers = crate::performance::threads().clamp(1, 4).to_string();
        let mut head: Vec<String> = vec![
            "-filter_complex_threads".into(),
            workers.clone(),
            "-threads:v".into(),
            workers,
        ];
        let seek = self.src_ss.unwrap_or(self.a);
        // A zero input seek discards the AAC priming packet on some MP4 files.
        if seek > 0.0000005 {
            head.extend(["-ss".into(), format!("{seek:.6}")]);
        }
        head.extend([
            "-t".into(),
            format!("{:.6}", self.span()),
            "-i".into(),
            self.path.clone(),
        ]);
        head.extend(inputs);
        let selected = if progress.gpu_allowed() {
            ff::compat_export_encoder(target, &progress.stop)
        } else {
            None
        };
        let (mut alternate, compatibility_args) = match selected {
            Some((exe, args)) => (Some(exe), Some(args)),
            None => (None, None),
        };
        let tail_for = |gpu: bool| -> (Vec<String>, bool) {
            let (v, used) = if let Some(args) = compatibility_args.as_ref().filter(|_| gpu) {
                let mut args = args.clone();
                if let Some(q) = args.iter().position(|v| v == "-cq") {
                    args[q + 1] = self.output.quality.crf().to_string();
                }
                (args, true)
            } else {
                ff::video_args(self.output.quality.crf(), false, gpu && progress.gpu_allowed())
            };
            let mut t = ["-map", video].map(String::from).to_vec();
            if fragment.is_none() {
                t.extend(["-map", &amap].map(String::from));
                t.extend(ff::EXPORT_AAC.map(String::from));
            } else {
                t.push("-an".into());
            }
            t.extend(["-t".to_string(), format!("{dur:.6}")]);
            t.extend(v);
            if !out.extension().is_some_and(|ext| ext == "mkv") {
                t.extend(["-movflags", "+faststart"].map(String::from));
            }
            t.push(out.to_string_lossy().into_owned());
            (t, used)
        };
        crate::diagnostics::record(format_args!("Выбор ускорения и кодировщика"));
        // The compatibility binary's OpenCL filters are not assumed to be available.
        let plan = if !progress.gpu_allowed() {
            acceleration::Plan::default()
        } else if alternate.is_some() {
            acceleration::Plan {
                opencl: false,
                encoder: true,
            }
        } else {
            acceleration::plan(self.out_size(), dur, &graph, progress)
        };
        let (mut tail, mut on_gpu) = tail_for(plan.encoder);
        let mut opencl = plan.opencl;
        let accelerated = work.join("graph-opencl.txt");
        if opencl {
            let graph_gpu = acceleration::accelerate(&graph, self.out_size());
            opencl = graph_gpu != graph && std::fs::write(&accelerated, graph_gpu).is_ok();
        }
        let ready =
            |r: &std::process::Output| ff::ok(r) && out.metadata().is_ok_and(|m| m.is_file() && m.len() > 0);
        let mut last = String::new();
        let mut ok = false;
        crate::diagnostics::record(format_args!(
            "Монтаж | фон={} баннеров={} сцен={} субтитров={} размытий={} музыка={} скорость={:.2}",
            self.has_sdvg(),
            self.banners.len(),
            self.scenes.len(),
            self.subs.len(),
            self.blurs.len(),
            self.music.is_some(),
            self.speed
        ));
        let stop_retry = |r: &std::process::Output| {
            !progress.can_retry_startup() || ff::stalled(r) || ff::memory_error(r.status.code(), &r.stderr)
        };
        // цепочку отдаём файлом: в командной строке Windows длинная не помещается; старый ffmpeg знает другой ключ
        for way in [
            vec!["-/filter_complex".to_string(), gf.to_string_lossy().into()],
            vec!["-filter_complex_script".into(), gf.to_string_lossy().into()],
            vec!["-filter_complex".into(), graph.clone()],
        ] {
            let option_error = |r: &std::process::Output| graph_option_unsupported(&way[0], &r.stderr);
            let mut args = head.clone();
            args.extend(way.clone());
            args.extend(tail.clone());
            if progress.cancelled() {
                break;
            }
            let mut r = if opencl && way[0] != "-filter_complex" {
                let mut hw = acceleration::DEVICE.map(String::from).to_vec();
                hw.extend(head.clone());
                hw.extend([way[0].clone(), accelerated.to_string_lossy().into_owned()]);
                hw.extend(tail.clone());
                let result = progress.ffmpeg(Stage::Encode, dur, &hw);
                if ready(&result) || stop_retry(&result) || option_error(&result) {
                    result
                } else {
                    opencl = false;
                    progress.ffmpeg(Stage::Encode, dur, &args)
                }
            } else {
                progress.ffmpeg_with(alternate.as_deref(), Stage::Encode, dur, &args)
            };
            if progress.cancelled() {
                break;
            }
            // видеокарта не справилась: тот же клип на процессоре
            let retry_hardware = !ff::stalled(&r)
                && !ff::memory_error(r.status.code(), &r.stderr)
                && (progress.can_retry_startup()
                    || (progress.can_retry_hardware_init() && ff::known_hardware_init_failure(&r.stderr)));
            if on_gpu && !ready(&r) && retry_hardware && !option_error(&r) {
                crate::diagnostics::record(format_args!("Ошибка аппаратного экспорта, повтор на CPU"));
                step("Аппаратный кодировщик не запустился. Сохраняю на процессоре…".into());
                on_gpu = false;
                progress.allow_gpu(false);
                alternate = None;
                tail = tail_for(false).0;
                let mut args = head.clone();
                args.extend(way.clone());
                args.extend(tail.clone());
                r = progress.ffmpeg(Stage::Encode, dur, &args);
            }
            if ready(&r) {
                ok = true;
                break;
            }
            if ff::stalled(&r) {
                last = crate::t("Экспорт остановлен. За 5 минут FFmpeg не продвинулся ни на кадр. Подробности в журнале работы.").into();
                break;
            }
            if ff::memory_error(r.status.code(), &r.stderr) {
                crate::diagnostics::record(format_args!(
                    "FFmpeg | ошибка выделения памяти | {:.1}%",
                    progress.snapshot().fraction * 100.
                ));
                last = crate::t("FFmpeg не смог выделить память. Закрой тяжёлые программы и попробуй сохранить короткий отрезок. Подробности в журнале работы.").into();
                break;
            }
            last = export_error(&r.stderr);
            // другой ключ пробуем, только если ffmpeg не узнал этот; настоящая ошибка повторится и с другим ключом
            if stop_retry(&r) || !option_error(&r) {
                break;
            }
        }
        progress.check()?;
        if ok {
            Ok(dur)
        } else {
            Err(if last.is_empty() {
                crate::t("видео не удалось обработать").into()
            } else {
                last
            })
        }
    }
}
