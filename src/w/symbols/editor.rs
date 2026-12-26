//! Editor marks on the same 24-unit grid as the controls.
use super::*;

// Shading follows each moving part. Use the caller's ink for every theme.
fn tint(g: &Pen<'_>, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
    g.fade(alpha)
        .polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)]);
}

pub(super) fn draw(g: &Pen<'_>, code: u16, t: f32) -> bool {
    let k = ease(t);
    match code {
        0xe1d4 => {
            // Open corners keep the crop handles distinct from the frame.
            let x = 17.88 - 3.25 * part(t, 0., 0.78);
            let y = 6.12 + 2.86 * part(t, 0.18, 1.);
            g.weight(1.05)
                .soft(&[(6.12, 2.4), (6.12, 17.88), (21.6, 17.88)], 2.55);
            g.line((2.4, y), (5.97, y));
            g.soft(&[(9.53, y), (x, y), (x, 14.47)], 2.55);
            g.line((x, 18.05), (x, 21.6));
        }
        0xe48a => {
            let c = 12. + 1.93 * k;
            let baseline = 12. - 1.16 * k;
            g.weight(1.1).soft(
                &[
                    (c - 7.86 - 0.42 * k, 8.15),
                    (c - 7.86, 4.05),
                    (c + 7.86, 4.05),
                    (c + 7.86 - 0.42 * k, 8.15),
                ],
                1.56,
            );
            g.weight(1.22).line((c, 4.62), (baseline, 19.74));
            g.line((baseline - 3.17, 19.95), (baseline + 3.17, 19.95));
        }
        0xe1a4 => {
            // Closed captioning. Ink the cue left to right on a lower subtitle baseline.
            g.rect(2., 4.35, 20., 15.3, 2.55);
            for (x, delay) in [(8.7, 0.), (16.55, 0.34)] {
                let cue = part(t, delay, delay + 0.66);
                let write = pulse(cue);
                let center = (x, 11.95 + 1.05 * cue);
                let r = 3.12 - 0.16 * cue;
                let start = 313. - 15. * write;
                let end = 47. + 15. * write;
                g.weight(0.88)
                    .fade(1. - 0.45 * write)
                    .arc(center, r, end, start);
                if write > 0. {
                    let angle = start + (end - start) * cue;
                    g.fade(write).weight(0.98).arc(center, r, start, angle);
                    let pen = turn((x + r, center.1), center, angle);
                    g.fade(write).dot(pen, 1.18);
                }
            }
        }
        0xe2ca => {
            let near = 8.24 - 1.6 * part(t, 0., 0.87);
            let far = 17.38 - 0.69 * k;
            let join = (near + far + 2.4) * 0.5;
            let ridge = [
                (3.12, 10.5 + near - 3.12),
                (near, 10.5),
                (near + 9.32, 19.82),
            ];
            g.weight(0.86).soft(
                &[
                    (join, 10.5 + join - near),
                    (far, 12.9),
                    (21.04, 12.9 + 21.04 - far),
                ],
                1.65,
            );
            g.weight(0.95).soft(&ridge, 2.32);
            g.dot((14.6 + 1.86 * k, 8.64 - 0.29 * k), 1.48 + 0.18 * pulse(t));
            g.rect(2.44, 4., 19.12, 16., 3.89);
        }
        0xe5a2 => {
            for (x, y, w, sign) in [
                (2.9, 4.28, 18.2 - 5.3 * part(t, 0., 0.69), 1.),
                (
                    2.9 + 5.3 * part(t, 0.22, 1.),
                    13.85,
                    18.2 - 5.3 * part(t, 0.22, 1.),
                    -1.,
                ),
            ] {
                g.panel(x, y, w, 5.87, 2.07, 0.08 * k);
                let at = if sign > 0. { x + w - 4.1 } else { x + 4.1 };
                g.weight(0.8).line((at, y + 0.33), (at, y + 5.54));
            }
        }
        0xe432 => {
            // Different positions on the three shafts, centred at each end of the animation.
            for (x, y) in [
                (4.72, 13.43 - 5.22 * part(t, 0., 0.71)),
                (12., 7.53 + 7.65 * part(t, 0.08, 0.89)),
                (19.28, 16.12 - 5.32 * part(t, 0.25, 1.)),
            ] {
                g.weight(0.91).line((x, 3.21), (x, y - 2.43));
                g.weight(0.97).circle((x, y), 2.46);
                g.weight(0.91).line((x, y + 2.43), (x, 20.79));
            }
        }
        0xe210 => {
            let swell = pulse(t);
            let top = (12. - 0.68 * swell, 2.16 + 1.68 * swell);
            let radius = 7.24 + 0.75 * swell;
            let y = 21.84 - radius;
            for side in [-1., 1.] {
                let x = 12. + side * radius;
                g.cubic(top, (12. + side * 2.15, top.1 + 2.57), (x, y - 4.5), (x, y));
            }
            g.arc((12., y), radius, 0., 180.);
            g.weight(0.84)
                .arc((12., y), radius - 3.49, 14. + 56. * k, 68. + 56. * k);
        }
        0xe8c0 => {
            let radius = 8.82;
            let c = (11.42, 12.);
            g.circle(c, radius);
            g.line((11.42, 20.82), (21.74 - 4.15 * k, 20.82));
            let spool = g.turn(c, 118. * k);
            for a in [0., 90., 180., 270.] {
                spool.dot(turn((11.42, 7.37), c, a), 1.82);
            }
            spool.dot(c, 0.93);
        }
        0xe6d6 => {
            let split = 9.85 + 4.22 * part(t, 0., 0.78);
            let head = 9.57 - 1.06 * part(t, 0.29, 1.);
            g.rect(2.56, 4.12, 18.88, 15.76, 3.44);
            g.weight(0.9).line((2.86, head), (21.14, head));
            g.weight(0.9).line((split, head), (split, 19.54));
        }
        0xe58c => {
            let zoom = part(t, 0., 0.8) - 0.07 * part(t, 0.8, 1.);
            let w = 18.65 + 1.43 * zoom;
            let h = 13.7 + 1.35 * zoom;
            g.rect(12. - w / 2., 17.65 - h, w, h, 3.52);
            g.weight(0.74).play(
                10.27 - 0.65 * zoom,
                15.36 + 0.93 * zoom,
                17.65 - h / 2.,
                2.98 + 0.49 * zoom,
                1.,
            );
            g.line((8.65, 21.48), (15.35, 21.48));
        }
        0xe0f6 => {
            let s = 1.05 * part(t, 0., 0.79);
            let front = 2.86 - 0.54 * s;
            let y = 8.05 + 1.85 * k;
            let edge = 17.38 - 1.37 * s;
            let r = 21.34 + 0.35 * s;
            let b = 15.65 - 1.32 * s;
            g.soft(
                &[
                    (7.35 + s, y),
                    (7.35 + s, 3.7 - s),
                    (r, 3.7 - s),
                    (r, b),
                    (edge, b),
                ],
                3.3,
            );
            g.rect(front, y, edge - front, 20.3 + 1. * s - y, 2.84);
            g.weight(0.87)
                .line((front + 0.4, y + 4.15), (edge - 0.4, y + 4.15));
        }
        0xe462 => {
            let divider = 11.4 - 3.68 * k;
            g.rect(3.18, 3.52, 17.64, 16.96, 3.75);
            g.weight(0.96).line((divider, 3.97), (divider, 20.03));
            let x = divider + 3.08;
            for (i, y) in [9.84, 14.18].into_iter().enumerate() {
                g.weight(0.81).line((x, y), (17.65 - (i as f32) * k, y));
            }
        }
        0xe466 => {
            let lift = part(t, 0., 0.79);
            let peel = part(t, 0.23, 1.);
            let y = 7.46 - 1.18 * lift;
            let page = [(12., 2.35), (22., y), (12., 12.57 - 2.36 * lift), (2., y)];
            g.fade(0.06 + 0.22 * lift).solid(&page, 1.45);
            g.outline(&page, 1.45);
            g.soft(
                &[
                    (2.82, 12.18 - peel),
                    (12., 17.06 - 1.28 * peel),
                    (21.18, 12.18 - peel),
                ],
                1.55,
            );
            g.soft(&[(2.82, 16.81), (12., 21.65), (21.18, 16.81)], 1.55);
        }
        0xe50a => {
            // Align center horizontal. Snap the two offset boxes to the centre guide.
            let top = 3.85 * (part(t, 0., 0.36) - part(t, 0.42, 0.77));
            let bottom = 2.1 * (part(t, 0.08, 0.48) - part(t, 0.61, 1.));
            let snap = part(t, 0.67, 1.);
            for (a, b) in [(2.25, 5.), (10., 14.), (19., 21.75)] {
                g.weight(0.86 + 0.24 * snap).line((12., a), (12., b));
            }
            for (x, y, w) in [(6. - top, 5., 12.), (3.75 + bottom, 14., 16.5)] {
                tint(g, x + 0.4, y + 0.4, w - 0.8, 4.2, 0.2 + 0.17 * snap);
                g.rect(x, y, w, 5., 1.35);
            }
        }
        0xe1d6 => {
            // Crosshair. Four sights converge while the focusing ring contracts.
            let c = (12., 12.);
            g.circle(c, 8.05);
            let focus = part(t, 0.22, 1.);
            let aperture = 3.05 - 1.65 * focus;
            g.fade(0.24 + 0.6 * focus).dot(c, aperture);
            g.weight(0.82).circle(c, aperture);
            for a in [0., 90., 180., 270.] {
                g.turn(c, a).line((18.7 - 2.45 * k, 12.), (22.25, 12.));
            }
        }
        0xe44a => {
            let mouth = 12.83 - 0.83 * pulse(t / 0.75);
            g.outline(
                &[
                    (2.63, 8.62),
                    (7., 8.62),
                    (mouth, 3.64),
                    (mouth, 20.36),
                    (7., 15.38),
                    (2.63, 15.38),
                ],
                1.51,
            );
            for (r, d) in [(4.25, 0.), (8.13, 0.29)] {
                let open = pulse(part(t, d, d + 0.69));
                let sweep = 42. + 6.75 * open;
                g.weight(0.94)
                    .arc((13.5, 12.), r + 0.59 * open, -sweep, sweep);
            }
        }
        0xe456 => {
            g.soft(
                &[
                    (9.09, 8.41),
                    (2.65, 8.41),
                    (2.65, 15.59),
                    (7.64, 15.59),
                    (13.9, 20.54),
                    (13.9, 13.76),
                ],
                1.43,
            );
            g.soft(&[(10.75, 5.56), (13.9, 3.53), (13.9, 8.95)], 0.91);
            let h = 2.91 - 2.07 * part(t, 0.13, 0.93);
            g.weight(0.89)
                .fade(1. - 0.69 * k)
                .arc((14.68, 11.3), 5.24, -11. * h, 6.1 * h);
            let d = 1.19 * part(t, 0., 0.83);
            g.weight(1.08)
                .line((4.25 - d, 3.89 - d), (20.69 + d, 20.11 + d));
        }
        0xe802 => {
            // Five unequal bars with the same silhouette as the glass audio control.
            for (i, start) in [2., 6., 8.8, 4., 2.].into_iter().enumerate() {
                let x = 3.5 + 4.25 * i as f32;
                let delay = 0.07 * i as f32;
                let rise = part(t, delay, delay + 0.31);
                let settle = part(t, delay + 0.31, delay + 0.71);
                let peak = [6.5, 3.5, 5.25, 8.4, 5.][i];
                let end = [2.6, 4.1, 7.3, 5.6, 2.7][i];
                let h = start + (peak - start) * rise + (end - peak) * settle;
                g.weight(1.13).line((x, 12. - h), (x, 12. + h));
            }
        }
        0xe326 => {
            let head = g.turn((12., 11.62), -12.6 * k - 3.15 * pulse(t));
            head.panel(8.61, 2.37, 6.78, 12.05, 3.39, 0.44 * k);
            g.arc((12., 10.96), 7.04, 0., 180.);
            g.line((12., 18.), (12., 21.68));
            g.line((9.21, 21.68), (14.79, 21.68));
        }
        0xe33c => {
            // The two note heads are seated against the stems. A chord bounces once.
            let a = pulse(t / 0.8);
            let b = pulse((t - 0.25) / 0.75);
            let left = 17.98 - 1.75 * a;
            let right = 15.78 - 1.88 * b;
            g.soft(
                &[
                    (9.12, left),
                    (9.12, 5.24 - 0.56 * a),
                    (20.55, 2.89 - 0.68 * b),
                    (20.55, right),
                ],
                1.34,
            );
            g.weight(0.86)
                .line((9.27, 8.9 - 0.56 * a), (20.37, 6.56 - 0.68 * b));
            for (x, y) in [(6.2, left), (17.63, right)] {
                g.dot((x, y), 3.49 + 0.31 * pulse(t));
            }
        }
        0xe39e => {
            let press = part(t, 0.15, 0.85);
            let height = 16.48 - 1.85 * pulse(t);
            for s in [-1., 1.] {
                let x = 12. + s * (4.82 - 0.48 * press);
                g.panel(
                    x - 2.27,
                    12. - height * 0.5,
                    4.54,
                    height,
                    1.59,
                    0.87 * press,
                );
            }
        }
        0xe3d0 => {
            let glide = part(t, 0., 0.75) - 0.3 * part(t, 0.69, 1.);
            let shift = 1.11 * glide - 0.71 * pulse(t / 0.65);
            g.play(6.18 + shift, 21.65 + shift, 12., 9.33, part(t, 0.14, 0.78));
        }
        0xe46c => {
            let d = 0.76 * pulse(t);
            g.panel(
                4.55 + d,
                4.55 + d,
                14.9 - 2. * d,
                14.9 - 2. * d,
                3.32,
                0.89 * k,
            );
        }
        0xe5a4 | 0xe5a6 => {
            let p = g.turn((12., 12.), if code == 0xe5a4 { 180. } else { 0. });
            let pull = pulse(part(t, 0., 0.66));
            let strike = pulse(part(t, 0.37, 1.));
            let rail = 19.83 + 0.87 * strike;
            p.weight(1.14).line((rail, 4.15), (rail, 19.85));
            p.play(
                4.17 - 1.26 * pull + 1.49 * strike,
                18.12 - 1.82 * pull + 1.33 * strike,
                12.,
                8.61,
                0.74 * k,
            );
        }
        0xe6ee => {
            // Text Aa. Increase the x-height of the lowercase on a shared baseline.
            g.path(&[(1.5, 18.75), (7.1, 4.5), (12.7, 18.75)]);
            g.weight(0.86).line((3.21, 14.4), (10.99, 14.4));
            let cap = 9.35 - 3.85 * k;
            let mid = 15.8 - 1.25 * k;
            let top = 2. * mid - 18.75;
            g.cubic(
                (16.5 - k, cap + 0.75),
                (18., cap - 0.6),
                (21.75, cap - 0.25),
                (21.75, cap + 2.625 + k),
            );
            g.line((21.75, cap + 2.625 + k), (21.75, 18.75));
            g.cubic(
                (21.75, mid),
                (21.75, top - 0.85),
                (15.35, top - 0.85),
                (15.35, mid),
            );
            g.cubic((15.35, mid), (15.35, 19.85), (21.75, 19.85), (21.75, mid));
        }
        _ => return false,
    }
    true
}
