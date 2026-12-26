//! Acoustic hints for replacement audio. Whisper DTW adds 100 ms to a token's
//! end and uses it as a floor for the next word. In running speech this can
//! hide a consonant onset. Keep the caption clock separate from these hints.
use crate::subs::Word;
use serde::{Deserialize, Serialize};

const HZ: f64 = 200.0; // 5 ms blocks at the recognizer's 16 kHz sample rate
const LEAD: i16 = -55;
const TAIL: i16 = 75;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct Alignment {
    start_ms: i16,
    end_ms: i16,
}

impl Default for Alignment {
    fn default() -> Self {
        Self {
            start_ms: LEAD,
            end_ms: TAIL,
        }
    }
}

pub(super) fn bounds(first: &Word, last: &Word) -> (f64, f64) {
    // Imported drafts are untrusted. Bound both offsets and keep at least
    // the first 60 ms of the last token, even in a very short word.
    let start = first
        .alignment
        .unwrap_or_default()
        .start_ms
        .clamp(-220, -20);
    let end = last.alignment.unwrap_or_default().end_ms.clamp(-100, 220);
    let keep = (last.t1 - last.t0).clamp(0.0, 0.06);
    (
        first.t0 + f64::from(start) / 1000.,
        (last.t1 + f64::from(end) / 1000.).max(last.t0 + keep),
    )
}

#[derive(Clone, Copy)]
struct Block {
    db: f64,
    crossings: f64,
}

fn blocks(pcm: &[u8]) -> Vec<Block> {
    pcm.chunks_exact(160)
        .map(|samples| {
            let mut energy = 0.0;
            let mut changes = 0usize;
            let mut previous = samples[1] >= 128;
            for pair in samples.chunks_exact(2) {
                let value = i16::from_le_bytes([pair[0], pair[1]]);
                energy += f64::from(value).powi(2);
                changes += usize::from((value < 0) != previous);
                previous = value < 0;
            }
            Block {
                db: 10. * (energy / (80. * 32768. * 32768.) + 1e-12).log10(),
                crossings: changes as f64 / 79.,
            }
        })
        .collect()
}

fn peak(frames: &[Block]) -> f64 {
    frames
        .iter()
        .map(|f| f.db)
        .fold(f64::NEG_INFINITY, f64::max)
}

fn average(frames: &[Block], field: impl Fn(&Block) -> f64) -> f64 {
    frames.iter().map(field).sum::<f64>() / frames.len() as f64
}

// A noisy burst can belong to the end of the left word. Only move its
// release inside the caption when the spelling also supports a new onset.
fn noisy_letter(letter: Option<char>) -> bool {
    letter
        .and_then(|c| c.to_lowercase().next())
        .is_some_and(|c| "сзшщчжхфцshfzvx".contains(c))
}

#[derive(Clone, Copy)]
enum Transition {
    Pause,
    Fricative,
    Dip,
}

/// Search one boundary shared by adjacent words. A pause between audible
/// sections is stronger evidence than a voiced → noisy transition. A local
/// minimum without either cue is accepted only close to the estimated edge.
fn boundary(
    samples: &[Block],
    left: usize,
    right: usize,
    from: usize,
    to: usize,
) -> Option<(usize, Transition)> {
    let lo = 14
        .max(right.saturating_sub(44))
        .max(left.saturating_sub(31))
        .max(from + 14);
    let hi = samples
        .len()
        .saturating_sub(14)
        .min(right + 3)
        .min(left + 24)
        .min(to.saturating_sub(12));
    if hi < lo + 6 {
        return None;
    }
    let anchor = left
        .saturating_sub(13)
        .clamp(right.saturating_sub(32), right.saturating_sub(4));
    let loudest = peak(&samples[lo - 6..hi + 6]);
    if loudest < -45. {
        return None;
    }
    let quiet = (-42.0_f64).min(loudest - 20.);
    let mut best = None;
    let mut score = 1.;
    let mut consider = |at, kind, weight| {
        if weight > score {
            score = weight;
            best = Some((at, kind));
        }
    };
    for i in lo..hi {
        let distance = i.abs_diff(anchor) as f64;
        let sides = peak(&samples[i - 11..i - 3]).min(peak(&samples[i + 3..i + 12]));
        let depth = sides - average(&samples[i - 1..i + 2], |f| f.db);
        if depth >= 3. {
            consider(i, Transition::Dip, depth.min(12.) - distance * 0.21);
        }
        if peak(&samples[i - 2..i + 2]) <= quiet
            && peak(&samples[lo - 6..i]).min(peak(&samples[i..hi + 6])) > quiet + 7.
        {
            consider(i, Transition::Pause, 20. - distance * 0.3);
        }
        let noise = average(&samples[i..i + 4], |f| f.crossings);
        if noise > 0.31
            && average(&samples[i - 4..i], |f| f.crossings) < 0.22
            && average(&samples[i..i + 4], |f| f.db) > -42.
        {
            let prior = peak(&samples[i - 14..i]);
            if prior > average(&samples[i..i + 3], |f| f.db) + 1.5 || noise > 0.35 {
                let at = ((lo - 1).max(i - 13)..i)
                    .rev()
                    .find(|&j| samples[j].db >= prior - 5.)
                    .unwrap_or(i);
                consider(at, Transition::Fricative, 16. - distance * 0.23);
            }
        }
    }
    best
}

fn refine(words: &mut [Word], samples: &[Block], base: f64) {
    if samples.len() < 32 || !base.is_finite() {
        return;
    }
    let time = |t: f64| (((t - base) * HZ).round() as usize).min(samples.len());
    let mut previous_start = LEAD;
    for i in 0..words.len() {
        let w = &words[i];
        let mut hint = Alignment {
            start_ms: previous_start,
            ..Default::default()
        };
        previous_start = LEAD;
        let end = time(w.t1);
        let next = words.get(i + 1);
        if let Some(n) = next.filter(|n| (-0.01..=0.18).contains(&(n.t0 - w.t1))) {
            // Even when there is no trustworthy energy change, don't run
            // the entire release pad over the following word.
            hint.end_ms = (((n.t0 - w.t1) * 1000.).round() as i16 + 5).clamp(30, TAIL);
            if let Some((at, kind)) = boundary(samples, end, time(n.t0), time(w.t0), time(n.t1)) {
                let edge = base + at as f64 / HZ;
                // Brief dips and closures also occur within syllables.
                // Keep those adjustments small and never shorten the
                // preceding word on that cue alone.
                let (before, earliest) = match kind {
                    Transition::Fricative => (0., -220),
                    Transition::Pause => (0.005, -85),
                    Transition::Dip => (0.020, -105),
                };
                let lead = ((edge - before - n.t0) * 1000.).round() as i16;
                previous_start = lead.clamp(earliest, LEAD);
                if matches!(kind, Transition::Fricative)
                    && noisy_letter(n.text.chars().find(|c| c.is_alphabetic()))
                    && !noisy_letter(w.text.chars().rev().find(|c| c.is_alphabetic()))
                {
                    let tail = ((edge + 0.020 - w.t1) * 1000.).round() as i16;
                    hint.end_ms = hint.end_ms.min(tail.max(-100));
                }
            }
        } else if end + 28 <= samples.len() && peak(&samples[end + 14..end + 19]) > -48. {
            // A word-final consonant can extend beyond the model's last
            // vowel. Stop at 25 ms of silence, and leave the normal release
            // alone on continuous background noise or a nearby new word.
            let tail = &samples[end..samples.len().min(end + 45)];
            if let Some(excess) = tail[15..].windows(5).position(|run| peak(run) < -48.) {
                let stop = 15 + excess;
                let extended = stop > 24
                    && next.is_none_or(|n| n.t0 - w.t1 >= 0.35)
                    && average(&tail[15..stop], |f| f.crossings) > 0.30;
                if stop <= 24 || extended {
                    hint.end_ms = ((stop + 4) * 5).clamp(125, 220) as i16;
                }
            }
        }
        words[i].alignment = (hint != Alignment::default()).then_some(hint);
    }
}

/// The WAV is the exact mono PCM supplied to Whisper, already trimmed and
/// mapped to the selected audio track. No second decoder or persistent cache.
pub(crate) fn align(words: &mut [Word], wav: &std::path::Path, base: f64) {
    if words.is_empty() {
        return;
    }
    let Ok(data) = std::fs::read(wav) else {
        return;
    };
    let Some(offset) = data.windows(4).position(|v| v == b"data") else {
        return;
    };
    if let Some(pcm) = data.get(offset + 8..) {
        refine(words, &blocks(pcm), base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{censor::suggested, edit::Range};
    const VOICED: Block = Block {
        db: -18.,
        crossings: 0.07,
    };
    const QUIET: Block = Block {
        db: -66.,
        crossings: 0.0,
    };

    fn word(t0: f64, t1: f64, text: &str) -> Word {
        Word {
            t0,
            t1,
            text: text.into(),
            alignment: None,
        }
    }

    #[test]
    fn noisy_onset_in_running_speech_keeps_the_caption_times() {
        let mut frames = vec![VOICED; 400];
        frames[160..185].fill(Block {
            db: -28.,
            crossings: 0.47,
        });
        let mut words = [word(90.15, 90.90, "now"), word(90.95, 91.42, "shit")];
        let original = crate::subs::chunk(&words, 1);
        refine(&mut words, &frames, 90.);
        assert_eq!(crate::subs::chunk(&words, 1), original);
        let hits = suggested(&words, 90., 92., &[]);
        assert_eq!(hits.len(), 1);
        assert!((0.775..=0.810).contains(&hits[0].t0), "{hits:?}");
        assert!(suggested(&words, 90., 92., &hits).is_empty());
        let shifted = suggested(&words, 90.5, 92., &[]);
        assert!((hits[0].t0 - shifted[0].t0 - 0.5).abs() < 1e-8);
    }

    #[test]
    fn a_real_pause_takes_priority_over_syllable_dips() {
        let mut frames = vec![VOICED; 400];
        frames[152..176].fill(QUIET);
        let mut words = [word(0.15, 0.82, "first"), word(0.95, 1.3, "shit")];
        refine(&mut words, &frames, 0.);
        let found = suggested(&words, 0., 2., &[]);
        assert!((0.77..=0.88).contains(&found[0].t0), "{found:?}");
        assert!(bounds(&words[0], &words[0]).1 >= words[0].t1);
    }

    #[test]
    fn a_final_hiss_is_not_mistaken_for_the_next_vowel() {
        let mut frames = vec![VOICED; 400];
        frames[160..185].fill(Block {
            db: -28.,
            crossings: 0.47,
        });
        for (one, two) in [("news", "item"), ("сейчас", "ещё"), ("first", "apple")] {
            let mut words = [word(0.15, 0.90, one), word(0.95, 1.42, two)];
            refine(&mut words, &frames, 0.);
            assert!(bounds(&words[0], &words[0]).1 >= 0.93);
        }
        let mut words = [word(0.15, 0.90, "no"), word(0.95, 1.42, "…Sound")];
        refine(&mut words, &frames, 0.);
        assert!(bounds(&words[0], &words[0]).1 < 0.90);
    }

    #[test]
    fn steady_audio_does_not_invent_an_onset_or_consume_the_release_pad() {
        let mut words = [word(0.15, 0.8, "shit"), word(0.82, 1.2, "after")];
        refine(&mut words, &[VOICED; 400], 0.);
        let hits = suggested(&words, 0., 2., &[]);
        assert!((hits[0].t0 - 0.095).abs() < 1e-8);
        assert!((hits[0].t1 - 0.83).abs() < 1e-8);
        assert!(words[1].alignment.is_none());
    }

    #[test]
    fn isolated_final_consonant_can_extend_only_into_a_gap() {
        let mut frames = vec![VOICED; 400];
        frames[181..].fill(QUIET);
        let mut words = [word(0.2, 0.8, "shit")];
        refine(&mut words, &frames, 0.);
        assert!((suggested(&words, 0., 2., &[])[0].t1 - 0.925).abs() < 1e-8);
        let mut next = [word(0.2, 0.8, "shit"), word(0.82, 1.3, "after")];
        refine(&mut next, &frames, 0.);
        assert!(suggested(&next, 0., 2., &[])[0].t1 < 0.85);
    }

    #[test]
    fn long_fricative_needs_confirmed_silence_and_space_before_next_word() {
        let mut frames = [VOICED; 400];
        frames[160..197].fill(Block {
            db: -32.,
            crossings: 0.62,
        });
        let mut words = [word(0.2, 0.8, "shit"), word(1.40, 1.9, "after")];
        refine(&mut words, &frames, 0.);
        assert!(words[0].alignment.is_none());
        frames[197..220].fill(QUIET);
        refine(&mut words, &frames, 0.);
        assert!((suggested(&words, 0., 2., &[])[0].t1 - 1.005).abs() < 1e-8);
        words[1].t0 = 1.09;
        refine(&mut words, &frames, 0.);
        assert!(words[0].alignment.is_none());
    }

    #[test]
    fn older_drafts_shortened_tails_and_manual_edits_remain_repeat_safe() {
        let mut w: Word = serde_json::from_str(r#"{"text":"shit","t0":14.1,"t1":14.6}"#).unwrap();
        assert!(w.alignment.is_none());
        assert!(serde_json::to_value(&w).unwrap().get("alignment").is_none());
        w.alignment = Some(Alignment {
            start_ms: -160,
            end_ms: -80,
        });
        let saved: Word = serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!(saved, w);
        let words = [saved];
        let manual = Range {
            t0: 0.18,
            t1: 0.28,
            cut: false,
            beep: 0.,
            sound: Default::default(),
        };
        let cut = Range {
            t0: 0.35,
            t1: 0.38,
            cut: true,
            ..manual.clone()
        };
        let mut edits = vec![manual, cut];
        let before = edits.clone();
        let added = suggested(&words, 14., 15., &edits);
        assert_eq!(edits, before);
        assert_eq!(added.len(), 3);
        for (r, (a, b)) in added.iter().zip([(0., 0.18), (0.28, 0.35), (0.38, 0.52)]) {
            assert!((r.t0 - a).abs() < 1e-8 && (r.t1 - b).abs() < 1e-8, "{r:?}");
        }
        edits.extend(added);
        assert!(suggested(&words, 14., 15., &edits).is_empty());
    }
}
