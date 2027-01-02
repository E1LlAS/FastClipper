//! Render a reversible subtitle mask without editing the user's cues or ASR words.
use super::{Edit, Phrase, Range, Word};
use crate::censor;
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

fn overlaps(start: f64, end: f64, word: &Word) -> bool {
    start.max(word.t0) + 1e-8 < end.min(word.t1)
}

fn sounds(ranges: &[Range], trim: f64, word: &Word) -> bool {
    ranges
        .iter()
        .any(|r| !r.cut && r.beep > 0. && overlaps(trim + r.t0, trim + r.t1, word))
}

fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ё' { 'е' } else { c })
        .collect()
}

impl Edit {
    /// Keep the words that caused the actual beeps, including words found by
    /// "Найти мат" when a separate, manually edited subtitle track exists.
    /// Later dictionary changes must not rewrite an existing project.
    pub(crate) fn add_speech_beeps(&mut self, found: Vec<Range>, transcript: Option<&[Word]>) {
        if found.is_empty() {
            return;
        }
        self.collect_caption_marks(&found, transcript);
        self.ranges.extend(found);
    }

    /// Old drafts did not save masked words. Populate them only on opt-in.
    pub(crate) fn match_existing_beeps(&mut self, transcript: Option<&[Word]>) {
        let beeps = self
            .ranges
            .iter()
            .filter(|r| !r.cut && r.beep > 0.)
            .cloned()
            .collect::<Vec<_>>();
        if !beeps.is_empty() {
            self.collect_caption_marks(&beeps, transcript);
        }
    }

    pub(crate) fn remember_caption_word(&mut self, word: Word) {
        self.caption_marks.push(word);
        self.caption_marks.sort_by(|a, b| a.t0.total_cmp(&b.t0));
        self.caption_marks.dedup();
    }

    fn collect_caption_marks(&mut self, found: &[Range], transcript: Option<&[Word]>) {
        let words = transcript.unwrap_or(&self.words);
        self.caption_marks
            .retain(|w| sounds(&self.ranges, self.a, w));
        for (i, w) in words.iter().enumerate() {
            if w.t0 >= self.b || w.t1 + 1.5 < self.a {
                continue;
            }
            let Some(parts) = censor::matched_words(words, i) else {
                continue;
            };
            for part in parts.iter().filter(|p| sounds(found, self.a, p)) {
                let mut mark = part.clone();
                // A recognizer can return "ну,дерьмо!" as a single timed token.
                // Resolve its dictionary entries now, never while rendering.
                if parts.len() == 1 && part.text.unicode_words().nth(1).is_some() {
                    let hits = part
                        .text
                        .unicode_words()
                        .filter(|s| censor::explicit(s) || crate::user_words::matches(s))
                        .collect::<Vec<_>>();
                    if !hits.is_empty() {
                        mark.text = hits.join(" ");
                    }
                }
                self.caption_marks.push(mark);
            }
        }
        self.caption_marks.sort_by(|a, b| a.t0.total_cmp(&b.t0));
        self.caption_marks.dedup();
    }

    /// The source text remains editable and is never replaced with asterisks.
    /// A cue can outlive its audio. Hide the word for the entire cue, including
    /// the lead-in, pauses, karaoke, and the final typing animation frames.
    pub(crate) fn caption_text<'a>(&self, cue: &'a Phrase) -> Cow<'a, str> {
        let raw = cue.text.as_str();
        if !self.mask_subtitles || self.ranges.is_empty() || self.caption_marks.is_empty() {
            return Cow::Borrowed(raw);
        }
        let end = self.caption_marks.partition_point(|w| w.t0 < cue.t1);
        let mut marked = self.caption_marks[..end]
            .iter()
            .rev()
            .take_while(|w| w.t1 > cue.t0)
            .filter(|w| overlaps(cue.t0, cue.t1, w) && sounds(&self.ranges, self.a, w))
            .peekable();
        if marked.peek().is_none() {
            return Cow::Borrowed(raw);
        }
        let words: Vec<_> = raw
            .unicode_word_indices()
            .map(|(i, s)| (i, i + s.len(), key(s)))
            .collect();
        let mut hidden = vec![false; words.len()];
        for word in marked {
            let at = ((word.t0 + word.t1) * 0.5 - cue.t0) / (cue.t1 - cue.t0);
            let targeted: Vec<_> = word.text.unicode_words().map(key).collect();
            // The identical token can occur twice in a cue with only one beep.
            // Match whole words, not substrings of clean words or replacements.
            for target in &targeted {
                let nearest = words
                    .iter()
                    .enumerate()
                    .filter(|(i, (_, _, k))| !hidden[*i] && !k.is_empty() && k == target)
                    .min_by(|(i, _), (j, _)| {
                        let distance =
                            |n: usize| ((n as f64 + 0.5) / words.len() as f64 - at).abs();
                        distance(*i).total_cmp(&distance(*j))
                    });
                if let Some((i, _)) = nearest {
                    hidden[i] = true;
                }
            }
        }
        if !hidden.contains(&true) {
            return Cow::Borrowed(raw);
        }
        let mut result = String::with_capacity(raw.len());
        let mut last = 0;
        for ((start, end, _), hide) in words.into_iter().zip(hidden) {
            if !hide {
                continue;
            }
            result.push_str(&raw[last..start]);
            result.extend(
                raw[start..end]
                    .chars()
                    .map(|c| if c.is_alphanumeric() { '*' } else { c }),
            );
            last = end;
        }
        result.push_str(&raw[last..]);
        Cow::Owned(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn word(t0: f64, text: &str) -> Word {
        Word {
            t0,
            t1: t0 + 0.3,
            text: text.into(),
            alignment: None,
        }
    }

    fn cue(text: &str) -> Phrase {
        Phrase {
            translation: None,
            speaker: 0,
            t0: 12.0,
            t1: 14.0,
            text: text.into(),
        }
    }

    fn sample() -> Edit {
        let mut e = Edit {
            a: 10.,
            b: 19.,
            words: vec![word(12.5, "дерьмо!")],
            ..Default::default()
        };
        e.subs = vec![cue("Ну, ДЕРЬМО!\nИ всё.")];
        let found = censor::suggested(&e.words, e.a, e.b, &[]);
        assert_eq!(found.len(), 1);
        e.add_speech_beeps(found, None);
        e
    }

    #[test]
    fn caption_translation_never_reveals_a_previous_unmasked_version() {
        let mut e = sample();
        e.caption_language = "en".into();
        e.caption_mode = crate::edit::CaptionMode::Translated;
        let mut p = e.subs[0].clone();
        p.translation = Some(crate::subs::Translation {
            source: p.text.clone(),
            language: "en".into(),
            text: "unmasked version".into(),
            manual: true,
        });
        assert_eq!(e.current_translation(&p), None);
        assert_eq!(e.visible_caption(&p), "Ну, ******!\nИ всё.");
        let masked = e.caption_text(&p).into_owned();
        let translation = p.translation.as_mut().unwrap();
        translation.source = masked;
        translation.text = "Well, ******! That's it.".into();
        assert_eq!(e.visible_caption(&p), "Well, ******! That's it.");
        e.mask_subtitles = false;
        assert_eq!(e.current_translation(&p), None);
        assert_eq!(e.visible_caption(&p), p.text);
    }

    #[test]
    fn caption_censor_is_reversible_and_only_tracks_audible_signals() {
        let mut e = sample();
        let original = e.subs[0].clone();
        assert_eq!(e.caption_text(&original), "Ну, ******!\nИ всё.");
        assert_eq!(e.caption_text(&cue("Ну, дерьмово!")), "Ну, дерьмово!");
        assert_eq!(e.caption_text(&cue("Ну, исправлено.")), "Ну, исправлено.");
        assert_eq!(
            e.caption_text(&Phrase {
                speaker: 0,
                t0: 14.,
                t1: 15.,
                ..original.clone()
            }),
            original.text
        );
        e.mask_subtitles = false;
        assert_eq!(e.caption_text(&original), original.text);
        e.mask_subtitles = true;
        e.ranges[0].cut = true;
        assert_eq!(e.caption_text(&original), original.text);
        e.ranges[0].cut = false;
        e.ranges[0].beep = 0.;
        assert_eq!(e.caption_text(&original), original.text);
        e.ranges[0].beep = censor::DEFAULT;
        e.ranges[0].t0 += 1.;
        e.ranges[0].t1 += 1.;
        assert_eq!(e.caption_text(&original), original.text);
        e.a -= 1.;
        assert_eq!(e.caption_text(&original), "Ну, ******!\nИ всё.");
        e.ranges.clear();
        assert_eq!(e.caption_text(&original), original.text);
        assert_eq!(e.subs[0], original);
        assert_eq!(e.words[0].text, "дерьмо!");
    }

    #[test]
    fn caption_censor_split_and_repeated_words_do_not_hide_neighbours() {
        let mut e = Edit {
            a: 10.,
            b: 20.,
            ..Default::default()
        };
        let asr = [
            word(12.0, "ну,дерьмо!"),
            word(12.6, "fu"),
            word(12.92, "ck"),
        ];
        let found = censor::suggested(&asr, e.a, e.b, &[]);
        e.add_speech_beeps(found, Some(&asr));
        assert_eq!(
            e.caption_text(&cue("Ну,дерьмо? fu ck!")),
            "Ну,******? ** **!"
        );
        assert!(e.words.is_empty());
        e.remember_caption_word(word(13.6, "Да"));
        assert_eq!(e.caption_text(&cue("Да или да?")), "Да или да?");
        e.ranges.push(Range {
            t0: 3.6,
            t1: 3.95,
            cut: false,
            beep: 0.5,
            sound: Default::default(),
        });
        assert_eq!(e.caption_text(&cue("Да или да?")), "Да или **?");
    }

    #[test]
    fn caption_censor_draft_roundtrip_and_legacy_opt_in() {
        let e = sample();
        let mut raw = serde_json::to_value(&e).unwrap();
        let loaded: Edit = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(loaded.sub_text(&loaded.subs[0]), e.sub_text(&e.subs[0]));
        raw.as_object_mut().unwrap().remove("mask_subtitles");
        raw.as_object_mut().unwrap().remove("caption_marks");
        let mut old: Edit = serde_json::from_value(raw).unwrap();
        assert!(!old.mask_subtitles);
        assert_eq!(old.caption_text(&old.subs[0]), old.subs[0].text);
        old.mask_subtitles = true;
        old.match_existing_beeps(None);
        assert_eq!(old.ranges.len(), 1);
        assert_eq!(old.sub_text(&old.subs[0]), e.sub_text(&e.subs[0]));
    }

    #[test]
    fn caption_censor_keeps_animation_timing_and_matches_visible_paint() {
        let mut e = sample();
        let raw = e.subs[0].clone();
        let visible = cue("Ну, ******!\nИ всё.");
        for mode in ["Караоке", "Печатается", "Слово крупнее", "Без анимации"]
        {
            e.sub.anim = mode.into();
            for at in [0.12, 0.7, 1.2, 1.9] {
                let state = e.sub_state(&raw, Some(at));
                let painted = e.sub_image(&raw, 640, state);
                e.mask_subtitles = false;
                assert_eq!(state.key(), e.sub_state(&raw, Some(at)).key());
                assert_eq!(painted.as_raw(), e.sub_image(&visible, 640, state).as_raw());
                e.mask_subtitles = true;
            }
        }
    }

    #[test]
    #[ignore = "Needs the offline synthetic speech fixture and FFmpeg."]
    fn caption_censor_exports_real_frames() {
        let profile = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap());
        assert_eq!(profile, crate::store::app_dir());
        let root = profile.parent().unwrap().canonicalize().unwrap();
        assert!(root.join("synthetic-only.flag").is_file());
        assert!(
            std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .starts_with(&root)
        );
        let work = root.join("media");
        for name in ["source.mp4", "observed.json"] {
            assert!(work.join(name).canonicalize().unwrap().starts_with(&root));
        }
        let observed: serde_json::Value =
            serde_json::from_slice(&fs::read(work.join("observed.json")).unwrap()).unwrap();
        crate::ff::GPU_ON.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut e = Edit::open(work.join("source.mp4").to_str().unwrap());
        assert!(e.has_audio && e.dur > 14.8);
        e.mode = "frame".into();
        e.a = observed["a"].as_f64().unwrap();
        e.b = observed["b"].as_f64().unwrap();
        e.words = serde_json::from_value(observed["words"].clone()).unwrap();
        e.subs = serde_json::from_value(observed["subtitles"].clone()).unwrap();
        let found = censor::suggested(&e.words, e.a, e.b, &[]);
        assert_eq!(found.len(), 3);
        e.add_speech_beeps(found, None);
        let shown = e
            .subs
            .iter()
            .map(|p| e.caption_text(p).into_owned())
            .collect::<Vec<_>>();
        let masked: Vec<_> = shown
            .iter()
            .filter(|v| v.contains('*'))
            .map(|v| v.as_str())
            .collect();
        assert_eq!(masked, ["******?", "**********", "*****"]);
        fs::write(
            work.join("visible.json"),
            serde_json::to_vec_pretty(&shown).unwrap(),
        )
        .unwrap();
        for (name, mask) in [("masked.mp4", true), ("audio-only-censor.mp4", false)] {
            e.mask_subtitles = mask;
            let file = work.join(name);
            let duration = e.export_new(&file, &|s| println!("{name}: {s}")).unwrap();
            assert!(file.is_file() && (duration - e.span()).abs() < 0.1);
        }
    }
}
