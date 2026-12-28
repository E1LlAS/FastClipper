//! Sort by the value visible in the list. An empty score stays at the end in both directions.
use super::{Clip, Col, VIDEO_LIST, video};
use std::cmp::Reverse;

pub(super) fn sort(
    clips: &mut [Clip],
    column: Col,
    descending: bool,
    mode: usize,
    duration: impl Fn(&Clip) -> f64,
) {
    // Deriving a duration involves cuts/holds. Versioned titles and case folding
    // can allocate. Both must run only once per row.
    match column {
        Col::Score => clips.sort_by_cached_key(|c| match c.displayed_rating() {
            Some(points) => (false, if descending { !points } else { points }),
            None => (true, 0),
        }),
        Col::Dur => {
            clips.sort_by_cached_key(|c| {
                let seconds = duration(c).max(0.).to_bits();
                if descending { !seconds } else { seconds }
            });
        }
        Col::Title | Col::Login => {
            let text = |c: &Clip| {
                if column == Col::Title {
                    c.library_title().to_lowercase()
                } else {
                    c.login.to_lowercase()
                }
            };
            if descending {
                clips.sort_by_cached_key(|c| Reverse(text(c)));
            } else {
                clips.sort_by_cached_key(text);
            }
        }
        Col::Source => clips.sort_by(|a, b| {
            let source = if mode == VIDEO_LIST {
                video::Filter::display(a).cmp(video::Filter::display(b))
            } else {
                a.source.cmp(&b.source)
            };
            let order = if descending { source.reverse() } else { source };
            order.then_with(|| b.displayed_rating().cmp(&a.displayed_rating()))
        }),
        Col::Created => clips.sort_by(|a, b| {
            if descending {
                b.created.cmp(&a.created)
            } else {
                a.created.cmp(&b.created)
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ids(clips: &[Clip]) -> Vec<&str> {
        clips.iter().map(|c| c.id.as_str()).collect()
    }
    #[test]
    fn zero_from_model_sorts_separately_from_unknown_in_both_directions() {
        let clip = |id: &str, score| Clip {
            id: id.into(),
            score,
            source: "Файл".into(),
            ..Default::default()
        };
        let mut zero = clip("zero", 87);
        zero.neural_review = Some(
            serde_json::from_value(serde_json::json!({
                "marks": [0,0,0,0,0], "scale":10, "frames":9, "evidence":"Пустой кадр", "speech":false
            }))
            .unwrap(),
        );
        let mut clips = [
            clip("empty1", 0),
            zero,
            clip("empty2", 0),
            clip("best", 79),
            clip("other", 45),
        ];
        assert_eq!(clips[1].displayed_rating(), Some(0));
        sort(&mut clips, Col::Score, true, 0, |_| unreachable!());
        assert_eq!(ids(&clips), ["best", "other", "zero", "empty1", "empty2"]);
        sort(&mut clips, Col::Score, false, 0, |_| unreachable!());
        assert_eq!(ids(&clips), ["zero", "other", "best", "empty1", "empty2"]);
        sort(&mut clips, Col::Source, true, 0, |_| unreachable!());
        assert_eq!(ids(&clips), ["best", "other", "zero", "empty1", "empty2"]);
    }

    #[test]
    fn versioned_rows_sort_by_the_title_visible_to_the_user() {
        let mut clips = [
            Clip {
                id: "z".into(),
                title: "Я".into(),
                source: "Редактор".into(),
                files: vec!["clip_edit1.mp4".into()],
                ..Default::default()
            },
            Clip {
                id: "a".into(),
                title: "Дом".into(),
                ..Default::default()
            },
        ];
        sort(&mut clips, Col::Title, false, 0, |_| unreachable!());
        assert_eq!(ids(&clips), ["z", "a"]);
        sort(&mut clips, Col::Title, true, 0, |_| unreachable!());
        assert_eq!(ids(&clips), ["a", "z"]);
    }
}
