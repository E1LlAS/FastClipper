//! Optional local second pass. The original detector's result is kept intact.
use crate::store::{Clip, Config};
use serde::{Deserialize, Serialize};

pub(crate) mod install;
mod media;
mod ollama;
mod portable;
mod queue;
mod rubric;
mod speech;
mod context;
pub(crate) use context::ClipEdge;
pub(crate) use media::spoken_text;
#[cfg(test)]
mod tests;

pub(crate) use ollama::{Availability, Installer};
pub(crate) use queue::{Queue, Snapshot};
pub(crate) const MODEL: &str = "qwen3-vl:2b-instruct";
pub(crate) const NAME: &str = "Qwen3‑VL 2B Instruct";
pub(crate) const MAX_SECONDS: f64 = 180.;
pub(crate) const RULES: &str = "Событие — до 35 баллов, развязка или реакция — до 25, понятность и завершённость — по 15, темп — до 10. У проходных и оборванных моментов есть потолок. Громкость, название и просмотры баллов не добавляют.";

pub(crate) fn enabled(cfg: &Config) -> bool {
    cfg.neural_enabled && cfg.rate_clips
}
/// One local runtime for all transient candidates in a recording. Opening
/// never installs a model or persists a clip. The ordinary queue sees the
/// same Review field on the final clip and will not submit it a second time.
pub(crate) struct Shortlist(portable::Session);
impl Shortlist {
    pub(crate) fn open(stop:&std::sync::atomic::AtomicBool)->Result<Self,String>{
        crate::store::require_neural()?;
        if stop.load(std::sync::atomic::Ordering::Acquire){return Err("Остановлено.".into());}
        let session=portable::Session::open(ollama::Local::default(),stop)?;
        session.model.ready()?;
        Ok(Self(session))
    }
    pub(crate) fn evaluate(&self,path:&std::path::Path,event:Option<u64>,gpu:bool,
                           stop:&std::sync::atomic::AtomicBool,transcript:Option<String>)->Result<Review,String>{
        use std::sync::atomic::Ordering;
        crate::store::require_neural()?;
        let mut clip=Clip{src:path.to_string_lossy().into_owned(),..Default::default()};
        if let Some(at)=event {
            clip.rest.insert("moment_offset".into(),at.into());
            clip.rest.insert("source_offset".into(),0.into());
        }
        let (sample,file)=media::take_with_transcript(&clip,transcript,stop)?;
        if stop.load(Ordering::Acquire) {return Err("Остановлено.".into());}
        let review=self.0.model.review(&sample,gpu,stop)?;
        if stop.load(Ordering::Acquire) || !file.still_owned().unwrap_or(false) {
            return Err("Исходный фрагмент изменился.".into());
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
    evidence: String,
    speech: bool,
    #[serde(default)]
    from_speech: bool,
    frames: u8,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    evidence: String,
    #[serde(default)]
    basis: String,
    event: u8,
    payoff: u8,
    context: u8,
    ending: u8,
    pace: u8,
}

impl Review {
    pub(crate) fn points(&self)->i32 { rubric::points(self.marks).unwrap_or_default() }
    fn valid(&self) -> bool {
        rubric::points(self.marks).is_some()
            && (1..=16).contains(&self.frames)
            && self.evidence.chars().count() <= 240
            && self.evidence.chars().filter(|c| c.is_alphabetic()).count() >= 5
            && !self.evidence.chars().any(|c| c.is_control())
    }
    fn parse(raw: &str, speech: bool, frames: u8) -> Result<Self, String> {
        let v: Reply = serde_json::from_str(raw).map_err(|_| "Модель вернула неполный разбор.")?;
        match v.basis.as_str() {
            "visual" => {}
            "speech" | "" if speech => {}
            "speech" | "insufficient" if !speech => return Err(
                "По кадрам мало данных. Для разбора речи установи распознавание в «Нейросетях»."
                    .into(),
            ),
            _ => return Err("Недостаточно данных для оценки этого момента.".into()),
        }
        let review = Self {
            marks: [v.event, v.payoff, v.context, v.ending, v.pace],
            evidence: v.evidence.split_whitespace().collect::<Vec<_>>().join(" "),
            speech,
            from_speech: speech,
            frames,
        };
        if !review.valid() {
            return Err("Не удалось подтвердить оценку модели.".into());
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
    pub(crate) fn detail(&self, first: i32) -> String {
        let [a, b, c, d, e] = self.marks;
        let inputs = if self.from_speech {
            "сильнее реплика"
        } else if self.speech {
            "сильнее событие в кадре"
        } else {
            "по кадрам"
        };
        format!(
            "{NAME} · {inputs}\n{}\n\nСобытие {a}/4 · Развязка {b}/4 · Контекст {c}/4\nЗавершённость {d}/4 · Темп {e}/4\n\n{RULES}\nПервичная оценка — {first} из 100.",
            self.evidence
        )
    }
}
impl Clip {
    pub(crate) fn rating(&self) -> i32 {
        self.neural_review
            .as_ref()
            .and_then(|r| rubric::points(r.marks))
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
            "Нейросеть ещё не оценивала этот клип.".into()
        } else {
            format!("Первичная оценка\n{}", self.why)
        }
    }
}
// Either channel can carry a complete moment. A webcam with little motion should
// not dilute a joke, and an unrelated shout should not drown out an on-screen win.
fn better(visual: Option<Review>, speech: Option<Review>) -> Option<Review> {
    let heard = speech.is_some();
    let score = |r: &Review| rubric::points(r.marks).unwrap_or_default();
    let mut best = match (visual, speech) {
        (Some(v), Some(s)) if score(&s) > score(&v) => s,
        (Some(v), _) => v,
        (_, s) => s?,
    };
    best.from_speech = best.speech;
    best.speech = heard;
    Some(best)
}
