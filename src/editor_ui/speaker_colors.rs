//! Optional local grouping. A result is valid only for the exact media and captions submitted.
use super::*;
use crate::edit::studio::models::Model;
use std::sync::{atomic::AtomicUsize, mpsc};

pub(super) struct Job {
    origin: SpeechOrigin,
    phrases: Arc<Vec<Phrase>>,
    stop: Arc<AtomicBool>,
    percent: Arc<AtomicUsize>,
    result: mpsc::Receiver<Result<Vec<u8>, String>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
#[test]
fn voice_result_is_bound_to_the_source_trim_track_and_captions() {
    let edit = Edit {
        path: std::env::current_exe().unwrap().to_string_lossy().into(),
        a: 2.,
        b: 8.,
        speaker_colors: true,
        subs: vec![Phrase {
            translation: None,
            speaker: 0,
            t0: 2.,
            t1: 3.,
            text: "Hello".into(),
        }],
        ..Edit::default()
    };
    let stop = Arc::new(AtomicBool::new(false));
    let job = Job {
        origin: SpeechOrigin::capture(&edit).unwrap(),
        phrases: Arc::new(edit.subs.clone()),
        stop: stop.clone(),
        percent: Arc::new(AtomicUsize::new(0)),
        result: mpsc::channel().1,
    };
    assert!(job.current(&edit));
    assert!(!job.current(&Edit {
        speaker_colors: false,
        ..edit.clone()
    }));
    assert!(!job.current(&Edit {
        a: 3.,
        ..edit.clone()
    }));
    assert!(!job.current(&Edit {
        audio_track: Some(5),
        ..edit.clone()
    }));
    assert!(!job.current(&Edit {
        path: String::new(),
        ..edit.clone()
    }));
    let mut changed = edit.clone();
    changed.subs[0].text.push('!');
    assert!(!job.current(&changed));
    let mut manual = edit;
    manual.subs[0].speaker = 2;
    assert!(!job.current(&manual));
    drop(job);
    assert!(stop.load(Ordering::Acquire));
}
impl Job {
    fn current(&self, edit: &Edit) -> bool {
        edit.speaker_colors
            && self.phrases.as_ref() == &edit.subs
            && self.origin.matches_request(edit)
    }
}

impl EditorUi {
    fn speaker_toggle(&mut self, ui: &mut Ui, p: &Pal) {
        let mut enabled = self.e.speaker_colors;
        let toggle = w::check(ui, p, &mut enabled, "Цвет по голосу").on_hover_text(crate::t(
            "Выключи, чтобы вернуть общий цвет. Разметка голосов сохранится.",
        ));
        #[cfg(test)]
        super::subtitle_panel::record(ui, "voice_toggle", &toggle);
        if toggle.changed() {
            self.commit_step();
            self.speaker_job = None;
            self.speaker_note.clear();
            self.e.speaker_colors = enabled;
            self.commit_step();
        }
    }

    pub(super) fn speaker_controls(&mut self, ui: &mut Ui, p: &Pal) {
        if self.e.subs.is_empty() {
            self.speaker_toggle(ui, p);
            if self.e.speaker_colors {
                w::wrap(
                    ui,
                    p,
                    crate::t("Сначала распознай речь или добавь субтитры."),
                    w::T_HINT,
                    true,
                );
            }
            return;
        }
        if !self.e.speaker_colors || !self.e.has_audio {
            return;
        }
        if let Some(job) = &self.speaker_job {
            let percent = job.percent.load(Ordering::Relaxed);
            ui.horizontal_wrapped(|ui| {
                w::label(
                    ui,
                    p,
                    crate::tf!("Различаю голоса · {percent}%"),
                    w::T_HINT,
                    true,
                );
                if w::button(ui, p, "Стоп", Kind::Soft).clicked() {
                    self.speaker_job = None;
                    self.speaker_note.clear();
                }
            });
            return;
        }
        let model = Model::Speaker;
        let installed = store::neural()
            && model
                .path()
                .metadata()
                .is_ok_and(|f| f.is_file() && f.len() == model.size());
        if installed {
            let detect = w::feature_control(
                ui,
                self.replacing_captions()
                    .then(|| crate::t("Дождись завершения распознавания речи.")),
                |ui| w::setup_link(ui, p, "Различить голоса"),
            )
            .on_hover_text(crate::t(
                "Заменит разметку голосов на выбранном отрезке. Ctrl+Z отменяет изменение.",
            ));
            #[cfg(test)]
            super::subtitle_panel::record(ui, "voice_auto", &detect);
            if detect.clicked() {
                self.start_speakers();
            }
        } else {
            let setup = w::setup_link(ui, p, "Настроить распознавание голосов")
                .on_hover_text(crate::t(
                    "Для автоматического выбора нужна модель. Вручную можно выбрать голос под текстом фразы.",
                ));
            #[cfg(test)]
            super::subtitle_panel::record(ui, "voice_auto", &setup);
            if setup.clicked() {
                crate::app::request_dependency_settings(
                    ui.ctx(),
                    crate::app::SettingsAnchor::Speaker,
                );
            }
        }
        if !self.speaker_note.is_empty() {
            w::wrap(ui, p, &self.speaker_note, w::T_HINT, true);
        }
    }

    pub(super) fn speaker_choice(&mut self, ui: &mut Ui, p: &Pal, i: usize) {
        if i >= self.e.subs.len() {
            return;
        }
        let mut selected = self.e.subs[i].speaker.min(subs::speakers::MAX);
        let label = |n: u8| {
            if n == 0 {
                crate::t("Общий цвет").to_owned()
            } else {
                crate::tf!("Голос {n}")
            }
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            self.speaker_toggle(ui, p);
            if !self.e.speaker_colors {
                return;
            }
            let swatch = |ui: &mut Ui, n: u8| {
                let [r, g, b] = paint::color(self.e.caption_color(n));
                let (rect, _) = ui.allocate_exact_size(vec2(16., 16.), Sense::hover());
                ui.painter().circle(rect.center(), 6., Color32::from_rgb(r, g, b), Stroke::new(1., p.border));
            };
            // A wrapped layout reports the full row width again after the
            // checkbox. Measure the actual free space on this line instead.
            let room = ui.available_size_before_wrap().x;
            let width = (room - 22.).clamp(48., 136.);
            if room > width + 22. { ui.add_space(room - width - 22.); }
            ui.scope(|ui| {
                swatch(ui, selected);
                let selected_label = match selected {
                    0 if width < 75. => "—".into(),
                    0 if width < 122. => crate::t("Общий").into(),
                    n if width < 98. => n.to_string(),
                    n => label(n),
                };
                let choice = egui::ComboBox::from_id_salt("phrase_speaker")
                    .selected_text(selected_label)
                    .width(width)
                    .truncate()
                    .show_combo(ui, |ui| {
                        for n in 0..=subs::speakers::MAX {
                            ui.horizontal(|ui| {
                                swatch(ui, n);
                                ui.fc_value(&mut selected, n, label(n));
                            });
                        }
                    })
                    .response
                    .on_hover_text(if self.e.has_audio {
                        crate::t("До 6 голосов. Короткие и одновременные реплики лучше проверить вручную.")
                    } else {
                        crate::t("В видео нет звука. Выбери голос под текстом фразы.")
                    });
                #[cfg(test)]
                super::subtitle_panel::record(ui, "voice_choice", &choice);
                let _ = choice;
            });
        });
        if selected != self.e.subs[i].speaker.min(subs::speakers::MAX) {
            self.speaker_job = None;
            self.speaker_note.clear();
            self.commit_step();
            self.e.subs[i].speaker = selected;
            self.commit_step();
        }
    }

    // A word-only search leaves imported captions and their speakers intact.
    // Replacing the phrases would invalidate work based on their timestamps.
    fn replacing_captions(&self) -> bool {
        self.sub_busy && self.sub_request.as_ref().is_none_or(|r| r.captions.is_some())
    }

    fn start_speakers(&mut self) {
        if self.replacing_captions() || self.speaker_job.is_some() || !self.e.speaker_colors {
            return;
        }
        let Some(origin) = SpeechOrigin::capture(&self.e) else {
            self.speaker_note =
                crate::t("Сначала открой доступный исходный файл и выбери отрезок.").into();
            return;
        };
        let (send, result) = mpsc::sync_channel(1);
        let job = Job {
            origin,
            phrases: Arc::new(self.e.subs.clone()),
            stop: Arc::new(AtomicBool::new(false)),
            percent: Arc::new(AtomicUsize::new(0)),
            result,
        };
        let (path, track, span) = (
            self.e.path.clone(),
            self.e.audio_track,
            (self.e.a, self.e.b),
        );
        let (stop, percent, phrases) = (job.stop.clone(), job.percent.clone(), job.phrases.clone());
        let ctx = self.ctx.clone();
        let launch = std::thread::Builder::new()
            .name("caption-voices".into())
            .spawn(move || {
                let result =
                    subs::speakers::analyze(&path, track, span, &phrases, &stop, &|done, total| {
                        let value = done.saturating_mul(100) / total.max(1);
                        if percent.swap(value, Ordering::Relaxed) != value {
                            ctx.request_repaint();
                        }
                    });
                let _ = send.send(result);
                ctx.request_repaint();
            });
        self.speaker_note.clear();
        match launch {
            Ok(_) => self.speaker_job = Some(job),
            Err(e) => self.speaker_note = e.to_string(),
        }
    }

    /// Also driven by eframe when the editor is off screen or minimized.
    pub(crate) fn poll_voice_draft(&mut self) {
        if self.speaker_job.is_some() {
            self.poll_speakers();
            if self.speaker_job.is_none() {
                self.remember_draft(false);
            }
        }
    }

    pub(crate) fn poll_voice_close(&mut self) -> bool {
        self.poll_speakers();
        self.speaker_job.is_some()
    }

    pub(super) fn poll_speakers(&mut self) {
        let Some(job) = self.speaker_job.as_ref() else {
            return;
        };
        if !self.e.speaker_colors || !store::neural() {
            self.speaker_job = None;
            self.speaker_note.clear();
            return;
        }
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                self.ctx
                    .request_repaint_after(std::time::Duration::from_millis(300));
                return;
            }
            Err(_) => Err(crate::t(
                "Не удалось различить голоса. Проверь дорожку или задай цвета вручную.",
            )
            .into()),
        };
        let job = self.speaker_job.take().unwrap();
        if !job.current(&self.e) || self.replacing_captions() {
            self.speaker_note =
                crate::t("Исходник или субтитры изменились. Запусти анализ ещё раз.").into();
            self.report_speaker_failure();
            return;
        }
        match result {
            Ok(labels) if labels.len() == self.e.subs.len() => {
                self.commit_step();
                let mut count = 0;
                for (cue, label) in self.e.subs.iter_mut().zip(labels) {
                    if cue.t0 < self.e.b && cue.t1 > self.e.a {
                        cue.speaker = label;
                        count = count.max(label);
                    }
                }
                self.commit_step();
                self.speaker_note =
                    crate::tf!("Голосов найдено · {count}. Проверь выбор под текстом фразы.");
            }
            Err(error) => {
                self.speaker_note = error;
                self.report_speaker_failure();
            }
            _ => {
                self.speaker_note = crate::t(
                    "Не удалось различить голоса. Проверь дорожку или задай цвета вручную.",
                )
                .into();
                self.report_speaker_failure();
            }
        }
    }

    fn report_speaker_failure(&self) {
        if crate::performance::in_tray() {
            self.eng.emit(crate::engine::Event::Notice(crate::engine::Notice::Error(self.speaker_note.clone())));
        }
    }
}

#[cfg(test)]
mod regression {
    use super::*;

    #[test]
    fn gate31_voice_color_toggle_marks_the_edit_and_draft_as_changed() {
        let mut edit = Edit {
            subs: vec![Phrase {
                translation: None,
                speaker: 2,
                t0: 0.,
                t1: 1.,
                text: "Hello".into(),
            }],
            ..Default::default()
        };
        let original = stamp(&edit);
        let draft = draft_stamp(&edit, "");
        edit.speaker_colors = true;
        assert_ne!(stamp(&edit), original);
        assert_ne!(draft_stamp(&edit, ""), draft);
        edit.speaker_colors = false;
        assert_eq!(stamp(&edit), original);
        assert_eq!(edit.subs[0].speaker, 2);
    }

    // The profile is process-wide. Set it only on a fresh test process so
    // parallel tests cannot redirect the draft or inherit our settings.
    fn isolated(run: impl FnOnce()) {
        const CHILD: &str = "FC_TEST_VOICE_DRAFT_DIR";
        if let Some(dir) = std::env::var_os(CHILD) {
            assert_eq!(store::app_dir(), PathBuf::from(dir).join("profile"));
            run();
            return;
        }
        let dir = crate::export_queue::testkit::temporary();
        let thread = std::thread::current();
        let test = thread.name().expect("named test");
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, &dir.0)
            .env("FC_PROFILE_DIR", dir.0.join("profile"))
            .env("FC_TEST", &dir.0)
            .output()
            .unwrap();
        assert!(
            result.status.success() && dir.0.join("profile/drafts/voices.json").is_file(),
            "{test}\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }

    fn analyzing() -> (EditorUi, mpsc::SyncSender<Result<Vec<u8>, String>>) {
        let mut ed = super::super::censor_ui_tests::editor();
        ed.clip = Some(Clip {
            id: "voices".into(),
            ..Default::default()
        });
        ed.e.path = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        ed.e.a = 1.;
        ed.e.b = 3.;
        ed.draft_baseline = draft_stamp(&ed.e, &ed.desc);
        ed.draft_last = ed.draft_baseline.clone();
        ed.e.speaker_colors = true;
        ed.e.subs = [4, 0, 0]
            .into_iter()
            .enumerate()
            .map(|(i, speaker)| Phrase {
                translation: None,
                speaker,
                t0: i as f64,
                t1: (i + 1) as f64,
                text: format!("line {i}"),
            })
            .collect();
        let (send, result) = mpsc::sync_channel(1);
        ed.speaker_job = Some(Job {
            origin: SpeechOrigin::capture(&ed.e).unwrap(),
            phrases: Arc::new(ed.e.subs.clone()),
            stop: Arc::new(AtomicBool::new(false)),
            percent: Arc::new(AtomicUsize::new(100)),
            result,
        });
        (ed, send)
    }

    fn saved_voices() -> Vec<u8> {
        let draft = store::read_json::<Draft>(&draft_path("voices")).expect("saved voice draft");
        draft.edit.subs.iter().map(|cue| cue.speaker).collect()
    }

    #[test]
    fn gate31_replacing_captions_waits_for_active_voice_analysis() {
        isolated(|| {
            let (mut ed, send) = analyzing();
            ed.start_recognition(false);
            assert!(!ed.sub_busy && ed.sub_events.is_none());
            assert!(ed.speaker_job.is_some() && !ed.sub_note.0.is_empty());
            send.send(Ok(vec![0, 1, 2])).unwrap();
            ed.leave();
            assert_eq!(saved_voices(), [4, 1, 2]);
        });
    }

    #[test]
    fn gate31_censor_word_search_preserves_voices_in_either_completion_order() {
        isolated(|| {
            for voices_first in [true, false] {
                let (mut ed, send) = analyzing();
                let original = ed.e.subs.clone();
                assert!(ed.e.words.is_empty());
                ed.sub_busy = true;
                ed.sub_request = Some(SpeechRequest {
                    started: std::time::Instant::now(),
                    model: subs::tiny::NAME,
                    origin: SpeechOrigin::capture(&ed.e).unwrap(),
                    captions: None,
                });
                let finish_search = |ed: &mut EditorUi| {
                    let word = subs::Word {
                        t0: 1.1, t1: 1.5, text: "hello".into(), alignment: None,
                    };
                    let job = ed.sub_stop.clone();
                    ed.event(Event::Subs(Ok(vec![word]), job, true));
                    assert!(!ed.sub_busy && ed.censor_words.is_some());
                };
                if !voices_first {
                    finish_search(&mut ed);
                }
                send.send(Ok(vec![0, 1, 2])).unwrap();
                ed.poll_speakers();
                assert_eq!(
                    ed.e.subs.iter().map(|s| s.speaker).collect::<Vec<_>>(),
                    [4, 1, 2],
                    "lost labels when voices_first={voices_first} · {}", ed.speaker_note
                );
                if voices_first {
                    finish_search(&mut ed);
                }
                for (before, after) in original.iter().zip(&ed.e.subs) {
                    assert_eq!((&before.text, before.t0, before.t1), (&after.text, after.t0, after.t1));
                }
                ed.leave();
                assert_eq!(saved_voices(), [4, 1, 2]);
            }
        });
    }

    #[test]
    fn gate31_ready_voices_are_saved_when_leaving_before_the_next_editor_frame() {
        isolated(|| {
            let (mut ed, send) = analyzing();
            send.send(Ok(vec![0, 1, 2])).unwrap();
            ed.leave();
            assert_eq!(saved_voices(), [4, 1, 2]);
            assert!(!ed.background_jobs_active());
        });
    }

    // App::new loads the export journal asynchronously. Until the first
    // snapshot arrives, even an empty queue must veto closing. These tests
    // exercise an already-open editor with no exports, not app startup.
    fn app_with_idle_exports(editor: EditorUi) -> crate::app::App {
        let cc = eframe::CreationContext::_new_kittest(editor.ctx.clone());
        let mut app = crate::app::App::new(&cc);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.eng.exports.is_busy() {
            assert!(std::time::Instant::now() < deadline, "export queue did not become idle");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(app.eng.exports.protection_error(), None);
        assert_eq!(app.eng.exports.active_count(), 0);
        app.editor = editor;
        app
    }

    #[test]
    fn tray_waits_for_voice_results_and_preserves_saved_labels() {
        isolated(|| {
            use crate::tray::{Status, Task};
            let (editor, send) = analyzing();
            let ctx = editor.ctx.clone();
            let mut app = app_with_idle_exports(editor);
            app.editor.eng = app.eng.clone();
            app.editor.leave();
            assert_eq!(saved_voices(), [4, 0, 0]);
            assert_eq!(app.tray_status(), Status::Running(Task::Subtitles));
            app.enter_tray(&ctx);
            assert_eq!(app.tray_tick(&ctx), Status::Running(Task::Subtitles));
            assert!(!app.closing_after_jobs());
            send.send(Ok(vec![0, 1, 2])).unwrap();
            assert_eq!(app.tray_tick(&ctx), Status::Idle);
            assert!(app.editor.prepare_close());
            assert_eq!(saved_voices(), [4, 1, 2]);
            app.leave_tray(&ctx, false);
            assert!(app.tray_status() == Status::Idle);
        });
    }

    #[test]
    fn tray_does_not_close_on_late_failure_or_forget_existing_captions() {
        isolated(|| {
            use crate::tray::Status;
            let (editor, send) = analyzing();
            let ctx = editor.ctx.clone();
            let mut app = app_with_idle_exports(editor);
            app.editor.eng = app.eng.clone();
            app.editor.leave();
            crate::performance::set_quiet(true);
            app.enter_tray(&ctx);
            send.send(Err("synthetic voice analysis error".into())).unwrap();
            assert_eq!(app.tray_tick(&ctx), Status::Attention);
            assert_eq!(saved_voices(), [4, 0, 0]);
            crate::performance::set_quiet(false);
            app.leave_tray(&ctx, false);
            assert!(!app.closing_after_jobs());
            app.enter_tray(&ctx);
            app.eng.emit(Event::ExportsDone { succeeded: 1, failed: 1 });
            assert_eq!(app.tray_tick(&ctx), Status::Attention);
            app.leave_tray(&ctx, false);
        });
    }

    #[test]
    fn gate31_minimized_close_drains_transcription_to_disk_before_exit() {
        isolated(|| {
            let (mut ed, _) = analyzing();
            ed.speaker_job = None;
            ed.e.speaker_colors = false;
            ed.e.subs.clear();
            let origin = SpeechOrigin::capture(&ed.e).unwrap();
            let (tx, rx) = crossbeam_channel::unbounded();
            ed.sub_events = Some(rx);
            ed.sub_busy = true;
            ed.sub_request = Some(SpeechRequest {
                started: std::time::Instant::now(),
                model: subs::tiny::NAME,
                origin,
                captions: Some(Vec::new()),
            });
            let job = ed.sub_stop.clone();
            let ctx = ed.ctx.clone();
            let mut app = app_with_idle_exports(ed);
            let mut input = egui::RawInput::default();
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.minimized = Some(true);
            viewport.events.push(egui::ViewportEvent::Close);
            let output = ctx.run_logic(&input, |ctx| app.background_jobs(ctx));
            let commands = output.viewport_commands.get(&egui::ViewportId::ROOT).unwrap();
            assert!(commands.contains(&egui::ViewportCommand::CancelClose));
            assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
            assert!(app.closing_after_jobs() && !job.load(Ordering::Relaxed));

            // Do not call App::frame or touch the global event queue.
            tx.send(Event::SubsStep("test".into(), job.clone())).unwrap();
            tx.send(Event::Subs(Ok(vec![subs::Word {
                text: "Готово".into(), t0: 1.2, t1: 1.8, alignment: None,
            }]), job, false)).unwrap();
            drop(tx);
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.clear();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            loop {
                let output = ctx.run_logic(&input, |ctx| app.background_jobs(ctx));
                if output.viewport_commands.get(&egui::ViewportId::ROOT)
                    .is_some_and(|c| c.contains(&egui::ViewportCommand::Close))
                {
                    break;
                }
                assert!(app.closing_after_jobs() && std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(!app.editor.sub_busy && app.editor.sub_events.is_none());
            let saved = store::read_json::<Draft>(&draft_path("voices")).unwrap();
            assert_eq!(saved.edit.words.len(), 1);
            assert_eq!(saved.edit.subs[0].text.trim(), "Готово");
        });
    }

    #[test]
    fn gate31_worker_failure_unblocks_transcription_without_losing_manual_captions() {
        let mut ed = super::super::censor_ui_tests::editor();
        ed.e.subs = vec![Phrase { translation: None, text: "Оставить".into(), speaker: 0, t0: 0., t1: 1. }];
        let (send, events) = crossbeam_channel::unbounded();
        ed.sub_events = Some(events);
        ed.sub_busy = true;
        drop(send);
        assert!(!ed.poll_transcription());
        assert!(ed.sub_events.is_none() && ed.sub_note.1);
        assert_eq!(ed.e.subs[0].text, "Оставить");
    }

    #[test]
    fn gate31_minimized_close_waits_for_voice_results_without_a_recording_queue() {
        isolated(|| {
            let (editor, send) = analyzing();
            let ctx = editor.ctx.clone();
            let mut app = app_with_idle_exports(editor);
            app.editor.leave();
            assert_eq!(saved_voices(), [4, 0, 0]);

            let mut input = egui::RawInput::default();
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.minimized = Some(true);
            viewport.events.push(egui::ViewportEvent::Close);
            let output = ctx.run_logic(&input, |ctx| {
                app.background_jobs(ctx);
            });
            let commands = output.viewport_commands.get(&egui::ViewportId::ROOT);
            assert!(
                commands.is_some_and(|c| c.contains(&egui::ViewportCommand::CancelClose)),
                "minimized close discarded the active voice job"
            );
            assert!(
                commands
                    .unwrap()
                    .contains(&egui::ViewportCommand::Minimized(false))
            );
            assert!(app.closing_after_jobs());
            send.send(Ok(vec![0, 1, 2])).unwrap();
            // The window manager may not have restored the window yet. Exercise
            // the entire drain, including its synchronous save, before reading.
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .clear();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let output = ctx.run_logic(&input, |ctx| app.background_jobs(ctx));
                if output
                    .viewport_commands
                    .get(&egui::ViewportId::ROOT)
                    .is_some_and(|c| c.contains(&egui::ViewportCommand::Close))
                {
                    break;
                }
                assert!(app.closing_after_jobs() && std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(saved_voices(), [4, 1, 2]);
            assert!(!app.closing_after_jobs());
            assert!(!app.editor.background_jobs_active());
        });
    }

    #[test]
    fn gate31_voices_finished_away_from_editor_are_saved_before_close() {
        isolated(|| {
            let (mut ed, send) = analyzing();
            ed.leave();
            assert_eq!(saved_voices(), [4, 0, 0]);
            send.send(Ok(vec![0, 1, 2])).unwrap();
            assert!(ed.prepare_close());
            assert_eq!(saved_voices(), [4, 1, 2]);
            assert!(!ed.background_jobs_active());
        });
    }
}
