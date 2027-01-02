//! Build the subtitle's line breaks once at the real output resolution.
//! A soft break never inserts a character or advances the karaoke clock.
use super::{FIRST_ROW, FontVec, LEADING};
use ab_glyph::{Font, ScaleFont};
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Row<'a> {
    pub text: &'a str,
    pub first_word: usize,
    pub(super) first_char: usize,
}

impl<'a> Row<'a> {
    pub fn visible(&self, chars: i32) -> &'a str {
        if chars < 0 {
            return self.text;
        }
        let remaining = (chars as usize).saturating_sub(self.first_char);
        let end = self
            .text
            .char_indices()
            .nth(remaining)
            .map_or(self.text.len(), |(i, _)| i);
        &self.text[..end]
    }
}

pub(in crate::edit) struct Layout<'a> {
    pub(super) rows: Vec<Row<'a>>,
    pub(super) size: f32,
}

// Prefix advances include kerning inside a line. Subtracting the left
// position excludes kerning with a character from the previous line.
struct Cluster {
    byte: usize,
    character: usize,
    word: usize,
    left: f32,
    right: f32,
    space: bool,
}

struct Paragraph<'a> {
    text: &'a str,
    glyphs: Vec<Cluster>,
}

fn measure<'a>(font: &FontVec, text: &'a str) -> Vec<Paragraph<'a>> {
    let font = font.as_scaled(1.0);
    let mut character = 0;
    let mut words = 0usize;
    text.split('\n')
        .map(|text| {
            let mut x = 0.;
            let mut previous = None;
            let mut new_word = true;
            let mut glyphs = Vec::new();
            for (byte, cluster) in text.grapheme_indices(true) {
                let start = character;
                let space = cluster.chars().all(char::is_whitespace);
                if !space && new_word {
                    words += 1;
                }
                new_word = space;
                let mut left = x;
                for (i, c) in cluster.chars().enumerate() {
                    let id = font.glyph_id(c);
                    if let Some(prev) = previous {
                        x += font.kern(prev, id);
                    }
                    if i == 0 {
                        left = x;
                    }
                    x += font.h_advance(id);
                    previous = Some(id);
                    character += 1;
                }
                glyphs.push(Cluster {
                    byte,
                    character: start,
                    word: words.saturating_sub(1),
                    left,
                    right: x,
                    space,
                });
            }
            character += 1; // Explicit newline.
            Paragraph { text, glyphs }
        })
        .collect()
}

fn wrap<'a>(paragraphs: &[Paragraph<'a>], width: f32, limit: usize) -> Option<Vec<Row<'a>>> {
    let mut rows = vec![];
    for p in paragraphs {
        let g = &p.glyphs;
        let mut start = 0;
        if g.iter().all(|c| c.space) {
            if rows.len() >= limit {
                return None;
            }
            rows.push(Row {
                text: "",
                first_char: 0,
                first_word: 0,
            });
            continue;
        }
        while start < g.len() {
            while start < g.len() && g[start].space {
                start += 1;
            }
            if start == g.len() {
                break;
            }
            if rows.len() >= limit {
                return None;
            }
            let mut end = start;
            let mut last_space = None;
            while end < g.len() && g[end].right - g[start].left <= width {
                if g[end].space {
                    last_space = Some(end);
                }
                end += 1;
            }
            if end == start {
                return None;
            }
            if end < g.len()
                && !g[end].space
                && let Some(at) = last_space
            {
                end = at;
            }
            let last = g.get(end).map_or(p.text.len(), |c| c.byte);
            rows.push(Row {
                text: p.text[g[start].byte..last].trim_end(),
                first_char: g[start].character,
                first_word: g[start].word,
            });
            start = end;
        }
    }
    Some(rows)
}

/// Find the largest quarter-pixel size that fits the available baselines.
/// Measure once, so a long imported cue never repeatedly scans its prefixes.
pub(super) fn fit<'a>(
    font: &FontVec,
    text: &'a str,
    size: f32,
    width: f32,
    height: f32,
) -> Option<Layout<'a>> {
    let paragraphs = measure(font, text);
    let try_size = |px: f32| {
        let limit = ((height / px - FIRST_ROW) / LEADING + 1.).floor() as usize;
        wrap(&paragraphs, width / px, limit).map(|rows| Layout { rows, size: px })
    };
    if let Some(layout) = try_size(size) {
        return Some(layout);
    }
    let mut best = try_size(6.)?;
    let (mut lo, mut hi) = (24, (size * 4.).ceil() as i32);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if let Some(layout) = try_size(mid as f32 * 0.25) {
            best = layout;
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(best)
}
