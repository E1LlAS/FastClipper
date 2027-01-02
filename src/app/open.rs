//! Восстановление исходников и передача подтверждённых проектов в редактор.
use super::*;

/// Loading a group is tentative. The first choice may be an unsaved project
/// anywhere in the group. After a read failure visit each other row once.
/// Never remove failed items: their tabs still offer recovery and relinking.
pub(super) struct PendingGroup {
    clips: Vec<Clip>,
    first_id: String,
    next: usize,
}

impl PendingGroup {
    fn next_source(&mut self, path_for: impl Fn(&Clip) -> Option<String>) -> Option<(Clip, String)> {
        while let Some(clip) = self.clips.get(self.next) {
            self.next += 1;
            if clip.id != self.first_id
                && let Some(path) = path_for(clip)
            {
                return Some((clip.clone(), path));
            }
        }
        None
    }
}

impl App {
    pub(super) fn tab_history(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        use history::Missing;
        let filters = ["Все", "Клипы", "Из записей"];
        let stacked = ui.available_width() < w::seg_width(ui, &filters) + ui.spacing().item_spacing.x + 144.;
        let search = |ui: &mut Ui, query: &mut String| {
            let width = ui.available_width().min(300.);
            let hint = if width < 178. { crate::t("  Поиск") } else { crate::t("  Поиск по истории") };
            catalog_ui::search_field(ui, p, query, hint, width, Some(Id::unique("history_search")));
        };
        ui.horizontal(|ui| {
            w::seg(ui, p, "history_kind", &filters, &mut self.history.filter);
            if !stacked {
                search(ui, &mut self.history.query);
            }
        });
        if stacked {
            search(ui, &mut self.history.query);
        }
        if !self.history.entries.is_empty() {
            w::label(
                ui,
                p,
                crate::t("Недавние проекты. Видео здесь не хранится."),
                w::T_HINT,
                true,
            );
        }
        let q = self.history.query.trim().to_lowercase();
        let indices: Vec<_> = self
            .history
            .entries
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                let c = &row.clip;
                let recording = c.is_full_recording()
                    || c.is_slice()
                    || c.is_movie()
                    || c.source == "Запись стрима"
                    || (c.source != "Эфир"
                        && c.source != "Клип зрителей"
                        && (c.home() == "YouTube" || c.rest.contains_key("source_offset")));
                let category = match self.history.filter {
                    1 => !recording,
                    2 => recording,
                    _ => true,
                };
                category
                    && (q.is_empty()
                        || c.title.to_lowercase().contains(&q)
                        || c.library_title().to_lowercase().contains(&q)
                        || c.login.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        if indices.is_empty() {
            if self.history.entries.is_empty() {
                catalog_ui::blank(
                    ui,
                    p,
                    catalog_ui::Empty::History,
                    crate::t("История пока пуста"),
                    crate::t("Здесь появятся клипы, которые ты открывал в редакторе."),
                    w::CTL_H,
                    |ui| {
                        if w::button(ui, p, "К списку клипов", Kind::Accent).clicked() {
                            self.go_tab(0, now);
                        }
                    },
                );
            } else {
                catalog_ui::blank(
                    ui,
                    p,
                    catalog_ui::Empty::Search,
                    crate::t("Ничего не нашлось"),
                    crate::t("Проверь поиск или выбери «Все»."),
                    0.,
                    |_| {},
                );
            }
            return;
        }
        let mut open = None;
        let mut forget = None;
        let mut import = false;
        let gap = ui.spacing().item_spacing.x;
        let longest_action = ["Восстановить…", "Выбрать исходник…", "Импорт в «Клипы»…", "Продолжить монтаж", "Редактор"]
            .into_iter().map(|name| w::button_width(ui, name)).fold(0., f32::max);
        let icon_widths = w::button_width(ui, "✕") + w::CTL_H + 4. + 2. * gap;
        egui::ScrollArea::vertical()
            .id_salt(("history", self.history.filter))
            .auto_shrink([false, false])
            .show_rows(ui, 90.0, indices.len(), |ui, range| {
                for i in range {
                    let entry = self.history.entries[indices[i]].clone();
                    let c = &entry.clip;
                    let online = self.editor.editor_path(c).is_some();
                    let draft = self.editor.has_draft(&c.id);
                    let missing = (!online).then(|| Missing::action(c, draft));
                    if online {
                        self.want_thumb(c);
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
                    let painter = ui.painter_at(r);
                    if p.glass {
                        w::paint_control_surface(&painter, r, p, 12);
                    } else {
                        painter.rect_filled(r, CornerRadius::same(10), p.field);
                    }
                    let action = match missing {
                        Some(Missing::Restore) => "Восстановить…",
                        Some(Missing::ChooseSource) => "Выбрать исходник…",
                        Some(Missing::Import) => "Импорт в «Клипы»…",
                        None if draft => "Продолжить монтаж",
                        None => "Редактор",
                    };
                    let copy = if c.url.is_empty() { 0. } else { w::CTL_H + 4. + gap };
                    let actions = w::button_width(ui, action) + gap + w::button_width(ui, "✕") + copy;
                    let right = r.right() - 9. - actions.max(168.);
                    // Same image and text column for local files and relinkable projects.
                    let thumb_width = (r.width() - 169. - longest_action - icon_widths).clamp(64., 128.);
                    let media = Rect::from_center_size(
                        r.left_center() + vec2(9. + thumb_width * 0.5, 0.),
                        vec2(thumb_width, thumb_width * 9. / 16.),
                    );
                    painter.rect_filled(
                        media,
                        CornerRadius::same(6),
                        if online { Color32::BLACK } else { p.soft },
                    );
                    let fallback = if !online {
                        Some(('\u{e23c}', 24.))
                    } else if let Some(Thumb::Ready(t, _)) = self.thumbs.get(&c.id) {
                        let sz = t.size_vec2();
                        let thumb = Rect::from_center_size(
                            media.center(),
                            sz * (media.width() / sz.x).min(media.height() / sz.y),
                        );
                        egui::Image::new((t.id(), thumb.size()))
                            .corner_radius(CornerRadius::same(5))
                            .paint_at(ui, thumb);
                        None
                    } else {
                        Some(('\u{e3d0}', 20.))
                    };
                    let x = media.right() + 14.0;
                    let info = Rect::from_min_max(r.min, pos2(right, r.bottom()));
                    let click = ui
                        .interact(info, Id::unique(("history_open", &c.id)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&c.title);
                    if let Some((glyph, size)) = fallback {
                        w::icon_hover_for(
                            ui,
                            media.center(),
                            glyph,
                            size,
                            p.muted,
                            click.id,
                            click.hovered() || click.has_focus(),
                        );
                    }
                    let title = fit_text(
                        &painter,
                        &c.library_title(),
                        w::fb(w::T_HEAD),
                        right - x - gap,
                        false,
                    );
                    painter.text(
                        pos2(x, r.top() + 20.0),
                        Align2::LEFT_CENTER,
                        title,
                        w::fb(w::T_HEAD),
                        p.text,
                    );
                    let meta = [
                        crate::kick::show(&c.login),
                        crate::t(&c.source).to_owned(),
                        media_duration(self.editor.library_duration(c)),
                    ]
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                    painter.text(
                        pos2(x, r.top() + 45.0),
                        Align2::LEFT_CENTER,
                        fit_text(&painter, &meta, w::f(w::T_TEXT), right - x - gap, false),
                        w::f(w::T_TEXT),
                        p.muted,
                    );
                    let when = match c.moment_label() {
                        Some(moment) => format!("{}  ·  {moment}", entry.opened),
                        None => entry.opened,
                    };
                    painter.text(
                        pos2(x, r.top() + 68.0),
                        Align2::LEFT_CENTER,
                        fit_text(&painter, &when, w::f(w::T_HINT), right - x - gap, false),
                        w::f(w::T_HINT),
                        p.muted,
                    );
                    let buttons = Rect::from_min_max(pos2(right, r.top() + 9.0), r.max - vec2(9.0, 9.0));
                    let state = match (draft, online) {
                        (true, false) => crate::t("В работе · Нет файла клипа"),
                        (true, true) => crate::t("В работе"),
                        (false, true) => crate::t("На диске"),
                        (false, false) => crate::t("Файла нет"),
                    };
                    painter.text(
                        pos2(buttons.right(), r.top() + 20.),
                        Align2::RIGHT_CENTER,
                        fit_text(&painter, state, w::f(w::T_HINT), buttons.width(), false),
                        w::f(w::T_HINT),
                        if online { p.muted } else { p.danger },
                    );
                    let mut row = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(buttons.with_min_y(buttons.bottom() - w::CTL_H))
                            .id_salt(("history_buttons", &c.id))
                            .layout(egui::Layout::top_down(egui::Align::Max)),
                    );
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::button(ui, p, "✕", Kind::Soft)
                            .on_hover_text(crate::t("Убрать из истории. Файлы и черновики останутся."))
                            .clicked()
                        {
                            forget = Some(c.id.clone());
                        }
                        if !c.url.is_empty()
                            && w::button_dim(ui, p, "Скопировать", Kind::Soft, true, true)
                                .on_hover_text(crate::t("Скопировать ссылку на клип или исходную запись"))
                                .clicked()
                        {
                            ui.ctx().copy_text(c.url.clone());
                            self.say_ok(crate::t("Ссылка скопирована."));
                        }
                        let mut button = w::button(ui, p, action, Kind::Soft);
                        if missing == Some(Missing::Import) {
                            button = button.on_hover_text(
                                crate::t("Выбрать видео с компьютера. Эта запись в истории останется без изменений."),
                            );
                        }
                        if button.clicked() || click.clicked() {
                            if missing == Some(Missing::Import) {
                                import = true;
                            } else {
                                open = Some(c.clone());
                            }
                        }
                    });
                }
            });
        if let Some(id) = forget {
            match self.history.remove(&id) {
                Ok(()) => self.say_ok(crate::t("Карточка убрана из истории.")),
                Err(e) => self.say_err(crate::tf!("История не сохранилась. {e}")),
            }
        } else if import {
            // Ordinary catalogue import. Never bind a new file to a stale history ID.
            if let Some(path) = rfd::FileDialog::new()
                .set_title(crate::t("Добавить видео в «Клипы»"))
                .add_filter(crate::t("Видео"), crate::cinema::import::EXTENSIONS)
                .pick_file()
            {
                self.cancel_editor_open();
                self.import_clip_files(ui, vec![path]);
            }
        } else if let Some(clip) = open {
            let current = self
                .store
                .lock()
                .unwrap()
                .clips
                .iter()
                .find(|c| c.id == clip.id)
                .cloned();
            self.open_editor(
                Some(
                    current
                        .filter(|c| self.editor.editor_path(c).is_some())
                        .unwrap_or(clip),
                ),
                now,
            );
        }
    }

    fn ask_restore(&mut self, clip: Clip) {
        if clip.edited() {
            self.say_hint(if self.editor.linked_project(&clip).is_some() {
                crate::t("Готовый файл не найден. Верни его в прежнюю папку или выбери «Продолжить проект» и экспортируй заново.")
            } else {
                crate::t("Готовый файл не найден. Верни его в прежнюю папку или добавь заново через «Клипы».")
            });
            return;
        }
        if self.eng.is_busy() {
            self.say_hint(crate::t("Файла нет на диске. Дождись конца текущей задачи, чтобы восстановить его."));
            return;
        }
        let Some(source) = history::Source::for_restore(&clip) else {
            self.say_hint(crate::t("Файл не найден. Видео с компьютера можно добавить в разделе «Клипы»."));
            return;
        };
        let size = self
            .history
            .entries
            .iter()
            .find(|e| e.clip.id == clip.id)
            .and_then(|e| e.size);
        let draft = self.editor.recovery_target(&clip.id);
        self.restore = Some(history::Confirm::new(clip, source, &self.eng.cfg(), size, draft));
    }

    pub(super) fn restore_window(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.restore.take() else { return };
        d.poll();
        let local = matches!(d.source, history::Source::Local(..));
        let direct = matches!(d.source, history::Source::Direct(_));
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(Id::unique("restore_clip"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22))
            .show(ui.ctx(), |ui| {
                ui.set_width(440.0);
                let title = if d.clip.is_full_recording() {
                    crate::t("Скачать всю запись ещё раз?")
                } else if local {
                    crate::t("Восстановить клип?")
                } else if direct {
                    crate::t("Скачать клип ещё раз?")
                } else {
                    crate::t("Скачать фрагмент записи?")
                };
                w::title(ui, p, title, w::T_TITLE);
                w::wrap(ui, p, d.clip.title.clone(), w::T_TEXT, false);
                if let Some((start, len)) = match &d.source {
                    history::Source::Local(_, t, l)
                    | history::Source::Section(_, t, l)
                    | history::Source::TwitchVod(_, t, l) => Some((*t, *l)),
                    _ => None,
                } {
                    w::label(
                        ui,
                        p,
                        crate::tf!("Отрезок {} — {}", fmt_offset(start), fmt_offset(start + len)),
                        w::T_HINT,
                        true,
                    );
                }
                w::wrap(ui, p, d.estimate.clone(), w::T_TEXT, false);
                let note = if d.clip.edited() {
                    crate::t("Сохранилась ссылка на исходник. Экспортированные правки по ней восстановить нельзя.")
                } else if self.editor.has_draft(&d.clip.id) {
                    crate::t("Черновик сохранён. После восстановления FastClipper проверит, тот ли это исходник.")
                } else {
                    crate::t("После восстановления клип откроется в редакторе.")
                };
                if let Some(warning) = d.recording.notice() {
                    w::wrap(ui, p, warning, w::T_TEXT, false);
                } else {
                    w::wrap(ui, p, note, w::T_HINT, true);
                }
                if d.waiting {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                }
                ui.add_space(w::GAP_S);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), w::CTL_H),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let enabled = d.recording.allowed() && !d.waiting && !self.eng.is_busy();
                        go = w::button_dim(
                            ui,
                            p,
                            if matches!(d.recording, crate::store::RecordingCheck::Legacy(_)) {
                                "Использовать файл"
                            } else if local {
                                "Восстановить"
                            } else {
                                "Скачать"
                            },
                            Kind::Accent,
                            enabled,
                            false,
                        )
                        .clicked()
                            && enabled;
                        cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
                    },
                );
            });
        if go {
            d.start(&self.eng);
        } else if !cancel && !modal.should_close() {
            self.restore = Some(d);
        }
    }

    pub(super) fn remember_source(
        &mut self,
        c: &Clip,
        mut title: crate::cinema::Title,
        n: crate::cinema::Number,
        source: String,
    ) {
        if let Some(saved) = self.editor.shelf.get(&title.id) {
            let mut latest = saved.clone();
            latest.merge_details(title);
            title = latest;
        }
        title.ensure(n).connect(source);
        if let Some(remote) = crate::cinema::Online::from_clip(c) {
            title.voice.clone_from(&remote.voice);
            title.ensure(n).online = Some(remote);
        }
        self.editor.shelf.update(title);
    }

    pub(super) fn cancel_editor_open(&mut self) {
        self.pending_editor_group = None;
        self.video_tools.cancel();
        self.draft_open_choice = None;
        if let Some(job) = self.opening_editor.take() {
            job.store(true, std::sync::atomic::Ordering::Release);
            if self.status == crate::t("Проверяю исходник…") {
                self.status.clear();
            }
        }
    }

    pub(super) fn open_editor_group(&mut self, clips: Vec<Clip>, now: f64) {
        let Some((clip, path)) = self.editor.group_start(&clips) else {
            self.open_editor(clips.into_iter().next(), now);
            return;
        };
        self.cancel_editor_open();
        self.pending_editor_group = Some(PendingGroup {
            clips,
            first_id: clip.id.clone(),
            next: 0,
        });
        self.begin_editor_open(clip, path, false, now);
    }

    pub fn open_editor(&mut self, c: Option<Clip>, now: f64) {
        self.cancel_editor_open();
        let Some(c) = c else {
            self.say_hint(crate::t("Сначала выбери клип в списке."));
            return;
        };
        let Some(path) = self.editor.editor_path(&c).map(str::to_owned) else {
            if self.editor.has_draft(&c.id) {
                self.draft_open_choice = Some(DraftOpenChoice {
                    clip: c,
                    media: None,
                    gate: None,
                });
            } else {
                self.ask_restore(c);
            }
            return;
        };
        self.begin_editor_open(c, path, false, now);
    }

    pub(super) fn open_editor_at(&mut self, c: Clip, path: String, chosen: bool, now: f64) {
        // Relinking a draft continues the same selection, including any
        // earlier failed tabs. A separate restoration starts a new request.
        let group = self.pending_editor_group.take().filter(|group| {
            chosen && group.clips.iter().any(|clip| clip.id == c.id)
        });
        self.cancel_editor_open();
        self.pending_editor_group = group;
        self.begin_editor_open(c, path, chosen, now);
    }

    fn begin_editor_open(&mut self, c: Clip, path: String, chosen: bool, now: f64) {
        if std::env::var_os("FC_TEST").is_some() && self.video_tools.available() {
            self.open_editor_checked(c, path, chosen, now);
        } else {
            self.check_editor_tool(c, path, chosen);
        }
    }

    /// Only a read failure can advance the selection. Draft conflicts and
    /// cancellations must still reach the user or stop the whole operation.
    pub(super) fn next_editor_source(&mut self, error: String) -> Option<(Clip, String)> {
        let Some(group) = self.pending_editor_group.as_mut() else {
            self.say_err(error);
            return None;
        };
        if let Some(source) = group.next_source(|clip| self.editor.editor_path(clip).map(str::to_owned)) {
            return Some(source);
        }
        let multiple = group.clips.len() > 1;
        self.pending_editor_group = None;
        if multiple {
            self.say_err(crate::t("Не удалось открыть ни один выбранный клип. Проверь исходники и FFmpeg."));
        } else {
            self.say_err(error);
        }
        None
    }

    pub(super) fn open_editor_checked(&mut self, c: Clip, path: String, chosen: bool, now: f64) {
        // Scripted fixtures intentionally step in a deterministic order.
        let scope = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if std::env::var_os("FC_TEST").is_some() {
            let (mut clip, mut path, mut chosen) = (c, path, chosen);
            loop {
                match crate::editor_ui::PreparedMedia::read(&path, chosen, &scope) {
                    Ok(media) => return self.finish_editor_open(clip, now, media),
                    Err(error) => {
                        let Some(next) = self.next_editor_source(error) else {
                            return;
                        };
                        (clip, path) = next;
                        chosen = false;
                    }
                }
            }
        }
        self.opening_editor = Some(scope.clone());
        self.say(crate::t("Проверяю исходник…"));
        let tx = self.eng.tx.clone();
        let ctx = self.editor.ctx().clone();
        std::thread::spawn(move || {
            let media = crate::editor_ui::PreparedMedia::read(&path, chosen, &scope).map(Box::new);
            if !scope.load(std::sync::atomic::Ordering::Acquire) {
                let _ = tx.send(Event::EditorPrepared {
                    clip: c,
                    scope,
                    media,
                });
                ctx.request_repaint();
            }
        });
    }

    pub(super) fn finish_editor_open(&mut self, c: Clip, now: f64, media: crate::editor_ui::PreparedMedia) {
        use crate::editor_ui::DraftGate;
        match self.editor.draft_gate(&c, &media) {
            Ok(DraftGate::Ready) => self.accept_editor_open(c, now, media, false),
            Ok(gate) => {
                self.status.clear();
                self.draft_open_choice = Some(DraftOpenChoice {
                    clip: c,
                    media: Some(media),
                    gate: Some(gate),
                });
            }
            Err(error) => self.say_err(error),
        }
    }

    pub(super) fn accept_editor_open(
        &mut self,
        mut c: Clip,
        now: f64,
        media: crate::editor_ui::PreparedMedia,
        confirm_legacy: bool,
    ) {
        let chat = crate::chat_lines::take_chat_view(&mut c);
        let cue = c
            .rest
            .remove("_fc_open_source_at")
            .and_then(|v| v.as_f64())
            .filter(|&t| t.is_finite() && t >= 0. && c.is_full_recording() && c.src == media.path());
        let group = self.pending_editor_group.take();
        let skipped = group.as_ref().is_some_and(|group| group.first_id != c.id);
        let group = group.map(|group| group.clips);
        if media.was_chosen() && c.src != media.path() {
            c.replace_editor_source(media.path());
        }
        let mut video_change = None;
        if c.tracked_video().is_some_and(|file| file == media.path())
            && let Some(key) = media.media_revision()
        {
            let previous = c.clone();
            if c.refresh_video(&key, media.duration()) {
                video_change = Some((previous, key));
            }
        }
        match self.editor.load_prepared(&c, media, confirm_legacy) {
            Ok(msg) => {
                if let Some((previous, key)) = video_change {
                    clip_thumb::sync_video(&self.store, &self.eng.reviews, &previous, &key, c.duration);
                    self.thumbs.remove(&c.id);
                }
                let grouped = self.editor.commit_queue(c.clone(), group);
                self.editor.from_desktop = self.tab == DESKTOP_TAB;
                self.cinema.editor_opened(&self.editor);
                if let Some(at) = cue
                    && self.editor.e.path == c.src
                {
                    self.editor.preview_cinema_cue(at);
                }
                if let Some(view) = chat {
                    self.editor.open_chat_view(view);
                }
                if grouped && skipped {
                    let hint = crate::t("Часть клипов не открылась. Перешёл к следующему. Проверь файлы в пропущенных вкладках.");
                    self.say_hint(match msg {
                        Some(note) => format!("{hint} {note}"),
                        None => hint.to_owned(),
                    });
                } else if let Some(note) = msg {
                    self.say(note);
                } else if grouped && self.editor.queue.len() > 1 {
                    self.say(self.opened_tabs_hint());
                } else if self.status == crate::t("Проверяю исходник…") {
                    self.status.clear();
                }
                self.go_tab(1, now);
            }
            Err(error) => self.say_err(error),
        }
    }

    pub(super) fn draft_source_window(&mut self, ui: &mut Ui, p: &Pal) {
        use crate::editor_ui::DraftGate;
        let Some(mut choice) = self.draft_open_choice.take() else {
            return;
        };
        let (mut cancel, mut accept, mut choose, mut clean, mut recover) =
            (false, false, false, false, false);
        let modal=egui::Modal::new(Id::unique("draft_source_confirmation")).backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22)).show(ui.ctx(),|ui| {
                ui.set_width(444.);
                let (title,body)=match choice.gate {
                    Some(DraftGate::Unread)=>(crate::t("Не удалось прочитать черновик"),
                        crate::t("Старый файл останется на диске. Можно закрыть это окно и повторить попытку или начать отдельный проект.")),
                    Some(DraftGate::Legacy)=>(crate::t("Подтвердить исходник старого черновика?"),
                        crate::t("Этот черновик создан до проверки исходников. Длина и пропорции совпадают, но этого недостаточно. Если это точно тот же ролик, можно продолжить. Субтитры и области останутся; автоматические проверки нужно выполнить заново.")),
                    Some(DraftGate::Geometry)=>(crate::t("Этот файл не подходит черновику"),
                        crate::t("Длина или пропорции изменились. Черновик остался без изменений. Найди оригинал или открой этот файл как отдельный проект без старых правок.")),
                    None=>(crate::t("Исходник черновика не найден"),
                        crate::t("Черновик остался без изменений. Если файл перенесли или переименовали, укажи, где он находится.")),
                    _=>(crate::t("Это не исходник черновика"),
                        crate::t("Содержимое файла отличается. Старые правки и маски не будут применены к этому видео. Найди оригинал или открой отдельный проект без старых правок.")),
                };
                w::title(ui,p,title,w::T_TITLE);
                w::wrap(ui,p,body,w::T_TEXT,false);
                if let Some(old)=self.editor.draft_source_name(&choice.clip.id) {
                    w::wrap(ui,p,crate::tf!("В черновике: {old}"),w::T_HINT,true);
                }
                if let Some(new)=choice.media.as_ref().and_then(|media|Path::new(media.path()).file_name()) {
                    w::wrap(ui,p,crate::tf!("Выбран: {}",new.to_string_lossy()),w::T_HINT,true);
                }
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui| {
                    accept=choice.gate==Some(DraftGate::Legacy)
                        && w::button(ui,p,"Это тот же ролик",Kind::Accent).clicked();
                    choose=w::button(ui,p,"Выбрать исходник…",Kind::Soft).clicked();
                    clean=choice.media.is_some() && w::button(ui,p,"Новый проект без правок",Kind::Soft).clicked();
                    recover=choice.media.is_none() && history::Source::for_restore(&choice.clip).is_some()
                        && w::button(ui,p,"Восстановить…",Kind::Soft).clicked();
                    cancel=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                });
            });
        if accept {
            if let Some(media) = choice.media.take() {
                self.accept_editor_open(choice.clip, self.now(), media, true);
            }
        } else if choose {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(crate::t("Видео"), crate::edit::VID_EXT)
                .pick_file()
            {
                if let Some(path) = path.to_str() {
                    self.open_editor_at(choice.clip, path.to_owned(), true, self.now());
                } else {
                    self.say_err(crate::t("Имя выбранного файла не удалось прочитать. Черновик сохранён."));
                    self.draft_open_choice = Some(choice);
                }
            } else {
                self.draft_open_choice = Some(choice);
            }
        } else if recover {
            self.ask_restore(choice.clip);
        } else if clean {
            let Some(mut media) = choice.media.take() else {
                return;
            };
            let file = media.path().to_owned();
            let mut new = Clip {
                id: crate::editor_ui::new_clean_project_id(),
                source: "Файл".into(),
                src: file.clone(),
                files: vec![file.clone()],
                duration: media.duration(),
                title: crate::tf!("{} · новый проект", choice.clip.title),
                created: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                ..Default::default()
            };
            new.rest.insert("source_path".into(), file.into());
            media.use_as_clean_project();
            self.accept_editor_open(new, self.now(), media, false);
        } else if !cancel && !modal.should_close() {
            self.draft_open_choice = Some(choice);
        } else {
            self.pending_editor_group = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_a_draft_source_keeps_the_pending_project_tabs() {
        const CHILD: &str = "FC_RELINK_TABS_TEST";
        if std::env::var_os(CHILD).is_none() {
            let dir = crate::export_queue::testkit::temporary();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, &dir.0)
                .env("FC_PROFILE_DIR", dir.0.join("profile"))
                .env("FC_TEST", &dir.0)
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            return;
        }
        let dir = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
        assert_eq!(store::app_dir(), dir.join("profile"));
        let mut app = App::new(&eframe::CreationContext::_new_kittest(egui::Context::default()));
        let clips = ["a", "b"].map(|id| Clip { id: id.into(), ..Default::default() });
        // The source picker takes the conflict out of the dialog before
        // handing the selected path to open_editor_at. No decoder is needed
        // to check the handoff while the video tool probe is still pending.
        app.pending_editor_group = Some(PendingGroup {
            clips: clips.to_vec(), first_id: "a".into(), next: 0,
        });
        let picked = dir.join("moved.mp4").to_string_lossy().into_owned();
        app.open_editor_at(clips[0].clone(), picked.clone(), true, 1.);
        assert!(app.video_tools.waiting());
        let group = app.pending_editor_group.as_ref().expect("relink discarded the other tabs");
        assert_eq!(group.clips.iter().map(|c| &*c.id).collect::<Vec<_>>(), ["a", "b"]);
        assert!(app.editor.queue.is_empty(), "commit only after checking the chosen file");
        app.cancel_editor_open();
        assert!(app.pending_editor_group.is_none() && !app.video_tools.waiting());

        // A different request must not inherit the previous selection.
        for (id, chosen) in [("a", false), ("other", true)] {
            app.pending_editor_group = Some(PendingGroup {
                clips: clips.to_vec(), first_id: "a".into(), next: 0,
            });
            let clip = Clip { id: id.into(), ..Default::default() };
            app.open_editor_at(clip, picked.clone(), chosen, 2.);
            assert!(app.pending_editor_group.is_none());
            app.cancel_editor_open();
        }
    }

    #[test]
    fn failed_first_choice_retries_others_once_without_reordering_the_group() {
        let clips = ["missing", "corrupt", "current", "good"].map(|id| Clip {
            id: id.into(),
            ..Default::default()
        });
        let mut group = PendingGroup {
            clips: clips.into(),
            first_id: "current".into(),
            next: 0,
        };
        let resolve = |clip: &Clip| (clip.id != "missing").then(|| format!("{}.mp4", clip.id));
        assert_eq!(group.next_source(resolve).unwrap().1, "corrupt.mp4");
        assert_eq!(group.next_source(resolve).unwrap().1, "good.mp4");
        assert!(group.next_source(resolve).is_none());
        assert_eq!(
            group.clips.iter().map(|c| &*c.id).collect::<Vec<_>>(),
            ["missing", "corrupt", "current", "good"]
        );
    }
}
