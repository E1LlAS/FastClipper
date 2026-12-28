//! Настройки экспорта, постановка в очередь и результат публикации.
use super::*;

impl EditorUi {
    pub fn event(&mut self, e: Event) -> Option<String> {
        match e {
            Event::Stock(r, rev, old) => {
                self.stock_busy = false;
                self.stock_t0 = None;
                match r {
                    Ok(p) => {
                        self.refresh_assets();
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        if rev != self.stock_revision
                            || old != self.e.stock
                            || self.stock_stop.load(Ordering::Relaxed)
                        {
                            return Some(format!(
                                "Видео добавлено в библиотеку: {name}. Фон оставлен без изменений."
                            ));
                        }
                        self.pick_stock(&p.to_string_lossy());
                        Some(format!("Видео готово: {name}. Включи «Фоновое видео»."))
                    }
                    Err(e) => Some(format!("Видео не скачалось: {e}")),
                }
            }
            Event::SubsStep(t, job) => {
                if self.sub_busy && Arc::ptr_eq(&job, &self.sub_stop) && !job.load(Ordering::Relaxed) {
                    self.sub_note = (t, false);
                }
                None
            }
            Event::Subs(r, job, find_only) => {
                if !Arc::ptr_eq(&job, &self.sub_stop) {
                    return None;
                }
                self.sub_busy = false;
                let request = self.sub_request.take();
                if job.load(Ordering::Relaxed) {
                    self.sub_note = ("Распознавание остановлено.".into(), false);
                    return None;
                }
                let Some(request) = request.filter(|r| r.current(&self.e)) else {
                    self.sub_note = (
                        "Исходник, дорожка, отрезок или субтитры изменились. Результат не применён.".into(),
                        true,
                    );
                    return None;
                };
                let origin = request.origin;
                match r {
                    Err(e) => self.sub_note = (format!("Не получилось: {e}"), true),
                    Ok(words) if find_only => {
                        self.censor_matches = None;
                        let empty = words.is_empty();
                        if !empty && self.e.subs.is_empty() {
                            self.e.words = words;
                            self.e.speech_origin = Some(origin);
                            self.censor_words = None;
                        } else {
                            self.censor_words = Some((origin, words));
                        }
                        self.sub_note = (
                            if empty {
                                "В выбранном отрезке не удалось распознать речь.".into()
                            } else {
                                String::new()
                            },
                            false,
                        );
                    }
                    Ok(words) => {
                        self.censor_matches = None;
                        self.censor_words = None;
                        self.e.words = words;
                        self.e.speech_origin = Some(origin);
                        if self.e.words.is_empty() {
                            self.sub_note = (
                                "Речи в этом отрезке не нашлось. Прежние фразы сохранены.".into(),
                                false,
                            );
                        } else {
                            self.rechunk();
                            let time = subs::elapsed(request.started.elapsed());
                            self.sub_note.0 = format!("{} · {time} · фраз {}", request.model, self.e.subs.len());
                        }
                    }
                }
                self.restore_caption_marks();
                None
            }
            _ => None,
        }
    }

    /// The queue has already performed the single catalog write off the UI
    /// thread. Never retry that write here or duplicate a committed clip.
    pub(crate) fn finish_publication(
        &mut self,
        result: Result<RenderedClip, String>,
        error: Option<std::io::Error>,
    ) -> Notice {
        self.finish_export_with(result, |_, clip| match error {
            Some(e) => Err(e),
            None => Ok(clip),
        })
    }

    #[cfg(test)]
    pub(crate) fn finish_export(&mut self, result: Result<RenderedClip, String>) -> Notice {
        self.finish_export_with(result, |store, clip| store.lock().unwrap().add_clip_checked(clip))
    }

    pub(super) fn finish_export_with(
        &mut self,
        result: Result<RenderedClip, String>,
        commit: impl FnOnce(&Shared, Clip) -> std::io::Result<Clip>,
    ) -> Notice {
        self.exporting = None;
        match result {
            Ok(RenderedClip {
                clip,
                has_recovery_record,
                description_warning,
            }) => {
                let tab = crate::app::TABS[crate::app::library_tab(clip.home())];
                let id = self.export_id.clone();
                let mine = self.clip.as_ref().is_some_and(|clip| clip.id == id);
                let file = clip.files.first().cloned();
                let c = match commit(&self.store, clip) {
                    Ok(saved) => saved,
                    Err(err) => {
                        self.eng.exports.publication_issue();
                        if mine {
                            self.saved_ok = false;
                        }
                        let recovery = if has_recovery_record {
                            "Запись восстановления есть; при следующем запуске FastClipper попробует добавить клип."
                        } else {
                            "Автоматическое восстановление не подтверждено. Нажми «В папке» рядом с экспортом."
                        };
                        let detail = format!(
                            "Файл создан, но запись в библиотеку не подтверждена. Правки не удалены. {recovery} {}",
                            store::disk_hint(&err)
                        );
                        self.export_error = Some(ExportProblem {
                            clip_id: id,
                            detail: detail.clone(),
                            pending_output: file,
                            registration_failed: true,
                        });
                        return Notice::Warning(detail);
                    }
                };
                // Publication changes the output, not the baseline of the source.
                // Keep one editable draft per source. Never erase a project, or
                // put an older queued edit back over a more recent one.
                let current = if mine {
                    self.last_saved = c.files.first().cloned();
                    self.remember_draft(true);
                    self.saved_ok = self.draft_last == self.export_stamp;
                    self.saved_ok
                } else {
                    self.drafts
                        .get(&id)
                        .is_none_or(|draft| draft_stamp(&draft.edit, &draft.desc) == self.export_stamp)
                };
                if current {
                    self.saved_ids.insert(id.clone());
                } else {
                    self.saved_ids.remove(&id);
                }
                if self.export_error.as_ref().is_some_and(|e| e.clip_id == id) {
                    self.export_error = None;
                }
                self.eng.review_new(&c);
                if self.draft_retry.contains(&id) {
                    return Notice::Warning(format!(
                        "Видео в «{tab}» → «Готовые». Не удалось записать проект. {}",
                        self.keys.hint(KeyAction::Save, "Сохрани правки перед выходом")
                    ));
                }
                if let Some(warning) = description_warning {
                    self.eng.exports.publication_issue();
                    Notice::Warning(format!(
                        "Клип в библиотеке, но отдельный файл описания не записан. {warning}"
                    ))
                } else {
                    Notice::Success(format!("Клип сохранён в «{tab}» → «Готовые»."))
                }
            }
            Err(e) if e == "остановлено" => {
                Notice::Warning("Сохранение остановлено. Правки остались в редакторе.".into())
            }
            Err(e) => {
                self.export_error = Some(ExportProblem {
                    clip_id: self.export_id.clone(),
                    detail: e.clone(),
                    pending_output: None,
                    registration_failed: false,
                });
                Notice::Error(format!("Клип не сохранился: {e}"))
            }
        }
    }

    pub(super) fn result_cell(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32, keep_height: bool) {
        let (ow, oh) = self.e.out_size();
        let scale = (width / ow as f32).min(height / oh as f32);
        let size = vec2(ow as f32 * scale, oh as f32 * scale);
        let cell_height = if keep_height { height } else { size.y };
        let (cell, response) = ui.allocate_exact_size(vec2(width, cell_height), Sense::click_and_drag());
        if keep_height {
            ui.painter().rect_filled(cell, 10.0, p.field);
        }
        self.result_view(ui, p, Rect::from_center_size(cell.center(), size), &response);
    }

    pub(super) fn output_controls(&mut self, ui: &mut Ui, p: &Pal) {
        self.output_controls_inner(ui, p, true);
    }

    pub(super) fn output_controls_inner(&mut self, ui: &mut Ui, p: &Pal, include_director: bool) {
        ui.add_space(4.0);
        if self.exporting.is_none() {
            if include_director && !self.director.running() {
                self.director_row(ui, p);
            }
            self.sharp_row(ui, p);
        }
        w::title(ui, p, "Название и хештеги", w::T_HEAD);
        // поле постоянной высоты: длинное описание прокручивается внутри
        let desc_frame = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(8, 5));
        let dr = w::input_group(ui, p, desc_frame, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("eddesc")
                .max_height(DESC_H)
                .min_scrolled_height(DESC_H)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.desc)
                            .frame(egui::Frame::NONE)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .margin(vec2(0.0, 0.0))
                            .font(w::f(w::T_TEXT)),
                    )
                })
                .inner
        });
        if dr.lost_focus() {
            self.remember_draft(false);
        }
        ui.horizontal(|ui| {
            let desc = self.desc.trim();
            let clip_id = self.clip.as_ref().map(|c| c.id.as_str()).unwrap_or_default();
            let (copy, queued) = ui
                .push_id(("editor_copy_clip", clip_id), |ui| {
                    w::clipboard_button(ui, p, "Скопировать", !desc.is_empty(), false, || {
                        Some(desc.to_owned())
                    })
                })
                .inner;
            copy.on_hover_text("Скопировать описание");
            if queued {
                self.remember_draft(false);
                self.say("Описание скопировано.");
            }
        });
        self.presets_row(ui, p);
        if self.exporting.is_none() {
            let path = self.store.lock().unwrap().cfg.edited_root();
            let text = format!("Папка экспорта: {}", path.display());
            ui.add(
                egui::Label::new(egui::RichText::new(&text).font(w::f(w::T_HINT)).color(p.muted)).truncate(),
            )
            .on_hover_text(text);
            self.saved_block(ui, p);
        }
    }

    pub(super) fn export_status(ui: &mut Ui, p: &Pal, state: crate::export_progress::Snapshot) {
        use crate::export_progress::Stage;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(300));
        let clock = |sec: u64| {
            if sec >= 3600 {
                format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
            } else {
                format!("{}:{:02}", sec / 60, sec % 60)
            }
        };
        let title = match state.frames {
            Some((done, total)) => format!("{} · кадр {done} из {total}", state.stage.title()),
            None => state.stage.title().to_string(),
        };
        let title = match state.encoder {
            Some(encoder) => format!("{title} · {encoder}"),
            None => title,
        };
        let measured = state.frames.is_some() || state.fraction > 0.;
        let label = if state.fraction >= 0.99 {
            format!("{title} · завершаю этап")
        } else if measured {
            format!("{title} · {}%", (state.fraction * 100.).floor() as u32)
        } else {
            title
        };
        w::wrap(ui, p, label, w::T_TEXT, false);
        if measured {
            ui.add(
                egui::ProgressBar::new(state.fraction as f32)
                    .desired_width(ui.available_width())
                    .desired_height(6.)
                    .fill(w::mark(p)),
            );
        }
        let hint = if state.stopping {
            "Останавливаю сохранение…".to_string()
        } else if let Some(idle) = state.stalled {
            if state.frames.is_some() {
                format!("Нет новых кадров уже {}", clock(idle))
            } else {
                format!("Нет данных о прогрессе уже {}", clock(idle))
            }
        } else if let Some(left) = state.remaining {
            format!("До конца этапа ≈ {}", clock(left))
        } else {
            match state.stage {
                Stage::Verify => "Проверяю длительность видео",
                Stage::Publish => "Завершаю сохранение…",
                _ if state.fraction >= 1. => "Завершаю этап…",
                _ => "Уточняю время по скорости обработки…",
            }
            .to_string()
        };
        let color = if state.stalled.is_some() {
            w::grade_color(p, "Средний")
        } else {
            p.muted
        };
        ui.add(egui::Label::new(egui::RichText::new(hint).font(w::f(w::T_HINT)).color(color)).wrap());
    }

    /// Сколько минут займёт чёткость нейросетью для этого клипа (оценка).
    fn sharp_minutes(&self) -> u32 {
        // Вырезки применяются после улучшения всей области между ручками.
        let frames = self.e.span().max(0.0) * 30.0;
        (crate::upscale::estimate(frames, self.e.size.1) / 60.0)
            .ceil()
            .max(1.0) as u32
    }

    /// Переключатель «Чётче нейросетью» под сохранением: о долгой обработке человек узнаёт до нажатия.
    fn sharp_row(&mut self, ui: &mut Ui, p: &Pal) {
        use crate::upscale::{self, Availability};
        let capability = upscale::availability(ui.ctx());
        let h = self.e.size.1;
        if capability == Availability::Missing && !self.e.look.sharp {
            let mut off = false;
            let click = w::check(ui, p, &mut off, "Чётче нейросетью")
                .on_hover_text("Установи модель Real-ESRGAN в настройках")
                .clicked();
            let open = w::setup_link(ui, p, "Установить модель в настройках").clicked();
            if click || open {
                crate::app::request_dependency_settings(ui.ctx(), crate::app::SettingsAnchor::Upscale);
            }
            return;
        }
        let help_label = match capability {
            Availability::Missing
            | Availability::NoDevice
            | Availability::Unsupported
            | Availability::Checking => "Открыть настройки",
            Availability::Unknown => "Проверить ещё раз",
            Availability::Ready => "",
        };
        let (response, help_clicked) = w::feature_control_help(
            ui,
            p,
            capability.reason().map(|reason| (reason, help_label)),
            |ui| w::check(ui, p, &mut self.e.look.sharp, "Чётче нейросетью"),
        );
        if capability == Availability::Ready {
            response.on_hover_text("Увеличивает каждый кадр вдвое при экспорте. Использует Vulkan, независимо от кодировщика FFmpeg.");
            let details = if self.e.look.sharp {
                format!("{h}p → {}p · около {} мин", h * 2, self.sharp_minutes())
            } else {
                format!("{h}p → {}p · Vulkan", h * 2)
            };
            ui.label(egui::RichText::new(details).font(w::f(w::T_HINT)).color(p.muted));
        }
        if help_clicked {
            match capability {
                Availability::Unknown => upscale::refresh_capability(),
                _ => crate::app::request_dependency_settings(ui.ctx(), crate::app::SettingsAnchor::Upscale),
            }
        }
        if capability == Availability::NoDevice && ui.link("Проверить Vulkan снова").clicked() {
            upscale::refresh_capability();
        }
        if capability.reason().is_some()
            && self.e.look.sharp
            && ui.link("Отключить чёткость для этого клипа").clicked()
        {
            self.e.look.sharp = false;
        }
    }

    /// Блок под кнопкой сохранения: до сохранения он серый, после — «Клип сохранён» и куда идти дальше.
    fn saved_block(&mut self, ui: &mut Ui, p: &Pal) {
        let problem = self
            .export_error
            .as_ref()
            .filter(|problem| self.clip.as_ref().is_some_and(|c| c.id == problem.clip_id));
        let committed = self.last_saved.clone().filter(|f| Path::new(f).is_file());
        let file = problem
            .and_then(|problem| problem.pending_output.clone())
            .filter(|f| Path::new(f).is_file())
            .or_else(|| committed.clone());
        let ok = problem.is_none() && self.saved_ok && committed.is_some();
        let problem_title = problem.map(|problem| {
            (
                problem.title(),
                if problem.registration_failed {
                    p.text
                } else {
                    p.danger
                },
            )
        });
        let k = ui
            .ctx()
            .animate_bool_with_time(egui::Id::unique("fc_saved_ok"), ok, 0.25);
        let result_color = if p.glass {
            w::lerp(p.text.gamma_multiply(0.065), p.ok.gamma_multiply(0.16), k)
        } else {
            w::lerp(p.field, w::lerp(p.field, p.ok, 0.22), k)
        };
        egui::Frame::new()
            .fill(result_color)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (text, col) = if ok {
                    ("\u{e182}  Клип сохранён", p.ok)
                } else if let Some(state) = problem_title {
                    state
                } else if file.is_some() {
                    ("Есть несохранённые правки", p.muted)
                } else {
                    ("Клип ещё не сохранён", p.muted)
                };
                ui.label(egui::RichText::new(text).font(w::fb(w::T_TEXT)).color(col));
                ui.horizontal_wrapped(|ui| {
                    if btn_if(ui, p, "В папке", Kind::Soft, file.is_some())
                        .on_hover_text("Открыть папку с сохранённым клипом")
                        .clicked()
                    {
                        match &file {
                            Some(f) => crate::app::reveal(f),
                            None => self.say("Сначала экспортируй клип."),
                        }
                    }
                    if w::button(
                        ui,
                        p,
                        if self.from_desktop {
                            "К проекту"
                        } else {
                            "К списку клипов"
                        },
                        Kind::Soft,
                    )
                    .on_hover_text("Вернуться к клипам и сохранить незавершённые правки")
                    .clicked()
                    {
                        self.want_clips = true;
                    }
                });
            });
    }

    pub(crate) fn export_origin(&mut self, source_id: String, stamp: String) {
        self.export_id = source_id;
        self.export_stamp = stamp;
    }

    pub(super) fn export_request(&mut self) -> Option<crate::export_queue::Request> {
        if self.board.is_some() {
            self.say("Сначала примени монтаж основной дорожки или выйди из него.");
            return None;
        }
        if !self.asset_snapshot_ready() {
            return None;
        }
        let clip = self.clip.clone()?;
        if let Err(message) = self.e.check_export_length() {
            self.say(message);
            return None;
        }
        if self.e.look.sharp
            && let Some(reason) = crate::upscale::availability(&self.ctx).reason()
        {
            self.say(reason);
            return None;
        }
        let Some(source) = self
            .e
            .reel
            .as_ref()
            .map(|r| r.proof.clone())
            .or_else(|| self.active_source.clone())
        else {
            self.say("Не удалось проверить исходник. Открой клип заново.");
            return None;
        };
        self.e.save_scene();
        let cfg = self.store.lock().unwrap();
        Some(crate::export_queue::Request {
            clip,
            source,
            edit: self.e.clone(),
            description: self.desc.trim().into(),
            directory: cfg.cfg.edited_root(),
            stamp: draft_stamp(&self.e, &self.desc),
            gpu: cfg.cfg.gpu_encode,
            paired: false,
        })
    }

    pub(crate) fn export(&mut self) {
        if self.export_check.is_none()
            && let Some(req) = self.export_request()
        {
            self.export_check = Some(crate::export_queue::Preflight::new(req, &self.eng.exports));
        }
    }

    pub(crate) fn enqueue_export(&mut self) {
        if self.export_check.is_none()
            && let Some(req) = self.export_request()
        {
            if req.edit.privacy_needs_review() {
                self.export_check = Some(crate::export_queue::Preflight::new(req, &self.eng.exports));
            } else {
                self.queue_request(req);
            }
        }
    }

    fn queue_request(&mut self, req: crate::export_queue::Request) {
        if self
            .pending_exports
            .iter()
            .any(|(id, stamp, _)| id == &req.clip.id && stamp == &req.stamp)
        {
            self.say("Передаю этот клип в очередь…");
            return;
        }
        self.remember_draft(true);
        self.eng.exports.start(self.eng.tx.clone(), &self.eng.store);
        let (id, stamp) = (req.clip.id.clone(), req.stamp.clone());
        let paired = req.paired;
        match self.eng.exports.submit(req.jobs()) {
            Ok(tickets) => {
                for ticket in tickets {
                    self.pending_exports.push((id.clone(), stamp.clone(), ticket));
                }
                self.say(if paired {
                    "Передаю версии 9:16 и 16:9 в очередь…"
                } else {
                    "Передаю клип в очередь…"
                });
            }
            Err(error) => self.say(error),
        }
    }

    pub(crate) fn export_dialog(&mut self, ctx: &egui::Context, p: &Pal) {
        self.tick_drafts();
        // Runs on all tabs. Finish an explicit import even after leaving the editor.
        if self.previews.adding() || self.library.busy() {
            self.collect_asset_results();
            if !self.previews.adding() && !self.library.busy() {
                self.remember_draft(true);
            }
        }
        let mut receipts = Vec::new();
        self.pending_exports.retain(|(id, _, ticket)| {
            let Some(status) = ticket.poll() else {
                return true;
            };
            receipts.push((id.clone(), ticket.id, status));
            false
        });
        for (id, job, result) in receipts {
            match result {
                Ok(()) if self.eng.exports.accepted_job_active(job) => {
                    if self.clip.as_ref().is_some_and(|c| c.id == id) {
                        self.export_error = None;
                        self.saved_ok = false;
                    }
                    self.say("Клип добавлен в очередь экспорта. Можно продолжать монтаж.");
                }
                Ok(()) => {} // A faster completion/error event takes precedence.
                Err(error) => self.eng.emit(Event::Notice(Notice::Error(error))),
            }
        }
        if !self.pending_exports.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let Some(mut dialog) = self.export_check.take() else {
            return;
        };
        match dialog.show(ctx, p, &self.eng.exports) {
            Some(true) => {
                let mut req = dialog.request;
                if self.clip.as_ref().is_some_and(|c| c.id == req.clip.id)
                    && draft_stamp(&self.e, &self.desc) == req.stamp
                {
                    self.e.output = req.edit.output;
                }
                req.stamp = draft_stamp(&req.edit, &req.description);
                self.queue_request(req);
            }
            Some(false) => {}
            None => self.export_check = Some(dialog),
        }
    }

    pub(crate) fn submitting_exports(&self) -> bool {
        !self.pending_exports.is_empty()
    }

    pub fn is_exporting(&self) -> bool {
        self.exporting.is_some()
    }
}
