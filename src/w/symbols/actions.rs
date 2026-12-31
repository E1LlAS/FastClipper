//! Action marks on a 24-unit grid. Moving parts share their actual joint coordinates.
use super::*;

pub(super) fn draw(g: &Pen<'_>, code: u16, t: f32) -> bool {
    let k = ease(t);
    let center = (12., 12.);
    match code {
        0xe038 => {
            // Rewind the ring from the head, then take up the tail.
            let p = g.turn(center, -153. * part(t, 0., 0.92));
            let end = turn((20.55, 12.), center, -140.);
            let elbow = (3.9, 10.05);
            let fin = 4.35 + 0.38 * pulse(t);
            p.arc(center, 8.55, 133. - 65. * pulse(t), -140.);
            p.line(end, elbow);
            p.path(&[(3.9, 10.05 - fin), elbow, (3.9 + fin, 10.05)]);
        }
        0xe03e | 0xe058 | 0xe06c | 0xe08e => {
            // One arrow for all four directions. The head leads the shaft slightly.
            let angle = match code {
                0xe03e => 90.,
                0xe058 => 180.,
                0xe08e => -90.,
                _ => 0.,
            };
            let anticipation = pulse(part(t, 0., 0.46));
            let advance = part(t, 0.12, 0.8);
            let settle = pulse(part(t, 0.5, 1.));
            let tip = 20.1 - 0.8 * anticipation + 1.36 * advance + 0.38 * settle;
            let length = 6.8 + 0.35 * anticipation - 0.6 * settle;
            let arrow = g.turn(center, angle).weight(1.055);
            arrow.line(
                (3.9 - 0.4 * anticipation + 1.84 * part(t, 0.24, 0.97), 12.),
                (tip - 0.6, 12.),
            );
            arrow.soft(
                &[
                    (tip - length, 12. - length),
                    (tip, 12.),
                    (tip - length, 12. + length),
                ],
                0.52,
            );
        }
        0xe062 | 0xe064 => {
            let angle = if code == 0xe062 { 0. } else { 180. };
            let travel = part(t, 0.03, 0.72);
            let impact = pulse(part(t, 0.42, 1.));
            let p = g.turn(center, angle);
            let x = 7.65 + 0.7 * pulse(t / 0.55) - 1.75 * travel + 0.56 * impact;
            let reach = 5.85 - 0.7 * impact;
            let edge = 3.15 - 0.56 * impact;
            p.line((edge, 4. + impact), (edge, 20. - impact));
            p.line((x + 0.4, 12.), (21.3 - 2.15 * k, 12.));
            p.soft(
                &[(x + reach, 12. - reach), (x, 12.), (x + reach, 12. + reach)],
                0.5,
            );
        }
        0xe08a | 0xe08c => {
            // Undo consumes the lower tail. Redo draws the loop out from the bend.
            let undo = code == 0xe08a;
            let sign = if undo { 1. } else { -1. };
            let x = |v: f32| 12. + sign * (v - 12.);
            let feed = part(t, 0., 0.73);
            let unwind = part(t, 0.23, 1.);
            let flex = pulse(t);
            let bend = 15.85 - if undo { 3.6 * unwind } else { 3.65 * flex };
            let r = 5.25 + if undo { 1.55 * flex } else { -1.35 * flex };
            let tip = 3.4 + 3.1 * pulse(feed) - 1.7 * unwind;
            let y = 8.25 + if undo { 0. } else { 2.5 * flex };
            let tail = if undo {
                7.45 + 7.6 * feed - 5.8 * unwind
            } else {
                7.45 + 3.9 * flex - 3.9 * k
            };
            g.path(&[
                (x(tip + 4.5), y - 4.5),
                (x(tip), y),
                (x(tip + 4.5), y + 4.5),
            ]);
            g.line((x(tip), y), (x(bend), y));
            g.arc((x(bend), y + r), r, -90., -90. + sign * 180.);
            g.line((x(bend), y + r * 2.), (x(tail.min(bend)), y + r * 2.));
        }
        0xe094 => {
            // Refresh. Sweep two curves around the hub and shorten the trailing ends.
            for start in [0., 180.] {
                let p = g.turn(center, start + 208. * k);
                let d = 2. * pulse(t);
                p.cubic(
                    (5.5 + 2.2 * d, 6.65 - d),
                    (9., 2.6),
                    (14.2, 2.6),
                    (17.7, 6.45),
                );
                p.line((17.7, 6.45), (20.1, 9.05));
                p.path(&[(15.05, 9.05), (20.1, 9.05), (20.1, 4.4 + d)]);
            }
        }
        0xe09e | 0xe0a6 => {
            let expand = code == 0xe0a6;
            let spring = part(t, 0.05, 0.71) - 0.25 * part(t, 0.7, 1.);
            let d = 1.5 * spring - 0.65 * pulse(t / 0.57);
            for angle in [0., 180.] {
                let a = g.turn(center, angle);
                if expand {
                    let v = 4.8 - d;
                    a.soft(&[(13.6 + d, v), (24. - v, v), (24. - v, 10.4 - d)], 0.8);
                    a.line((14.4 + 0.5 * d, 9.6 - 0.5 * d), (23.6 - v, v + 0.4));
                } else {
                    let v = 14.75 - 0.9 * d;
                    a.soft(&[(v, 3.8 + d), (v, 24. - v), (20.2 - d, 24. - v)], 0.8);
                    a.line((v + 0.4, 23.6 - v), (21.2 - 0.55 * d, 2.8 + 0.55 * d));
                }
            }
        }
        0xe136 | 0xe138 | 0xe13a | 0xe13c => {
            let turn = match code {
                0xe136 => 90.,
                0xe138 => 180.,
                0xe13c => -90.,
                _ => 0.,
            };
            let push = part(t, 0., 0.76);
            let settle = pulse(part(t, 0.39, 1.));
            let x = 8.95 + 1.25 * k - 0.6 * pulse(t / 0.55);
            let tip = 15.05 + 1.63 * push + 0.43 * settle;
            let h = 6.75 + 0.43 * settle;
            g.turn(center, turn)
                .weight(1.1)
                .soft(&[(x, 12. - h), (tip, 12.), (x, 12. + h)], 0.63);
        }
        0xe182 => {
            // Check mark from the glass buttons. Settle the elbow as the long arm opens.
            let flex = pulse(t);
            let stamp = part(t, 0.2, 0.75);
            g.weight(1.13 + 0.07 * flex).soft(
                &[
                    (3.65 - 0.55 * k, 12.15 + 1.4 * flex),
                    (9.3 - 0.2 * stamp, 17.8 + 0.82 * flex + 0.33 * k),
                    (
                        20.35 - 1.6 * flex + 1.04 * stamp,
                        6.2 + 1.6 * flex - 1.18 * stamp,
                    ),
                ],
                0.5,
            );
        }
        0xe184 => {
            let press = pulse(t);
            g.circle(center, 9. - 0.4 * press);
            g.weight(1.05).soft(&[
                (7.5, 12.2 + 0.6 * press),
                (10.6, 15.2 + 0.75 * press),
                (16.7 + 0.65 * k, 9.0 - 0.6 * k + press),
            ], 0.45);
        }
        0xe196 => {
            let feed = part(t, 0.1, 0.83);
            let press = pulse(part(t, 0.21, 0.91));
            g.soft(
                &[
                    (8., 4.7),
                    (4.15, 4.7),
                    (4.15, 21.),
                    (19.85, 21.),
                    (19.85, 4.7),
                    (16., 4.7),
                ],
                3.15,
            );
            g.shift(0., 0.92 * press)
                .panel(8.15, 2.45, 7.7, 4.8, 2.15, 0.2 * press);
            let y = 11.8 - 0.55 * feed;
            g.weight(0.9).line((8.4, y), (15.6, y));
            g.weight(0.9)
                .line((8.4, y + 4.05), (12.9 + 2.7 * feed, y + 4.05));
            g.weight(0.87)
                .fade(feed)
                .line((8.4, 18.42), (8.4 + 4.2 * feed, 18.42));
        }
        0xe1ca => {
            // Keep the corner of the back sheet optically separate at toolbar size.
            let offset = 1.12 * part(t, 0., 0.69) - 0.21 * part(t, 0.64, 1.);
            let dx = 7.75 + offset;
            let dy = 3.1 - offset;
            let bottom = 16.25 - offset;
            g.soft(
                &[
                    (dx, 7.6 + offset),
                    (dx, dy),
                    (20.9 + offset, dy),
                    (20.9 + offset, bottom),
                    (16.4 - offset, bottom),
                ],
                3.28,
            );
            g.panel(3.1 - offset, dx, 13.15, 13.15, 3.24, 0.15 * k);
        }
        0xe20c => {
            let recall = pulse(part(t, 0., 0.5));
            let drop = part(t, 0.17, 0.72);
            let spring = pulse(part(t, 0.51, 1.));
            let y = 14.6 - 1.5 * recall + 1.33 * drop + 0.69 * spring;
            let wing = 4.85 - 0.65 * spring;
            g.line((12., 3.55 - 0.7 * recall + 2. * drop), (12., y - 0.6));
            g.soft(
                &[(12. - wing, y - wing), (12., y), (12. + wing, y - wing)],
                0.54,
            );
            g.soft(
                &[
                    (3.3, 14.4),
                    (3.3, 20.45 + 1. * spring),
                    (20.7, 20.45 + 1. * spring),
                    (20.7, 14.4),
                ],
                3.25,
            );
        }
        0xe220 => {
            // Blink, then look towards the label. The pupil stays inside the lids.
            let blink = pulse(part(t, 0., 0.73));
            let open = 1. - 0.76 * blink;
            let iris = (12. - 1.25 * blink + 3.7 * part(t, 0.34, 1.), 12.);
            let top = 12. - 7. * open;
            for angle in [0., 180.] {
                let half = g.turn(center, angle);
                half.cubic((1.6, 12.), (3.75, 12. - 4.5 * open), (7.5, top), (12., top));
                half.cubic(
                    (12., top),
                    (16.5, top),
                    (20.25, 12. - 4.5 * open),
                    (22.4, 12.),
                );
            }
            let pupil = g.fade(part(open, 0.22, 0.68));
            pupil.weight(0.86).circle(iris, 3.3 * open);
            pupil.fade(0.42).dot(iris, 1.7 * open);
        }
        0xe224 => {
            // Conceal the iris as the upper lid descends behind the diagonal.
            let close = part(t, 0., 0.83);
            let y = 12. + 2.15 * close;
            let top = 5.35 + 4.5 * close;
            let cross = 6.65 + 3.4 * close;
            g.cubic(
                (1.6, y),
                (2.65, y - 2.),
                (4.25, top + 2.6),
                (cross, top + 1.25),
            );
            g.cubic(
                (10.45 + 3.4 * close, top),
                (15.45, top - 1.1),
                (20.1, y - 4.9 + 3. * close),
                (22.4, y),
            );
            g.cubic(
                (22.4, y),
                (21.5, y + 1.7),
                (20.65, 14.85 + close),
                (19.5, 15.9 + close),
            );
            g.cubic((1.6, y), (4.25, 17.55), (10.15, 20.7), (16.65, 17.45));
            let iris = g.fade(1. - 0.84 * close).weight(0.86);
            iris.arc(center, 3.65, 228. - 90. * close, 48.);
            iris.arc(center, 3.65, -81. + 50. * close, -4.);
            let d = 2.1 * k;
            g.line((4.25 - d, 3.85 - d), (19.75 + d, 20.15 + d));
        }
        0xe2e2 => {
            // Interlock the hooks. Rotate the links at their shared joint.
            let snug = 0.85 * k;
            let flex = pulse(t);
            for angle in [0., 180.] {
                let p = g.turn(center, angle + 31. * k).shift(snug, -snug);
                let a = (7.25, 15.95);
                let b = (10.25, 12.95);
                let r = 4.15;
                let end = |at: Pt, angle| turn((at.0 + r, at.1), at, angle);
                p.arc(a, r, 45., 225.);
                p.line(end(a, 225.), end(b, 225.));
                p.arc(b, r, 225., 361. + 36. * flex);
                p.line(end(a, 45.), (11.4 + 0.75 * k, 17.67 - 0.75 * k));
            }
        }
        0xe2e6 => {
            // Pull the two collars taut as the straight shank extends through them.
            let d = 2.15 * k - 1.65 * pulse(part(t, 0., 0.66));
            for angle in [0., 180.] {
                let p = g.turn(center, angle).shift(-d, d);
                let pivot = (8., 16.);
                p.arc(pivot, 4.2, 45., 225.);
                p.line(turn((12.2, 16.), pivot, 225.), (8.4, 9.66));
                p.line(turn((12.2, 16.), pivot, 45.), (14.34, 15.6));
            }
            let span = 3.45 + d;
            g.line((12. - span, 12. + span), (12. + span, 12. - span));
        }
        0xe30c => {
            let focus = part(t, 0., 0.68) - 0.16 * part(t, 0.7, 1.);
            let center = (10.45 + 1.35 * k, 10.45 - 0.47 * pulse(t));
            let r = 7.16 + 1.06 * focus;
            let angle = 45. + 8.8 * k;
            g.circle(center, r);
            g.weight(1.29).line(
                turn((center.0 + r - 0.14, center.1), center, angle),
                turn((center.0 + 14.52 - 0.63 * k, center.1), center, angle),
            );
        }
        0xe32a => {
            let flex = pulse(t);
            let span = 8.1 - 1.37 * flex + 0.74 * k;
            g.weight(1.08 + 0.1 * flex)
                .line((12. - span, 12.), (12. + span, 12.));
        }
        0xe3d4 => {
            let open = part(t, 0., 0.63);
            let spin = 10.4 * open - 3.1 * part(t, 0.62, 1.);
            let arm = 8. + 0.97 * open - 0.24 * k;
            let plus = g.turn(center, spin).weight(1.07);
            plus.line((12. - arm, 12.), (12. + arm, 12.));
            plus.line((12., 12. - arm), (12., 12. + arm));
        }
        0xe4a6 => {
            let lift = part(t, 0., 0.77) - 0.14 * part(t, 0.79, 1.);
            let y = 6.6 + 1.18 * lift;
            let lid = g.turn((3.4, y), -17. * lift);
            g.soft(&[(5.15, y), (6.1, 20.6), (17.9, 20.6), (18.85, y)], 3.3);
            g.fade(lift).line((5.15, y), (18.85, y));
            for x in [9.9, 14.1] {
                g.weight(0.83).line((x, 10.4 + lift), (x, 16.75));
            }
            lid.line((3.2, y), (20.8, y));
            lid.soft(
                &[(8.58, y), (8.58, y - 3.2), (15.42, y - 3.2), (15.42, y)],
                1.9,
            );
        }
        0xe4f6 => {
            let twist = 12.8 * pulse(part(t, 0., 0.92));
            let arm = 6.36 + 0.78 * k;
            let p = g.turn(center, twist).weight(1.08);
            p.line((12. - arm, 12. - arm), (12. + arm, 12. + arm));
            p.line((12. - arm, 12. + arm), (12. + arm, 12. - arm));
        }
        0xe5de => {
            let move_out = part(t, 0.04, 0.76) - 0.23 * part(t, 0.74, 1.);
            let tip = 20.25 + 1.5 * move_out - 1.15 * pulse(t / 0.51);
            let end = 10.8 - 1.1 * k;
            g.soft(
                &[
                    (end, 5.8),
                    (3.55, 5.8),
                    (3.55, 20.45),
                    (18.2, 20.45),
                    (18.2, 24. - end),
                ],
                3.7,
            );
            g.line((11.3 + 1.8 * k, 12.7 - 1.8 * k), (tip - 0.45, 24.45 - tip));
            g.soft(
                &[
                    (tip - 6.12, 24. - tip),
                    (tip, 24. - tip),
                    (tip, 30.12 - tip),
                ],
                0.85,
            );
        }
        0xeae2 => {
            for (i, y) in [5.65, 12., 18.35].into_iter().enumerate() {
                let beat = pulse((t - 0.16 * i as f32) / 0.67);
                let span = 3.13 + 0.36 * k;
                for x in [12. - span, 12. + span] {
                    g.dot((x, y - 1.6 * beat), 1.66 + 0.31 * beat);
                }
            }
        }
        _ => return false,
    }
    true
}
