//! Оценка моментов: реакции чата, шкала, поиск лучших мест записи.
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

/// Один зритель не может в одиночку создать всплеск в окне 7–8 секунд.
#[derive(Default)]
pub struct ChatFilter {
    recent: std::collections::HashMap<String,f64>,
    last_cleanup: f64,
}

pub fn contains_link(text:&str)->bool {
    static LINKS: OnceLock<Regex> = OnceLock::new();
    LINKS.get_or_init(|| Regex::new(
        r"(?i)(?:[a-z][a-z0-9+.-]*://|www\.|(?:[\p{L}\d_-]+\.)+(?:[a-z]{2,63}|рф|рус|онлайн|xn--[a-z0-9-]+)\b|(?:\d{1,3}\.){3}\d{1,3}(?:[:/]|$))"
    ).unwrap()).is_match(text)
}

impl ChatFilter {
    pub fn accept(&mut self, at:f64, author:&str)->bool {
        const WINDOW:f64=10.;
        if at-self.last_cleanup>=30. {
            self.recent.retain(|_,t|at-*t<WINDOW);
            self.last_cleanup=at;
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
    for s in ["КЛИП https://clips.twitch.tv/ABC","KEKW t.me/test","WWW.EXAMPLE.ORG","youtube.com/abc","пример.рф","discord.gg/test"] {
        assert!(contains_link(s),"{s}");
    }
    for s in ["ахаха", "GG!", "1.25", "это... клип"] { assert!(!contains_link(s)); }
    let mut filter=ChatFilter::default();
    assert!(filter.accept(299.,"one"));
    for i in 300..320 { assert!(!filter.accept(i as f64,"one")); }
    assert!(filter.accept(319.,"two"));
    assert!(filter.accept(329.,"one"));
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
    "KEKW", "LUL", "LULW", "OMEGALUL", "Pog", "PogChamp", "PogU", "POGGERS", "monkaS", "monkaW", "Kappa", "WutFace", "NotLikeThis",
    "BibleThump", "Sadge", "PepeLaugh", "pepeLaugh", "EZ", "Clap", "catJAM", "ICANT", "KEKL", "xdd", "xdx", "Aware", "Clueless",
    "WAYTOODANK", "dance", "D:", "NOOOO", "GIGACHAD", "peepoClap", "5Head", "PauseChamp", "WICKED", "HUH", "uuh",
];

/// Сообщение-реакция: смайлик 7TV или Twitch, смех, капс, «))».
pub fn is_reaction(text: &str, emotes: &HashSet<String>) -> bool {
    if text.split_whitespace().any(|t| emotes.contains(t) || BASE_EMOTES.contains(&t)) {
        return true;
    }
    if react_re().is_match(text) {
        return true;
    }
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 4 && letters.iter().filter(|c| c.is_uppercase()).count() as f64 / letters.len() as f64 > 0.7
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
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

/// Границы клипа с учётом контекста. audio — громкость по секундам (дБ), ev — секунда момента.
/// Начало сдвигается назад до ближайшей паузы в речи (чтобы клип начинался с начала фразы, а не с её середины),
/// конец тянется вперёд, пока реакция не стихла. Каждая граница двигается не больше чем на extra секунд.
/// Возвращает (начало, длина) в секундах. Границы ограничены длительностью записи.
pub fn context_bounds(audio: Option<&[f64]>, ev: usize, pre: u64, post: u64, extra: u64, length: usize, context: bool) -> (u64, u64) {
    let length = length.max(1) as u64;
    let ev = (ev as u64).min(length - 1);
    let s0 = ev.saturating_sub(pre);
    let e0 = ev.saturating_add(post.max(1)).min(length);
    let plain = (s0, e0.saturating_sub(s0).max(1));
    let Some(a) = audio.filter(|a| context && a.len() > 20) else { return plain };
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
    if at(e0) >= quiet {
        if let Some(d) = (1..=extra).find(|d| at(e0 + d) < quiet) {
            end = (e0 + d).min(a.len() as u64);
        }
    }
    start = start.min(ev);
    let end = end.max(ev + 1).min(length);
    (start, end - start)
}

/// Оценка своего момента 0–100 и разбор по критериям.
pub fn score_moment(ratio: f64, react_share: f64, db_over: f64, has_chat: bool, has_audio: bool) -> (i32, String) {
    let chat = if has_chat { 40.0 * clamp((ratio.max(1e-6) / 1.5).ln() / 4f64.ln()) } else { 0.0 };
    let react = if has_chat { 20.0 * clamp((react_share - 0.15) / 0.55) } else { 0.0 };
    // без чата звук — единственный признак: шкала мягче, в готовых роликах громкость уже выровнена
    let audio = if !has_audio {
        0.0
    } else if has_chat {
        25.0 * clamp((db_over - 4.0) / 14.0)
    } else {
        25.0 * clamp((db_over - 3.0) / 9.0)
    };
    let bonus = if chat >= 15.0 && audio >= 10.0 { 15.0 } else { 0.0 };
    let total = if has_chat && has_audio {
        chat + react + audio + bonus
    } else if has_chat {
        (chat + react) / 60.0 * 85.0
    } else {
        audio / 25.0 * 100.0
    };
    // Даже единственное сообщение в записи включает смешанную шкалу.
    // Оцениваем всплеск и отдельно, без двойного начисления за один звук.
    let independent = 85.0 * clamp((db_over - 4.0) / 13.0);
    if has_chat && has_audio && independent > total {
        let points = independent.round() as i32;
        return (points, format!("звук громче обычного на {db_over:.0} дБ: {points} из 85; вместе с чатом: {total:.0} из 100. Взята большая оценка"));
    }
    let mut parts = vec![];
    if has_chat {
        parts.push(format!("чат ускорился в {ratio:.1} раза: {chat:.0} из 40"));
        parts.push(format!("реакции в чате {:.0}%: {react:.0} из 20", react_share * 100.0));
    } else {
        parts.push("чат недоступен".into());
    }
    if has_audio {
        let (points, max) = if has_chat { (audio, 25) } else { (total, 100) };
        parts.push(format!("звук громче обычного на {:.0} дБ: {points:.0} из {max}", db_over.max(0.0)));
    }
    if has_chat && has_audio {
        parts.push(format!("чат и звук совпали: {bonus:.0} из 15"));
    }
    ((clamp(total / 100.0) * 100.0).round() as i32, parts.join("; "))
}

/// Оценка готового клипа зрителей 0–100 и разбор по критериям.
pub fn score_ready_clip(views: u64, age_hours: f64, duration: f64, title: &str, stream_title: &str, dyn_db: f64) -> (i32, String) {
    let v = 40.0 * clamp(((views.max(1) as f64).log10() - 1.0) / 4.0);
    let per_hour = views as f64 / age_hours.max(1.0);
    let vel = 15.0 * clamp(per_hour.max(1.0).log10() / 3.0);
    let dur = if (12.0..=45.0).contains(&duration) {
        15.0
    } else if (8.0..12.0).contains(&duration) || (45.0 < duration && duration <= 60.0) {
        10.0
    } else if duration < 8.0 {
        4.0
    } else {
        6.0
    };
    let dynm = 20.0 * clamp((dyn_db - 3.0) / 12.0);
    let custom = !title.trim().is_empty() && title.trim().to_lowercase() != stream_title.trim().to_lowercase();
    let ttl = if custom { 10.0 } else { 0.0 };
    let total = v + vel + dur + dynm + ttl;
    let parts = [
        format!("просмотры {views}: {v:.0} из 40"),
        format!("набирает {per_hour:.0} в час: {vel:.0} из 15"),
        format!("длина {duration:.0} с: {dur:.0} из 15"),
        format!("перепад громкости {:.0} дБ: {dynm:.0} из 20", dyn_db.max(0.0)),
        format!("своё название: {ttl:.0} из 10"),
    ];
    (total.round() as i32, parts.join("; "))
}

/// Чего клипу не хватило: критерии из разбора оценки, набравшие меньше половины своих баллов.
/// Для клипов с эфира разбора по баллам нет, тогда список пустой.
pub fn weak_points(why: &str) -> Vec<&'static str> {
    let mut out = vec![];
    for part in why.split("; ") {
        let Some((label, pts)) = part.rsplit_once(": ") else { continue };
        let Some((got, max)) = pts.split_once(" из ") else { continue };
        let (Ok(got), Ok(max)) = (got.trim().parse::<f64>(), max.trim().parse::<f64>()) else { continue };
        if max <= 0.0 || got / max >= 0.5 {
            continue;
        }
        out.push(match label {
            l if l.starts_with("просмотры") => "мало просмотров",
            l if l.starts_with("набирает") => "просмотры растут медленно",
            l if l.starts_with("длина") => "неудобная длина (лучше 12–45 секунд)",
            l if l.starts_with("перепад громкости") => "ровный звук, нет яркой реакции",
            l if l.starts_with("своё название") => "название как у стрима",
            _ => continue,
        });
    }
    out
}

/// Перепад громкости в клипе: громкие секунды против обычных.
pub fn dynamics(lv: &[f64]) -> f64 {
    let mut s: Vec<f64> = lv.iter().copied().filter(|x| *x > -80.0).collect();
    if s.len() < 3 {
        return 0.0;
    }
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let hi = if s.len() > 20 { s[(s.len() as f64 * 0.95) as usize - 1] } else { s[s.len() - 1] };
    hi - median(&s)
}

pub fn ratio_threshold(sens: u32) -> f64 {
    [4.0, 3.3, 2.8, 2.3, 1.9][(sens.clamp(1, 5) - 1) as usize]
}

pub fn audio_threshold(sens: u32) -> f64 {
    [16.0, 14.0, 12.0, 10.0, 8.0][(sens.clamp(1, 5) - 1) as usize]
}

/// Громкость отдельной секунды относительно соседнего звучащего фона.
fn loud_over(audio: &[f64], length: usize) -> Vec<f64> {
    let len = audio.len().min(length);
    let mut over = vec![0.0; length];
    let audible = |level: f64| level.is_finite() && level > -80.0;
    for start in (0..len).step_by(12) {
        let end = (start + 12).min(len);
        let nearby: Vec<f64> = audio[start.saturating_sub(30)..(end + 30).min(len)]
            .iter().copied().filter(|&level| audible(level)).collect();
        let base = if nearby.len() >= 4 { median(&nearby).max(-55.0) } else { -55.0 };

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
    current > 0.0 && (t == 0 || current > signal[t - 1])
        && (t + 1 == signal.len() || current >= signal[t + 1])
}

struct Candidate {
    score: i32,
    second: usize,
    strength: f64,
    why: String,
}

fn select_moments(
    mut candidates: Vec<Candidate>,
    audio: Option<&[f64]>,
    length: usize,
    top_n: usize,
    (pre, post, context): (u64, u64, bool),
) -> Vec<(i32, usize, String)> {
    candidates.sort_by(|a, b| {
        b.score.cmp(&a.score)
            .then_with(|| b.strength.total_cmp(&a.strength))
            .then_with(|| a.second.cmp(&b.second))
    });
    let mut picked = Vec::new();
    let mut windows = Vec::new();
    for candidate in candidates {
        let (start, len) = context_bounds(audio, candidate.second, pre, post, 8, length, context);
        let end = start + len;
        if windows.iter().any(|&(other_start, other_end)| start < other_end && other_start < end) {
            continue;
        }
        windows.push((start, end));
        picked.push((candidate.score, candidate.second, candidate.why));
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
    (0..length).map(|t| counts.get(t).copied().unwrap_or_default() as f64).collect()
}

/// Ищет моменты по громкости и темпу монтажа. Возвращает [(оценка, секунда, разбор)].
pub fn find_movie_moments(
    length: usize,
    cuts: &[u32],
    audio: &[f64],
    sens: u32,
    min_score: i32,
    top_n: usize,
    margins: (u64, u64, bool),
) -> Vec<(i32, usize, String)> {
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
        let bonus = if audio_points >= 15.0 && cut_points >= 10.0 { 20.0 } else { 0.0 };
        let points = match (has_audio, has_cuts) {
            (true, false) => audio_points * (100.0 / 60.0),
            (false, true) => cut_points * (100.0 / 40.0),
            _ => audio_points + cut_points + bonus,
        };
        let score = (points.round() as i32).clamp(0, 100);
        if score >= min_score {
            let why = format!(
                "звук громче обычного на {db:.0} дБ: {audio_points:.0} из 60; склейки чаще обычного в {pace:.1} раза: {cut_points:.0} из 40; звук и монтаж совпали: {bonus:.0} из 20"
            );
            candidates.push(Candidate { score, second: t, strength: db + pace, why });
        }
    }

    let mut picked = select_moments(candidates, Some(audio), length, top_n, margins);
    picked.sort_by_key(|pick| pick.1);
    picked
}

fn chat_signal(counts: &[u32], reacts: &[u32], length: usize) -> (Vec<f64>, Vec<f64>) {
    let messages = counts_prefix(counts, length);
    let reactions = counts_prefix(reacts, length);
    let typical = median(&count_signals(counts, length));
    // В коротком ролике в окно фона может попасть второй сильный всплеск.
    // Ограничиваем вклад одиночной секунды только при оценке фона.
    let cap = (typical * 3.0).ceil().max(3.0) as u32;
    let background = counts_prefix(&counts.iter().take(length).map(|&v| v.min(cap)).collect::<Vec<_>>(), length);
    let mut ratio = vec![0.0; length];
    let mut share = vec![0.0; length];
    for t in 0..length {
        let lo = t.saturating_sub(3);
        let hi = (t + 4).min(length);
        let cur = messages[hi] - messages[lo];
        if cur < 5.0 {
            continue;
        }
        let base_lo = lo.saturating_sub(90);
        let base_hi = (hi + 90).min(length);
        let other_count = background[lo] - background[base_lo] + background[base_hi] - background[hi];
        let other_len = lo - base_lo + base_hi - hi;
        let rate = if other_len == 0 { typical } else { other_count / other_len as f64 };
        let usual = (rate.max(typical * 0.5) * (hi - lo) as f64).max(1.5);
        ratio[t] = cur / usual;
        share[t] = clamp((reactions[hi] - reactions[lo]) / cur);
    }
    (ratio, share)
}

/// Ищет лучшие моменты на шкале записи. Возвращает [(оценка, секунда, разбор)].
pub fn find_moments(
    length: usize,
    chat_counts: Option<&[u32]>,
    chat_reacts: Option<&[u32]>,
    audio: Option<&[f64]>,
    sens: u32,
    min_score: i32,
    top_n: usize,
    margins: (u64, u64, bool),
) -> Vec<(i32, usize, String)> {
    if top_n == 0 || length < 4 {
        return Vec::new();
    }

    let counts = chat_counts.unwrap_or_default();
    let samples = audio.unwrap_or_default();
    let has_chat = counts.iter().take(length).any(|&count| count > 0);
    let has_audio = samples.iter().take(length).any(|&db| db.is_finite() && db > -55.0);
    if !has_chat && !has_audio {
        return Vec::new();
    }
    let counts = count_signals(counts, length);
    let (ratio, share) = if let Some(messages) = chat_counts.filter(|_| has_chat) {
        chat_signal(messages, chat_reacts.unwrap_or_default(), length)
    } else {
        (vec![0.0; length], vec![0.0; length])
    };
    let over = loud_over(samples, length);
    let rthr = ratio_threshold(sens);
    let athr = if has_chat { audio_threshold(sens) } else { [9.0, 8.0, 7.0, 6.0, 5.0][(sens.clamp(1, 5) - 1) as usize] };
    let mut candidates = Vec::new();

    for t in 0..length {
        let chat_hit = ratio[t] >= rthr && is_peak(&counts, t);
        let audio_hit = over[t] >= athr && is_peak(&over, t);
        if !chat_hit && !audio_hit {
            continue;
        }
        let nearby = t.saturating_sub(5)..=(t + 5).min(length - 1);
        let event = if chat_hit && !audio_hit {
            nearby.clone().filter(|&i| over[i] >= athr && is_peak(&over, i))
                .max_by(|&a, &b| {
                    let prominence = |i: usize| over[i] - i.abs_diff(t) as f64 * 0.4;
                    prominence(a).total_cmp(&prominence(b))
                }).unwrap_or(t)
        } else {
            t
        };
        let chat_peak = nearby.filter(|&i| is_peak(&counts, i))
            .max_by(|&a, &b| ratio[a].total_cmp(&ratio[b]).then_with(|| counts[a].total_cmp(&counts[b])))
            .unwrap_or(t);
        let db = over[event];
        let (score, why) = score_moment(ratio[chat_peak], share[chat_peak], db, has_chat, has_audio);
        if score >= min_score {
            candidates.push(Candidate {
                score,
                second: event,
                strength: db + ratio[chat_peak] + counts[t] / 100.0,
                why,
            });
        }
    }
    select_moments(candidates, audio, length, top_n, margins)
}

#[cfg(test)]
mod moment_tests {
    use super::*;

    fn peaks(moments: &[(i32, usize, String)]) -> Vec<usize> {
        let mut seconds: Vec<_> = moments.iter().map(|m| m.1).collect();
        seconds.sort_unstable();
        seconds
    }

    #[test]
    fn loud_event_survives_an_inactive_chat() {
        let mut audio = [-32.0; 120];
        audio[80] = -18.0;
        let mut chat = [0; 120];
        chat[1] = 1;
        let found = find_moments(120, Some(&chat), None, Some(&audio), 3, 55, 5, (10,10,false));
        assert_eq!(peaks(&found), [80]);
        assert_eq!(found[0].0, 65);
        assert_eq!(score_moment(0.,0.,14.,true,true).0, 65);
        assert_eq!(score_moment(0.,0.,14.,true,false).0, 0);
        assert_eq!(score_moment(6.,1.,18.,true,true).0, 100);
        assert!(score_moment(1.,0.,6.,true,true).0 < 35);
    }

    #[test]
    fn short_movie_includes_the_first_and_last_audio_samples() {
        let audio = [-7.0, -38.0, -40.0, -4.0];
        let result = find_movie_moments(4, &[], &audio, 3, 60, 10, (0, 1, false));
        assert_eq!(peaks(&result), [0, 3]);
        assert!(find_movie_moments(4, &[], &audio, 3, 101, 10, (0, 1, false)).is_empty());
    }

    #[test]
    fn short_vod_includes_a_last_sample_with_no_chat() {
        let audio = [-38.0, -33.0, -37.0, -8.0];
        let none = find_moments(4, None, None, Some(&audio), 3, 85, 10, (0, 1, false));
        let zeros = find_moments(4, Some(&[0; 4]), Some(&[0; 4]), Some(&audio), 3, 85, 10, (0, 1, false));
        assert_eq!(peaks(&none), [3]);
        assert_eq!(zeros, none);
        assert!(find_moments(4, None, None, Some(&audio), 3, 101, 10, (0, 1, false)).is_empty());
    }

    #[test]
    fn chat_only_localizes_the_actual_burst() {
        let mut chat = vec![0; 37];
        chat[4] = 24;
        chat[25] = 50;
        assert_eq!(peaks(&find_moments(37, Some(&chat), Some(&chat), None, 3, 50, 10, (1, 2, false))), [4, 25]);
        let steady_chat = [20; 13];
        assert!(find_moments(13, Some(&steady_chat), None, None, 5, 0, 10, (0, 1, false)).is_empty());
    }

    #[test]
    fn chat_can_confirm_an_earlier_audio_peak_without_an_arbitrary_offset() {
        let mut audio = vec![-39.0; 36];
        audio[12] = -3.0;
        let mut chat = vec![0; 36];
        chat[16] = 23;
        let result = find_moments(36, Some(&chat), Some(&chat), Some(&audio), 3, 70, 10, (0, 1, false));
        assert_eq!(peaks(&result), [12]);
    }

    #[test]
    fn requires_a_transient_instead_of_silence_or_sustained_noise() {
        let mut audio = vec![-38.0; 75];
        audio[25..43].fill(-8.0);
        audio[60] = -5.0;
        assert_eq!(peaks(&find_movie_moments(75, &[], &audio, 5, 30, 10, (0, 1, false))), [60]);
        assert_eq!(peaks(&find_moments(75, None, None, Some(&audio), 5, 30, 10, (0, 1, false))), [60]);
        let silence = [-90.0, f64::NAN, f64::NEG_INFINITY, -92.0];
        assert!(find_movie_moments(4, &[], &silence, 5, 0, 10, (0, 1, false)).is_empty());
        assert!(find_moments(4, None, None, Some(&silence), 5, 0, 10, (0, 1, false)).is_empty());
    }

    #[test]
    fn respects_requested_count_and_uses_actual_clip_overlap() {
        let len = 42;
        let mut audio = vec![-40.0; len];
        for (t, db) in [(2, -3.0), (9, -9.0), (18, -7.0), (23, -10.0), (35, -12.0)] {
            audio[t] = db;
        }
        let finders: [&dyn Fn(usize, (u64, u64, bool)) -> Vec<(i32, usize, String)>; 2] = [
            &|count, margins| find_movie_moments(len, &[], &audio, 4, 30, count, margins),
            &|count, margins| find_moments(len, None, None, Some(&audio), 4, 30, count, margins),
        ];
        for find in finders {
            assert_eq!(peaks(&find(10, (1, 1, false))), [2, 9, 18, 23, 35]);
            assert_eq!(peaks(&find(2, (1, 1, false))), [2, 18]);
            assert_eq!(peaks(&find(10, (4, 4, false))), [2, 18, 35]);
            assert!(find(0, (1, 1, false)).is_empty());
        }
    }

    #[test]
    fn movie_can_locate_a_burst_of_edits_without_audio() {
        let mut cuts = [0; 24];
        cuts[11] = 2;
        cuts[12] = 3;
        cuts[13] = 2;
        assert_eq!(peaks(&find_movie_moments(24, &cuts, &[], 2, 60, 10, (0, 1, false))), [12]);
    }
    #[test]
    fn context_extension_participates_in_overlap_detection() {
        let mut audio = [-35.0; 80];
        audio[20] = -4.0;
        audio[23] = -90.0;
        audio[29] = -90.0;
        audio[30] = -8.0;
        let finders: [&dyn Fn(bool) -> Vec<(i32, usize, String)>; 2] = [
            &|context| find_movie_moments(80, &[], &audio, 3, 40, 10, (3, 5, context)),
            &|context| find_moments(80, None, None, Some(&audio), 3, 40, 10, (3, 5, context)),
        ];
        for find in finders {
            assert_eq!(peaks(&find(false)), [20, 30]);
            assert_eq!(peaks(&find(true)), [20]);
        }
    }
    #[test]
    fn pre_only_window_keeps_the_event() {
        assert_eq!(context_bounds(None, 7, 3, 0, 8, 10, false), (4, 4));
    }
}
