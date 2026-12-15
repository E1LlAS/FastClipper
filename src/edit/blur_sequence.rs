//! One timed alpha plane per contiguous run of automatic blur layers.
use super::{Edit, visible_interval};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

impl Edit {
    pub(super) fn blur_sequence(
        &self,
        work: &Path,
        indices: &[usize],
        total: f64,
        late: &dyn Fn(f64) -> f64,
    ) -> Result<PathBuf, String> {
        let (w, h) = self.out_size();
        let (mw, mh) = (w.div_ceil(4), h.div_ceil(4));
        let end = (total * 30.).ceil().max(1.) as u64;
        let mut events: BTreeMap<u64, Vec<(usize, bool)>> = BTreeMap::new();
        events.entry(0).or_default();
        events.entry(end).or_default();
        for &idx in indices {
            let b = &self.blurs[idx];
            if let Some((a, z)) = visible_interval(b.at, b.length, self.span()) {
                let (a, z) = (late(a), late(z));
                if z <= a {
                    continue;
                }
                let from = (a * 30.).floor() as u64;
                let to = ((z * 30.).ceil() as u64).min(end);
                if from < to {
                    events.entry(from).or_default().push((idx, true));
                    events.entry(to).or_default().push((idx, false));
                }
            }
        }
        let mut events = events.into_iter().peekable();
        let mut active = BTreeSet::new();
        let mut list = String::from("ffconcat version 1.0\n");
        let key = indices[0];
        let blank = format!("mask{key}_empty.png");
        image::GrayImage::new(mw, mh)
            .save(work.join(&blank))
            .map_err(|e| e.to_string())?;
        while let Some((frame, changes)) = events.next() {
            let Some(&(next, _)) = events.peek() else {
                break;
            };
            for (i, on) in changes {
                if on {
                    active.insert(i);
                } else {
                    active.remove(&i);
                }
            }
            let name = if active.is_empty() {
                blank.clone()
            } else {
                let mut mask = image::GrayImage::new(mw, mh);
                for &idx in &active {
                    let b = &self.blurs[idx];
                    let Some(([x, y, r, d], pad)) = b.patch(w, h) else {
                        continue;
                    };
                    let [l, t, right, bottom] = b.pixel_rect(w, h).unwrap();
                    for j in y / 4..d.div_ceil(4) {
                        for i in x / 4..r.div_ceil(4) {
                            // Extend the solid core by a texel before bilinear upscaling.
                            let dx = l
                                .saturating_sub(i * 4 + 6)
                                .max((i * 4).saturating_sub(right + 2));
                            let dy = t
                                .saturating_sub(j * 4 + 6)
                                .max((j * 4).saturating_sub(bottom + 2));
                            let f = ((dx as f32).hypot(dy as f32) / pad.max(1) as f32).min(1.);
                            let alpha =
                                (127.5 * (1. + (std::f32::consts::PI * f).cos())).round() as u8;
                            let px = &mut mask.get_pixel_mut(i, j).0[0];
                            *px = (*px).max(alpha);
                        }
                    }
                }
                let name = format!("mask{key}_{frame}.png");
                mask.save(work.join(&name)).map_err(|e| e.to_string())?;
                name
            };
            let us = |f: u64| (f * 1_000_000 + 15) / 30;
            list += &format!(
                "file '{name}'\noption framerate 30\nduration {:.6}\n",
                (us(next) - us(frame)) as f64 / 1e6
            );
        }
        list += &format!("file '{blank}'\noption framerate 30\n");
        let path = work.join(format!("mask{key}.txt"));
        std::fs::write(&path, list).map_err(|e| e.to_string())?;
        Ok(path)
    }
}
