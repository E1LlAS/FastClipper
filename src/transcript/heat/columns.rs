//! One immutable set of samples for both painting and pointer actions.
use super::{Layers, Track};

#[derive(Clone, Copy, PartialEq)]
struct Window {
    left: f64,
    span: f64,
    count: usize,
    layers: Layers,
}

#[derive(Default)]
pub(super) struct Column {
    pub heights: [f32; 5],
    seconds: [usize; 5],
    pub missing_chat: bool,
}

#[derive(Default)]
pub(super) struct Columns {
    window: Option<Window>,
    pub list: Vec<Column>,
}

impl Columns {
    pub fn update(
        &mut self,
        data: &Track,
        scores: &[i32],
        layers: Layers,
        left: f64,
        span: f64,
        count: usize,
    ) {
        let window = Window {
            left,
            span,
            count,
            layers,
        };
        if self.window == Some(window) {
            return;
        }
        self.window = Some(window);
        self.list.clear();
        let boundary = |col: usize| left + span * col as f64 / count as f64;
        let n = data.points.len();
        for col in 0..count {
            let a = boundary(col);
            let b = boundary(col + 1);
            // Whole seconds belong to exactly one column. When magnified,
            // several columns may show portions of the same sampled second.
            let first = if b - a < 1. || col == 0 {
                a.floor()
            } else {
                a.ceil()
            } as usize;
            let end = (b.ceil() as usize).min(n);
            let mut item = Column::default();
            for i in first..end {
                let point = data.points[i];
                let levels = [
                    scores[i] as f32 / 100.,
                    (point.ratio / 6.).max((point.messages as f32).ln_1p() / 8.),
                    point.db / 24.,
                    if point.command {
                        1.5
                    } else {
                        point
                            .events
                            .vocal()
                            .max(point.events.speech / 2)
                            .max(point.events.applause)
                            .max(point.events.cheer) as f32
                            / 75.
                    },
                    (point.marks.saturating_add(point.clips) as f32).ln_1p() / 2.,
                ];
                item.missing_chat |= point.chat_missing;
                for (j, level) in levels.into_iter().enumerate() {
                    if level > item.heights[j] {
                        item.heights[j] = level;
                        item.seconds[j] = i;
                    }
                }
            }
            self.list.push(item);
        }
    }

    pub fn target(&self, col: usize, lane: usize, raw: f64) -> f64 {
        let Some(window) = self.window else {
            return raw;
        };
        let Some(item) = self.list.get(col) else {
            return raw;
        };
        if item.heights[lane] <= 0.001 || window.span <= window.count as f64 {
            raw
        } else {
            (item.seconds[lane] as f64).max(window.left)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_hours_in_three_hundred_columns_snap_to_each_visible_peak() {
        let mut track = Track::default();
        track.points.resize(14_400, Default::default());
        let mut scores = vec![0; 14_400];
        scores[47] = 93;
        track.points[29].messages = 230;
        track.points[12].db = 32.;
        track.points[5].command = true;
        track.points[6].marks = 2;
        track.points[25].marks = 14;
        track.points[17].chat_missing = true;
        track.points[48].db = 60.;
        let mut columns = Columns::default();
        let mut layers = Layers::default();
        columns.update(&track, &scores, layers, 0., 14400., 300);
        for (lane, t) in [47., 29., 12., 5., 25.].into_iter().enumerate() {
            assert_eq!(columns.target(0, lane, 30.125), t);
        }
        assert!(columns.list[0].missing_chat);
        assert_eq!(columns.target(1, 2, 68.75), 48.);
        assert_eq!(columns.target(2, 2, 98.75), 98.75);
        scores[31] = 100;
        columns.update(&track, &scores, layers, 0., 14400., 300);
        assert_eq!(columns.target(0, 0, 1.), 47.);
        layers.voice = false;
        columns.update(&track, &scores, layers, 0., 14400., 300);
        assert_eq!(columns.target(0, 0, 1.), 31.);
        columns.update(&track, &scores, layers, 0., 12., 300);
        assert_eq!(columns.target(125, 3, 5.019), 5.019);
        columns.update(&track, &scores, layers, 48., 14352., 299);
        assert_eq!(columns.target(0, 2, 77.), 48.);
    }
}
