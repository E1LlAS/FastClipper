//! Simultaneous cues are independent. Paint and hit-test the same slots
//! without changing the order, text or timestamps in the exported subtitles.
use super::{EditorUi, LineDrag, Phrase, Pos2, Rect, lane_hit, lane_hit_where, pos2};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const STEP: f32 = 28.;

#[derive(Default, Clone)]
pub(super) struct Layout {
    slots: std::sync::Arc<[usize]>,
    rows: usize,
}

impl Layout {
    pub fn new(cues: &[Phrase]) -> Self {
        // Most subtitle tracks never overlap. No per-frame allocations there.
        if cues.windows(2).all(|pair| pair[0].t1 <= pair[1].t0) {
            return Self::default();
        }
        let mut order: Vec<_> = (0..cues.len()).collect();
        order.sort_unstable_by(|&a, &b| cues[a].t0.total_cmp(&cues[b].t0).then(a.cmp(&b)));
        let mut slots = vec![0; cues.len()];
        // End times are non-negative, so the bit order is also the time order.
        let mut ends = BinaryHeap::new();
        for index in order {
            let cue = &cues[index];
            let slot = match ends.peek() {
                Some(&Reverse((until, slot))) if f64::from_bits(until) <= cue.t0 => {
                    ends.pop();
                    slot
                }
                _ => ends.len(),
            };
            slots[index] = slot;
            ends.push(Reverse((cue.t1.max(0.).to_bits(), slot)));
        }
        Self {
            slots: slots.into(),
            rows: ends.len(),
        }
    }

    pub fn freeze(&self) -> Option<Self> {
        (self.rows > 1).then(|| self.clone())
    }

    /// The neighbouring cues in another row can overlap the active one.
    /// Only neighbours in its own row limit a horizontal drag.
    fn bounds(&self, cues: &[Phrase], index: usize, duration: f64) -> (f64, f64) {
        if self.rows <= 1 {
            let from = cues[..index].last().map_or(0., |p| p.t1);
            let until = cues.get(index + 1).map_or(duration, |p| p.t0);
            return (from, until);
        }
        let mut from = 0_f64;
        let mut until = duration;
        for (i, other) in cues.iter().enumerate() {
            if self.slots[i] != self.slots[index] || i == index {
                continue;
            }
            if other.t1 <= cues[index].t0 {
                from = from.max(other.t1);
            } else {
                until = until.min(other.t0);
            }
        }
        (from, until)
    }

    pub fn extra_height(&self) -> f32 {
        self.rows.saturating_sub(1) as f32 * STEP
    }

    pub fn rect(&self, index: usize, lane: Rect, (x0, x1): (f32, f32)) -> Rect {
        let top = lane.top() + 3. + self.slots.get(index).copied().unwrap_or(0) as f32 * STEP;
        Rect::from_min_max(pos2(x0, top), pos2(x1, top + 26.))
    }

    pub fn hit(
        &self,
        items: &[(f32, f32)],
        selected: Option<usize>,
        pos: Pos2,
        lane: Rect,
        left: f32,
        right: f32,
    ) -> Option<(usize, u8)> {
        if self.rows <= 1 {
            return lane_hit(items, selected, pos.x, left, right);
        }
        let slot = (((pos.y - lane.top() - 2.) / STEP).floor() as usize).min(self.rows - 1);
        lane_hit_where(items, selected, pos.x, left, right, |i| {
            self.slots[i] == slot
        })
    }
}

impl EditorUi {
    pub(super) fn caption_layout(&self) -> Layout {
        if matches!(self.line_drag, Some(LineDrag::Sub(..)))
            && let Some(held) = &self.held_caption_rows
            && held.slots.len() == self.e.subs.len()
        {
            return held.clone();
        }
        Layout::new(&self.e.subs)
    }

    pub(super) fn drag_sub(&mut self, i: usize, mode: u8, t: f64) {
        if i >= self.e.subs.len() || !t.is_finite() {
            return;
        }
        let (lo, hi) = self.caption_layout().bounds(&self.e.subs, i, self.e.dur);
        // Timeline drags restore sorted order and selection on release. The
        // numeric inspector refers to a fixed index, so keep its order stable.
        let (left, right) = if matches!(self.line_drag, Some(LineDrag::Sub(..))) {
            (lo, hi)
        } else {
            let prev = self.e.subs[..i].last().map_or(lo, |p| p.t0.max(lo));
            let next = self.e.subs.get(i + 1).map_or(hi, |p| p.t0.min(hi));
            (prev, next)
        };
        let ph = &mut self.e.subs[i];
        let len = ph.t1 - ph.t0;
        let min_len = if len > 0.0 { len.min(0.2) } else { 0.01 };
        let last_start = right.min(ph.t1 - min_len);
        let last_move = right.min(hi - len);
        match mode {
            1 if left <= last_start => ph.t0 = t.clamp(left, last_start),
            2 if ph.t0 + min_len <= hi => ph.t1 = t.clamp(ph.t0 + min_len, hi),
            0 if len > 0.0 && left <= last_move => {
                ph.t0 = t.clamp(left, last_move);
                ph.t1 = ph.t0 + len;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(t0: f64, t1: f64) -> Phrase {
        Phrase {
            translation: None,
            speaker: 0,
            t0,
            t1,
            text: "Фраза".into(),
        }
    }

    #[test]
    fn overlapping_imports_have_distinct_visible_and_draggable_rows() {
        let layout = Layout::new(&[cue(0.63, 1.7), cue(0.63, 4.6), cue(1.7, 2.)]);
        assert_eq!(layout.extra_height(), STEP);
        let lane = Rect::from_min_max(pos2(0., 80.), pos2(500., 140.));
        let bars = [(63., 170.), (63., 460.), (170., 200.)];
        let first = layout.rect(0, lane, bars[0]);
        let second = layout.rect(1, lane, bars[1]);
        assert!(!first.intersects(second));
        assert_eq!(layout.rect(2, lane, bars[2]).top(), first.top());
        for (index, rect) in [(0, first), (1, second)] {
            let hit = |x| {
                layout.hit(
                    &bars,
                    Some(1 - index),
                    pos2(x, rect.center().y),
                    lane,
                    0.,
                    500.,
                )
            };
            assert_eq!(hit(95.), Some((index, 0)));
            assert_eq!(hit(63.), Some((index, 1)));
        }
    }

    #[test]
    fn drag_limits_skip_other_rows_but_retain_neighbours_on_the_same_row() {
        let cues = [cue(0.63, 1.7), cue(0.63, 4.6), cue(2., 3.)];
        let held = Layout::new(&cues).freeze().unwrap();
        assert_eq!(held.bounds(&cues, 0, 7.), (0., 2.));
        assert_eq!(held.bounds(&cues, 1, 7.), (0., 7.));
        assert_eq!(held.bounds(&cues, 2, 7.), (1.7, 7.));
    }

    #[test]
    fn touching_cues_use_one_track_and_unsorted_nested_cues_keep_their_ids() {
        assert_eq!(Layout::new(&[cue(0., 1.), cue(1., 2.)]).extra_height(), 0.);
        let layout = Layout::new(&[cue(1., 2.), cue(0., 4.), cue(0.5, 3.)]);
        assert_eq!(layout.slots.as_ref(), [2, 0, 1]);
        assert_eq!(layout.extra_height(), 2. * STEP);
    }
}
