//! Единственная шкала для замены речи в предпросмотре и при экспорте.
use crate::{edit::Range, subs::Word};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};

mod lexicon;
pub(crate) use lexicon::explicit;
mod alignment;
pub(crate) use alignment::{Alignment, align};

pub const DEFAULT: f32 = 0.45;

/// One dictionary decision for both the sound and its subtitle. Whisper can
/// split a single expression across adjacent words.
pub(crate) fn matched_words(words: &[Word], i: usize) -> Option<&[Word]> {
    let w = &words[i];
    match lexicon::joined_words(&words[i..]) {
        Some(parts) => Some(parts),
        None if (explicit(&w.text) && !lexicon::neutral_split(words, i))
            || crate::user_words::matches(&w.text) => Some(&words[i..=i]),
        None => None,
    }
}

/// Метки слов абсолютные, участки в проекте отсчитываются от начала обрезки.
pub fn suggested(words: &[Word], start: f64, end: f64, existing: &[Range]) -> Vec<Range> {
    const MIN: f64 = 0.05;
    const EPS: f64 = 1e-9;
    let span = end - start;
    if !span.is_finite() || span + EPS < MIN { return vec![]; }
    let mut speech = Vec::new();
    for (i,w) in words.iter().enumerate() {
        // Начало разорванного слова может попасть за левую ручку обрезки.
        if !w.t0.is_finite() || !w.t1.is_finite() || w.t1 <= w.t0 || w.t0 >= end || w.t1 + 1.5 < start {
            continue;
        }
        let Some(last) = matched_words(words, i).and_then(|parts| parts.last()) else { continue };
        let (from,to) = alignment::bounds(w,last);
        // The aligned release may precede the caption end. Do not propose
        // a second signal for a tail already assigned to the next word.
        let core_end = last.t1.min(to);
        if core_end > start {
            speech.push(((w.t0 - start).max(0.0), (core_end - start).min(span), from-start, to-start));
        }
    }
    if speech.is_empty() { return vec![]; }
    speech.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));

    // Вырезки, ручная тишина и уже поставленные сигналы одинаково закрывают речь.
    // Объединяем только для поиска свободных промежутков. Исходные правки не меняем.
    let mut covered: Vec<_> = existing.iter()
        .map(|r| (r.t0.max(0.0), r.t1.min(span)))
        .filter(|&(a, b)| b > a)
        .collect();
    covered.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Range> = vec![];
    let mut left = 0.0_f64;
    let mut first = 0;
    for (right, next) in covered.into_iter().chain([(span, span)]) {
        if right - left + EPS >= MIN {
            while first < speech.len() && speech[first].1 <= left + EPS { first += 1; }
            let base = out.len();
            for &(a, b, from, to) in &speech[first..] {
                if a >= right - EPS { break; }
                if b <= left + EPS { continue; }
                // Запас применяем только к слышимой части слова, иначе у уже
                // заглушённого слова появятся два лишних сигнала на краях.
                let mut t0 = from.max(left);
                let mut t1 = to.min(right);
                if t1 - t0 < MIN {
                    t1 = (t0 + MIN).min(right);
                    t0 = (t1 - MIN).max(left);
                }
                if let Some(r) = out[base..].last_mut().filter(|r| r.t1 + 0.04 >= t0) {
                    r.t0 = r.t0.min(t0);
                    r.t1 = r.t1.max(t1);
                } else {
                    out.push(Range { t0, t1, cut: false, beep: DEFAULT, sound: Default::default() });
                }
            }
        }
        left = left.max(next);
    }
    out
}

#[cfg(test)]
mod recognition_tests {
    use super::*;

    fn words(parts: &[&str], step: f64) -> Vec<Word> {
        parts.iter().enumerate().map(|(i,part)| {
            let t0 = 10.1 + i as f64 * step;
            Word { alignment: None, text: part.to_string(), t0, t1: t0 + 0.1 }
        }).collect()
    }

    #[test]
    fn noun_cases_and_derivatives() {
        for word in [
            "хуйня", "хуйни", "хуйне", "хуйню", "хуйнёй", "хуйней", "хуйнёю", "хуйнь",
            "хуйням", "хуйнями", "хуйнях", "хуйнюшка", "хуйнул", "хуйло", "хуйла",
            "хуя", "хую", "хуем", "хуёвый", "хуёвая", "хуёво", "хуйский", "хуйская",
            "охуеть", "охуенно", "охуевшая", "ахуеть", "похуй", "нахуй", "нихуя",
            "захуярить", "дохуя", "херня", "хернёй", "похер", "нахер", "охереть",
            "пизда", "пиздец", "пиздеца", "пиздой", "пиздить", "спиздили", "пиздёж",
            "распиздяй", "распиздяйка", "пиздюк", "пиздючка", "пиздатая", "пиздатый",
            "ебать", "ебануться", "еблан", "ебланка", "ебало", "ёбаная", "ёбаный",
            "ебанутый", "ёбнутая", "ебанатка", "поебать", "заебись", "заебала",
            "въебал", "съебались", "разъёб", "подъёбывать", "наебал", "уёбище",
            "долбоёб", "долбоёбка", "долбаебы", "бля", "блядь", "блять", "блядями",
            "блядство", "блядская", "блядина", "блядище", "сука", "сукой", "сучара",
            "сучка", "сучонок", "сучий", "мудак", "мудила", "мудачка", "мудаками",
            "мудозвон", "гандоны", "гондонша", "пидор", "пидарка", "пидарасы", "пидрила",
            "шлюха", "шлюхи", "шлюшка", "шалава", "залупа", "ублюдок", "ублюдочная",
            "мразь", "мразота", "сволочь", "чмошник", "говно", "говнюк", "дерьмо",
            "дрочила", "засранец", "засранка", "жопа", "жопой", "рукожоп", "хитрожопая",
            "муднями", "мразями", "сволочами", "сучёнок", "пёздами",
            "fuck", "fucking", "motherfuckers", "bullshit", "bitches", "asshole", "cunt",
        ] { assert!(explicit(word), "пропуск: {word}"); }
    }

    #[test]
    fn punctuation_stretching_mixed_alphabets_and_masks() {
        for word in [
            "«ХУЙНЯ?!»", "ХуЙнЯ-то", "ХУУУЙНЯЯЯ", "хуууйййнння", "ху́йня", "ху\u{200b}йня",
            "х-у-й-н-я", "ху-йня", "ху…йня", "х.у.й.н.я", "ну,хуйня!", "что за хуйня?",
            "бл-я-ть", "БЛЯЯЯЯДЬ!", "сууука", "пиииздец", "ёёёбааать", "пиз-дец",
            "xуйня", "хyйня", "xyйнЯ", "пиздeц", "е6ать", "бл9ть", "cyкa", "cyka",
            "х*йня", "х**ня", "ху*ня", "х***я", "*уйня", "х*й", "наx*й", "п*здец",
            "пи***ц", "пиз**ц", "п**дец", "бл**ь", "бл*ть", "б**ть", "е*ать", "ё***ть",
            "с*ка", "г*вно", "F*ck", "sh*t", "b*tch", "blyat", "pizdec", "nahuy",
            "бляха-муха", "пiздец", "БлЯяЯяТь", "х у й н я", "блятЬ!",
        ] { assert!(explicit(word), "вариант: {word}"); }
    }

    #[test]
    fn ordinary_language_and_names_stay_audible() {
        for word in [
            "хулиган", "хулиганство", "хулиганить", "художник", "кухня", "кухню", "чеху",
            "страхуй", "страхуйся", "подстрахуй", "застрахуйте", "застрахуйтесь", "выдохнуть",
            "воздух", "слухи", "сверху", "успеху", "бляшка", "бляшки", "бляха", "рубля",
            "корабля", "сабля", "граблями", "дубля", "углублять", "оскорблять", "употреблять",
            "злоупотреблять", "расслаблять", "ослаблять", "потреблять", "опоздать", "езда",
            "пизанская", "пицца", "бизнес", "себя", "себе", "к себе", "у себя", "у неё было",
            "вебка", "вебки", "вебинар", "веб-камера", "веб-сайт", "небо", "небось", "небесный",
            "учёба", "ребёнок", "мебель", "хлеб", "зебра", "подъезд", "объём", "лебедь", "команда",
            "мандарины", "мандат", "мудрый", "мудрость", "сукно", "сук", "сучок", "сучить",
            "сравнить", "сразу", "сражение", "чмокнуть", "херсон", "херес", "блюдце", "требование",
            "пиджак", "педиатр", "педикюр", "Сукачева", "блин", "звёздочки", "***", "д*м",
            "р*ка", "*ать", "подстра-хуй", "ру-бля", "оскор-блять", "бля-шка", "камера-то",
            "class", "assistance", "ship", "shuttle", "cocktail", "стихи", "хоккей",
            "неё было", "неё были", "храбрый",
        ] { assert!(!explicit(word), "ложное совпадение: {word}"); }
    }

    #[test]
    fn merge_short_asr_fragments_only_and_preserve_manual_edits() {
        for parts in [
            &["ху", "йня!"][..], &["ХУЙ", "НЯ"], &["хуйн", "ёй"], &["ху-", "й", "ню"],
            &["х", "у", "й", "н", "я"], &["пиз", "дец"], &["бля", "ть"], &["ё", "баный"],
            &["зае", "бала"], &["су", "ка"], &["долбо", "ёбка"], &["fuc", "k"],
            &["ху", "-", "йня"],
        ] {
            let speech = words(parts, 0.16);
            let spans = suggested(&speech, 10., 12., &[]);
            assert_eq!(spans.len(), 1, "{parts:?}");
            assert!((spans[0].t0 - 0.045).abs() < 1e-8, "{parts:?}");
            assert!((spans[0].t1 - (speech.last().unwrap().t1 - 10. + 0.075)).abs() < 1e-8, "{parts:?}");
            assert!(suggested(&speech, 10., 12., &spans).is_empty());
        }
        for parts in [
            ["ху.", "йня"], ["Ху!", "йня"], ["стра", "хуй"], ["подстра", "хуйся"],
            ["ру", "бля"], ["оскор", "блять"], ["бля", "шка"], ["неё", "было"], ["а", "себя"],
        ] { assert!(suggested(&words(&parts,0.15), 10., 12., &[]).is_empty(), "{parts:?}"); }
        assert!(suggested(&words(&["ху", "йня"],0.5), 10., 12., &[]).is_empty());
        let speech = words(&["ху", "йня"],0.16);
        let manual = [Range {t0:0.03,t1:0.08,cut:false,beep:0.,sound:Default::default()}];
        let spans = suggested(&speech,10.22,10.38,&manual);
        assert_eq!(spans.len(), 1);
        assert!((spans[0].t0-0.08).abs()<1e-8 && (spans[0].t1-0.16).abs()<1e-8);
    }
}

// Дерево условий вместо проверки всех слов для каждого отсчёта длинного видео.
fn level(points: &[(f64, String)], before: &str) -> String {
    if points.is_empty() { return before.to_owned(); }
    let i = points.len() / 2;
    let (t, value) = &points[i];
    format!("if(lt(t,{t:.8}),{},{})", level(&points[..i], before), level(&points[i+1..], value))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sound {
    #[default]
    Classic,
    Low,
    Double,
    Robot,
}

pub const SOUNDS: &[Sound] = &[Sound::Classic, Sound::Low, Sound::Double, Sound::Robot];

impl Sound {
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => crate::t("Классический"),
            Self::Low => crate::t("Низкий"),
            Self::Double => crate::t("Двойной"),
            Self::Robot => crate::t("Робот"),
        }
    }

    /// Начало фазы привязано к исходной метке, включая перемотку в середину
    /// сигнала или изменение начала обрезки. По краям приглушаем 3 мс против щелчков.
    fn expr(self, r: &Range, from: f64) -> String {
        if r.beep <= 0.0 { return "0".into(); }
        let gain = 0.26 * f64::from(r.beep.min(1.0));
        let local = format!("(t{:+.8})", from - r.t0);
        let end = r.t1 - from;
        let wave = match self {
            Self::Classic => format!("sin(2*PI*950*{local})"),
            Self::Low => format!("sin(2*PI*380*{local})"),
            Self::Double => {
                // Пауза между нотами тоже закрывает исходную речь.
                let half = (r.t1 - r.t0) * 0.5;
                let gap = (half * 0.12).min(0.04);
                format!("clip((abs({local}-{half:.8})-{gap:.8})/0.003,0,1)*sin(2*PI*if(lt({local},{half:.8}),760,1140)*{local})")
            }
            Self::Robot => format!("sin(2*PI*540*{local}+3*sin(2*PI*48*{local}))"),
        };
        format!("{gain:.7}*clip(min({local},{end:.8}-t)/0.003,0,1)*{wave}")
    }
}

pub fn filter(ranges: &[Range], from: f64, duration: f64) -> Option<String> {
    if !from.is_finite() || duration <= 0.0 || !duration.is_finite() { return None; }
    let mut intervals: Vec<_> = ranges.iter().filter(|r| {
        !r.cut && r.t0.is_finite() && r.t1.is_finite() && r.t1 > r.t0 && r.t1 > from && r.t0 < from + duration
    }).collect();
    if intervals.is_empty() { return None; }
    // Сортируем до обрезки, иначе при перемотке внутрь наложения потеряется
    // порядок старта сигналов одинаковой громкости.
    intervals.sort_by(|a,b| a.t0.total_cmp(&b.t0));
    let mut edges = intervals.iter().flat_map(|r| [(r.t0-from).max(0.0), (r.t1-from).min(duration)]).collect::<Vec<_>>();
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut points = Vec::with_capacity(edges.len());
    let mut active: Vec<usize> = vec![];
    let mut idx = 0;
    let mut last = None;
    for t in edges {
        active.retain(|&i| (intervals[i].t1-from).min(duration) > t);
        while idx < intervals.len() && intervals[idx].t0-from <= t {
            active.push(idx);
            idx += 1;
        }
        // Громче побеждает, при равенстве — более поздний. Не суммируем уровни.
        let next = active.iter().copied().max_by(|&a,&b| intervals[a].beep.total_cmp(&intervals[b].beep));
        if next != last {
            let value = next.map(|i| intervals[i].sound.expr(intervals[i], from)).unwrap_or_else(|| "val(ch)".into());
            points.push((t, value));
            last = next;
        }
    }
    Some(format!("aeval=exprs='{}':c=same", level(&points, "val(ch)")))
}

// Проба звука одна на всё приложение. Открытие устройства и ожидание выхода
// FFmpeg не задерживают интерфейс. У каждой пробы свой флаг завершения.
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
static AUDITION: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

pub fn stop_audition() {
    if let Some(active) = AUDITION.lock().unwrap().take() {
        active.store(false, Ordering::Release);
    }
}

pub fn auditioning() -> bool {
    AUDITION.lock().unwrap().as_ref().is_some_and(|active| active.load(Ordering::Acquire))
}

pub fn audition(sound: Sound, volume: f32) {
    use crate::audio::{Audio, Pos};
    use std::time::{Duration, Instant};
    const DUR: f64 = 0.6;
    stop_audition();
    if !volume.is_finite() || volume <= 0.0 { return; }
    let r = Range { t0: 0.0, t1: DUR, cut: false, beep: volume, sound };
    let Some(graph) = filter(&[r], 0.0, DUR) else { return };
    let active = Arc::new(AtomicBool::new(true));
    *AUDITION.lock().unwrap() = Some(active.clone());
    std::thread::spawn(move || {
        let start = Instant::now();
        let audio = Audio::signal(DUR, graph);
        while active.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(5)
            && matches!(audio.pos(), Pos::Waiting | Pos::At(_)) {
            std::thread::sleep(Duration::from_millis(10));
        }
        active.store(false, Ordering::Release);
    });
}

/// У длинного предпросмотра граф может не поместиться в командную строку Windows.
pub(crate) struct PreviewFilter {
    value: OsString,
    file: bool,
}

impl PreviewFilter {
    pub(crate) fn new(graph: String) -> io::Result<Self> {
        // С запасом учитываем экранирование кавычек, путь к фильму и остальные параметры.
        if graph.len() <= 24_000 {
            return Ok(Self { value: graph.into(), file: false });
        }
        let path = std::env::temp_dir().join(format!("fastclipper-audio-{:032x}.txt", rand::random::<u128>()));
        let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        let filter = Self { value: path.into_os_string(), file: true };
        let result = output.write_all(graph.as_bytes());
        drop(output);
        result.map(|_| filter)
    }

    pub(crate) fn args(&self) -> [&OsStr; 2] {
        [OsStr::new(if self.file { "-/af" } else { "-af" }), self.value.as_os_str()]
    }
}

impl Drop for PreviewFilter {
    fn drop(&mut self) {
        if self.file {
            let _ = std::fs::remove_file(&self.value);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit::Edit, ff};
    #[test]
    fn legacy_drafts_and_all_sounds_roundtrip() {
        let old: Edit = serde_json::from_str(r#"{"ranges":[{"t0":0.1,"t1":0.4,"cut":false,"beep":0.45}]}"#).unwrap();
        assert_eq!(old.ranges[0].sound, Sound::Classic);
        assert_eq!(old.ranges[0].beep, DEFAULT);
        let mut edit = Edit::default();
        for (i, &sound) in SOUNDS.iter().enumerate() {
            edit.ranges.push(Range { t0: i as f64, t1: i as f64 + 0.5, cut: false, beep: DEFAULT, sound });
        }
        let restored: Edit = serde_json::from_slice(&serde_json::to_vec(&edit).unwrap()).unwrap();
        assert_eq!(restored.ranges, edit.ranges);
    }

    #[test]
    fn seeking_preserves_overlap_priority_and_short_tails() {
        let later = Range { t0: 0.25, t1: 0.75, cut: false, beep: DEFAULT, sound: Sound::Double };
        let earlier = Range { t0: 0.0, t1: 0.9, sound: Sound::Low, ..later.clone() };
        let both = [later.clone(), earlier.clone()];
        assert_eq!(filter(&both, 0.32, 0.3), filter(&[later], 0.32, 0.3));
        assert_eq!(filter(&both, 0.88, 0.1), filter(&[earlier], 0.88, 0.1));
        assert!(filter(&both, 0.9, 0.1).is_none());
    }

    #[test]
    #[ignore = "Локальный прогон с ffmpeg"]
    fn all_sounds_match_pcm_after_seeking() {
        // Постоянный ненулевой источник выдаст любой просвет оригинала в паузе.
        let render = |sound: Sound, from: f64| {
            let r = Range { t0: 0.1, t1: 0.7, cut: false, beep: DEFAULT, sound };
            let graph = filter(&[r], from, 0.8 - from).unwrap();
            let out = ff::run(&["-f","lavfi","-i","aevalsrc=0.25:s=48000:d=0.8","-af",&graph,"-f","f32le","-"]);
            assert!(ff::ok(&out), "{}", ff::err_text(&out));
            out.stdout.chunks_exact(4).map(|p| f32::from_le_bytes(p.try_into().unwrap())).collect::<Vec<_>>()
        };
        let mut seen: Vec<Vec<f32>> = vec![];
        for &sound in SOUNDS {
            let pcm = render(sound, 0.0);
            let seek = render(sound, 0.327);
            let offset = 327 * 48;
            let peak = |s: &[f32]| s.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
            assert!((pcm[100] - 0.25).abs() < 1e-6 && (pcm[750 * 48] - 0.25).abs() < 1e-6);
            assert!(peak(&pcm[101 * 48..699 * 48]) < 0.118, "{sound:?}");
            assert!(peak(&pcm[130 * 48..240 * 48]) > 0.11, "{sound:?}");
            assert_eq!(peak(&pcm[375 * 48..425 * 48]) == 0., sound == Sound::Double);
            for (i, x) in pcm[offset..699 * 48].iter().enumerate() {
                assert!((*x - seek[i]).abs() < 1e-5, "{sound:?}, sample {i}");
            }
            assert!(seen.iter().all(|other| other.iter().zip(&pcm).any(|(a,b)| (a-b).abs() > 0.1)));
            seen.push(pcm);
        }
    }

    #[test]
    fn preview_filter_uses_a_short_argument_and_owns_only_its_temp_file() {
        let short = PreviewFilter::new("anull".into()).unwrap();
        assert_eq!(short.args(), [OsStr::new("-af"), OsStr::new("anull")]);
        let graph = "anull,".repeat(6_000) + "anull";
        let long = PreviewFilter::new(graph.clone()).unwrap();
        let other = PreviewFilter::new(graph.clone()).unwrap();
        let [arg, name] = long.args();
        assert_eq!(arg, OsStr::new("-/af"));
        let path = std::path::PathBuf::from(name);
        let other_path = std::path::PathBuf::from(other.args()[1]);
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
        assert_ne!(path, other_path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), graph);
        drop(long);
        assert!(!path.exists());
        assert!(other_path.is_file());
    }
    #[test]
    fn word_intervals_are_relative_and_repeat_safe() {
        for s in ["учёба","команда","страхуй","проект","рубля","прибор","песня","зебра"] { assert!(!explicit(s),"{s}"); }
        for s in ["БЛЯТЬ!","нахуя","охуеть","пиздец","ёбаный","заебал","shit..."] { assert!(explicit(s),"{s}"); }
        let words = vec![Word {alignment: None, text:"блять".into(), t0:12.0, t1:12.4}, Word {alignment: None, text:"сука".into(), t0:12.5, t1:12.8}];
        let r = suggested(&words,10.0,12.7,&[]);
        assert_eq!(r.len(),1);
        assert!(r[0].t0 < 2.0 && (r[0].t1-2.7).abs() < 0.0001);
        assert!(suggested(&words,10.0,12.7,&r).is_empty());
        let old: Range = serde_json::from_str(r#"{"cut":false,"t0":0.0,"t1":1.0}"#).unwrap();
        assert_eq!(old.beep,0.0);
        assert!(filter(&r,3.0,5.0).is_none());
    }

    #[test]
    fn suggestions_cover_only_audible_parts_of_partially_edited_words() {
        let words = [Word { alignment: None, text: "shit".into(), t0: 12.0, t1: 13.0 }];
        // Ручные правки даны вперемешку. Две из них пересекаются.
        let edits = [
            Range { t0: 2.8, t1: 3.2, cut: false, beep: 0.17, sound: Default::default() },
            Range { t0: 2.4, t1: 2.55, cut: true, beep: 0.0, sound: Default::default() },
            Range { t0: 1.9, t1: 2.1, cut: false, beep: 0.0, sound: Default::default() },
            Range { t0: 2.45, t1: 2.6, cut: false, beep: 0.0, sound: Default::default() },
        ];
        let add = suggested(&words, 10.0, 14.0, &edits);
        assert_eq!(add, vec![
            Range { t0: 2.1, t1: 2.4, cut: false, beep: DEFAULT, sound: Default::default() },
            Range { t0: 2.6, t1: 2.8, cut: false, beep: DEFAULT, sound: Default::default() },
        ]);
        let mut applied = edits.to_vec();
        applied.extend(add);
        assert!(suggested(&words, 10.0, 14.0, &applied).is_empty());
        // Полностью закрытое слово не требует звука на запасных полях.
        let muted = [Range { t0: 2.0, t1: 3.0, cut: false, beep: 0.0, sound: Default::default() }];
        assert!(suggested(&words, 10.0, 14.0, &muted).is_empty());
    }

    #[test]
    fn suggestions_keep_manual_gaps_and_trim_boundaries() {
        let words = [
            Word { alignment: None, text: "shit".into(), t0: 10.45, t1: 11.2 },
            Word { alignment: None, text: "fuck".into(), t0: 9.8, t1: 10.7 },
            Word { alignment: None, text: "shit".into(), t0: 10.45, t1: 11.2 },
        ];
        let edits = [
            Range { t0: -0.5, t1: 0.1, cut: true, beep: 0.0, sound: Default::default() },
            Range { t0: 0.49, t1: 0.51, cut: false, beep: 0.0, sound: Default::default() },
            Range { t0: 0.81, t1: 1.4, cut: false, beep: 0.12, sound: Default::default() },
        ];
        let add = suggested(&words, 10.0, 11.0, &edits);
        assert_eq!(add, vec![
            Range { t0: 0.1, t1: 0.49, cut: false, beep: DEFAULT, sound: Default::default() },
            Range { t0: 0.51, t1: 0.81, cut: false, beep: DEFAULT, sound: Default::default() },
        ]);
        let clipped = suggested(&words, 10.0, 11.0, &[]);
        assert_eq!(clipped, vec![Range { t0: 0.0, t1: 1.0, cut: false, beep: DEFAULT, sound: Default::default() }]);
    }

    #[test]
    fn suggestions_keep_minimum_duration_without_overwriting_manual_audio() {
        let word = [Word {alignment: None, text: "shit".into(), t0: 0.15, t1: 0.96}];
        let edits = [
            Range {t0: 0.0, t1: 0.4, cut: true, beep: 0.0, sound: Default::default()},
            Range {t0: 0.45, t1: 0.8, cut: false, beep: 0.0, sound: Default::default()},
        ];
        let add = suggested(&word, 0.0, 1.0, &edits);
        assert_eq!(add.len(), 2);
        assert!((add[0].t0 - 0.4).abs() < 1e-9 && (add[0].t1 - 0.45).abs() < 1e-9);
        assert_eq!((add[1].t0, add[1].t1), (0.8, 1.0));
        assert!(suggested(&word, 0.94, 0.98, &[]).is_empty());
    }

    #[test]
    #[ignore="Локальный прогон с ffmpeg"]
    fn censor_export_and_preview_match() {
        let dir = crate::live::SessionDir::new("bleep").unwrap();
        let file = dir.0.join("original.mp4");
        let o = ff::run(&["-f","lavfi","-i","testsrc2=s=320x180:r=30:d=5","-f","lavfi","-i",
            "sine=frequency=440:sample_rate=48000:duration=5","-ac","2","-c:v","libx264","-c:a","aac",&file.to_string_lossy()]);
        assert!(ff::ok(&o));
        let mut e = Edit::open(&file.to_string_lossy());
        e.mode="frame".into();
        e.a=0.5; e.b=4.5;
        e.ranges=vec![Range { t0:1.0,t1:1.7,cut:false,beep:DEFAULT, sound: Default::default() },Range {t0:2.0,t1:2.5,cut:false,beep:0.0, sound: Default::default()}];
        let word = [Word { alignment: None, text: "shit".into(), t0: 2.35, t1: 2.85 }];
        let add = suggested(&word, e.a, e.b, &e.ranges);
        assert_eq!(add.len(), 1);
        assert_eq!(add[0].t1, 2.0);
        e.ranges.extend(add);
        let preview = filter(&e.ranges,0.5,3.5).unwrap();
        let raw = |p:&std::path::Path, filter:&str, start:&str| {
            let o=ff::run(&["-ss",start,"-i",&p.to_string_lossy(),"-vn","-af",filter,"-ac","1","-ar","16000","-f","f32le","-"]);
            assert!(ff::ok(&o),"{}",ff::err_text(&o));
            o.stdout.chunks_exact(4).map(|b|f32::from_le_bytes(b.try_into().unwrap()) as f64).collect::<Vec<_>>()
        };
        let check=|audio:Vec<f64>,offset:f64, speed:f64| {
            for (at,hz) in [(0.65,440.0),(1.2,950.0),(1.84,950.0),(2.15,0.0),(2.85,440.0)] {
                let i = ((at-offset)*16000.0/speed) as usize;
                let s=&audio[i..i+1600];
                let peak = s.iter().fold(0.0_f64,|m,v|m.max(v.abs()));
                if hz==0.0 {assert!(peak<0.01,"silent {peak}");continue;}
                let pitch=s.windows(2).filter(|p|p[0]<0. && p[1]>=0.).count() as f64*10.0;
                assert!((pitch-hz).abs()<=25.0 && peak>0.03,"{at}s pitch {pitch} expected {hz}, peak {peak}");
            }
        };
        check(raw(&file,&preview,"1.0"),0.5,1.0);
        let out=dir.0.join("export.mp4");
        e.speed=1.25;
        e.export(&out).unwrap();
        check(raw(&out,"anull","0"),0.0,1.25);
    }
}
