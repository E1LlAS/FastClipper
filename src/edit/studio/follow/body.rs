//! Body detections change width with every stride. Sample clothing near the
//! centre and remember competing paths across a brief occlusion. All of this
//! state belongs to one pass over the clip, never to the saved crop path.
use super::{Found, Frame, Rect4, Tracker, area, center};

/// Replace only the central column of the appearance grid. Four horizontal
/// bands cover head to upper legs. Medians keep a swinging arm or a few
/// bright background pixels from dominating the colour of the torso.
pub(super) fn sample(frame: &Frame, r: Rect4, grid: &mut [u8; 36]) {
    let (w, h, rgb) = frame;
    for row in 0..4 {
        let mut channels = [[0u8; 24]; 3];
        for i in 0..24 {
            let u = 0.30 + 0.40 * ((i % 6) as f64 + 0.5) / 6.;
            // Use 16 of 20 rows across the inner 80%. The lower quarter of
            // a walking box alternates between moving feet and the ground.
            let v = 0.10 + 0.80 * ((row * 4 + i / 6) as f64 + 0.5) / 20.;
            let x = (((r[0] + u * (r[2] - r[0])) * *w as f64) as usize).min(w - 1);
            let y = (((r[1] + v * (r[3] - r[1])) * *h as f64) as usize).min(h - 1);
            for c in 0..3 {
                channels[c][i] = rgb[(y * w + x) * 3 + c];
            }
        }
        for (c, samples) in channels.iter_mut().enumerate() {
            samples.sort_unstable();
            grid[row * 9 + 3 + c] = ((samples[11] as u16 + samples[12] as u16) / 2) as u8;
        }
    }
}

fn difference(a: &Found, b: &Found) -> f64 {
    // Give the two middle bands double weight. Discount coherent changes
    // of illumination, retaining colour differences and garment contrast.
    let mut delta = [0.; 12];
    let mut offset = 0.;
    let weights = [1., 2., 2., 1.];
    for (i, d) in delta.iter_mut().enumerate() {
        let k = i / 3 * 9 + 3 + i % 3;
        *d = a.appearance[k] as f64 - b.appearance[k] as f64;
        offset += weights[i / 3] * *d / 18.;
    }
    delta.iter().enumerate().map(|(i, v)| weights[i / 3] * (v - 0.55 * offset).abs()).sum::<f64>() / 1800.
}

fn width(r: Rect4) -> f64 {
    (r[2] - r[0]).max(1e-6)
}
fn height(r: Rect4) -> f64 {
    (r[3] - r[1]).max(1e-6)
}
fn separation(a: Rect4, b: Rect4) -> f64 {
    let (p, q) = (center(a), center(b));
    ((p[0] - q[0]) / width(a)).hypot((p[1] - q[1]) / height(a))
}

pub(super) struct Motion {
    recent: Found,
    aspect: f64,
    others: Vec<Found>,
    pending: Option<Found>,
    hz: f64,
    frame_height_over_width: f64,
}

impl Motion {
    pub(super) fn new(seed: Found, hz: f64, frame_height_over_width: f64) -> Self {
        Self {
            recent: seed,
            aspect: width(seed.bounds) / height(seed.bounds),
            others: Vec::new(),
            pending: None,
            hz,
            frame_height_over_width,
        }
    }

    /// A neighbouring pedestrian may pass through the predicted position
    /// while the selected person is hidden. Keep only continuous neighbours
    /// during the gap so that a genuinely new detection can re-enter.
    fn competing_paths(&self, hits: &[Found]) -> Vec<f64> {
        let mut costs = vec![f64::INFINITY; hits.len()];
        for other in &self.others {
            let mut best = None;
            let mut cost = f64::INFINITY;
            for (i, hit) in hits.iter().enumerate() {
                let d = separation(other.bounds, hit.bounds);
                let scale = (height(hit.bounds) / height(other.bounds)).ln().abs();
                if d >= 0.5 || scale >= 0.23 {
                    continue;
                }
                let appearance = difference(hit, other);
                let score = d + scale + 0.45 * appearance;
                if appearance < 0.43 && score < cost {
                    best = Some(i);
                    cost = score;
                }
            }
            if let Some(i) = best {
                costs[i] = costs[i].min(cost);
            }
        }
        costs
    }

    pub(super) fn choose(&mut self, t: &mut Tracker, hits: &[Found], cut: bool) -> Option<Rect4> {
        if cut {
            // Keep the stricter whole-grid identity test at scene changes.
            t.velocity = [0.; 2];
            let hit = t.choose(hits, true);
            *self = Self::new(t.last, self.hz, self.frame_height_over_width);
            return hit;
        }
        let last = t.last.bounds;
        let pos = center(last);
        let h = height(last).max(0.05);
        let w = width(last).max(height(last) * self.aspect).max(0.035);
        let gap = t.missing as f64 / self.hz;
        let elapsed = t.missing as f64 + 1.;
        // Forecast only for association. No invented motion is sent to the
        // crop when the user requested Hold, Return or Reset on a lost target.
        let horizon = elapsed.min(self.hz * 0.5) * (2. - gap / 0.75).clamp(0., 1.);
        let predicted = [pos[0] + t.velocity[0] * horizon, pos[1] + t.velocity[1] * horizon];
        // A narrow side-on silhouette can travel several box widths during
        // a dropout. Express one body height in horizontal frame units and
        // bound the lateral allowance to one second. Limit vertical drift.
        let lateral = (height(last) * self.frame_height_over_width).max(2. * w);
        let reach_x = 0.95 * w + lateral * gap.min(1.);
        let reach_y = h * (0.95 + 0.75 * gap.min(1.));
        let competing = self.competing_paths(hits);
        let mut ranked = Vec::new();
        for (i, hit) in hits.iter().enumerate() {
            let r = hit.bounds;
            let c = center(r);
            let (dx, dy) = (c[0] - predicted[0], c[1] - predicted[1]);
            if (dx / reach_x).hypot(dy / reach_y) > 1. {
                continue;
            }
            let d = (dx / w).hypot(dy / h);
            let extended = d > 0.95 + 2. * gap.min(1.);
            let size = (area(r) / area(last).max(1e-8)).ln().abs();
            let scale = (height(r) / height(last)).ln().abs();
            if size > 0.98 || scale > 0.40 {
                continue;
            }
            let original = difference(hit, &t.anchor);
            let recent = difference(hit, &self.recent);
            if (extended && (t.missing < 2 || scale > 0.25 || original > 0.24))
                || original > 0.50
                || recent > 0.37
                || (t.missing > 0 && (recent > 0.24 || original > 0.36))
                || (d > 0.55 && recent > 0.25)
                || (t.missing >= 2 && original * 0.35 + recent * 0.65 > 0.12)
                || (competing[i].is_finite()
                    && (t.missing > 0 || competing[i] + 0.1 < d + scale + recent * 0.45))
            {
                continue;
            }
            ranked.push((d * 0.36 + scale * 0.25 + size * 0.05 + recent + original * 0.55, i, extended));
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        let best = ranked
            .first()
            .filter(|(score, ..)| ranked.get(1).is_none_or(|(other, ..)| other - score > 0.085))
            .map(|&(_, i, extended)| (i, extended));
        // Reacquisition needs two consistent detections. In particular a
        // single merged box must not overwrite the appearance model.
        let confirmed = best
            .filter(|&(i, extended)| {
                t.missing == 0
                    || self.pending.is_some_and(|p| {
                        let x = center(hits[i].bounds)[0];
                        // A distant candidate needs visible progress along the
                        // displacement. Do not pan to a stationary or oncoming lookalike.
                        let advance = (x - center(p.bounds)[0]) * (x - pos[0]).signum();
                        (!extended || advance >= 0.02 * w)
                            && separation(p.bounds, hits[i].bounds) <= 0.6
                            && difference(&p, &hits[i]) <= 0.28
                    })
            })
            .map(|(i, _)| i);
        self.others.clear();
        for (i, hit) in hits.iter().enumerate() {
            if confirmed.map_or(competing[i].is_finite(), |chosen| i != chosen) {
                self.others.push(*hit);
            }
        }
        let Some(index) = confirmed else {
            self.pending = best.map(|(i, _)| hits[i]);
            t.missing += 1;
            return None;
        };
        let hit = hits[index];
        self.pending = None;
        let now = center(hit.bounds);
        for i in 0..2 {
            let measured = (now[i] - pos[i]) / elapsed;
            t.velocity[i] = if gap >= 0.5 { measured } else { t.velocity[i] * 0.55 + measured * 0.45 };
        }
        // Keep the widest recent stride, decaying over time as poses change.
        self.aspect = (self.aspect * (-0.3 / self.hz).exp()).max(width(hit.bounds) / height(hit.bounds));
        for (a, b) in self.recent.appearance.iter_mut().zip(hit.appearance) {
            *a = ((3 * *a as u16 + b as u16 + 2) / 4) as u8;
        }
        t.last = hit;
        t.missing = 0;
        Some(hit.bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Focus, Lost, Observed, Settings, WHOLE, describe, walk};
    use super::*;

    fn person(x: f64, colour: [u8; 3]) -> Found {
        Found { bounds: [x - 0.05, 0.20, x + 0.05, 0.70], appearance: std::array::from_fn(|i| colour[i % 3]) }
    }

    #[test]
    fn strides_and_lighting_changes_do_not_replace_the_clothing_sample() {
        let sample = |cx: f64, half: f64, light: u8, bg: [u8; 3]| {
            let frame = (
                200,
                80,
                (0..200 * 80)
                    .flat_map(|i| {
                        let x = (i % 200) as f64 / 200.;
                        let y = (i / 200) as f64 / 80.;
                        if (x - cx).abs() < 0.05 && y < 0.69 {
                            [75 + light, 28 + light, 115 + light]
                        } else {
                            bg
                        }
                    })
                    .collect(),
            );
            describe(&frame, [cx - half, 0.1, cx + half, 0.9], true)
        };
        let seed = sample(0.35, 0.06, 0, [230, 240, 240]);
        let mut tracker = Tracker::new(seed);
        let mut motion = Motion::new(seed, 10., 0.4);
        let changed_ground = sample(0.35, 0.10, 0, [0, 0, 0]);
        assert!(difference(&seed, &changed_ground) < 1e-6);
        for hit in [
            sample(0.38, 0.10, 30, [25, 10, 20]),
            sample(0.41, 0.06, 30, [15, 25, 80]),
            sample(0.41, 0.10, 0, [240, 225, 15]),
            sample(0.38, 0.06, 0, [145, 210, 135]),
        ] {
            assert_eq!(motion.choose(&mut tracker, &[hit], false), Some(hit.bounds));
        }
    }

    #[test]
    fn crossing_bystander_keeps_its_own_path_while_selected_person_is_hidden() {
        let actor = |x| person(x, [75, 35, 105]);
        let seed = actor(0.30);
        let mut tracker = Tracker::new(seed);
        let mut motion = Motion::new(seed, 10., 1.);
        for (x, y) in [(0.30, 0.52), (0.32, 0.50), (0.34, 0.48)] {
            assert_eq!(motion.choose(&mut tracker, &[actor(y), actor(x)], false), Some(actor(x).bounds));
        }
        // Even identical clothing must not let a known bystander take over.
        for x in [0.46, 0.44, 0.42, 0.40, 0.38, 0.36] {
            assert_eq!(motion.choose(&mut tracker, &[actor(x)], false), None);
        }
        assert_eq!(motion.choose(&mut tracker, &[actor(0.34), actor(0.48)], false), None);
        assert_eq!(motion.choose(&mut tracker, &[actor(0.50), actor(0.32)], false), Some(actor(0.50).bounds));
        // Even a single missed detection can span a sizeable gap at slow pace.
        assert_eq!(motion.choose(&mut tracker, &[], false), None);
        assert_eq!(motion.choose(&mut tracker, &[actor(0.54)], false), None);
        assert_eq!(motion.choose(&mut tracker, &[actor(0.56)], false), Some(actor(0.56).bounds));
        let stranger = person(0.51, [200, 170, 35]);
        assert_eq!(motion.choose(&mut tracker, &[stranger], true), None);
        assert_eq!(motion.choose(&mut tracker, &[stranger], false), None);
        assert_eq!(motion.choose(&mut tracker, &[actor(0.80)], true), Some(actor(0.80).bounds));
    }

    #[test]
    fn narrow_walkers_cross_in_opposite_directions_before_velocity_is_known() {
        for frame_ratio in [9. / 16., 1., 16. / 9.] {
            for sign in [-1., 1.] {
                // Both people wear the same colour. The selected one is
                // hidden directly after the anchor frame for one second.
                let unit = 0.24 * frame_ratio;
                let actor = |travel: f64| {
                    let x = 0.50 + sign * (travel - 0.50) * unit;
                    Found {
                        bounds: [x - 0.10 * unit, 0.23, x + 0.10 * unit, 0.47],
                        ..person(x, [35, 120, 165])
                    }
                };
                let seed = actor(0.);
                let mut tracker = Tracker::new(seed);
                let mut motion = Motion::new(seed, 10., frame_ratio);
                assert_eq!(motion.choose(&mut tracker, &[seed, actor(1.)], false), Some(seed.bounds));
                for step in 1..=10 {
                    assert_eq!(motion.choose(&mut tracker, &[actor(1. - 0.06 * step as f64)], false), None);
                }
                assert_eq!(motion.choose(&mut tracker, &[actor(0.34), actor(0.88)], false), None);
                assert_eq!(
                    motion.choose(&mut tracker, &[actor(0.96), actor(0.28)], false),
                    Some(actor(0.96).bounds)
                );
            }
        }
    }

    #[test]
    fn distant_stationary_or_approaching_lookalike_cannot_extend_the_track() {
        let actor = |x| Found { bounds: [x - 0.03, 0.25, x + 0.03, 0.55], ..person(x, [80, 60, 110]) };
        let seed = actor(0.35);
        let mut tracker = Tracker::new(seed);
        let mut motion = Motion::new(seed, 10., 1.);
        for _ in 0..12 {
            assert_eq!(motion.choose(&mut tracker, &[], false), None);
        }
        for x in [0.65, 0.65, 0.64, 0.63] {
            assert_eq!(motion.choose(&mut tracker, &[actor(x)], false), None);
        }
    }

    #[test]
    fn missing_body_respects_hold_return_and_reset_and_ignores_a_single_flash() {
        let seed = person(0.30, [60, 135, 80]);
        let initial = [0.10, 0.20, 0.50, 0.70];
        let frames: Vec<_> = (0..15)
            .map(|i| Observed {
                at: i as f64 / 10.,
                hits: if i == 10 { vec![seed] } else { vec![person(0.31, [180, 5, 245])] },
                cut: false,
                base: Some(WHOLE),
            })
            .collect();
        for lost in [Lost::Hold, Lost::Return, Lost::Reset] {
            let settings = Settings { focus: Focus::Torso, lost, ..Default::default() };
            let (path, matches) = walk(frames.iter(), seed, initial, &settings, 10., 1., false);
            assert_eq!(matches, 0);
            let held = |p: &super::super::Point| (p.crop[0] - initial[0]).abs() < 1e-6;
            assert_eq!(held(&path[0]), lost != Lost::Reset);
            assert_eq!(held(path.last().unwrap()), lost == Lost::Hold);
        }
    }
}
