//! Evaluate bounded local probes before committing any output. A failed
//! candidate never masquerades as an AI evaluation.
use super::{
    checkpoint::{Checkpoint, Phase},
    *,
};
use crate::review::{Review, Shortlist};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

mod context;
#[cfg(test)]
mod native;

pub(super) type Moment = (i32, usize, String, Option<score::VodAudioCheck>);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Candidate {
    pub score: i32,
    pub event: usize,
    pub why: String,
    pub start: u64,
    pub len: u64,
    pub check: Option<score::VodAudioCheck>,
    #[serde(default, deserialize_with = "Review::read")]
    pub review: Option<Review>,
    checked_words: bool,
    attempted: bool,
}
impl Candidate {
    // When resuming the analysis stage, an old four-point review still needs
    // evaluation. The saving stage never reorders an already published group.
    fn needs_review(&self) -> bool {
        !self.attempted || self.review.as_ref().is_some_and(Review::legacy)
    }

    fn valid(&self, duration: usize) -> bool {
        self.event < duration
            && self.start <= self.event as u64
            && self.len > 0
            && self.len <= 616
            && self.start.saturating_add(self.len) <= duration as u64
            && self.start + self.len > self.event as u64
            && self.why.len() < 4096
            && (0..=100).contains(&self.score)
    }
}
pub(super) fn model(e: &Engine, enabled: bool) -> Option<Shortlist> {
    if !enabled || e.stopped() {
        return None;
    }
    e.progress(crate::t("Проверяю локальную модель Qwen…"), 0.);
    match Shortlist::open(&e.stop) {
        Ok(m) => Some(m),
        Err(reason) => {
            if !e.stopped() {
                e.log(crate::tf!(
                    "Отбор Qwen недоступен. {reason} Использую обычную оценку."
                ));
            }
            None
        }
    }
}
pub(super) fn limit(n: u32, smart: bool) -> usize {
    n.clamp(1, 100) as usize * if smart { 5 } else { 1 }
}
fn order(score: i32, review: Option<&Review>) -> (bool, i32, i32) {
    (
        review.is_some(),
        review.map_or(score, Review::points),
        score,
    )
}
pub(super) fn review_viewers(
    e: &Engine,
    cfg: &store::Config,
    clips: &mut [(i32, String, twitch::TopClip, PathBuf, Option<Review>)],
) {
    if clips.is_empty() {
        return;
    }
    let n = clips
        .iter()
        .take_while(|c| c.0 >= cfg.ready_min as i32)
        .count()
        .min(limit(cfg.ready_keep, true));
    if n == 0 {
        return;
    }
    let Some(model) = model(e, cfg.ready_smart && cfg.neural_enabled) else {
        return;
    };
    let mut assessed = 0;
    for (i, c) in clips.iter_mut().take(n).enumerate() {
        if e.stopped() || !store::neural() {
            break;
        }
        e.progress(
            crate::tf!("Qwen · клип зрителей {} из {n}", i + 1),
            i as f64 / n.max(1) as f64,
        );
        c.4 = model
            .evaluate(&c.3, None, !cfg.neural_cpu, &e.stop, None)
            .ok();
        assessed += usize::from(c.4.is_some());
    }
    clips.sort_by_key(|r| Reverse(order(r.0, r.4.as_ref())));
    if !e.stopped() {
        e.log(crate::tf!("Клипы зрителей · Qwen оценила {assessed} из {n}. Остальные сохраню по первичной оценке, если останутся места."));
    }
}

fn terminal(s: &str) -> bool {
    s.trim_end_matches([' ', '»', '"', '’', ')'])
        .ends_with(['.', '!', '?', '…'])
}
/// Keep every second already selected by the acoustic heuristic. Only bridge
/// a boundary when a word crosses it, or a connected phrase straddles it.
fn phrase_bounds(
    words: &[crate::subs::Word],
    start: u64,
    end: u64,
    min: u64,
    max: u64,
) -> (u64, u64) {
    let mut words = words
        .iter()
        .filter(|w| {
            w.t0.is_finite()
                && w.t1.is_finite()
                && w.t1 > w.t0
                && w.t0 >= 0.
                && w.text.chars().any(|c| c.is_alphanumeric())
        })
        .collect::<Vec<_>>();
    words.sort_by(|a, b| a.t0.total_cmp(&b.t0));
    let mut l = start;
    let mut r = end;
    let mut i = 0;
    while i < words.len() {
        let mut j = i;
        while j + 1 < words.len()
            && !terminal(&words[j].text)
            && words[j + 1].t0 - words[j].t1 < 0.7
        {
            j += 1;
        }
        let (a, b) = (words[i].t0, words[j].t1);
        if a < start as f64 && b > start as f64 {
            l = l.min((a - 0.15).floor().max(min as f64) as u64);
        }
        if a < end as f64 && b > end as f64 {
            r = r.max((b + 0.25).ceil().min(max as f64) as u64);
        }
        i = j + 1;
    }
    (l, r)
}
fn extend(
    e: &Engine,
    cfg: &store::Config,
    c: &mut Candidate,
    duration: usize,
    src: &str,
    track: Option<usize>,
    work: &Path,
    model: Option<&Shortlist>,
) -> Option<String> {
    if !cfg.context || !cfg.neural_enabled || !store::neural() || c.checked_words || e.stopped() {
        return None;
    }
    let quality = crate::subs::available_model()?;
    let min = (c.event as u64).saturating_sub(cfg.pre as u64 + 8);
    let max = (c.event as u64 + cfg.post as u64 + 8).min(duration as u64);
    let (a, b) = (c.start, c.start + c.len);
    if min >= a && max <= b {
        c.checked_words = true;
        return None;
    }
    // A remote HLS input is cropped to short audio before calling speech
    // recognition. No signed URL enters the recognizer or the checkpoint.
    let mut args = Vec::<String>::new();
    if src.starts_with("https://") || src.starts_with("http://") {
        args.extend(["-rw_timeout", ff::RW_TIMEOUT, "-user_agent", ff::UA].map(String::from));
    }
    let from = min.saturating_sub(1);
    let until = (max + 1).min(duration as u64);
    let wav = work.join(format!("dialogue-{:016x}.wav", rand::random::<u64>()));
    args.extend([
        "-ss".into(),
        from.to_string(),
        "-t".into(),
        (until - from).to_string(),
        "-i".into(),
        src.into(),
    ]);
    if let Some(track) = track {
        args.extend(["-map".into(), format!("0:a:{track}")]);
    }
    args.extend(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"].map(String::from));
    args.push(wav.to_string_lossy().into_owned());
    let result = ff::run_for_audio_analysis(&args, &e.stop, Duration::from_secs(90));
    let words = (ff::ok(&result) && !e.stopped()).then(|| {
        crate::subs::transcribe(
            &wav.to_string_lossy(),
            0.,
            (until - from) as f64,
            quality,
            "auto",
            &e.stop,
            &|_| {},
        )
    });
    let _ = std::fs::remove_file(wav);
    let mut words = words?.ok()?;
    if e.stopped() || !store::neural() {
        return None;
    }
    for w in &mut words {
        w.t0 += from as f64;
        w.t1 += from as f64;
    }
    let ((first, last), text) = context::select(&mut words, (a, b), (min, max), |parts| {
        model.map_or(crate::review::ClipEdge::Keep, |m| {
            m.dialogue(parts, !cfg.neural_cpu, &e.stop)
        })
    });
    c.start = first;
    c.len = last - first;
    c.checked_words = true;
    text
}

pub(super) fn space(work: &Path) -> bool {
    // One active probe plus at most a small collection of winners. The
    // preflight does not replace FFmpeg's own checked writes.
    matches!(
        twitch::download_space::available_on(work),
        Ok(None) | Ok(Some(268_435_456..))
    )
}
const CACHE_LIMIT: u64 = 512 * 1024 * 1024;
#[derive(Default)]
struct Probes {
    used: u64,
    keep: HashMap<usize, PathBuf>,
}
impl Probes {
    fn retain(&mut self, c: &Candidate, path: PathBuf, work: &Path) {
        let size = path.metadata().map_or(u64::MAX, |m| m.len());
        if c.review.is_some() && self.used.saturating_add(size) <= CACHE_LIMIT && space(work) {
            self.used += size;
            self.keep.insert(c.event, path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
    fn keep_top(&mut self, rows: &[Candidate], target: usize) {
        let mut best = rows
            .iter()
            .filter(|c| c.review.is_some())
            .collect::<Vec<_>>();
        best.sort_by_key(|r| Reverse(order(r.score, r.review.as_ref())));
        let winners = best
            .iter()
            .take(target)
            .map(|c| c.event)
            .collect::<HashSet<_>>();
        self.keep.retain(|event, path| {
            if winners.contains(event) {
                return true;
            }
            let size = path.metadata().map_or(0, |m| m.len());
            if std::fs::remove_file(path).is_ok() {
                self.used = self.used.saturating_sub(size);
            }
            false
        });
    }
}
impl Drop for Probes {
    fn drop(&mut self) {
        for p in self.keep.values() {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub(super) struct Selection<'a> {
    pub e: &'a Engine,
    pub cfg: &'a store::Config,
    pub work: &'a Path,
    pub length: usize,
    pub levels: Option<&'a [f64]>,
    pub speech: Option<&'a str>,
    pub track: Option<usize>,
}
impl Selection<'_> {
    pub(super) fn save(
        self,
        cp: &mut Checkpoint,
        rank: impl FnOnce(usize) -> Vec<Moment>,
        mut fetch: impl FnMut(&Candidate, &Path) -> Result<PathBuf, String>,
        mut publish: impl FnMut(&Candidate, &Path) -> Result<Clip, String>,
    ) -> Result<usize, String> {
        let Self {
            e,
            cfg,
            work,
            length,
            levels,
            speech,
            track,
        } = self;
        let wanted = limit(cfg.vod_top, false);
        let previous = cp.get::<Vec<Candidate>>("ranking", 0, 4 * 1024 * 1024);
        let smart = cfg.smart_selection && cfg.neural_enabled && store::neural();
        let pending = previous
            .as_ref()
            .is_none_or(|rows| rows.iter().any(Candidate::needs_review));
        let mut model = model(e, smart && pending && !cp.saving());
        if e.stopped() {
            return Err("остановлено".into());
        }
        let mut rows = if let Some(rows) = previous {
            if rows.len() > limit(cfg.vod_top, true)
                || !rows.iter().all(|c| c.valid(length))
                || rows.iter().map(|r| r.event).collect::<HashSet<_>>().len() != rows.len()
            {
                return Err(crate::t("Повреждён список моментов. Начни разбор заново.").into());
            }
            rows
        } else {
            if cp.saving() {
                return Err(
                    crate::t("Не найден список уже сохранённых моментов. Начни разбор заново.").into(),
                );
            }
            let cap = limit(cfg.vod_top, model.is_some());
            let mut selected = HashSet::new();
            let rows = rank(cap)
                .into_iter()
                .filter(|(_, ev, _, _)| selected.insert(*ev))
                .take(cap)
                .map(|(score, event, why, check)| {
                    let (start, len) = score::context_bounds(
                        levels,
                        event,
                        cfg.pre as u64,
                        cfg.post as u64,
                        8,
                        length,
                        cfg.context,
                    );
                    Candidate {
                        score,
                        event,
                        start,
                        len,
                        why,
                        check,
                        review: None,
                        checked_words: false,
                        attempted: false,
                    }
                })
                .collect::<Vec<_>>();
            cp.put("ranking", 0, &rows)?;
            rows
        };
        let n = rows.len();
        if n == 0 {
            e.log(crate::tf!(
                "С выбранным порогом {} моментов не найдено.",
                cfg.min_score
            ));
            return Ok(0);
        }
        let target = n.min(wanted);
        let mut probes = Probes::default();
        for i in 0..n {
            if e.stopped() {
                return Err("остановлено".into());
            }
            let c = &mut rows[i];
            if !c.needs_review() || model.is_none() {
                continue;
            }
            if !space(work) || !store::neural() {
                e.log(crate::t("Недостаточно места для временных проб или оценка выключена. Продолжаю по имеющимся оценкам."));
                break;
            }
            e.progress(
                crate::tf!("Qwen · временный фрагмент {} из {n}", i + 1),
                i as f64 / n as f64,
            );
            let transcript =
                speech.and_then(|src| extend(e, cfg, c, length, src, track, work, model.as_ref()));
            if e.stopped() {
                return Err("остановлено".into());
            }
            let tmp = work.join(format!("candidate-{}.mp4", c.event));
            let probe = match fetch(c, &tmp) {
                Err(reason) if super::recording::should_pause(&reason) => return Err(reason),
                result => result,
            };
            if let Ok(path) = probe {
                let relative = (c.event as u64).saturating_sub(c.start);
                if verify_vod_audio(c.check, &path.to_string_lossy(), relative, c.len, &e.stop)
                    .is_ok()
                    && let Some(model) = &model
                    && let Ok(review) = model.evaluate(&path, Some(relative), !cfg.neural_cpu, &e.stop, transcript)
                    {
                    c.review = Some(review);
                    }
                probes.retain(c, path, work);
            }
            if e.stopped() {
                return Err("остановлено".into());
            }
            c.attempted = true;
            probes.keep_top(&rows, target);
            cp.put("ranking", 0, &rows)?;
            cp.stage(Phase::Review, i + 1, n)?;
        }
        drop(model.take());
        let assessed = rows.iter().filter(|r| r.review.is_some()).count();
        if cfg.smart_selection && !e.stopped() {
            e.log(crate::tf!("Qwen · оценено {assessed} из {n}. Сохраняю до {target} лучших. Для неоценённых доступен первичный балл."));
        }
        rows.sort_by_key(|r| Reverse(order(r.score, r.review.as_ref())));
        // A crash between publication and the checkpoint write must not result
        // in a second output. Reconcile against stable IDs before cutting.
        for c in &rows {
            if cp.already_saved(e, c.event)? {
                cp.saved(c.event)?;
            }
        }
        cp.stage(Phase::Saving, cp.count(), target)?;
        let mut failures = 0;
        for i in 0..rows.len() {
            if cp.count() >= target {
                break;
            }
            if e.stopped() {
                return Err("остановлено".into());
            }
            if cp.already_saved(e, rows[i].event)? {
                continue;
            }
            e.progress(
                crate::tf!("Сохраняю момент {} из {target}", cp.count() + 1),
                cp.count() as f64 / target as f64,
            );
            if !rows[i].checked_words
                && rows[i].review.is_none()
                && let Some(src) = speech
            {
                let _ = extend(e, cfg, &mut rows[i], length, src, track, work, None);
                if e.stopped() {
                    return Err("остановлено".into());
                }
                if rows[i].checked_words {
                    cp.put("ranking", 0, &rows)?;
                }
            }
            let c = &rows[i];
            let cached = probes.keep.remove(&c.event);
            let tmp = work.join(format!("final-{}.mp4", c.event));
            let path = match cached.map(Ok).unwrap_or_else(|| fetch(c, &tmp)) {
                Ok(path) => path,
                Err(reason) if super::recording::should_pause(&reason) => return Err(reason),
                Err(why) => {
                    if e.stopped() {
                        return Err("остановлено".into());
                    }
                    e.log(crate::tf!("Момент {} пропущен. {why}", stamp(c.start)));
                    failures += 1;
                    continue;
                }
            };
            let relative = (c.event as u64).saturating_sub(c.start);
            let result =
                verify_vod_audio(c.check, &path.to_string_lossy(), relative, c.len, &e.stop)
                    .and_then(|()| {
                        if e.stopped() {
                            Err("остановлено".into())
                        } else {
                            publish(c, &path)
                        }
                    });
            let _ = std::fs::remove_file(path);
            match result {
                Ok(mut clip) => {
                    clip.id = cp.clip_id(c.event);
                    clip.rest.insert("analysis_run".into(), cp.key().into());
                    clip.neural_review = c.review.clone();
                    e.add_owned_clip(clip)?;
                    cp.saved(c.event)?;
                    cp.stage(Phase::Saving, cp.count(), target)?;
                }
                Err(why) => {
                    if e.stopped() {
                        return Err("остановлено".into());
                    }
                    e.log(crate::tf!("Момент {} не сохранился. {why}", stamp(c.start)));
                    failures += 1;
                }
            }
        }
        if cp.count() < target && failures > 0 {
            return Err(crate::tf!(
                "Сохранено {} из {target}. Разбор можно продолжить в окне записи.",
                cp.count()
            ));
        }
        Ok(cp.count())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn words(parts: &[(f64, f64, &str)]) -> Vec<crate::subs::Word> {
        parts
            .iter()
            .map(|&(t0, t1, s)| crate::subs::Word {
                t0,
                t1,
                text: s.into(),
                alignment: None,
            })
            .collect()
    }
    #[test]
    fn recording_dialogue_extends_cut_words_and_reaction_but_respects_breaks() {
        let w = words(&[
            (3., 3.7, "закончил."),
            (4., 4.9, "новая"),
            (5., 5.4, "фраза."),
            (8.2, 9.3, "Победа"),
            (9.4, 10.3, "ура!"),
            (10.5, 12., "Другой"),
        ]);
        assert_eq!(phrase_bounds(&w, 5, 9, 0, 14), (3, 11));
        assert_eq!(phrase_bounds(&w, 5, 9, 4, 10), (4, 10));
        assert_eq!(phrase_bounds(&w, 6, 8, 2, 14), (6, 8));
        assert_eq!(phrase_bounds(&[], 0, 3, 0, 5), (0, 3));
    }
    #[test]
    fn unfinished_ranking_revisits_legacy_scores_without_retrying_all_failures() {
        let mut row: Candidate = serde_json::from_value(serde_json::json!({
            "event":1, "start":0, "len":2, "why":"", "score":15, "attempted":true,
            "checked_words":true, "check":null,
            "review":{"marks":[4,3,4,4,4],"speech":false,"frames":3,"evidence":"Видно, кто победил."}
        })).unwrap();
        assert!(row.needs_review());
        let mut current = serde_json::to_value(&row).unwrap();
        current["review"]["scale"] = 10.into();
        let upgraded: Candidate = serde_json::from_value(current).unwrap();
        assert!(!upgraded.needs_review());
        row.review = None;
        assert!(!row.needs_review());
        row.attempted = false;
        assert!(row.needs_review());
    }

    #[test]
    fn recording_shortlist_ranks_real_reviews_then_fills_with_plain_candidates() {
        let parse = |marks: [u8; 5]| {
            serde_json::from_value::<Candidate>(serde_json::json!({
            "event":1,"start":0,"len":2,"why":"","score":15,"attempted":true,"checked_words":true,"check":null,
            "review":{"marks":marks,"speech":false,"frames":3,"evidence":"Участники дошли до финиша."}
        })).unwrap().review.unwrap()
        };
        let high = parse([4; 5]);
        let low = parse([2; 5]);
        assert!(order(1, Some(&high)) > order(98, Some(&low)));
        assert!(order(1, Some(&low)) > order(99, None));
        assert!(order(99, None) > order(1, None));
        assert_eq!(limit(4, true), 20);
        assert_eq!(limit(4, false), 4);
        assert_eq!(limit(u32::MAX, true), 500);
    }
}
