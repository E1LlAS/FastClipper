//! Expand a selected range only when a boundary interrupts a measured phrase.
use crate::subs::Word;

const MAX_EXTENSION: f64 = 6.0;
const PHRASE_GAP: f64 = 0.65;
const PAD: f64 = 0.08;

/// Only decode a few seconds near each edge, and do not recognize the
/// same words twice when the two analysis windows touch.
pub(crate) fn context_windows(a: f64, b: f64, duration: f64) -> Vec<(f64,f64)> {
    if !a.is_finite() || !b.is_finite() || !duration.is_finite()
        || a < 0. || b <= a || b > duration { return vec![]; }
    let radius = MAX_EXTENSION + 0.35;
    let left = ((a-radius).max(0.),(a+radius).min(duration));
    let right = ((b-radius).max(0.),(b+radius).min(duration));
    let has_left = a > 0.03;
    let has_right = duration-b > 0.03;
    match (has_left, has_right) {
        (false,false) => vec![],
        (true,false) => vec![left],
        (false,true) => vec![right],
        (true,true) if right.0 <= left.1 => vec![(left.0,right.1)],
        (true,true) => vec![left,right],
    }
}

/// Uses source-relative timing. Never shrinks a hand-selected range, guesses
/// when no speech is present, or exceeds the available source footage.
pub(crate) fn expand(words: &[Word], a: f64, b: f64, duration: f64) -> Option<(f64, f64)> {
    if !a.is_finite() || !b.is_finite() || !duration.is_finite()
        || a < 0. || b <= a || b > duration
    {
        return None;
    }
    let mut list: Vec<_> = words.iter()
        .filter(|w| w.t0.is_finite() && w.t1.is_finite() && w.t0 >= 0. && w.t1 > w.t0
            && w.t0 <= b + MAX_EXTENSION && w.t1 >= a - MAX_EXTENSION && !w.text.trim().is_empty())
        .collect();
    list.sort_unstable_by(|x,y| x.t0.total_cmp(&y.t0));

    let mut result = (a,b);
    let mut i = 0;
    while i < list.len() {
        let start = list[i].t0;
        let mut end = list[i].t1;
        loop {
            let at_sentence_end = list[i].text.trim_end()
                .trim_end_matches(['"', '\'', '»', '”', ')', ']'])
                .ends_with(['.', '!', '?', '…']);
            i += 1;
            if i == list.len() || at_sentence_end || list[i].t0 - end >= PHRASE_GAP {
                break;
            }
            end = end.max(list[i].t1);
        }
        let target_a = (start - PAD).max(0.);
        let target_b = (end + PAD).min(duration);
        if start < a && a < end && a - target_a <= MAX_EXTENSION {
            result.0 = result.0.min(target_a);
        }
        if start < b && b < end && target_b - b <= MAX_EXTENSION {
            result.1 = result.1.max(target_b);
        }
    }
    (result != (a,b)).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(rows: &[(f64, f64, &str)]) -> Vec<Word> {
        rows.iter().map(|&(t0,t1,text)| Word {alignment: None, t0,t1,text:text.into()}).collect()
    }
    #[test]
    fn context_is_bounded_and_merges_overlaps() {
        let merged=context_windows(5.,8.,12.);
        assert_eq!(merged,vec![(0.,12.)]);
        let separate=context_windows(20.,50.,90.);
        assert_eq!(separate.len(),2);
        assert!(separate.iter().all(|(a,b)| b-a<13.));
        assert!(context_windows(0.,2.,2.).is_empty());
    }
    #[test]
    fn both_bounds_expand_without_cutting_words() {
        let w = words(&[(0.2,0.5,"Он"),(0.7,1.0,"пришёл."),(2.0,2.4,"И"),(2.5,2.9,"ушёл!")]);
        let (a,b)=expand(&w,0.4,2.6,3.).unwrap();
        assert!((a-0.12).abs()<1e-8 && (b-2.98).abs()<1e-8);
        assert!(expand(&w,1.4,2.99,3.).is_none());
    }
    #[test]
    fn pause_is_boundary_without_punctuation() {
        let w = words(&[(0.2,0.5,"one"),(1.3,1.5,"two"),(1.55,1.8,"three")]);
        assert!(expand(&w,0.6,1.9,2.).is_none());
        let (a,b)=expand(&w,0.6,1.45,2.).unwrap();
        assert_eq!(a,0.6);
        assert!((b-1.88).abs()<1e-8);
    }
    #[test]
    fn does_not_make_large_adjustments_or_use_bad_samples() {
        let w=words(&[(f64::NAN,1.0,"invalid"),(0.0,10.,"long"),(10.0,10.1,"phrase")]);
        assert!(expand(&w,8.0,10.5,11.).is_none());
        assert!(expand(&w,0.0,1.0,0.).is_none());
        assert!(expand(&[],0.0,1.0,2.).is_none());
    }
}
