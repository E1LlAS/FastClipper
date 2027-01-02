//! Загрузка проекта и переходы по очереди доступных источников.
use super::*;

#[test]
fn queue_tab_restores_only_the_last_available_export_of_its_project() {
    let temp = crate::live::SessionDir::new("editor-project-exports").unwrap();
    let mut editor = super::responsive_editor_tests::test_editor();
    let render = |project: &str, name: &str| {
        let file = temp.0.join(name);
        std::fs::write(&file, b"export").unwrap();
        let mut clip = Clip {
            id: format!("export-{name}"),
            title: "Same title".into(),
            source: "Редактор".into(),
            files: vec![file.to_string_lossy().into_owned()],
            ..Default::default()
        };
        clip.rest.insert("project_id".into(), project.into());
        clip.claim_created_file(&file).unwrap();
        clip
    };
    let a = Clip { id: "project-a".into(), ..Default::default() };
    let b = Clip { id: "project-b".into(), ..Default::default() };
    let old = render(&a.id, "old.mp4");
    let new = render(&a.id, "latest.mkv");
    let other = render(&b.id, "other.mov");
    editor.store.lock().unwrap().clips = vec![other.clone(), new.clone(), old.clone()];
    editor.queue = vec![a.clone(), b.clone()];
    editor.clip = Some(b.clone());
    editor.restore_last_export(&b.id);
    assert_eq!(editor.exported_file(), Some(other.files[0].as_str()));
    editor.saved_ok = true;
    editor.clip = Some(a.clone());
    editor.restore_last_export(&a.id);
    assert_eq!(editor.exported_file(), Some(new.files[0].as_str()));
    assert!(!editor.saved_ok);

    std::fs::rename(&new.files[0], temp.0.join("moved.mkv")).unwrap();
    editor.restore_last_export(&a.id);
    assert_eq!(editor.exported_file(), Some(old.files[0].as_str()));
    std::fs::write(&new.files[0], b"unrelated replacement").unwrap();
    std::fs::remove_file(&old.files[0]).unwrap();
    editor.saved_ids.insert(a.id.clone());
    editor.restore_last_export(&a.id);
    assert!(editor.exported_file().is_none());
    assert!(!editor.saved_ids.contains(&a.id));
}

impl EditorUi {
    // Exported clips are inserted at the front of the catalog, including jobs
    // completed while another tab was active. Never infer a link from the name.
    pub(super) fn restore_last_export(&mut self, project: &str) {
        let candidates: Vec<_> = self.store.lock().unwrap().clips.iter()
            .filter(|clip| clip.project_id() == Some(project))
            .filter_map(|clip| Some((
                clip.tracked_video()?.clone(),
                clip.video_revision().map(str::to_owned),
                clip.owned_media(),
            )))
            .collect();
        // Check files outside the catalog lock. Another file may have taken
        // the place of a renamed export, even under the same version number.
        self.last_saved = candidates.into_iter().find_map(|(file, revision, receipts)| {
            let path = Path::new(&file);
            let ext = path.extension()?.to_str()?;
            if !path.is_absolute() || !store::ExportFormat::ALL.iter().any(|f| ext.eq_ignore_ascii_case(f.extension())) {
                return None;
            }
            if !receipts.is_empty() || revision.is_some() {
                let actual = store::OwnedMedia::inspect(path).ok()?;
                if !receipts.is_empty() {
                    if !receipts.contains(&actual) { return None; }
                } else if revision? != actual.video_revision() {
                    return None;
                }
            } else if !path.is_file() {
                return None;
            }
            Some(file)
        });
        // A catalog entry proves that a file was exported, not that it matches
        // the current draft. Only the matching queue completion sets saved_ok.
        self.saved_ok = false;
        if self.last_saved.is_none() {
            self.saved_ids.remove(project);
        }
    }

    /// Synchronous entry point for the isolated scripted editor checks.
    pub fn load(&mut self, c: &Clip) -> Result<Option<String>, String> {
        let path = self
            .editor_path(c)
            .ok_or(crate::t("Файл клипа не найден: его удалили или переместили."))?;
        let media = PreparedMedia::read(path, false, &AtomicBool::new(false))?;
        self.load_prepared(c, media, false)
    }

    pub(crate) fn draft_gate(&mut self, c: &Clip, media: &PreparedMedia) -> Result<DraftGate, String> {
        if !media.is_current() || (!media.chosen && self.editor_path(c) != Some(media.path())) {
            return Err(crate::t("Исходник изменился во время проверки. Открой его снова.").into());
        }
        if self.poll_transcription() {
            return Err(crate::t("Дождись распознавания речи или останови его в субтитрах перед сменой клипа.").into());
        }
        self.poll_translation();
        if self.translating() {
            return Err(crate::t("Дождись перевода или останови его в субтитрах перед сменой клипа.").into());
        }
        self.poll_speakers();
        if self.speaker_job.is_some() {
            return Err(crate::t("Дождись распознавания голосов или останови его в субтитрах перед сменой клипа.").into());
        }
        // If the current editor still has unsaved work, capture its original
        // proof before admitting any other source for the same clip ID.
        self.remember_draft(true);
        if !self.drafts.contains_key(&c.id) && draft_path(&c.id).try_exists().unwrap_or(true) {
            return Ok(DraftGate::Unread);
        }
        let Some(d) = self.drafts.get(&c.id) else {
            return Ok(DraftGate::Ready);
        };
        if d.source.as_ref().is_some_and(|source| source != media.source()) {
            return Ok(DraftGate::Different);
        }
        if !sequence::media(&d.edit).compatible(media.opened.size, media.opened.dur) {
            return Ok(DraftGate::Geometry);
        }
        Ok(if d.source.is_some() {
            DraftGate::Ready
        } else {
            DraftGate::Legacy
        })
    }

    pub(crate) fn load_prepared(
        &mut self,
        c: &Clip,
        media: PreparedMedia,
        confirm_legacy: bool,
    ) -> Result<Option<String>, String> {
        if self.board.as_ref().is_some_and(sequence::Board::pending) {
            return Err(crate::t("Сначала примени изменения основной дорожки или закрой её.").into());
        }
        self.collect_asset_results();
        if self.assets_pending() {
            return Err(crate::t("Дождись завершения загрузки медиа перед сменой клипа.").into());
        }
        let gate = self.draft_gate(c, &media)?;
        match gate {
            DraftGate::Ready => (),
            DraftGate::Legacy if confirm_legacy => (),
            DraftGate::Legacy => {
                return Err(crate::t("Исходник старого черновика не подтверждён. Правки сохранены.").into());
            }
            DraftGate::Different => return Err(crate::t("Это другой исходник. Старый черновик не изменён.").into()),
            DraftGate::Unread => return Err(crate::t("Не удалось прочитать черновик. Файл сохранён.").into()),
            DraftGate::Geometry => {
                return Err(crate::t("Размеры или длина исходника не подходят черновику. Правки сохранены.").into());
            }
        }
        let path = media.path().to_owned();
        let source = media.source().clone();
        let bound = c.chat_for_media(media.media_revision().as_deref(), media.duration());
        let c = bound.as_ref();
        let binding = crate::cinema::Binding::from_clip(c);
        let horizontal = self.store.lock().unwrap().cfg.format == "horizontal";
        if gate == DraftGate::Ready
            && self.active_source.as_ref() == Some(&source)
            && (self.opened_horizontal == horizontal || self.has_draft(&c.id))
            && self.e.path == path
            && self.clip.as_ref().is_some_and(|k| k.id == c.id)
            && self.cinema_key() == binding
            && !self.saved_ok
        {
            // A byte-identical copy has the same draft digest, but may be
            // a different file for chat purposes. Keep the in-progress edit.
            if self.clip.as_ref().is_some_and(|previous| {
                previous.chat_current() != c.chat_current()
                    || previous.video_revision() != c.video_revision()
                    || previous.rest.get("chat_lines") != c.rest.get("chat_lines")
            }) {
                self.chat.refresh_source(c, &self.e);
                self.clip = Some(c.clone());
            }
            self.restore_last_export(&c.id);
            if let Some(key) = binding.as_ref() {
                self.shelf.mark_open(key, c);
                self.remember_episode(true);
            }
            self.eng.emit(Event::EditorOpened(c.clone()));
            return Ok(None);
        }
        let draft = self.drafts.get(&c.id).cloned();
        let relocate = draft
            .as_ref()
            .is_some_and(|d| sequence::original(&d.edit) != path);
        if let Some(d) = &draft
            && d.edit.reel.is_some()
            && !Path::new(&d.edit.path).is_file()
        {
            return Err(crate::t("Не найден файл собранной дорожки. Черновик сохранён.").into());
        }
        self.board = None;
        self.opened_horizontal = horizontal;
        let clean = media.clean;
        let (opened, voices) = (media.opened, media.voices);
        self.active_source = Some(source.clone());
        censor::stop_audition();
        self.player.stop();
        self.timeline_tools = TimelineTools::default();
        self.cam_job = None;
        self.motion_job = None;
        self.trim_job = None;
        self.music_audio = None;
        self.library.reset_clip();
        self.bn_library = None;
        self.bn_prepare = false;
        self.previews.reset();
        self.clear_stock_frame();
        self.banner_previews.clear();
        self.audition_end = None;
        let keep_sub = self.e.sub.clone();
        let stock = if clean {
            (None, (16, 9))
        } else {
            (self.e.stock.clone(), self.e.stock_size)
        };
        self.auto_blur = Default::default();
        self.studio = Default::default();
        self.director = Default::default();
        self.cam_each_frame = false;
        self.e = opened;
        self.stock_revision = self.stock_revision.wrapping_add(1);
        self.audio_ab = None;
        self.track_selection = Default::default();
        self.voices = voices;
        self.e.sub = keep_sub;
        (self.e.stock, self.e.stock_size) = stock;
        self.shape_panel = None;
        self.clip = Some(c.clone());
        self.timeline_zoom = 1.0;
        self.timeline_start = 0.0;
        self.narrow_page = 0;
        self.output_options = false;
        self.narrow_tool_view = None;
        self.desc = c.desc.clone();
        self.sub_sel = None;
        self.sub_note = (String::new(), false);
        self.restore_last_export(&c.id);
        self.grab = None;
        self.bn_hold = None;
        self.last_hold_end = None;
        self.time_sel = None;
        self.scrub = None;
        self.track_drag = None;
        self.line_drag = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        self.cancel_recognition();
        self.censor_words = None;
        self.censor_matches = None;
        self.frame_img = None;
        self.text_input.clear();
        self.blur_drag = None;
        self.blur_preview = Default::default();
        self.large_preview = None;
        self.frame_blurs.clear();
        self.frame_raw = None;
        self.frame_tex = None;
        let mut note = None;
        let mut resume = None;
        if let Some(d) = draft {
            let (size, dur, has_audio) = (self.e.size, self.e.dur, self.e.has_audio);
            self.draft_baseline = d.opened_baseline();
            self.e = d.edit;
            if let Some(reel) = &mut self.e.reel {
                reel.relocate_original(&path, &source);
                sequence::refresh_chat_lengths(&mut self.e);
                self.voices.clear();
            } else {
                self.e.path = path.clone();
                if gate == DraftGate::Legacy {
                    self.e.words.clear();
                    self.e.speech_origin = None;
                    self.e.visual_coverage = None;
                    for mask in self.e.blurs.iter_mut().filter(|mask| mask.auto) {
                        mask.review = true;
                    }
                    if let Some(origin) = SpeechOrigin::capture(&self.e) {
                        let ranges = self
                            .e
                            .ranges
                            .iter()
                            .filter(|r| !r.cut && r.beep > 0.)
                            .cloned()
                            .collect::<Vec<_>>();
                        self.tag_speech_signals(&origin, &ranges);
                    }
                    for tag in &mut self.e.speech_signals {
                        tag.invalidate();
                    }
                    note=Some(crate::t("Черновик открыт. Проверь субтитры, сигналы и области 18+; автоматические проверки нужно запустить заново.").into());
                }
                self.e.size = size;
                self.e.dur = dur;
                self.e.has_audio = has_audio;
                self.e.b = self.e.b.min(dur);
            }
            self.desc = d.desc;
            self.sub_per = d.sub_per;
            resume = Some(d.position.clamp(0.0, self.e.dur.max(0.0)));
            self.stock_tex = None;
            self.stock_img = None;
            self.stock_play.reset();
            if let Some(stock) = self.e.stock.clone() {
                self.pick_stock(&stock);
            }
        } else if !clean
            && let Some(pr) = self
                .presets
                .auto
                .clone()
                .and_then(|n| self.presets.get(&n).cloned())
                .filter(|pr| !horizontal || pr.mode == "wide")
        {
            note = Some(self.apply_preset_now(&pr));
        } else if horizontal {
            // The preview and renderer both use Edit::out_size. Choose the
            // canvas before the webcam cache or any background detector runs.
            self.e.mode = "wide".into();
        } else if !clean && self.e.mode != "frame" && binding.is_none() {
            // свой шаблон не выбран: рамки ставит поиск вебки (вертикальным клипам он не нужен)
            let shots = crate::studio_link::layouts(c);
            if shots.is_empty() {
                self.prepare_auto_cam(&path);
            } else {
                self.e.apply_cam_scenes(&shots);
                note = Some(crate::t("Рамки вебки взяты из сцен OBS").into());
            }
        }
        self.chat = super::chat::Panel::for_source(c, &self.e);
        self.beep_sound = self
            .e
            .ranges
            .iter()
            .rev()
            .find(|r| !r.cut && r.beep > 0.0)
            .map(|r| r.sound)
            .unwrap_or_default();
        if let Some(key) = &binding {
            let (time, voice) = self.shelf.resume(key, c, &self.voices);
            if self
                .shelf
                .get(&key.id)
                .and_then(|t| t.get(key.number))
                .is_some_and(|ep| ep.clip_id == c.id)
            {
                resume = Some(time);
            }
            if let Some(voice) = voice
                && self.voices.len() > 1
            {
                self.e.audio_track = Some(voice);
            }
            self.shelf.mark_open(key, c);
        }
        self.e.audio_track = (self.voices.len() > 1).then(|| {
            self.e
                .audio_track
                .filter(|i| *i < self.voices.len())
                .or_else(|| self.voices.iter().position(|v| v.default))
                .unwrap_or(0)
        });
        self.player.open(&self.e.path, self.e.size);
        self.player.audio_track = self.e.audio_track;
        self.player.set_speed(self.e.speed);
        self.player.set_volume(self.e.volume);
        self.refresh_assets();
        self.draft_last = draft_stamp(&self.e, &self.desc);
        if !self.has_draft(&c.id) {
            self.draft_baseline = self.draft_last.clone();
        }
        if let Some(pos) = resume {
            self.player.seek(pos.clamp(0., (self.e.dur - 0.04).max(0.)));
        }
        if gate == DraftGate::Legacy || relocate {
            if let Some(saved) = self.drafts.get_mut(&c.id) {
                saved.source = self.active_source.clone();
                saved.edit = self.e.clone();
            }
            self.sync_draft(&c.id);
        }
        self.remember_episode(true);
        self.dirty = false;
        // у нового клипа своя история правок
        self.undo.clear();
        self.subtitle_query.clear();
        self.semantic_scan = None;
        self.semantic_matches = None;
        self.duplicate_scan = None;
        self.duplicate_matches.clear();
        self.redo.clear();
        self.hist_base = self.e.clone();
        self.hist_stamp = stamp(&self.e);
        self.eng.emit(Event::EditorOpened(c.clone()));
        if let Some(n) = note {
            return Ok(Some(n));
        }
        Ok(self.portrait_at_original_size().then(|| Self::portrait_hint().into()))
    }

    /// Prepare a selection without changing the open project or its tabs.
    /// Keep unavailable clips in the group so they can be restored individually.
    pub(crate) fn group_start(&self, clips: &[Clip]) -> Option<(Clip, String)> {
        let current = self
            .clip
            .as_ref()
            .filter(|_| !self.saved_ok)
            .and_then(|current| clips.iter().find(|c| c.id == current.id));
        current
            .into_iter()
            .chain(clips)
            .find_map(|clip| self.editor_path(clip).map(|path| (clip.clone(), path.to_owned())))
    }

    pub(crate) fn commit_queue(&mut self, opened: Clip, group: Option<Vec<Clip>>) -> bool {
        let grouped = group
            .as_ref()
            .is_some_and(|clips| clips.iter().any(|c| c.id == opened.id));
        if let Some(clips) = group.filter(|_| grouped) {
            if self.queue.iter().map(|c| &c.id).ne(clips.iter().map(|c| &c.id)) {
                self.saved_ids.clear();
            }
            self.queue = clips;
        }
        if let Some(slot) = self.queue.iter_mut().find(|c| c.id == opened.id) {
            *slot = opened;
        } else {
            self.queue = vec![opened];
        }
        grouped
    }

    /// Состояние вкладки: 0 — исходник, 1 — правки, 2 — экспорт, 3 — черновик,
    /// 4 — запись в процессе, 5 — запись не удалась.
    pub fn queue_view(&self) -> Vec<(Clip, u8, bool)> {
        let cur = self.clip.as_ref().map(|c| c.id.as_str());
        // The baseline is the original source, even after a successful save.
        // draft_last is the in-memory revision, so check the disk writer too.
        let changed = cur.is_some() && draft_stamp(&self.e, &self.desc) != self.draft_last;
        self.queue
            .iter()
            .map(|c| {
                let open = Some(c.id.as_str()) == cur;
                let st = if self.draft_retry.contains(&c.id) {
                    5
                } else if open && changed {
                    1
                } else if self.writes.pending().any(|id| id == &c.id) {
                    4
                } else if self.saved_ids.contains(&c.id) {
                    2
                } else if self.has_draft(&c.id) {
                    3
                } else {
                    0
                };
                (c.clone(), st, open)
            })
            .collect()
    }

    /// Какой по счёту клип очереди открыт.
    pub(super) fn queue_pos(&self) -> Option<usize> {
        let id = &self.clip.as_ref()?.id;
        self.queue.iter().position(|c| &c.id == id)
    }

    /// Переходит к соседнему клипу очереди. Несохранённые правки текущего запоминаются и вернутся вместе с ним.
    pub fn queue_go(&mut self, to: usize) {
        let Some(next) = self.queue.get(to).cloned() else {
            return;
        };
        if self.clip.as_ref().is_some_and(|cur| cur.id == next.id) {
            return;
        }
        if self.editor_path(&next).is_none() {
            self.eng.emit(Event::NeedRestore(next));
            return;
        }
        if !cfg!(test) && std::env::var_os("FC_TEST").is_none() {
            self.eng.emit(Event::OpenEditor(next));
            return;
        }
        match self.load(&next) {
            Ok(_) => {
                self.say(crate::tf!(
                    "Клип {} из {}: {}",
                    to + 1,
                    self.queue.len(),
                    next.title.chars().take(50).collect::<String>()
                ));
            }
            Err(e) => self.eng.emit(Event::Say(e)),
        }
    }
}
