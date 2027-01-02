//! A missing video tool must not turn a file picker into a dead end. The
//! lookup only reads the normal FFmpeg locations. A component search still
//! requires a click in the existing tools panel.
use super::*;
use crate::editor_ui::file_drop::{Stamp, Target};
use std::{path::PathBuf, sync::mpsc};

const MISSING_NOTICE: &str = "FFmpeg можно скачать в разделе «Настройки → Программа».";

enum Action {
    Import(Target, Vec<PathBuf>),
    Desktop(u64, Vec<PathBuf>),
    File(String),
    Original(String,f64),
    Editor(Box<Clip>, String, bool),
}

impl Action {
    fn label(&self) -> String {
        let (first, count) = match self {
            Self::Import(_, files) | Self::Desktop(_, files) => {
                (files.first().map(PathBuf::as_path), files.len())
            }
            Self::File(path) | Self::Original(path,_) | Self::Editor(_, path, _) => (Some(Path::new(path)), 1),
        };
        let name = first.and_then(Path::file_name).unwrap_or_default().to_string_lossy();
        let mut label: String = name.chars().filter(|ch| !ch.is_control()).take(62).collect();
        if name.chars().count() > 62 {
            label.push('…');
        }
        if count > 1 {
            label.push_str(&crate::tf!(" и ещё {}", count - 1));
        }
        label
    }

    fn button(&self) -> &'static str {
        match self {
            Self::Import(Target::Clips, _) | Self::Desktop(..) => crate::t("Повторить импорт"),
            _ => crate::t("Открыть в редакторе"),
        }
    }
}

struct Selection {
    tab: usize,
    stamp: Option<Stamp>,
    action: Action,
}

#[derive(Default)]
pub(super) struct VideoTools {
    found: Option<bool>,
    ffmpeg_path: Option<PathBuf>,
    probe: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    selection: Option<Selection>,
    // Once a file has been blocked, a successful lookup may only offer
    // a retry. The user must explicitly accept it, even after installation.
    prompt: bool,
    expanded: bool,
    checked_again: bool,
    local: Option<(mpsc::Receiver<Result<Clip, String>>, Option<Stamp>)>,
}

impl VideoTools {
    #[cfg(test)]
    pub(super) fn missing_for_test() -> Self {
        Self { found: Some(false), ..Default::default() }
    }

    pub(super) fn startup(ctx: &egui::Context) -> Self {
        let mut state = Self::default();
        state.check(ctx, false);
        state
    }

    fn check(&mut self, ctx: &egui::Context, refresh: bool) {
        if self.probe.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.probe = Some(rx);
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("video-tool".into()).spawn(move || {
            // A manually restored, higher-priority copy need not change
            // anything about the cached fallback on PATH.
            if refresh {
                crate::ff::refresh_path();
            }
            let result = crate::ff::ffmpeg().ok_or_else(|| MISSING_NOTICE.to_owned());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn available(&self) -> bool {
        self.found == Some(true)
    }
    pub(super) fn missing(&self) -> bool {
        self.found == Some(false)
    }
    fn status(&self, tools: &Path) -> &'static str {
        if self.probe.is_some() {
            crate::t("Проверяю FFmpeg…")
        } else if !self.available() {
            crate::t("Для открытия и экспорта видео нужен FFmpeg")
        } else if self.ffmpeg_path.as_ref().is_some_and(|path| path.starts_with(tools)) {
            crate::t("FFmpeg установлен в FastClipper")
        } else {
            crate::t("FFmpeg доступен в системе")
        }
    }
    pub(super) fn prompting(&self) -> bool {
        self.prompt
    }
    pub(super) fn waiting(&self) -> bool {
        self.selection.is_some() || self.local.is_some()
    }
    #[cfg(debug_assertions)]
    pub(super) fn checking_file(&self) -> bool {
        self.waiting() && !self.prompt
    }

    pub(super) fn cancel(&mut self) {
        self.selection = None;
        self.local = None;
        self.prompt = false;
        self.expanded = false;
        self.checked_again = false;
    }

    fn select(&mut self, item: Selection) {
        self.cancel();
        self.selection = Some(item);
    }

    fn complete(&mut self, found: bool) {
        self.found = Some(found);
        self.probe = None;
        if self.selection.is_some() && !found {
            self.checked_again = self.prompt;
            self.prompt = true;
        }
    }

    fn take_ready(&mut self, explicit: bool) -> Option<Selection> {
        if !self.available() || self.probe.is_some() || self.prompt != explicit {
            return None;
        }
        let selection = self.selection.take()?;
        self.cancel();
        Some(selection)
    }
}

impl App {
    fn check_selection(&mut self, action: Action, stamp: Option<Stamp>) {
        self.video_tools.select(Selection { tab: self.tab, stamp, action });
        self.video_tools.check(self.editor.ctx(), false);
    }

    pub(super) fn check_import_tool(&mut self, target: Target, files: Vec<PathBuf>, stamp: Option<Stamp>) {
        self.check_selection(Action::Import(target, files), stamp);
    }

    pub(super) fn check_desktop_tool(&mut self, parent: u64, files: Vec<PathBuf>) {
        self.check_selection(Action::Desktop(parent, files), None);
    }

    pub(super) fn check_editor_tool(&mut self, c: Clip, path: String, chosen: bool) {
        self.check_selection(Action::Editor(Box::new(c), path, chosen), Some(self.editor.drop_stamp()));
    }

    pub(super) fn open_local_video(&mut self, path: String) {
        self.cancel_editor_open();
        self.check_selection(Action::File(path), Some(self.editor.drop_stamp()));
    }

    pub(super) fn open_local_moment(&mut self,path:String,at:f64) {
        self.cancel_editor_open();
        self.check_selection(Action::Original(path,at),Some(self.editor.drop_stamp()));
    }

    pub(super) fn poll_video_probe(&mut self, ctx: &egui::Context) -> bool {
        if self.components.poll_tools() {
            self.components_refreshed(ctx);
        }
        if let Some(rx) = &self.video_tools.probe {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(crate::t("Проверка FFmpeg прервалась. Попробуй ещё раз.").into())
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                    return false;
                }
            };
            let first = self.video_tools.found.is_none();
            self.video_tools.ffmpeg_path = result.as_ref().ok().cloned();
            self.video_tools.complete(result.is_ok());
            if self.video_tools.available() {
                if self.status == MISSING_NOTICE {
                    self.status.clear();
                }
                if self.toast.as_ref().is_some_and(|t| t.text == MISSING_NOTICE) {
                    self.toast = None;
                }
            }
            if first
                && self.setup_dir.is_none()
                && !self.video_tools.waiting()
                && let Some(notice) = startup_video_notice(result, self.tray_state.active)
            {
                self.show_notice(notice);
            }
            return true;
        }
        false
    }

    pub(super) fn video_tools_tick(&mut self, ui: &Ui, now: f64) {
        if self.draining_auxiliary || ui.input(|i| i.viewport().close_requested()) {
            self.video_tools.cancel();
            return;
        }
        if self.poll_video_probe(ui.ctx()) {
            if let Some(item) = self.video_tools.take_ready(false) {
                self.continue_file(ui, item, now);
            }
        }
        if let Some((rx, stamp)) = &self.video_tools.local {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(crate::t("Открытие видео прервалось. Попробуй ещё раз.").into())
                }
                Err(mpsc::TryRecvError::Empty) => return,
            };
            let changed = stamp.as_ref().is_some_and(|s| &self.editor.drop_stamp() != s);
            self.video_tools.local = None;
            if self.eng.stopped() {
                self.say_hint(crate::t("Открытие видео отменено."));
            } else if changed {
                self.say_hint(crate::t("Проект изменился. Выбери видео ещё раз."));
            } else {
                match result {
                    Ok(clip) => self.open_editor(Some(clip), now),
                    Err(message) => self.say_err(message),
                }
            }
        }
    }

    fn continue_file(&mut self, ui: &Ui, item: Selection, now: f64) {
        if self.tab != item.tab
            || self.opening_editor.is_some()
            || self.draft_open_choice.is_some()
            || item.stamp.as_ref().is_some_and(|s| &self.editor.drop_stamp() != s)
        {
            self.say_hint(crate::t("Проект изменился. Выбери видео ещё раз."));
            return;
        }
        let cue=if let Action::Original(_,at)=&item.action {Some(*at)}else{None};
        match item.action {
            Action::Import(target, files) => {
                if self.drops.active() || (target == Target::Editor && self.editor.on_board()) {
                    self.say_hint(crate::t("Заверши текущий импорт или монтаж и выбери видео ещё раз."));
                    return;
                }
                self.run_checked_files(ui, target, files, item.stamp);
            }
            Action::Desktop(parent, files) => self.start_checked_desktop_import(ui, parent, files),
            Action::Editor(clip, path, chosen) => self.open_editor_checked(*clip, path, chosen, now),
            Action::File(path) | Action::Original(path,_) => {
                // Keep the receiver only for this selection. A later selection
                // or navigation discards the result instead of opening it.
                let (tx, rx) = mpsc::channel();
                self.video_tools.local = Some((rx, item.stamp));
                self.say(crate::t("Открываю видео в редакторе…"));
                let ctx = ui.ctx().clone();
                self.eng.start(move |engine| {
                    let result = crate::full_recording::retrieve(
                        &engine,
                        RecordingSource::FileOrUrl(path),
                        engine.cfg(),
                    ).map(|mut clip|{
                        // Travel with this one checked request, never a later selection.
                        // accept_editor_open consumes the hint before registration.
                        if let Some(at)=cue {clip.rest.insert("_fc_open_source_at".into(),at.into());}
                        clip
                    });
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
        }
    }

    pub(super) fn video_tools_link(&mut self, ui: &mut Ui, p: &Pal, width: f32) -> bool {
        if self.setup_dir.is_some() || !self.video_tools.missing() || width < 115. {
            return false;
        }
        let text = if width < 340. {
            crate::t("Настроить FFmpeg")
        } else {
            crate::t("Не найден FFmpeg · Настроить")
        };
        if w::setup_link(ui, p, text).on_hover_text(crate::t("Открыть «Инструменты и модели»")).clicked()
        {
            request_dependency_settings(ui.ctx(), SettingsAnchor::VideoTools);
        }
        width < 340. || self.status == MISSING_NOTICE
    }

    pub(super) fn show_component_tools(&mut self, ui: &mut Ui, p: &Pal) {
        self.components.ffmpeg_missing = self.video_tools.missing();
        if self.components.show(ui, p) {
            self.components_refreshed(ui.ctx());
        }
    }

    fn components_refreshed(&mut self, ctx: &egui::Context) {
        self.editor.semantic_probe.retry();
        crate::upscale::refresh_capability();
        self.video_tools.check(ctx, false);
    }

    pub(super) fn video_tools_settings(&mut self, ui: &mut Ui, p: &Pal) {
        if self.settings_anchor == Some(SettingsAnchor::VideoTools) {
            self.settings_anchor = None;
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        ui.horizontal_wrapped(|ui| {
            let checking = self.video_tools.probe.is_some();
            let message = self.video_tools.status(&store::tools_dir());
            let label = w::label(ui, p, message, w::T_TEXT, false);
            if !checking && let Some(path) = &self.video_tools.ffmpeg_path {
                label.on_hover_text(path.display().to_string());
            }
            if !checking && w::setup_link(ui, p, "Проверить снова").clicked() {
                self.video_tools.check(ui.ctx(), true);
            }
        });
        ui.add_space(w::GAP_S);
    }

    pub(super) fn video_tools_dialog(&mut self, ui: &Ui, p: &Pal) -> bool {
        if !self.video_tools.prompting() {
            return false;
        }
        let (retry, refresh) = self.video_tools.dialog(ui, p, &mut self.components);
        if refresh {
            self.components_refreshed(ui.ctx());
        }
        if retry && let Some(item) = self.video_tools.take_ready(true) {
            self.continue_file(ui, item, self.now());
        }
        true
    }
}

impl VideoTools {
    fn dialog(&mut self, ui: &Ui, p: &Pal, components: &mut components::Panel) -> (bool, bool) {
        let Some(item) = &self.selection else {
            return (false, false);
        };
        let file = item.action.label();
        let button = item.action.button();
        let mut retry = false;
        let mut cancel = false;
        let mut refresh = false;
        let modal = egui::Modal::new(Id::unique("missing_video_tool"))
            .frame(w::card(p).inner_margin(20))
            .backdrop_color(w::backdrop(p))
            .show(ui.ctx(), |ui| {
                let size = ui.ctx().content_rect().size();
                ui.set_width((size.x - 64.).clamp(200., if self.expanded { 680. } else { 490. }));
                let found = self.available();
                let checking = self.probe.is_some();
                w::title(ui, p, if found { crate::t("FFmpeg найден") } else { crate::t("Не найден FFmpeg") }, w::T_TITLE);
                w::wrap(ui, p, format!("«{file}»"), w::T_TEXT, false);
                if !found {
                    w::wrap(ui, p, crate::t(HELP), w::T_HINT, true);
                    if !self.expanded {
                        if components.tasks() {
                            refresh |= components.basic_progress(ui,p);
                            components.model_progress(ui,p);
                        }
                        components.download_result(ui,p);
                    }
                }
                if self.checked_again && !found && !checking {
                    w::wrap(
                        ui,
                        p,
                        crate::t("Файл ffmpeg.exe пока не найден. Проверь папку установки."),
                        w::T_HINT,
                        true,
                    );
                }
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui| {
                    if checking {
                        ui.spinner();
                        w::label(ui, p, crate::t("Проверяю FFmpeg…"), w::T_TEXT, false);
                    } else if found {
                        retry = w::button(ui, p, button, Kind::Accent).clicked();
                    } else {
                        if !self.expanded {
                            components.basic_button(ui,p,true);
                        }
                        if w::button(
                            ui,
                            p,
                            if self.expanded {
                                "Скрыть инструменты"
                            } else {
                                "Другие варианты"
                            },
                            Kind::Soft,
                        )
                        .clicked()
                        {
                            self.expanded = !self.expanded;
                        }
                        if !components.tasks() && w::setup_link(ui, p, "Проверить снова").clicked() {
                            self.check(ui.ctx(), true);
                        }
                    }
                    cancel = w::button(
                        ui,
                        p,
                        if components.tasks() {
                            "Отменить открытие"
                        } else {
                            "Отмена"
                        },
                        Kind::Soft,
                    )
                    .clicked();
                });
                if self.expanded {
                    ui.add_space(w::GAP_S);
                    w::modal_scroll((size.y - 286.).clamp(60., 395.)).id_salt("ffmpeg_tools").show(
                        ui,
                        |ui| {
                            components.ffmpeg_missing = self.missing();
                            refresh = components.show(ui, p);
                        },
                    );
                }
            });
        if cancel || modal.should_close() {
            self.cancel();
            retry = false;
        }
        (retry, refresh)
    }
}

const HELP: &str = "Скачай FFmpeg прямо здесь. После установки можно продолжить с выбранным файлом.";

#[cfg(test)]
mod tests {
    use super::*;
    fn selected(action: Action) -> Selection {
        Selection { tab: 1, stamp: None, action }
    }

    #[test]
    fn ffmpeg_status_distinguishes_system_and_profile_without_scanning() {
        let tools = Path::new("profile/tools");
        let mut state = VideoTools::default();
        state.complete(true);
        state.ffmpeg_path = Some(PathBuf::from("system/bin/ffmpeg.exe"));
        assert_eq!(state.status(tools), crate::t("FFmpeg доступен в системе"));
        for folder in ["verified/video/runtime", "imported/ffmpeg", "manual"] {
            state.ffmpeg_path = Some(tools.join(folder).join("ffmpeg.exe"));
            assert_eq!(state.status(tools), crate::t("FFmpeg установлен в FastClipper"));
        }
        state.complete(false);
        assert_eq!(state.status(tools), crate::t("Для открытия и экспорта видео нужен FFmpeg"));
    }

    #[test]
    fn missing_tool_requires_explicit_retry_for_the_original_files() {
        let files = vec![PathBuf::from("частное/дубль 1.mp4"), PathBuf::from("дубль 2.mkv")];
        let mut state = VideoTools::default();
        let action = Action::Import(Target::Clips, files.clone());
        assert_eq!(action.label(), "дубль 1.mp4 и ещё 1");
        state.select(selected(action));
        state.complete(false);
        assert!(state.prompting());
        assert!(state.take_ready(true).is_none());
        state.complete(false);
        assert!(state.checked_again);
        state.complete(true);
        assert!(state.take_ready(false).is_none());
        let Action::Import(Target::Clips, again) = state.take_ready(true).unwrap().action else { panic!() };
        assert_eq!(again, files);
        assert!(!state.waiting() && state.take_ready(true).is_none());
    }

    #[test]
    fn cancel_during_recheck_or_local_read_discards_late_results() {
        let mut state = VideoTools::default();
        state.select(selected(Action::File("прежний.mp4".into())));
        state.complete(false);
        let (tx, rx) = mpsc::channel();
        state.probe = Some(rx);
        state.cancel();
        tx.send(Ok("ffmpeg.exe".into())).unwrap();
        state.complete(true);
        assert!(!state.waiting() && !state.prompting());
        assert!(state.take_ready(false).is_none() && state.take_ready(true).is_none());
        let (tx, rx) = mpsc::channel();
        state.local = Some((rx, None));
        state.select(selected(Action::File("новый.mp4".into())));
        assert!(tx.send(Ok(Clip::default())).is_err());
        state.complete(true);
        assert!(matches!(state.take_ready(false).unwrap().action,Action::File(p) if p=="новый.mp4"));
    }

    #[test]
    fn selecting_another_file_replaces_the_prior_offer_and_keeps_draft_binding() {
        let mut state = VideoTools::default();
        state.select(selected(Action::Desktop(7, vec!["старый.mkv".into()])));
        state.complete(false);
        let clip = Clip { id: "draft-1".into(), src: "старый.mp4".into(), ..Clip::default() };
        state.select(selected(Action::Editor(Box::new(clip), "выбранный.mp4".into(), true)));
        state.complete(false);
        state.complete(true);
        let Action::Editor(clip, path, chosen) = state.take_ready(true).unwrap().action else { panic!() };
        assert_eq!(clip.id, "draft-1");
        assert_eq!(clip.src, "старый.mp4");
        assert!(chosen && path == "выбранный.mp4");
    }

    #[test]
    fn explicit_video_tool_recheck_invalidates_the_cached_choice() {
        let mut state = VideoTools::default();
        let before = crate::ff::gpu_epoch();
        state.check(&egui::Context::default(), true);
        let _result = state.probe.take().unwrap()
            .recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        // refresh_path invalidates the encoder selection along with the EXE.
        assert_ne!(crate::ff::gpu_epoch(), before);
    }

    #[test]
    fn startup_probe_does_not_open_any_file_or_start_a_component_search() {
        let mut state = VideoTools::default();
        state.complete(false);
        assert!(!state.waiting() && !state.prompting());
        assert_eq!(SettingsAnchor::VideoTools.page(), 3);
        assert_ne!(SettingsAnchor::VideoTools.page(), SettingsAnchor::Gpu.page());
        state.complete(true);
        assert!(state.take_ready(true).is_none() && state.take_ready(false).is_none());
    }

    #[test]
    fn offline_prompt_shows_tools_and_explicit_retry_without_auto_search() {
        fn texts(shape: &egui::Shape, labels: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => labels.push(t.galley.job.text.clone()),
                egui::Shape::Vec(group) => group.iter().for_each(|s| texts(s, labels)),
                _ => (),
            }
        }
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        let mut state = VideoTools::default();
        let mut panel = components::Panel::default();
        state.select(selected(Action::File("приватно/тест 2026.mp4".into())));
        state.complete(false);
        let mut frame = |state: &mut VideoTools, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 440.))),
                focused: true,
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let (retry, refresh) = state.dialog(ui, &p, &mut panel);
                assert!(!retry && !refresh && !panel.tasks());
            });
            output.textures_delta.clear();
            let mut labels = Vec::new();
            for entry in output.shapes {
                texts(&entry.shape, &mut labels);
            }
            labels.join(" ")
        };
        frame(&mut state, vec![]);
        let labels = frame(&mut state, vec![]);
        for expected in ["Не найден FFmpeg", "тест 2026.mp4", "Скачать FFmpeg · 120 МБ", "Проверить снова", "Отмена"]
        {
            assert!(labels.contains(expected), "{expected} / {labels}");
        }
        assert!(!labels.contains("приватно"));
        state.expanded = true;
        frame(&mut state, vec![]);
        let expanded=frame(&mut state, vec![]);
        assert!(expanded.contains("Скачать для видео") && expanded.contains("Выбрать папку"),"{expanded}");
        state.complete(true);
        frame(&mut state, vec![]);
        assert!(frame(&mut state, vec![]).contains("Открыть в редакторе"));
        assert!(state.prompting() && state.probe.is_none());
        frame(
            &mut state,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(!state.waiting() && !state.prompting());
    }
}
