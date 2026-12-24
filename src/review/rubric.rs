//! The model only supplies observations. One scale is shared by every clip source.
pub(super) const WEIGHTS: [i32; 5] = [35, 25, 15, 15, 10];

pub(super) fn points(marks: [u8; 5]) -> Option<i32> {
    if marks.iter().any(|&v| v > 4) {
        return None;
    }
    let weighted: i32 = marks
        .iter()
        .zip(WEIGHTS)
        .map(|(&v, w)| i32::from(v) * w)
        .sum();
    let [event, payoff, context, ending, pace] = marks;
    // A neat cut of a loading screen still has no event. A real, quiet, self-contained
    // joke needs neither yelling nor a visible face to get all the points.
    let ceiling = [
        match event {
            0 => 24,
            1 => 44,
            2 => 74,
            _ => 100,
        },
        match payoff {
            0 => 49,
            1 => 64,
            _ => 100,
        },
        match context {
            0 => 54,
            1 => 69,
            _ => 100,
        },
        match ending {
            0 => 59,
            1 => 74,
            _ => 100,
        },
        if event <= 1 && payoff == 0 { 34 } else { 100 },
        if pace == 0 { 69 } else { 100 },
    ]
    .into_iter()
    .min()?;
    Some(((weighted + 2) / 4).min(ceiling))
}

#[cfg(test)]
mod tests {
    use super::*;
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
