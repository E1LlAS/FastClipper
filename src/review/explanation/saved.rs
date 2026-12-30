//! Read only the detector's known formats. Never re-score a saved clip or
//! run arbitrary prose, a title or a voice command through the UI dictionary.
use crate::{i18n, t};
use regex::Regex;
use std::sync::LazyLock;

// Russian and English observations already on disk, display text, score row.
const METRICS: &[(&str, &str, &str, &str)] = &[
    (
        "участников чата {}",
        "chatters {}",
        "Участников чата — {}.",
        "",
    ),
    (
        "активность ×{}",
        "activity ×{}",
        "Активность чата — {}× от обычной.",
        "",
    ),
    ("реакции {} %", "reactions {}%", "Доля реакций — {}%.", ""),
    (
        "громкость +{} дБ",
        "volume +{} dB",
        "Громкость выше обычной на {} дБ.",
        "",
    ),
    (
        "активных секунд {}",
        "active seconds {}",
        "Общее время повышенной громкости — {} с.",
        "",
    ),
    (
        "голосов зрителей {}",
        "viewer votes {}",
        "Голосов зрителей за момент — {votes}.",
        "",
    ),
    (
        "клипов зрителей {}",
        "viewer clips {}",
        "Клипов зрителей — {}.",
        "",
    ),
    (
        "повторов звука рядом {}",
        "nearby sound repeats {}",
        "Повторов звука рядом — {}.",
        "",
    ),
    (
        "частота склеек ×{}",
        "cut rate ×{}",
        "Частота склеек — {}× от обычной.",
        "",
    ),
    (
        "Движение в области чата ×{}",
        "Motion in the chat area ×{}",
        "Движение в области чата — {}× от обычного.",
        "",
    ),
    // score_ready_clip and earlier ranking passes saved only Russian text.
    ("просмотры {}", "", "Просмотры — {}.", "Просмотры"),
    (
        "набирает около {} в час с поправкой на возраст",
        "",
        "С учётом возраста клипа — около {} в час.",
        "Темп набора просмотров",
    ),
    ("длина {} с", "", "Длина клипа — {} с.", "Длина"),
    (
        "перепад громкости {} дБ",
        "",
        "Перепад громкости — {} дБ.",
        "Перепад громкости",
    ),
    (
        "устойчивый подъём звука ({} с)",
        "",
        "Подъём звука длился {} с.",
        "Устойчивый подъём звука",
    ),
    (
        "чат ускорился в {} раза",
        "",
        "Активность чата — {}× от обычной.",
        "Чат",
    ),
    (
        "реакции в чате {}%",
        "",
        "Доля реакций — {}%.",
        "Реакции в чате",
    ),
    (
        "звук громче обычного на {} дБ",
        "",
        "Громкость выше обычной на {} дБ.",
        "Громкость",
    ),
    (
        "склейки чаще обычного в {} раза",
        "",
        "Частота склеек — {}× от обычной.",
        "Частота склеек",
    ),
];

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn number(s: &str) -> Option<String> {
    let (a, b) = s.split_once('.').unwrap_or((s, "0"));
    if !digits(a) || !digits(b) {
        return None;
    }
    Some(if b == "0" {
        a.to_owned()
    } else if i18n::english() {
        s.to_owned()
    } else {
        s.replace('.', ",")
    })
}

fn label(raw: &str, keys: &[&'static str]) -> Option<&'static str> {
    keys.iter()
        .copied()
        .find(|&k| raw == k || raw == i18n::english_label(k))
        .map(t)
}

fn metric(s: &str) -> Option<(String, &'static str)> {
    METRICS.iter().find_map(|&(ru, en, fact, row)| {
        let value = [ru, en].iter().find_map(|pattern| {
            let (start, end) = pattern.split_once("{}")?;
            number(s.strip_prefix(start)?.strip_suffix(end)?)
        })?;
        let fact = if fact == "Активность чата — {}× от обычной."
            && value.replace(',', ".").parse::<f64>().ok()? > 1.
        {
            let n = value.parse::<u64>().unwrap_or(2);
            if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
                "Активность чата выросла в {} раза."
            } else {
                "Активность чата выросла в {} раз."
            }
        } else {
            fact
        };
        // Zero points can also mean missing samples or no qualifying run.
        let message = if value == "0"
            && matches!(row, "Устойчивый подъём звука" | "Перепад громкости")
        {
            String::new()
        } else {
            t(fact).replace("{}", &value).replace("{votes}", &value)
        };
        Some((message, row))
    })
}

// Movies and on-screen chat compare two alternatives. Never add those
// scores together or describe motion in a rectangle as viewer messages.
fn comparison(part: &str) -> Option<(String, Vec<String>)> {
    static MOVIE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"^(?:Монтаж|Editing) ([0-9]+), (?:другие сигналы|other signals) ([0-9]+)",
        r"\. (?:Взята большая оценка|Higher score used) · ([0-9]+)",
        r"(?: \+ ([0-9]+) (?:за совпадение с частыми склейками|for coinciding with rapid cuts))?",
        r"( · (?:максимум 100|capped at 100))?$"
    )).unwrap()
    });
    static SCREEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"^((?:Движение в области чата|Motion in the chat area) ×[0-9.]+) · ([0-9]+), ",
        r"(?:другие сигналы|other signals) ([0-9]+)\. (?:Взята большая оценка|Higher score used)$"
    )).unwrap()
    });
    static CUTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:Частота склеек|Cut rate) ×([0-9.]+) · ([0-9]+) ",
            r"(?:из 100\. Учитывался только монтаж\.|out of 100\. Only editing was scored\.)$"
        ))
        .unwrap()
    });
    if let Some(c) = CUTS.captures(part) {
        let fact = crate::tf!("Частота склеек — {}× от обычной.", number(&c[1])?);
        let row = format!("{} — {}", t("Монтаж"), crate::tf!("{} из {}", &c[2], 100));
        return Some((fact, vec![row]));
    }
    if let Some(c) = MOVIE.captures(part) {
        let mut rows = vec![
            format!("{} — {}", t("Монтаж"), &c[1]),
            format!("{} — {}", t("Другие сигналы"), &c[2]),
            format!("{} — {}", t("Выбрана большая оценка"), &c[3]),
        ];
        if let Some(bonus) = c.get(4) {
            rows.push(format!(
                "{} — +{}",
                t("Бонус за частые склейки"),
                bonus.as_str()
            ));
        }
        if c.get(5).is_some() {
            rows.push(t("С учётом ограничения в 100 баллов").into());
        }
        return Some((String::new(), rows));
    }
    let c = SCREEN.captures(part)?;
    Some((
        metric(&c[1])?.0,
        vec![
            format!("{} — {}", t("Движение в области чата"), &c[2]),
            format!("{} — {}", t("Другие сигналы"), &c[3]),
            t("Выбрана большая оценка").into(),
        ],
    ))
}

// The component amounts were already weighted and rounded for display.
// The stored total (after rounding or capping) is authoritative.
fn contributions(head: &str) -> Option<Vec<String>> {
    const SIGNALS: &[&str] = &[
        "Чат",
        "Чат и реакции",
        "Голос",
        "аплодисменты",
        "возгласы зрителей",
        "Голос и аплодисменты",
        "Голос и возгласы",
        "Громкость",
        "Метки чата",
        "Клипы зрителей",
        "Метки и клипы зрителей",
        "Голосовая команда",
    ];
    let (parts, total) = if let Some((parts, score)) = head.split_once(" ≈ ") {
        if !digits(score) {
            return None;
        }
        let title = if parts.split(" + ").any(|p| !p.ends_with(".0")) {
            t("После округления")
        } else {
            t("Всего баллов")
        };
        (parts, format!("{title} — {score}"))
    } else {
        let parts = head
            .strip_suffix(" · максимум 100")
            .or_else(|| head.strip_suffix(" · capped at 100"))?;
        (parts, t("С учётом ограничения в 100 баллов").to_owned())
    };
    let mut rows = vec![];
    for part in parts.split(" + ") {
        let (key, value) = part.rsplit_once(' ')?;
        rows.push(format!("{} — {}", label(key, SIGNALS)?, number(value)?));
    }
    rows.push(total);
    Some(rows)
}

/// Return observations and optional point rows. Reject the whole conversion
/// if any field is unfamiliar, so an imported note can never get truncated.
pub(super) fn explain(raw: &str) -> Option<(String, String)> {
    let mut facts = vec![];
    let mut rows = vec![];
    let mut final_rows = vec![];
    let spoken = raw
        .strip_prefix("Голосовая команда «")
        .and_then(|s| s.rsplit_once("». "))
        .or_else(|| {
            raw.strip_prefix("Voice command “")
                .and_then(|s| s.rsplit_once("”. "))
        });
    let mut raw = raw;
    if let Some((word, rest)) = spoken {
        facts.push(format!("{} «{word}».", t("Голосовая команда")));
        raw = rest;
    }
    for part in raw.split("; ") {
        if let Some(items) = contributions(part) {
            rows.extend(items);
        } else if part == "Сигналы не добавили баллов" || part == "The signals earned no points"
        {
            rows.push(t("Сигналы не добавили баллов.").to_owned());
        } else if part.contains("другие сигналы")
            || part.contains("other signals")
            || part.starts_with("Частота склеек ×")
            || part.starts_with("Cut rate ×")
        {
            let (fact, summary) = comparison(part)?;
            if !fact.is_empty() {
                facts.push(fact);
            }
            final_rows = summary;
        } else if let Some((seconds, db)) = part.split_once(" заметных секунд в окне 7 с, перепад ")
        {
            if !digits(seconds) {
                return None;
            }
            facts.push(crate::tf!("Заметных секунд из семи — {}.", seconds));
            facts.push(crate::tf!(
                "Перепад громкости — {} дБ.",
                number(db.strip_suffix(" дБ")?)?
            ));
        } else if let Some((key, points)) = part.rsplit_once(": ") {
            let points = if let Some(p) = points.strip_suffix(". Взята большая оценка")
            {
                final_rows.push(t("Выбрана большая оценка").to_owned());
                p
            } else {
                points
            };
            let (got, max) = points.split_once(" из ")?;
            if !digits(got) || !digits(max) {
                return None;
            }
            let title = match key {
                "своё название" => "Своё название",
                "за звук" => "Звук",
                "вместе с чатом" => "Вместе с чатом",
                "чат и звук совпали" | "совпадение со звуком" => {
                    "Совпадение со звуком"
                }
                "звук и монтаж совпали" => "Звук и монтаж совпали",
                _ => {
                    let (message, row) = metric(key)?;
                    if row.is_empty() {
                        return None;
                    }
                    if !message.is_empty() {
                        facts.push(message);
                    }
                    row
                }
            };
            rows.push(format!(
                "{} — {}",
                t(title),
                crate::tf!("{} из {}", got, max)
            ));
        } else {
            let mut fields = part.split(" · ");
            while let Some(field) = fields.next() {
                let message = match field {
                    "нет данных чата" | "No chat data" => {
                        t("Нет данных чата.").to_owned()
                    }
                    "чат недоступен" => t("Чат недоступен.").to_owned(),
                    "голосовая команда" | "voice command" if spoken.is_some() => {
                        continue;
                    }
                    "YAMNet" => {
                        let sounds = fields
                            .next()?
                            .split(", ")
                            .map(|s| {
                                label(
                                    s,
                                    &[
                                        "речь",
                                        "смех",
                                        "крик",
                                        "резкий вдох",
                                        "аплодисменты",
                                        "возгласы зрителей",
                                        "музыка",
                                        "громкие эффекты",
                                        "фоновый шум",
                                    ],
                                )
                            })
                            .collect::<Option<Vec<_>>>()?;
                        format!("YAMNet · {}.", sounds.join(", "))
                    }
                    _ => {
                        if let Some(text) = label(
                            field,
                            &[
                                "возможен фоновый звук",
                                "выраженных сигналов нет",
                                "голосовая команда",
                            ],
                        ) {
                            format!("{text}.")
                        } else {
                            metric(field)?.0
                        }
                    }
                };
                facts.push(message);
            }
        }
    }
    rows.extend(final_rows);
    (!facts.is_empty()).then(|| (facts.join("\n"), rows.join("\n")))
}
