//! Windows OCR can omit a whole line of repeated digits as decoration.
//! Suggest a review rectangle for a high-contrast, tabular 4×4 pattern
//! without reconstructing the digits or passing pixels outside the app.
use super::Rect4;

// Each block has four equally spaced cells. The three gaps between blocks
// must be wider, and the same column must line up in all four blocks.
fn pitch(centres: &[f32]) -> Option<f32> {
    let step = (centres[7] - centres[4]) / 3.;
    if step < 6. || step > 120. || centres[4] - centres[3] < 1.2 * step {
        return None;
    }
    let group = (centres[15] - centres[3]) / 3.;
    if !(4.2 * step..=5.1 * step).contains(&group) {
        return None;
    }
    let origin = centres[3] - 3. * step;
    for (i, &x) in centres.iter().enumerate() {
        let expected = origin + (i / 4) as f32 * group + (i % 4) as f32 * step;
        if (x - expected).abs() > 0.24 * step {
            return None;
        }
    }
    Some(step)
}

fn bounds(gray: &[u8], w: usize, h: usize, y: usize, dark: bool, xs: &[f32]) -> Option<Rect4> {
    let step = pitch(xs)?;
    let left = (xs[0] - 0.72 * step) as usize;
    let right = ((xs[15] + 0.72 * step).ceil() as usize).min(w);
    let ink = |v: u8| (v < 128) == dark;
    let occupied = |j| gray[j * w + left..j * w + right].iter().copied().any(ink);
    let max = (step * 1.85).ceil() as usize;
    let (mut top, mut end) = (y, y + 1);
    while top > 0 && end - top <= max && occupied(top - 1) {
        top -= 1;
    }
    while end < h && end - top <= max && occupied(end) {
        end += 1;
    }
    let height = end - top;
    if height > max || height < 10 || (height as f32) < step * 1.04 {
        return None;
    }

    // Validate the full ink silhouettes, not just a single scanline.
    // This rejects striped backgrounds, rules, separators and equal bars.
    let mut full = [0.; 16];
    let (mut n, mut x) = (0, left);
    let (mut lightest, mut heaviest) = (usize::MAX, 0usize);
    let column = |i| (top..end).any(|j| ink(gray[j * w + i]));
    while x < right {
        if !column(x) {
            x += 1;
            continue;
        }
        let start = x;
        while x < right && column(x) {
            x += 1;
        }
        let width = x - start;
        if n == 16 || (width as f32) < step * 0.29 || width as f32 > step * 0.98 {
            return None;
        }
        let mut fill = 0;
        for j in top..end {
            let count = gray[j * w + start..j * w + x]
                .iter()
                .filter(|&&v| ink(v))
                .count();
            if count == 0 && (j - top).min(end - 1 - j) > height / 12 {
                return None;
            }
            fill += count;
        }
        let density = fill as f32 / (width * height) as f32;
        if !(0.14..=0.76).contains(&density) {
            return None;
        }
        lightest = lightest.min(fill);
        heaviest = heaviest.max(fill);
        full[n] = (start + x) as f32 * 0.5;
        n += 1;
    }
    // A row of identical decorative marks is not enough evidence by itself.
    if n != 16 || lightest * 10 > heaviest * 9 || (pitch(&full)? - step).abs() > step * 0.18 {
        return None;
    }
    Some([
        left as f64 / w as f64,
        top as f64 / h as f64,
        right as f64 / w as f64,
        end as f64 / h as f64,
    ])
}

pub(super) fn find(gray: &[u8], w: usize, h: usize) -> Vec<Rect4> {
    if w < 96 || h < 10 || w.checked_mul(h) != Some(gray.len()) {
        return Vec::new();
    }
    let mut hits: Vec<Rect4> = Vec::new();
    let mut runs = [Vec::new(), Vec::new()];
    for y in (1..h).step_by(3) {
        runs[0].clear();
        runs[1].clear();
        let row = &gray[y * w..(y + 1) * w];
        let mut start = 0;
        for x in 1..=w {
            let dark = row[start] < 128;
            if x < w && (row[x] < 128) == dark {
                continue;
            }
            runs[dark as usize].push((x + start) as f32 * 0.5);
            start = x;
        }
        for (color, line) in runs.iter().enumerate() {
            for xs in line.windows(16) {
                if xs[15] - xs[0] < 92. || xs[4] - xs[3] < 7. {
                    continue;
                }
                let cx = (xs[0] + xs[15]) as f64 * 0.5 / w as f64;
                let cy = y as f64 / h as f64;
                if hits
                    .iter()
                    .any(|r| r[0] <= cx && cx < r[2] && r[1] <= cy && cy < r[3])
                {
                    continue;
                }
                if let Some(r) = bounds(gray, w, h, y, color == 1, xs) {
                    hits.push(r);
                    if hits.len() == 16 {
                        return hits;
                    }
                }
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(dark: bool, gaps: usize, count: usize, identical: bool) -> Vec<u8> {
        let mut pixels = vec![if dark { 245 } else { 8 }; 400 * 64];
        for i in 0..count {
            let x = 25 + i * 18 + i / 4 * gaps;
            for y in 0..24 {
                for dx in 0..12 {
                    let stroke = if i == 0 && !identical {
                        dx >= 8 || (13..=15).contains(&y) || (y < 14 && dx < 3)
                    } else {
                        (8..11).contains(&dx) || ((4..7).contains(&y) && (3..8).contains(&dx))
                    };
                    if stroke {
                        pixels[(16 + y) * 400 + x + dx] = if dark { 8 } else { 245 };
                    }
                }
            }
        }
        pixels
    }

    #[test]
    fn grouped_digits_give_one_review_region_in_both_polarities() {
        for dark in [true, false] {
            let boxes = find(&pattern(dark, 9, 16, false), 400, 64);
            assert_eq!(boxes.len(), 1);
            let [l, t, r, b] = boxes[0];
            assert!(l <= 25. / 400. && r >= 333. / 400. && t <= 0.25 && b >= 0.625);
        }
    }

    #[test]
    fn partial_rows_even_spacing_repeated_dividers_and_invalid_images_do_not_match() {
        for (gaps, n, same) in [
            (0, 16, false),
            (9, 15, false),
            (9, 16, true),
            (30, 12, false),
        ] {
            assert!(find(&pattern(true, gaps, n, same), 400, 64).is_empty());
        }
        assert!(find(&[], 0, 1).is_empty());
        assert!(find(&[0; 256], 400, 64).is_empty());
        assert!(find(&[], usize::MAX, 64).is_empty());
    }
}
