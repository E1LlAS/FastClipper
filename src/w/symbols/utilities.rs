//! File management, feedback, grades and warnings.
use super::*;

fn sheet(g: &Pen<'_>, fold: f32) {
    let edge = 19.65 - fold;
    let low = 2.85 + fold;
    g.outline(
        &[
            (4.35, 2.85),
            (edge, 2.85),
            (19.65, low),
            (19.65, 21.15),
            (4.35, 21.15),
        ],
        2.7,
    );
    g.weight(0.87)
        .soft(&[(edge, 3.2), (edge, low), (19.49, low)], 1.81);
}

fn thumb(g: &Pen<'_>, press: f32, lift: f32) {
    g.fade(0.22 + 0.16 * lift)
        .polygon(&[(2.55, 9.), (7.35, 9.), (7.35, 20.), (2.55, 20.)]);
    g.rect(2.55, 9., 4.8, 11., 1.15);
    let hand = g.turn((7.35, 13.3), press);
    hand.fade(0.38 * lift)
        .polygon(&[(7.35, 9.), (20.6, 9.), (19.75, 19.5), (7.35, 20.)]);
    hand.line((7.35, 9.), (11.15, 2.55));
    hand.cubic((11.15, 2.55), (14.6, 2.95), (14.9, 5.55), (14.1, 8.15));
    hand.line((14.1, 8.15), (19.65, 8.15));
    hand.cubic((19.65, 8.15), (20.85, 8.15), (21.5, 8.85), (21.35, 10.15));
    hand.path(&[
        (21.35, 10.15),
        (20.15, 18.55),
        (19.75, 19.5),
        (18.8, 20.),
        (7.35, 20.),
    ]);
}

pub(super) fn draw(g: &Pen<'_>, code: u16, t: f32) -> bool {
    let k = ease(t);
    match code {
        0xe000 => {
            // Compress the pulse around its first peak, then the trough.
            let beat = pulse(t / 0.72);
            let echo = pulse((t - 0.32) / 0.68);
            g.path(&[
                (2., 12.),
                (5.65 + 2.7 * beat, 12.),
                (9.25 + 3.2 * beat, 4.75 - 2.2 * beat),
                (14.95 - 2.85 * echo, 19.25 + 2.2 * echo),
                (18.7 - 2.1 * echo, 12.),
                (22., 12.),
            ]);
        }
        0xe0ea => {
            // The same shallow notch and rounded shoulders as the glass bookmark.
            // The seam travels up the page without filling the open V.
            let tug = pulse(part(t, 0., 0.78));
            let y = 21.5 + 0.6 * tug;
            let notch = 17.33 - 0.8 * k;
            let left = 5.26 - 0.37 * k;
            let right = 24. - left;
            let top = 2.98 - 0.38 * k;
            g.soft(
                &[
                    (left, y - 2.25),
                    (left, top),
                    (right, top),
                    (right, y - 2.25),
                ],
                3.51,
            );
            g.soft(
                &[
                    (left, y - 2.25),
                    (left, y),
                    (12., notch),
                    (right, y),
                    (right, y - 2.25),
                ],
                1.26,
            );
            g.fade(k)
                .weight(0.85)
                .line((9., 7.14 + 3.46 * (1. - k)), (15., 7.14 + 3.46 * (1. - k)));
        }
        0xe178 => {
            let pop = pulse(part(t, 0., 0.84));
            let y = 18.72 + 0.48 * pop;
            g.soft(
                &[
                    (6.71, y),
                    (2.71, y),
                    (2.71, 3.54),
                    (21.29, 3.54),
                    (21.29, y),
                    (12., y),
                ],
                4.64,
            );
            g.soft(&[(6.71, y), (6.71, 21.21), (12., y)], 0.9);
            for i in [0., 1.] {
                let jump = pulse(part(t, 0.27 * i, 0.71 + 0.27 * i));
                let y = 9.01 + 4.16 * i - 1.08 * jump;
                g.weight(0.84)
                    .line((7.79, y), (16.21 - i * 3.06 - 1.39 * jump, y));
            }
        }
        0xe23a => {
            // Unfold the dog-ear before revealing a third line of text.
            sheet(g, 5.8 - 2.95 * part(t, 0., 0.61));
            let g = g.weight(0.79);
            g.line((8.5, 12.6 - 3.55 * k), (15.45, 12.6 - 3.55 * k));
            g.line((8.5, 16.8 - 3.55 * k), (15.45, 16.8 - 3.55 * k));
            let amount = part(t, 0.41, 1.);
            g.fade(amount)
                .line((8.5, 17.35), (8.5 + 4.3 * amount, 17.35));
        }
        0xe23c => {
            // Two crossing pen strokes mark a rejected document.
            sheet(g, 5.35);
            let x = part(t, 0., 0.57);
            let y = part(t, 0.31, 1.);
            let crossed = g.turn((12., 14.25), -18. * pulse(t / 0.83));
            let x = 2.5 + 1.35 * pulse(x) + 0.65 * x;
            let y = 2.5 + 1.35 * pulse(y) + 0.65 * y;
            crossed.line((12. - x, 14.25 - x), (12. + x, 14.25 + x));
            crossed.line((12. + y, 14.25 - y), (12. - y, 14.25 + y));
        }
        0xe242 => {
            // One tall tongue bends left, its smaller neighbour follows.
            let s = pulse(t);
            let n = pulse((t - 0.28) / 0.72);
            let peak = (13. - 3.5 * s + 2. * n, 2.7 + 2.8 * n);
            let side = (7.6 - 1.4 * s, 6.4 - 2.8 * n);
            g.cubic((12., 21.), (3.9, 21.), (2.15, 13.75), side);
            g.line(side, (10.65 - 1.2 * s, 9.45 - 0.9 * n));
            g.cubic(
                (10.65 - 1.2 * s, 9.45 - 0.9 * n),
                (11.95, 7.65),
                (12.85 - 2. * s, 4.5),
                peak,
            );
            g.cubic(peak, (20.15, 8.4 + 2. * s), (24.65, 20.85), (12., 21.));
            let tip = (12.4 + 2.35 * s - 1.5 * n, 13. - 3.15 * n);
            g.fade(0.24 + 0.15 * s).polygon(&[
                (8.95, 17.95),
                tip,
                (15.75, 16.75),
                (13.6, 20.45),
                (11.1, 20.45),
            ]);
            g.weight(0.78)
                .cubic((10.4, 20.6), (7.8, 18.), (11., 16.1), tip);
            g.weight(0.78)
                .cubic(tip, (15.45, 14.8), (17.45, 17.4), (14., 20.6));
        }
        0xe24a => {
            // The outline keeps its exact 20.1 by 15.4 design bounds as the flap opens.
            let top = 9.12 + 2.53 * part(t, 0.04, 0.89);
            let offset = 2.54 * k;
            g.soft(
                &[
                    (1.95, 15.92),
                    (1.95, 4.3),
                    (8.64, 4.3),
                    (11.24, 6.94),
                    (22.05, 6.94),
                    (22.05, top),
                ],
                2.48,
            );
            g.soft(
                &[
                    (1.95, 15.92),
                    (1.95, 19.7),
                    (22.05 - offset, 19.7),
                    (22.05, top),
                    (1.95 + offset, top),
                    (1.95, 16.05),
                ],
                2.28,
            );
            g.fade(0.16 * k).solid(
                &[
                    (2.51 + offset, top + 0.1),
                    (21.66, top + 0.1),
                    (21.5 - offset, 19.14),
                    (2.59, 19.14),
                ],
                1.8,
            );
        }
        0xe256 => {
            let shift = 4.34 * part(t, 0., 0.73) - 0.58 * part(t, 0.72, 1.);
            g.soft(
                &[
                    (2.28, 18.55),
                    (2.28, 4.48),
                    (8.55, 4.48),
                    (11.16, 7.21),
                    (18.71, 7.21),
                    (18.71, 10.33),
                ],
                2.12,
            );
            g.weight(0.82).fade(k).soft(
                &[
                    (7.77, 10.05),
                    (8.07 + k, 9.42 - shift),
                    (16.5 + k, 9.42 - shift + 1.24 * k),
                    (16.47, 10.05),
                ],
                1.39,
            );
            let front = [(1.95, 19.52), (5.16, 10.31), (22.05, 10.31), (18.92, 19.52)];
            g.fade(0.09 + 0.13 * k).solid(&front, 1.96);
            g.outline(&front, 1.96);
        }
        0xe25a | 0xe25e => {
            let plus = code == 0xe25e;
            let tab = if plus { 0. } else { 3.28 * k };
            let base = 19.52 + if plus { 0.84 * k } else { 0. };
            let silhouette = [
                (2.42, 4.48),
                (8.52 + tab, 4.48),
                (11.24 + tab, 7.18),
                (21.58, 7.18),
                (21.58, base),
                (2.42, base),
            ];
            g.outline(&silhouette, 2.7);
            if plus {
                let x = 12.;
                let y = 13.12 + 0.74 * k;
                let r = 2.84 + 0.56 * k;
                let mark = g.turn((x, y), 12. * pulse(t));
                mark.line((x - r, y), (x + r, y));
                mark.line((x, y - r), (x, y + r));
            } else {
                let edge = 9.56 + 2.81 * k;
                g.weight(0.84)
                    .fade(k)
                    .line((2.72, edge), (5.65 + 15.58 * k, edge));
            }
        }
        0xe260 => {
            let back = g.turn((6., 17.), 5.87 * k).shift(-1.28 * k, -1.02 * k);
            back.soft(
                &[
                    (6.88, 6.74),
                    (6.88, 3.67),
                    (12.47, 3.67),
                    (14.99, 6.35),
                    (21.28, 6.35),
                    (21.28, 16.49),
                    (18., 16.49),
                ],
                1.73,
            );
            let front = g.turn((3., 19.75), -8.55 * k).shift(0.67 * k, 0.84 * k);
            front.outline(
                &[
                    (2.72, 7.48),
                    (8.55, 7.48),
                    (11.06, 9.94),
                    (17.65, 9.94),
                    (17.65, 20.33),
                    (2.72, 20.33),
                ],
                2.19,
            );
        }
        0xe2ce => {
            g.circle((12., 12.), 9.42);
            let bounce = pulse(t);
            let stem = g.turn((12., 16.65), 6.2 * bounce);
            stem.dot((12., 7.45 - 0.86 * bounce), 1.31 + 0.29 * bounce);
            stem.weight(1.06)
                .line((12., 11.37 - 0.67 * bounce), (12., 16.84));
            stem.weight(0.96)
                .line((10.62, 11.37 - 0.67 * bounce), (12., 11.37 - 0.67 * bounce));
            stem.weight(0.95)
                .line((10.18 - 0.32 * k, 16.9), (13.82 + 0.32 * k, 16.9));
        }
        0xe2d6 => {
            // The shaft swings about the centre of the key ring.
            let key = g.shift(0.25 * pulse(t), -0.92 * pulse(t)).turn(
                (15., 9.),
                -8.95 * pulse(t / 0.74) + 4.65 * pulse((t - 0.5) / 0.5),
            );
            key.arc((15., 9.), 6.75, 162.95, 467.3);
            key.path(&[
                (8.55, 10.98),
                (3., 16.55),
                (3., 21.),
                (7.15, 21.),
                (7.15, 18.15),
                (10.05, 18.15),
                (10.05, 16.),
                (11.45, 16.),
                (12.99, 15.45),
            ]);
            key.dot((16.92, 7.4), 1.56);
            key.weight(0.75).fade(k).line((14., 12.5), (11.4, 10.1));
        }
        0xe2f2 => {
            for i in [0., 1., 2.] {
                let y = 6.16 + 5.84 * i;
                let tap = part(t, 0.18 * i, 0.62 + 0.18 * i);
                let bump = pulse(tap);
                let x = 3.59 + 1.29 * tap * i;
                g.dot((x, y), 1.41 + 0.24 * bump);
                g.line((x + 4.63, y), (20.74 - 0.62 * i - 1.56 * bump, y));
            }
        }
        0xe34e => {
            let x = 8.5 - 0.76 * k;
            let left = 3.48 - 0.34 * k;
            let top = 3.25 - 0.35 * k;
            g.rect(left, top, 24. - 2. * left, 24. - 2. * top, 3.48);
            g.weight(0.91).line((x, top + 0.13), (x, 24. - top - 0.13));
            let ink = g.weight(0.88);
            for i in [0., 1.] {
                let y = 9.86 + 4.31 * i - 1.28 * k;
                ink.line((x + 3.45, y), (17.1 - 0.76 * i + 0.71 * k, y));
            }
            ink.fade(part(t, 0.4, 1.))
                .line((x + 3.45, 17.2), (15.17 + 1.25 * k, 17.2));
        }
        0xe43a => {
            // A neutral sidelong glance keeps the neutral score unchanged.
            g.circle((12., 12.), 9.3);
            let gaze = -1.95 * part(t, 0., 0.36) + 3.85 * part(t, 0.36, 1.);
            let blink = pulse((t - 0.24) / 0.47);
            for x in [8.35, 15.65] {
                g.dot((x + gaze, 10.), 1.38 - 0.74 * blink);
                g.weight(0.78)
                    .fade(blink)
                    .line((x + gaze - 1.6, 10.), (x + gaze + 1.6, 10.));
            }
            g.line(
                (8. + gaze * 0.78, 15.15 + 1.1 * blink),
                (16. + gaze * 0.78, 15.15 + 1.1 * blink),
            );
        }
        0xe48c => {
            // Thumb presses down, with the cuff fixed on the left.
            let g = g.turn((12., 12.), 180.);
            let push = part(t, 0.15, 0.63) - 0.52 * part(t, 0.63, 1.);
            g.fade(0.22 + 0.16 * push).polygon(&[
                (16.65, 9.),
                (21.45, 9.),
                (21.45, 20.),
                (16.65, 20.),
            ]);
            g.rect(16.65, 9., 4.8, 11., 1.15);
            let mirror = g.turn((16.65, 13.3), 10.5 * push - 3. * pulse(t / 0.45));
            mirror
                .fade(0.37 * push)
                .polygon(&[(3.1, 9.), (16.65, 9.), (16.65, 20.), (4.25, 19.5)]);
            mirror.line((16.65, 9.), (12.85, 2.55));
            mirror.cubic((12.85, 2.55), (9.4, 2.95), (9.1, 5.55), (9.9, 8.15));
            mirror.line((9.9, 8.15), (4.35, 8.15));
            mirror.cubic((4.35, 8.15), (3.15, 8.15), (2.5, 8.85), (2.65, 10.15));
            mirror.path(&[
                (2.65, 10.15),
                (3.85, 18.55),
                (4.25, 19.5),
                (5.2, 20.),
                (16.65, 20.),
            ]);
        }
        0xe48e => {
            // Lift the wrist for a quick nod of approval.
            thumb(
                g,
                3. * part(t, 0., 0.24) - 13.6 * part(t, 0.24, 0.66) + 6. * part(t, 0.66, 1.),
                part(t, 0.12, 0.66),
            );
        }
        0xe4e0 => {
            let hit = pulse(part(t, 0.21, 0.93));
            let tri = [(12., 2.15), (22.48, 20.78), (1.52, 20.78)];
            g.fade(0.21 * hit).solid(&tri, 3.82);
            g.outline(&tri, 3.82);
            let drop = 1.27 * hit - 0.68 * pulse(t / 0.53);
            g.weight(1.08)
                .line((12., 9.26 + drop), (12., 13.18 + 0.34 * drop));
            g.dot((12., 16.68 + 0.31 * hit), 1.23 + 0.17 * hit);
        }
        0xe4e2 => {
            // Hold the ring still while the warning straightens.
            g.circle((12., 12.), 9.4);
            let tilt = -28. * pulse(t / 0.57) + 21. * pulse((t - 0.32) / 0.68);
            g.turn((12., 16.5), tilt)
                .line((12., 7.65 - 1. * k), (12., 13.));
            g.dot((12., 16.5), 1.42);
        }
        0xe4e6 => {
            let c = (12., 12.);
            g.circle(c, 9.36);
            let step = part(t, 0., 0.28) + part(t, 0.34, 0.61) + part(t, 0.69, 0.97);
            let minutes = turn((12., 6.38), c, 60. * step);
            let hours = turn((15.88, 13.85), c, 5. * step);
            g.weight(0.98).path(&[minutes, c, hours]);
        }
        0xe4f8 => {
            // A circular close mark twists a short turn within its rim.
            g.circle((12., 12.), 9.4);
            let cross = g.turn(
                (12., 12.),
                -26. * pulse(t / 0.84) + 7. * pulse((t - 0.62) / 0.38),
            );
            let size = 3.15 + 1.05 * k - 0.8 * pulse(t);
            for side in [-1., 1.] {
                cross.line(
                    (12. - size, 12. - side * size),
                    (12. + size, 12. + side * size),
                );
            }
        }
        0xe4fa => {
            // The corners of the square follow the shortening diagonal strokes.
            let r = 1.55 + 3.65 * k;
            g.rect(3.35, 3.35, 17.3, 17.3, r);
            for s in [-1., 1.] {
                let size = 3.4 + 1.6 * pulse(t / 0.74) - 0.85 * pulse((t - 0.56) / 0.44);
                g.line((12. - size, 12. - s * size), (12. + size, 12. + s * size));
            }
        }
        0xeadc => {
            for i in [0., 1., 2.] {
                let cue = part(t, 0.21 * i, 0.57 + 0.21 * i);
                let check = pulse(cue);
                let y = 6.1 + 5.9 * i;
                g.soft(
                    &[
                        (2.68, y - 0.23),
                        (4.34, y + 1.38 + 0.34 * check),
                        (7.26 + 0.42 * cue, y - 1.73 - 0.47 * check),
                    ],
                    0.47,
                );
                g.weight(0.92)
                    .line((11.05 + 0.84 * check, y), (20.98 - 1.49 * check, y));
            }
        }
        0xebe0 => {
            // A lens scans the two lower results.
            g.line((3.2, 6.), (20.8, 6.));
            g.line((3.2, 12.), (10.2 - 1.6 * k, 12.));
            g.line((3.2, 18.), (9.25, 18.));
            let lens = g.shift(
                -2.85 * part(t, 0., 0.62) + 1.5 * part(t, 0.62, 1.),
                -3.9 * k,
            );
            lens.fade(0.32 * k).dot((16.35, 15.7), 3.7);
            lens.circle((16.35, 15.7), 3.7);
            lens.line((19.05, 18.4), (21.5, 20.85));
        }
        0xec54 => {
            // Bend the bristles against the floor instead of rotating a rigid X.
            let sweep = 1.95 * part(t, 0., 0.51) - 3.15 * part(t, 0.51, 1.);
            let a = (11.1 + sweep, 8.5);
            let b = (14.65 + sweep, 9.95);
            g.path(&[
                (5.6 + sweep, 6.45),
                a,
                (14.05 - sweep, 2.3),
                (17.65 - sweep, 3.7),
                b,
                (19.9 + sweep, 12.1),
            ]);
            g.fade(0.27).polygon(&[
                (5.6 + sweep, 6.45),
                (19.9 + sweep, 12.1),
                (19.8 + sweep, 15.6),
                (4.5 + sweep, 9.45),
            ]);
            g.weight(0.8)
                .line((4.5 + sweep, 9.45), (19.8 + sweep, 15.6));
            g.cubic(
                (5.6 + sweep, 6.45),
                (2.45 + sweep, 10.45),
                (2.2 - sweep, 16.35),
                (5., 20.95),
            );
            g.line((5., 20.95), (21.65, 20.95));
            g.cubic(
                (19.9 + sweep, 12.1),
                (18.3 + sweep, 14.4),
                (19., 19.05),
                (21.65, 20.95),
            );
            g.weight(0.78)
                .line((8.15 + sweep, 16.1), (10. + sweep * 0.25, 20.85));
            g.weight(0.78)
                .line((12.15 + sweep, 17.45), (14.6 + sweep * 0.1, 20.85));
        }
        _ => return false,
    }
    true
}
