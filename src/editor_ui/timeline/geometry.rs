//! Source time can diverge from output time when a banner pauses the clip.
//! Compute coordinates once per pass so drags and painting agree at both edges.
use super::*;

pub(super) struct Axis {
    pub left: f32,
    pub right: f32,
    pub pixels: f64,
    pub visible: f64,
    pub from: f64,
    pub duration: f64,
    pub source_length: f64,
    pub trim_start: f64,
    pub trim_end: f64,
    pub pauses: Vec<(f64, f64)>,
}

impl Axis {
    pub fn output_x(&self, t: f64) -> f32 {
        self.left + (self.pixels * (t - self.from) / self.visible) as f32
    }
    pub fn x(&self, t: f64) -> f32 {
        self.output_x(inserted_time(t, self.trim_start, &self.pauses))
    }
    pub fn output_time(&self, px: f32) -> f64 {
        (self.from + (px - self.left) as f64 / self.pixels * self.visible).clamp(0., self.duration)
    }
    pub fn time(&self, px: f32) -> f64 {
        source_time(self.output_time(px), self.trim_start, &self.pauses).clamp(0., self.source_length)
    }
    pub fn seconds_per_px(&self) -> f64 {
        self.visible / self.pixels
    }

    // Keep a usable handle even on a short bar flush with the right edge.
    fn bar(&self, a: f32, b: f32) -> (f32, f32) {
        let (l, rr) = (self.left, self.right);
        if a >= l && b <= rr && a <= rr && b >= l && b - a < 6.0 {
            let left = a.min(rr - 6.0).max(l);
            (left, (left + 6.0).min(rr))
        } else {
            (a, b)
        }
    }
    pub fn span(&self, rg: &edit::Range) -> Option<(f32, f32)> {
        let start = (self.trim_start + rg.t0).clamp(self.trim_start, self.trim_end);
        let end = (self.trim_start + rg.t1).clamp(self.trim_start, self.trim_end);
        (end - start > 0.01).then(|| self.bar(self.x(start), self.x(end)))
    }
    pub fn near_trim(&self, px: f32) -> bool {
        (px - self.x(self.trim_start))
            .abs()
            .min((px - self.x(self.trim_end)).abs())
            <= 10.
    }
}

type Span = (f32, f32);
pub(super) struct Bars {
    pub audio: Vec<Span>,
    pub texts: Vec<Span>,
    chat_groups: Vec<bool>,
    pub blurs: Vec<Span>,
    pub subtitles: Vec<Span>,
    pub banners: Vec<Span>,
    pub ranges: Vec<Span>,
    pub selected_text: Option<usize>,
    pub selected_banner: Option<usize>,
    pub selected_audio: Option<usize>,
    pub selected_blur: Option<usize>,
    pub selected_sub: Option<usize>,
    pub selected_range: Option<usize>,
}

impl Bars {
    pub(super) fn is_chat(&self, kind: Lane, i: usize) -> bool {
        kind == Lane::Text && self.chat_groups.get(i).copied().unwrap_or(false)
    }
}

impl EditorUi {
    pub(super) fn timeline_bars(&self, axis: &Axis) -> Bars {
        let (l, dur, source_length) = (axis.left, axis.duration, axis.source_length);
        let x = |t| axis.x(t);
        let bar = |a, b| axis.bar(a, b);
        let output_x = |t| axis.output_x(t);
        let (ca, cb) = (self.e.a, self.e.b);
        let audio: Vec<_> = self
            .e
            .music
            .iter()
            .map(|m| bar(x((ca + m.at).min(cb)), x((ca + m.at + m.plays()).min(cb))))
            .collect();
        let overlay_bar = |at, length| {
            let (a, b) = Timing { at, length }.bounds((cb - ca).max(0.));
            if b <= a {
                (l - 40., l - 40.)
            } else {
                bar(x(ca + a), x(ca + b))
            }
        };
        let texts: Vec<_> = self.e.texts.iter().map(|t| overlay_bar(t.at, t.length)).collect();
        let blurs: Vec<_> = self.e.blurs.iter().map(|b| overlay_bar(b.at, b.length)).collect();
        let subtitles: Vec<_> = self
            .e
            .subs
            .iter()
            .map(|ph| bar(x(ph.t0.min(source_length)), x(ph.t1.min(source_length))))
            .collect();
        let banners: Vec<_> = self
            .e
            .banners
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let at = (ca + b.t).min(cb) + self.e.shift(i);
                bar(output_x(at), output_x((at + b.d).min(dur)))
            })
            .collect();
        let solo = !self.track_selection.many;
        let selected_text = if let Some(Layer::Text(i)) = self.e.layer.filter(|_| solo) {
            Some(i)
        } else {
            None
        };
        let selected_banner = if let Some(Layer::Banner(i)) = self.e.layer.filter(|_| solo) {
            Some(i)
        } else {
            None
        };
        let selected_audio = (solo && self.time_sel == Some(TimeSel::Music)).then_some(0);
        let selected_blur = if let Some(Layer::Blur(i)) = self.e.layer.filter(|_| solo) {
            Some(i)
        } else {
            None
        };
        let selected_sub = self.sub_sel.filter(|_| solo);
        let range_bounds: Vec<_> = self
            .e
            .ranges
            .iter()
            .map(|rg| axis.span(rg).unwrap_or((f32::INFINITY, f32::INFINITY)))
            .collect();
        let selected_range = match self.time_sel {
            Some(TimeSel::Range(i)) if !self.track_selection.many => Some(i),
            _ => None,
        };

        Bars {
            audio,
            texts,
            chat_groups: self.e.texts.iter().map(|t| t.chat.is_some()).collect(),
            blurs,
            subtitles,
            banners,
            ranges: range_bounds,
            selected_text,
            selected_banner,
            selected_audio,
            selected_blur,
            selected_sub,
            selected_range,
        }
    }
}
impl Frame {
    pub fn row_rect(&self, kind: Lane, index: Option<usize>) -> Rect {
        self.rows
            .iter()
            .find(|row| row.kind == kind && row.index == index)
            .map(|row| row.rect)
            .unwrap_or(Rect::NOTHING)
    }
    pub fn over_body(&self, at: Pos2) -> bool {
        !self.sticky || self.body_clip.contains(at)
    }
    pub fn contains(&self, at: Pos2) -> bool {
        if self.sticky {
            self.header.intersect(self.ruler_painter.clip_rect()).contains(at) || self.body_clip.contains(at)
        } else {
            self.bounds.contains(at)
        }
    }
    pub fn on_head(&self, at: Pos2) -> bool {
        (at.x - self.head_x).abs() <= 7.
            && (self.header.top() + 11.0..=self.header.top() + 22.0).contains(&at.y)
    }
    pub fn range_hit(&self, px: f32, py: f32) -> Option<(usize, u8)> {
        if (self.sticky && py > self.header.bottom())
            || py < self.track.top()
            || py > self.track.bottom() + 2.
            || self.on_head(pos2(px, py))
            || (self.axis.near_trim(px) && py < self.track.top() + 8.)
        {
            return None;
        }
        lane_hit(
            &self.bars.ranges,
            self.bars.selected_range,
            px,
            self.axis.left,
            self.axis.right,
        )
    }
    pub fn remove_center(&self, x0: f32, x1: f32) -> Pos2 {
        pos2((x0 + x1) / 2., self.track.top() - 12.)
    }
    pub fn hovered_range(&self) -> Option<usize> {
        let h = self.response.hover_pos()?;
        if self.sticky && !self.header.contains(h) {
            return None;
        }
        if h.y >= self.track.top() {
            return self.range_hit(h.x, h.y).map(|(i, _)| i);
        }
        self.bars.ranges.iter().rposition(|&(x0, x1)| {
            let zone = Rect::from_min_max(
                pos2(x0 - 4., self.track.top() - 22.),
                pos2(x1 + 4., self.track.bottom() + 2.),
            );
            zone.contains(h) && (h.y >= self.track.top() - 2. || (h.x - (x0 + x1) / 2.).abs() <= 12.)
        })
    }

    /// The visible blur row for a grouped mask must win hit tests too.
    pub fn lane(&self, pos: Pos2) -> Option<(Lane, usize, u8)> {
        if !self.over_body(pos) {
            return None;
        }
        let (l, rr) = (self.axis.left, self.axis.right);
        let b = &self.bars;
        let active = |r: &tracks::Row| r.kind == Lane::Blur && r.index == b.selected_blur;
        for row in self
            .rows
            .iter()
            .filter(|row| active(row))
            .chain(self.rows.iter().filter(|row| !active(row)))
        {
            if !row.rect.expand2(vec2(8., 2.)).contains(pos) {
                continue;
            }
            let (items, sel) = match row.kind {
                Lane::Banner => (&b.banners, b.selected_banner),
                Lane::Text => (&b.texts, b.selected_text),
                Lane::Blur => (&b.blurs, b.selected_blur),
                Lane::Music => (&b.audio, b.selected_audio),
                Lane::Sub => {
                    if let Some((i, mode)) =
                        self.captions
                            .hit(&b.subtitles, b.selected_sub, pos, row.rect, l, rr)
                    {
                        return Some((row.kind, i, mode));
                    }
                    continue;
                }
            };
            if let Some(i) = row.index
                && let Some(item) = items.get(i)
                && let Some((_, mode)) = lane_hit(
                    std::slice::from_ref(item),
                    (sel == Some(i)).then_some(0),
                    pos.x,
                    l,
                    rr,
                )
            {
                // A chat's boundaries come from its messages, not resize grips.
                let mode = if b.is_chat(row.kind, i) { 0 } else { mode };
                return Some((row.kind, i, mode));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn axis() -> Axis {
        Axis {
            left: 20.,
            right: 620.,
            pixels: 600.,
            from: 2.,
            visible: 12.,
            duration: 16.,
            source_length: 14.,
            trim_start: 1.,
            trim_end: 12.,
            pauses: vec![(4., 2.)],
        }
    }
    #[test]
    fn short_items_keep_a_grab_area_inside_the_visible_right_edge() {
        let a = axis();
        assert_eq!(a.bar(619., 620.), (614., 620.));
        assert_eq!(a.bar(99., 100.), (99., 105.));
        assert_eq!(a.bar(7., 10.), (7., 10.));
    }
    #[test]
    fn zoomed_coordinates_round_trip_on_both_sides_of_a_pause() {
        let a = axis();
        for t in [2., 3., 5.5, 9., 12.] {
            assert!((a.time(a.x(t)) - t).abs() < 0.00001);
        }
        assert_eq!(a.output_time(a.left), 2.);
        assert_eq!(a.output_time(a.right), 14.);
        assert_eq!(a.seconds_per_px(), 0.02);
        assert!(a.near_trim(a.x(a.trim_end) - 8.));
    }
}
