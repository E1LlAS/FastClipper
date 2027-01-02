//! Chat overlays use the same font rasterizer for editor frames and exports.
use super::{ChatLine, ChatStyle};
use crate::paint::{self, TextStyle};
use ab_glyph::{Font, FontVec, ScaleFont};
use image::{Rgba, RgbaImage};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

const INK: [u8; 3] = [17, 19, 27];
const LIGHT: [u8; 3] = [248, 249, 255];
const PAPER: [u8; 3] = [250, 250, 255];
const DARK: [u8; 3] = [23, 25, 35];
const ACCENTS: [[u8; 3]; 6] = [
    [191, 160, 255],
    [99, 229, 212],
    [255, 156, 196],
    [255, 203, 118],
    [129, 199, 255],
    [163, 225, 123],
];

fn luminance(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(|c| {
        let v = c as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

// Blend toward the nearest legible shade, keeping the streamer's own hue.
// Worst-case plates: Classic over white, Bubble over black.
fn author_color(msg: &ChatLine, style: ChatStyle) -> [u8; 3] {
    let light = style == ChatStyle::Bubble;
    let base = msg.color.unwrap_or_else(|| {
        let key = msg
            .author
            .bytes()
            .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
        let color = ACCENTS[key % ACCENTS.len()];
        if light {
            color.map(|c| (c as f32 * 0.54) as u8)
        } else {
            color
        }
    });
    let target = if light { 0. } else { 255. };
    let mix = |t: f32| base.map(|c| (c as f32 + (target - c as f32) * t).round() as u8);
    let pass = |c| {
        if light {
            luminance(c) <= 0.149
        } else {
            luminance(c) >= 0.35
        }
    };
    if pass(base) {
        return base;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..8 {
        let mid = (lo + hi) * 0.5;
        if pass(mix(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    mix(hi)
}

struct Faces(Vec<Arc<FontVec>>);

impl Faces {
    fn new(name: &str) -> Option<Self> {
        let mut faces = Vec::new();
        for candidate in [name, "Segoe UI Bold", "Segoe UI Emoji", "Segoe UI Symbol"] {
            if !candidate.is_empty()
                && let Some(face) = paint::font(candidate)
                && !faces.iter().any(|f| Arc::ptr_eq(f, &face))
            {
                faces.push(face);
            }
        }
        (!faces.is_empty()).then_some(Self(faces))
    }

    fn face(&self, s: &str) -> usize {
        self.0
            .iter()
            .position(|f| s.chars().all(|c| f.glyph_id(c).0 != 0))
            .unwrap_or(0)
    }
}

// Store whole graphemes and widths at unit size. Word wrapping and fitting
// then never need to rasterize a provisional line or split a joined emoji.
struct Letter {
    s: String,
    face: usize,
    color: [u8; 3],
    width: f32,
    kern: f32,
}

fn append(dst: &mut Vec<Letter>, faces: &Faces, text: &str, color: [u8; 3]) {
    for cluster in text.graphemes(true) {
        let mut s = if cluster.chars().all(char::is_whitespace) {
            if dst.last().is_none_or(|c| c.s == " ") {
                continue;
            }
            " ".to_owned()
        } else {
            // The monochrome outlines don't implement emoji variations.
            cluster
                .chars()
                .filter(|&c| {
                    !c.is_control()
                        && !matches!(c,
                            '\u{fe0e}' | '\u{fe0f}' | '\u{200b}'..='\u{200f}'
                            | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}'
                        )
                })
                .collect()
        };
        if s.is_empty() {
            continue;
        }
        // Regional indicators have no flag ligature in the Windows outline
        // font. Use the actual country code instead of two missing glyphs.
        if s.chars().all(|c| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)) {
            s = s
                .chars()
                .map(|c| (b'A' + (c as u32 - 0x1f1e6) as u8) as char)
                .collect();
        }
        let face = faces.face(&s);
        let f = &*faces.0[face];
        let width = paint::width(f, 1., &s);
        if !width.is_finite() || width < 0. {
            continue;
        }
        let kern = dst
            .last()
            .filter(|c| c.face == face && c.color == color)
            .map_or(0., |prev| {
                let sf = f.as_scaled(1.);
                sf.kern(
                    f.glyph_id(prev.s.chars().next_back().unwrap()),
                    f.glyph_id(s.chars().next().unwrap()),
                )
            });
        dst.push(Letter {
            s,
            face,
            color,
            width,
            kern,
        });
    }
}

struct Paragraph {
    letters: Vec<Letter>,
    scale: f32,
}

fn message(faces: &Faces, msg: &ChatLine, style: ChatStyle) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut letters = Vec::new();
    if !msg.author.trim().is_empty() {
        let color = author_color(msg, style);
        append(&mut letters, faces, msg.author.trim(), color);
        if style == ChatStyle::Classic {
            append(&mut letters, faces, ": ", color);
        } else if !letters.is_empty() {
            paragraphs.push(Paragraph {
                letters: std::mem::take(&mut letters),
                scale: if style == ChatStyle::Big { 0.65 } else { 0.82 },
            });
        }
    }
    let body = if style == ChatStyle::Bubble {
        DARK
    } else {
        LIGHT
    };
    append(&mut letters, faces, msg.text.trim(), body);
    if !letters.is_empty() {
        paragraphs.push(Paragraph { letters, scale: 1. });
    }
    paragraphs
}

struct Row<'a> {
    chars: &'a [Letter],
    width: f32,
    size: f32,
}

fn wrap<'a>(p: &'a Paragraph, size: f32, room: f32, rows: &mut Vec<Row<'a>>) -> Option<()> {
    let size = size * p.scale;
    let mut start = 0;
    while start < p.letters.len() {
        if p.letters[start].s == " " {
            start += 1;
            continue;
        }
        let mut end = start;
        let mut width = 0.;
        let mut split = None;
        while let Some(c) = p.letters.get(end) {
            if c.s == " " {
                split = Some((end, width));
            }
            let next = width + size * (c.width + if end == start { 0. } else { c.kern });
            if next > room {
                if let Some((at, w)) = split {
                    end = at;
                    width = w;
                }
                break;
            }
            width = next;
            end += 1;
        }
        if end == start {
            return None;
        }
        rows.push(Row {
            chars: &p.letters[start..end],
            width,
            size,
        });
        start = end;
    }
    Some(())
}

struct Group<'a> {
    rows: Vec<Row<'a>>,
    width: f32,
    height: f32,
}

struct Layout<'a> {
    groups: Vec<Group<'a>>,
    width: f32,
    height: f32,
    size: f32,
    px: f32,
    py: f32,
    gap: f32,
}

fn layout(
    messages: &[Vec<Paragraph>],
    bounds: (f32, f32),
    size: f32,
    style: ChatStyle,
) -> Option<Layout<'_>> {
    let (px, py, gap) = match style {
        ChatStyle::Classic => (0.43, 0.07, 0.13),
        ChatStyle::Bubble => (0.5, 0.23, 0.18),
        ChatStyle::Big => (0.25, 0.16, 0.12),
    };
    let (px, py, gap) = (px * size, py * size, gap * size);
    let edge = if style == ChatStyle::Classic {
        size * 0.18
    } else {
        0.
    };
    let mut height = 2. * edge;
    let mut width = 0f32;
    let mut groups = Vec::new();
    for message in messages {
        let mut rows = Vec::new();
        for p in message {
            wrap(p, size, bounds.0 - 2. * px, &mut rows)?;
        }
        let w = 2. * px + rows.iter().map(|r| r.width).fold(0., f32::max);
        let h = 2. * py + rows.iter().map(|r| r.size).sum::<f32>();
        if !groups.is_empty() {
            height += gap;
        }
        height += h;
        if w > bounds.0 || height > bounds.1 || !height.is_finite() {
            return None;
        }
        width = width.max(w);
        groups.push(Group {
            rows,
            width: w,
            height: h,
        });
    }
    Some(Layout {
        groups,
        width,
        height,
        size,
        px,
        py,
        gap,
    })
}

fn draw_row(img: &mut RgbaImage, faces: &Faces, row: &Row<'_>, mut x: f32, y: f32, big: bool) {
    // Render one mask per run so the selected face can kern adjacent letters.
    let mut i = 0;
    while i < row.chars.len() {
        let first = &row.chars[i];
        let f = &*faces.0[first.face];
        let mut run = String::new();
        while let Some(c) = row.chars.get(i) {
            if (c.face, c.color) != (first.face, first.color) {
                break;
            }
            run.push_str(&c.s);
            i += 1;
        }
        let (asc, desc) = paint::vmetrics(f, row.size);
        let baseline = y + row.size * 0.5 + (asc + desc) * 0.41;
        let radius = (row.size * 0.055).round().max(1.) as usize;
        let st = TextStyle {
            fill: first.color,
            stroke: big.then_some((INK, radius)),
            alpha: 1.,
        };
        paint::draw_padded(
            img,
            f,
            row.size,
            &run,
            x,
            baseline,
            &st,
            (row.size * 0.18).ceil() as i32 + 3,
        );
        x += paint::width(f, row.size, &run);
    }
}

fn draw(faces: &Faces, layout: Layout<'_>, style: ChatStyle) -> RgbaImage {
    let Layout {
        groups,
        width,
        height,
        size,
        px,
        py,
        gap,
    } = layout;
    let mut img = RgbaImage::new(width.ceil() as u32, height.ceil() as u32);
    let mut y = 0.;
    if style == ChatStyle::Classic {
        let r = (size * 0.34).min(width.min(height) * 0.48);
        paint::fill_rounded(
            &mut img,
            0.,
            0.,
            width,
            height,
            r,
            Rgba([INK[0], INK[1], INK[2], 219]),
        );
        y += size * 0.18;
    }
    for group in groups {
        let left = if style == ChatStyle::Bubble {
            (width - group.width) * 0.5
        } else {
            0.
        };
        if style == ChatStyle::Bubble {
            let right = left + group.width;
            let bottom = y + group.height;
            let shade = size * 0.05;
            let r = (size * 0.55).min(group.width.min(group.height - shade) * 0.48);
            paint::fill_rounded(
                &mut img,
                left,
                y + shade,
                right,
                bottom,
                r,
                Rgba([17, 19, 27, 64]),
            );
            paint::fill_rounded(
                &mut img,
                left,
                y,
                right,
                bottom - shade,
                r,
                Rgba([PAPER[0], PAPER[1], PAPER[2], 246]),
            );
        }
        let mut top = y + py;
        for row in group.rows {
            let big = style == ChatStyle::Big;
            let x = if big {
                (width - row.width) * 0.5
            } else {
                left + px
            };
            draw_row(&mut img, faces, &row, x, top, big);
            top += row.size;
        }
        y += group.height + gap;
    }
    img
}

/// Size is in pixels relative to the 1080px short side. Every stack keeps a
/// single scale and is centered on the caller's placement in all three styles.
pub(crate) fn render(
    frame: (u32, u32),
    font: &str,
    size: f32,
    style: ChatStyle,
    lines: &[&ChatLine],
) -> Option<RgbaImage> {
    let (w, h) = frame;
    if w.min(h) < 64 || lines.is_empty() {
        return None;
    }
    let faces = Faces::new(font)?;
    let mut messages: Vec<_> = lines
        .iter()
        .rev()
        .filter(|m| !m.text.trim().is_empty())
        .map(|m| message(&faces, m, style))
        .filter(|m| !m.is_empty())
        .take(4)
        .collect();
    if messages.is_empty() {
        return None;
    }
    messages.reverse();
    let bounds = (
        (w as f32 * if w > h { 0.55 } else { 0.85 })
            .floor()
            .min(4096.),
        (h as f32 * if w > h { 0.50 } else { 0.42 })
            .floor()
            .min(3072.),
    );
    let size = if size.is_finite() {
        size.clamp(28., 96.)
    } else {
        56.
    };
    let factor = if style == ChatStyle::Big { 1.36 } else { 1. };
    let requested = (size * factor * w.min(h) as f32 / 1080.).clamp(3., 380.);
    let fit = |s| layout(&messages, bounds, s, style);
    if let Some(full) = fit(requested) {
        return Some(draw(&faces, full, style));
    }

    // Wrap first, then shrink the whole stack only if it still can't fit.
    // No silent truncation of the body or of earlier selected messages.
    let (mut lo, mut hi) = (1., requested);
    let mut best = fit(lo)?;
    for _ in 0..11 {
        let mid = (lo + hi) * 0.5;
        if let Some(fits) = fit(mid) {
            lo = mid;
            best = fits;
        } else {
            hi = mid;
        }
    }
    Some(draw(&faces, best, style))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FONT: &str = "Segoe UI Bold";

    #[test]
    fn wraps_at_spaces_and_preserves_a_whole_emoji_when_breaking_a_word() {
        let text = "Да 👩‍💻🔥АБВГД";
        let p = Paragraph {
            letters: text
                .graphemes(true)
                .map(|s| Letter {
                    s: s.to_owned(),
                    face: 0,
                    color: LIGHT,
                    width: 1.,
                    kern: 0.,
                })
                .collect(),
            scale: 1.,
        };
        let mut rows = Vec::new();
        wrap(&p, 10., 40., &mut rows).unwrap();
        let actual: Vec<String> = rows
            .iter()
            .map(|r| r.chars.iter().map(|c| c.s.as_str()).collect())
            .collect();
        assert_eq!(actual, ["Да", "👩‍💻🔥АБ", "ВГД"]);
    }

    #[test]
    fn keeps_nicknames_legible_on_both_plates() {
        for rgb in [[0, 0, 0], [255, 255, 255], [30, 20, 90], [250, 248, 3]] {
            let line = ChatLine::new(0., "Зритель", "Привет", Some(rgb)).unwrap();
            assert!(luminance(author_color(&line, ChatStyle::Classic)) >= 0.35);
            assert!(luminance(author_color(&line, ChatStyle::Bubble)) <= 0.149);
        }
    }

    #[test]
    fn no_empty_overlays() {
        let line = ChatLine::default();
        assert!(render((1080, 1920), FONT, 56., ChatStyle::Classic, &[]).is_none());
        assert!(render((0, 720), FONT, 56., ChatStyle::Big, &[&line]).is_none());
        assert!(render((1280, 720), FONT, 56., ChatStyle::Bubble, &[&line]).is_none());
    }

    #[test]
    fn long_messages_fit_in_both_orientations() {
        if paint::font(FONT).is_none() {
            return;
        }
        let long = ChatLine::new(0., &"Ш".repeat(32), &"🚀ШW🥰".repeat(60), None).unwrap();
        for (w, h) in [(720, 1280), (1920, 1080)] {
            for style in [ChatStyle::Classic, ChatStyle::Bubble, ChatStyle::Big] {
                let img = render((w, h), FONT, 96., style, &[&long; 4]).unwrap();
                assert!(img.width() <= w * if w > h { 55 } else { 85 } / 100);
                assert!(img.height() <= h * if w > h { 50 } else { 42 } / 100);
                assert!(img.pixels().any(|p| p[3] > 245));
                assert_eq!(img.get_pixel(0, 0)[3], 0);
            }
        }
    }

    #[test]
    fn bubble_count_scale_and_repeatability() {
        if paint::font(FONT).is_none() {
            return;
        }
        let line = ChatLine::new(0., "Ваня", "Ого! 🔥", None).unwrap();
        let make = |n: usize, size| {
            render(
                (1080, 1920),
                FONT,
                size,
                ChatStyle::Bubble,
                &[&line; 5][..n],
            )
            .unwrap()
        };
        let img = make(4, 56.);
        assert!(img == make(5, 56.));
        assert!(make(1, 40.).width() < make(1, 72.).width());
        let mut in_bubble = false;
        let mut count = 0;
        for mut row in img.rows() {
            let filled = row.any(|p| p[3] > 0);
            if filled && !in_bubble {
                count += 1;
            }
            in_bubble = filled;
        }
        assert_eq!(count, 4);
    }
}
