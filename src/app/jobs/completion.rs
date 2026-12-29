//! Keep the cause of an unsuccessful job, including a partial save.
use super::{App, TABS, VIDEO_TAB, friendly};
use crate::engine::{ClipReport, Destination, Outcome};

impl App {
    pub(super) fn show_clip_report(&mut self, report: ClipReport) {
        let tab = match report.destination {
            Destination::Video => VIDEO_TAB,
            Destination::Clips => 0,
        };
        let (text, kind) = message(&report, crate::t(TABS[tab]));
        let link = (report.saved > 0 && !self.shows_new_clips(tab)).then_some((crate::t("Показать клипы"), tab));
        self.pop(text.clone(), kind, link);
        self.status = text;
        self.progress = 0.;
    }
}

fn message(report: &ClipReport, tab: &str) -> (String, u8) {
    let n = report.saved;
    let suffix = || match report.planned {
        Some(total) => crate::tf!(" Сохранено {n} из {total}."),
        None if n > 0 => crate::tf!(" Новых клипов: {n}."),
        None => String::new(),
    };
    match &report.outcome {
        Outcome::AlreadyPresent => (crate::t("Этот клип уже в списке.").into(), 0),
        Outcome::Stopped => (crate::tf!("Остановлено.{}", suffix()), 0),
        Outcome::Failed(reason) => {
            let reason = friendly(crate::diagnostics::redact(reason));
            (format!("{reason}{}", suffix()), 2)
        }
        Outcome::Complete => match report.planned {
            Some(total) if n == total => {
                let noun = crate::app::count_noun(n, [crate::t("часть"), crate::t("части"), crate::t("частей")]);
                (crate::tf!("Нарезка готова · {n} {noun}."), 1)
            }
            Some(total) => (crate::tf!("Сохранено {n} из {total}. Ошибки в журнале."), 2),
            None if n > 0 => {
                let noun = crate::app::count_noun(n, [crate::t("клип"), crate::t("клипа"), crate::t("клипов")]);
                (crate::tf!("Готово · {n} {noun} на вкладке «{tab}»."), 1)
            }
            None => (crate::t("Новых клипов не нашлось. Подробности в журнале работы.").into(), 0),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn totals_use_russian_plural_forms_and_failures_keep_the_action() {
        let mut report = ClipReport {
            destination: Destination::Video,
            saved: 0,
            planned: None,
            outcome: Outcome::Complete,
        };
        for (n, part, clip) in [
            (1, "часть", "клип"),
            (2, "части", "клипа"),
            (5, "частей", "клипов"),
            (11, "частей", "клипов"),
            (14, "частей", "клипов"),
            (21, "часть", "клип"),
            (24, "части", "клипа"),
            (111, "частей", "клипов"),
            (114, "частей", "клипов"),
        ] {
            report.saved = n;
            report.planned = Some(n);
            assert_eq!(
                message(&report, "Видео"),
                (format!("Нарезка готова · {n} {part}."), 1)
            );
            report.planned = None;
            assert!(message(&report, "Видео").0.contains(&format!("{n} {clip} на")));
        }
        report.saved = 0;
        report.outcome = Outcome::Failed("Нарезка: не удалось определить длительность видео".into());
        let (text, kind) = message(&report, "Видео");
        assert!(text.starts_with("Нарезка: ") && !text.contains(" из "));
        assert_eq!(kind, 2);
        report.saved = 2;
        report.planned = Some(3);
        report.outcome = Outcome::Failed("Нарезка: в части 2 нет кадров видео".into());
        let (text, kind) = message(&report, "Видео");
        assert!(text.contains("в части 2") && text.contains("2 из 3"));
        assert_eq!(text.matches("Нарезка").count(), 1);
        assert_eq!(kind, 2);
    }

    #[test]
    fn link_duplicate_network_failure_and_empty_selection_have_distinct_messages() {
        let mut report = ClipReport {
            destination: Destination::Clips,
            saved: 0,
            planned: None,
            outcome: Outcome::AlreadyPresent,
        };
        assert_eq!(message(&report, "Клипы"), ("Этот клип уже в списке.".into(), 0));
        report.outcome = Outcome::Complete;
        assert!(message(&report, "Клипы").0.contains("не нашлось"));
        report.outcome = Outcome::Failed("Плейлист недоступен (403)".into());
        let (text, kind) = message(&report, "Клипы");
        assert!(text.contains("403") && !text.contains("не нашлось"));
        assert_eq!(kind, 2);
        report.saved = 3;
        report.planned = Some(7);
        let text = message(&report, "Клипы").0;
        assert!(text.contains("3 из 7") && text.contains("403"));
        report.outcome = Outcome::Stopped;
        assert!(message(&report, "Клипы").0.contains("3 из 7"));
    }
}
