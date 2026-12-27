//! Only the nearest complete lines of the transcript can add time. The model
//! chooses a side, never a timestamp, a file or an action outside this clip.
use crate::{review::ClipEdge, subs::Word};

const MAX_SILENCE: f64 = 5.0;

#[derive(Debug)]
struct Line {
    start: f64,
    end: f64,
    text: String,
}

fn lines(words: &[Word]) -> Vec<Line> {
    let mut list: Vec<Line> = Vec::new();
    for w in words {
        if let Some(line) = list.last_mut()
            && !super::terminal(&line.text)
            && w.t0 - line.end < 0.7
        {
            line.end = line.end.max(w.t1);
            line.text.push(' ');
            line.text.push_str(w.text.trim());
        } else {
            list.push(Line {
                start: w.t0,
                end: w.t1,
                text: w.text.trim().to_owned(),
            });
        }
    }
    list
}

fn valid_word(w: &Word) -> bool {
    w.t0.is_finite()
        && w.t1.is_finite()
        && w.t0 >= 0.
        && w.t1 > w.t0
        && w.text.chars().any(|c| c.is_alphanumeric())
}

/// Word timings, including partially recognized lines, remain in memory.
/// Return the transcript of the chosen cut so scoring need not transcribe it again.
pub(super) fn select(
    words: &mut Vec<Word>,
    cut: (u64, u64),
    limits: (u64, u64),
    judge: impl FnOnce([&str; 4]) -> ClipEdge,
) -> ((u64, u64), Option<String>) {
    words.retain(valid_word);
    words.sort_by(|a, b| a.t0.total_cmp(&b.t0));
    let (min, max) = limits;
    let (mut start, mut end) = super::phrase_bounds(words, cut.0, cut.1, min, max);
    let list = lines(words);
    let hi = list.partition_point(|l| l.start < end as f64);
    let lo = list[..hi]
        .iter()
        .position(|l| l.end > start as f64)
        .unwrap_or(hi);
    if lo < hi {
        let first = &list[lo];
        let last = &list[hi - 1];
        let left = lo.checked_sub(1).map(|k| &list[k]).filter(|l| {
            l.start >= min as f64 && l.start < start as f64 && first.start - l.end <= MAX_SILENCE
        });
        let right = list.get(hi).filter(|l| {
            l.end <= max as f64 && l.end > end as f64 && l.start - last.end <= MAX_SILENCE
        });
        let before = left.map_or("", |l| l.text.as_str());
        let after = right.map_or("", |l| l.text.as_str());
        if left.is_some() || right.is_some() {
            // Only compare the two lines touching a particular boundary.
            // A long conversation in the middle must not affect either pair.
            let side = judge([before, &first.text, &last.text, after]);
            if let Some(line) = left.filter(|_| side == ClipEdge::Start) {
                start = start.min(((line.start - 0.15).floor() as u64).max(min));
            }
            if let Some(line) = right.filter(|_| side == ClipEdge::End) {
                end = end.max(((line.end + 0.25).ceil() as u64).min(max));
            }
        }
    }
    let text = crate::review::spoken_text(
        words
            .iter()
            .filter(|w| w.t0 >= start as f64 && w.t1 <= end as f64)
            .map(|w| w.text.as_str()),
    );
    ((start, end), (!text.is_empty()).then_some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(t0: f64, text: &str) -> Word {
        Word {
            t0,
            t1: t0 + 0.85,
            text: text.into(),
            alignment: None,
        }
    }
    fn exchange() -> Vec<Word> {
        vec![
            line(0.1, "Чужая тема."),
            line(3.2, "Ты завёл будильник?"),
            line(6.2, "Да, целых три."),
            line(11.25, "Теперь проспал все три!"),
            line(12.8, "Пора на рекламу."),
        ]
    }
    #[test]
    fn one_adjacent_line_can_complete_a_setup_or_payoff_after_a_pause() {
        let (bounds, speech) = select(&mut exchange(), (5, 10), (0, 15), |lines| {
            assert_eq!(
                lines,
                [
                    "Ты завёл будильник?",
                    "Да, целых три.",
                    "Да, целых три.",
                    "Теперь проспал все три!"
                ]
            );
            ClipEdge::End
        });
        assert_eq!(bounds, (5, 13));
        assert_eq!(speech.unwrap(), "Да, целых три. Теперь проспал все три!");
        assert_eq!(
            select(&mut exchange(), (5, 10), (0, 15), |_| ClipEdge::Start).0,
            (3, 10)
        );
        assert_eq!(
            select(&mut exchange(), (5, 10), (0, 15), |_| ClipEdge::Keep).0,
            (5, 10)
        );
    }
    #[test]
    fn distant_incomplete_or_invalid_turns_cannot_add_time() {
        let mut lines = exchange();
        lines[2].t0 = f64::NAN;
        assert_eq!(
            select(&mut lines, (5, 10), (0, 15), |_| panic!()).0,
            (5, 10)
        );
        assert_eq!(
            select(&mut exchange(), (5, 10), (4, 12), |_| panic!()).0,
            (5, 10)
        );
        let mut distant = vec![
            line(4., "Поверишь или нет?"),
            line(14., "И вот такой итог."),
        ];
        assert_eq!(
            select(&mut distant, (3, 8), (2, 16), |_| panic!()).0,
            (3, 8)
        );
        assert_eq!(
            select(&mut exchange(), (5, 10), (0, 11), |_| ClipEdge::End).0,
            (5, 10)
        );
    }
}
