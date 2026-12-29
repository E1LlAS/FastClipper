//! All share arrows open one preview. Platform and account selection stay
//! in that dialog, separate from preparing a local MP4.
use super::*;

const SHARE: &str = "Поделиться клипом";
const SHARE_DRAFT: &str = "Поделиться клипом. FastClipper подготовит MP4 в фоне.";
const CARD_SIDE: f32 = 30.;
const ROW_SIDE: f32 = 28.;

impl EditorUi {
    pub(crate) fn library_share_button(
        &mut self,
        ui: &Ui,
        p: &Pal,
        c: &Clip,
        li: usize,
        base: Rect,
        card: bool,
    ) -> (f32, bool) {
        let draft = self.has_draft(&c.id);
        if !draft && !c.edited() {
            return (0., false);
        }
        // The non-glass thumbnail may already have a chat tag at top right.
        // Leave its full width and a gap. On glass that tag lives below the image.
        let tag = if card
            && !p.glass
            && c.rest.get("viewer_mark").and_then(|v| v.as_bool()) == Some(true)
        {
            ui.painter()
                .layout_no_wrap(crate::t("Метка чата").into(), w::fb(12.), Color32::WHITE)
                .size()
                .x
                + 18.
        } else {
            0.
        };
        let (r, reserve) = placement(base, card, tag);
        let id = ui.scope_id().with(("share-clip", li, card, &c.id));
        let label = crate::t(SHARE);
        let resp = ui.interact(r, id, Sense::click());
        if card {
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), label)
            });
            let hover = resp.has_focus() || resp.hovered();
            let paint = ui.painter_at(r);
            paint.rect_filled(
                r,
                7,
                Color32::from_black_alpha(if hover { 232 } else { 182 }),
            );
            if resp.has_focus() {
                paint.rect_stroke(r, 7, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
            }
        } else {
            w::paint_named_button_frame(ui, p, r, &resp, label, Kind::Soft, true);
        }
        let center = if card {
            r.center()
        } else {
            w::painted_rect(ui, p, &resp, r).center()
        };
        let ink = if card { Color32::WHITE } else { p.text };
        let resp = share_arrow(ui, resp, center, ink, draft);
        if resp.clicked() {
            self.request_share(Some(c));
        }
        (reserve, resp.clicked() || resp.is_pointer_button_down_on())
    }

    pub(in crate::editor_ui) fn editor_share_button(&mut self, ui: &mut Ui, p: &Pal) {
        let draft = !self.share_ready();
        let label = crate::t(SHARE);
        let (r, resp) = ui.allocate_exact_size(Vec2::splat(w::CTL_H), Sense::click());
        w::paint_named_button_frame(ui, p, r, &resp, label, Kind::Soft, true);
        let center = w::painted_rect(ui, p, &resp, r).center();
        if share_arrow(ui, resp, center, p.text, draft).clicked() {
            self.request_share(None);
        }
    }
}

fn placement(base: Rect, card: bool, tag: f32) -> (Rect, f32) {
    if card {
        let right = base.right() - 11. - tag;
        let r = Rect::from_min_size(
            pos2(right - CARD_SIDE, base.top() + 11.),
            Vec2::splat(CARD_SIDE),
        );
        (r, 0.)
    } else {
        let center = base.right_center() - vec2(ROW_SIDE / 2., 0.);
        (
            Rect::from_center_size(center, Vec2::splat(ROW_SIDE)),
            ROW_SIDE + 4.,
        )
    }
}

fn share_arrow(
    ui: &Ui,
    resp: egui::Response,
    center: Pos2,
    ink: Color32,
    draft: bool,
) -> egui::Response {
    let hover = resp.enabled() && (resp.hovered() || resp.has_focus());
    let t = w::symbol_phase(ui, resp.id.with("lift-arrow"), hover);
    // Keep the tray fixed and lift only the arrow. No change to layout or hit targets.
    let lift = 1.5 * t + 3.2 * t * (1. - t) - w::press_depth(ui, &resp);
    share_mark(ui, center, ink, lift);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(crate::t(if draft { SHARE_DRAFT } else { SHARE }))
}

fn share_mark(ui: &Ui, center: Pos2, ink: Color32, lift: f32) {
    let line = Stroke::new(1.55, ink);
    let tip = center - vec2(0., 7. + lift);
    let painter = ui.painter();
    painter.add(egui::Shape::line(
        vec![tip + vec2(-3.2, 3.2), tip, tip + vec2(3.2, 3.2)],
        line,
    ));
    painter.line_segment([tip, center + vec2(0., 2. - lift * 0.35)], line);
    let tray = [
        (-3., -1.5),
        (-5.35, -1.5),
        (-6.25, -1.1),
        (-6.6, -0.15),
        (-6.6, 5.2),
        (-6.15, 6.35),
        (-5., 6.8),
        (5., 6.8),
        (6.15, 6.35),
        (6.6, 5.2),
        (6.6, -0.15),
        (6.25, -1.1),
        (5.35, -1.5),
        (3., -1.5),
    ];
    painter.add(egui::Shape::line(
        tray.into_iter().map(|(x, y)| center + vec2(x, y)).collect(),
        line,
    ));
}

pub(super) const YOUTUBE_RED: Color32 = Color32::from_rgb(255, 0, 51);
pub(super) const TIKTOK_CYAN: Color32 = Color32::from_rgb(37, 244, 238);
pub(super) const TIKTOK_PINK: Color32 = Color32::from_rgb(254, 44, 85);

fn youtube(ui: &Ui, center: Pos2, size: f32, fill: Color32, play: Color32) {
    let s = size / 20.;
    let pt = |x, y| center + vec2(x, y) * s;
    let paint = ui.painter();
    let rect = Rect::from_center_size(center, vec2(20., 14.) * s);
    paint.rect_filled(rect, 4. * s, fill);
    paint.add(egui::Shape::convex_polygon(
        vec![pt(-2., -3.5), pt(4., 0.), pt(-2., 3.5)],
        play,
        Stroke::NONE,
    ));
}

fn tiktok(ui: &Ui, center: Pos2, size: f32, separation: f32) {
    let s = size / 20.;
    let d = vec2(1.25, 1.) * (s * separation);
    // Keep the black cut-outs in the note open even at menu size.
    for (offset, ink) in [
        (-d, TIKTOK_CYAN),
        (d, TIKTOK_PINK),
        (Vec2::ZERO, Color32::WHITE),
    ] {
        let pt = |x, y| center + offset + vec2(x, y) * s;
        let paint = ui.painter();
        let stroke = Stroke::new(3.45 * s, ink);
        paint.add(egui::Shape::line(
            vec![
                pt(8., -2.),
                pt(6., -2.35),
                pt(4.15, -3.2),
                pt(2.7, -4.65),
                pt(1.8, -6.5),
                pt(1.55, -8.65),
            ],
            stroke,
        ));
        let mut note = vec![pt(1.55, -8.65), pt(1.55, 3.1)];
        for i in 1..=16 {
            let a = i as f32 * std::f32::consts::FRAC_PI_2 * 2.98 / 16.;
            note.push(pt(-2.45 + 4. * a.cos(), 3.1 + 4. * a.sin()));
        }
        paint.add(egui::Shape::line(note, stroke));
    }
}

/// Self-contained marks stay readable on white, black and glass.
pub(super) fn section_mark(ui: &Ui, site: Platform, center: Pos2, size: f32) {
    match site {
        Platform::YouTube => youtube(ui, center, size, Color32::WHITE, YOUTUBE_RED),
        Platform::TikTok => tiktok(ui, center, size * 0.83, 1.),
    }
}

pub(super) fn brand_mark(ui: &Ui, site: Platform, center: Pos2, size: f32) {
    match site {
        Platform::YouTube => youtube(ui, center, size, YOUTUBE_RED, Color32::WHITE),
        Platform::TikTok => {
            let rect = Rect::from_center_size(center, Vec2::splat(size));
            ui.painter().rect_filled(rect, size * 0.26, Color32::BLACK);
            tiktok(ui, center, size * 0.74, 1.);
        }
    }
}

fn button_color(site: Platform, hover: f32, press: f32) -> Color32 {
    // Keep white title contrast above 4.5:1 across the whole transition.
    let (base, over, down) = match site {
        Platform::YouTube => (
            Color32::from_rgb(227, 0, 37),
            Color32::from_rgb(235, 0, 43),
            Color32::from_rgb(197, 0, 32),
        ),
        Platform::TikTok => (
            Color32::from_gray(6),
            Color32::from_gray(27),
            Color32::BLACK,
        ),
    };
    w::lerp(w::lerp(base, over, hover), down, press)
}

/// One clear action per destination. Clip the caption when the containing
/// panel is narrow, while keeping the full label for accessibility and hover.
pub(super) fn brand_button(
    ui: &mut Ui,
    site: Platform,
    label: &str,
    enabled: bool,
) -> egui::Response {
    ui.add_enabled(enabled, |ui: &mut Ui| {
        let budget = (ui.available_width() - 60.).max(1.);
        let mut job = egui::text::LayoutJob::simple_singleline(
            label.into(),
            w::fb(w::T_TEXT),
            Color32::WHITE,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(budget);
        let text = ui.painter().layout_job(job);
        let width = (text.size().x.ceil() + 60.).min(ui.available_width().max(36.));
        // Avoid extending the clickable area across a justified row. A press
        // started for one destination also cannot finish on a different one.
        let (r, slot) = ui.allocate_exact_size(vec2(width, w::CTL_H + 4.), Sense::hover());
        let resp = ui.interact(r, slot.id.with((site.index(), label)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), label));
        let active = resp.enabled() && (resp.hovered() || resp.has_focus());
        let t = w::symbol_phase(ui, resp.id.with("publish-brand"), active);
        let press = w::press_depth(ui, &resp);
        let hover = w::glide(ui, resp.id.with("publish-hover"), f32::from(active), 0.13);
        let fill = button_color(site, hover, press);
        let paint = ui.painter_at(r);
        let radius = r.height() * 0.5;
        let face = if site == Platform::TikTok {
            let split = 2. + t * (1. - t) * 3.;
            let core = r.shrink2(vec2(split, 0.));
            paint
                .with_clip_rect(r.with_max_x(r.left() + radius))
                .rect_filled(core.translate(vec2(-split, 0.)), radius, TIKTOK_CYAN);
            paint
                .with_clip_rect(r.with_min_x(r.right() - radius))
                .rect_filled(core.translate(vec2(split, 0.)), radius, TIKTOK_PINK);
            core
        } else {
            r
        };
        paint.rect_filled(face, radius, fill);
        if resp.has_focus() && !resp.hovered() {
            paint.rect_stroke(
                face.shrink(2.5),
                radius,
                Stroke::new(1.5, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        let compact = r.width() < 76.;
        let center = r.center() + vec2(0., 0.7 * press);
        let icon = if compact {
            center
        } else {
            center - vec2(text.size().x * 0.5 + 4., 0.)
        };
        match site {
            Platform::YouTube => youtube(ui, icon, 20., Color32::WHITE, fill),
            Platform::TikTok => tiktok(ui, icon, 18., 1. + t * (1. - t) * 1.6),
        }
        let clipped = compact || text.elided;
        if !compact {
            let y = w::label_top(&paint, &text, center.y);
            paint.galley(pos2(icon.x + 18., y), text, Color32::WHITE);
        }
        let resp = if resp.enabled() {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        };
        if clipped {
            resp.on_hover_text(label)
        } else {
            resp
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_keyboard_press_activates_share_without_an_intermediate_popup() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let anchor = egui::Id::unique("test-share-clip");
        let frame = |draft, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 320.))),
                focused: true,
                events,
                ..Default::default()
            };
            let mut active = false;
            let mut out = ctx.run_ui(input, |ui| {
                let r = Rect::from_min_size(pos2(350., 45.), Vec2::splat(30.));
                let resp = ui.interact(r, anchor, Sense::click());
                active |= share_arrow(ui, resp, r.center(), Color32::WHITE, draft).clicked();
            });
            out.textures_delta.clear();
            assert!(!egui::Popup::is_any_open(&ctx));
            active
        };
        for (draft, key) in [(true, egui::Key::Enter), (false, egui::Key::Space)] {
            let event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            assert!(!frame(draft, vec![]));
            ctx.memory_mut(|m| m.request_focus(anchor));
            assert!(frame(draft, vec![event(true)]));
            assert!(!frame(draft, vec![event(false)]));
        }
    }

    #[test]
    fn share_slots_stay_clear_of_selection_marks_metadata_and_row_actions() {
        let card = Rect::from_min_size(pos2(72., 39.), vec2(200., 166.));
        let selection = Rect::from_min_size(card.min + vec2(5., 5.), Vec2::splat(36.));
        for tag in [0., 90.] {
            let (button, reserve) = placement(card, true, tag);
            assert_eq!(reserve, 0.);
            assert!(!button.intersects(selection));
            assert!(button.right() <= card.right() - tag - 10.);
            assert!(button.bottom() < card.bottom() - 90.);
        }
        let row = Rect::from_min_size(card.min, vec2(114., 42.));
        let (button, reserve) = placement(row, false, 0.);
        assert_eq!(button.right(), row.right());
        assert_eq!(button.center().y, row.center().y);
        assert!(button.left() > row.right() - reserve);
    }
}
