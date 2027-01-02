//! Pick one caption for each instant without modifying imported or edited cues.
use super::{Edit, Phrase};
use std::collections::BTreeSet;

const FPS: f64 = 30.;
const TIME_EPSILON: f64 = 1e-8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Run {
    pub start: i64,
    pub end: i64,
    pub index: usize,
}

fn valid(p: &Phrase) -> bool {
    p.t0.is_finite() && p.t1.is_finite() && p.t0 < p.t1
}

impl Edit {
    // Both paths use the original start, even when trimming or cuts map
    // several cues to the same output frame. Later entries win exact ties.
    fn caption_priority(&self, a: usize, b: usize) -> std::cmp::Ordering {
        self.subs[a].t0.total_cmp(&self.subs[b].t0).then(a.cmp(&b))
    }

    pub(crate) fn sub_index_at(&self, source: f64) -> Option<usize> {
        (0..self.subs.len())
            .filter(|&i| {
                let p = &self.subs[i];
                valid(p) && p.t0 <= source && source < p.t1
            })
            .max_by(|&a, &b| self.caption_priority(a, b))
    }

    pub(super) fn output_caption_runs(&self) -> Vec<Run> {
        let total = self.span() - self.cut_total() + self.stop_total();
        let frames = (total * FPS).round().max(1.) as i64;
        let pauses = self.mapped_pauses();
        self.caption_runs(total, frames, &|t| self.mapped_with(t, &pauses))
    }

    /// Time on the composed layer clock, before the final playback speed.
    /// Use the same winning cue and animation age as the exported subtitle strip.
    pub(crate) fn caption_preview_layer_time(&self) -> Option<f64> {
        if self.subs.is_empty() {
            return None;
        }
        let total = self.span() - self.cut_total() + self.stop_total();
        let frames = (total * FPS).round().max(1.) as i64;
        let (cuts, pauses) = (self.cuts(), self.mapped_pauses());
        let runs = self.caption_runs(total, frames, &|t| self.mapped_with(t, &pauses));
        for run in runs {
            let cue = &self.subs[run.index];
            if self.sub_text(cue).trim().is_empty() {
                continue;
            }
            // Let the entrance / typing effect settle, including a possible
            // freeze at the start of the phrase. Single-frame cues render at rest.
            let len = run.end - run.start;
            for frame in [run.start + (len * 2 / 3).min(45), run.end - 1] {
                let t = frame as f64 / FPS;
                let source = super::studio::render::original_time(t, self.a, &cuts, &pauses);
                let state = self.sub_state(cue, Some((source - cue.t0).max(0.)));
                if len == 1 || (state.alpha > 0. && state.chars != 0) {
                    return Some(t);
                }
            }
        }
        None
    }

    /// Sweep only start/end events, including the end of a cue that covers
    /// another one. The active set retains every earlier cue until its own end.
    pub(super) fn caption_runs(&self, total: f64, frames: i64, late: &dyn Fn(f64) -> f64) -> Vec<Run> {
        let mut order: Vec<_> = (0..self.subs.len())
            .filter(|&i| {
                let p = &self.subs[i];
                valid(p) && p.t0 < self.b && p.t1 > self.a
            })
            .collect();
        order.sort_unstable_by(|&a, &b| self.caption_priority(a, b));

        let mut events = Vec::with_capacity(order.len() * 2);
        let frame = |time: f64| (((time - TIME_EPSILON) * FPS).ceil() as i64).clamp(0, frames);
        for (rank, &index) in order.iter().enumerate() {
            let p = &self.subs[index];
            let start = late((p.t0 - self.a).max(0.)).max(0.);
            let end = late((p.t1 - self.a).min(self.span())).min(total);
            if end - start <= TIME_EPSILON {
                continue; // wholly cut away
            }
            // Samples use [start, end). A positive cue entirely between two
            // samples gets its containing frame, including at the clip's end.
            let end = frame(end).max(1);
            let start = frame(start).min(end - 1);
            events.push((start, rank, true));
            events.push((end, rank, false));
        }
        events.sort_unstable();
        let mut active = BTreeSet::<usize>::new();
        let mut result = Vec::<Run>::new();
        let mut cursor = 0;
        for (at, rank, enter) in events {
            if at > cursor
                && let Some(&top) = active.last()
            {
                let index = order[top];
                match result.last_mut() {
                    Some(run) if run.end == cursor && run.index == index => run.end = at,
                    _ => result.push(Run { start: cursor, end: at, index }),
                }
            }
            if enter {
                active.insert(rank);
            } else {
                active.remove(&rank);
            }
            cursor = at;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Banner, Range, SUB_ANIMS};
    use std::path::Path;

    fn cue(t0: f64, t1: f64, text: &str) -> Phrase {
        Phrase { translation: None, speaker: 0, t0, t1, text: text.into() }
    }

    fn spans(edit: &Edit) -> Vec<(i64, i64, usize)> {
        let total = edit.span() - edit.cut_total() + edit.stop_total();
        edit.caption_runs(total, (total * FPS).round() as i64, &|t| edit.mapped_time(t))
            .into_iter()
            .map(|r| (r.start, r.end, r.index))
            .collect()
    }

    #[test]
    fn preview_uses_visible_caption_after_trim_cut_pause_and_overlap() {
        let mut edit = Edit {
            a: 10., b: 18., dur: 18.,
            subs: vec![
                cue(8., 10., "До начала"),
                cue(11.1, 11.9, "Вырезано"),
                cue(12., 13., "   "),
                cue(14., 16., "Первая"),
                cue(14., 14.5, "  "),
            ],
            ..Default::default()
        };
        edit.ranges.push(Range { t0: 1., t1: 2., cut: true, beep: 0., sound: Default::default() });
        edit.banners.push(Banner {
            path: String::new(), t: 3., d: 1.5, max: 2., pause: true,
            x: 0.5, y: 0.5, w: 0.4, aspect: 1., anim: String::new(), out: String::new(),
            vol: 0., sound: false, video: false, blur: false, chroma: None,
        });
        let t = edit.caption_preview_layer_time().unwrap();
        assert!((5.0..6.5).contains(&t), "{t}");
        edit.subs.remove(3);
        assert_eq!(edit.caption_preview_layer_time(), None);
    }

    #[test]
    fn caption_overlap_restores_the_underlying_cue_and_breaks_ties_stably() {
        let mut edit = Edit {
            a: 0.,
            b: 6.,
            dur: 6.,
            subs: vec![cue(0., 5., "A"), cue(2., 3., "B")],
            ..Default::default()
        };
        let original = edit.subs.clone();
        for (t, expected) in [(0., "A"), (2., "B"), (2.5, "B"), (3., "A"), (4., "A")] {
            assert_eq!(edit.sub_at(t).unwrap().text, expected);
        }
        assert!(edit.sub_at(5.).is_none());
        assert_eq!(spans(&edit), [(0, 60, 0), (60, 90, 1), (90, 150, 0)]);
        assert_eq!(edit.subs, original);

        // Unsorted during a drag, two equal starts, all starts before the trim.
        edit.subs = vec![cue(2., 3., "B"), cue(0., 5., "A"), cue(2., 2.5, "C")];
        edit.a = 2.2;
        assert_eq!(spans(&edit), [(0, 9, 2), (9, 24, 0), (24, 84, 1)]);
        assert_eq!(edit.sub_at(2.3).unwrap().text, "C");
        assert_eq!(edit.sub_at(2.5).unwrap().text, "B");
        assert_eq!(edit.sub_at(3.).unwrap().text, "A");
    }

    #[test]
    fn caption_short_and_fractional_cues_have_ink_and_keep_exact_source_times() {
        let mut edit = Edit {
            a: 10.,
            b: 11.,
            dur: 12.,
            subs: vec![cue(10.005, 10.025, "А Б"), cue(10.2, 10.249, "В"), cue(10.98, 11., "Г")],
            ..Default::default()
        };
        assert_eq!(spans(&edit), [(0, 1, 0), (6, 8, 1), (29, 30, 2)]);
        assert!(edit.sub_at(10.).is_none());
        assert_eq!(edit.sub_at(10.024).unwrap().text, "А Б");
        assert!(edit.sub_at(10.025).is_none());
        assert_eq!(edit.sub_word(&edit.subs[0], 0.015), 1);
        for &anim in SUB_ANIMS {
            edit.sub.anim = anim.into();
            for p in &edit.subs {
                let st = edit.sub_state(p, Some(0.));
                assert!(st.alpha > 0. && st.chars != 0, "{anim} {st:?}");
            }
        }
    }

    fn read_frames(path: &Path) -> Vec<String> {
        let data = std::fs::read_to_string(path).unwrap();
        let mut lines = data.lines();
        assert_eq!(lines.next(), Some("ffconcat version 1.0"));
        let mut frames = vec![];
        let mut elapsed = 0.;
        while let Some(file) = lines.next() {
            let name = file.strip_prefix("file '").unwrap().strip_suffix('\'').unwrap();
            assert_eq!(lines.next(), Some("option framerate 30"));
            let Some(duration) = lines.next() else { break };
            elapsed += duration.strip_prefix("duration ").unwrap().parse::<f64>().unwrap();
            frames.resize((elapsed * FPS).round() as usize, name.to_owned());
        }
        frames
    }

    #[test]
    fn caption_export_resumes_karaoke_across_trim_cut_pause_and_overlap() {
        let mut edit = Edit { a: 10., b: 16., dur: 16., ..Default::default() };
        edit.sub.anim = "Караоке".into();
        edit.subs = vec![
            cue(8., 15., "А Б В Г Д Е Ж"),
            cue(12., 13., "Вторая"),
            cue(11.2, 11.8, "Убрана с вырезкой"),
            cue(15.005, 15.025, "Короткая"),
            cue(15.4, 15.449, "Финал"),
        ];
        edit.ranges.push(Range { t0: 1., t1: 2., cut: true, beep: 0., sound: Default::default() });
        edit.banners.push(Banner {
            path: String::new(),
            t: 3.5,
            d: 0.5,
            max: 1.,
            pause: true,
            x: 0.5,
            y: 0.5,
            w: 0.4,
            aspect: 1.,
            anim: String::new(),
            out: String::new(),
            vol: 0.,
            sound: false,
            video: false,
            blur: false,
            chroma: None,
        });
        assert_eq!(spans(&edit), [(0, 30, 0), (30, 60, 1), (60, 135, 0), (135, 136, 3), (147, 149, 4)]);
        let dir = std::env::temp_dir().join(format!("fc_caption_clock_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let log = std::cell::RefCell::new(Vec::new());
        let list = edit
            .sub_frames(&dir, 240, 5.5, &|t| edit.mapped_time(t), &|done, total| {
                log.borrow_mut().push((done, total));
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(log.into_inner(), (0..=138).map(|i| (i, 138)).collect::<Vec<_>>());
        let files = read_frames(&list);
        assert_eq!(files.len(), 165);
        assert_eq!(files[136], "sub_empty.png");
        assert_eq!(files[149], "sub_empty.png");
        // Match actual PNGs to preview rendering at known source positions.
        for (frame, source) in [
            (15, 10.5),
            (45, 12.5),
            (63, 13.1),
            (78, 13.5),
            (87, 13.5),
            (117, 14.4),
            (135, 15.01),
            (148, 15.435),
        ] {
            let p = edit.sub_at(source).unwrap();
            let expected = edit.sub_image(p, 240, edit.sub_state(p, Some(source - p.t0)));
            let actual = image::open(dir.join(&files[frame])).unwrap().to_rgba8();
            assert!(actual.pixels().any(|pixel| pixel[3] > 0), "transparent frame {frame}");
            assert!(actual == expected, "differing pixels at frame {frame} for {p:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
