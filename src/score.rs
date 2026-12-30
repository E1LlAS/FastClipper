//! Оценка моментов: реакции чата, шкала, поиск лучших мест записи.
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

/// Один зритель не может в одиночку создать всплеск в окне 7–8 секунд.
#[derive(Default)]
pub struct ChatFilter {
    recent: std::collections::HashMap<String, f64>,
    last_cleanup: f64,
}

pub fn contains_link(text: &str) -> bool {
    static LINKS: OnceLock<Regex> = OnceLock::new();
    LINKS.get_or_init(|| Regex::new(
        r"(?i)(?:[a-z][a-z0-9+.-]*://|www\.|(?:[\p{L}\d_-]+\.)+(?:[a-z]{2,63}|рф|рус|онлайн|xn--[a-z0-9-]+)\b|(?:\d{1,3}\.){3}\d{1,3}(?:[:/]|$))"
    ).unwrap()).is_match(text)
}

impl ChatFilter {
    pub fn accept(&mut self, at: f64, author: &str) -> bool {
        const WINDOW: f64 = 10.;
        if at - self.last_cleanup >= 30. {
            self.recent.retain(|_, t| at - *t < WINDOW);
            self.last_cleanup = at;
        }
        // Даже при отсутствии идентификатора целая серия даёт максимум один голос.
        if let Some(last) = self.recent.get_mut(author) {
            let accepted = at - *last >= WINDOW;
            *last = at;
            return accepted;
        }
        self.recent.insert(author.to_owned(), at);
        true
    }
}

#[test]
fn ignore_links_and_limit_bursts_per_author() {
    for s in [
        "КЛИП https://clips.twitch.tv/ABC",
        "KEKW t.me/test",
        "WWW.EXAMPLE.ORG",
        "youtube.com/abc",
        "пример.рф",
        "discord.gg/test",
    ] {
        assert!(contains_link(s), "{s}");
    }
    for s in ["ахаха", "GG!", "1.25", "это... клип"] {
        assert!(!contains_link(s));
    }
    let mut filter = ChatFilter::default();
    assert!(filter.accept(299., "one"));
    for i in 300..320 {
        assert!(!filter.accept(i as f64, "one"));
    }
    assert!(filter.accept(319., "two"));
    assert!(filter.accept(329., "one"));
}

fn react_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?i)\)\)|\(\(|ах[ах]{2,}|хах|хех|хд+\b|\bлол|\bору|\bкек|жесть|\bклип|\bвау|\bбля|пизд|ахуе|\bclip|\blol|\blmao|\blul|\bkek|\bomg|\bwtf|\bpog|\bgg\b|\bez\b|\?{2,}|!{2,}|\bw+\b|\bl\b|😂|🤣|💀",
        )
        .unwrap()
    })
}

const BASE_EMOTES: &[&str] = &[
    "KEKW",
    "LUL",
    "LULW",
    "OMEGALUL",
    "Pog",
    "PogChamp",
    "PogU",
    "POGGERS",
    "monkaS",
    "monkaW",
    "Kappa",
    "WutFace",
    "NotLikeThis",
    "BibleThump",
    "Sadge",
    "PepeLaugh",
    "pepeLaugh",
    "EZ",
    "Clap",
    "catJAM",
    "ICANT",
    "KEKL",
    "xdd",
    "xdx",
    "Aware",
    "Clueless",
    "WAYTOODANK",
    "dance",
    "D:",
    "NOOOO",
    "GIGACHAD",
    "peepoClap",
    "5Head",
    "PauseChamp",
    "WICKED",
    "HUH",
    "uuh",
];

/// Сообщение-реакция: смайлик 7TV или Twitch, смех, капс, «))».
pub fn is_reaction(text: &str, emotes: &HashSet<String>) -> bool {
    if text
        .split_whitespace()
        .any(|t| emotes.contains(t) || BASE_EMOTES.contains(&t))
    {
        return true;
    }
    if react_re().is_match(text) {
        return true;
    }
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 4
        && letters.iter().filter(|c| c.is_uppercase()).count() as f64 / letters.len() as f64 > 0.7
}

pub fn grade(score: i32) -> &'static str {
    match score {
        s if s >= 75 => "Огонь",
        s if s >= 55 => "Хороший",
        s if s >= 35 => "Средний",
        _ => "Слабый",
    }
}

fn clamp(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

pub fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

/// Границы клипа с учётом контекста. audio — громкость по секундам (дБ), ev — секунда момента.
/// Начало сдвигается назад до ближайшей паузы в речи (чтобы клип начинался с начала фразы, а не с её середины),
/// конец тянется вперёд, пока реакция не стихла. Каждая граница двигается не больше чем на extra секунд.
/// Возвращает (начало, длина) в секундах. Границы ограничены длительностью записи.
pub fn context_bounds(
    audio: Option<&[f64]>,
    ev: usize,
    pre: u64,
    post: u64,
    extra: u64,
    length: usize,
    context: bool,
) -> (u64, u64) {
    let length = length.max(1) as u64;
    let ev = (ev as u64).min(length - 1);
    let s0 = ev.saturating_sub(pre);
    let e0 = ev.saturating_add(post.max(1)).min(length);
    let plain = (s0, e0.saturating_sub(s0).max(1));
    let Some(a) = audio.filter(|a| context && a.len() > 20) else {
        return plain;
    };
    let at = |t: u64| a.get(t as usize).copied().unwrap_or(-90.0);
    // «тихо» = заметно ниже обычной громкости вокруг момента
    let lo = (s0.saturating_sub(extra)) as usize;
    let hi = ((e0 + extra) as usize).min(a.len());
    if hi <= lo + 5 {
        return plain;
    }
    let quiet = median(&a[lo..hi]) - 7.0;
    // начало: самая поздняя пауза в окне [s0 - extra, s0], клип стартует сразу после неё
    let mut start = s0;
    let mut found = false;
    let mut t = s0;
    while t > s0.saturating_sub(extra) {
        if at(t) < quiet {
            start = (t + 1).min(s0);
            found = true;
            break;
        }
        t -= 1;
        if t == 0 {
            break;
        }
    }
    if !found && at(s0) >= quiet {
        // паузы раньше не нашлось: хотя бы не резать посреди громкого места, если пауза есть чуть позже
        if let Some(d) = (1..=3u64).find(|d| at(s0 + d) < quiet) {
            start = s0 + d;
        }
    }
    // конец: если на e0 ещё шумно, ждём первую тихую секунду
    let mut end = e0;
    if at(e0) >= quiet
        && let Some(d) = (1..=extra).find(|d| at(e0 + d) < quiet)
    {
        end = (e0 + d).min(a.len() as u64);
    }
    start = start.min(ev);
    let end = end.max(ev + 1).min(length);
    (start, end - start)
}

pub const AUDIO_ONLY_EXPLANATION: &str = "Вся оценка — только за звук.";

pub(crate) fn sound_only_reason(details: String) -> String {
    format!("{AUDIO_ONLY_EXPLANATION} {details}")
}

/// Узнаём точный источник баллов по новому разбору или однозначному
/// старому шаблону. Нули, округлённые для интерфейса, ничего не доказывают.
pub fn sound_only_details(why: &str) -> Option<std::borrow::Cow<'_, str>> {
    let why = why.trim();
    if let Some(details) = why.strip_prefix(AUDIO_ONLY_EXPLANATION) {
        return Some(details.trim_start().into());
    }
    let details = if let Some((voice, details)) = why
        .strip_prefix("Голосовая команда «")
        .and_then(|s| s.rsplit_once("». "))
    {
        if let Some(audio) = details.strip_prefix(AUDIO_ONLY_EXPLANATION) {
            return Some(format!("Голосовая команда «{voice}». {}", audio.trim_start()).into());
        }
        details
    } else {
        why
    };
    let awarded = |reason: &str, max: &str| {
        reason
            .split_once(" дБ: ")
            .and_then(|(_, points)| points.strip_suffix(max))
            .and_then(|points| points.parse::<u32>().ok())
            .is_some_and(|points| points > 0)
    };
    let legacy_fallback = details.starts_with("звук громче обычного на ")
        && details.ends_with(" из 100. Взята большая оценка")
        && details
            .split_once("; вместе с чатом: ")
            .is_some_and(|(sound, _)| awarded(sound, " из 85"));
    let legacy_no_chat = details
        .strip_prefix("чат недоступен; звук громче обычного на ")
        .is_some_and(|sound| awarded(sound, " из 100"));
    let saved_vod_sound = details
        .strip_prefix("за звук: ")
        .and_then(|details| details.split_once(" из 74; "))
        .and_then(|(points, details)| {
            let (seconds, over) = details.split_once(" заметных секунд в окне 7 с, перепад ")?;
            Some((
                points.parse::<u32>().ok()?,
                seconds.parse::<u32>().ok()?,
                over.strip_suffix(" дБ")?.parse::<u32>().ok()?,
            ))
        })
        .is_some_and(|(points, seconds, over)| {
            (1..=74).contains(&points) && (3..=7).contains(&seconds) && over >= 5
        });
    (legacy_fallback || legacy_no_chat || saved_vod_sound).then_some(why.into())
}

/// Оценка своего момента 0–100 и разбор по критериям.
pub fn score_moment(
    ratio: f64,
    react_share: f64,
    db_over: f64,
    has_chat: bool,
    has_audio: bool,
) -> (i32, String) {
    score_signals(ratio, react_share, db_over, has_chat, has_audio, true)
}

fn score_signals(
    ratio: f64,
    react_share: f64,
    db_over: f64,
    has_chat: bool,
    has_audio: bool,
    live_fallback: bool,
) -> (i32, String) {
    // Наличие тихой аудиодорожки не должно уменьшать оценку реакции зрителей.
    let rise = if has_chat {
        clamp((ratio.max(1e-6) / 1.5).ln() / 4f64.ln())
    } else {
        0.0
    };
    let chat = (55.0 * rise).round() as i32;
    let react = (30.0 * clamp((react_share - 0.15) / 0.55) * clamp(rise * 2.0)).round() as i32;
    let bonus = if has_audio && chat >= 15 {
        (15.0 * clamp((db_over - 4.0) / 14.0)).round() as i32
    } else {
        0
    };
    let total = chat + react + bonus;
    let independent = if live_fallback && has_audio {
        (65.0 * clamp((db_over - 4.0) / 15.0)).round() as i32
    } else {
        0
    };
    if independent > total {
        let prefix = if has_chat {
            ""
        } else {
            "чат недоступен; "
        };
        return (
            independent,
            sound_only_reason(format!(
                "{prefix}звук громче обычного на {db_over:.0} дБ: {independent} из 65"
            )),
        );
    }
    let why = if !has_chat {
        "чат недоступен".to_owned()
    } else {
        let mut why = format!(
            "чат ускорился в {ratio:.1} раза: {chat} из 55; реакции в чате {:.0}%: {react} из 30",
            react_share * 100.0
        );
        if has_audio {
            why.push_str(&format!("; совпадение со звуком: {bonus} из 15"));
        }
        why
    };
    (total, why)
}

/// Для зрительского клипа популярность — дополнительный сигнал, а не сама оценка.
pub fn score_ready_clip(
    views: u64,
    age_hours: f64,
    duration: f64,
    title: &str,
    stream_title: &str,
    levels: &[f64],
) -> (i32, String) {
    // Два часа сглаживания защищают от ложного пика у только что созданного клипа.
    let per_hour = views as f64 / (age_hours.max(0.0) + 2.0);
    let v = (25.0 * clamp((1.0 + views as f64 / 10.0).log10() / 3.3)).round() as i32;
    let vel = (10.0 * clamp((1.0 + per_hour).log10() / 3.0)).round() as i32;
    let dur = if (8.0..=60.0).contains(&duration) {
        10
    } else if (5.0..=90.0).contains(&duration) {
        6
    } else {
        2
    };
    let (dyn_db, sustained, run) = viewer_audio_evidence(levels);
    let dynm = (30.0 * clamp((dyn_db - 3.0) / 12.0)).round() as i32;
    let title = title.trim().to_lowercase();
    let ttl = if title.chars().filter(|c| c.is_alphanumeric()).count() >= 3
        && title != stream_title.trim().to_lowercase()
    {
        5
    } else {
        0
    };
    let parts = [
        format!("просмотры {views}: {v} из 25"),
        format!("набирает около {per_hour:.1} в час с поправкой на возраст: {vel} из 10"),
        format!("длина {duration:.0} с: {dur} из 10"),
        format!("перепад громкости {dyn_db:.0} дБ: {dynm} из 30"),
        format!("устойчивый подъём звука ({run} с): {sustained} из 20"),
        format!("своё название: {ttl} из 5"),
    ];
    (v + vel + dur + dynm + sustained + ttl, parts.join("; "))
}

/// Чего клипу не хватило: критерии из разбора оценки, набравшие меньше половины своих баллов.
/// Для клипов с эфира разбора по баллам нет, тогда список пустой.
pub fn weak_points(why: &str) -> Vec<&'static str> {
    let mut out = vec![];
    for part in why.split("; ") {
        let Some((label, pts)) = part.rsplit_once(": ") else {
            continue;
        };
        let Some((got, max)) = pts.split_once(" из ") else {
            continue;
        };
        let (Ok(got), Ok(max)) = (got.trim().parse::<f64>(), max.trim().parse::<f64>()) else {
            continue;
        };
        if max <= 0.0 || got / max >= 0.5 {
            continue;
        }
        out.push(match label {
            l if l.starts_with("просмотры") => "мало просмотров",
            l if l.starts_with("набирает") => "просмотры растут медленно",
            l if l.starts_with("длина") => "длина за пределами 8–60 секунд",
            l if l.starts_with("перепад громкости") => "небольшой перепад громкости",
            l if l.starts_with("устойчивый подъём звука") => {
                "нет длительного подъёма звука"
            }
            l if l.starts_with("своё название") => "нет отдельного развёрнутого названия",
            _ => continue,
        });
    }
    out
}

/// За один щелчок баллов нет. Первые две слышимые секунды дают
/// перепад относительно фона; дополнительные секунды усиливают оценку
/// только в той же непрерывной серии. Пропуски не склеиваются.
fn viewer_audio_evidence(levels: &[f64]) -> (f64, i32, usize) {
    let audible: Vec<f64> = levels
        .iter()
        .copied()
        .filter(|x| x.is_finite() && *x > -80.0)
        .collect();
    if audible.len() < 3 {
        return (0.0, 0, 0);
    }
    let base = median(&audible).max(-55.0);
    let (mut pair_rise, mut sustained, mut run) = (0.0_f64, 0, 0);
    for start in 0..levels.len() {
        let mut low = f64::INFINITY;
        for (i, &db) in levels[start..].iter().take(6).enumerate() {
            if !db.is_finite() || db < -45.0 {
                break;
            }
            low = low.min(db);
            let rise = low - base;
            if i == 1 {
                pair_rise = pair_rise.max(rise);
            }
            if i >= 2 {
                let pts = (5.0 * (i - 1) as f64 * clamp((rise - 5.0) / 10.0)).round() as i32;
                if pts > sustained {
                    sustained = pts;
                    run = i + 1;
                }
            }
        }
    }
    (pair_rise, sustained, run)
}

pub fn ratio_threshold(sens: u32) -> f64 {
    [4.0, 3.3, 2.8, 2.3, 1.9][(sens.clamp(1, 5) - 1) as usize]
}

pub fn audio_threshold(sens: u32) -> f64 {
    [16.0, 14.0, 12.0, 10.0, 8.0][(sens.clamp(1, 5) - 1) as usize]
}

/// Громкость отдельной секунды относительно соседнего звучащего фона.
pub(crate) fn loud_over(audio: &[f64], length: usize) -> Vec<f64> {
    let len = audio.len().min(length);
    let mut over = vec![0.0; length];
    let audible = |level: f64| level.is_finite() && level > -80.0;
    for start in (0..len).step_by(12) {
        let end = (start + 12).min(len);
        let nearby: Vec<f64> = audio[start.saturating_sub(30)..(end + 30).min(len)]
            .iter()
            .copied()
            .filter(|&level| audible(level))
            .collect();
        let base = if nearby.len() >= 4 {
            median(&nearby).max(-55.0)
        } else {
            -55.0
        };

        for t in start..end {
            let peak = audio[t];
            if !audible(peak) || peak - base <= 0.0 {
                continue;
            }
            // Длительный шум одной громкости не даёт ряд одинаковых «пиков».
            let near_peak = |&&level: &&f64| level.is_finite() && level >= peak - 4.0;
            let before = audio[..t].iter().rev().take(7).take_while(near_peak).count();
            let after = audio[t + 1..len].iter().take(7).take_while(near_peak).count();
            if before + after < 7 {
                over[t] = peak - base;
            }
        }
    }
    over
}

/// При равных соседних отсчётах берём начало пика, если до него был подъём.
fn is_peak(signal: &[f64], t: usize) -> bool {
    let current = signal[t];
    current > 0.0
        && (t == 0 || current > signal[t - 1])
        && (t + 1 == signal.len() || current >= signal[t + 1])
}

/// Only acoustic VOD picks need confirmation in the actual cut. A legitimate
/// visual moment selected by viewers may have no audio at all.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VodAudioCheck {
    support_floor: f64,
    peak_floor: f64,
}

impl VodAudioCheck {
    /// Measure at the predicted event, not at an unrelated loud point in a long cut.
    pub fn matches(self, levels: &[f64]) -> bool {
        let audible = |&v: &&f64| v.is_finite() && *v >= self.support_floor;
        levels.iter().filter(audible).count() >= 3
            && levels.iter().any(|&v| v.is_finite() && v >= self.peak_floor)
    }
}

/// A peak is only a locator. Score its surrounding audible *seconds*, not the
/// difference between one RMS bin and a nearly silent floor. Three separate
/// elevated seconds in a seven-second neighbourhood are the minimum support.
/// Uncorroborated sound is never enough for the "Огонь" grade.
fn vod_sound(samples: &[f64], second: usize, over: f64) -> Option<(i32, String, VodAudioCheck)> {
    let peak = *samples.get(second)?;
    if !peak.is_finite() || peak < -45.0 || over < 5.0 {
        return None;
    }
    let base = peak - over;
    let floor = (base + 4.0).max(-50.0);
    let lo = second.saturating_sub(3);
    let hi = (second + 4).min(samples.len());
    let mut support = [0.0; 7];
    let mut n = 0;
    for &v in &samples[lo..hi] {
        if v.is_finite() && v >= floor {
            support[n] = v;
            n += 1;
        }
    }
    if n < 3 {
        return None;
    }
    support[..n].sort_by(|a, b| b.total_cmp(a));
    // The third-loudest second resists individual impulses. Contrast has
    // diminishing returns, rather than abruptly saturating at +17 dB.
    let representative = support[2];
    let contrast = 0.4 * over + 0.6 * (representative - base);
    let strength = (contrast - 4.0).max(0.0);
    let points = (16.0
        + 30.0 * strength / (strength + 10.0)
        + 9.0 * (n - 3) as f64 / 4.0
        + 10.0 * clamp((representative + 50.0) / 25.0))
    .round() as i32;
    let explain = sound_only_reason(format!(
        "за звук: {points} из 65; {n} заметных секунд в окне 7 с, перепад {over:.0} дБ"
    ));
    // Tolerate codec changes and one-second RMS bin alignment in the output.
    Some((
        points,
        explain,
        VodAudioCheck {
            // The supporting seconds must still exceed the source background.
            // Otherwise one chirp on steady room tone passes as the whole phrase.
            support_floor: (floor - 1.5).max(representative - 6.0),
            peak_floor: (peak - 8.0).max(-52.0),
        },
    ))
}

struct Candidate {
    score: i32,
    second: usize,
    strength: f64,
    why: String,
    audio_check: Option<VodAudioCheck>,
}

fn select_moments(
    mut candidates: Vec<Candidate>,
    audio: Option<&[f64]>,
    length: usize,
    top_n: usize,
    (pre, post, context): (u64, u64, bool),
) -> Vec<Candidate> {
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.strength.total_cmp(&a.strength))
            .then_with(|| a.second.cmp(&b.second))
    });
    let mut picked = Vec::new();
    let mut windows = Vec::new();
    for candidate in candidates {
        let (start, len) = context_bounds(audio, candidate.second, pre, post, 8, length, context);
        let end = start + len;
        if windows
            .iter()
            .any(|&(other_start, other_end)| start < other_end && other_start < end)
        {
            continue;
        }
        windows.push((start, end));
        picked.push(candidate);
        if picked.len() == top_n {
            break;
        }
    }
    picked
}

fn counts_prefix(counts: &[u32], length: usize) -> Vec<f64> {
    let mut prefix = Vec::with_capacity(length + 1);
    prefix.push(0.0);
    for t in 0..length {
        prefix.push(prefix[t] + counts.get(t).copied().unwrap_or_default() as f64);
    }
    prefix
}

fn count_signals(counts: &[u32], length: usize) -> Vec<f64> {
    (0..length)
        .map(|t| counts.get(t).copied().unwrap_or_default() as f64)
        .collect()
}

/// Одна политика отбора для поиска по записи, обычному видео и тестовым сигналам.
/// Лимит относится к текущему проходу. Сначала нейросеть может получать
/// больше кандидатов, чем в итоге попадут в библиотеку.
#[derive(Clone, Copy)]
pub(crate) struct SelectionPolicy {
    sensitivity: u32,
    minimum: i32,
    limit: usize,
    margins: (u64, u64, bool),
}

impl SelectionPolicy {
    pub(crate) fn new(sensitivity: u32, minimum: i32, limit: usize, margins: (u64, u64, bool)) -> Self {
        Self {
            sensitivity,
            minimum,
            limit,
            margins,
        }
    }

    pub(crate) fn from_config(cfg: &crate::store::Config, limit: usize) -> Self {
        Self::new(
            cfg.sensitivity,
            cfg.min_score as i32,
            limit,
            (cfg.pre as u64, cfg.post as u64, cfg.context),
        )
    }
}

/// Движение на экране не доказывает, что зритель написал сообщение.
pub(crate) enum Chat<'a> {
    Messages {
        counts: Option<&'a [u32]>,
        reactions: Option<&'a [u32]>,
    },
    Screen(Option<&'a [u32]>),
}

pub(crate) type ScoredMoment = (i32, usize, String);
pub(crate) type RecordingMoment = (i32, usize, String, Option<VodAudioCheck>);

/// Ищет моменты по громкости и темпу монтажа. Возвращает [(оценка, секунда, разбор)].
pub(crate) fn find_movie_moments(
    length: usize,
    cuts: &[u32],
    audio: &[f64],
    selection: SelectionPolicy,
) -> Vec<ScoredMoment> {
    movie_rank(length, cuts, audio, selection, None)
}

use crate::moments::{Weights, track::Track};

fn extra_peaks(candidates: &mut Vec<Candidate>, track: &Track, w: &Weights, min_score: i32) {
    for (second, p) in track.points.iter().enumerate() {
        if p.events.vocal() < 22
            && !p.events.isolated_laugh()
            && p.events.applause < 35
            && p.marks == 0
            && p.clips == 0
            && !p.command
        {
            continue;
        }
        let mut signal = track.recorded(second);
        let mut score = signal.rate(w);
        // An explosion in the surrounding window must not veto an isolated
        // laugh. Credit only its own level (capped below the volume trigger),
        // never the density, speech or loudness from neighbouring seconds.
        let laugh = p.events.isolated_laugh();
        if w.neural && w.vocal > 0 && (p.events.clear_reaction() || laugh) {
            let single = crate::moments::Signals {
                db: if laugh { f64::from(p.db).clamp(0., 16.) } else { 0. },
                events: p.events,
                repeats: p.repeats,
                ..Default::default()
            };
            let own = single.rate(w);
            if own > score {
                signal = single;
                score = own;
            }
        }
        if score >= min_score.max(1) {
            candidates.push(Candidate {
                score,
                second,
                strength: p.events.vocal() as f64 + p.marks as f64,
                why: signal.rated(w).1,
                audio_check: None,
            });
        }
    }
}

pub(crate) fn movie_rank(
    length: usize,
    cuts: &[u32],
    audio: &[f64],
    selection: SelectionPolicy,
    activity: Option<(&Track, &Weights)>,
) -> Vec<ScoredMoment> {
    let SelectionPolicy {
        sensitivity: sens,
        minimum: min_score,
        limit: top_n,
        margins,
    } = selection;
    if length < 4 || top_n == 0 {
        return Vec::new();
    }
    let audio_signal = loud_over(audio, length);
    let cut_signal = count_signals(cuts, length);
    let has_audio = audio.iter().take(length).any(|&db| db.is_finite() && db > -55.0);
    let has_cuts = cut_signal.iter().any(|&count| count > 0.0);
    let cut_counts = counts_prefix(cuts, length);
    let usual_rate = median(&cut_signal).max(0.3);
    let sensitivity = (sens.clamp(1, 5) - 1) as usize;
    let audio_threshold = [9.0, 7.5, 6.0, 5.0, 4.0][sensitivity];
    let cut_threshold = [2.5, 2.1, 1.8, 1.6, 1.4][sensitivity];
    let mut candidates = Vec::new();

    for t in 0..length {
        let lo = t.saturating_sub(4);
        let hi = (t + 5).min(length);
        let db = audio_signal[t];
        let pace = (cut_counts[hi] - cut_counts[lo]) / ((hi - lo) as f64 * usual_rate);
        let audio_hit = db >= audio_threshold && is_peak(&audio_signal, t);
        let cut_hit = pace >= cut_threshold && is_peak(&cut_signal, t);
        if !audio_hit && !cut_hit {
            continue;
        }

        let audio_points = 60.0 * clamp((db - 2.0) / 8.0);
        let cut_points = 40.0 * clamp((pace - 1.0) / 1.5);
        let bonus = if audio_points >= 15.0 && cut_points >= 10.0 {
            20.0
        } else {
            0.0
        };
        let points = match (has_audio, has_cuts) {
            (true, false) => audio_points,
            (false, true) => cut_points * (100.0 / 40.0),
            _ => audio_points + cut_points + bonus,
        };
        let mut score = (points.round() as i32).clamp(0, 100);
        let mut detail = String::new();
        if let Some((track, w)) = activity {
            let evidence = track.recorded(t);
            if has_audio {
                let (sound, observed) = evidence.rated(w);
                let edits = (cut_points + bonus.min(sound as f64 / 2.0)).round() as i32;
                let extra = if cut_hit && sound > 20 { 10 } else { 0 };
                score = sound.max(edits).saturating_add(extra).min(100);
                detail = crate::tf!(
                    "Монтаж {edits}, другие сигналы {sound}. Взята большая оценка · {}",
                    sound.max(edits)
                );
                if extra > 0 {
                    detail.push_str(&crate::tf!(" + {extra} за совпадение с частыми склейками"));
                }
                if sound.max(edits) + extra > 100 {
                    detail.push_str(crate::t(" · максимум 100"));
                }
                detail.push_str(&crate::tf!("; частота склеек ×{pace:.1}; {observed}"));
            }
        }
        if score >= min_score {
            let why = if !detail.is_empty() {
                detail
            } else if !has_audio && has_cuts {
                crate::tf!("Частота склеек ×{pace:.1} · {score} из 100. Учитывался только монтаж.")
            } else {
                format!(
                    "звук громче обычного на {db:.0} дБ: {audio_points:.0} из 60; склейки чаще обычного в {pace:.1} раза: {cut_points:.0} из 40; звук и монтаж совпали: {bonus:.0} из 20"
                )
            };
            candidates.push(Candidate {
                score,
                second: t,
                strength: db + pace,
                why,
                audio_check: None,
            });
        }
    }

    if let Some((track, w)) = activity {
        extra_peaks(&mut candidates, track, w, min_score);
    }
    let mut picked = select_moments(candidates, Some(audio), length, top_n, margins);
    picked.sort_by_key(|pick| pick.second);
    picked.into_iter().map(|p| (p.score, p.second, p.why)).collect()
}

pub(crate) fn chat_signal(counts: &[u32], reacts: &[u32], length: usize) -> (Vec<f64>, Vec<f64>) {
    let messages = counts_prefix(counts, length);
    let reactions = counts_prefix(reacts, length);
    let typical = median(&count_signals(counts, length));
    // В коротком ролике в окно фона может попасть второй сильный всплеск.
    // Ограничиваем вклад одиночной секунды только при оценке фона.
    let cap = (typical * 3.0).ceil().max(3.0) as u32;
    let background = counts_prefix(
        &counts
            .iter()
            .take(length)
            .map(|&v| v.min(cap))
            .collect::<Vec<_>>(),
        length,
    );
    let mut ratio = vec![0.0; length];
    let mut share = vec![0.0; length];
    for t in 0..length {
        let lo = t.saturating_sub(3);
        let hi = (t + 4).min(length);
        let cur = messages[hi] - messages[lo];
        let reactions_here = reactions[hi] - reactions[lo];
        if cur < 5.0 && (cur < 3.0 || reactions_here < 2.0) {
            continue;
        }
        let base_lo = lo.saturating_sub(90);
        let base_hi = (hi + 90).min(length);
        let other_count = background[lo] - background[base_lo] + background[base_hi] - background[hi];
        let other_len = lo - base_lo + base_hi - hi;
        let rate = if other_len == 0 {
            typical
        } else {
            other_count / other_len as f64
        };
        let usual = (rate.max(typical * 0.5) * (hi - lo) as f64).max(if cur < 5.0 { 1.0 } else { 1.5 });
        ratio[t] = cur / usual;
        share[t] = clamp(reactions_here / cur);
    }
    (ratio, share)
}

#[cfg(test)]
fn find_moments(
    length: usize,
    counts: Option<&[u32]>,
    reactions: Option<&[u32]>,
    audio: Option<&[f64]>,
    selection: SelectionPolicy,
) -> Vec<ScoredMoment> {
    find_vod_moments(length, counts, reactions, audio, selection)
        .into_iter()
        .map(|(score, sec, why, _)| (score, sec, why))
        .collect()
}

#[cfg(test)]
fn find_vod_moments(
    length: usize,
    counts: Option<&[u32]>,
    reactions: Option<&[u32]>,
    audio: Option<&[f64]>,
    selection: SelectionPolicy,
) -> Vec<RecordingMoment> {
    rank_recording(
        length,
        Chat::Messages { counts, reactions },
        audio,
        selection,
        None,
    )
}

#[cfg(test)]
fn find_youtube_moments(
    length: usize,
    counts: Option<&[u32]>,
    audio: Option<&[f64]>,
    selection: SelectionPolicy,
) -> Vec<ScoredMoment> {
    rank_recording(length, Chat::Screen(counts), audio, selection, None)
        .into_iter()
        .map(|(score, sec, why, _)| (score, sec, why))
        .collect()
}

pub(crate) fn rank_recording(
    length: usize,
    chat: Chat<'_>,
    audio: Option<&[f64]>,
    selection: SelectionPolicy,
    activity: Option<(&Track, &Weights)>,
) -> Vec<RecordingMoment> {
    let SelectionPolicy {
        sensitivity: sens,
        minimum: min_score,
        limit: top_n,
        margins,
    } = selection;
    let (chat_counts, chat_reacts, has_message_history) = match chat {
        Chat::Messages { counts, reactions } => (counts, reactions, true),
        Chat::Screen(counts) => (counts, None, false),
    };
    if top_n == 0 || length < 4 {
        return Vec::new();
    }

    let counts = chat_counts.unwrap_or_default();
    let samples = audio.unwrap_or_default();
    let has_chat = counts.iter().take(length).any(|&count| count > 0);
    let has_audio = samples
        .iter()
        .take(length)
        .any(|&db| db.is_finite() && db > -55.0);
    if !has_chat && !has_audio && activity.is_none() {
        return Vec::new();
    }
    let counts = count_signals(counts, length);
    let (ratio, share) = if let Some(counts) = chat_counts.filter(|_| has_chat) {
        chat_signal(counts, chat_reacts.unwrap_or_default(), length)
    } else {
        (vec![0.0; length], vec![0.0; length])
    };
    let over = loud_over(samples, length);
    let rthr = ratio_threshold(sens);
    let athr = if !has_message_history && has_chat {
        audio_threshold(sens)
    } else {
        [9.0, 8.0, 7.0, 6.0, 5.0][(sens.clamp(1, 5) - 1) as usize]
    };
    let mut candidates = Vec::new();

    for t in 0..length {
        let chat_hit = ratio[t] >= rthr && is_peak(&counts, t);
        let audio_hit = over[t] >= athr && is_peak(&over, t);
        if !chat_hit && !audio_hit {
            continue;
        }
        let nearby = t.saturating_sub(5)..=(t + 5).min(length - 1);
        let event = if chat_hit && !audio_hit {
            nearby
                .clone()
                .filter(|&i| over[i] >= athr && is_peak(&over, i))
                .max_by(|&a, &b| {
                    let prominence = |i: usize| over[i] - i.abs_diff(t) as f64 * 0.4;
                    prominence(a).total_cmp(&prominence(b))
                })
                .unwrap_or(t)
        } else {
            t
        };
        let db = over[event];
        let (score, why, audio_check, chat_strength) = if has_message_history {
            let chat_peak = (event.saturating_sub(5)..=(event + 5).min(length - 1))
                .filter(|&i| ratio[i] >= rthr && is_peak(&counts, i))
                .max_by(|&a, &b| {
                    ratio[a]
                        .total_cmp(&ratio[b])
                        .then_with(|| counts[a].total_cmp(&counts[b]))
                });
            let mixed = chat_peak.map(|p| score_signals(ratio[p], share[p], db, true, has_audio, false));
            let acoustic = vod_sound(samples, event, db);
            let (score, why, check) = match (mixed, acoustic) {
                (Some((mixed, why)), Some((solo, _, _))) if mixed >= solo => (mixed, why, None),
                (_, Some((solo, why, check))) => (solo, why, Some(check)),
                (Some((mixed, why)), None) => (mixed, why, None),
                (None, None) => continue,
            };
            (score, why, check, chat_peak.map_or(0.0, |i| ratio[i]))
        } else {
            let p = nearby
                .filter(|&i| is_peak(&counts, i))
                .max_by(|&a, &b| {
                    ratio[a]
                        .total_cmp(&ratio[b])
                        .then_with(|| counts[a].total_cmp(&counts[b]))
                })
                .unwrap_or(t);
            let (mixed, why) = score_signals(ratio[p], share[p], db, has_chat, has_audio, false);
            match vod_sound(samples, event, db) {
                Some((solo, reason, _)) if solo > mixed => (solo, reason, None, ratio[p]),
                _ if ratio[p] >= rthr => (mixed, why, None, ratio[p]),
                _ => continue,
            }
        };
        let (score, why) = if let Some((track, w)) = activity {
            let evidence = track.recorded(event);
            if !has_message_history
                && chat_strength >= rthr
                && audio_check.is_none()
                && sound_only_details(&why).is_none()
            {
                // A region of moving pixels carries no viewer identities.
                let visual = (score as f64 * w.chat as f64 / 100.).round().min(85.) as i32;
                let (audio, observed) = evidence.rated(w);
                (
                    visual.max(audio),
                    crate::tf!(
                        "Движение в области чата ×{chat_strength:.1} · {visual}, другие сигналы {audio}. Взята большая оценка; {observed}"
                    ),
                )
            } else {
                let (rating, reason) = evidence.rated(w);
                let only_sound = evidence.users == 0
                    && evidence.events.labels().is_empty()
                    && evidence.marks == 0
                    && evidence.clips == 0
                    && !evidence.command;
                (
                    rating,
                    if only_sound {
                        sound_only_reason(reason)
                    } else {
                        reason
                    },
                )
            }
        } else {
            (score, why)
        };
        if score >= min_score {
            candidates.push(Candidate {
                score,
                second: event,
                strength: db + chat_strength + counts[t] / 100.0,
                why,
                audio_check,
            });
        }
    }
    if let Some((track, w)) = activity {
        extra_peaks(&mut candidates, track, w, min_score);
    }
    select_moments(candidates, audio, length, top_n, margins)
        .into_iter()
        .map(|p| (p.score, p.second, p.why, p.audio_check))
        .collect()
}

#[cfg(test)]
mod moment_tests;
