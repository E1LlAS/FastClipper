//! Оценка моментов: реакции чата, шкала, поиск лучших мест записи.
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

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
/// Возвращает (начало, длина) в секундах. Без звука или с context = false это просто (ev - pre, pre + post).
pub fn context_bounds(audio: Option<&[f64]>, ev: usize, pre: u64, post: u64, extra: u64, length: usize, context: bool) -> (u64, u64) {
    let s0 = (ev as u64).saturating_sub(pre);
    let e0 = ((ev as u64) + post).min(length.max(1) as u64);
    let plain = (s0, (pre + post).max(1));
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
    let end = end.max(start + 5);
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
    let mut parts = vec![];
    if has_chat {
        parts.push(format!("чат ускорился в {ratio:.1} раза: {chat:.0} из 40"));
        parts.push(format!("реакции в чате {:.0}%: {react:.0} из 20", react_share * 100.0));
    } else {
        parts.push("чат недоступен".into());
    }
    if has_audio {
        parts.push(format!("звук громче обычного на {:.0} дБ: {audio:.0} из 25", db_over.max(0.0)));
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

/// Громкость относительно обычной для этого места записи (дБ сверх медианы последних 3 минут).
fn loud_over(au0: &[f64], n: usize) -> Vec<f64> {
    let au: Vec<f64> = (0..n).map(|i| *au0.get(i).unwrap_or(&-90.0)).collect();
    let mut base = vec![-50.0f64; n];
    let mut blk = 0;
    while blk < n {
        let mut hist: Vec<f64> = au[blk.saturating_sub(180)..blk].iter().copied().filter(|x| *x > -80.0).collect();
        if hist.is_empty() {
            hist = au[blk..(blk + 180).min(n)].iter().copied().filter(|x| *x > -80.0).collect();
        }
        let b = if hist.is_empty() { -50.0 } else { median(&hist) };
        for v in base.iter_mut().skip(blk).take(30) {
            *v = b;
        }
        blk += 30;
    }
    let mut over = vec![0.0f64; n];
    for t in 0..n.saturating_sub(1) {
        if au[t] > -40.0 {
            over[t] = (au[t] + au[t + 1]) / 2.0 - base[t];
        }
    }
    over
}

/// Моменты в фильме, серии или мультике: всплеск звука (крик, смех, взрыв, музыка) и частые склейки (экшн).
/// Начало и конец фильма (титры) не берём. Возвращает [(оценка, секунда, разбор)].
pub fn find_movie_moments(length: usize, cuts: &[u32], audio: &[f64], sens: u32, min_score: i32, top_n: usize) -> Vec<(i32, usize, String)> {
    let n = length;
    if n < 60 {
        return vec![];
    }
    let over = loud_over(audio, n);
    let w = 10usize;
    let at = |i: usize| *cuts.get(i).unwrap_or(&0) as f64;
    let mut pc = vec![0.0f64; n + 1];
    for i in 0..n {
        pc[i + 1] = pc[i] + at(i);
    }
    let win: Vec<f64> = (0..n).map(|t| if t + 1 >= w { pc[t + 1] - pc[t + 1 - w] } else { pc[t + 1] }).collect();
    let typical = median(&win.iter().copied().filter(|v| *v > 0.0).collect::<Vec<_>>()).max(1.0);
    let athr = [9.0, 7.5, 6.0, 5.0, 4.0][(sens.clamp(1, 5) - 1) as usize];
    let cthr = [2.5, 2.1, 1.8, 1.6, 1.4][(sens.clamp(1, 5) - 1) as usize];
    // титры: первые 2% и последние 6% записи, но не больше 2 и 8 минут
    let skip_a = (n / 30).max(20).min(150);
    let skip_b = n - (n * 6 / 100).min(480);
    let mut cands = vec![];
    for t in skip_a..skip_b {
        let lo = t.saturating_sub(6);
        let hi = (t + 6).min(n);
        let db = over[lo..hi].iter().copied().fold(0.0, f64::max);
        let pace = win[lo..hi].iter().copied().fold(0.0, f64::max) / typical;
        if db < athr && pace < cthr {
            continue;
        }
        let a = 60.0 * ((db - 2.0) / 8.0).clamp(0.0, 1.0);
        let c = 40.0 * ((pace - 1.0) / 1.5).clamp(0.0, 1.0);
        let bonus = if a >= 15.0 && c >= 10.0 { 20.0 } else { 0.0 };
        let sc = ((a + c + bonus).round() as i32).clamp(0, 100);
        if sc < min_score.min(30) {
            continue;
        }
        let why = format!(
            "звук громче обычного на {:.0} дБ: {a:.0} из 60; склейки чаще обычного в {pace:.1} раза: {c:.0} из 40; звук и монтаж совпали: {bonus:.0} из 20",
            db.max(0.0)
        );
        cands.push((sc, t, why));
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let gap = 60usize;
    let mut picked: Vec<(i32, usize, String)> = vec![];
    for c in cands {
        if picked.iter().all(|p| (c.1 as i64 - p.1 as i64).unsigned_abs() as usize >= gap) {
            picked.push(c);
            if picked.len() >= top_n.min((n / 90).max(3)) {
                break;
            }
        }
    }
    picked.sort_by_key(|p| p.1);
    picked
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
) -> Vec<(i32, usize, String)> {
    let gap = 45usize;
    let has_chat = chat_counts.is_some();
    let has_audio = audio.is_some_and(|a| a.len() > 30);
    let rthr = ratio_threshold(sens);
    let athr = if has_chat { audio_threshold(sens) } else { [9.0, 8.0, 7.0, 6.0, 5.0][(sens.clamp(1, 5) - 1) as usize] };
    let n = length;
    let w = 8usize;
    let mut ratio = vec![0.0f64; n];
    let mut share = vec![0.0f64; n];
    if let Some(cc0) = chat_counts {
        let cr0 = chat_reacts.unwrap_or(&[]);
        let at = |v: &[u32], i: usize| *v.get(i).unwrap_or(&0) as f64;
        let mut pc = vec![0.0f64; n + 1];
        let mut pr = vec![0.0f64; n + 1];
        for i in 0..n {
            pc[i + 1] = pc[i] + at(cc0, i);
            pr[i + 1] = pr[i] + at(cr0, i);
        }
        let total_rate = pc[n] / n.max(1) as f64 * w as f64;
        for t in w..n {
            let cur = pc[t + 1] - pc[t + 1 - w];
            let a = t.saturating_sub(180);
            let b = t + 1 - w;
            let mut base = if b - a >= 30 { (pc[b] - pc[a]) / (b - a).max(1) as f64 * w as f64 } else { total_rate };
            base = base.max(total_rate * 0.3).max(1.5);
            if cur >= 5.0 {
                ratio[t] = cur / base;
                share[t] = (pr[t + 1] - pr[t + 1 - w]) / cur;
            }
        }
    }
    let mut over = vec![0.0f64; n];
    if has_audio {
        let au0 = audio.unwrap();
        let au: Vec<f64> = (0..n).map(|i| *au0.get(i).unwrap_or(&-90.0)).collect();
        let mut base = vec![-50.0f64; n];
        let mut blk = 0;
        while blk < n {
            let mut hist: Vec<f64> = au[blk.saturating_sub(180)..blk].iter().copied().filter(|x| *x > -80.0).collect();
            if hist.is_empty() {
                hist = au[blk..(blk + 180).min(n)].iter().copied().filter(|x| *x > -80.0).collect();
            }
            let b = if hist.is_empty() { -50.0 } else { median(&hist) };
            for i in blk..(blk + 30).min(n) {
                base[i] = b;
            }
            blk += 30;
        }
        for t in 0..n.saturating_sub(1) {
            if au[t] > -40.0 {
                over[t] = (au[t] + au[t + 1]) / 2.0 - base[t];
            }
        }
    }
    let mut cands = vec![];
    for t in 0..n {
        let chat_hit = has_chat && ratio[t] >= rthr;
        let audio_hit = has_audio && over[t] >= athr;
        if !(chat_hit || audio_hit) {
            continue;
        }
        let ev = if chat_hit { t.saturating_sub(5) } else { t };
        let lo = t.saturating_sub(4);
        let hi = (t + 10).min(n);
        let r = ratio[lo..hi].iter().copied().fold(0.0, f64::max);
        let idx = if has_chat { (lo..hi).max_by(|a, b| ratio[*a].partial_cmp(&ratio[*b]).unwrap()).unwrap_or(t) } else { t };
        let sh = if has_chat { share[idx] } else { 0.0 };
        let db = if has_audio { over[ev.saturating_sub(8)..(ev + 8).min(n)].iter().copied().fold(0.0, f64::max) } else { 0.0 };
        let (sc, why) = score_moment(r, sh, db, has_chat, has_audio);
        if sc >= min_score {
            cands.push((sc, ev, why));
        }
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut picked: Vec<(i32, usize, String)> = vec![];
    for c in cands {
        if picked.iter().all(|p| (c.1 as i64 - p.1 as i64).unsigned_abs() as usize >= gap) {
            picked.push(c);
            if picked.len() >= top_n {
                break;
            }
        }
    }
    // ролик без чата и без резких всплесков: всё равно отдаём самые громкие места, а не пустой список
    if picked.is_empty() && !has_chat && has_audio {
        let mut order: Vec<usize> = (0..n).filter(|t| over[*t] >= 4.0).collect();
        order.sort_by(|a, b| over[*b].partial_cmp(&over[*a]).unwrap_or(std::cmp::Ordering::Equal));
        for t in order {
            if picked.iter().all(|p| (t as i64 - p.1 as i64).unsigned_abs() as usize >= gap) {
                let (sc, why) = score_moment(0.0, 0.0, over[t], false, true);
                picked.push((sc, t, format!("{why}; взят как самый громкий момент ролика")));
                if picked.len() >= 3.min(top_n) {
                    break;
                }
            }
        }
    }
    picked
}
