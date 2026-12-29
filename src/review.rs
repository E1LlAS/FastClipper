//! Optional local second pass. The original detector's result is kept intact.
use crate::store::{Clip, Config};
use serde::{Deserialize, Serialize};

mod context;
pub(crate) mod install;
mod media;
mod ollama;
mod portable;
mod queue;
mod rubric;
mod speech;
pub(crate) use context::ClipEdge;
pub(crate) use media::spoken_text;
#[cfg(test)]
mod tests;

pub(crate) use ollama::{Availability, Installer};
pub(crate) use portable::EmbeddingSession;
pub(crate) use queue::{Queue, Snapshot};
pub(crate) const MODEL: &str = "qwen3-vl:2b-instruct";
pub(crate) const NAME: &str = "Qwen3‑VL 2B Instruct";
pub(crate) const MAX_SECONDS: f64 = 180.;
pub(crate) const RULES: &str = "Событие — до 35 баллов, развязка или реакция — до 25, понятность и завершённость — по 15, темп — до 10. У проходных и оборванных моментов есть потолок. Громкость, название и просмотры баллов не добавляют.";
pub(crate) const REVIEW_HELP: &str = "Кадры и речь оцениваются отдельно. Если доступны оба разбора, более сильный даёт 85% оценки, второй — 15%. Если доступен один, используется его балл. Громкость и просмотры баллов не добавляют.";

pub(crate) fn enabled(cfg: &Config) -> bool {
    cfg.neural_enabled && cfg.rate_clips
}
/// One local runtime for all transient candidates in a recording. Opening
/// never installs a model or persists a clip. The ordinary queue sees the
/// same Review field on the final clip and will not submit it a second time.
pub(crate) struct Shortlist(portable::Session);
impl Shortlist {
    pub(crate) fn open(stop: &std::sync::atomic::AtomicBool) -> Result<Self, String> {
        crate::store::require_neural()?;
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err(crate::t("Остановлено.").into());
        }
        let session = portable::Session::open(ollama::Local::default(), stop)?;
        session.model.ready()?;
        Ok(Self(session))
    }
    pub(crate) fn evaluate(
        &self,
        path: &std::path::Path,
        event: Option<u64>,
        gpu: bool,
        stop: &std::sync::atomic::AtomicBool,
        transcript: Option<String>,
    ) -> Result<Review, String> {
        use std::sync::atomic::Ordering;
        crate::store::require_neural()?;
        let mut clip = Clip {
            src: path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        if let Some(at) = event {
            clip.rest.insert("moment_offset".into(), at.into());
            clip.rest.insert("source_offset".into(), 0.into());
        }
        let (sample, file) = media::take_with_transcript(&clip, transcript, stop)?;
        if stop.load(Ordering::Acquire) {
            return Err(crate::t("Остановлено.").into());
        }
        let review = self.0.model.review(&sample, gpu, stop)?;
        if stop.load(Ordering::Acquire) || !file.still_owned().unwrap_or(false) {
            return Err(crate::t("Исходный фрагмент изменился.").into());
        }
        crate::store::require_neural()?;
        Ok(review)
    }
}
pub(crate) fn eligible(c: &Clip) -> bool {
    !c.id.is_empty()
        && !c.is_full_recording()
        && !c.is_slice()
        && c.duration.is_finite()
        && (0.0..=MAX_SECONDS + 0.5).contains(&c.duration)
        && (c.files.iter().any(|f| !f.is_empty()) || (!c.edited() && !c.src.is_empty()))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Review {
    marks: [u8; 5],
    #[serde(default = "legacy_scale")]
    scale: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    other_marks: Option<[u8; 5]>,
    evidence: String,
    speech: bool,
    #[serde(default)]
    from_speech: bool,
    frames: u8,
}
fn legacy_scale() -> u8 {
    rubric::LEGACY
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum VisualKind {
    Test,
    Talk,
    Routine,
    Event,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    action: String,
    basis: Option<VisualKind>,
    event: u8,
    payoff: u8,
    context: u8,
    ending: u8,
    pace: u8,
}

const ACTION_LIMIT: usize = 110;

// The model can run into its schema limit in the middle of a word.
// Reject runaway repetitions instead of saving them in the clip tooltip.
fn observation(raw: &str) -> Result<String, String> {
    let words: Vec<_> = raw.split_whitespace().collect();
    if raw.chars().count() > ACTION_LIMIT
        || words.iter().any(|w| w.chars().count() > 45)
        || words.windows(4).any(|w| w.iter().all(|word| word == &w[0]))
    {
        return Err(crate::t("Модель не смогла кратко описать событие.").into());
    }
    let mut action = words.join(" ");
    if raw.chars().count() == ACTION_LIMIT
        && action.ends_with(char::is_alphanumeric)
        && let Some(space) = action.rfind(' ')
    {
        action.truncate(space);
        action.push('…');
    }
    Ok(action)
}

impl Review {
    // Both the shortlist and the saved card must use the same result.
    fn checked_points(&self) -> Option<i32> {
        let main = rubric::points(self.marks, self.scale)?;
        let Some(marks) = self.other_marks else {
            return Some(main);
        };
        let other = rubric::points(marks, self.scale)?;
        if self.scale != rubric::SCALE || !self.speech || other > main {
            return None;
        }
        Some(rubric::combine(main, other))
    }
    pub(crate) fn points(&self) -> i32 {
        self.checked_points().unwrap_or_default()
    }
    pub(crate) fn legacy(&self) -> bool {
        self.scale == rubric::LEGACY
    }
    fn valid(&self) -> bool {
        self.checked_points().is_some()
            && (1..=16).contains(&self.frames)
            && self.evidence.chars().count() <= 240
            && self.evidence.chars().filter(|c| c.is_alphabetic()).count() >= 5
            && !self.evidence.chars().any(|c| c.is_control())
    }
    fn parse(raw: &str, speech: bool, frames: u8) -> Result<Self, String> {
        let v: Reply = serde_json::from_str(raw).map_err(|_| crate::t("Модель вернула неполный разбор."))?;
        let mut marks = [v.event, v.payoff, v.context, v.ending, v.pace];
        if marks.iter().any(|&v| v > rubric::SCALE) {
            return Err(crate::t("Модель вернула балл за пределами шкалы.").into());
        }
        // A changing test pattern is not an event. Constrain inconsistent marks
        // using the observed scene type, before comparing the two channels.
        match (speech, v.basis) {
            (false, Some(VisualKind::Test)) => marks = [0; 5],
            (false, Some(VisualKind::Talk)) => {
                marks[0] = marks[0].min(2);
                marks[1] = 0;
            }
            (false, Some(VisualKind::Routine)) => {
                marks[0] = marks[0].min(4);
                marks[1] = marks[1].min(2);
            }
            (false, Some(VisualKind::Event)) | (true, None) => {}
            _ => return Err(crate::t("Модель вернула разбор не того типа.").into()),
        }
        let review = Self {
            marks,
            scale: rubric::SCALE,
            other_marks: None,
            evidence: observation(&v.action)?,
            speech,
            from_speech: speech,
            frames,
        };
        if !review.valid() {
            return Err(crate::t("Не удалось подтвердить оценку модели.").into());
        }
        Ok(review)
    }
    pub(crate) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Self>, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(serde_json::from_value::<Self>(v).ok().filter(Self::valid))
    }
    pub(crate) fn evidence(&self) -> &str {
        &self.evidence
    }
    pub(crate) fn breakdown(&self) -> String {
        let [a, b, c, d, e] = self.marks;
        let scale = self.scale;
        let main = if self.from_speech {
            crate::t("Речь")
        } else {
            crate::t("Кадры")
        };
        let inputs = if self.legacy() {
            crate::t("Прежняя оценка по старой шкале.").to_owned()
        } else if let Some(other) = self.other_marks {
            let second = if self.from_speech {
                crate::t("Кадры")
            } else {
                crate::t("Речь")
            };
            let strong = rubric::points(self.marks, scale).unwrap_or_default();
            let weak = rubric::points(other, scale).unwrap_or_default();
            format!(
                "{main} {strong} × 85% + {second} {weak} × 15% ≈ {}",
                self.points()
            )
        } else {
            crate::tf!("Только {} · {} из 100", main.to_lowercase(), self.points())
        };
        crate::tf!(
            "{inputs}\n\n{main} · Событие {a}/{scale} · Развязка {b}/{scale}\nКонтекст {c}/{scale} · Завершённость {d}/{scale} · Темп {e}/{scale}"
        )
    }
    pub(crate) fn detail(&self, first: i32) -> String {
        crate::tf!(
            "{NAME}\n{}\n{}\n\n{RULES}\nПервичная оценка — {first} из 100.",
            self.evidence, self.breakdown()
        )
    }
}
impl Clip {
    /// The catalog must distinguish an actual zero from no assessment.
    /// Full recordings and fixed-length slices never show a clip score.
    pub(crate) fn displayed_rating(&self) -> Option<i32> {
        if self.is_slice() || self.is_full_recording() {
            return None;
        }
        self.neural_review
            .as_ref()
            .and_then(Review::checked_points)
            .or_else(|| (self.score > 0 || !self.why.trim().is_empty()).then_some(self.score))
    }

    pub(crate) fn rating(&self) -> i32 {
        self.neural_review
            .as_ref()
            .and_then(Review::checked_points)
            .unwrap_or(self.score)
    }
    pub(crate) fn rating_grade(&self) -> &str {
        if self.neural_review.is_none() && !self.grade.is_empty() {
            &self.grade
        } else {
            crate::score::grade(self.rating())
        }
    }
    pub(crate) fn rating_hint(&self) -> String {
        if let Some(r) = &self.neural_review {
            return r.detail(self.score);
        }
        if self.score > 0
            && let Some(details) = crate::score::sound_only_details(&self.why)
        {
            return format!("{}\n{details}", crate::score::AUDIO_ONLY_EXPLANATION);
        }
        if self.why.is_empty() {
            crate::t("Нейросеть ещё не оценивала этот клип.").into()
        } else {
            crate::tf!("Первичная оценка\n{}", self.why)
        }
    }
}
// The stronger channel supplies the explanation. Keep the second score too:
// identical marks in one channel used to erase every difference in the other.
fn combine_reviews(visual: Option<Review>, speech: Option<Review>) -> Option<Review> {
    match (visual, speech) {
        (Some(v), Some(s)) if v.marks == [0; 5] => Some(s),
        (Some(v), Some(s)) => {
            let (mut best, other) = if s.points() > v.points() { (s, v) } else { (v, s) };
            best.from_speech = best.speech;
            best.speech = true;
            best.other_marks = Some(other.marks);
            Some(best)
        }
        (v, s) => v.or(s),
    }
}
