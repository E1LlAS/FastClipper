//! Сбор клипов зрителей и загрузка одного клипа по ссылке.
use super::*;
impl Engine {
    // ----- готовые клипы -----

    pub fn fetch_ready(&self, logins: Vec<String>) {
        self.start(move |engine| {
            let mut report = ClipReport::new(Destination::Clips);
            let result = engine.ready_job(logins, &mut report);
            report.finish(&engine, result);
        });
    }

    fn ready_job(&self, logins: Vec<String>, report: &mut ClipReport) -> Result<(), String> {
        let cfg = self.cfg();
        // сервер клипов уже не ответил у прошлого стримера: следующего проверяем одним клипом, а не всем списком
        let mut down: Option<String> = None;
        let all = logins.len();
        for (li, login) in logins.into_iter().enumerate() {
            if self.stopped() {
                return Ok(());
            }
            self.progress(crate::tf!("{login}: ищу самые просматриваемые клипы"), 0.0);
            let clips = match twitch::top_clips(&login, &cfg.ready_period, cfg.ready_top) {
                Ok(c) => c,
                Err(err) => {
                    let problem = crate::tf!("{login}: не получилось собрать клипы зрителей ({err})");
                    self.log(&problem);
                    report.problem(problem);
                    continue;
                }
            };
            let known: HashSet<String> = self
                .store
                .lock()
                .unwrap()
                .clips
                .iter()
                .map(|c| c.slug.clone())
                .collect();
            let clips: Vec<_> = clips.into_iter().filter(|c| !known.contains(&c.slug)).collect();
            if clips.is_empty() {
                self.log(crate::tf!("{login}: новых клипов зрителей нет"));
                continue;
            }
            let work = crate::live::SessionDir::new("viewers")?;
            let mut scored = vec![];
            let total = clips.len();
            // сетевые сбои подряд: род причины и (название клипа, причина); строки о них пишем, только если дело не в сервере
            let mut streak_key = String::new();
            let mut held: Vec<(String, String)> = vec![];
            let mut gave_up = false;
            for (i, c) in clips.into_iter().enumerate() {
                if self.stopped() {
                    // остановили посреди сбора: скачанное во временной папке больше не нужно
                    return Ok(());
                }
                self.progress(
                    crate::tf!("{login}: смотрю клип {} из {total}", i + 1),
                    0.95 * i as f64 / total as f64,
                );
                // Two slugs may have the same first 40 characters. The
                // channel-local ordinal is unique for this temporary batch.
                let path = work.0.join(format!("{i}.mp4"));
                let dl = twitch::clip_download_url_q(&c.slug, cfg.ready_quality)
                    .and_then(|u| twitch::download(&u, &path, Some(&self.stop), |_| {}));
                if let Err(err) = dl {
                    if !self.stopped() {
                        report.problem(crate::tf!("{login}: не удалось скачать клип ({err})"));
                    }
                    if self.stopped() {
                        continue;
                    }
                    let title: String = c.title.chars().take(30).collect();
                    let Some(short) = net_fail(&err) else {
                        self.log(crate::tf!("{login}: клип «{title}» не скачался ({err})"));
                        continue;
                    };
                    let key = net_key(&short);
                    if streak_key != key {
                        for (t, why) in held.drain(..) {
                            self.log(crate::tf!("{login}: клип «{t}» не скачался ({why})"));
                        }
                        streak_key = key;
                    }
                    held.push((title, short.clone()));
                    if down.is_some() {
                        // второй стример подряд с той же бедой: дальше ждать нечего
                        let left = all - li - 1;
                        let tail = if left > 0 {
                            crate::tf!(" Остальных стримеров ({left}) пропускаю.")
                        } else {
                            String::new()
                        };
                        self.log(crate::tf!(
                            "{login}: клипы зрителей по-прежнему не скачиваются ({short}). Остановил.{tail}"
                        ));
                        return Err(crate::t("Клипы зрителей не скачались. Сервер клипов недоступен.").into());
                    }
                    if held.len() >= 3 {
                        self.log(crate::tf!("{login}: клипы зрителей не скачиваются, сервер клипов недоступен ({short}). Остановил, чтобы не ждать впустую. {}.", crate::twitch::net_hint()));
                        down = Some(short);
                        gave_up = true;
                        break;
                    }
                    continue;
                }
                // скачалось: сервер жив, прежние сбои были случайными
                down = None;
                for (t, why) in held.drain(..) {
                    self.log(crate::tf!("{login}: клип «{t}» не скачался ({why})"));
                }
                let lv = ff::levels(&path.to_string_lossy(), None, None, Some(&self.stop), |_| {});
                let age = chrono::DateTime::parse_from_rfc3339(&c.created)
                    .map(|t| {
                        (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 3600.0
                    })
                    .unwrap_or(24.0);
                let (sc, why) =
                    score::score_ready_clip(c.views, age, c.duration, &c.title, &c.stream_title, &lv);
                scored.push((sc, why, c, path, None));
            }
            if !gave_up {
                for (t, why) in held.drain(..) {
                    self.log(crate::tf!("{login}: клип «{t}» не скачался ({why})"));
                }
            }
            if self.stopped() {
                return Ok(());
            }
            if gave_up && scored.is_empty() {
                continue;
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0));
            shortlist::review_viewers(self, &cfg, &mut scored);
            let mut kept = 0;
            let n = scored.len();
            let want = scored
                .iter()
                .filter(|s| s.0 >= cfg.ready_min as i32)
                .count()
                .min(cfg.ready_keep as usize);
            for (sc, why, c, path, neural_review) in scored {
                if kept >= cfg.ready_keep as usize || sc < cfg.ready_min as i32 {
                    continue;
                }
                // «Стоп» во время сохранения: уже сохранённые клипы остаются, остальные не делаем
                if self.stopped() {
                    break;
                }
                self.progress(
                    crate::tf!("{login}: сохраняю клип {} из {want}", kept + 1),
                    0.95 + 0.05 * kept as f64 / want.max(1) as f64,
                );
                let tag = format!("{}_{sc}", crate::kick::file_tag(&c.created, &c.slug));
                match self.save_clip(
                    &path.to_string_lossy(),
                    &self.out_base("Клипы", &login, &store::safe_name(&tag)),
                    None,
                    None,
                ) {
                    Ok((files, src)) => {
                        let desc = extra::describe(&login, &login, &c.game, &c.title, &c.slug);
                        let mut clip = Clip {
                            files,
                            src,
                            desc,
                            login: login.clone(),
                            source: "Клип зрителей".into(),
                            neural_review,
                            title: c.title.clone(),
                            duration: c.duration.round(),
                            score: sc,
                            why,
                            slug: c.slug.clone(),
                            url: c.url.clone(),
                            ..Default::default()
                        };
                        add_viewer_time(&mut clip, &c);
                        clip.rest.insert("views".into(), c.views.into());
                        if let Ok(meta) = path.metadata() {
                            clip.rest.insert("download_bytes".into(), meta.len().into());
                        }
                        self.add_owned_clip(clip).inspect_err(|error| self.log(error))?;
                        report.saved += 1;
                        kept += 1;
                    }
                    Err(err) => {
                        let message = crate::tf!("{login}: клип не сохранился ({err})");
                        self.log(&message);
                        report.problem(message);
                    }
                }
            }
            if self.stopped() {
                self.log(crate::tf!("{login}: остановлено, клипов зрителей сохранено {kept}"));
                return Ok(());
            }
            self.log(crate::tf!("{login}: из {n} клипов зрителей оставил {kept} лучших"));
        }
        if down.is_some() {
            return Err(crate::t("Клипы зрителей не скачались. Сервер клипов недоступен.").into());
        }
        Ok(())
    }
    /// Готовый клип Twitch по ссылке: скачивается и попадает в список, дальше его можно открыть в редакторе.
    pub fn add_twitch_clip(&self, slug: String) {
        self.start(move |engine| {
            let mut report = ClipReport::new(Destination::Clips);
            let result = engine.clip_link_job(slug, &mut report);
            if let Err(reason) = &result
                && !engine.stopped()
            {
                engine.log(reason);
            }
            report.finish(&engine, result);
        });
    }

    fn clip_link_job(&self, slug: String, report: &mut ClipReport) -> Result<(), String> {
        let site = crate::kick::clip_site(&slug);
        self.progress(crate::tf!("Клип {site}: узнаю, что это за клип"), 0.05);
        let (c, login) = twitch::clip_info(&slug)
            .map_err(|why| crate::tf!("Клип {site} не открылся. {why}"))?
            .ok_or_else(|| crate::tf!("Клип {site} не найден. Проверь ссылку."))?;
        if self
            .store
            .lock()
            .unwrap()
            .clips
            .iter()
            .any(|clip| clip.slug == c.slug)
        {
            self.log(crate::tf!(
                "Клип «{}» уже есть в списке.",
                c.title.chars().take(40).collect::<String>()
            ));
            report.outcome = Outcome::AlreadyPresent;
            return Ok(());
        }
        if self.stopped() {
            return Ok(());
        }
        let work = crate::live::SessionDir::new("cliplink")?;
        let path = work.0.join("clip.mp4");
        self.progress(crate::tf!("Клип {site}: скачиваю"), 0.1);
        let url =
            twitch::clip_download_url(&c.slug).map_err(|why| crate::tf!("Клип {site} не скачался. {why}"))?;
        twitch::download(&url, &path, Some(&self.stop), |p| {
            self.progress(crate::tf!("Клип {site}: скачиваю {:.0}%", p * 100.0), 0.1 + 0.7 * p)
        })
        .map_err(|why| crate::tf!("Клип {site} не скачался. {why}"))?;
        if self.stopped() {
            return Ok(());
        }
        self.progress(crate::tf!("Клип {site}: сохраняю"), 0.85);
        let tag = crate::kick::file_tag(&c.created, &c.slug);
        let (files, src) = Self::save_clip_with_config(
            &self.cfg(),
            &path.to_string_lossy(),
            &self.out_base("Клипы", &login, &store::safe_name(&tag)),
            (None, None),
            Some(&self.stop),
        )
        .map_err(|why| crate::tf!("Клип {site} не сохранился. {why}"))?;
        let desc = extra::describe(&login, &login, &c.game, &c.title, &c.slug);
        // клип по ссылке оценивается так же, как собранные клипы зрителей: раньше у него стоял ноль
        let lv = ff::levels(&src, None, None, Some(&self.stop), |_| {});
        let age = chrono::DateTime::parse_from_rfc3339(&c.created)
            .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 3600.0)
            .unwrap_or(24.0);
        let (sc, why) = score::score_ready_clip(c.views, age, c.duration, &c.title, &c.stream_title, &lv);
        let mut clip = Clip {
            files,
            src,
            desc,
            login: login.clone(),
            source: "Клип зрителей".into(),
            title: c.title.clone(),
            duration: c.duration.round(),
            score: sc,
            why,
            slug: c.slug.clone(),
            url: c.url.clone(),
            ..Default::default()
        };
        add_viewer_time(&mut clip, &c);
        clip.rest.insert("views".into(), c.views.into());
        if let Ok(meta) = path.metadata() {
            clip.rest.insert("download_bytes".into(), meta.len().into());
        }
        if self.stopped() {
            for f in clip.files.iter().chain(std::iter::once(&clip.src)) {
                let _ = std::fs::remove_file(f);
            }

            return Ok(());
        }
        self.add_owned_clip(clip)?;
        report.saved = 1;
        self.log(crate::tf!(
            "{login}: клип «{}» добавлен по ссылке",
            c.title.chars().take(40).collect::<String>()
        ));
        Ok(())
    }
}
