//! Clip-local chat. Only the messages picked in the editor belong in a video.
//! Capture/archive times are measured from the untrimmed source, before speed changes.
use crate::{edit::{Edit, Text}, editor_ui::sequence::Reel};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) mod load;
mod paint;
pub(crate) mod view;

pub(crate) const MAX_LINES: usize = 12;
const STEP: f64 = 1.5;
pub(crate) const MAX_AUTHOR: usize = 32;
pub(crate) const MAX_MESSAGE: usize = 240;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ChatLine {
    pub at: f64,
    pub author: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    #[serde(default)]
    pub manual: bool,
}

fn clean(s: &str, limit: usize) -> String {
    let normalized: String = s
        .chars()
        .take(limit * 8)
        .filter_map(|ch| match ch {
            '\n' | '\r' | '\t' => Some(' '),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}' => None,
            ch if ch.is_control() => None,
            _ => Some(ch),
        })
        .collect();
    normalized.trim().graphemes(true).take(limit).collect()
}

impl ChatLine {
    pub(crate) fn new(at: f64, author: &str, text: &str, color: Option<[u8; 3]>) -> Option<Self> {
        if !at.is_finite() || at < 0. {
            return None;
        }
        let author = clean(author, MAX_AUTHOR);
        let text = clean(text, MAX_MESSAGE);
        if author.is_empty() || text.is_empty() {
            return None;
        }
        Some(Self {
            at,
            author,
            text,
            color,
            manual: false,
        })
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        !self.manual
            && !other.manual
            && self.author.eq_ignore_ascii_case(&other.author)
            && self.text == other.text
            && (self.at - other.at).abs() < 0.05
    }
}

// Carried through the asynchronous probe, consumed before storing a draft or
// an editor tab. Only an explicit library command can select Archive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ReadFrom {
    Current,
    At(f64),
    Archive,
}

pub(crate) fn open_with_chat(clip: &mut crate::store::Clip, at: Option<f64>) {
    clip.open_chat = Some(at.filter(|t| t.is_finite() && *t >= 0.)
        .map_or(ReadFrom::Current, ReadFrom::At));
}

pub(crate) fn take_chat_view(clip: &mut crate::store::Clip) -> Option<ReadFrom> {
    clip.open_chat.take()
}

pub(crate) fn local(clip: &crate::store::Clip) -> Vec<ChatLine> {
    if !clip.chat_current() { return Vec::new(); }
    let mut lines: Vec<ChatLine> = clip
        .rest
        .get("chat_lines")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .take(400)
        .filter_map(|v| serde_json::from_value::<ChatLine>(v.clone()).ok())
        .filter(|l| !l.manual && (clip.duration <= 0. || l.at < clip.duration))
        .filter_map(|l| ChatLine::new(l.at, &l.author, &l.text, l.color))
        .collect();
    lines.sort_by(|a, b| a.at.total_cmp(&b.at));
    lines
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub(crate) enum ChatStyle {
    #[default]
    Classic,
    Bubble,
    Big,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub line: ChatLine,
    /// Unscaled seconds since the first message in this timeline layer.
    pub delay: f64,
    /// When a montage cuts through a message, the retained piece ends at
    /// that cut. Later edits must not spill onto an inserted clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_for: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ChatGroup {
    pub entries: Vec<Entry>,
    pub style: ChatStyle,
    pub seconds: f64,
    pub limit: usize,
    pub sequence: bool,
}

impl Default for ChatGroup {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            style: ChatStyle::Classic,
            seconds: 4.,
            limit: 4,
            sequence: false,
        }
    }
}

impl ChatGroup {
    fn delay(&self, i: usize) -> f64 {
        if self.sequence {
            i as f64 * STEP
        } else {
            self.entries[i].delay
        }
    }

    pub(crate) fn length(&self) -> f64 {
        (0..self.entries.len())
            .map(|i| self.delay(i) + self.hold(i))
            .fold(0., f64::max)
    }

    /// Bounds of the track include the gaps between pieces. The message's
    /// own hold and the delays of the other entries stay in source seconds.
    pub(crate) fn length_on(&self, origin: f64, reel: Option<&Reel>) -> f64 {
        let Some(reel) = reel else { return self.length() };
        let mut length: f64 = 0.;
        for i in 0..self.entries.len().min(MAX_LINES) {
            self.pieces(i, origin, Some(reel), |_, end, _| length = length.max(end));
        }
        length.max(self.length())
    }

    /// Emit times relative to the group, independent of in-point, cuts,
    /// freeze frames and export speed. The third coordinate is the original
    /// time at the left edge. Manual captions use the reel's own clock.
    fn pieces(&self, i: usize, origin: f64, reel: Option<&Reel>, mut visit: impl FnMut(f64, f64, f64)) {
        let delay = self.delay(i);
        let duration = self.hold(i);
        if let Some(reel) = reel && !self.entries[i].line.manual {
            reel.chat_windows(origin + delay, duration, |from, to, source| {
                visit(from - origin, to - origin, source)
            });
        } else {
            visit(delay, delay + duration, delay);
        }
    }

    fn hold(&self, i: usize) -> f64 {
        let duration = self.seconds.clamp(0.5, 15.);
        self.entries[i]
            .visible_for
            .map_or(duration, |cap| cap.clamp(0., duration))
    }

    /// Intersect individual windows with one retained (or duplicated) part.
    /// The new group may start later than its old bounding box.
    pub(crate) fn retain_window(
        &mut self, from: f64, to: f64, source_shift: f64, origin: f64, reel: Option<&Reel>,
    ) -> f64 {
        let mut entries = Vec::new();
        for i in 0..self.entries.len().min(MAX_LINES) {
            // A second montage can trim away the first piece or keep only
            // an insert. Measure the cap in source time so a missing original
            // frame is charged once, and inserted footage costs nothing.
            let mut first = None;
            let mut duration = 0.;
            self.pieces(i, origin, reel, |a, b, source| {
                let start = a.max(from);
                let end = b.min(to);
                if end - start > 0.00001 {
                    let (_, source_start) = *first.get_or_insert((start, source + (start - a)));
                    duration = source + (end - a) - source_start;
                }
            });
            let Some((start, _)) = first else {
                continue;
            };
            let mut item = self.entries[i].clone();
            item.line.at = (item.line.at + source_shift).max(0.);
            item.delay = start - from;
            if duration + 1e-6 < self.seconds {
                item.visible_for = Some(duration);
            }
            entries.push(item);
        }
        // A trim inside an insert can leave a manual message before the
        // resumed source row. Keep the new group anchored at its first frame.
        entries.sort_by(|a, b| a.delay.total_cmp(&b.delay));
        let offset = entries.first().map_or(0., |e| e.delay);
        for item in &mut entries {
            item.delay -= offset;
        }
        self.entries = entries;
        // The exact on-screen schedule has been baked into the new pieces.
        self.sequence = false;
        offset
    }

    pub(crate) fn at(&self, start: f64, index: usize) -> f64 {
        start + self.delay(index)
    }

    pub(crate) fn insertion(&self, start: f64, at: f64) -> (usize, f64) {
        if self.entries.is_empty() || at < start {
            return (0, at);
        }
        let index = self
            .entries
            .partition_point(|entry| entry.delay <= at - start);
        (
            index,
            if self.sequence {
                start + index as f64 * STEP
            } else {
                at
            },
        )
    }

    /// Keep a manual move of the group intact, including when a previous
    /// timestamp is added to the selection out of order.
    pub(crate) fn push(&mut self, start: &mut f64, at: f64, line: ChatLine) -> bool {
        if !at.is_finite()
            || self.entries.len() >= MAX_LINES
            || self.entries.iter().any(|e| e.line.matches(&line))
        {
            return false;
        }
        let (index, _) = self.insertion(*start, at);
        if self.entries.is_empty() {
            *start = at;
        }
        if at < *start {
            for e in &mut self.entries {
                e.delay += *start - at;
            }
            *start = at;
        }
        let delay = at - *start;
        self.entries.insert(
            index,
            Entry {
                line,
                delay,
                visible_for: None,
            },
        );
        true
    }

    pub(crate) fn remove(&mut self, start: &mut f64, i: usize) {
        if i >= self.entries.len() {
            return;
        }
        self.entries.remove(i);
        if let Some(first) = self.entries.first() {
            let shift = first.delay;
            // Deleting the first item advances by one display step in
            // sequence mode. Keep the remaining source-time gaps intact.
            if i == 0 {
                *start += if self.sequence { STEP } else { shift };
            }
            for item in &mut self.entries {
                item.delay -= shift;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn schedule(&self, start: f64, span: f64, map: &dyn Fn(f64) -> f64) -> Schedule {
        self.schedule_on(start, &Edit { b: span, ..Default::default() }, map)
    }

    /// Map each retained edge exactly once. Cuts collapse a window, hold
    /// frames extend one. The video clock does not advance during a freeze.
    pub(crate) fn schedule_on(&self, start: f64, edit: &Edit, map: &dyn Fn(f64) -> f64) -> Schedule {
        let span = edit.span();
        let count = self.entries.len().min(MAX_LINES);
        let mut windows = Vec::with_capacity(count);
        for i in 0..count {
            self.pieces(i, edit.a + start, edit.reel.as_ref(), |a, b, _| {
                let (begin, end) = (start + a, start + b);
                if begin.is_finite() && end.is_finite() && end > 0. && begin < span {
                    windows.push((i, map(begin.max(0.)), map(end.min(span))));
                }
            });
        }
        Schedule {
            windows,
            limit: self.limit.clamp(1, 4),
        }
    }
}

pub(crate) struct Schedule {
    // A row may span several disjoint portions of the original video.
    // Its bit stays the same across all of them.
    windows: Vec<(usize, f64, f64)>,
    limit: usize,
}

impl Schedule {
    /// At most two transitions per piece. Inspect those output frames
    /// instead of sampling a long clip or trusting sub-frame timestamps.
    pub(crate) fn on_frames(&self, total: f64) -> (u16, bool) {
        let frames = (total * 30.).round().max(1.);
        let mut shown = 0u16;
        let mut too_late = false;
        for &(_, from, to) in &self.windows {
            if to <= from {
                continue;
            }
            for t in [from, to] {
                let frame = ((t - 1e-8) * 30.).ceil().max(0.);
                if frame < frames {
                    shown |= self.mask(frame / 30.).unwrap_or(0);
                } else if t == from {
                    too_late = true;
                }
            }
        }
        (shown, too_late)
    }

    pub(crate) fn mask(&self, t: f64) -> Option<u16> {
        let mut count = 0;
        let mut mask = 0;
        for &(i, a, b) in self.windows.iter().rev() {
            if t + 1e-8 >= a && t + 1e-8 < b && mask & (1u16 << i) == 0 {
                mask |= 1u16 << i;
                count += 1;
                if count == self.limit {
                    break;
                }
            }
        }
        (mask != 0).then_some(mask)
    }
}

impl Text {
    pub(crate) fn overlay_image(
        &self,
        w: u32,
        h: u32,
        st: crate::edit::TextSt,
    ) -> Option<image::RgbaImage> {
        let Some(chat) = &self.chat else {
            return self.image(w, h, st.chars);
        };
        let visible: Vec<_> = chat
            .entries
            .iter()
            .take(MAX_LINES)
            .enumerate()
            .filter(|(i, _)| st.chat_mask & (1u16 << i) != 0)
            .map(|(_, entry)| &entry.line)
            .take(4)
            .collect();
        if visible.is_empty() {
            return None;
        }
        paint::render((w, h), &self.font, self.size, chat.style, &visible)
    }
}

#[cfg(test)]
mod tests;
