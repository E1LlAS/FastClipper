//! Bound a language model's enthusiasm for nonverbal noise, promos and cut-off sentences.
//! These checks affect only the words, never the independent visual assessment.
use super::Review;
use std::collections::HashSet;
pub(super) fn guard(text: &str, r: &mut Review) {
    let raw = text.trim().to_lowercase();
    let words: Vec<&str> = raw
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let unique = words.iter().copied().collect::<HashSet<_>>();
    let information = unique
        .iter()
        .filter(|w| {
            !matches!(
                **w,
                "ну" | "это"
                    | "так"
                    | "тут"
                    | "там"
                    | "типа"
                    | "что"
                    | "как"
                    | "оно"
                    | "вот"
                    | "the"
                    | "and"
                    | "yeah"
                    | "wow"
                    | "music"
                    | "музыка"
                    | "аплодисменты"
                    | "смех"
            ) && w.chars().collect::<HashSet<_>>().len() >= 3
        })
        .count();
    let promo = [
        "промокод",
        "скидк",
        "подписывай",
        "ссылк",
        "promo code",
        "subscribe",
        "discount",
        "link in",
    ]
    .iter()
    .filter(|s| raw.contains(**s))
    .count()
        >= 2;
    let setup = [
        "проверка микрофона",
        "проверка звука",
        "тест микрофона",
        "mic check",
        "testing the mic",
    ]
    .iter()
    .any(|s| raw.contains(s));
    if information == 0
        || (unique.len() <= 2 && words.len() > 4)
        || (words.len() > 10 && unique.len() * 5 < words.len())
        || ((promo || setup) && words.len() <= 35)
    {
        r.marks[0] = 0;
        r.marks[1] = 0;
        r.evidence = if promo {
            crate::t("Рекламный призыв без отдельного события.")
        } else if setup {
            crate::t("Проверка звука.")
        } else {
            crate::t("В речи не хватило слов, чтобы понять событие.")
        }
        .into();
    } else if raw.ends_with('…') || raw.ends_with("...") {
        r.marks[3] = r.marks[3].min(1);
        r.marks[1] = r.marks[1].min(1);
    }
}
