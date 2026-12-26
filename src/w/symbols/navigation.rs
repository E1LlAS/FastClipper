//! Navigation, stream controls and settings. The silhouette stays recognisable
//! throughout each gesture, including rapid pointer reversals.
use super::*;

// Four tapered rays. Each lobe is convex, with a circular centre hiding
// the joins. The tiny partner stays filled even on a 1x display.
fn sparkle(g: &Pen<'_>, at: Pt, r: f32) {
    let p = g.shift(at.0 - 12., at.1 - 12.);
    let width = if r < 5. { 0.72 } else { 0.94 };
    p.dot((12., 12.), r * 0.358);
    for angle in [0., 90., 180., 270.] {
        let side = p.turn((12., 12.), angle).weight(width);
        side.solid(
            &[
                (12., 12. - r),
                (12. + 0.26 * r, 12. - 0.23 * r),
                (12., 12. + 0.08 * r),
                (12. - 0.26 * r, 12. - 0.23 * r),
            ],
            0.,
        );
        let b = r * 0.296;
        side.cubic(
            (12., 12. - r),
            (12. + 0.27 * r, 12. - b),
            (12. + b, 12. - 0.27 * r),
            (12. + r, 12.),
        );
    }
}

pub(super) fn draw(g: &Pen<'_>, code: u16, t: f32) -> bool {
    let k = ease(t);
    match code {
        0xeae0 => {
            // The blades meet while the finger loops retain a clear central gap.
            let snip = part(t, 0., 0.46) - part(t, 0.51, 0.97);
            let pivot = (11.65, 12.);
            for side in [-1., 1.] {
                let at = (5.57 - 0.43 * snip, 12. + side * (5.32 - 1.31 * snip));
                g.circle(at, 3.03);
                g.cubic(
                    (at.0 + 2.48, at.1 - side * 1.78),
                    (9.68, 12. + side * (2.25 - 1.45 * snip)),
                    (10.4, 12. + side * 0.79 * (1. - snip)),
                    pivot,
                );
                g.line(
                    pivot,
                    (21.32 + 0.53 * snip, 12. - side * 6.14 * (1. - snip)),
                );
            }
            g.dot(pivot, 1.36);
        }
        0xe792 => {
            // The perforations advance while the central frame stays open and clear.
            g.rect(2.35, 3.85, 19.3, 16.3, 3.6);
            let rail = g.weight(0.82);
            for y in [7.85, 16.15] {
                rail.line((2.72, y), (21.28, y));
            }
            for i in 0..4 {
                let x = 2.35 + (i as f32 + k) * 4.825;
                let a = part((x - 2.35).min(21.65 - x), 1.85, 4.1);
                rail.fade(a).line((x, 4.1), (x, 7.77));
                rail.fade(a).line((x, 16.23), (x, 19.9));
            }
            let a = part(t, 0., 0.35) - part(t, 0.67, 1.);
            g.weight(0.88)
                .fade(a)
                .line((4. + 16. * k, 8.), (4. + 16. * k, 16.));
        }
        0xe560 => {
            let sweep = part(t, 0.02, 0.85);
            g.rect(2.35, 4.35, 19.3, 13.28, 3.16);
            g.line((12., 17.65), (12., 20.95));
            g.line((8.22, 21.1), (15.78, 21.1));
            let x = 10.4 - 4.35 * sweep;
            let y = 14.32 - 0.8 * k;
            g.weight(0.88).line((x, y), (13.6 + 4.35 * sweep, y));
            g.weight(0.72)
                .fade(sweep)
                .soft(&[(x, y), (x, 7.85), (24. - x, 7.85), (24. - x, y)], 1.9);
        }
        0xe8c2 => {
            let hinge = (3.22, 10.48);
            let angle = -13. - 4.7 * part(t, 0., 0.2) + 17.7 * part(t, 0.21, 0.58)
                - 3.4 * pulse(part(t, 0.55, 1.));
            let bounce = pulse(part(t, 0.55, 0.96));
            g.soft(
                &[hinge, (3.22, 20.72), (20.78, 20.72), (20.78, 10.48), hinge],
                3.24,
            );
            g.weight(0.59)
                .play(10.43, 15.05, 15.58, 2.4 + 0.38 * bounce, 1.);
            let clapper = g.turn(hinge, angle);
            clapper.rect(3.22, 6.53, 17.56, 3.95, 1.08);
            for x in [7.15, 13.05] {
                clapper.weight(0.86).line((x, 6.69), (x + 2.49, 10.25));
            }
        }
        0xe3b4 => {
            // Use a single rounded cap on the pencil. The line grows from the tip.
            let write = part(t, 0., 0.7);
            let raise = part(t, 0.68, 1.);
            let tip = (3.08 + 6.78 * write - 1.11 * raise, 20.92 - 2.2 * raise);
            let delta = (15.4 - 6.75 * write + 1.6 * raise, -15.4 + 2.31 * raise);
            let length = delta.0.hypot(delta.1);
            let p = |v: f32, s: f32| {
                (
                    tip.0 + (delta.0 * v - delta.1 * s) / length,
                    tip.1 + (delta.1 * v + delta.0 * s) / length,
                )
            };
            g.fade(write)
                .line((3.11, 20.92), (3.1 + 6.78 * write, 20.92));
            let nib_l = p(4.95, -3.04);
            let nib_r = p(4.95, 3.04);
            let left = p(length, -3.04);
            let right = p(length, 3.04);
            g.soft(&[left, nib_l, tip, nib_r, right], 0.96);
            g.cubic(left, p(length + 2.55, -3.04), p(length + 2.55, 3.04), right);
            g.weight(0.86)
                .line(p(length - 2.14, -3.), p(length - 2.14, 3.));
            g.fade(0.19 + 0.43 * k).polygon(&[tip, nib_l, nib_r]);
        }
        0xe19a => {
            let c = (12.35, 12.);
            let rim = g.turn(c, -4.75 * pulse(t));
            rim.arc(c, 9.12, 137., -155.);
            rim.soft(&[(3.45, 3.73), (3.66, 8.52), (8.55, 8.52)], 0.82);
            g.weight(0.96).path(&[
                turn((12.35, 6.66), c, -280. * k),
                c,
                turn((16.13, 14.22), c, -23.33 * k),
            ]);
        }
        0xe6ac => {
            let shift = part(t, 0.06, 0.94);
            let steps = [
                (5.1, 20.95 - 9.36 * shift),
                (12., 10.65),
                (18.9, 10.65 + 9.36 * shift),
            ];
            for (y, end) in steps {
                g.line((3.05, y), (end, y));
            }
            let y = 15.48 - 6.96 * shift;
            g.weight(0.85).play(15.06, 21.52, y, 3.79, 1.);
        }
        0xe248 => {
            let lid = 1.36 * part(t, 0., 0.63);
            let y = 13.08 - 0.7 * k;
            g.outline(
                &[
                    (3.38, 3.28),
                    (15.8, 3.28),
                    (20.62, 8.1),
                    (20.62, 20.72),
                    (3.38, 20.72),
                ],
                2.8,
            );
            g.weight(0.9)
                .soft(&[(8., 3.55), (8., 8.77), (15.1, 8.77), (15.1, 3.55)], 1.45);
            g.fade(0.68 + 0.32 * k)
                .weight(0.76)
                .line((12.66 - lid, 3.84), (12.66 - lid, 6.4));
            g.weight(0.92).soft(
                &[(7.35, 20.48), (7.35, y), (16.65, y), (16.65, 20.48)],
                2.08,
            );
            g.weight(0.81)
                .fade(part(t, 0.48, 1.))
                .line((10.18, 16.5), (13.82, 16.5));
        }
        0xe0f2 => {
            g.dot((12., 12.), 2.74 + 0.48 * pulse(t / 0.55));
            for angle in [0., 180.] {
                for (r, delay) in [(6.26, 0.), (9.86, 0.27)] {
                    let beat = pulse(part(t, delay, delay + 0.72));
                    let spread = 43.6 + 5.4 * beat;
                    g.weight(0.95 + 0.06 * beat).arc(
                        (12., 12.),
                        r + 0.69 * beat,
                        angle - spread,
                        angle + spread,
                    );
                }
            }
        }
        0xe6c8 => {
            // Tip the palette towards the chosen paint well. Each pigment swells once.
            let palette = g.turn((12., 12.), -14. * pulse(part(t, 0., 0.85)) + 7. * k);
            palette.cubic((12., 19.), (12., 23.95), (2.65, 19.95), (2.65, 12.));
            palette.cubic((2.65, 12.), (2.65, 6.75), (6.75, 2.7), (12., 2.7));
            palette.cubic((12., 2.7), (17.65, 2.7), (21.35, 7.), (21.35, 12.));
            palette.cubic((21.35, 12.), (21.35, 17.45), (19., 15.45), (14.8, 15.75));
            palette.cubic((14.8, 15.75), (12.95, 15.75), (12., 16.8), (12., 19.));
            for (i, c) in [(7.35, 14.55), (7.5, 9.15), (12., 6.85), (16.9, 9.2)]
                .into_iter()
                .enumerate()
            {
                let fill = part(t, i as f32 * 0.18, i as f32 * 0.18 + 0.43);
                let wet = pulse(fill);
                palette.dot(c, 1.43 + 0.84 * wet + if i == 3 { 0.32 * fill } else { 0. });
                palette.fade(0.35 * wet).dot(c, 2.85);
            }
        }
        0xe74e => {
            // Paired glints match the two glints on the glass "Сияние" control.
            let pop = pulse(part(t, 0., 0.8));
            let echo = pulse(part(t, 0.22, 1.));
            let star = g.turn((10., 13.9), -6.5 * pop + 9.5 * k);
            sparkle(&star, (10., 13.9), 7.64 + 0.63 * pop);
            let other = g.turn((18.65, 5.62), -22. * echo);
            sparkle(&other, (18.65, 5.62), 3.37 + 0.43 * echo);
        }
        0xe5da => {
            g.rect(2.4, 3.82, 19.2, 16.36, 3.65);
            for x in [6.15, 9.65] {
                g.dot((x, 7.23), 0.97);
            }
            g.weight(0.79).line((2.77, 10.18), (21.24, 10.18));
            let reveal = part(t, 0., 0.78) - 0.07 * part(t, 0.76, 1.);
            g.weight(0.91)
                .fade(reveal)
                .line((4.8 + 5. * reveal, 10.32), (4.8 + 5. * reveal, 20.0));
        }
        0xe628 => {
            // The needle swings through its scale and settles below the peak.
            let hub = (12., 15.15);
            g.arc(hub, 9.9, -180., 0.);
            g.path(&[(2.1, 15.15), (2.1, 18.75), (21.9, 18.75), (21.9, 15.15)]);
            for angle in [-142., -90., -38.] {
                g.weight(0.78).line(
                    turn((21.85, 15.15), hub, angle),
                    turn((19.75, 15.15), hub, angle),
                );
            }
            let angle = -59. - 80. * part(t, 0., 0.27) + 122. * part(t, 0.27, 0.80)
                - 17. * part(t, 0.80, 1.);
            let end = turn((18.9, 15.15), hub, angle);
            g.line(hub, end);
            g.dot(hub, 1.65);
            g.weight(0.72).fade(0.37 * k).arc(hub, 6.6, -163., angle);
        }
        0xe29e => {
            g.rect(2.35, 5.7, 19.3, 12.6, 3.56);
            let sweep = part(t, 0., 0.84);
            g.line((6.2 + 2.4 * sweep, 12.), (12.95 + 0.71 * pulse(t), 12.));
            g.dot((17.86, 12.), 1.33 + 0.55 * pulse((t - 0.33) / 0.67));
        }
        0xe2d8 => {
            g.rect(2.05, 4.4, 19.9, 15.2, 3.25);
            for i in 0..4 {
                let x = 6.1 + 3.94 * i as f32;
                for j in 0..2 {
                    let tap = pulse(part(
                        t,
                        0.13 * ((i + j) % 4) as f32,
                        0.34 + 0.13 * ((i + j) % 4) as f32,
                    ));
                    g.dot((x, 8.1 + 3.57 * j as f32 + 0.55 * tap), 0.98 + 0.26 * tap);
                }
            }
            g.weight(0.86).line(
                (7.77, 15.7 + pulse((t - 0.42) / 0.58)),
                (16.23, 15.7 + pulse((t - 0.42) / 0.58)),
            );
        }
        0xe4da => {
            let lens = 2.36 * part(t, 0., 0.74) - 0.46 * part(t, 0.74, 1.);
            let x = 15.58 - lens;
            g.rect(2.42, 5.2, x - 2.42, 13.6, 3.38);
            g.soft(
                &[
                    (x + 0.24, 10.55),
                    (21.58, 6.52 + 0.29 * lens),
                    (21.58, 17.48 - 0.29 * lens),
                    (x + 0.24, 13.45),
                ],
                1.75,
            );
            g.fade(part(t, 0.28, 0.84)).dot((6.55, 9.36), 1.58);
        }
        0xe4d6 => {
            let hop = pulse(part(t, 0., 0.82));
            let x = 9.36 - 0.93 * k;
            let y = 8.24 - 0.85 * hop;
            g.circle((x, y), 3.87);
            g.cubic(
                (x - 6.64, 19.63),
                (x - 6.33, 12.92 - hop),
                (x + 6.33, 12.92 - hop),
                (x + 6.64, 19.63),
            );
            let q = g.shift(-0.74 * k, -1.47 * pulse(part(t, 0.22, 1.)));
            q.weight(0.91)
                .cubic((16.49, 4.98), (20.44, 5.88), (20.44, 11.38), (16.49, 12.34));
            q.weight(0.91).cubic(
                (17.66, 14.86),
                (20.05, 15.47),
                (21.4, 17.05),
                (21.61, 19.25),
            );
        }
        0xe4fc => {
            // The playhead recoils, advances and seats inside the fixed screen.
            g.cubic((2.3, 12.), (2.3, 5.), (2.7, 5.), (12., 5.));
            g.cubic((12., 5.), (21.3, 5.), (21.7, 5.), (21.7, 12.));
            g.cubic((21.7, 12.), (21.7, 19.), (21.3, 19.), (12., 19.));
            g.cubic((12., 19.), (2.7, 19.), (2.3, 19.), (2.3, 12.));
            let x = -2.15 * part(t, 0., 0.25) + 4.6 * part(t, 0.25, 0.74) - 1.6 * part(t, 0.74, 1.);
            let play = g.shift(x, 0.);
            let triangle = [(10., 8.65), (15.9, 12.), (10., 15.35)];
            play.fade(0.20 + 0.20 * k).polygon(&triangle);
            play.weight(0.79).looped(&triangle);
        }
        0xe5ce => {
            // Keep the channel outline fixed while its eyes glance left and blink.
            g.looped(&[
                (3.85, 3.15),
                (20.4, 3.15),
                (20.4, 14.3),
                (16.1, 18.3),
                (11.65, 18.3),
                (6.75, 21.5),
                (6.75, 18.3),
                (3.85, 18.3),
            ]);
            let glance =
                -3.1 * part(t, 0., 0.29) + 3.75 * part(t, 0.43, 0.88) - 0.65 * part(t, 0.88, 1.);
            for i in [0., 1.] {
                let x = 11.1 + 4.75 * i + glance;
                let blink = pulse((t - 0.26 - 0.08 * i) / 0.49);
                let half = 2.8 - 2.62 * blink;
                let mid = 10.15 + 0.75 * blink;
                g.line((x, mid - half), (x, mid + half));
            }
        }
        0xe398 => {
            // Folded paper banks diagonally, with the crease attached to the nose.
            let launch = 1.28 * part(t, 0.34, 0.91) - 1.05 * pulse(t / 0.67);
            let p = g
                .shift(launch, -0.75 * launch)
                .turn((11., 13.), -9.5 * pulse(t / 0.87));
            let tip = (20.35, 3.65);
            let crease = (10.65, 13.35);
            let tail = (14.45, 21.15);
            p.fade(0.19 + 0.21 * k).polygon(&[crease, tip, tail]);
            p.looped(&[(2.85, 9.55), tip, tail, crease]);
            p.weight(0.78).line(crease, (15.75, 8.15));
        }
        0xe946 => {
            // Compress the cable, then push the plug along the two pins.
            let load = pulse(part(t, 0., 0.62));
            let tr = 1.65 * part(t, 0.23, 0.86) - 2.4 * load;
            let plug = g.shift(tr, -tr);
            plug.path(&[
                (5.55, 13.15),
                (5.55, 11.85),
                (11.8, 5.6),
                (18.4, 12.2),
                (12.15, 18.45),
                (10.85, 18.45),
                (5.55, 13.15),
            ]);
            plug.line((10.15, 3.95), (20.05, 13.85));
            let pin = 3.45 - 1.2 * k;
            for x in [13.35, 16.85] {
                plug.line((x, x - 6.2), (x + pin, x - 6.2 - pin));
            }
            g.cubic(
                (2.8, 21.2),
                (3.4, 18.4 - 3.2 * load),
                (5.7 + tr, 18.3 - tr),
                (8.2 + tr, 15.8 - tr),
            );
        }
        0xeb56 => {
            // The two plugs mate. The pins retract as they enter the upper half.
            let seat = part(t, 0.18, 0.81);
            let inset = 2.3 * seat - 1.05 * pulse(part(t, 0., 0.55));
            for degrees in [0., 180.] {
                let wire = g.turn((12., 12.), degrees);
                let plug = wire.shift(inset, -inset);
                plug.line((3.75, 11.65), (12.35, 20.25));
                plug.path(&[
                    (5.1, 13.),
                    (3., 15.1),
                    (3., 16.8),
                    (7.2, 21.),
                    (8.9, 21.),
                    (11., 18.9),
                ]);
                wire.line((1.85, 22.15), (5.1 + inset, 18.9 - inset));
            }
            let pin = g.shift(inset, -inset);
            let length = 2.9 - 1.15 * part(t, 0.63, 1.);
            for x in [6.25, 9.85] {
                pin.weight(0.86)
                    .line((x, x + 7.9), (x + length, x + 7.9 - length));
            }
        }
        0xe1fe => {
            for i in [-1., 0., 1.] {
                let jump = pulse((t - 0.18 * (i + 1.)) / 0.64);
                g.dot(
                    (12. + i * (6.35 + 0.52 * k), 12. - 3.3 * jump),
                    1.35 * 24. / 17. + 0.24 * jump,
                );
            }
        }
        0xeb50 => {
            g.rect(4.06, 2.58, 15.88, 18.84, 3.66);
            for i in 0..3 {
                let y = 7.6 + 4.4 * i as f32;
                let on = part(t, 0.18 * i as f32, 0.56 + 0.18 * i as f32);
                let tap = pulse(on);
                g.dot((7.89, y), 1.03 + 0.27 * tap);
                let last = if i == 2 { 14.1 } else { 16.05 };
                g.weight(0.84)
                    .line((11.3, y), (last + 0.84 * on - 1.36 * tap, y));
            }
        }
        _ => return false,
    }
    true
}
