//! Keep both languages on the same timed cue. The source is checked against
//! the text after masking, including when a beep is moved or removed.
use super::{CaptionMode, Edit, Phrase};
use std::borrow::Cow;

impl Edit {
    fn needs_translation(&self, cue: &Phrase) -> bool {
        let source = self.caption_text(cue);
        !source.trim().is_empty() && self.translation_for(cue, &source).is_none()
    }

    pub(crate) fn translation_gaps(&self) -> (usize, Option<usize>) {
        if self.caption_mode == CaptionMode::Original || self.caption_language.is_empty() {
            return (0, None);
        }
        let mut missing = self
            .subs
            .iter()
            .enumerate()
            .filter_map(|(i, cue)| self.needs_translation(cue).then_some(i));
        match missing.next() {
            Some(first) => (1 + missing.count(), Some(first)),
            None => (0, None),
        }
    }

    /// The inspector lists all cues, but the export warning is for this cut.
    /// A cue can have multiple visible runs when another caption overlaps it.
    pub(crate) fn exported_translation_gaps(&self) -> usize {
        if self.caption_mode == CaptionMode::Original || self.caption_language.is_empty() {
            return 0;
        }
        let mut seen = vec![false; self.subs.len()];
        self.output_caption_runs()
            .into_iter()
            .filter(|run| {
                !std::mem::replace(&mut seen[run.index], true)
                    && self.needs_translation(&self.subs[run.index])
            })
            .count()
    }

    fn translation_for<'a>(&self, cue: &'a Phrase, source: &str) -> Option<&'a str> {
        let translated = cue.translation.as_ref()?;
        (matches!(self.caption_language.as_str(), "ru" | "en" | "uk")
            && translated.language == self.caption_language
            && translated.source == source
            && !source.trim().is_empty()
            && !translated.text.trim().is_empty())
        .then_some(translated.text.as_str())
    }

    pub(crate) fn current_translation<'a>(&self, cue: &'a Phrase) -> Option<&'a str> {
        self.translation_for(cue, &self.caption_text(cue))
    }

    pub(super) fn caption_parts<'a>(&self, cue: &'a Phrase) -> (Cow<'a, str>, Option<&'a str>) {
        let source = self.caption_text(cue);
        match (self.caption_mode, self.translation_for(cue, &source)) {
            (CaptionMode::Translated, Some(text)) => (Cow::Borrowed(text), None),
            (CaptionMode::Both, Some(text)) => (source, Some(text)),
            _ => (source, None),
        }
    }

    pub(crate) fn visible_caption<'a>(&self, cue: &'a Phrase) -> Cow<'a, str> {
        let (mut text, second) = self.caption_parts(cue);
        if let Some(translation) = second {
            let first = text.to_mut();
            first.push('\n');
            first.push_str(translation);
        }
        text
    }

    pub(crate) fn caption_label(&self, cue: &Phrase) -> String {
        fn append_line(out: &mut String, text: &str) {
            for (index, word) in text.split_whitespace().enumerate() {
                if index > 0 {
                    out.push(' ');
                }
                out.push_str(word);
            }
        }
        let (first, second) = self.caption_parts(cue);
        let mut label = String::with_capacity(first.len() + second.map_or(0, |s| s.len() + 4));
        append_line(&mut label, &first);
        if let Some(other) = second {
            label.push_str(" · ");
            append_line(&mut label, other);
        }
        label
    }

    pub(crate) fn join_captions(&mut self, i: usize) -> bool {
        if i >= self.subs.len().saturating_sub(1) {
            return false;
        }
        let next = self.subs.remove(i + 1);
        let cue = &mut self.subs[i];
        if cue.speaker != next.speaker {
            cue.speaker = 0;
        }
        cue.text.push(' ');
        cue.text.push_str(&next.text);
        cue.t1 = cue.t1.max(next.t1);
        cue.translation = match (cue.translation.take(), next.translation) {
            (Some(mut first), Some(last)) if first.language == last.language => {
                // Preserve both original snapshots. If the combined mask is
                // different, translation_for will require a fresh translation.
                if first.text.trim().is_empty()
                    || last.text.trim().is_empty()
                    || first.source.is_empty()
                    || last.source.is_empty()
                {
                    first.source.clear();
                } else {
                    first.source.push(' ');
                    first.source.push_str(&last.source);
                }
                first.text.push(' ');
                first.text.push_str(&last.text);
                first.manual |= last.manual;
                Some(first)
            }
            // A partial translation remains available to the editor, but it
            // must never be shown in place of the newly joined sentence.
            (first, last) => first
                .into_iter()
                .chain(last)
                .max_by_key(|t| (t.manual, t.language == self.caption_language))
                .map(|mut draft| {
                    draft.source.clear();
                    draft
                }),
        };
        true
    }
}

#[cfg(test)]
mod tests;
