//! Explanations use the saved assessment, never today's detector settings.
use super::{Clip, NAME, Review, rubric};
use crate::{score, t};
mod saved;

impl Review {
    pub(crate) fn breakdown(&self) -> String {
        let channel = |speech: bool, marks: [u8; 5]| {
            let [a, b, c, d, e] = marks;
            let scale = self.scale;
            let mut rows = if self.legacy() {
                crate::tf!(
                    "Событие {a}/{scale} · Развязка {b}/{scale} · Контекст {c}/{scale}\nЗавершённость {d}/{scale} · Темп {e}/{scale}"
                )
            } else {
                let main = if speech { t("Речь") } else { t("Кадры") };
                crate::tf!(
                    "{main} · Событие {a}/{scale} · Развязка {b}/{scale}\nКонтекст {c}/{scale} · Завершённость {d}/{scale} · Темп {e}/{scale}"
                )
            };
            // Report the cap only when it actually reduced this channel's score.
            if let Some((weighted, points, criterion)) = rubric::tally(marks, scale) {
                let total = t("Сумма с учётом весов");
                if weighted > points {
                    let limit = t("Предел по критерию");
                    let criterion = t(criterion);
                    rows.push_str(&format!(
                        "\n{total} — {weighted}. {limit} «{criterion}» — {points}."
                    ));
                } else if self.legacy() {
                    let sum = rubric::weighted_sum(marks);
                    let exact = (f64::from(sum) / f64::from(scale)).to_string();
                    let value = if crate::i18n::english() { exact } else { exact.replace('.', ",") };
                    rows.push_str(&format!("\n{total} — {value}"));
                    if sum % i32::from(scale) != 0 {
                        rows.push_str(&format!(" ≈ {points}"));
                    }
                }
            }
            rows
        };
        let main = channel(self.from_speech, self.marks);
        if self.legacy() {
            return main;
        }
        let mut result = format!("{}\n\n{main}", self.inputs());
        if let Some(other) = self.other_marks {
            result.push_str("\n\n");
            result.push_str(&channel(!self.from_speech, other));
        }
        result
    }
}

impl Clip {
    pub(crate) fn primary_rating(&self) -> Option<i32> {
        (self.score > 0 || !self.why.trim().is_empty()).then_some(self.score)
    }

    pub(crate) fn score_origin(&self) -> &'static str {
        if self.neural_review.is_some() {
            t("Оценка ИИ")
        } else {
            t("Первичная")
        }
    }

    /// Keep the neutral source separate from the coloured value. A queued
    /// review never changes which score the user is looking at.
    pub(crate) fn score_caption(&self, pending: bool) -> (&'static str, Option<i32>) {
        let Some(points) = self.displayed_rating() else {
            return (if pending { t("ИИ…") } else { "" }, None);
        };
        let label = match (pending, self.neural_review.is_some()) {
            (true, false) => t("Первичная…"),
            (true, true) => t("Оценка ИИ…"),
            _ => self.score_origin(),
        };
        (label, Some(points))
    }

    pub(crate) fn primary_context(&self) -> String {
        if self.edited() {
            t("Первичная оценка до монтажа").into()
        } else if self.source.trim().is_empty() {
            t("Первичная оценка").into()
        } else {
            format!("{} · {}", t("Первичная оценка"), t(&self.source))
        }
    }

    pub(crate) fn rating_context(&self) -> String {
        match &self.neural_review {
            Some(r) if r.legacy() => t("Оценка ИИ по прежней шкале").into(),
            Some(_) => format!("{} · {NAME}", t("Оценка ИИ")),
            None => self.primary_context(),
        }
    }

    pub(crate) fn primary_reason(&self) -> String {
        self.primary_breakdown().0
    }

    pub(crate) fn primary_breakdown(&self) -> (String, String) {
        let why = self.why.trim();
        if !why.is_empty() {
            let audio = (self.score > 0)
                .then(|| score::sound_only_details(why))
                .flatten();
            let raw = audio.as_deref().unwrap_or(why);
            let (mut facts, rows) =
                saved::explain(raw).unwrap_or_else(|| (raw.to_owned(), String::new()));
            if audio.is_some() {
                facts = format!("{}\n{facts}", t(score::AUDIO_ONLY_EXPLANATION));
            }
            return (facts, rows);
        }
        // These are facts about the clip, not evidence that a particular
        // number of points was awarded for marks, views or a trigger.
        let mut saved = Vec::new();
        if let Some(votes) = self
            .rest
            .get("viewer_votes")
            .and_then(|v| v.as_u64())
            .filter(|&v| v > 0)
        {
            saved.push(crate::tf!("Голосов зрителей за момент — {votes}."));
        } else if self.rest.get("viewer_mark").and_then(|v| v.as_bool()) == Some(true) {
            saved.push(t("Зрители отметили этот момент в чате.").to_owned());
        }
        if let Some(trigger) = self
            .rest
            .get("moment_trigger")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            saved.push(crate::tf!("Сигнал для сохранения — «{trigger}»."));
        }
        if self.source == "Клип зрителей"
            && let Some(views) = self.rest.get("views").and_then(|v| v.as_u64())
        {
            saved.push(crate::tf!("Просмотры — {}", views));
        }
        saved.push(t("Разбивка по баллам не сохранилась.").to_owned());
        (saved.join("\n"), String::new())
    }

    pub(crate) fn rating_question(&self) -> String {
        let points = self.rating();
        crate::tf!("Почему {points} из 100?")
    }

    /// Short enough for the card tooltip. The click popup keeps every detail.
    pub(crate) fn rating_hint(&self) -> String {
        if self.displayed_rating().is_none() {
            return t("Без оценки").into();
        }
        let (context, details) = match &self.neural_review {
            // Older reviews only have one set of marks. Show the five
            // saved fractions so the reason for the score is visible.
            Some(r) if r.legacy() => (
                format!("{}\n{}", self.rating_context(), r.breakdown()),
                r.evidence().to_owned(),
            ),
            Some(r) => {
                let channel = if r.other_marks.is_some() {
                    t("Кадры и речь")
                } else if r.from_speech {
                    t("Речь")
                } else {
                    t("Кадры")
                };
                (self.rating_context(), format!("{channel} · {}", r.evidence()))
            }
            None => (self.rating_context(), self.primary_reason()),
        };
        let brief = if let Some((end, _)) = details.char_indices().nth(220) {
            format!("{}…", details[..end].trim_end())
        } else {
            details
        };
        format!("{}\n{context}\n{brief}", self.rating_question())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::{Signals, Weights};
    use serde_json::json;

    #[test]
    fn saved_contributions_match_the_primary_score_and_survive_a_round_trip() {
        let signal = Signals {
            users: 10,
            ratio: 5.,
            reactions: 0.55,
            db: 14.,
            density: 4,
            ..Default::default()
        };
        let (score, why) = signal.rated(&Weights::default());
        assert_eq!(score, 81);
        assert!(
            why.contains("Чат и реакции 71.6 + Громкость 9.6 ≈ 81"),
            "{why}"
        );
        let original = Clip {
            source: "Запись стрима".into(),
            score,
            why,
            ..Default::default()
        };
        let clip: Clip = serde_json::from_slice(&serde_json::to_vec(&original).unwrap()).unwrap();
        let hint = clip.rating_hint();
        assert!(hint.starts_with("Почему 81 из 100?\nПервичная оценка · Запись стрима"));
        assert!(hint.contains("в 5 раз.") && hint.contains("14 дБ") && hint.contains("55%"));
        assert!(!hint.contains("71.6") && !hint.contains('≈'));
        let rows = clip.primary_breakdown().1;
        assert_eq!(
            rows,
            "Чат и реакции — 71,6\nГромкость — 9,6\nПосле округления — 81"
        );
        assert_eq!(clip.score_caption(false), ("Первичная", Some(81)));
        assert_eq!(clip.score_caption(true), ("Первичная…", Some(81)));
        assert!(clip.neural_review.is_none());
        let (quiet, muted) = signal.rated(&Weights {
            volume: 0,
            ..Default::default()
        });
        assert_eq!(quiet, 72);
        assert!(!muted.contains("Громкость 9.6"));
        assert_eq!(clip.primary_breakdown().1, rows);
    }

    #[test]
    fn old_marked_clip_gets_facts_without_assigning_invented_points_to_the_mark() {
        let mut clip: Clip = serde_json::from_value(json!({
            "source": "Редактор", "score": 89, "why": "  ", "viewer_mark": true,
        }))
        .unwrap();
        let hint = clip.rating_hint();
        assert!(hint.contains("Почему 89 из 100?") && hint.contains("до монтажа"));
        assert!(hint.contains("отметили") && hint.contains("не сохранилась"));
        assert!(!hint.contains("нейросеть") && !hint.contains("Оценка ИИ"));
        clip.rest.insert("viewer_votes".into(), 5.into());
        assert!(
            clip.primary_reason()
                .contains("Голосов зрителей за момент — 5")
        );
        clip.rest.clear();
        assert_eq!(clip.primary_reason(), "Разбивка по баллам не сохранилась.");
    }

    #[test]
    fn zero_missing_and_audio_only_scores_are_distinct() {
        let mut clip = Clip {
            source: "Файл".into(),
            ..Default::default()
        };
        assert_eq!(clip.score_caption(true), ("ИИ…", None));
        assert_eq!(clip.score_caption(false), ("", None));
        assert_eq!(clip.rating_hint(), "Без оценки");
        clip.why = "выраженных сигналов нет".into();
        assert_eq!(clip.score_caption(false), ("Первичная", Some(0)));
        assert!(clip.rating_hint().contains("Почему 0 из 100?"));
        (clip.score, clip.why) = score::score_moment(0., 0., 14., false, true);
        assert_eq!(clip.score_caption(false), ("Первичная", Some(43)));
        let hint = clip.rating_hint();
        assert!(hint.contains("14 дБ") && hint.contains(score::AUDIO_ONLY_EXPLANATION));
        clip.rest.insert("slice_batch".into(), "preset".into());
        assert_eq!(clip.score_caption(false), ("", None));
    }

    #[test]
    fn viewer_clip_breakdown_preserves_counts_and_distinct_scoring_rules() {
        let (score, why) = score::score_ready_clip(500, 3., 25., "Финиш", "Гонки", &[]);
        let clip = Clip {
            source: "Клип зрителей".into(),
            score,
            why,
            ..Default::default()
        };
        let (facts, rows) = clip.primary_breakdown();
        assert!(facts.contains("Просмотры — 500") && facts.contains("Длина клипа — 25 с"));
        assert!(rows.contains("Своё название — 5 из 5") && rows.lines().count() == 6);
        assert!(
            clip.rating_hint()
                .contains("Первичная оценка · Клип зрителей")
        );
        let before = score::weak_points(&clip.why);
        crate::i18n::set(crate::i18n::Language::En);
        let english = clip.primary_breakdown();
        let hint = clip.rating_hint();
        crate::i18n::set(crate::i18n::Language::Ru);
        assert!(english.0.contains("Views · 500") && english.0.contains("100 per hour"));
        assert!(english.1.contains("Distinct title — 5 out of 5"));
        assert!(hint.contains("Initial score · Viewer clip") && !hint.contains("out of 25"));
        assert_eq!(score::weak_points(&clip.why), before);
    }

    #[test]
    fn ai_breakdown_keeps_both_channels_and_a_real_cap_separate_from_primary() {
        let mut clip: Clip = serde_json::from_value(json!({
            "score": 89, "why": "громкость +18 дБ",
            "neural_review": {
                "scale": 10, "marks": [10,10,10,10,10], "other_marks": [0,10,10,10,10],
                "speech": true, "from_speech": true, "frames": 10,
                "evidence": "Гонщик первым пересекает финиш."
            }
        }))
        .unwrap();
        assert_eq!(clip.primary_rating(), Some(89));
        assert_eq!(clip.score_caption(false), ("Оценка ИИ", Some(89)));
        assert_eq!(clip.score_caption(true), ("Оценка ИИ…", Some(89)));
        let hint = clip.rating_hint();
        assert!(hint.contains("Гонщик") && hint.contains("Кадры и речь") && !hint.contains("85%"));
        assert!(!hint.contains("громкость") && !hint.contains("Первичная"));
        let breakdown = clip.neural_review.as_ref().unwrap().breakdown();
        assert!(breakdown.contains("Речь 100 × 85% + Кадры 24 × 15%"));
        assert!(breakdown.contains("Кадры · Событие 0/10"));
        assert!(
            breakdown.contains("Сумма с учётом весов — 65. Предел по критерию «Событие» — 24.")
        );
        clip.why.clear();
        clip.score = 0;
        assert_eq!(clip.primary_rating(), None);
        assert!(clip.rating_hint().contains("Оценка ИИ"));
    }

    #[test]
    fn english_labels_translate_the_explanation_but_leave_the_saved_observation_intact() {
        let clip = Clip {
            score: 73,
            why: "Custom evidence".into(),
            ..Default::default()
        };
        crate::i18n::set(crate::i18n::Language::En);
        let caption = clip.score_caption(false);
        let hint = clip.rating_hint();
        crate::i18n::set(crate::i18n::Language::Ru);
        assert_eq!(caption, ("Initial", Some(73)));
        assert_eq!(hint, "Why 73 out of 100?\nInitial score\nCustom evidence");
    }

    #[test]
    fn saved_signals_can_change_language_and_show_the_limit_without_changing_the_total() {
        let signal = Signals {
            users: 20,
            ratio: 7.,
            reactions: 0.9,
            marks: 5,
            clips: 3,
            db: 21.,
            ..Default::default()
        };
        crate::i18n::set(crate::i18n::Language::En);
        let (score, why) = signal.rated(&Weights::default());
        crate::i18n::set(crate::i18n::Language::Ru);
        let clip = Clip {
            score,
            why,
            ..Default::default()
        };
        let (facts, rows) = clip.primary_breakdown();
        assert_eq!(score, 100);
        assert!(facts.contains("Участников чата — 20"));
        assert!(facts.contains("Голосов зрителей за момент — 5."));
        assert!(rows.contains("Метки и клипы зрителей") && rows.contains("ограничения в 100"));
        assert!(!rows.contains("округления") && !clip.rating_hint().contains("capped"));
    }

    #[test]
    fn an_unknown_or_partial_note_is_never_translated_as_a_scoring_template() {
        let clip = Clip {
            score: 80,
            why: "громкость +19 дБ · Настройки; Название".into(),
            ..Default::default()
        };
        crate::i18n::set(crate::i18n::Language::En);
        let (facts, rows) = clip.primary_breakdown();
        let spoken = saved::explain(
            "Голосовая команда «Настройки». Голосовая команда 80.0 ≈ 80; голосовая команда",
        );
        crate::i18n::set(crate::i18n::Language::Ru);
        assert_eq!(facts, clip.why);
        assert!(rows.is_empty());
        assert_eq!(spoken.unwrap().0, "Voice command «Настройки».");
    }

    #[test]
    fn older_audio_and_comparisons_keep_their_own_denominators_and_evidence() {
        let old = "за звук: 63 из 74; 7 заметных секунд в окне 7 с, перепад 27 дБ";
        let (facts, rows) = saved::explain(old).unwrap();
        assert!(facts.contains("27 дБ") && rows.contains("63 из 74"));
        let movie = "Монтаж 42, другие сигналы 35. Взята большая оценка · 42 + 10 за совпадение с частыми склейками; частота склеек ×2.4; Громкость 35.0 ≈ 35; громкость +17 дБ";
        let (facts, rows) = saved::explain(movie).unwrap();
        assert!(facts.contains("2,4×") && facts.contains("17 дБ") && !facts.contains("42"));
        assert!(rows.contains("Выбрана большая оценка — 42") && rows.contains("+10"));
        let screen = "Движение в области чата ×3.5 · 70, другие сигналы 12. Взята большая оценка; Громкость 12.0 ≈ 12; громкость +9 дБ";
        let (facts, rows) = saved::explain(screen).unwrap();
        assert!(facts.contains("Движение") && !facts.contains("Участников") && rows.contains("70"));
        let (facts, rows) =
            saved::explain("Cut rate ×2.5 · 100 out of 100. Only editing was scored.").unwrap();
        assert!(facts.contains("Частота склеек") && rows.contains("100 из 100"));
    }
}
