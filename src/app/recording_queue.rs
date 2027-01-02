//! Sequential recording analysis and splitting. Only pending work is
//! restored, always paused. A completed recording cannot silently run twice.
use super::*;
use crate::engine::{ClipReport, Outcome, RecordingPlan};
use std::collections::VecDeque;
use std::path::PathBuf;
mod picker;
#[cfg(test)]
mod tests;
mod ui;

struct Running {
    plan: RecordingPlan,
    result: Receiver<ClipReport>,
    stop: bool,
}
/// What the button actually offered. Recheck once on click, never on every frame.
#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Recovery {
    #[default]
    Unavailable,
    Restart,
    Continue(u64),
}
impl Recovery {
    fn inspect(plan: &RecordingPlan) -> Self {
        plan.retry_checkpoint().map(Self::from).unwrap_or_default()
    }
}
impl From<Option<u64>> for Recovery {
    fn from(id: Option<u64>) -> Self {
        id.map_or(Self::Restart, Self::Continue)
    }
}
struct Receipt {
    plan: RecordingPlan,
    recovery: Recovery,
    saved: usize,
    issue: Option<String>,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    interrupted: Option<RecordingPlan>,
    waiting: VecDeque<RecordingPlan>,
}

#[derive(Default)]
pub(crate) struct RecordingQueue {
    picker: Option<picker::Picker>,
    waiting: VecDeque<RecordingPlan>,
    running: Option<Running>,
    interrupted: Option<RecordingPlan>,
    recovery: Recovery,
    history: VecDeque<Receipt>,
    paused: bool,
    storage: Option<PathBuf>,
    warning: String,
    error: String,
    stage: String,
    progress: f32,
}

impl RecordingQueue {
    pub(crate) fn load(path: PathBuf) -> Self {
        let mut out = Self::default();
        match store::recording_queue::load::<Saved>(&path) {
            Ok(None) => out.storage = Some(path),
            Ok(Some(data))
                if data.version == 1
                    && data
                        .waiting
                        .iter()
                        .chain(&data.interrupted)
                        .all(RecordingPlan::valid) =>
            {
                out.storage = Some(path);
                out.waiting = data.waiting;
                out.recovery = data
                    .interrupted
                    .as_ref()
                    .map(Recovery::inspect)
                    .unwrap_or_default();
                out.interrupted = data.interrupted;
                out.paused = out.active() > 0;
            }
            _ => {
                out.warning = crate::t("Не удалось прочитать очередь записей. Список на диске сохранён. Новые задачи доступны до закрытия программы.").into();
            }
        }
        out
    }

    fn persist(&mut self) {
        let Some(path) = self.storage.as_ref() else {
            return;
        };
        let saved = Saved {
            version: 1,
            interrupted: self
                .running
                .as_ref()
                .map(|r| r.plan.clone())
                .or_else(|| self.interrupted.clone()),
            waiting: self.waiting.clone(),
        };
        if store::recording_queue::save(path, &saved).is_err() {
            self.warning = crate::t(
                "Очередь записей не сохранилась. Оставь FastClipper открытым до завершения задач.",
            )
            .into();
        } else {
            self.warning.clear();
        }
    }

    pub(crate) fn active(&self) -> usize {
        self.waiting.len()
            + usize::from(self.running.is_some())
            + usize::from(self.interrupted.is_some())
    }
    pub(crate) fn visible(&self) -> bool {
        self.active() > 0 || !self.history.is_empty() || !self.warning.is_empty()
    }
    pub(super) fn background_warning(&self) -> bool {
        !self.warning.is_empty() || !self.error.is_empty() || self.interrupted.is_some()
    }
    pub(super) fn work_pending(&self) -> bool {
        self.running.is_some()
            || !self.waiting.is_empty() && !self.paused && self.interrupted.is_none()
    }
    pub(crate) fn blocks_exit(&self) -> bool {
        self.work_pending() || self.active() > 0 && !self.warning.is_empty()
    }
    pub(crate) fn needs_attention(&self) -> bool {
        !self.warning.is_empty()
            || !self.error.is_empty()
            || self.interrupted.is_some()
            || self.history.iter().any(|r| r.issue.is_some())
    }
    fn plans(&self) -> impl Iterator<Item = &RecordingPlan> {
        self.running
            .iter()
            .map(|r| &r.plan)
            .chain(self.interrupted.iter())
            .chain(&self.waiting)
    }
    pub(crate) fn local_files(&self) -> impl Iterator<Item = String> + '_ {
        self.plans()
            .filter_map(RecordingPlan::local_file)
            .map(str::to_owned)
    }
    pub(super) fn next_hint(&self, from_queue: bool) -> &'static str {
        if self.interrupted.is_some() {
            crate::t("Сначала проверь прерванную задачу в очереди записей.")
        } else if self.paused && from_queue {
            crate::t("Очередь на паузе. После добавления нажми «Продолжить очередь».")
        } else if self.paused {
            crate::t(
                "Очередь на паузе. Для запуска выбери «Очередь → Записи → Продолжить очередь».",
            )
        } else {
            crate::t("Запись дождётся своей очереди. Параметры сохранятся.")
        }
    }

    pub(super) fn contains(&self, source: &RecordingSource) -> bool {
        self.plans().any(|p| p.identifies(source))
    }

    fn wait_for_video_tools(&mut self) -> bool {
        if self.running.is_some() || self.interrupted.is_some() || self.waiting.is_empty() {
            return false;
        }
        self.paused = true;
        self.error = crate::t(
            "Нужен FFmpeg. Открой «Настройки → Программа» и нажми «Скачать для видео».",
        ).into();
        true
    }

    fn enqueue(&mut self, plan: RecordingPlan) -> Result<(), String> {
        if self.plans().any(|p| p.same_source(&plan)) {
            return Err(crate::t("Эта запись уже в очереди.").into());
        }
        self.history.retain(|r| !r.plan.same_source(&plan));
        self.waiting.push_back(plan);
        self.error.clear();
        self.persist();
        Ok(())
    }

    fn retry(&mut self, index: Option<usize>) -> Result<(), String> {
        let Some(mut plan) = (match index {
            Some(i) => self.history.get(i).map(|r| &r.plan),
            None => self.interrupted.as_ref(),
        })
        .cloned() else {
            return Ok(());
        };
        // A missing or replaced checkpoint must never silently turn Continue
        // into a fresh run or resume a different job.
        let offered = match index {
            Some(i) => &mut self.history[i].recovery,
            None => &mut self.recovery,
        };
        let available = Recovery::from(plan.retry()?);
        if *offered != available {
            *offered = available;
            return Err(crate::t(
                "Сохранённый этап изменился. Проверь действие и подтверди запуск ещё раз.",
            )
            .into());
        }
        if index.is_none() {
            self.recovery = Recovery::default();
            self.interrupted = None;
            self.waiting.push_front(plan);
            self.paused = false;
            self.persist();
        } else {
            self.enqueue(plan)?;
        }
        Ok(())
    }

    fn remove(&mut self, index: usize) {
        self.waiting.remove(index);
        if self.waiting.is_empty() && self.interrupted.is_none() {
            self.paused = false;
        }
        self.persist();
    }

    fn clear_history(&mut self) {
        self.history.clear();
        if self.active() == 0 {
            // A rejected retry no longer has a row to explain the warning.
            self.error.clear();
        }
    }

    fn move_to(&mut self, from: usize, to: usize) {
        if from < self.waiting.len() && to < self.waiting.len() && from != to {
            self.waiting.swap(from, to);
            self.persist();
        }
    }
    fn pause_after_current(&mut self) {
        if !self.waiting.is_empty() {
            self.paused = true;
        }
    }

    fn finish(&mut self, report: &ClipReport) {
        let Some(run) = self.running.take() else {
            return;
        };
        let issue = match &report.outcome {
            Outcome::Stopped => {
                self.pause_after_current();
                Some(crate::t("Остановлено").to_owned())
            }
            Outcome::Failed(reason) => Some(friendly(crate::diagnostics::redact(reason))),
            Outcome::AlreadyPresent | Outcome::Complete => None,
        };
        let recovery = if issue.is_some() {
            Recovery::inspect(&run.plan)
        } else {
            Recovery::default()
        };
        self.history.push_front(Receipt {
            recovery,
            plan: run.plan,
            saved: report.saved,
            issue,
        });
        self.history.truncate(40);
        self.stage.clear();
        self.progress = 0.;
        self.persist();
    }

    fn tick(&mut self, engine: &Engine, start: bool) -> Option<ClipReport> {
        if let Some(run) = &mut self.running {
            let report=match run.result.try_recv() {
                Ok(report)=>report,
                Err(crossbeam_channel::TryRecvError::Disconnected)=>run.plan.empty_report(
                    crate::t("Работа прервалась из-за внутренней ошибки. Проверь журнал и повтори попытку.").into()),
                Err(crossbeam_channel::TryRecvError::Empty)=>{
                    if run.stop && !engine.stopped() { engine.cancel(); }
                    return None;
                }
            };
            self.finish(&report);
            return Some(report);
        }
        if !start || self.paused || self.interrupted.is_some() || engine.is_busy() {
            return None;
        }
        let result = self.waiting.front()?.launch(engine)?;
        let plan = self.waiting.pop_front().unwrap();
        self.running = Some(Running {
            plan,
            result,
            stop: false,
        });
        self.stage.clear();
        self.progress = 0.;
        self.persist();
        None
    }

    pub(crate) fn summary(&self) -> String {
        let count = self.waiting.len();
        if self.interrupted.is_some() {
            return crate::t("Нужно проверить прерванную запись.").into();
        }
        if self.running.is_some() && self.paused {
            return crate::tf!("Пауза после текущей записи · ожидают {count}");
        }
        if self.paused {
            return crate::tf!("Очередь записей на паузе · ожидают {count}");
        }
        if self.running.is_some() {
            return crate::tf!("В работе · 1. В очереди · {count}");
        }
        if count > 0 {
            return crate::tf!("Ожидают запуска · {count}");
        }
        let failed = self.history.iter().filter(|r| r.issue.is_some()).count();
        let done = self.history.len() - failed;
        crate::tf!("Завершено · {done}. Требуют внимания · {failed}")
    }
}

#[cfg(debug_assertions)]
impl App {
    pub(crate) fn test_review_stage(&mut self, ctx: &egui::Context, step: u8) {
        let root = store::app_dir();
        assert_eq!(
            root,
            Path::new(&std::env::var_os("FC_TEST").unwrap()).join("FastClipperProfile")
        );
        match step {
            0 => {
                self.go_tab(0, self.now());
                let mut data = self.store.lock().unwrap();
                assert!(data.clips.is_empty() && data.cfg.streamers.is_empty());
                for (i, title) in [
                    "Последний круг",
                    "Спасение на последних секундах",
                    "Финал матча",
                ]
                .into_iter()
                .enumerate()
                {
                    let file = root.join(format!("review-{i}.mp4"));
                    assert!(file.is_file());
                    let s = file.to_string_lossy().to_string();
                    data.clips.push(Clip {
                        id: format!("local-review-{i}"),
                        src: s.clone(),
                        files: vec![s],
                        title: title.into(),
                        created: format!("2026-12-{}T19:00:00Z", 22 - i),
                        duration: 6.,
                        login: "studio".into(),
                        source: "Эфир".into(),
                        score: 92 - i as i32 * 6,
                        ..Default::default()
                    });
                }
            }
            1 => {
                let clips = self.visible(0);
                assert_eq!(clips.len(), 3);
                self.begin_quick_review(ctx, 0, &clips);
            }
            2 => {
                assert!(!self.quick_review_active());
                let cfg = self.eng.cfg();
                let mut q = RecordingQueue {
                    paused: true,
                    ..Default::default()
                };
                for (i, title) in [
                    "Большой финал · игра 1",
                    "Встреча с командой · интервью после игры",
                    "Повтор трансляции",
                ]
                .into_iter()
                .enumerate()
                {
                    let file = root.join(format!("review-{i}.mp4"));
                    q.enqueue(
                        RecordingPlan::new(
                            RecordingSource::FileOrUrl(file.to_string_lossy().into_owned()),
                            title,
                            &cfg,
                            (i == 1).then_some(45),
                            None,
                            None,
                            false,
                        )
                        .unwrap(),
                    )
                    .unwrap();
                }
                self.export_panel.recordings = q;
                self.export_panel.focus_recordings();
            }
            3 => {
                self.export_panel.open = false;
                self.test_recording(0, false, false);
            }
            4 => {
                self.test_close_recording();
                self.export_panel.recordings = RecordingQueue::default();
                self.desk.settings = 2;
                self.go_tab(SETTINGS_TAB, self.now());
            }
            5 => {
                assert_eq!(self.tab, 1, "Enter must open the current clip");
                assert_eq!(self.review_for_editor(), Some((0, 2, 3)));
                self.editor.e.speed = 1.25;
            }
            6 => {
                assert!(self.quick_review_active());
                assert_eq!(self.quick_review.as_ref().unwrap().position(), (2, 3));
                assert!(self.editor.has_draft("local-review-1"));
            }
            7 => {
                assert!(!self.quick_review_active());
                assert_eq!(self.lists[0].sel.len(), 2);
                for id in ["local-review-0", "local-review-1"] {
                    assert!(self.lists[0].sel.contains(id));
                    assert!(self.visible(0).iter().any(|clip| clip.id == id));
                }
            }
            8 => {
                assert!(!self.export_panel.recordings.visible());
                self.export_panel.focus_recordings();
            }
            9 => {
                assert!(self.export_panel.recordings.picker.is_some());
                self.export_panel.open = false;
                self.export_panel.recordings.clear_picker();
            }
            10 => {
                let r = self.quick_review.as_ref().expect("summary should resume");
                assert!(r.finished());
                assert_eq!(r.position(), (3, 3));
            }
            11 => {
                self.test_review_stage(ctx, 7);
                assert!(self.lists[0].paused_review.is_none());
                assert!(self.editor.has_draft("local-review-1"));
            }
            _ => unreachable!(),
        }
    }
}

impl App {
    /// Advance the worker only; its receipt is consumed when the UI resumes.
    pub(super) fn poll_minimized_recordings(&mut self, ctx: &egui::Context) {
        if !self.export_panel.recordings.work_pending() {
            return;
        }
        if let Some(report) = self.poll_recording_queue() {
            self.eng.emit(Event::ClipJobFinished(report));
        }
        if self.export_panel.recordings.work_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
    }

    pub(crate) fn notice_recording_before_exit(&mut self) -> bool {
        if !self.export_panel.recordings.blocks_exit() {
            return false;
        }
        self.export_panel.focus_recordings();
        let queue = &self.export_panel.recordings;
        let hint = if !queue.warning.is_empty() {
            if queue.storage.is_some() {
                crate::t(
                    "Очередь не сохранена. Нажми «Повторить сохранение» или заверши задачи перед выходом.",
                )
            } else {
                crate::t(
                    "Новые записи не сохранятся. Заверши задачи или убери их из очереди перед выходом.",
                )
            }
        } else if queue.running.is_some() {
            crate::t("Перед выходом дождись конца разбора или нажми «Остановить разбор».")
        } else {
            crate::t("Чтобы сохранить записи и выйти, поставь очередь на паузу.")
        };
        self.say_hint(hint);
        true
    }
    pub(super) fn poll_recording_queue(&mut self) -> Option<ClipReport> {
        let q = &mut self.export_panel.recordings;
        if self.video_tools.missing() && q.work_pending() {
            q.wait_for_video_tools();
        }
        let start = !self.closing_after_jobs()
            && self.update_state != UpdateState::Installing
            && self.video_tools.available()
            && !self.storage_panel.exclusive();
        self.export_panel.recordings.tick(&self.eng, start)
    }
    pub(super) fn recording_progress(&mut self, progress: &crate::transfer::Progress) {
        let queue = &mut self.export_panel.recordings;
        if queue.running.is_some() {
            queue.stage = friendly(crate::diagnostics::redact(&progress.line()));
            queue.progress = progress.overall;
        }
    }

    pub(super) fn queue_recording(
        &mut self,
        dialog: &RecordingDlg,
        track: Option<usize>,
    ) -> Result<(), String> {
        let split = dialog.mode == 1;
        let queue = &mut self.export_panel.recordings;
        let delayed = queue.active() > 0 || self.eng.is_busy() || queue.paused;
        let plan = RecordingPlan::new(
            dialog.source.clone(),
            &dialog.title,
            &dialog.cfg,
            split.then_some(dialog.seconds),
            track,
            dialog.pending.as_ref(),
            dialog.continuing,
        )?;
        queue.enqueue(plan)?;
        if self.video_tools.missing() && queue.wait_for_video_tools() {
            let warning = queue.warning.clone();
            self.export_panel.focus_recordings();
            if warning.is_empty() {
                self.video_tools_hint(crate::t("Запись в очереди. Установи FFmpeg и нажми «Продолжить очередь»."));
            } else {
                self.say_hint(warning);
            }
            return Ok(());
        }
        let position = queue.active();
        let paused = queue.paused;
        if !queue.warning.is_empty() {
            let text = queue.warning.clone();
            self.say_hint(text);
        } else if delayed {
            let msg = if paused {
                crate::tf!("Добавлено в очередь · №{position}. Очередь на паузе.")
            } else {
                crate::tf!("Добавлено в очередь записей · №{position}")
            };
            self.say_hint(msg);
        } else {
            if !dialog.from_queue && !matches!(dialog.source, RecordingSource::Twitch(_)) {
                self.show_video_clips(ORIGINAL);
            }
            self.say(if split {
                crate::t("Готовлю видео к нарезке…")
            } else {
                crate::t("Ищу лучшие моменты…")
            });
        }
        // Acquire the worker immediately when idle. Subsequent clicks see it as busy.
        if !delayed {
            let _ = self.poll_recording_queue();
        }
        Ok(())
    }
}
