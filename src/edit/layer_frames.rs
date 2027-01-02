//! Создание кадров для надписей, субтитров и анимированных баннеров.
use super::*;

impl Edit {
    /// Смежные дорожки надписей объединяем в один прозрачный кадр.
    pub(super) fn text_layer(
        &self,
        ow: u32,
        oh: u32,
        texts: &[&Text],
        states: &[Option<TextSt>],
    ) -> RgbaImage {
        let mut layer = RgbaImage::new(ow, oh);
        for (&t, st) in texts.iter().zip(states) {
            let Some(st) = st else { continue };
            let Some(mut im) = t.overlay_image(ow, oh, *st) else {
                continue;
            };
            let (x, y, w, h) = t.placement((ow, oh), im.dimensions(), *st);
            if im.dimensions() != (w, h) {
                im = image::imageops::resize(&im, w, h, image::imageops::FilterType::Triangle);
            }
            if st.alpha < 0.995 {
                for px in im.pixels_mut() {
                    px[3] = (px[3] as f32 * st.alpha.max(0.0)).round() as u8;
                }
            }
            image::imageops::overlay(&mut layer, &im, x, y);
        }
        layer
    }

    /// Надписи для ffmpeg: кадры состояний и список «какой кадр сколько идёт». late переводит секунду отрезка во время клипа с остановками.
    pub(super) fn text_frames(
        &self,
        work: &Path,
        ow: u32,
        oh: u32,
        total: f64,
        late: &dyn Fn(f64) -> f64,
        tracks: &[usize],
    ) -> Result<Option<PathBuf>, String> {
        let Some(&group) = tracks.first() else {
            return Ok(None);
        };
        let texts: Vec<_> = tracks.iter().map(|&i| &self.texts[i]).collect();
        let frames = (total * 30.0).round().max(1.0) as i64;
        let windows: Vec<_> = texts
            .iter()
            .map(|t| {
                let length = t.chat.as_ref().zip(self.reel.as_ref())
                    .map(|(chat, reel)| chat.length_on(self.a + t.at, Some(reel)))
                    .or(t.length);
                let (start, end) = visible_interval(t.at, length, self.span())?;
                let (start, end) = (late(start), late(end).min(total));
                (start < end).then_some((start, end))
            })
            .collect();
        if windows.iter().all(Option::is_none) {
            return Ok(None);
        }
        let schedules: Vec<_> = texts.iter().map(|t|
            t.chat.as_ref().map(|g| g.schedule_on(t.at, self, late))
        ).collect();
        let mut files = HashMap::<Vec<_>, String>::new();
        let mut seq: Vec<(String, i64)> = vec![];
        for f in 0..frames {
            let tt = f as f64 / 30.0;
            let states: Vec<Option<TextSt>> = texts
                .iter()
                .zip(&windows)
                .enumerate()
                .map(|(k, (t, window))| {
                    let (start, end) = (*window)?;
                    if tt + 1e-8 < start || tt + 1e-8 >= end {
                        return None;
                    }
                    let elapsed = (tt - start).max(0.) + (-t.at).max(0.);
                    let mut st = t.state(elapsed, end - start + (-t.at).max(0.))?;
                    if let Some(schedule) = &schedules[k] {
                        st.chat_mask = schedule.mask(tt)?;
                    }
                    Some(self.studio.label(tracks[k], elapsed, st))
                })
                .collect();
            let key: Vec<_> =
                states.iter().map(|s| s.map(|x| x.key())).collect();
            let path = match files.get(&key) {
                Some(p) => p.clone(),
                None => {
                    let path = work.join(format!("txt{group}_{}.png", files.len()));
                    self.text_layer(ow, oh, &texts, &states)
                        .save(&path)
                        .map_err(|e| crate::tf!("Не удалось сохранить слой надписей: {e}"))?;
                    let p = format!("txt{group}_{}.png", files.len());
                    files.insert(key, p.clone());
                    p
                }
            };
            match seq.last_mut() {
                Some(l) if l.0 == path => l.1 += 1,
                _ => seq.push((path, 1)),
            }
        }
        let list = work.join(format!("texts{group}.txt"));
        // Без явной частоты PNG получают шкалу 25 fps и могут сдвинуть
        // появление и исчезновение надписи на один кадр. Микросекунды
        // считаем от начала, чтобы не копить погрешность коротких кадров.
        let mut text = String::from("ffconcat version 1.0\n");
        let (mut count, mut prev_us) = (0_i64, 0_i64);
        for (p, n) in &seq {
            count += *n;
            let us = (count * 1_000_000 + 15) / 30;
            text += &format!(
                "file '{p}'\noption framerate 30\nduration {:.6}\n",
                (us - prev_us) as f64 / 1e6
            );
            prev_us = us;
        }
        text += &format!(
            "file '{}'\noption framerate 30\n",
            seq.last().ok_or(crate::t("Не удалось собрать кадры надписей"))?.0
        );
        std::fs::write(&list, text).map_err(|e| {
            crate::tf!(
                "Не удалось записать список кадров надписей. {}",
                crate::store::disk_hint(&e)
            )
        })?;
        Ok(Some(list))
    }

    /// Субтитры для ffmpeg: картинки состояний и список «какая картинка сколько кадров идёт».
    pub(super) fn sub_frames(
        &self,
        work: &Path,
        ow: u32,
        total: f64,
        late: &dyn Fn(f64) -> f64,
        report: &dyn Fn(u32, u32) -> Result<(), String>,
    ) -> Result<Option<PathBuf>, String> {
        let frames = (total * 30.0).round().max(1.0) as i64;
        let items = self.caption_runs(total, frames, late);
        if items.is_empty() {
            return Ok(None);
        }
        let font = paint::font(&self.sub.font).ok_or(crate::t("Не найден шрифт для субтитров."))?;
        let (cuts, pauses) = (self.cuts(), self.mapped_pauses());
        let mut seq: Vec<(String, i64)> = vec![];
        // Each phrase has a small set of distinct animation states. Keep only
        // those in the active phrase instead of scanning all prior frames.
        let mut files = std::collections::HashMap::<_, String>::new();
        let mut next_file = 0usize;
        let count = items
            .iter()
            .map(|run| run.end - run.start)
            .sum::<i64>()
            .min(i64::from(u32::MAX)) as u32;
        let mut rendered = 0u32;
        report(0, count)?;
        let empty = work.join("sub_empty.png");
        RgbaImage::new(ow, self.sub_strip_h(ow))
            .save(&empty)
            .map_err(|e| crate::tf!("Не удалось подготовить слой субтитров: {e}"))?;
        let put = |seq: &mut Vec<(String, i64)>, p: &str, n: i64| {
            if n > 0 {
                match seq.last_mut() {
                    Some(l) if l.0 == p => l.1 += n,
                    _ => seq.push((p.to_string(), n)),
                }
            }
        };
        let mut cur = 0i64;
        for caption_timing::Run {
            start: f0,
            end: f1,
            index: pi,
        } in items
        {
            put(&mut seq, &empty.to_string_lossy(), f0 - cur);
            let p = &self.subs[pi];
            let text = self.sub_text(p);
            if text.trim().is_empty() {
                put(&mut seq, &empty.to_string_lossy(), f1 - f0);
                rendered = rendered.saturating_add((f1 - f0).min(i64::from(u32::MAX)) as u32);
                report(rendered, count)?;
                cur = f1;
                continue;
            }
            let plan = self.caption_plan(&font, &text, ow).ok_or_else(|| {
                crate::tf!(
                    "Фраза №{} не помещается в кадре. Раздели её на несколько реплик или уменьши отступы.",
                    pi + 1
                )
            })?;
            files.clear();
            for f in f0..f1 {
                // Resume a covered cue at its original age, including across
                // a trim, a cut or a frozen video frame during a banner.
                let source = studio::render::original_time(f as f64 / 30., self.a, &cuts, &pauses);
                let mut st = self.sub_state(p, Some((source - p.t0).max(0.)));
                if f1 - f0 == 1 && (st.alpha == 0. || st.chars == 0) {
                    st = self.sub_state(p, None);
                }
                let path = match files.entry(st.key()) {
                    std::collections::hash_map::Entry::Occupied(x) => x.into_mut(),
                    std::collections::hash_map::Entry::Vacant(x) => {
                        let path = work.join(format!("sub{next_file}.png"));
                        next_file += 1;
                        self.paint_caption(&font, &plan, ow, st, p.speaker)
                            .save(&path)
                            .map_err(|e| crate::tf!("Не удалось сохранить кадр субтитров: {e}"))?;
                        x.insert(path.to_string_lossy().into_owned())
                    }
                };
                put(&mut seq, path, 1);
                rendered = rendered.saturating_add(1);
                report(rendered, count)?;
            }
            cur = f1;
        }
        put(&mut seq, &empty.to_string_lossy(), frames - cur);
        let list = work.join("subs.txt");
        let mut text = String::from("ffconcat version 1.0\n");
        // PNG streams otherwise default to 25 fps. Derive durations from
        // absolute frame boundaries so single-frame cues cannot drift away.
        let (mut count, mut prev_us) = (0_i64, 0_i64);
        for (p, n) in &seq {
            let name = Path::new(p)
                .file_name()
                .ok_or(crate::t("Нет имени кадра субтитров"))?
                .to_string_lossy()
                .to_string();
            count += *n;
            let us = (count * 1_000_000 + 15) / 30;
            text += &format!(
                "file '{name}'\noption framerate 30\nduration {:.6}\n",
                (us - prev_us) as f64 / 1e6
            );
            prev_us = us;
        }
        text += &format!(
            "file '{}'\noption framerate 30\n",
            Path::new(&seq.last().ok_or(crate::t("Не удалось собрать кадры субтитров"))?.0)
                .file_name()
                .ok_or(crate::t("Нет имени последнего кадра субтитров"))?
                .to_string_lossy()
        );
        std::fs::write(&list, text).map_err(|e| {
            crate::tf!(
                "Не удалось записать список кадров субтитров. {}",
                crate::store::disk_hint(&e)
            )
        })?;
        Ok(Some(list))
    }

    /// Кадры «Выскакивает» для картинки-баннера: первые SLIDE секунд картинка растёт с отскоком и проявляется,
    /// дальше стоит целиком. Возвращает список для concat.
    pub(super) fn pop_frames(
        work: &Path,
        k: usize,
        img: &str,
        bw: u32,
        bh: u32,
        d: f64,
        out: bool,
    ) -> Option<std::path::PathBuf> {
        let src = image::open(img).ok()?.to_rgba8();
        let full = image::imageops::resize(&src, bw.max(2), bh.max(2), image::imageops::FilterType::Triangle);
        let n = (SLIDE * 30.0).ceil() as usize;
        let mut text = String::from("ffconcat version 1.0\n");
        for i in 0..n {
            let (_, _, a, s) = banner_in("Выскакивает", i as f64 / 30.0);
            let sw = ((bw as f64 * s).round() as u32).max(2);
            let sh = ((bh as f64 * s).round() as u32).max(2);
            let small = image::imageops::resize(&src, sw, sh, image::imageops::FilterType::Triangle);
            let mut canvas = image::RgbaImage::new(bw.max(2), bh.max(2));
            let ox = (bw as i64 - sw as i64) / 2;
            let oy = (bh as i64 - sh as i64) / 2;
            image::imageops::overlay(&mut canvas, &small, ox, oy);
            for px in canvas.pixels_mut() {
                px.0[3] = (px.0[3] as f64 * a) as u8;
            }
            let f = work.join(format!("pop{k}_{i:03}.png"));
            canvas.save(&f).ok()?;
            text += &format!(
                "file '{}'\nduration {:.5}\n",
                f.file_name()?.to_string_lossy(),
                1.0 / 30.0
            );
        }
        let f = work.join(format!("pop{k}_full.png"));
        full.save(&f).ok()?;
        let name = f.file_name()?.to_string_lossy().to_string();
        if out && d > 2.0 * n as f64 / 30.0 + 0.1 {
            // уход: те же кадры в обратном порядке в самом конце
            text += &format!(
                "file '{name}'\nduration {:.3}\n",
                (d - 2.0 * n as f64 / 30.0).max(0.1)
            );
            for i in (0..n).rev() {
                text += &format!("file 'pop{k}_{i:03}.png'\nduration {:.5}\n", 1.0 / 30.0);
            }
            text += &format!("file 'pop{k}_000.png'\n");
        } else {
            text += &format!(
                "file '{name}'\nduration {:.3}\nfile '{name}'\n",
                (d - n as f64 / 30.0).max(0.1)
            );
        }
        let list = work.join(format!("pop{k}.txt"));
        std::fs::write(&list, text).ok()?;
        Some(list)
    }
}
