//! Timeline edits retain the original presentation times of the source
//! portions that survive. No analysis is run when the user confirms a cut.
use super::{
    Edit,
    follow::Point,
    keys::{Curve, Key, Target, Track},
};

/// (old start and end relative to the old trim, start on the new reel).
type Span = (f64, f64, f64);

fn portions(spans: &[Span], start: f64, end: f64) -> impl Iterator<Item = Span> + '_ {
    spans.iter().filter_map(move |&(left, right, dst)| {
        let a = start.max(left);
        let b = end.min(right);
        (b - a > 1e-5).then_some((a, b, dst + a - left))
    })
}

/// Persist boundary values as well as interior keys. Holding the final
/// sampled frame avoids a tween across a newly inserted shot.
fn piece(out: &mut Track, input: &Track, left: f64, right: f64, dst: f64) {
    if left >= right {
        return;
    }
    let Some(value) = input.value(left) else {
        return;
    };
    let curve = input
        .keys
        .iter()
        .rev()
        .find(|k| k.at <= left)
        .map_or(Curve::Hold, |k| k.curve);
    out.put(Key {
        at: dst,
        value,
        curve,
    });
    for k in input.keys.iter().filter(|k| k.at > left && k.at < right) {
        out.put(Key {
            at: dst + (k.at - left),
            ..*k
        });
    }
    let final_frame = right - 1. / 30.;
    if final_frame > left + 1. / 60.
        && let Some(value) = input.value(final_frame)
    {
        out.put(Key {
            at: dst + final_frame - left,
            value,
            curve: Curve::Hold,
        });
    }
}
impl Edit {
    /// A media cue (including a pause) is attached to one frame. A repeated
    /// shot repeats the entire cue with its own local-time animation. Keep the
    /// old list intact during mapped_time() so all the old pauses still count.
    pub(crate) fn remap_studio(&mut self, spans: &[Span]) -> Vec<std::ops::Range<usize>> {
        let mut banners=Vec::new();
        let indices: Vec<_> = self.banners.iter().map(|banner| {
            let start=banners.len();
            for &(left,right,dst) in spans {
                if left <= banner.t && banner.t < right {
                    let mut copy=banner.clone();
                    copy.t=dst + (banner.t-left);
                    banners.push(copy);
                }
            }
            start..banners.len()
        }).collect();
        if self.studio.empty() {
            self.banners=banners;
            return indices;
        }
        let mut old = std::mem::take(&mut self.studio);
        let mut studio = super::Studio::default();
        studio.privacy.style = old.privacy.style;
        studio.privacy.strength = old.privacy.strength;
        for mask in old.privacy.areas.drain(..) {
            for (a, b, t) in portions(spans, mask.from - self.a, mask.to - self.a) {
                let mut m = mask.clone();
                m.from = t;
                m.to = t + b - a;
                let start = self.a + a;
                let end = self.a + b;
                m.points.retain(|(at, _)| *at > start && *at < end);
                if let Some(first) = mask.rect(start) {
                    m.points.insert(0, (start, first));
                }
                if let Some(last) = mask.rect(end) {
                    m.points.push((end, last));
                }
                for (at, _) in &mut m.points {
                    *at = t + (*at - start);
                }
                studio.privacy.areas.push(m);
            }
        }
        studio
            .privacy
            .areas
            .sort_by(|a, b| a.from.total_cmp(&b.from));
        for track in old.follows.drain(..) {
            for (a, b, t) in portions(spans, track.from - self.a, track.to - self.a) {
                let start = self.a + a;
                let end = self.a + b;
                let mut m = super::follow::PathTrack {
                    slot: track.slot,
                    from: t,
                    to: t + b - a,
                    points: vec![],
                };
                if let Some(crop) = track.at(start) {
                    m.points.push(Point {
                        at: t,
                        crop,
                        cut: true,
                    });
                }
                m.points.extend(
                    track
                        .points
                        .iter()
                        .filter(|p| p.at > start && p.at < end)
                        .map(|p| Point {
                            at: t + p.at - start,
                            ..*p
                        }),
                );
                if let Some(crop) = track.at(end - 1e-8) {
                    m.points.push(Point {
                        at: m.to,
                        crop,
                        cut: false,
                    });
                }
                if !m.points.is_empty() {
                    studio.follows.push(m);
                }
            }
        }
        for cutout in old.cutouts.drain(..) {
            for (a, b, t) in portions(spans, cutout.from - self.a, cutout.to - self.a) {
                let mut m = cutout.clone();
                m.offset += (a + self.a - cutout.from).max(0.);
                if m.duration <= 0. {
                    m.duration = cutout.to - cutout.from;
                }
                m.from = t;
                m.to = t + b - a;
                studio.cutouts.push(m);
            }
        }
        // The global FFmpeg audio source changes identity after assembly.
        // Never mix an old vocal cache over different speech or inserted clips.
        for track in old.tracks.drain(..) {
            if matches!(track.target, Target::Frame(_) | Target::Sound) {
                let mut out = Track {
                    keys: vec![],
                    ..track.clone()
                };
                for &(l, r, t) in spans {
                    piece(&mut out, &track, self.a + l, self.a + r, t);
                }
                if !out.keys.is_empty() {
                    studio.tracks.push(out);
                }
            } else if let Target::Banner(i) = track.target {
                if let Some(copies)=indices.get(i) {
                    for j in copies.clone() {
                        studio.tracks.push(Track {
                            target: Target::Banner(j),
                            ..track.clone()
                        });
                    }
                }
            } else {
                let (index, items, target): (usize, Vec<(f64, Option<f64>)>, fn(usize) -> Target) =
                    match track.target {
                        Target::Blur(i) => (
                            i,
                            self.blurs.iter().map(|b| (b.at, b.length)).collect(),
                            Target::Blur,
                        ),
                        Target::Label(i) => (
                            i,
                            self.texts.iter().map(|b| (b.at, b.length)).collect(),
                            Target::Label,
                        ),
                        _ => continue,
                    };
                let mut dst = 0;
                for (i, (start, dur)) in items.into_iter().enumerate() {
                    if dur.is_none() && start <= 0. {
                        if i == index {
                            let mut out = Track {
                                target: target(dst),
                                keys: vec![],
                                ..track.clone()
                            };
                            for &(l, r, t) in spans {
                                piece(
                                    &mut out,
                                    &track,
                                    self.mapped_time(l) - start,
                                    self.mapped_time(r) - start,
                                    t - start,
                                );
                            }
                            if !out.keys.is_empty() {
                                studio.tracks.push(out);
                            }
                        }
                        dst += 1;
                    } else {
                        for (a, b, _) in
                            portions(spans, start, dur.map_or(self.span(), |d| start + d))
                        {
                            if i == index {
                                let mut out = Track {
                                    target: target(dst),
                                    keys: vec![],
                                    ..track.clone()
                                };
                                let origin = self.mapped_time(start) + start.min(0.);
                                piece(
                                    &mut out,
                                    &track,
                                    self.mapped_time(a) - origin,
                                    self.mapped_time(b) - origin,
                                    0.,
                                );
                                if !out.keys.is_empty() {
                                    studio.tracks.push(out);
                                }
                            }
                            dst += 1;
                        }
                    }
                    if i >= index {
                        break;
                    }
                }
            }
        }
        self.studio = studio;
        self.banners = banners;
        indices
    }
}

#[cfg(test)]
mod tests {
    use super::super::{keys::Param, portrait::Cutout, privacy::Area};
    use super::*;
    #[test]
    fn inserted_shot_keeps_masks_disjoint_and_moves_camera_samples() {
        let mut e = Edit {
            a: 3.,
            b: 6.,
            dur: 8.,
            ..Edit::default()
        };
        e.studio
            .privacy
            .areas
            .push(Area::custom([0.3, 0.2, 0.9, 0.4], 3.2, 5.3));
        e.studio.cutouts.push(Cutout {
            slot: 1,
            from: 3.,
            to: 6.,
            offset: 0.,
            duration: 3.,
            key: String::new(),
            options: Default::default(),
        });
        for (at, value) in [(3., 100.), (5., 40.)] {
            e.studio.put_key(
                Target::Sound,
                Param::Volume,
                Key {
                    at,
                    value,
                    curve: Curve::Linear,
                },
            );
        }
        e.remap_studio(&[(0., 1., 0.), (1., 3., 3.)]);
        assert_eq!(e.studio.privacy.areas.len(), 2);
        assert!(
            e.studio
                .privacy
                .areas
                .iter()
                .all(|m| m.active(2.).is_none())
        );
        assert!(e.studio.privacy.areas[1].active(4.).is_some());
        assert_eq!(e.studio.cutouts[1].offset, 1.);
        assert_eq!(e.studio.cutouts[1].from, 3.);
        assert_eq!(e.studio.tracks[0].value(3.), Some(70.));
        assert_eq!(e.studio.tracks[0].value(4.), Some(40.));
    }
}
