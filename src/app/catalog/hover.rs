//! One preview per window. The owner is the actual thumbnail, not its row index.
use super::*;
use crate::audio::{Audio, Pos};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

mod controls;

const DWELL: f64 = 0.24;
const SIZE: [usize; 2] = [288, 162];
const FPS: f64 = 16.;
const FRAMES: usize = 80;
const PANEL_HEADING: f32 = 32.;

fn offset(duration: f64) -> f64 {
    let spare = duration - FRAMES as f64 / FPS;
    if duration.is_finite() {
        (duration * 0.1).clamp(0., spare.clamp(0., 5.))
    } else {
        0.
    }
}

fn available(ui: &Ui) -> bool {
    // Filtering may leave the caret in the search box. It still owns typing,
    // but pointer preview should be available on the matching clips.
    ui.is_enabled()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.memory(|m| m.top_modal_layer().is_none())
        && ui.input(|i| {
            i.focused
                && i.viewport().minimized != Some(true)
                && i.viewport().occluded != Some(true)
                && !i.key_pressed(Key::Escape)
                && !i.any_touches()
                && i.smooth_scroll_delta == Vec2::ZERO
                && !i
                    .raw
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::MouseWheel { .. } | egui::Event::PointerGone))
        })
}

// The heading has its own space. Keep the volume rail level with the thumbnail
// so the pointer can reach it without crossing the adjacent rows.
fn panel_rect(anchor: Rect, bounds: Rect) -> Rect {
    let width = (bounds.right() - anchor.right())
        .min(SIZE[0] as f32)
        .min((bounds.height() - PANEL_HEADING) * 16. / 9.);
    if width < 120. {
        return Rect::NOTHING;
    }
    let height = (width * 9. / 16. + PANEL_HEADING).min(bounds.height());
    let y = (anchor.center().y + controls::BAR_INSET - height)
        .clamp(bounds.top(), bounds.bottom() - height);
    Rect::from_min_size(pos2(anchor.right(), y), vec2(width, height))
}

// The last four points of this hit region are transparent. Moving from
// Play to the slider must not dismiss the preview in the visual gap.
fn toolbar_panel_rect(anchor: Rect, bounds: Rect, row_left: f32) -> Rect {
    let room = anchor.top() - bounds.top() - PANEL_HEADING - w::GAP_XS;
    let width = bounds.width().min(SIZE[0] as f32).min(room * 16. / 9.);
    if width < 120. { return Rect::NOTHING; }
    // At small sizes, align the overlay with the start of the strip so
    // that a single letter of the title isn't left peeking out beside it.
    let centered = anchor.center().x - width / 2.;
    let start = if (centered - row_left).abs() <= w::CTL_H { row_left } else { centered };
    let left = start.clamp(bounds.left(), (bounds.right() - width).max(bounds.left()));
    let top = anchor.top() - PANEL_HEADING - w::GAP_XS - width * 9. / 16.;
    Rect::from_min_max(pos2(left, top), pos2(left + width, anchor.top()))
}

#[test]
fn watch_preview_bridges_the_gap_and_leaves_the_toolbar_uncovered() {
    let bounds = Rect::from_min_size(pos2(6., 6.), vec2(1088., 675.));
    for x in [9., 466., 980.] {
        let button = Rect::from_min_size(pos2(x, 585.), vec2(107., 32.));
        let panel = toolbar_panel_rect(button, bounds, 348.);
        assert!(bounds.contains_rect(panel));
        assert!(panel.contains(button.center_top()));
        assert_eq!(panel.bottom(), button.top());
        if x == 466. { assert_eq!(panel.left(), 348.); }
        let video = panel.height() - PANEL_HEADING - w::GAP_XS;
        assert!((video * 16. / 9. - panel.width()).abs() < 0.1);
    }
}

struct Decode {
    job: Option<task::Job<String>>,
    rx: Receiver<egui::ColorImage>,
}

impl Decode {
    fn start(ctx: &egui::Context, c: &Clip, at: f64) -> Self {
        // Same preference as the still cover, but never substitute an unrelated
        // full recording or a project's unedited source for the saved clip.
        let paths: Vec<_> = c
            .tracked_video()
            .into_iter()
            .chain(&c.files)
            .cloned()
            .collect();
        let (tx, rx) = crossbeam_channel::bounded(FRAMES);
        let repaint = ctx.clone();
        let job = task::Job::run(ctx, move |stop| {
            let Some(path) = paths
                .into_iter()
                .find(|f| !stop.load(Ordering::Relaxed) && Path::new(f).is_file())
            else {
                return Err(String::new());
            };
            let mut first = true;
            let ok = desktop::decode_sample(&path, at, stop, SIZE, FPS, FRAMES, |frame| {
                if stop.load(Ordering::Relaxed) || tx.send(frame).is_err() {
                    return false;
                }
                if std::mem::take(&mut first) {
                    repaint.request_repaint();
                }
                true
            });
            if ok { Ok(path) } else { Err(String::new()) }
        });
        Self { job: Some(job), rx }
    }
}

#[derive(Default)]
struct Sound {
    level: Arc<AtomicU32>,
    previous: f32,
    stream: Option<Audio>,
    phase: f64,
    requested: f64,
    unavailable: bool,
}

impl Sound {
    fn volume(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    fn set(&mut self, value: f32) {
        let volume = value.clamp(0., 1.);
        self.level.store(volume.to_bits(), Ordering::Relaxed);
        if volume > 0. {
            self.previous = volume;
        } else {
            self.stream = None;
        }
    }

    // Audio is opt-in. Freeze the current video frame during device startup,
    // then use the exact sample clock, including the output device latency.
    fn clock(&mut self, now: f64, file: &str, start: f64, length: f64, phase: f64) -> Option<f64> {
        if self.volume() == 0. {
            return None;
        }
        if self.stream.is_none() {
            self.phase = phase;
            self.requested = now;
            self.stream = Some(Audio::preview(
                file,
                start,
                length,
                phase,
                self.level.clone(),
            ));
        }
        let stream = self.stream.as_ref()?;
        if !stream.gate_open() {
            // A suspended window closed the stream. The file is still usable
            // and the user may explicitly unmute it again.
            self.set(0.);
            return None;
        }
        match stream.pos() {
            Pos::At(t) => Some((self.phase + t) % length),
            Pos::Waiting if now - self.requested < 2. => Some(self.phase),
            status => {
                self.set(0.);
                self.unavailable = matches!(status, Pos::NoDevice | Pos::NoTrack);
                None
            }
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        // Silence the callback before Audio drops its child process and stream.
        self.set(0.);
    }
}

pub(in crate::app) struct HoverPreview {
    sound: Sound,
    owner: Id,
    anchor: Rect,
    touched: bool,
    entered: f64,
    start: f64,
    decode: Option<Decode>,
    file: Option<String>,
    failed: bool,
    frames: Vec<egui::ColorImage>,
    origin: f64,
    index: Option<usize>,
    texture: Option<egui::TextureHandle>,
}

impl HoverPreview {
    fn new(owner: Id, anchor: Rect, now: f64, duration: f64) -> Self {
        Self {
            owner,
            anchor,
            touched: true,
            entered: now,
            start: offset(duration),
            decode: None,
            file: None,
            failed: false,
            frames: vec![],
            origin: now,
            index: None,
            texture: None,
            sound: Sound::default(),
        }
    }

    fn frame(&mut self, ctx: &egui::Context, c: &Clip, now: f64) -> Option<egui::TextureHandle> {
        self.touched = true;
        if self.failed {
            return None;
        }
        let delay = self.entered + DWELL - now;
        if delay > 0. {
            ctx.request_repaint_after(Duration::from_secs_f64(delay));
            return None;
        }
        if self.file.is_none() && self.decode.is_none() {
            self.decode = Some(Decode::start(ctx, c, self.start));
        }
        if let Some(decode) = &mut self.decode {
            let result = task::Job::take(&mut decode.job);
            if self.frames.is_empty() {
                self.origin = now;
            }
            self.frames.extend(decode.rx.try_iter());
            if let Some(done) = result {
                self.decode = None;
                self.file = done.ok();
                if self.file.is_none() || self.frames.is_empty() {
                    self.failed = true;
                    self.sound.set(0.);
                    self.texture = None;
                    self.frames.clear();
                    return None;
                }
            }
        }
        if self.frames.is_empty() {
            return None;
        }
        let length = self.frames.len() as f64 / FPS;
        let mut elapsed = (now - self.origin).max(0.);
        if let Some(path) = &self.file {
            elapsed %= length;
            if let Some(played) = self.sound.clock(now, path, self.start, length, elapsed) {
                elapsed = played;
                self.origin = now - elapsed;
            }
        }
        let index = ((elapsed * FPS) as usize).min(self.frames.len() - 1);
        if self.index != Some(index) {
            // Only one GPU texture, even if a long clip loops many times.
            let image = self.frames[index].clone();
            if let Some(texture) = &mut self.texture {
                texture.set(image, egui::TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("library-hover", image, egui::TextureOptions::LINEAR));
            }
            self.index = Some(index);
        }
        // The audio clock can pause very close to a frame boundary while the
        // device starts. Do not spin on a sub-millisecond repaint interval.
        let next = (1. - (elapsed * FPS).fract()) / FPS;
        ctx.request_repaint_after(Duration::from_secs_f64(next.max(0.012)));
        self.texture.clone()
    }
}

impl App {
    #[cfg(debug_assertions)]
    pub(crate) fn test_clip_hover_state(&self) -> String {
        let Some(p) = &self.clip_hover else {
            return "hover=off".into();
        };
        format!(
            "hover=on frames={} index={:?} volume={:.0} audio={:?} unavailable={} failed={}",
            p.frames.len(),
            p.index,
            p.sound.volume() * 100.,
            p.sound.stream.as_ref().map(Audio::pos),
            p.sound.unavailable,
            p.failed
        )
    }

    pub(in crate::app) fn finish_clip_hover(&mut self, ui: &Ui) {
        let seen = self
            .clip_hover
            .as_mut()
            .is_some_and(|p| std::mem::take(&mut p.touched));
        if !seen || self.library_dialog_pending() || !available(ui) {
            self.clip_hover = None;
        }
    }

    pub(super) fn hover_frame(
        &mut self,
        ui: &Ui,
        c: &Clip,
        id: Id,
        media: Rect,
        panel: Rect,
    ) -> Option<egui::TextureHandle> {
        #[cfg(debug_assertions)]
        crate::selftest::hover::thumbnail(ui.ctx(), &c.id, media, panel.is_positive());
        let on_panel = panel.is_positive()
            && self.clip_hover.as_ref().is_some_and(|p| {
                p.texture.is_some()
                    && p.anchor == media
                    && ui.input(|i| i.pointer.hover_pos().is_some_and(|pos| panel.contains(pos)))
            });
        if !(on_panel || ui.rect_contains_pointer(media))
            || c.files.is_empty()
            || !ui.is_rect_visible(media)
            || !available(ui)
            || self.library_dialog_pending()
        {
            return None;
        }
        let owner = id.with((&c.id, &c.files, &c.src, c.video_revision()));
        let now = ui.input(|i| i.time);
        if self
            .clip_hover
            .as_ref()
            .is_none_or(|p| p.owner != owner || p.anchor != media)
        {
            if on_panel
                || ui.input(|i| i.pointer.any_down() || i.modifiers.command || i.modifiers.shift)
            {
                return None;
            }
            self.clip_hover = Some(HoverPreview::new(owner, media, now, c.duration));
        }
        self.clip_hover.as_mut()?.frame(ui.ctx(), c, now)
    }

    pub(super) fn thumbnail_panel(&mut self, ui: &Ui, c: &Clip, id: Id, media: Rect) -> bool {
        let panel = panel_rect(media, ui.ctx().content_rect().shrink(6.));
        self.show_preview_panel(ui, c, id, media, panel, 0.)
    }

    pub(super) fn watch_preview(&mut self, ui: &Ui, c: &Clip, id: Id, button: Rect) -> bool {
        let panel = toolbar_panel_rect(button, ui.ctx().content_rect().shrink(6.), ui.max_rect().left());
        self.show_preview_panel(ui, c, id, button, panel, w::GAP_XS)
    }

    fn show_preview_panel(&mut self, ui: &Ui, c: &Clip, id: Id, media: Rect, panel: Rect, gap: f32) -> bool {
        if !panel.is_positive() {
            return false;
        }
        let Some(texture) = self.hover_frame(ui, c, id, media, panel) else {
            return false;
        };
        let draft = self.editor.has_draft(&c.id);
        let Some(preview) = self.clip_hover.as_mut() else {
            return false;
        };
        egui::Area::new(id.with("hover-player"))
            .order(egui::Order::Foreground)
            .movable(false)
            .sense(Sense::hover())
            .constrain(false)
            .fixed_pos(panel.min)
            .default_size(panel.size())
            .show(ui.ctx(), |ui| {
                let (hit, _) = ui.allocate_exact_size(panel.size(), Sense::hover());
                let r = hit.with_max_y(hit.bottom() - gap);
                let video = r.with_min_y(r.top() + PANEL_HEADING);
                let heading = r.with_max_y(video.top());
                ui.painter()
                    .rect_filled(r, 8, Color32::from_rgb(26, 26, 31));
                let title = c.library_title();
                let title = if title.trim().is_empty() {
                    crate::t("Без названия")
                } else {
                    title.trim()
                };
                let draft_title = draft.then(|| super::draft_preview_title(c, title));
                let title = draft_title.as_deref().unwrap_or(title);
                let font = w::fb(14.);
                let shown =
                    cards::clip_title(ui.painter(), title, font.clone(), heading.width() - 20.);
                if shown != title {
                    ui.interact(heading, id.with("heading"), Sense::hover())
                        .on_hover_text(title);
                }
                ui.painter().text(
                    heading.left_center() + vec2(10., 0.),
                    Align2::LEFT_CENTER,
                    shown,
                    font,
                    Color32::WHITE,
                );
                egui::Image::new((texture.id(), video.size()))
                    .corner_radius(CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 8,
                        se: 8,
                    })
                    .paint_at(ui, video);
                ui.painter().rect_stroke(
                    r,
                    8,
                    Stroke::new(1., Color32::from_white_alpha(120)),
                    StrokeKind::Inside,
                );
                preview.controls(ui, video, 0., 0.);
            });
        true
    }
}

#[cfg(test)]
mod tests;
