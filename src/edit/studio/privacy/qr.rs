//! Locate QR finder patterns without decoding or recording their payload.
use super::{Rect4, area, intersection};
#[derive(Clone, Copy, Debug)]
struct Finder {
    x: f64,
    y: f64,
    module: f64,
    votes: usize,
}

fn score(runs: [usize; 5]) -> Option<f64> {
    let module = runs.iter().sum::<usize>() as f64 / 7.;
    if module < 0.92 || runs.contains(&0) {
        return None;
    }
    for (i, n) in runs.iter().enumerate() {
        let expected = if i == 2 { 3. * module } else { module };
        if (*n as f64 - expected).abs() > 0.62 * expected {
            return None;
        }
    }
    Some(module)
}
fn vertical(
    gray: &[u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    level: u8,
    limit: usize,
) -> Option<(f64, f64)> {
    let dark = |v: usize| gray[v * w + x] < level;
    if !dark(y) {
        return None;
    }
    let mut runs = [0; 5];
    let mut top = y;
    for i in [2, 1, 0] {
        while top > 0 && dark(top - 1) == (i != 1) {
            if runs[i] >= limit {
                return None;
            }
            runs[i] += 1;
            top -= 1;
        }
    }
    let mut bottom = y;
    for i in [2, 3, 4] {
        while bottom < h && dark(bottom) == (i != 3) {
            if runs[i] >= limit {
                return None;
            }
            runs[i] += 1;
            bottom += 1;
        }
    }
    let module = score(runs)?;
    Some((top as f64 + (bottom - top) as f64 / 2., module))
}

pub(super) fn find(gray: &[u8], w: usize, h: usize) -> Vec<Rect4> {
    if w < 21 || h < 21 || w.checked_mul(h) != Some(gray.len()) {
        return vec![];
    }
    let mut nodes: Vec<Finder> = Vec::new();
    let mut out = Vec::new();
    for level in [126u8, 185u8] {
        for y in 0..h {
            let row = &gray[y * w..(y + 1) * w];
            let mut runs = [0; 5];
            let mut black = row[0] < level;
            for x in 0..=w {
                let dark = x < w && row[x] < level;
                if dark == black {
                    runs[4] += 1;
                    continue;
                }
                if black && let Some(module) = score(runs) {
                    let cx = x - runs[4] - runs[3] - runs[2] / 2 - 1;
                    if let Some((cy, vscale)) =
                        vertical(gray, w, h, cx, y, level, (module * 6.).ceil() as usize)
                        && (vscale / module - 1.).abs() < 0.45
                    {
                        let cx = cx as f64 + 0.5;
                        if let Some(pt) = nodes.iter_mut().find(|f| {
                            (f.x - cx).abs() < 2. * module && (f.y - cy).abs() < 2. * module
                        }) {
                            let old = pt.votes as f64;
                            pt.x = (pt.x * old + cx) / (old + 1.);
                            pt.y = (pt.y * old + cy) / (old + 1.);
                            pt.module = (pt.module * old + module) / (old + 1.);
                            pt.votes += 1;
                        } else if nodes.len() < 512 {
                            nodes.push(Finder {
                                x: cx,
                                y: cy,
                                module,
                                votes: 1,
                            });
                        }
                    }
                }
                runs.rotate_left(1);
                runs[4] = 1;
                black = dark;
            }
        }
        if nodes.len() >= 3 {
            break;
        }
    }
    nodes.retain(|p| p.votes >= 2);
    nodes.sort_by_key(|f| std::cmp::Reverse(f.votes));
    nodes.truncate(44);
    for a in &nodes {
        for (i, b) in nodes.iter().enumerate() {
            let (dx, dy) = (a.x - b.x, a.y - b.y);
            let d = dx.hypot(dy);
            if !(11.0..=180.0).contains(&(d / a.module)) || (b.module / a.module - 1.).abs() > 0.4 {
                continue;
            }
            for c in &nodes[i + 1..] {
                let (u, v) = (a.x - c.x, a.y - c.y);
                let length = u.hypot(v);
                if (length / d - 1.).abs() > 0.25
                    || (c.module / a.module - 1.).abs() > 0.4
                    || (dx * u + dy * v).abs() > 0.22 * d * length
                {
                    continue;
                }
                let margin = a.module * 5.2;
                let x = [a.x, b.x, c.x, b.x + c.x - a.x];
                let y = [a.y, b.y, c.y, b.y + c.y - a.y];
                let r = [
                    (x.into_iter().fold(w as f64, f64::min) - margin) / w as f64,
                    (y.into_iter().fold(h as f64, f64::min) - margin) / h as f64,
                    (x.into_iter().fold(0., f64::max) + margin) / w as f64,
                    (y.into_iter().fold(0., f64::max) + margin) / h as f64,
                ]
                .map(|v| v.clamp(0., 1.));
                if !out
                    .iter()
                    .any(|&old| intersection(r, old) > area(r).min(area(old)) * 0.6)
                {
                    out.push(r);
                }
            }
        }
    }
    out
}
#[test]
fn three_finders_are_required_without_reading_any_payload() {
    let mut gray = vec![245u8; 160 * 120];
    for (n, (x, y)) in [(32, 18), (88, 18), (32, 74)].into_iter().enumerate() {
        for j in 0usize..28 {
            for i in 0usize..28 {
                let ring = (i / 4).abs_diff(3).max((j / 4).abs_diff(3));
                if ring != 2 {
                    gray[(y + j) * 160 + x + i] = 10;
                }
            }
        }
        let found = find(&gray, 160, 120);
        if n < 2 {
            assert!(found.is_empty());
        } else {
            assert_eq!(found.len(), 1);
            let r = found[0];
            assert!(r[0] < 0.21 && r[1] < 0.16 && r[2] > 0.72 && r[3] > 0.84);
        }
    }
}
