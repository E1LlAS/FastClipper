//! Управление окном из локальных сценариев проверки.
use super::*;

impl App {
    #[cfg(debug_assertions)]
    pub(crate) fn test_home_actions(&mut self, step: &str) -> String {
        let current = self.now();
        match step {
            "clear" => {
                self.clip_link.clear();
                self.clip_target = None;
                self.focus_clip_link = false;
                self.editor.ctx().memory_mut(|m| m.stop_text_input());
            }
            "two" => {
                self.lists[0].sel = self.visible(0).into_iter().take(2).map(|c| c.id).collect();
            }
            "edit" => {
                if self.tab == 1 && !self.editor.e.path.is_empty() {
                    self.editor.e.speed = 1.25;
                    self.go_tab(0, current);
                    self.lists[0].sel.clear();
                }
            }
            "home" => {
                self.go_tab(0, current);
                self.lists[0].sel.clear();
            }
            _ => {}
        }
        format!("step={step} tab={} group={} speed={} history={} draft={} selected={} collapsed={} loaded={} target={:?} modal={} busy={}",
            self.tab, self.editor.queue.len(), self.editor.e.speed, self.history.entries.len(), self.editor.current_draft(),
            self.lists[0].sel.len(), self.cfg(|c| c.streamers_collapsed), !self.editor.e.path.is_empty(),
            self.clip_target.as_ref().map(|t| t.label()), self.recording_dlg.is_some(), self.eng.is_busy())
    }
    #[cfg(debug_assertions)]
    pub(crate) fn test_obs_dock(&mut self, ready: bool, open: bool) {
        self.obs_quick.test_state(&mut self.studio_link, ready, open);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_obs_finish(&mut self) {
        self.obs_quick.close();
        self.studio_link.suspend();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_neural_settings(&self) -> bool {
        self.tab == SETTINGS_TAB && self.desk.settings == SettingsAnchor::Review.page()
    }

    pub fn test_preferences(&mut self, page: usize) {
        self.go_tab(SETTINGS_TAB, self.now());
        self.page = 0;
        self.desk.settings = page;
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_reset_prompt(&mut self, phase: u8) {
        let Some(dir) = std::env::var_os("FC_TEST") else { return };
        let Some(profile) = std::env::var_os("FC_PROFILE_DIR") else { return };
        if std::path::Path::new(&profile) != std::path::Path::new(&dir).join("FastClipperProfile") {
            return;
        }
        let mut data = self.store.lock().unwrap();
        self.key_picker.demo_reset(&mut data.cfg.shortcuts, phase);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_language(&mut self, english: bool, tab: usize) {
        let language = if english { crate::i18n::Language::En } else { crate::i18n::Language::Ru };
        self.set_cfg(|cfg| cfg.ui_language = language);
        crate::i18n::set(language);
        self.setup_dir = (tab == TABS.len()).then(|| store::home().to_string_lossy().into_owned());
        self.go_tab(if tab < TABS.len() { tab } else { 0 }, self.now());
    }

    pub fn test_onboarding(&mut self, advanced: bool) {
        self.desk.advanced = advanced;
    }

    pub fn test_live_profile(&mut self) {
        if let Some(streamer) = self.cfg(|c| c.streamers.first().cloned()) {
            self.edit_live(streamer);
        }
    }

    pub fn test_page(&mut self, i: usize, now: f64) {
        self.page = i;
        self.page_t0 = now;
    }

    pub fn test_yt_clips(&mut self) {
        self.show_video_clips(ORIGINAL);
    }

    pub fn test_yt_preview(&mut self, ctx: &egui::Context, input: &str) {
        if input == "offline" {
            self.video.set_input(self.youtube.offline_test(ctx));
        } else {
            self.video.set_input(input.to_owned());
            self.youtube.lookup(input, ctx);
        }
        self.video.results = true;
    }

    pub fn test_yt_status(&self) -> String {
        self.youtube.test_status()
    }

    pub fn test_history(&mut self, step: u8) -> String {
        let open = |app: &mut Self, id: &str| {
            let clip = app
                .store
                .lock()
                .unwrap()
                .clips
                .iter()
                .find(|c| c.id == id)
                .cloned();
            app.open_editor(clip, app.now());
        };
        match step {
            0 => self.go_tab(HISTORY_TAB, self.now()),
            1 => {
                open(self, "qa-first");
                self.editor.e.speed = 1.25;
            }
            2 => open(self, "qa-second"),
            3 => {
                if let Some(dialog) = self.restore.take()
                    && matches!(dialog.source, history::Source::Local(..))
                        && dialog.clip.id == "qa-first"
                        && !dialog.waiting
                    {
                        dialog.start(&self.eng);
                    }
            }
            _ => {}
        }
        format!(
            "История {} · в работе {} · вкладка {} · скорость {} · подтверждение {}",
            self.history.entries.len(),
            self.editor.has_draft("qa-first"),
            TABS[self.tab],
            self.editor.e.speed,
            self.restore.is_some()
        )
    }

    /// Opt in only on the dedicated, empty screenshot profile. The recording
    /// tour reuses these textures and never needs a remote cover or real video.
    #[cfg(debug_assertions)]
    fn test_library_mode() -> Option<bool> {
        if std::env::var_os("FC_TEST_LIBRARY").is_none()
            || std::env::var_os("FC_PROFILE_DIR").is_some()
            || !std::env::var_os("FC_TEST").is_some_and(|s| !s.is_empty())
        {
            return None;
        }
        match std::env::var("FC_TEST_LIBRARY_CARDS").as_deref() {
            Ok("1") => Some(false),
            Ok("ready") => Some(true),
            _ => None,
        }
    }

    #[cfg(debug_assertions)]
    fn test_library_cards(&mut self) {
        if Self::test_library_mode().is_none() { return; }
        let mut data = self.store.lock().unwrap();
        if !data.clips.is_empty() || !data.cfg.streamers.is_empty() {
            return;
        }
        let login = "studio_fixture";
        data.cfg.streamers.push(store::Streamer {
            login: login.into(), id: "000000000".into(), name: "Studio Fixture".into(),
            watch: false, ..Default::default()
        });
        for (i, title) in [
            "Skyline · The last lap",
            "Большая гонка — решающие секунды финиша и повтор с другой камеры",
            "One more turn",
            "Первые минуты эфира",
            "A very long title with a late reveal · the crowd reacts",
            "Двойная победа",
            "After hours",
            "История одного кадра",
            "Night shift",
        ].into_iter().enumerate() {
            let id = format!("library-fixture-{i}");
            let score = 97 - i as i32 * 8;
            let mut clip = Clip {
                id: id.clone(), title: title.into(), login: login.into(),
                created: format!("2026-12-{}T20:20:00Z", 24 - i), duration: 13. + i as f64 * 8.,
                url: format!("https://example.invalid/{id}"), desc: title.into(),
                score, grade: crate::score::grade(score).into(),
                ..Default::default()
            };
            if i == 1 {
                clip.rest.insert("viewer_mark".into(), true.into());
            }
            if i == 2 {
                // A fresh explanation beside two legacy clips without one.
                let signal = crate::moments::Signals {
                    users: 10, ratio: 5., reactions: 0.55, db: 14., density: 4,
                    ..Default::default()
                };
                (clip.score, clip.why) = signal.rated(&crate::moments::Weights::default());
                clip.grade = crate::score::grade(clip.score).into();
            }
            data.clips.push(clip);
            let tint = [Color32::from_rgb(112, 80, 212), Color32::from_rgb(10, 178, 162),
                Color32::from_rgb(222, 90, 65)][i % 3];
            let pixels = (0..160 * 90).map(|k| {
                let x = k % 160;
                let y = k / 160;
                let horizon = 42 + (x / 8 + i * 5) * 13 % 25;
                if y > horizon { w::lerp(tint, Color32::BLACK, 0.65) }
                else { w::lerp(tint, Color32::WHITE, y as f32 / 130.) }
            }).collect();
            let texture = self.editor.ctx().load_texture(
                &id, egui::ColorImage::new([160, 90], pixels), egui::TextureOptions::LINEAR,
            );
            self.thumbs.insert(id, Thumb::Ready(texture, None));
        }
        drop(data);
        self.test_library_renders(false);
    }

    /// Alternate only the in-memory fixture's render metadata. Keep the two
    /// real pointer selections, thumbnails and chat mark identical in both shots.
    #[cfg(debug_assertions)]
    pub(crate) fn test_library_renders(&mut self, show_renders: bool) {
        let Some(initially_ready) = Self::test_library_mode() else { return };
        let mut data = self.store.lock().unwrap();
        if data.clips.len() != 9 || !data.clips.iter().enumerate().all(|(i, c)| {
            c.login == "studio_fixture" && c.id == format!("library-fixture-{i}")
        }) {
            return;
        }
        let ready = show_renders || initially_ready;
        for (i, c) in data.clips.iter_mut().enumerate() {
            c.source = if ready { "Редактор" } else { ["Эфир", "Клип зрителей", "Запись стрима"][i % 3] }.into();
            c.files.clear();
            if ready {
                let path = store::home().join(format!("{}.mp4", c.id));
                c.files.push(path.to_string_lossy().into_owned());
            }
        }
        self.lists[0].kind = if ready { EDITED } else { ORIGINAL };
    }

    pub fn test_clip_thumbs(&mut self) -> String {
        #[cfg(debug_assertions)]
        self.test_library_cards();
        let clips = self.visible(0);
        let mut ready = 0;
        let mut failed = 0;
        let mut loading = 0;
        for clip in &clips {
            match self.thumbs.get(&clip.id) {
                Some(Thumb::Ready(..)) => ready += 1,
                Some(Thumb::Failed(_)) => failed += 1,
                Some(Thumb::Loading) => loading += 1,
                None => {}
            }
        }
        format!(
            "clips={} ready={} failed={} loading={}",
            clips.len(),
            ready,
            failed,
            loading
        )
    }

    pub fn test_covers_pending(&self) -> bool {
        !self.thumb_pending.is_empty()
    }

    pub fn test_library_selection(&mut self, count: usize, rows: bool) {
        let selection = self.visible(0).iter().take(count).map(|c| c.id.clone()).collect();
        self.lists[0].sel = selection;
        self.lists[0].rows = rows;
    }

    pub fn test_visible(&self) -> usize {
        self.visible(0).len()
    }

    pub fn test_open_first(&mut self, now: f64) {
        let first = self.visible(0).first().cloned();
        self.open_editor(first, now);
    }

    /// Открывает два первых клипа списка разом, как «Редактор» при выделенных двух.
    pub fn test_open_two(&mut self, now: f64) -> String {
        let two: Vec<Clip> = self.visible(0).into_iter().take(2).collect();
        self.open_editor_group(two, now);
        format!("очередь: открыто {}", self.editor.queue.len())
    }

    /// Окно сбора клипов зрителей: открыть (все стримеры) или закрыть.
    pub fn test_ready(&mut self, open: bool) {
        if open {
            self.go_tab(0, self.now());
            self.ask_ready(None);
        } else {
            self.ready_dlg = None;
        }
    }

    pub fn test_activity(&mut self, page: usize) {
        let file = std::env::var("FC_TEST_ACTIVITY").unwrap_or_default();
        self.activity.test_page(&self.eng, page, file);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_transfer(&mut self, step: Option<crate::transfer::Progress>, panel:bool) {
        self.go_tab(2,self.now());
        self.activity.test_transfer(if panel { step.clone() } else { None });
        self.eng.emit(Event::Busy(!panel && step.is_some()));
        if !panel && let Some(step)=step {
            self.eng.emit(Event::Progress(step));
        }
    }

    pub fn test_features(&mut self, step: u8) {
        let clips = self.visible(0);
        match step {
            0 => {
                self.lists[0].sel = clips.iter().map(|c| c.id.clone()).collect();
                self.go_tab(0, self.now());
                self.test_live_second();
            }
            1 => self.open_compilation(clips),
            2 => {
                self.compilation_dlg = None;
                self.go_tab(5, self.now());
                self.test_scroll(155.0);
            }
            3 => {
                self.test_scroll(520.0);
            }
            4 => self.test_recording(0, false, true),
            5 => {
                self.recording_dlg = None;
                let file = std::env::var("FC_TRANSCRIPT_FIXTURE").unwrap_or_default();
                let source = crate::transcript::Source::FileOrUrl(file);
                self.transcript_dlg = Some(crate::transcript::Dialog::new(
                    source,
                    "Тестовая запись".into(),
                    &self.eng.cfg(),
                ));
            }
            6 => {
                if let Some(dlg) = self.transcript_dlg.as_mut() {
                    dlg.test_search("автомобиль");
                    if crate::subs::ready(crate::subs::tiny::NAME) {
                        dlg.test_run(&self.eng);
                    }
                }
            }
            7 => {
                self.transcript_dlg = None;
                self.open_editor(clips.first().cloned(), self.now());
                self.editor.test_library(false);
            }
            8 => self.editor.test_library(true),
            9 => {
                self.editor.test_library(false);
                self.test_recording(3, false, false);
            }
            10 => {
                self.recording_dlg = None;
                let file = std::env::var("FC_FULL_RECORDING_FIXTURE")
                    .or_else(|_| std::env::var("FC_TRANSCRIPT_FIXTURE"))
                    .unwrap_or_default();
                crate::full_recording::open(&self.eng, RecordingSource::FileOrUrl(file), self.eng.cfg());
            }
            11 => self.editor.test_bleep(),
            14 => self.editor.test_shapes(true),
            15 => self.editor.test_shapes(false),
            12 => {
                self.go_tab(VIDEO_TAB, self.now());
                self.show_video_clips(DRAFT);
            }
            13 => {
                self.go_tab(6, self.now());
            }
            _ => {}
        }
    }

    pub fn test_recording(&mut self, mode: usize, online: bool, advanced: bool) {
        let (source, tab) = if online {
            (
                // The creator build only accepts supported recording sources.
                // Transfer size and duration are supplied below by this fixture.
                #[cfg(fc_creator)]
                RecordingSource::Twitch("offline-fixture".into()),
                #[cfg(not(fc_creator))]
                RecordingSource::YouTube("https://www.youtube.com/watch?v=example".into()),
                3,
            )
        } else {
            (RecordingSource::FileOrUrl("Пример.mp4".into()), 4)
        };
        self.go_tab(tab, self.now());
        self.ask_recording(
            source,
            "Длинное название записи стрима для проверки отображения в окне нарезки".into(),
            Some(574.0),
        );
        if let Some(dialog) = &mut self.recording_dlg {
            dialog.mode = mode;
            dialog.advanced = advanced;
            // У автопроверки нет настоящей ссылки. 574 с при 4 Мбит/с,
            // тот же канал результатов, что и у фонового запроса.
            if let Some(key) = dialog.transfer_key() {
                let (estimate, tx) = TransferEstimate::channel(key);
                let _ = tx.send(Transfer::Video {
                    bytes: 287_000_000,
                    duration: Some(574.),
                });
                dialog.transfer = Some(estimate);
            }
        }
    }

    pub fn test_close_recording(&mut self) {
        self.recording_dlg = None;
    }

    /// Автопоиск вебки на первом клипе списка, как при первом открытии.
    pub fn test_cam_open(&mut self) -> String {
        let Some(c) = self.visible(0).into_iter().next() else {
            return "нет клипов".into();
        };
        let r = self.editor.cam_open_test(&c);
        self.go_tab(1, self.now());
        r
    }

    /// Второй стример в списке «в эфире»: он должен встать первым.
    pub fn test_live_second(&mut self) -> String {
        let logins: Vec<String> = self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
        let Some(l) = logins.get(1).cloned() else {
            return "мало стримеров".into();
        };
        self.eng.status.lock().unwrap().insert(
            l.clone(),
            crate::engine::LiveStatus {
                live: true,
                viewers: 1234,
                title: "тест".into(),
                rec: false,
                chat: None,
            },
        );
        self.go_tab(0, self.now());
        format!("в эфире: {l}")
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_io_pending(&self) -> bool {
        self.drops.preparing()
            || self.video_tools.checking_file()
            || self.opening_editor.is_some()
            || self.editor.cam_pending_test()
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_io_state(&self) -> String {
        let ed = &self.editor;
        let e = &ed.e;
        let clips = self.store.lock().unwrap().clips.len();
        format!(
            "tab={} count={} busy={} prompt={} file={} images={} music={} captions={} stock={} markers={:?} full={} watching={} board={} draft={} status={}",
            self.tab,
            clips,
            self.test_io_pending(),
            self.drops.prompting() || self.video_tools.prompting(),
            e.path,
            e.banners.len(),
            e.music.is_some(),
            e.subs.len(),
            e.stock.is_some(),
            e.markers,
            ed.full_window(),
            ed.preview_only(),
            ed.on_board(),
            ed.current_draft(),
            self.status
        )
    }

    pub fn test_status(&self) -> String {
        self.status.clone()
    }

    pub(crate) fn test_export_panel(&mut self, open: bool) {
        self.export_panel.open = open;
    }

    pub fn test_edited_file(&self) -> Option<String> {
        self.store
            .lock()
            .unwrap()
            .clips
            .iter()
            .find(|c| c.edited())
            .and_then(|c| c.files.first().cloned())
    }

    pub fn test_kind(&mut self, k: usize) {
        self.lists[if self.tab == VIDEO_TAB { VIDEO_LIST } else { 0 }].kind = k;
    }

    /// Выбирает первый клип в списке: показывается полоса просмотра.
    pub fn test_select_first(&mut self) {
        if let Some(c) = self.visible(0).first() {
            self.lists[0].sel = [c.id.clone()].into();
        }
    }

    /// Показывает плашку: 0 — подсказка, 1 — получилось (с кнопкой), 2 — ошибка.
    pub fn test_toast(&mut self, kind: u8) {
        match kind {
            1 => self.pop(
                "Готово · 3 клипа на вкладке «Клипы».".into(),
                1,
                Some(("Показать клипы", 0)),
            ),
            2 => self.say_err("Канал qwerty123 на Twitch не найден."),
            3 => self.obs_button_hidden_notice(self.now()),
            _ => self.say_hint("Сначала выбери клип в списке, потом жми «Смотреть»."),
        }
    }

    /// Прокручивает настройки на столько точек вниз.
    pub fn test_scroll(&mut self, y: f32) {
        self.test_scroll = Some(y);
    }

    /// Нажимает крестик у первого стримера: появляется «Удалить?».
    pub fn test_remove_ask(&mut self) {
        if let Some(l) = self.cfg(|c| c.streamers.first().map(|s| s.login.clone())) {
            self.remove_ask = Some((l, self.now()));
        }
    }

    /// Приветственное окно: вписывает ник и нажимает «Начать».
    pub fn test_setup(&mut self, nick: &str) {
        if self.setup_dir.is_some() {
            self.setup_nick = nick.into();
            self.setup_site = 0;
            self.test_setup_go = true;
        }
    }

    pub fn test_yt_more(&mut self) {
        self.video.results = true;
        self.yt_more = true;
    }

    pub fn test_theme(&mut self, ctx: &egui::Context, name: &str) {
        self.theme = name.into();
        self.pal = w::palette(name);
        w::apply_style(ctx, &self.pal);
    }
}
