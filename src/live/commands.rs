//! Распознаём команды в словах ASR с их настоящими метками, не в сообщениях чата.
use crate::subs::Word;
use regex::Regex;
use std::sync::LazyLock;

struct Token {
    start: f64,
    end: f64,
    value: String,
    stop: bool,
}

fn tokens(words: &[Word]) -> Vec<Token> {
    let mut list = Vec::new();
    for w in words {
        for piece in w.text.split_whitespace() {
            if piece.starts_with('@') || piece.contains('/') || piece.contains("www.") {
                continue;
            }
            for part in piece
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|v| !v.is_empty())
            {
                list.push(Token {
                    start: w.t0,
                    end: w.t1,
                    value: part.to_lowercase().replace('ё', "е"),
                    stop: false,
                });
            }
            if piece.ends_with(['.', '!', '?', '…', ';']) {
                if let Some(last) = list.last_mut() {
                    last.stop = true
                }
            }
        }
    }
    list
}

fn clip_form(value: &str) -> Option<String> {
    static FORM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:за|на|вы|с|от)?кли+п+(?:ать|овать|нуть|ните|ни|ани|аните|ануть|анем|анете|ай|айте|уй|уйте|ируй|ируйте|аем|нем|уем)$|^кли+п+(?:а|у|ом|е|ы|ов|ам|ами|ах|чик(?:а|и|ов)?)?$|^(?:clip+|clipping|clipit)$"
    ).unwrap()
    });
    // Частые ошибки распознавания. Не используем нечёткий поиск коротких слов.
    let normalized = match value {
        "клипанити" | "клипоните" | "клипанете" | "клипанить" | "клипынить" | "клипыныть"
        | "клипыните" | "клипынити" | "клепаните" | "клипонить" | "клипените" | "крепонить"
        | "крепоните" | "клипонити" | "клепоните" | "клепонить" | "клепанить" => {
            "клипаните"
        }
        "клепните" | "клипнить" => "клипните",
        _ => value,
    };
    (normalized.len() <= 48 && FORM.is_match(normalized)).then(|| normalized.to_string())
}

fn denied(list: &[Token], i: usize) -> bool {
    let mut next = list[i].start;
    for w in list[..i].iter().rev().take(6) {
        if w.stop || next - w.end > 1.0 || list[i].start - w.start > 3.5 {
            break;
        }
        if matches!(
            w.value.as_str(),
            "не" | "ни"
                | "нет"
                | "без"
                | "никаких"
                | "хватит"
                | "перестань"
                | "перестаньте"
                | "dont"
                | "don"
                | "never"
                | "no"
                | "not"
        ) {
            return true;
        }
        next = w.start;
    }
    false
}

fn joined(list: &[Token], max: usize) -> Vec<(usize, String)> {
    let mut result = Vec::new();
    let mut form = String::new();
    for (j, w) in list.iter().take(max).enumerate() {
        if j > 0
            && (list[j - 1].stop
                || w.start - list[j - 1].end > 0.34
                || w.start - list[0].start > 1.3)
        {
            break;
        }
        if form.len() + w.value.len() > 48 {
            break;
        }
        form.push_str(&w.value);
        result.push((j + 1, form.clone()));
    }
    result
}

// Нужна пара из действия и объекта. Одни «момент», «нарезка» и «сохрани» не команды.
fn synonym(list: &[Token]) -> Option<(usize, String)> {
    for (n, verb) in joined(list, 3) {
        let objects: &[&str] = match verb.as_str() {
            "сохрани"
            | "сохраните"
            | "запиши"
            | "запишите"
            | "сохраняй"
            | "сохраняйте"
            | "зафиксируй"
            | "зафиксируйте" => &["момент", "моментчик", "хайлайт"],
            "сделай" | "сделайте" | "делай" | "делайте" => {
                &["нарезку", "хайлайт"]
            }
            "save" => &["moment", "highlight"],
            _ => continue,
        };
        let mut p = n;
        while p < list.len()
            && p <= n + 2
            && !list[p - 1].stop
            && list[p].start - list[p - 1].end <= 0.75
            && matches!(
                list[p].value.as_str(),
                "этот" | "эту" | "вот" | "мне" | "пожалуйста" | "the" | "this"
            )
        {
            p += 1;
        }
        if p >= list.len() || list[p - 1].stop || list[p].start - list[p - 1].end > 0.75 {
            continue;
        }
        for (take, obj) in joined(&list[p..], 3) {
            if objects.contains(&obj.as_str()) {
                return Some((p + take, format!("{verb} {obj}")));
            }
        }
    }
    None
}

// В «дайте клип» и «клип скиньте» просят уже готовое видео.
// Ограничиваем поиск своей фразой, чтобы не потерять следующую команду.
fn asks_for_existing(list: &[Token], i: usize, n: usize, word: &str) -> bool {
    static NOUN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:кли+п+(?:а|у|ом|е|ы|ов|ам|ами|ах|чик(?:а|и|ов)?)?|clip+s?)$").unwrap()
    });
    if !NOUN.is_match(word) {
        return false;
    }
    let intent = |s: &str| match s {
        "дай"
        | "дайте"
        | "дайтека"
        | "кинь"
        | "киньте"
        | "скинь"
        | "скиньте"
        | "пришли"
        | "пришлите"
        | "пришлешь"
        | "пришлете"
        | "пришлитека"
        | "покажи"
        | "покажите"
        | "найди"
        | "найдите"
        | "отправь"
        | "отправьте"
        | "перешли"
        | "перешлите"
        | "скидывай"
        | "скидывайте"
        | "скинешь"
        | "скинете"
        | "включи"
        | "включите"
        | "ссылку"
        | "ссылка"
        | "линк"
        | "чужой"
        | "send"
        | "show"
        | "find"
        | "give"
        | "link" => Some(true),
        "делай" | "делайте" | "сделай" | "сделайте" | "создай" | "создайте" | "запиши"
        | "запишите" | "сохрани" | "сохраните" | "make" => Some(false),
        _ => None,
    };
    let boundary = |j: usize| list[j].stop || list[j + 1].start - list[j].end > 0.85;
    for j in (i.saturating_sub(6)..i).rev() {
        if boundary(j) || list[i].start - list[j].start > 2.8 {
            break;
        }
        for (_, v) in joined(&list[j..i], 3) {
            if let Some(existing) = intent(&v) {
                return existing;
            }
        }
        if matches!(list[j].value.as_str(), "а" | "но" | "и" | "теперь") {
            break;
        }
    }
    for j in i + n..(i + n + 4).min(list.len()) {
        if boundary(j - 1)
            || list[j].start - list[i + n - 1].end > 1.8
            || matches!(list[j].value.as_str(), "а" | "но" | "и" | "теперь")
        {
            break;
        }
        for (_, v) in joined(&list[j..], 3) {
            if let Some(existing) = intent(&v) {
                return existing;
            }
        }
    }
    false
}

pub fn detect(words: &[Word]) -> Vec<(f64, String)> {
    let list = tokens(words);
    let mut hits = Vec::new();
    let mut i = 0;
    while i < list.len() {
        if denied(&list, i) {
            i += 1;
            continue;
        }
        // Пробуем длинную форму первой, иначе «клип а ните» станет «клип».
        let result = joined(&list[i..], 6)
            .into_iter()
            .rev()
            .find_map(|(n, s)| clip_form(&s).map(|name| (n, name)))
            .or_else(|| synonym(&list[i..]));
        if let Some((n, word)) = result {
            let after = list.get(i + n).map(|w| w.value.as_str());
            let cancelled = !list[i + n - 1].stop
                && after == Some("не")
                && list.get(i + n + 1).is_some_and(|x| {
                    matches!(
                        x.value.as_str(),
                        "надо"
                            | "нужен"
                            | "нужно"
                            | "делай"
                            | "делайте"
                            | "делать"
                            | "сохраняй"
                            | "сохраняйте"
                    )
                });
            if !cancelled && !asks_for_existing(&list, i, n, &word) {
                hits.push((list[i].start, word))
            }
            i += n;
        } else {
            i += 1;
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    fn phrase(s: &str) -> Vec<Word> {
        s.split_whitespace()
            .enumerate()
            .map(|(i, w)| Word {
                alignment: None,
                t0: i as f64 * 0.24,
                t1: i as f64 * 0.24 + 0.20,
                text: w.into(),
            })
            .collect()
    }
    #[test]
    fn distinguishes_asking_for_an_existing_clip_from_making_one() {
        for s in [
            "Я проебал. Дайте клип, дайте клип.",
            "дай мне этот клип",
            "скиньте, пожалуйста, клип",
            "пришли ссылку на клип",
            "клип скиньте в чат",
            "покажите мне его клип",
            "найдите вчерашний клип",
            "дай те клип",
            "ски нь те клипчик",
            "send me the clip",
        ] {
            assert!(detect(&phrase(s)).is_empty(), "{s}");
        }
        for s in [
            "клип сделайте",
            "сделайте клип и скиньте мне",
            "дайте я покажу. Клипаните!",
            "дайте клип. Сделайте клип",
            "скиньте клип и клипаните",
            "сделайте мне клип",
            "клип!",
        ] {
            assert_eq!(detect(&phrase(s)).len(), 1, "{s}");
        }
    }

    #[test]
    fn split_variants() {
        for s in [
            "кли па ни те",
            "к ли п а ни те",
            "клипы, нить",
            "крепонить",
            "кре по нить",
            "кли по ни ти",
            "к ли пани те",
            "кли паните",
            "клип а ните",
            "кли поните",
            "клипани те",
            "клепаните",
        ] {
            assert_eq!(detect(&phrase(s)), vec![(0.0, "клипаните".into())], "{s}")
        }
        let mut separate = phrase("кли паните");
        separate[1].t0 = 2.0;
        assert!(detect(&separate).is_empty());
        assert_eq!(
            detect(&phrase("Делайте клип!"))[0],
            (0.24, "клип".to_owned())
        );
    }
    #[test]
    fn explicit_requests() {
        for s in [
            "сохрани этот момент",
            "сохраните мне момент",
            "сохра ни мо мент",
            "запиши момент",
            "зафиксируйте момент",
            "сделайте нарезку",
            "сделай хайлайт",
            "заклипуйте",
            "за клипуй",
            "save this moment",
        ] {
            assert_eq!(detect(&phrase(s)).len(), 1, "{s}");
        }
        for s in [
            "вырежи этот фрагмент",
            "ВЫРЕЖИ этот фрагмент!",
            "вы режи этот фраг мент",
            "вырежьте фрагмент",
            "вырежи момент",
            "вот момент",
            "сохраняйте игру",
            "сделай это",
            "не надо пожалуйста делать клип",
            "не кли па ните",
            "клип не нужен",
            "сохрани не этот момент",
            "клип не надо",
            "клип не делайте",
            "не делайте нарезку",
            "клипмейкер",
            "клиника",
            "прилип",
            "клипса",
        ] {
            assert!(detect(&phrase(s)).is_empty(), "{s}")
        }
    }
}
