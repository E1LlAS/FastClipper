//! The ruler and the scrolling body share one coordinate system and hit map.
use super::*;
mod geometry;
mod input;
mod paint;
use geometry::{Axis, Bars};

struct Frame {
    axis: Axis,
    bars: Bars,
    rows: Vec<tracks::Row>,
    captions: caption_rows::Layout,
    body: Rect,
    body_clip: Rect,
    header: Rect,
    bounds: Rect,
    track: Rect,
    ruler: f32,
    ruler_rect: Rect,
    ruler_focused: bool,
    sticky: bool,
    ruler_painter: egui::Painter,
    track_painter: egui::Painter,
    body_response: egui::Response,
    ruler_response: egui::Response,
    response: egui::Response,
    head_x: f32,
    hot_range: Option<usize>,
    hot: Option<(Lane, usize, u8)>,
}

impl EditorUi {
    pub(super) fn timeline_with_ruler(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        width: f32,
        mut pinned: Option<tracks::PinnedRuler<'_>>,
    ) {
        // Classic remains a single surface. The timeline-first layout paints the ruler
        // and trim lane outside the vertical scroller but uses the same horizontal transform.
        let skipped = if pinned.is_some() {
            tracks::RULER_HEIGHT
        } else {
            0.0
        };
        let (body, body_response) =
            ui.allocate_exact_size(vec2(width, self.line_h() - skipped), Sense::click_and_drag());
        let bounds = Rect::from_min_max(body.min - vec2(0., skipped), body.max);
        let header = pinned.as_ref().map_or(bounds, |head| head.response.rect);
        let ruler_response = pinned
            .as_ref()
            .map_or_else(|| body_response.clone(), |head| head.response.clone());
        let response = if pinned.is_some() {
            ruler_response.union(body_response.clone())
        } else {
            body_response.clone()
        };
        let track_painter = ui.painter_at(body);
        let ruler_painter = pinned
            .as_ref()
            .map_or_else(|| track_painter.clone(), |head| head.ui.painter_at(header));
        let pinned = pinned.as_mut().map(|head| &mut *head.ui);
        let sticky = pinned.is_some();
        let body_clip = body.intersect(ui.clip_rect());
        self.register_timeline(body_clip);
        if sticky {
            self.register_timeline(header.intersect(ruler_painter.clip_rect()));
        }
        self.lane_hint = None;
        let duration = self.timeline_length();
        let source_length = self.e.dur.max(0.01);
        let trim_start = self.e.a;
        let pauses = self.e.pauses();
        let (left, right) = (bounds.left() + 8.0, bounds.right() - 8.0);
        let pixels = (right - left).max(1.0) as f64;
        self.timeline_wheel(ui, &response, left, pixels, duration);
        let ruler_rect = Rect::from_min_max(header.min, pos2(bounds.right(), header.top() + 21.0));
        let ruler_focused = self.timeline_ruler_keys(
            pinned.as_deref().unwrap_or(&*ui),
            &ruler_response,
            ruler_rect,
            duration,
        );
        // Пока тянут паузу, не меняем под мышью масштаб и видимый участок.
        let visible = if let Some(LineDrag::Banner(_, _, _, _, scale)) = self.line_drag {
            pixels * scale
        } else {
            let visible = duration / self.timeline_zoom;
            self.timeline_start = self.timeline_start.clamp(0.0, (duration - visible).max(0.0));
            visible
        };
        let from = self.timeline_start;
        let ruler = header.top() + 12.0;
        let track = Rect::from_min_max(pos2(left, header.top() + 20.0), pos2(right, header.top() + 40.0));
        let rows = self.video_rows(bounds);

        let axis = Axis {
            left,
            right,
            pixels,
            visible,
            from,
            duration,
            source_length,
            trim_start,
            trim_end: self.e.b,
            pauses,
        };
        let mut frame = Frame {
            head_x: axis.output_x(self.timeline_position()),
            bars: self.timeline_bars(&axis),
            axis,
            rows,
            captions: self.caption_layout(),
            body,
            body_clip,
            header,
            bounds,
            track,
            ruler,
            ruler_rect,
            ruler_focused,
            sticky,
            ruler_painter,
            track_painter,
            body_response,
            ruler_response,
            response,
            hot_range: None,
            hot: None,
        };
        frame.hot_range = frame.hovered_range();
        frame.hot = frame.response.hover_pos().and_then(|pos| frame.lane(pos));
        let pinned = pinned.as_deref();
        let marker_jump = self.draw_ruler(ui, p, &frame, pinned);
        self.draw_ranges(ui, p, &frame, pinned);
        self.timeline_hints(ui, &frame);
        self.draw_lanes(p, &frame);
        self.timeline_tools.clicked_item = false;
        let pointer = Pointer::read(ui, &frame.response);
        let begin_drag = self.focus_timeline(ui, p, &frame, pinned, pointer);
        if begin_drag && !self.begin_timeline_drag(ui, &frame, pointer) {
            return;
        }
        let released = self.move_timeline_drag(ui, &frame, pointer);
        self.draw_playhead(ui, p, &frame);
        if released && self.line_drag.is_some() {
            self.timeline_tools.clicked_item = frame.response.clicked_by(egui::PointerButton::Primary)
                && matches!(self.line_drag, Some(LineDrag::Range(..) | LineDrag::Music(..)));
            self.finish_timeline_drag(ui);
        }
        if let Some(time) = marker_jump {
            self.scrub = None;
            self.seek_preview(time);
        }
        self.source_context(
            ui,
            p,
            &frame.ruler_response,
            frame.ruler_rect.union(frame.track),
            |px| frame.axis.time(px),
        );
    }
}

#[derive(Clone, Copy)]
struct Pointer {
    down: bool,
    pressed: bool,
    pointer: Option<Pos2>,
    origin: Option<Pos2>,
    begin: bool,
}
impl Pointer {
    fn read(ui: &Ui, response: &egui::Response) -> Self {
        let primary = egui::PointerButton::Primary;
        let (down, pressed, pointer, origin) = ui.input(|i| {
            (
                i.pointer.primary_down(),
                i.pointer.button_pressed(primary),
                i.pointer.interact_pos(),
                i.pointer.press_origin(),
            )
        });
        let begin = (pressed && response.is_pointer_button_down_on())
            || response.drag_started_by(primary)
            || response.clicked_by(primary);

        Self {
            down,
            pressed,
            pointer,
            origin,
            begin,
        }
    }
}
