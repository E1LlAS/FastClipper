//! Поиск камеры и применение результатов только для текущего расположения.
use super::*;

impl EditorUi {
    // A clip has a usable single view while detection is pending, disabled
    // or inconclusive. Presets, drafts, OBS scenes and 16:9 bypass this path.
    pub(super) fn prepare_auto_cam(&mut self, path: &str) {
        let (fit, enabled) = {
            let store = self.store.lock().unwrap();
            (store.cfg.vertical_mode == "fit", store.cfg.neural_enabled)
        };
        self.e.mode = if fit { "fit" } else { "fill" }.into();
        if enabled && crate::store::neural() {
            self.start_cam(path, false);
        }
    }

    pub(super) fn set_cam_layout(edit: &mut Edit, layout: &crate::camfind::Layout, manual: bool) {
        if !manual && matches!(layout, crate::camfind::Layout::NoCam) && edit.mode == "fit" {
            return;
        }
        edit.apply_layout(layout);
    }

    /// Запускает поиск вебки для файла; найденное ставится, когда придёт, если рамки ещё не трогали.
    pub(super) fn start_cam(&mut self, path: &str, manual: bool) {
        if !crate::store::neural() {
            if manual {
                self.report_layout(crate::t("Для поиска вебки включи нейросети в «Настройки → Нейросети»."));
            }
            return;
        }
        if manual {
            self.say(crate::t("Ищу вебку и игру…"));
        }
        let file = cam_file(path);
        if let Some((_, l)) = self
            .cam_cache
            .get(path)
            .filter(|(stamp, _)| !manual && Some(*stamp) == file)
        {
            Self::set_cam_layout(&mut self.e, l, false);
            self.cam_job = None;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, dur) = (path.to_string(), self.e.dur);
        let ctx = self.ctx.clone();
        let active = Arc::new(AtomicBool::new(true));
        let running = active.clone();
        if manual && self.cam_each_frame {
            self.commit_step();
        }
        let progress =
            (manual && self.cam_each_frame).then(|| Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let meter = progress.clone();
        let (a, b) = (self.e.a, self.e.b);
        std::thread::spawn(move || {
            let answer = if let Some(meter) = meter {
                CamAnswer::Shots(crate::camfind::scan_frames(&p, a, b, &running, &meter))
            } else {
                CamAnswer::Single(crate::camfind::analyze_while(&p, dur, || {
                    running.load(Ordering::Relaxed)
                }))
            };
            let _ = tx.send(answer);
            ctx.request_repaint();
        });
        self.cam_job = Some(CamJob {
            progress,
            path: path.to_string(),
            result: rx,
            requested: manual.then(|| (stamp(&self.e), self.e.scene)),
            active,
            file,
        });
    }

    /// Пришёл ответ поиска вебки: ставим рамки, только если это тот же клип и его ещё не правили.
    pub(super) fn poll_cam(&mut self) {
        let Some(job) = &self.cam_job else { return };
        let l = match job.result.try_recv() {
            Ok(l) => l,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.cam_job = None;
                self.say(crate::t("Поиск рамок прервался."));
                return;
            }
        };
        let path = job.path.clone();
        let manual = job.requested.clone();
        let file = job.file;
        self.cam_job = None;
        if file != cam_file(&path) {
            return;
        }
        let l = match l {
            CamAnswer::Single(layout) => layout,
            CamAnswer::Shots(result) => {
                self.e.save_scene();
                if self.e.path != path || manual.as_ref().map(|(key, _)| key) != Some(&stamp(&self.e)) {
                    self.say(crate::t("Монтаж изменился. Оставил текущие сцены."));
                    return;
                }
                match result {
                    Err(msg) => self.say(msg),
                    Ok(shots) => {
                        self.commit_step();
                        self.e.apply_cam_scenes(&shots);
                        self.time_sel = None;
                        self.sync_scene(self.player.now_pos());
                        self.make_blur();
                        self.commit_step();
                        self.say(crate::tf!(
                            "Сцен с вебкой: {}. Проверь рамки перед экспортом.",
                            shots.len()
                        ));
                    }
                }
                return;
            }
        };
        // Не затираем успешный результат, когда повторный поиск не удался.
        if let Some(file) = file.filter(|_| l != crate::camfind::Layout::Unknown) {
            self.cam_cache.insert(path.clone(), (file, l.clone()));
        }
        let current = stamp(&self.e);
        if self.e.path != path
            || manual.as_ref().map_or_else(
                || current != self.hist_stamp || !self.undo.is_empty(),
                |(requested, scene)| current != *requested || self.e.scene != *scene,
            )
        {
            return;
        }
        if matches!(l, crate::camfind::Layout::Unknown) {
            if manual.is_some() {
                self.report_layout(crate::t("Не удалось уверенно определить вебку. Оставил текущие рамки."));
            }
            return;
        }
        let clean = self.draft_baseline == draft_stamp(&self.e, &self.desc);
        Self::set_cam_layout(&mut self.e, &l, manual.is_some());
        self.make_blur();
        if manual.is_none() {
            self.hist_base = self.e.clone();
            self.hist_stamp = stamp(&self.e);
            if clean {
                self.draft_baseline = draft_stamp(&self.e, &self.desc);
            }
        }
        let status = match l {
            crate::camfind::Layout::Split { .. } => {
                crate::t("Нашёл вебку. Рамки камеры и игры можно передвинуть в превью.")
            }
            crate::camfind::Layout::Full => crate::t("Вебка занимает весь кадр. Выбран вид «Вписать целиком»."),
            crate::camfind::Layout::NoCam if manual.is_some() => {
                crate::t("Вебка не найдена. Выбран вид «На весь экран».")
            }
            _ => return,
        };
        self.report_layout(status);
    }

    pub(super) fn portrait_hint() -> &'static str {
        crate::t("Вертикальный ролик открыт в исходных пропорциях.")
    }

    pub(super) fn portrait_at_original_size(&self) -> bool {
        self.e.mode == "frame" && self.e.size.1 > self.e.size.0 && self.e.crop.is_none()
    }

    pub(super) fn report_layout(&mut self, status: &'static str) {
        self.layout_status = Some((status, self.e.mode.clone(), self.e.path.clone()));
        self.say(status);
    }

    pub fn is_layout_status(&self, status: &str) -> bool {
        status == Self::portrait_hint()
            || self.layout_status.as_ref().is_some_and(|(text, _, _)| *text == status)
    }

    pub fn stale_layout_status(&self, status: &str) -> bool {
        (status == Self::portrait_hint() && !self.portrait_at_original_size())
            || self.layout_status.as_ref().is_some_and(|(text, mode, path)| {
                *text == status && (*mode != self.e.mode || *path != self.e.path)
            })
    }
}
