//! FC_TEST_CINEMA задаёт папку с тестовыми видео S01E01 и S01E02.
//! Только FC_TEST_CINEMA_REMOTE дополнительно открывает три коротких отрывка.
use super::*;

impl App {
    pub(crate) fn test_cinema_waiting(&self) -> bool {
        let c = &self.cinema;
        c.search_job.is_some()
            || c.details_job.is_some()
            || c.offer_job.is_some()
            || c.scan.is_some()
            || c.preview.waiting()
            || !c.covers.jobs.is_empty()
            || self.eng.is_busy()
    }
    pub(crate) fn test_cinema(&mut self, ctx: &egui::Context, step: u8, log: &mut Vec<String>) {
        let Some(root) = std::env::var_os("FC_TEST_CINEMA").map(PathBuf::from) else {
            return;
        };
        if step == 0 || step == 10 || step == 14 {
            self.go_tab(VIDEO_TAB, self.now());
        }
        if step == 0 && std::env::var_os("FC_TEST_CINEMA_REMOTE").is_some() {
            let Some(sandbox) = std::env::var_os("FC_TEST").map(PathBuf::from) else {
                return;
            };
            self.eng.store.lock().unwrap().cfg.out_dir =
                sandbox.join("short-samples").to_string_lossy().to_string();
        }
        let ui = &mut self.cinema;
        let ed = &mut self.editor;
        if !ui.error.is_empty() {
            log.push(ui.error.clone());
        }
        if matches!(step, 6..=10 | 14 | 16) {
            ed.remember_episode(true);
            if let Some(key) = ed.cinema_key()
                && let Some(t) = ed.shelf.get(&key.id)
                && let Some(e) = t.get(key.number)
            {
                log.push(format!(
                    "step {step} {} {:.2} / {:.2} s, voice {:?} / {} {} · {}",
                    key.number.stamp(),
                    e.position,
                    ed.e.dur,
                    e.voice,
                    ed.voices.len(),
                    t.voice,
                    e.online.as_ref().map(|o| o.label()).unwrap_or_default()
                ));
            } else {
                log.push(format!("step {step}: no editor source"))
            }
        }
        match step {
            0 => ui.visible = true,
            1 => ui.search(ctx, "Interstellar".into()),
            2 => {
                if let Some(t) = ui.results.as_ref().and_then(|r| r.first()).cloned() {
                    ui.choose(ctx, &ed.shelf, t);
                }
            }
            3 => {
                log.push(format!(
                    "movie {}, {} · {} voices {}",
                    ui.selected.as_ref().map_or("", |t| &t.name),
                    ui.offer.as_ref().map_or("—", |o| o.provider.label()),
                    ui.offer.as_ref().map_or(0, |o| o.voices.len()),
                    ui.source_error
                ));
                ui.search(ctx, "https://www.kinopoisk.ru/series/749374/".into());
            }
            4 => {
                let mut title = ui
                    .selected
                    .take()
                    .unwrap_or_else(|| import::local("Проверка", &root, true));
                if !title.series {
                    title = import::local("Проверка", &root, true);
                }
                log.push(format!(
                    "series {}, {} episodes · {} {}",
                    title.name,
                    title.episodes.len(),
                    ui.offer.as_ref().map_or("—", |o| o.provider.label()),
                    ui.source_error
                ));
                let n = title.first();
                ui.select(ctx, title, n);
                ui.scan_folder(ctx, root);
            }
            5 => {
                if let (Some(t), Some(batch)) = (&mut ui.selected, ui.batch.take()) {
                    let count = batch.apply(t);
                    log.push(format!("added {count}"));
                    ed.shelf.update(t.clone());
                    if let Some(e) = t
                        .get(Number::FIRST)
                        .filter(|e| e.connected() && Path::new(&e.source).starts_with(&root))
                    {
                        open_source(&self.eng, t, Number::FIRST, e.source.clone(), None);
                    }
                }
            }
            6 => {
                ed.select_voice(1);
                ed.seek_test(7.25);
            }
            7 | 8 => {
                if let Some(key) = ed.cinema_key()
                    && let Some(t) = ed.shelf.get(&key.id)
                    && let Some(n) = t.next(key.number, step == 7)
                    && let Some(e) = t
                        .get(n)
                        .filter(|e| e.connected() && Path::new(&e.source).starts_with(&root))
                {
                    open_source(&self.eng, t, n, e.source.clone(), None);
                }
            }
            9 => {
                if let Some(key) = ed.cinema_key()
                    && let Some(t) = ed.shelf.get(&key.id)
                {
                    ui.select(
                        ctx,
                        t.clone(),
                        Number {
                            season: 2,
                            episode: 3,
                        },
                    );
                    ui.modal = true;
                }
            }
            10 => {
                ui.search(ctx, String::new());
            }
            11 => ui.search(ctx, "https://www.kinopoisk.ru/film/258687/".into()),
            12 => {
                if let Some(o) = ui.offer.as_ref() {
                    let start = if ui.number == Number::FILM {
                        304.5
                    } else {
                        61.
                    };
                    ui.selection.range = Some((start, start + 2.5));
                    if ui.number.episode == 3 {
                        ui.selection.voice = o.voice("KANSAI");
                    }
                    log.push(format!(
                        "{} {} · {} · {} tracks · chosen {}",
                        ui.number.stamp(),
                        o.provider.label(),
                        fmt_len(o.duration),
                        o.voices.len(),
                        ui.selection.voice
                    ));
                } else {
                    log.push(format!("no video {}", ui.source_error));
                }
            }
            13 => {
                if let (Some(t), Some(o), Some((a, b))) =
                    (ui.selected.as_ref(), ui.offer.as_ref(), ui.selection.range)
                    && (b - a - 2.5).abs() < 0.01
                {
                    open_online(&self.eng, t, ui.number, o.clone(), ui.selection, None);
                }
            }
            14 => ui.search(ctx, "https://www.imdb.com/title/tt2560140/".into()),
            15 => {
                if let Some(t) = ui.selected.clone() {
                    ui.set_number(
                        ctx,
                        &t,
                        Number {
                            season: 2,
                            episode: 3,
                        },
                    );
                }
            }
            16 => {
                if let Some(key) = ed.cinema_key()
                    && let Some(t) = ed.shelf.get(&key.id)
                    && t.series
                {
                    ui.select(
                        ctx,
                        t.clone(),
                        Number {
                            season: 2,
                            episode: 4,
                        },
                    );
                    ui.modal = true;
                }
            }
            _ => {}
        }
    }
}
