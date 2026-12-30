//! The model only supplies observations. One scale is shared by every clip source.
pub(super) const WEIGHTS: [i32; 5] = [35, 25, 15, 15, 10];
pub(super) const SCALE: u8 = 10;
pub(super) const LEGACY: u8 = 4;

// Both the score and its explanation start from the same unrounded sum.
pub(super) fn weighted_sum(marks: [u8; 5]) -> i32 {
    marks.into_iter().zip(WEIGHTS).map(|(v, w)| i32::from(v) * w).sum()
}

// A clip saved by 1.1.1 carries scores out of four. Keep exactly that
// interpretation until a fresh review succeeds, including the old caps.
pub(super) fn points(marks: [u8; 5], scale: u8) -> Option<i32> {
    tally(marks, scale).map(|(_, points, _)| points)
}

/// The last field identifies the cap. Only show it if the total was reduced.
pub(super) fn tally(marks: [u8; 5], scale: u8) -> Option<(i32, i32, &'static str)> {
    if !matches!(scale, LEGACY | SCALE) || marks.iter().any(|&v| v > scale) {
        return None;
    }
    let weighted = weighted_sum(marks);
    let [event, payoff, context, ending, pace] =
        marks.map(|v| i32::from(v) * 100 / i32::from(scale));
    // A neat cut of a loading screen still has no event. A real, quiet, self-contained
    // joke needs neither yelling nor a visible face to get all the points.
    let (ceiling, criterion) = [
        (match event {
            0 => 24,
            1..=25 => 44,
            26..=50 => 74,
            _ => 100,
        }, "Событие"),
        (match payoff {
            0 => 49,
            1..=25 => 64,
            _ => 100,
        }, "Развязка"),
        (match context {
            0 => 54,
            1..=25 => 69,
            _ => 100,
        }, "Контекст"),
        (match ending {
            0 => 59,
            1..=25 => 74,
            _ => 100,
        }, "Завершённость"),
        (if event <= 25 && payoff == 0 { 34 } else { 100 }, "Событие и развязка"),
        (if pace == 0 { 69 } else { 100 }, "Темп"),
    ]
    .into_iter()
    .min_by_key(|&(limit, _)| limit)?;
    let scale = i32::from(scale);
    let rounded = (weighted + scale / 2) / scale;
    Some((rounded, rounded.min(ceiling), criterion))
}

// Keep a self-contained moment strong even if the other channel is quiet.
// Missing evidence is unknown, not a vote of zero.
pub(super) fn combine(stronger: i32, other: i32) -> i32 {
    (85 * stronger + 15 * other + 50) / 100
}

#[cfg(test)]
mod tests {
    fn points(marks: [u8; 5]) -> Option<i32> {
        super::points(marks, super::LEGACY)
    }

    #[test]
    fn fine_scale_keeps_the_anchors_and_orders_intermediate_scores() {
        assert_eq!(super::points([0; 5], 10), Some(0));
        assert_eq!(super::points([5; 5], 10), Some(50));
        assert_eq!(super::points([10; 5], 10), Some(100));
        assert_eq!(super::points([10, 10, 8, 8, 10], 10), Some(94));
        assert_eq!(super::points([11; 5], 10), None);
        assert_eq!(super::points([0; 5], 0), None);
        for mut idx in 0..11usize.pow(5) {
            let marks = std::array::from_fn(|_| {
                let digit = (idx % 11) as u8;
                idx /= 11;
                digit
            });
            let score = super::points(marks, 10).unwrap();
            for i in 0..5 {
                if marks[i] < 10 {
                    let mut next = marks;
                    next[i] += 1;
                    assert!(super::points(next, 10).unwrap() >= score);
                }
            }
        }
    }
    #[test]
    fn quiet_joke_beats_loud_routine_even_with_zero_initial_rating() {
        let joke = points([4, 4, 3, 3, 4]);
        let loud_routine = points([1, 1, 4, 4, 4]);
        assert!(joke.unwrap() >= 80);
        assert!(loud_routine.unwrap() < 45);
    }
    #[test]
    fn filler_and_missing_ending_cannot_win_with_perfect_other_marks() {
        assert!(points([0, 4, 4, 4, 4]).unwrap() < 35);
        assert!(points([4, 0, 4, 4, 4]).unwrap() < 55);
        assert!(points([4, 4, 4, 0, 4]).unwrap() < 65);
        assert!(points([4, 4, 0, 4, 4]).unwrap() < 65);
        assert!(points([4, 4, 4, 4, 0]).unwrap() < 75);
    }
    #[test]
    fn accepts_the_full_range_but_never_invalid_model_values() {
        assert_eq!(points([0; 5]), Some(0));
        assert_eq!(points([4; 5]), Some(100));
        assert_eq!(points([2; 5]), Some(50));
        for i in 0..5 {
            let mut r = [2; 5];
            r[i] = 5;
            assert_eq!(points(r), None);
        }
    }
    #[test]
    fn stronger_evidence_never_decreases_the_result() {
        for mut idx in 0..3125 {
            let mut row = [0; 5];
            for v in &mut row {
                *v = (idx % 5) as u8;
                idx /= 5;
            }
            let score = points(row).unwrap();
            assert!((0..=100).contains(&score));
            for i in 0..5 {
                let mut next = row;
                if next[i] < 4 {
                    next[i] += 1;
                    assert!(points(next).unwrap() >= score);
                }
            }
        }
    }
}
