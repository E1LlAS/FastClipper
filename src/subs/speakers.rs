//! Per-clip speaker grouping. Only small integer labels are saved with captions.
//! No names, voice prints, telemetry or persistent cache of speech features.
use super::Phrase;
use crate::edit::studio::models::{Model, Network};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

pub(crate) const MAX: u8 = 6;
const RATE: usize = 16000;
const BINS: usize = 80;
const FRAME: usize = 400;
const SHIFT: usize = 160;
const FFT: usize = 512;

struct Bank {
    window: [f32; FRAME],
    weights: Vec<Vec<(usize, f32)>>,
    fft: Arc<dyn Fft<f32>>,
}
impl Bank {
    fn new() -> Self {
        // WeSpeaker VoxCeleb: 25 ms Hamming windows, 10 ms hop, 80 log-Mel
        // coefficients. The model expects Kaldi's unnormalised PCM scale.
        let window = std::array::from_fn(|i| {
            0.54 - 0.46 * (std::f32::consts::TAU * i as f32 / (FRAME - 1) as f32).cos()
        });
        let mel = |hz: f32| (1. + hz / 700.).ln();
        let delta = (mel(8000.) - mel(20.)) / (BINS + 1) as f32;
        let mut weights = vec![vec![]; BINS];
        for k in 1..FFT / 2 {
            let at = (mel((k * RATE) as f32 / FFT as f32) - mel(20.)) / delta;
            for (bin, band) in weights.iter_mut().enumerate() {
                let w = 1. - (at - (bin + 1) as f32).abs();
                if w > 0. {
                    band.push((k, w));
                }
            }
        }
        Self {
            window,
            weights,
            fft: FftPlanner::new().plan_fft_forward(FFT),
        }
    }

    fn features(&self, pcm: &[i16]) -> Option<Vec<f32>> {
        let data = pcm.get(..pcm.len().min(299 * SHIFT + FRAME))?;
        let n = data.len().checked_sub(FRAME)? / SHIFT + 1;
        if n < 48 {
            return None;
        }
        let mut buf = [Complex32::default(); FFT];
        let mut scratch = vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        let mut sums = [0f32; BINS];
        let mut matrix = Vec::with_capacity(n * BINS);
        let mut energy = 0f64;
        for frame in data.windows(FRAME).step_by(SHIFT) {
            let mean = frame.iter().map(|&x| x as f32).sum::<f32>() / FRAME as f32;
            buf.fill(Complex32::default());
            let mut last = frame[0] as f32 - mean;
            for (i, &v) in frame.iter().enumerate() {
                let s = v as f32 - mean;
                energy += f64::from(s * s);
                buf[i].re = (s - 0.97 * last) * self.window[i];
                last = s;
            }
            self.fft.process_with_scratch(&mut buf, &mut scratch);
            for (i, band) in self.weights.iter().enumerate() {
                let power = band
                    .iter()
                    .map(|&(k, w)| buf[k].norm_sqr() * w)
                    .sum::<f32>();
                let value = power.max(f32::EPSILON).ln();
                sums[i] += value;
                matrix.push(value);
            }
        }
        if energy < (n * FRAME) as f64 * 32. * 32. {
            return None;
        }
        for (i, v) in matrix.iter_mut().enumerate() {
            *v -= sums[i % BINS] / n as f32;
        }
        Some(matrix)
    }
}

fn normalize(v: &mut [f32]) -> bool {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len <= 1e-6 || !len.is_finite() {
        return false;
    }
    for x in v {
        *x /= len;
    }
    true
}

fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn embed(
    bank: &Bank,
    net: &mut Network,
    pcm: &[i16],
    stop: &AtomicBool,
) -> Result<Option<Vec<f32>>, String> {
    let Some(feats) = bank.features(pcm) else {
        return Ok(None);
    };
    let mut v = net.predict(&feats, [1, 1, (feats.len() / BINS) as i64, 80], 256, stop)?;
    Ok(normalize(&mut v).then_some(v))
}

#[derive(Debug)]
struct Span {
    indices: Vec<usize>,
    continuous: bool,
    a: f64,
    b: f64,
}

fn windows(cues: &[Phrase], start: f64, end: f64) -> Vec<Span> {
    let mut ordered: Vec<_> = cues
        .iter()
        .enumerate()
        .filter_map(|(index, c)| {
            if !c.t0.is_finite() || !c.t1.is_finite() || c.text.trim().is_empty() {
                return None;
            }
            let (a, b) = (c.t0.max(start), c.t1.min(end));
            (b - a >= 0.08).then_some((index, a, b))
        })
        .collect();
    ordered.sort_by(|x, y| x.1.total_cmp(&y.1));

    // One-word captions may all be too short for the network. Only join consecutive
    // short words without a pause. Keep the original cue indices for manual edits.
    let mut spans: Vec<Span> = Vec::new();
    let mut previous_short = false;
    for (index, a, b) in ordered {
        let short = b - a < 0.5;
        if short
            && previous_short
            && let Some(s) = spans.last_mut()
            && (0.0..=0.1).contains(&(a - s.b))
        {
            s.indices.push(index);
            s.b = b;
        } else {
            spans.push(Span {
                indices: vec![index],
                continuous: false,
                a,
                b,
            });
        }
        previous_short = short;
    }

    let mut before = start;
    let mut spans = spans.into_iter().peekable();
    let mut out = Vec::new();
    while let Some(mut s) = spans.next() {
        let len = s.b - s.a;
        let prior_end = before;
        before = before.max(s.b);
        if len > 1.6 && s.indices.len() > 1 {
            // Moving context through a continuous run of single words. Assign each
            // word only once, without forcing a whole window to share a speaker.
            let mut first = 0;
            while first < s.indices.len() {
                let left = cues[s.indices[first]].t0.max(s.a);
                let mut last = first;
                while last + 1 < s.indices.len() && cues[s.indices[last + 1]].t1 - left <= 0.6 {
                    last += 1;
                }
                let right = cues[s.indices[last]].t1.min(s.b);
                let middle = (left + right) * 0.5;
                out.push(Span {
                    indices: s.indices[first..=last].to_vec(),
                    continuous: true,
                    a: (middle - 0.825).max(s.a),
                    b: (middle + 0.825).min(s.b),
                });
                first = last + 1;
            }
            continue;
        }
        if len > 3. {
            s.a += (len - 3.) / 2.;
            s.b = s.a + 3.;
        } else if len < 1.6 {
            // Use surrounding audio only in gaps not occupied by other captions.
            let after = spans.peek().map_or(end, |x| x.a);
            let pad = ((1.6 - len) * 0.5).min(0.4);
            s.a -= pad.min((s.a - prior_end).max(0.));
            s.b += pad.min((after - s.b).max(0.));
        }
        if s.b - s.a >= 0.5 {
            out.push(s);
        }
    }
    out.sort_by(|x, y| x.a.total_cmp(&y.a));
    out
}

fn group(features: &[(&Span, Vec<f32>)], cues: &[Phrase]) -> Vec<u8> {
    let mut out = vec![0; cues.len()];
    let mut centroids = Vec::<(Vec<f32>, usize)>::new();
    for (span, v) in features {
        // Shorter samples have more variable embeddings for the same speaker.
        let duration = (span.b - span.a - 1.).clamp(0., 2.) as f32;
        // Nearby windows in an uninterrupted run share audio. Require a stronger
        // match there so a mixed window doesn't merge two subsequent voices.
        let threshold = if span.continuous {
            0.33 + 0.065 * duration
        } else {
            0.22 + 0.05 * duration
        };
        let best = centroids
            .iter()
            .enumerate()
            .map(|(j, (c, _))| (j, similarity(c, v)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let id = match best {
            Some((j, score)) if score >= threshold => {
                let (center, n) = &mut centroids[j];
                for (x, y) in center.iter_mut().zip(v) {
                    *x = *x * (*n).min(8) as f32 + *y;
                }
                normalize(center);
                *n += 1;
                j
            }
            _ if centroids.len() < MAX as usize => {
                centroids.push((v.clone(), 1));
                centroids.len() - 1
            }
            _ => continue,
        };
        for &i in &span.indices {
            out[i] = id as u8 + 1;
        }
    }
    // A very short interjection is coloured only between two adjacent,
    // matching voices. Silence or a weak match must not create another speaker.
    for i in 1..out.len().saturating_sub(1) {
        if out[i] == 0
            && out[i - 1] == out[i + 1]
            && !cues[i].text.trim().is_empty()
            && (0.08..0.5).contains(&(cues[i].t1 - cues[i].t0))
            && (0.0..0.35).contains(&(cues[i].t0 - cues[i - 1].t1))
            && (0.0..0.35).contains(&(cues[i + 1].t0 - cues[i].t1))
        {
            out[i] = out[i - 1];
        }
    }
    out
}

pub(crate) fn analyze(
    path: &str,
    track: Option<usize>,
    bounds: (f64, f64),
    cues: &[Phrase],
    stop: &AtomicBool,
    progress: &dyn Fn(usize, usize),
) -> Result<Vec<u8>, String> {
    let spans = windows(cues, bounds.0, bounds.1);
    if spans.is_empty() {
        return Err(crate::t("Нужны субтитры с речью хотя бы на полсекунды.").into());
    }
    let model = Model::Speaker;
    let mut net = Network::load(model, &model.path(), false);
    let bank = Bank::new();
    let mut features = Vec::new();
    let mut i = 0;
    let dir = crate::live::SessionDir::new("fc-speaker")?;
    let raw = dir.0.join("window.pcm");
    let error = crate::t("Не удалось прочитать дорожку для разделения голосов.");
    let check = || {
        if stop.load(Ordering::Acquire) {
            Err(crate::t("Остановлено.").to_owned())
        } else {
            Ok(())
        }
    };
    while i < spans.len() {
        check()?;
        let start = spans[i].a;
        let mut end = spans[i].b;
        let mut j = i + 1;
        while j < spans.len() && spans[j].b - start <= 60. && spans[j].a < end + 3. {
            end = end.max(spans[j].b);
            j += 1;
        }
        let audio = crate::ff::run_stoppable(
            &[
                "-ss",
                &format!("{start:.6}"),
                "-i",
                path,
                "-map",
                &format!("0:a:{}", track.unwrap_or(0)),
                "-t",
                &format!("{:.6}", end - start),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-f",
                "s16le",
                "-y",
                &raw.to_string_lossy(),
            ],
            stop,
            Duration::from_secs(90),
        );
        check()?;
        if !crate::ff::ok(&audio)
            || !raw
                .metadata()
                .is_ok_and(|m| m.len() <= 61 * RATE as u64 * 2)
        {
            return Err(error.into());
        }
        let samples: Vec<_> = std::fs::read(&raw)
            .map_err(|_| error)?
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let _ = std::fs::remove_file(&raw);
        for span in &spans[i..j] {
            check()?;
            let at = |t: f64| (((t - start) * RATE as f64).round() as usize).min(samples.len());
            if let Some(v) = embed(&bank, &mut net, &samples[at(span.a)..at(span.b)], stop)? {
                features.push((span, v));
            }
            i += 1;
            progress(i, spans.len());
        }
    }
    if features.is_empty() {
        return Err(crate::t(
            "Не удалось различить голоса. Проверь дорожку или задай цвета вручную.",
        )
        .into());
    }
    Ok(group(&features, cues))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(t0: f64, t1: f64) -> Phrase {
        Phrase {
            translation: None,
            speaker: 0,
            t0,
            t1,
            text: "ok".to_owned(),
        }
    }

    #[test]
    fn word_captions_use_real_audio_and_keep_their_own_ids() {
        let cues = [
            cue(1., 1.2),
            cue(0., 0.2),
            cue(0.2, 0.40),
            cue(0.42, 0.62),
            cue(1.2, 1.45),
            cue(1.46, 1.71),
            cue(1.71, 3.4),
            cue(3.4, 3.6),
        ];
        let w = windows(&cues, 0., 3.6);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].indices, [1, 2, 3]);
        assert_eq!(w[1].indices, [0, 4, 5]);
        assert_eq!(w[2].indices, [6]);
        assert_eq!(w[0].a, 0.);
        assert!(w[0].b <= 1. && w[1].a >= 0.62 && w[1].b <= 1.71);
        let ids = group(
            &[
                (&w[0], vec![1., 0.]),
                (&w[1], vec![0., 1.]),
                (&w[2], vec![1., 0.]),
            ],
            &cues,
        );
        assert_eq!(ids, [2, 1, 1, 1, 2, 2, 1, 0]);
    }

    #[test]
    fn continuous_words_have_context_but_never_cross_a_pause_or_lose_the_tail() {
        let cues: Vec<_> = (0..21)
            .map(|i| {
                let at = i as f64 * 0.29 + if i < 10 { 0. } else { 0.8 };
                cue(at, at + 0.28)
            })
            .collect();
        let w = windows(&cues, 0., 7.);
        assert!(
            w.iter()
                .all(|s| s.continuous && s.b - s.a >= 0.5 && s.b - s.a < 1.66)
        );
        assert!(w.iter().all(|s| s.b <= 2.91 || s.a >= 3.69));
        assert_eq!(
            w.iter()
                .flat_map(|s| s.indices.iter().copied())
                .collect::<Vec<_>>(),
            (0..21).collect::<Vec<_>>()
        );
    }

    #[test]
    fn uncertain_extra_voices_stay_neutral_after_the_palette_is_full() {
        let cues: Vec<_> = (0..=MAX)
            .map(|id| cue(f64::from(id), f64::from(id) + 1.))
            .collect();
        let w = windows(&cues, 0., 10.);
        let features: Vec<_> = w
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut v = vec![0.; w.len()];
                v[i] = 1.;
                (s, v)
            })
            .collect();
        let ids = group(&features, &cues);
        assert_eq!(ids, [1, 2, 3, 4, 5, 6, 0]);
    }

    #[test]
    fn short_silence_is_not_a_speaker() {
        let bank = Bank::new();
        assert!(bank.features(&vec![0; RATE]).is_none());
        assert!(bank.features(&vec![500; RATE]).is_none());
        assert!(bank.features(&[1; 1200]).is_none());
        let tone: Vec<_> = (0..RATE)
            .map(|i| ((i as f32 * 0.072).sin() * 2000.) as i16)
            .collect();
        let f = bank.features(&tone).unwrap();
        assert_eq!(f.len(), 98 * 80);
        for k in 0..80 {
            assert!(f.iter().skip(k).step_by(80).sum::<f32>().abs() < 0.01);
        }
    }

    #[test]
    #[ignore = "requires isolated profile, pinned WeSpeaker and three local speaker fixtures"]
    fn dense_word_captions_follow_speaker_changes_without_a_pause() {
        let root = std::path::PathBuf::from(std::env::var_os("FC_SPEAKER_FIXTURES").unwrap());
        let text = std::fs::read_to_string(root.join("turns.json")).unwrap();
        let turns: Vec<Phrase> = serde_json::from_str(&text).unwrap();
        assert_eq!(turns.len(), 9);
        let mut words = Vec::new();
        let mut expected = Vec::new();
        for (i, turn) in turns.iter().enumerate() {
            let count = ((turn.t1 - turn.t0) / 0.3).round().max(1.) as usize;
            let step = (turn.t1 - turn.t0) / count as f64;
            let at = |j| turn.t0 + j as f64 * step;
            for j in 0..count {
                words.push(cue(at(j), at(j + 1)));
                expected.push(1 + (i % 3) as u8);
            }
        }
        let labels = analyze(
            root.join("talk.wav").to_str().unwrap(),
            None,
            (0., 120.),
            &words,
            &AtomicBool::new(false),
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(labels.len(), expected.len());
        let matches = labels.iter().zip(&expected).filter(|(a, b)| a == b).count();
        eprintln!("matched {matches} of {} short cues", words.len());
        // A window on either side of a turn may contain two voices.
        assert!(matches * 10 >= words.len() * 9, "{labels:?}");
    }

    #[test]
    #[ignore = "requires isolated profile, pinned WeSpeaker and three local speaker fixtures"]
    fn repeated_turns_use_the_same_voice() {
        let root = std::path::PathBuf::from(std::env::var_os("FC_SPEAKER_FIXTURES").unwrap());
        let file = root.join("talk.wav");
        let text = std::fs::read_to_string(root.join("turns.json")).unwrap();
        let cues: Vec<Phrase> = serde_json::from_str(&text).unwrap();
        let labels = analyze(
            file.to_str().unwrap(),
            None,
            (0., 120.),
            &cues,
            &AtomicBool::new(false),
            &|_, _| {},
        )
        .unwrap();
        eprintln!("labels {labels:?}");
        assert_eq!(labels, vec![1, 2, 3, 1, 2, 3, 1, 2, 3]);
    }
}
