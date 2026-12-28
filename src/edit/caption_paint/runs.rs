//! Position the prefix, highlighted span and suffix before rasterization.
//! The plate and line breaks stay stable throughout the cue.
use super::{FontVec, highlight, layout::Row, paint};

pub(super) struct Run<'a> {
    pub text: &'a str,
    pub x: f32,
    pub size: f32,
    pub active: bool,
}

pub(super) struct PaintLine<'a> {
    pub runs: [Run<'a>; 3],
    pub width: f32,
    pub plate_width: f32,
}

impl<'a> PaintLine<'a> {
    pub fn new(
        row: &Row<'a>,
        font: &FontVec,
        size: f32,
        zoom: f32,
        karaoke: bool,
        word: i32,
        chars: i32,
    ) -> Self {
        let line = row.text;
        let visible = row.visible(chars);
        let span = usize::try_from(word)
            .ok()
            .and_then(|i| {
                highlight(
                    visible,
                    i,
                    row.first_word,
                    visible.split_whitespace().count(),
                    karaoke,
                )
            })
            .unwrap_or(visible.len()..visible.len());
        let (before, rest) = visible.split_at(span.start);
        let (active, after) = rest.split_at(span.len());
        let active_x = paint::width(font, size, before);
        let after_x = active_x + paint::width(font, size * zoom, active);
        // Keep the typewriter's original start even while the suffix is hidden.
        let width = if visible.len() < line.len() {
            paint::width(font, size, line)
        } else {
            after_x + paint::width(font, size, after)
        };
        let plate_width = if zoom > 1. {
            let longest = line
                .split_whitespace()
                .map(|w| paint::width(font, size, w))
                .fold(0., f32::max);
            (paint::width(font, size, line) + (zoom - 1.) * longest).max(width)
        } else {
            width
        };
        Self {
            runs: [
                Run {
                    text: before,
                    x: 0.,
                    size,
                    active: false,
                },
                Run {
                    text: active,
                    x: active_x,
                    size: size * zoom,
                    active: true,
                },
                Run {
                    text: after,
                    x: after_x,
                    size,
                    active: false,
                },
            ],
            width,
            plate_width,
        }
    }
}
