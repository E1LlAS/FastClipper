//! Translate a snapshot of the actual edited cues, including hand-written
//! and imported subtitles. No audio analysis and no new time intervals.
use super::*;
use crate::edit::CaptionMode;
use std::sync::{atomic::AtomicUsize, mpsc};

mod panel;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    pub(super) refresh_all: bool,
    resume_setup: bool,
    pub(super) confirm_rebuild: Option<usize>,
    pub(super) target: usize,
    pub(super) mode: CaptionMode,
    pub(super) note: String,
    pub(super) error: bool,
    pub(super) job: Option<Job>,
    pub(super) editing_translation: bool,
    pub(super) probe: crate::review::Installer,
}

struct Plan {
    clip: Option<String>,
    path: String,
    cues: Vec<Phrase>,
    masked: Vec<String>,
    before: String,
    target: String,
    mode: CaptionMode,
    todo: Vec<usize>,
}
impl Plan {
    fn new(ed: &EditorUi, target: &str, mode: CaptionMode) -> Self {
        let edit = &ed.e;
        let masked: Vec<_> = edit
            .subs
            .iter()
            .map(|p| edit.caption_text(p).into_owned())
            .collect();
        let todo = edit
            .subs
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                Self::include(p, &masked[i], target, ed.translation.refresh_all).then_some(i)
            })
            .collect();
        Self {
            clip: ed.clip.as_ref().map(|c| c.id.clone()),
            path: edit.path.clone(),
            cues: edit.subs.clone(),
            masked,
            before: edit.caption_language.clone(),
            target: target.to_owned(),
            mode,
            todo,
        }
    }

    fn include(cue: &Phrase, source: &str, target: &str, refresh_all: bool) -> bool {
        !source.trim().is_empty()
            && !cue.translation.as_ref().is_some_and(|t| {
                (!refresh_all || t.manual)
                    && t.language == target
                    && t.source == source
                    && !t.text.trim().is_empty()
            })
    }

    /// The dialog and the worker agree on what must be translated. Never
    /// overwrite a valid hand edit when refreshing the current language.
    fn estimate(ed: &EditorUi, target: &str) -> (usize, usize) {
        let mut missing = 0;
        let mut auto = 0;
        for cue in &ed.e.subs {
            let source = ed.e.caption_text(cue);
            if Self::include(cue, &source, target, false) {
                missing += 1;
            } else if Self::include(cue, &source, target, true) {
                auto += 1;
            }
        }
        (missing, auto)
    }

    #[cfg(test)]
    fn lines(&self) -> Vec<String> {
        self.todo.iter().map(|&i| self.masked[i].clone()).collect()
    }

    fn current(&self, ed: &EditorUi) -> bool {
        self.path == ed.e.path
            && self.before == ed.e.caption_language
            && self.clip.as_deref() == ed.clip.as_ref().map(|c| c.id.as_str())
            && self.cues == ed.e.subs
            && self
                .masked
                .iter()
                .zip(&ed.e.subs)
                .all(|(s, p)| ed.e.caption_text(p).as_ref() == s)
    }

    fn apply(&self, ed: &mut EditorUi, values: Vec<String>) -> Result<(), String> {
        if !self.current(ed) || ed.sub_busy || ed.speaker_job.is_some() {
            return Err(
                crate::t("Исходник или субтитры изменились. Запусти перевод ещё раз.").into(),
            );
        }
        if values.len() != self.todo.len() || values.iter().any(|s| s.trim().is_empty()) {
            return Err(crate::t("Модель вернула неполный перевод. Субтитры не изменены.").into());
        }
        ed.commit_step();
        if self.before != self.target {
            for cue in &mut ed.e.subs {
                cue.translation = None;
            }
        }
        for (&idx, text) in self.todo.iter().zip(values) {
            ed.e.subs[idx].translation = Some(subs::Translation {
                language: self.target.clone(),
                text: text.trim().to_owned(),
                source: self.masked[idx].clone(),
                manual: false,
            });
        }
        ed.e.caption_language.clone_from(&self.target);
        ed.e.caption_mode = self.mode;
        ed.translation.editing_translation = false;
        ed.semantic_matches = None;
        ed.commit_step();
        ed.remember_draft(false);
        Ok(())
    }
}

pub(super) struct Job {
    plan: Plan,
    result: mpsc::Receiver<Result<Vec<String>, String>>,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    ready: Arc<AtomicBool>,
    checked: Arc<AtomicUsize>,
}

impl Job {
    fn progress(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed), self.plan.todo.len())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl State {
    fn status(&mut self, result: Result<(), String>) {
        self.error = result.is_err();
        self.note = result.err().unwrap_or_default();
    }
}

impl EditorUi {
    pub(super) fn request_rebuild(&mut self) {
        if self.translating() {
            self.say(crate::t("Дождись перевода или останови его в субтитрах."));
            return;
        }
        let manual = self
            .e
            .subs
            .iter()
            .filter(|cue| {
                cue.translation
                    .as_ref()
                    .is_some_and(|t| t.manual && !t.text.trim().is_empty())
            })
            .count();
        if manual > 0
            && let Some(next) = self.grouped_words(true)
        {
            let kept = self
                .matching_translations(&next)
                .iter()
                .filter(|(_, t)| t.manual && !t.text.trim().is_empty())
                .count();
            if kept < manual {
                self.translation.confirm_rebuild = Some(manual - kept);
                return;
            }
        }
        self.commit_step();
        self.rechunk_preserving_voices();
    }

    pub(super) fn clear_translation(&mut self) {
        self.translation = State::default();
        self.e.caption_language.clear();
        self.e.caption_mode = CaptionMode::Original;
    }

    /// Recognition can split, merge or reorder cues. Neither list position
    /// nor a repeated word is enough to identify a previously edited line.
    fn matching_translations(&self, next: &[Phrase]) -> Vec<(usize, subs::Translation)> {
        let mut previous = std::collections::HashMap::new();
        for cue in &self.e.subs {
            if let Some(t) = &cue.translation {
                previous.insert(
                    (
                        cue.t0.to_bits(),
                        cue.t1.to_bits(),
                        cue.speaker,
                        cue.text.as_str(),
                    ),
                    t,
                );
            }
        }
        let mut matches = Vec::new();
        for (i, cue) in next.iter().enumerate() {
            let key = (
                cue.t0.to_bits(),
                cue.t1.to_bits(),
                cue.speaker,
                cue.text.as_str(),
            );
            if let Some(t) = previous.remove(&key)
                && t.language == self.e.caption_language
                && t.source == self.e.caption_text(cue).as_ref()
            {
                matches.push((i, t.clone()));
            }
        }
        matches
    }

    pub(super) fn replace_recognized_captions(&mut self, mut next: Vec<Phrase>) {
        let count = self
            .e
            .subs
            .iter()
            .filter(|cue| cue.translation.is_some())
            .count();
        let matches = self.matching_translations(&next);
        let restored = matches.len();
        for (i, t) in matches {
            next[i].translation = Some(t);
        }
        self.e.subs = next;
        if restored == 0 {
            self.clear_translation();
        } else {
            self.translation = State::default();
        }
        if restored < count {
            self.translation.note = crate::t(
                "Прежний перевод сохранён только для неизменённых фраз. Проверь остальные.",
            )
            .into();
        }
    }

    pub(super) fn open_translation(&mut self) {
        if self.translation.job.is_some() || self.translation_count() == 0 {
            return;
        }
        if !std::mem::take(&mut self.translation.resume_setup) {
            let current = subs::LANGS
                .iter()
                .take(3)
                .position(|l| l.1 == self.e.caption_language);
            let ui_lang = usize::from(crate::i18n::english());
            self.translation.target = current.unwrap_or_else(|| {
                if self.sub_lang == ui_lang {
                    1 - ui_lang
                } else {
                    ui_lang
                }
            });
            self.translation.mode = if self.e.caption_mode == CaptionMode::Both {
                CaptionMode::Both
            } else {
                CaptionMode::Translated
            };
        }
        self.translation.open = true;
        self.translation.refresh_all = false;
        self.translation.status(Ok(()));
        if store::neural() && !self.translation_ready() {
            self.translation.probe.start();
        }
        self.ctx.request_repaint();
    }

    fn translation_ready(&self) -> bool {
        use crate::review::{Availability, install};
        store::neural()
            && (self.translation.probe.state == Availability::Ready
                || install::installed(&store::tools_dir(), install::QWEN).is_some())
    }

    pub(super) fn translation_count(&self) -> usize {
        self.e
            .subs
            .iter()
            .filter(|p| !p.text.trim().is_empty())
            .count()
    }

    fn translation_blocker(&self) -> Option<&'static str> {
        if self.is_exporting() || self.submitting_exports() {
            Some(crate::t("Дождись завершения экспорта."))
        } else if self.sub_busy || self.speaker_job.is_some() || self.studio_running() {
            Some(crate::t("Дождись завершения обработки субтитров."))
        } else if self.translation_count() == 0 {
            Some(crate::t("Сначала распознай речь или добавь субтитры."))
        } else {
            None
        }
    }

    fn start_translation(&mut self) -> bool {
        if self.translation.job.is_some() || self.translation_blocker().is_some() {
            return false;
        }
        let Some(&(_, target)) = subs::LANGS
            .get(self.translation.target)
            .filter(|l| l.1 != "auto")
        else {
            return false;
        };
        let plan = Plan::new(self, target, self.translation.mode);
        if let Some(&i) = plan.todo.iter().find(|&&i| {
            plan.masked[i]
                .chars()
                .nth(crate::review::translate::MAX_CHARS)
                .is_some()
        }) {
            self.translation.open = false;
            self.subtitle_query.clear();
            self.semantic_matches = None;
            self.semantic_scan = None;
            self.translation.editing_translation = false;
            self.choose_phrase(i, true);
            let n = i + 1;
            self.translation.status(Err(crate::tf!(
                "Фраза {n} слишком длинная. Сократи её или раздели и повтори перевод."
            )));
            return false;
        }
        self.translation.status(Ok(()));
        if plan.todo.is_empty() {
            self.set_caption_mode(self.translation.mode);
            self.translation.open = false;
            return true;
        }
        if !self.translation_ready() {
            return false;
        }
        let lines = plan.masked.clone();
        let todo = plan.todo.clone();
        let (sender, result) = mpsc::sync_channel(1);
        let job = Job {
            plan,
            result,
            done: Arc::new(AtomicUsize::new(0)),
            ready: Arc::new(AtomicBool::new(false)),
            checked: Arc::new(AtomicUsize::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
        };
        let stop = job.stop.clone();
        let done = job.done.clone();
        let checked = job.checked.clone();
        let ready = job.ready.clone();
        let ctx = self.ctx.clone();
        let launched = std::thread::Builder::new()
            .name("caption-translation".into())
            .spawn(move || {
                let result = crate::review::translate::translate_reporting(
                    &lines,
                    &todo,
                    target,
                    &stop,
                    &|completed, _| {
                        done.store(completed.min(todo.len()), Ordering::Relaxed);
                        ctx.request_repaint();
                    },
                    &|bytes, total| {
                        let percent = (bytes.saturating_mul(100) / total.max(1)).min(100) as usize;
                        if checked.swap(percent, Ordering::Relaxed) != percent {
                            ctx.request_repaint();
                        }
                    },
                    &|| {
                        ready.store(true, Ordering::Release);
                        ctx.request_repaint();
                    },
                );
                let _ = sender.send(result);
                ctx.request_repaint();
            });
        if launched.is_err() {
            self.translation.status(Err(crate::t(
                "Не удалось запустить перевод. Повтори попытку.",
            )
            .into()));
            self.translation.open = false;
            return false;
        }
        self.translation.job = Some(job);
        self.translation.open = false;
        true
    }

    pub(super) fn stop_translation(&mut self) {
        self.translation.job = None;
        self.translation.status(Ok(()));
        self.translation.open = false;
        self.ctx.request_repaint();
    }

    pub(crate) fn translating(&self) -> bool {
        self.translation.job.is_some()
    }

    pub(crate) fn poll_translation(&mut self) {
        let Some(job) = self.translation.job.as_ref() else {
            return;
        };
        let result = if !job.plan.current(self) {
            Err(crate::t("Исходник или субтитры изменились. Запусти перевод ещё раз.").into())
        } else if !store::neural() {
            Err(crate::t("Включи нейросети в «Настройки → Нейросети».").into())
        } else {
            match job.result.try_recv() {
                Ok(reply) => reply,
                Err(mpsc::TryRecvError::Empty) => {
                    self.ctx
                        .request_repaint_after(std::time::Duration::from_millis(300));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => Err(crate::t(
                    "Локальная Qwen не завершила перевод. Субтитры не изменены.",
                )
                .into()),
            }
        };
        let job = self.translation.job.take().unwrap();
        let result = result.and_then(|values| job.plan.apply(self, values));
        if result.is_err() {
            self.translation.probe.cancel();
        }
        self.translation.status(result);
        self.ctx.request_repaint();
    }

    pub(super) fn set_caption_mode(&mut self, mode: CaptionMode) {
        if mode == self.e.caption_mode || self.translating() {
            return;
        }
        self.commit_step();
        self.e.caption_mode = mode;
        self.commit_step();
        self.remember_draft(false);
        self.ctx.request_repaint();
    }

    fn update_translation_text(&mut self, i: usize, text: String) {
        let Some(cue) = self.e.subs.get(i) else {
            return;
        };
        if self.e.caption_language.is_empty() || self.translating() {
            return;
        }
        let source = self.e.caption_text(cue).into_owned();
        if cue.translation.as_ref().is_some_and(|t| {
            t.text == text && t.source == source && t.language == self.e.caption_language
        }) {
            return;
        }
        self.e.subs[i].translation = Some(subs::Translation {
            text,
            source,
            language: self.e.caption_language.clone(),
            manual: true,
        });
        self.semantic_matches = None;
        self.ctx.request_repaint();
    }
}
