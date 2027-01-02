//! Настройки экспорта, постановка в очередь и результат сохранения.
use super::*;

/// One editor submission may own both a landscape and a portrait queue job.
/// A receipt confirms that the job was saved, not that it finished.
pub(super) struct SubmittedExport {
    jobs: Vec<u64>,
    project: String,
    source: SourceId,
    stamp: String,
    directory: PathBuf,
    exact_directory: bool,
    paired: bool,
    gpu: bool,
}

impl SubmittedExport {
    fn new(req: &crate::export_queue::Request) -> Self {
        Self {
            jobs: Vec::new(),
            project: req.clip.id.clone(),
            source: req.source.clone(),
            stamp: req.stamp.clone(),
            directory: req.directory.clone(),
            exact_directory: req.exact_directory,
            paired: req.paired,
            gpu: req.gpu,
        }
    }

    fn matches(&self, req: &crate::export_queue::Request) -> bool {
        self.same_destination(req) && self.stamp == req.stamp
    }

    fn same_destination(&self, req: &crate::export_queue::Request) -> bool {
        self.project == req.clip.id
            && self.source == req.source
            && self.directory == req.directory
            && self.exact_directory == req.exact_directory
            && self.paired == req.paired
            && self.gpu == req.gpu
    }
}

#[test]
fn editor_queue_guards_only_the_same_active_export() {
    use crate::export_queue::testkit;
    let dir = testkit::temporary();
    let (queue, worker) = testkit::held_queue(&dir.0.join("queue"));
    let mut editor = super::responsive_editor_tests::test_editor();
    editor.clip = None; // This test must never write the active user's draft.
    editor.eng.exports = queue;
    let ctx = editor.ctx.clone();
    let settle = |editor: &mut EditorUi| {
        testkit::settle(&editor.eng.exports);
        editor.poll_export_receipts(&ctx);
        assert!(editor.pending_exports.is_empty());
    };
    let mut original = testkit::request(&dir.0, "source-a");
    original.stamp = draft_stamp(&original.edit, &original.description);
    editor.submit_export(original.clone()).unwrap();
    assert!(editor.submit_export(original.clone()).is_err());
    settle(&mut editor);
    assert!(editor.submit_export(original.clone()).is_err());
    assert_eq!(editor.eng.exports.active_count(), 1);

    let mut other = original.clone();
    other.clip.id = "source-b".into();
    editor.submit_export(other).unwrap();
    let mut changed = original.clone();
    changed.edit.b = 8.;
    changed.stamp = draft_stamp(&changed.edit, &changed.description);
    editor.submit_export(changed).unwrap();
    let mut elsewhere = original.clone();
    elsewhere.directory = dir.0.join("another-output");
    editor.submit_export(elsewhere).unwrap();
    let mut pair = original.clone();
    pair.paired = true;
    editor.submit_export(pair.clone()).unwrap();
    settle(&mut editor);
    assert_eq!(editor.eng.exports.active_count(), 6);
    assert!(editor.submit_export(pair).is_err());
    assert!(editor.submit_export(original.clone()).is_err());

    editor.eng.exports.cancel_all();
    settle(&mut editor);
    assert!(editor.active_exports.is_empty());
    editor.submit_export(original).unwrap();
    settle(&mut editor);
    assert_eq!(editor.eng.exports.active_count(), 1);
    drop(editor);
    worker.join().unwrap();
}

#[test]
fn paused_older_version_still_blocks_a_duplicate_after_a_newer_export() {
    use crate::export_queue::{Queue, testkit};
    let mut editor = super::responsive_editor_tests::test_editor();
    let mut original = testkit::request(std::path::Path::new("example"), "source-a");
    original.stamp = draft_stamp(&original.edit, &original.description);
    let mut changed = original.clone();
    changed.edit.b = 8.;
    changed.stamp = draft_stamp(&changed.edit, &changed.description);
    let mut older = SubmittedExport::new(&original);
    older.jobs.push(10);
    let mut newer = SubmittedExport::new(&changed);
    newer.jobs.push(11);
    editor.active_exports = vec![older, newer];
    editor.eng.exports = Queue::with_paused_previous_export_for_test(&original, 10, 11);

    // The old receipt must not overwrite the success of the newer revision.
    assert!(!editor.eng.exports.accepted_job_active(10));
    editor.prune_submitted_exports();
    assert_eq!(editor.active_exports.len(), 1);
    assert!(editor.active_exports[0].matches(&original));
    assert!(!editor.active_exports[0].matches(&changed));

    editor.eng.exports = Queue::default();
    editor.prune_submitted_exports();
    assert!(editor.active_exports.is_empty());
}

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
                            return Some(crate::tf!(
                                "Видео добавлено в библиотеку: {name}. Фон оставлен без изменений."
                            ));
                        }
                        self.pick_stock(&p.to_string_lossy());
                        Some(crate::tf!("Видео готово: {name}. Включи «Фоновое видео»."))
                    }
                    Err(e) => Some(crate::tf!("Видео не скачалось: {e}")),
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
                    self.sub_note = (crate::t("Распознавание остановлено.").into(), false);
                    return None;
                }
                let Some(request) = request.filter(|r| r.current(&self.e)) else {
                    self.sub_note = (
                        crate::t("Исходник, дорожка, отрезок или субтитры изменились. Результат не применён.").into(),
                        true,
                    );
                    return None;
                };
                let origin = request.origin;
                match r {
                    Err(e) => self.sub_note = (crate::tf!("Не получилось: {e}"), true),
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
                                crate::t("В выбранном отрезке не удалось распознать речь.").into()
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
                                crate::t("Речи в этом отрезке не нашлось. Прежние фразы сохранены.").into(),
                                false,
                            );
                        } else {
                            self.rechunk();
                            let time = subs::elapsed(request.started.elapsed());
                            self.sub_note.0 = crate::tf!("{} · {time} · фраз {}", request.model, self.e.subs.len());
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
    pub(crate) fn finish_export_result(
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
                let tab = crate::t(crate::app::TABS[crate::app::library_tab(clip.home())]);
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
                            crate::t("Запись восстановления есть; при следующем запуске FastClipper попробует добавить клип.")
                        } else {
                            crate::t("Автоматическое восстановление не подтверждено. Нажми «В папке» рядом с экспортом.")
                        };
                        let detail = crate::tf!(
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
                    return Notice::Warning(crate::tf!(
                        "Видео в «{tab}» → «Готовые». Не удалось записать проект. {}",
                        self.keys.hint(KeyAction::Save, crate::t("Сохрани правки перед выходом"))
                    ));
                }
                if let Some(warning) = description_warning {
                    self.eng.exports.publication_issue();
                    Notice::Warning(crate::tf!(
                        "Клип в библиотеке, но отдельный файл описания не записан. {warning}"
                    ))
                } else {
                    Notice::Success(crate::tf!("Клип сохранён в «{tab}» → «Готовые»."))
                }
            }
            Err(e) if e == "остановлено" => {
                Notice::Warning(crate::t("Сохранение остановлено. Правки остались в редакторе.").into())
            }
            Err(e) => {
                if self.current_clip_id() == Some(self.export_id.as_str()) {
                    self.saved_ok = false;
                }
                self.export_error = Some(ExportProblem {
                    clip_id: self.export_id.clone(),
                    detail: e.clone(),
                    pending_output: None,
                    registration_failed: false,
                });
                Notice::Error(crate::tf!("Клип не сохранился: {e}"))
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
        if self.exporting.is_none() {
            if include_director && !self.director.running() {
                self.director_row(ui, p);
            }
            self.sharp_row(ui, p);
        }
        w::title(ui, p, crate::t("Название и хештеги"), w::T_HEAD);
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
            copy.on_hover_text(crate::t("Скопировать описание"));
            if queued {
                self.remember_draft(false);
                self.say(crate::t("Описание скопировано."));
            }
        });
        self.presets_row(ui, p);
        if self.exporting.is_none() {
            self.saved_block(ui, p);
        }
    }

    pub(super) fn export_status(
        ui: &mut Ui,
        p: &Pal,
        state: crate::export_progress::Snapshot,
        other: bool,
        clip_title: &str,
    ) {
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
            Some((done, total)) => crate::tf!("{} · кадр {done} из {total}", state.stage.title()),
            None => state.stage.title().to_string(),
        };
        let title = match state.encoder {
            Some(encoder) => format!("{title} · {encoder}"),
            None => title,
        };
        let measured = state.fraction > 0. || state.frames.is_some_and(|(done, _)| done > 0);
        let hint = if state.stopping {
            crate::t("Останавливаю сохранение…").to_string()
        } else if let Some(idle) = state.stalled {
            if state.frames.is_some() {
                crate::tf!("Нет новых кадров уже {}", clock(idle))
            } else {
                crate::tf!("Нет данных о прогрессе уже {}", clock(idle))
            }
        } else if let Some(left) = state.remaining {
            crate::tf!("До конца этапа ≈ {}", clock(left))
        } else {
            match state.stage {
                Stage::Verify => crate::t("Проверяю длительность видео"),
                Stage::Publish => crate::t("Завершаю сохранение…"),
                _ if state.fraction >= 1. => crate::t("Завершаю этап…"),
                _ if measured => crate::t("Уточняю время по скорости обработки…"),
                _ => "",
            }
            .to_string()
        };
        let color = if state.stalled.is_some() {
            w::grade_color(p, "Средний")
        } else {
            p.muted
        };
        let stage = if other {
            crate::t("Идёт экспорт другого клипа")
        } else {
            state.stage.title()
        };
        if !measured {
            // Same compact indicator as the queue. No empty progress bar,
            // invented time estimate, or clip name from a different tab.
            let alert = state.stopping || state.stalled.is_some();
            let text = if other {
                format!("{stage} · {}", if alert { hint.as_str() } else { state.stage.title() })
            } else if alert {
                hint.clone()
            } else {
                stage.to_owned()
            };
            let details = if !other && !clip_title.is_empty() {
                format!("{clip_title}\n{text}")
            } else {
                text.clone()
            };
            let ink = if alert { color } else { p.text };
            let response = ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = w::GAP_S;
                ui.add(egui::Spinner::new().size(14.).color(w::mark(p)));
                ui.add(egui::Label::new(egui::RichText::new(text).font(w::f(w::T_HINT)).color(ink)).truncate());
            });
            response.response.on_hover_text(details);
            return;
        }
        let label = if other { format!("{stage} · {title}") } else { title };
        let percent = format!("{}%", (state.fraction * 100.).floor() as u32);
        let details = if other || clip_title.is_empty() {
            format!("{label} {percent}\n{hint}")
        } else {
            format!("{clip_title}\n{label} {percent}\n{hint}")
        };

        // Fit one row in the existing header. Give progress and ETA priority over
        // the encoder name. Retain the full information in the tooltip.
        let width = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let text_width = |text: &str| {
            ui.painter().layout_no_wrap(text.into(), w::f(w::T_HINT), p.text).size().x.ceil()
        };
        let meter = if width >= 300. { (width * 0.18).min(210.) } else { 0. };
        let digits = ui.painter().layout_no_wrap("100%".into(), w::fb(w::T_HINT), p.text).size().x.ceil();
        let room = width - meter - digits - 3. * gap;
        let short = state.remaining.map(|left| format!("≈ {}", clock(left)));
        let alert = state.stopping || state.stalled.is_some();
        let hint_text = if room >= text_width(&hint) + text_width(stage) {
            hint.as_str()
        } else {
            short.as_deref().filter(|s| room >= text_width(s) + 55.).unwrap_or("")
        };
        let (head, ink) = if alert && hint_text.is_empty() {
            (hint.as_str(), color)
        } else if room - text_width(hint_text) >= text_width(&label) {
            (label.as_str(), p.text)
        } else {
            (stage, p.text)
        };
        // Anchor the meter to the right even when the time estimate changes.
        let rtl = egui::Layout::right_to_left(egui::Align::Center);
        let response = ui.with_layout(rtl, |ui| {
            ui.allocate_ui_with_layout(vec2(digits, w::T_HINT), rtl, |ui| {
                ui.set_min_width(digits);
                w::title(ui, p, percent, w::T_HINT);
            });
            if meter > 0. {
                ui.add(
                    egui::ProgressBar::new(state.fraction as f32)
                        .desired_width(meter)
                        .desired_height(5.)
                        .fill(w::mark(p)),
                );
            }
            if !hint_text.is_empty() {
                ui.add(
                    egui::Label::new(egui::RichText::new(hint_text).font(w::f(w::T_HINT)).color(color)).truncate(),
                );
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(head).font(w::f(w::T_HINT)).color(ink)).truncate());
            });
        });
        response.response.on_hover_text(details);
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
                .on_hover_text(crate::t("Установи модель Real-ESRGAN в настройках"))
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
            | Availability::Checking => crate::t("Открыть настройки"),
            Availability::Unknown => crate::t("Проверить ещё раз"),
            Availability::Ready => "",
        };
        let (response, help_clicked) = w::feature_control_help(
            ui,
            p,
            capability.reason().map(|reason| (reason, help_label)),
            |ui| w::check(ui, p, &mut self.e.look.sharp, "Чётче нейросетью"),
        );
        if capability == Availability::Ready {
            response.on_hover_text(crate::t("Увеличивает каждый кадр вдвое при экспорте. Использует Vulkan, независимо от кодировщика FFmpeg."));
            let details = if self.e.look.sharp {
                crate::tf!("{h}p → {}p · около {} мин", h * 2, self.sharp_minutes())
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
        if capability == Availability::NoDevice && ui.link(crate::t("Проверить Vulkan снова")).clicked() {
            upscale::refresh_capability();
        }
        if capability.reason().is_some()
            && self.e.look.sharp
            && ui.link(crate::t("Отключить чёткость для этого клипа")).clicked()
        {
            self.e.look.sharp = false;
        }
    }

    pub(super) fn available_export(&mut self) -> Option<String> {
        let file = self.exported_file()?;
        if Path::new(file).is_file() {
            return Some(file.to_owned());
        }
        // Only a missing committed export can be replaced by an older catalog entry.
        // An unsuccessful attempt owns its own result, even if it has no file left.
        let id = self.current_clip_id()?;
        if self.last_saved.is_none() || self.export_error.as_ref().is_some_and(|e| e.clip_id == id) {
            return None;
        }
        let id = id.to_owned();
        self.restore_last_export(&id);
        self.exported_file()
            .filter(|file| Path::new(file).is_file())
            .map(str::to_owned)
    }

    pub(super) fn saved_block(&mut self, ui: &mut Ui, p: &Pal) {
        let file = self.available_export();
        let missing = file.is_none() && self.exported_file().is_some();
        let folder = if let Some(path) = file.as_deref().and_then(|f| Path::new(f).parent()) {
            crate::tf!("Папка экспорта: {}", path.display())
        } else {
            let path = self.store.lock().unwrap().cfg.edited_root();
            crate::tf!("Папка по умолчанию · {}", path.display())
        };
        ui.add(
            egui::Label::new(egui::RichText::new(&folder).font(w::f(w::T_HINT)).color(p.muted)).truncate(),
        )
        .on_hover_text(folder);
        let problem = self
            .export_error
            .as_ref()
            .filter(|problem| self.clip.as_ref().is_some_and(|c| c.id == problem.clip_id));
        let ok = problem.is_none() && self.saved_ok && self.last_saved.is_some() && file.is_some();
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
        let (back, back_hint) = if self.from_desktop {
            ("К проекту", crate::t("Вернуться к проекту и сохранить незавершённые правки"))
        } else {
            ("К списку клипов", crate::t("Вернуться к клипам и сохранить незавершённые правки"))
        };
        let pair = w::button_width(ui, "В папке") + w::button_width(ui, back);
        let pad = if ui.available_width() < pair + 3. * w::GAP_S { w::GAP_XS } else { w::GAP_S };
        egui::Frame::new()
            .fill(result_color)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(pad as i8, w::GAP_S as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let saved;
                let (text, col) = if ok {
                    saved = format!("\u{e182}  {}", crate::t("Клип сохранён"));
                    (saved.as_str(), p.ok)
                } else if missing {
                    (crate::t("Файл недоступен"), p.danger)
                } else if let Some(state) = problem_title {
                    state
                } else if file.is_some() {
                    (crate::t("Последний доступный экспорт"), p.muted)
                } else {
                    (crate::t("Нет доступного экспорта"), p.muted)
                };
                ui.label(egui::RichText::new(text).font(w::fb(w::T_TEXT)).color(col));
                ui.horizontal_wrapped(|ui| {
                    let spare = ui.available_width() - pair;
                    let compact = spare < w::GAP_XS;
                    if !compact {
                        ui.spacing_mut().item_spacing.x = spare.min(w::GAP_S);
                    }
                    let reveal = w::button_dim(ui, p, "В папке", Kind::Soft, file.is_some(), false);
                    let moved = crate::t("Файл не найден. Возможно, его переместили или удалили.");
                    if let Some(file) = file.as_deref() {
                        if reveal
                            .on_hover_text(crate::tf!("Показать готовый клип в Проводнике\n{file}"))
                            .clicked()
                        {
                            if Path::new(file).is_file() {
                                crate::app::reveal(file);
                            } else {
                                self.say(moved);
                            }
                        }
                    } else {
                        reveal.on_disabled_hover_text(if missing { moved } else { text });
                    }
                    if w::button_compact(ui, p, back, Kind::Soft, compact)
                        .on_hover_text(back_hint)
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
        self.poll_translation();
        if self.translating() {
            self.say(crate::t("Дождись перевода или останови его в субтитрах."));
            return None;
        }
        if self.board.is_some() {
            self.say(crate::t("Сначала примени монтаж основной дорожки или выйди из него."));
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
            self.say(crate::t("Не удалось проверить исходник. Открой клип заново."));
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
            exact_directory: false,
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
            if req.edit.privacy_needs_review() || req.edit.exported_translation_gaps() > 0 {
                self.export_check = Some(crate::export_queue::Preflight::new(req, &self.eng.exports));
            } else {
                self.queue_request(req);
            }
        }
    }

    fn queue_request(&mut self, req: crate::export_queue::Request) {
        if let Err(message) = self.submit_export(req) {
            self.say(message);
        }
    }

    fn prune_submitted_exports(&mut self) {
        self.active_exports.retain(|entry| entry.jobs.iter().any(|&job| {
            self.pending_exports.iter().any(|(_, _, ticket)| ticket.id == job)
                || self.eng.exports.job_is_live(job)
        }));
    }

    /// Retain the queue receipt for each output until it is acknowledged.
    fn submit_export(&mut self, req: crate::export_queue::Request) -> Result<(), String> {
        self.prune_submitted_exports();
        if self.active_exports.iter().any(|entry| entry.matches(&req)) {
            return Err(crate::t("Такая задача уже есть в очереди.").into());
        }
        // Bulk exports can hand their receipts to the editor too.
        if self.pending_exports.iter().any(|(id, stamp, ticket)| {
            id == &req.clip.id && stamp == &req.stamp
                && !self.active_exports.iter().any(|entry| entry.jobs.contains(&ticket.id))
        }) {
            return Err(crate::t("Передаю этот клип в очередь…").into());
        }
        self.remember_draft(true);
        self.eng.exports.start(self.eng.tx.clone(), &self.eng.store);
        let mut submitted = SubmittedExport::new(&req);
        let tickets = self.eng.exports.submit(req.jobs())?;
        for ticket in tickets {
            submitted.jobs.push(ticket.id);
            self.pending_exports.push((submitted.project.clone(), submitted.stamp.clone(), ticket));
        }
        let paired = submitted.paired;
        self.active_exports.push(submitted);
        self.say(if paired {
            crate::t("Передаю версии 9:16 и 16:9 в очередь…")
        } else {
            crate::t("Передаю клип в очередь…")
        });
        Ok(())
    }

    pub(super) fn poll_export_receipts(&mut self, ctx: &egui::Context) {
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
                    self.say(crate::t("Клип добавлен в очередь экспорта. Можно продолжать монтаж."));
                }
                Ok(()) => {} // A faster completion/error event takes precedence.
                Err(error) => {
                    self.eng.emit(Event::Notice(Notice::Error(error)));
                }
            }
        }
        self.prune_submitted_exports();
        if !self.pending_exports.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    pub(crate) fn export_dialog(&mut self, ctx: &egui::Context, p: &Pal) {
        self.poll_export_receipts(ctx);
        let Some(mut dialog) = self.export_check.take() else {
            return;
        };
        // Preflight can change the container, quality or resolution. Its original
        // stamp is kept for the check below, so compare the current output here.
        let stamp = std::cell::OnceCell::new();
        let duplicate = self.active_exports.iter().any(|entry| {
            entry.same_destination(&dialog.request) && &entry.stamp == stamp.get_or_init(||
                draft_stamp(&dialog.request.edit, &dialog.request.description)
            )
        });
        match dialog.show(ctx, p, &self.eng.exports, duplicate) {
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
            Some(false) => {},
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
