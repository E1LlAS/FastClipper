use super::{fit_text, media_duration};
use crate::w::{self, Pal};
use egui::{Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

const COLUMN_GAP: f32 = 8.;
const CAPTION: f32 = 58.;
const MEDIA_INSET: f32 = 4.;

fn media_rect(rect: Rect) -> Rect {
    Rect::from_min_size(
        rect.min + vec2(MEDIA_INSET, MEDIA_INSET),
        vec2(rect.width() - 2. * MEDIA_INSET, rect.height() - CAPTION),
    )
}

fn geometry(available: f32) -> (usize, f32, f32) {
    // Allocate the scrollbar gutter before row virtualization. Filling the
    // last thumbnail must never cause the entire grid to change column count.
    let usable = (available - 12.).max(40.);
    let cols = ((usable + COLUMN_GAP) / 275.).round().max(1.) as usize;
    let width = ((usable + COLUMN_GAP) / cols as f32 - COLUMN_GAP).floor();
    let height = ((width - 2. * MEDIA_INSET) * 9. / 16.).round() + CAPTION;
    (cols, width, height)
}

/// Keep the grade recognisable while meeting the same text-contrast target
/// on a white sheet, a painted selection and alternating list rows.
pub(super) fn rating_ink(ink: Color32, background: Color32) -> Color32 {
    let target = w::legible_ink(ink, background);
    if ink == target {
        return ink;
    }
    for t in [0.12, 0.24, 0.36, 0.48, 0.60, 0.72] {
        let c = w::lerp(ink, target, t);
        if w::legible_ink(c, background) == c {
            return c;
        }
    }
    target
}

// In the winter palettes, a custom accent may tint the selected thumbnail
// caption almost as brightly as its text. Preserve the accent outline and
// checkmark. Only soften the backing when the label would be hard to read.
fn selection_fill(p: &Pal) -> Color32 {
    if !p.festive {
        return p.sel;
    }
    for t in [1., 0.85, 0.7, 0.55, 0.4, 0.25] {
        let c = w::lerp(p.card, p.sel, t);
        if w::legible_ink(p.muted, c) == p.muted && w::legible_ink(p.text, c) == p.text {
            return c;
        }
    }
    p.card
}

// Use the very same two layers for painting and text contrast. The hover
// wash fades out while the selection settles, so neither label should sample
// the unselected card during that transition.
fn card_washes(p: &Pal, hover: f32, selection: f32) -> (Color32, Color32) {
    let picked = if selection > 0. { selection_fill(p) } else { p.sel };
    (p.soft_hover.gamma_multiply(hover * (1. - selection)), picked.gamma_multiply(selection))
}

pub(super) fn selection_zone(rect: Rect) -> Rect {
    // Keep the checkmark level with the chat marker on the opposite edge.
    Rect::from_center_size(rect.min + vec2(26., 26.), vec2(36., 36.))
}

// Cards and rows use the same leading words. Only abbreviate a word when
// the first word on its own is already wider than the cell.
pub(super) fn clip_title(paint: &egui::Painter, name: &str, font: egui::FontId, width: f32) -> String {
    let short = fit_text(paint, name, font, width, false);
    if short == name {
        return short;
    }
    let Some(prefix) = short.strip_suffix('…') else { return short };
    let end = if name[prefix.len()..].starts_with(char::is_whitespace) {
        prefix
    } else if let Some((whole, _)) = prefix.rsplit_once(char::is_whitespace) {
        whole
    } else {
        return short;
    };
    let whole = end.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '—' | '–' | '·' | '-' | ':' | ',' | '|'));
    if whole.is_empty() { short } else { format!("{whole}…") }
}

// Glass libraries share one continuous work surface. Keep the text readable
// at the brightest (or darkest) point of the image, including a selection.
#[derive(Clone, Copy)]
pub(super) struct LibraryInk {
    pub limit: Color32,
    pub secondary: Color32,
    pub wash: Color32,
}

pub(super) fn library_ink(p: &Pal, selected: f32, hover: f32) -> LibraryInk {
    let amount = 0.086 * selected + (0.036 - 0.017 * selected) * hover;
    let limit = w::lerp(w::glass_text_limit(p), p.text, amount);
    LibraryInk {
        limit,
        secondary: rating_ink(p.muted, limit),
        wash: p.text.gamma_multiply(amount),
    }
}

pub(super) fn neutral(p: &Pal, amount: f32) -> Color32 {
    p.text.gamma_multiply(amount)
}

pub(super) fn tick(ui: &Ui, resp: &egui::Response, center: egui::Pos2, ink: Color32) {
    let t = w::symbol_phase(ui, resp.id.with("selected-mark"), !resp.dragged() && (resp.hovered() || resp.has_focus()));
    let press = 4. * t * (1. - t);
    ui.painter().add(egui::Shape::line(
        vec![center + vec2(-4.5, -press), center + vec2(-1.3, 3.2 + 1.45 * press),
             center + vec2(4.8 + press, -3.4 - 1.25 * press)],
        Stroke::new(1.9, ink),
    ));
}

pub(super) fn table_heading(ui: &mut Ui, p: &Pal, rect: Rect) {
    if p.glass {
        ui.spacing_mut().item_spacing.y = 0.;
        let px = 1. / ui.painter().pixels_per_point();
        ui.painter().hline(rect.x_range(), rect.bottom() - px * 0.5, Stroke::new(px, neutral(p, 0.24)));
    } else {
        ui.painter().rect_filled(rect, 8, p.soft);
    }
}

pub(super) fn table_row(ui: &Ui, p: &Pal, resp: &egui::Response, selected: bool, last: bool) -> LibraryInk {
    let r = resp.rect;
    let paint = ui.painter();
    // Virtual rows can change identity after a filter. Selection follows
    // the current item immediately, while hover belongs to the row.
    let hover = w::glass_progress(ui, resp.id.with("row-hover"), resp.hovered());
    let ink = library_ink(p, f32::from(selected), hover);
    if selected || hover > 0. {
        paint.rect_filled(r, 0, ink.wash);
    }
    if resp.has_focus() && !resp.hovered() {
        paint.hline(r.x_range(), r.bottom() - 1., Stroke::new(1.5, p.text));
    } else if !last {
        let px = 1. / paint.pixels_per_point();
        paint.hline(r.x_range(), r.bottom() - px * 0.5, Stroke::new(px, neutral(p, 0.085)));
    }
    ink
}

pub(super) fn grade_mark(ui: &Ui, at: egui::Pos2, grade: &str, size: f32, ink: Color32, id: Id, hovered: bool) {
    if let Some(glyph) = w::grade_icon(grade).chars().next() {
        w::icon_hover_for(ui, at, glyph, size, ink, id, hovered);
    }
}

/// Keep the score's units digit fixed. The annotation has its own baseline
/// and never pushes the score sideways, even while a review is queued.
pub(super) fn score_cell(
    ui: &Ui, resp: &egui::Response, cell: Rect, grade: &str, score: &str, status: &str,
    (color, secondary): (Color32, Color32),
) {
    let paint = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
    let x = cell.left() + 4.;
    let y = cell.center().y;
    let baseline = if status.is_empty() { y } else { y - 8. };
    paint.text(pos2(x + 25., baseline), Align2::RIGHT_CENTER, score, w::fb(w::T_TEXT), color);
    if cell.width() >= 109. {
        paint.text(pos2(x + 33., baseline), Align2::LEFT_CENTER, crate::t(grade), w::f(w::T_HINT), color);
    } else {
        grade_mark(ui, pos2(x + 43., baseline), grade, 16., color, resp.id.with("grade"),
            resp.hovered() || resp.has_focus());
    }
    if !status.is_empty() {
        let label = fit_text(&paint, status, w::f(w::T_HINT), cell.width() - 4., false);
        paint.text(pos2(x, y + 9.), Align2::LEFT_CENTER, label, w::f(w::T_HINT), secondary);
    }
}

pub(super) fn grid(ui: &mut Ui, id: Id, count: usize, h: f32, mut item: impl FnMut(&mut Ui, usize, Rect)) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), h.max(40.)), Sense::hover());
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    inner.set_clip_rect(area.intersect(ui.clip_rect()));
    let (cols, width, height) = geometry(area.width());
    inner.spacing_mut().item_spacing.y = 10.;
    let rows = count.div_ceil(cols);
    // Keep both gutters fixed while selection opens the preview or batch
    // actions. The floating scroll bar can appear without moving a card.
    let grid_width = cols as f32 * (width + COLUMN_GAP) - COLUMN_GAP;
    let inset = ((area.width() - grid_width) * 0.5).max(0.);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(&mut inner, height, rows, |ui, range| {
            for row in range {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                for col in 0..cols {
                    let i = row * cols + col;
                    if i >= count {
                        break;
                    }
                    let rect = Rect::from_min_size(
                        line.min + vec2(inset + (width + COLUMN_GAP) * col as f32, 0.),
                        vec2(width, height),
                    );

                    if ui.is_rect_visible(rect) {
                        item(ui, i, rect);
                    }
                }
            }
        });
}

pub(super) struct Card<'a> {
    pub id: Id,
    pub title: &'a str,
    pub meta: &'a str,
    pub score: Option<(String, Color32)>,
    pub viewer_mark: bool,
    pub multi_select: bool,
    pub duration: f64,
    pub selected: bool,
    pub cover: Option<&'a egui::TextureHandle>,
}

/// Split just the leading icon. Keep the original measured width and right-aligned
/// number so the metadata line reserves exactly the same space in every frame.
fn caption_value(
    ui: &Ui, resp: &egui::Response, paint: &egui::Painter, at: egui::Pos2,
    value: &str, font: egui::FontId, ink: Color32,
) -> f32 {
    let Some(mark @ ('\u{e242}' | '\u{e48e}' | '\u{e43a}' | '\u{e48c}' | '♪')) = value.chars().next() else {
        return paint.text(at, Align2::RIGHT_CENTER, value, font, ink).width();
    };
    let width = paint.layout_no_wrap(value.to_owned(), font.clone(), ink).size().x;
    let size = font.size;
    let body = paint.text(at, Align2::RIGHT_CENTER, &value[mark.len_utf8()..], font, ink);
    let dot = pos2((at.x - width + body.left()) * 0.5, at.y);
    let glyph = if mark == '♪' { '\u{e33c}' } else { mark };
    w::icon_hover_for(ui, dot, glyph, size, ink, resp.id.with("grade"), resp.hovered() || resp.has_focus());
    width
}

impl Card<'_> {
    pub fn draw(self, ui: &mut Ui, p: &Pal, rect: Rect) -> (egui::Response, Option<Rect>) {
        self.draw_with_selection(ui, p, rect, false)
    }

    pub fn draw_with_selection(
        self, ui: &mut Ui, p: &Pal, rect: Rect, selecting: bool,
    ) -> (egui::Response, Option<Rect>) {
        let resp = ui
            .interact(rect, self.id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), self.selected, self.title)
        });
        let show_other_marks = selecting && self.multi_select;
        if p.glass {
            let score_zone = self.glass_card(ui, p, rect, &resp, show_other_marks);
            return (resp, score_zone);
        }
        let Self {
            title,
            meta,
            score,
            viewer_mark,
            multi_select,
            duration,
            selected,
            cover,
            ..
        } = self;
        let k = w::glide(ui, resp.id.with("lift"), f32::from(resp.hovered()), 0.13);
        let down = w::press_depth(ui, &resp);
        let pick = w::glide(ui, resp.id.with("pick"), f32::from(selected), 0.15);
        let paint = ui.painter_at(rect);
        let (hover_wash, selection_wash) = card_washes(p, k, pick);
        let caption_bg = p.card.blend(hover_wash).blend(selection_wash);
        if pick > 0. || k > 0. {
            paint.rect_filled(rect, 12, hover_wash);
            paint.rect_filled(rect, 12, selection_wash);
        }
        // The labels follow the resting image edges even while the thumbnail animates.
        let frame = media_rect(rect);
        let media = frame
            .shrink2(vec2(1.6 * down, 0.9 * down))
            .translate(vec2(0., if w::motion(ui) { -1.5 * k } else { 0. }));
        if p.festive {
            // The hit target includes transparent padding above the picture.
            // Follow the painted top during hover/press, keeping the support
            // width stable so snowballs never slide sideways on a click.
            let top = Rect::from_min_max(pos2(rect.left(), media.top()), rect.max);
            w::winter::ledge(ui, resp.id, top, MEDIA_INSET + 10., 5.);
        }
        paint.rect_filled(media, 9, p.field);
        if let Some(t) = cover {
            let s = t.size_vec2();
            let fit = Rect::from_center_size(
                media.center(),
                s * (media.width() / s.x).min(media.height() / s.y),
            );
            egui::Image::new((t.id(), fit.size()))
                .corner_radius(if fit.width() < media.width() - 2. { 3 } else { 9 })
                .paint_at(ui, fit);
        } else {
            w::icon_hover_for(ui, media.center(), '\u{e792}', 28., p.muted, resp.id,
                resp.hovered() || resp.has_focus());
        }
        let focus = resp.has_focus() && !resp.hovered();
        let outline = p.accent;
        let strength = if focus { 1. } else { pick };
        if strength > 0. {
            paint.rect_stroke(
                media.expand(1.),
                10,
                Stroke::new(3.5, Color32::from_black_alpha((145. * strength) as u8)),
                StrokeKind::Inside,
            );
            paint.rect_stroke(
                media.expand(1.),
                10,
                Stroke::new(2., outline.gamma_multiply(strength)),
                StrokeKind::Inside,
            );
        }

        // A click selects the item. The small check target explicitly adds or
        // removes one clip, so a mouse-only workflow needs no modifier key.
        let shown = if show_other_marks { 1. } else if multi_select { k.max(strength) } else { pick };
        if shown > 0. {
            let at = selection_zone(rect).center();
            paint.circle_filled(at, 11., Color32::from_black_alpha((160. * shown) as u8));
            paint.circle_stroke(at, 10.5, Stroke::new(1.4, Color32::WHITE.gamma_multiply(shown)));
            if pick > 0. {
                let fill = p.accent;
                let ink = p.on_accent;
                paint.circle_filled(at, 10., fill.gamma_multiply(pick));
                w::icon_hover_for(ui, at, '\u{e182}', 15., ink.gamma_multiply(pick),
                    resp.id.with("selected-mark"), resp.hovered() || resp.has_focus());
            }
        }
        if viewer_mark {
            let right = frame.right() - 7.;
            let room = right - selection_zone(rect).right() - 6. - 12.;
            let name = fit_text(&paint, crate::t("Метка чата"), w::fb(12.), room, false);
            let label = paint.layout_no_wrap(name, w::fb(12.), Color32::WHITE);
            let size = label.size() + vec2(12., 10.);
            let center = pos2(right - size.x * 0.5, selection_zone(rect).center().y);
            let badge = Rect::from_center_size(center, size);
            paint.rect_filled(badge, 5, Color32::from_black_alpha(198));
            paint.galley(badge.min + vec2(6., 5.), label, Color32::WHITE);
        }
        if duration.is_finite() && duration > 0. {
            let label = paint.layout_no_wrap(media_duration(duration), w::fb(12.), Color32::WHITE);
            let badge = Rect::from_min_max(
                media.max - label.size() - vec2(19., 13.),
                media.max - vec2(7., 7.),
            );
            paint.rect_filled(badge, 5, Color32::from_black_alpha(205));
            paint.galley(badge.min + vec2(6., 3.), label, Color32::WHITE);
        }
        let at = pos2(frame.left(), rect.bottom() - 37.);

        paint.text(
            at,
            Align2::LEFT_CENTER,
            clip_title(&paint, title, w::fb(15.), frame.width()),
            w::fb(15.),
            p.text,
        );
        let right = score.as_ref().map_or(0., |(text, _)| {
            paint.layout_no_wrap(text.clone(), w::fb(13.), p.text).size().x + 12.
        });
        paint.text(
            at + vec2(0., 20.),
            Align2::LEFT_CENTER,
            fit_text(&paint, meta, w::f(13.), frame.width() - right, false),
            w::f(13.),
            rating_ink(p.muted, caption_bg),
        );
        let score_zone = score.map(|(text, ink)| {
            let width = caption_value(ui, &resp, &paint,
                pos2(frame.right(), rect.bottom() - 17.),
                &text,
                w::fb(13.),
                rating_ink(ink, caption_bg),
            );
            score_zone(rect, width)
        });
        (resp, score_zone)
    }

    fn glass_card(&self, ui: &Ui, p: &Pal, rect: Rect, resp: &egui::Response, selecting: bool) -> Option<Rect> {
        let paint = ui.painter_at(rect);
        let focus = resp.has_focus() && !resp.hovered();
        let picked = w::glass_progress(ui, resp.id.with("card-picked"), self.selected);
        let hover = w::glass_progress(ui, resp.id.with("card-hover"), resp.hovered());
        let ink = library_ink(p, picked, hover);
        if picked > 0. || hover > 0. {
            paint.rect_filled(rect, 9, ink.wash);
        }
        let media = media_rect(rect);
        if let Some(t) = self.cover {
            let size = t.size_vec2();
            let fit = Rect::from_center_size(media.center(), size * (media.width() / size.x).min(media.height() / size.y));
            // A second antialiased edge can leave a black fringe around a
            // full-bleed cover on light surfaces. Back only real letterboxes.
            if media.width() - fit.width() > 1. || media.height() - fit.height() > 1. {
                paint.rect_filled(media, 6, Color32::BLACK);
            }
            egui::Image::new((t.id(), fit.size())).corner_radius(6).paint_at(ui, fit);
        } else {
            paint.rect_filled(media, 6, neutral(p, 0.064));
            w::icon_hover_for(ui, media.center(), '\u{e792}', 24., ink.secondary, resp.id,
                resp.hovered() || resp.has_focus());
        }

        let visible = if selecting { 1. } else if self.multi_select { picked.max(hover).max(f32::from(focus)) } else { picked };
        w::glass_card_mark(ui, p, resp, selection_zone(rect), picked, visible);
        // Keep time and rating in the caption, readable even with a bright,
        // vertical or letterboxed cover. The two rows truncate independently.
        let left = media.left();
        let right = media.right();
        let caption = |y: f32, text: &str, font: egui::FontId, color: Color32, value: &str, value_ink: Color32, title: bool| {
            let reserved = if value.is_empty() {
                0.
            } else {
                caption_value(ui, resp, &paint, pos2(right, y), value, w::fb(w::T_HINT), value_ink) + 9.
            };
            let free = right - left - reserved;
            if free >= 18. {
                let label = if title { clip_title(&paint, text, font.clone(), free) }
                    else { fit_text(&paint, text, font.clone(), free, false) };
                let clip = rect.with_max_x(left + free).intersect(paint.clip_rect());
                paint.with_clip_rect(clip).text(pos2(left, y), Align2::LEFT_CENTER, label, font, color);
            }
            reserved
        };
        let duration = if self.duration.is_finite() && self.duration > 0. {
            media_duration(self.duration)
        } else {
            String::new()
        };
        caption(rect.bottom() - 36., self.title, w::fb(14.5), p.text, &duration, ink.secondary, true);
        let marked;
        let meta = if self.viewer_mark {
            marked = if self.meta.is_empty() { crate::t("Метка чата").to_owned() } else { crate::tf!("Метка чата  ·  {}", self.meta) };
            &marked
        } else {
            self.meta
        };
        let (score, color) = self.score.as_ref().map_or(("", ink.secondary), |(s,c)| {
            (s.as_str(), rating_ink(*c, ink.limit))
        });
        let reserved = caption(rect.bottom() - 16., meta, w::f(w::T_HINT), ink.secondary, score, color, false);
        if focus {
            paint.hline(left..=right, rect.bottom() - 1., Stroke::new(1.5, p.text));
        }
        (reserved > 0.).then(|| score_zone(rect, reserved - 9.))
    }
}

// Use the painted width, including any leading glyph, in both card themes.
fn score_zone(rect: Rect, width: f32) -> Rect {
    Rect::from_min_max(rect.right_bottom() - vec2(width + 14., 29.), rect.right_bottom()).intersect(rect)
}

#[test]
fn an_unrated_local_import_has_no_fabricated_grade() {
    let mut c = crate::store::Clip {
        source: "Файл".into(),
        grade: "Слабый".into(),
        ..Default::default()
    };
    assert!(c.displayed_rating().is_none());
    c.why = "Только звук".into();
    assert!(c.displayed_rating().is_some());
    c.why.clear();
    c.score = 63;
    assert!(c.displayed_rating().is_some());
}

#[test]
fn rating_ink_keeps_readable_grades_across_list_states() {
    for name in ["light", "dark", "oled", "ny", "ny_dark"] {
        let p = w::palette(name);
        for grade in ["Огонь", "Хороший", "Средний", "Слабый"] {
            let ink = w::grade_color(&p, grade);
            for surface in [p.card, p.field, p.sel, p.stripe, p.soft_hover] {
                let shown = rating_ink(ink, surface);
                assert_eq!(w::legible_ink(shown, surface), shown, "{name} {grade}");
                if w::legible_ink(ink, surface) == ink {
                    assert_eq!(shown, ink);
                }
            }
        }
    }
}

#[test]
fn selected_clip_metadata_keeps_contrast_during_hover_and_selection() {
    for theme in ["dark", "light", "oled", "ny", "ny_dark"] {
        for accent in ["", "000000", "ffffff", "42de96", "9146ff"] {
            let p = w::palette_with(theme, accent, "");
            for hover in [0., 0.5, 1.] {
                for selected in [0., 0.25, 0.5, 0.75, 1.] {
                    let (wash, pick) = card_washes(&p, hover, selected);
                    let bg = p.card.blend(wash).blend(pick);
                    if selected == 1. && !p.festive { assert_eq!(bg, p.sel); }
                    let ink = rating_ink(p.muted, bg);
                    assert!(w::contrast_ratio(ink, bg) >= 4.5, "{theme} {accent} {hover} {selected}");
                    if w::contrast_ratio(p.muted, bg) >= 4.5 { assert_eq!(ink, p.muted); }
                }
            }
        }
    }
}

#[test]
fn glass_library_keeps_grades_and_labels_readable_in_all_states() {
    for theme in ["glass_light", "glass_dark"] {
        let p = w::palette(theme);
        for selected in [0., 0.25, 0.5, 0.75, 1.] {
            for hover in [0., 0.25, 0.5, 0.75, 1.] {
                let ink = library_ink(&p, selected, hover);
                assert_eq!(w::legible_ink(p.text, ink.limit), p.text);
                assert_eq!(w::legible_ink(ink.secondary, ink.limit), ink.secondary);
                assert!(ink.wash.a() < 255);
                assert_eq!(ink.wash.a() == 0, selected == 0. && hover == 0.);
                for grade in ["Огонь", "Хороший", "Средний", "Слабый"] {
                    let shown = rating_ink(w::grade_color(&p, grade), ink.limit);
                    assert_eq!(w::legible_ink(shown, ink.limit), shown);
                }
            }
        }
    }
}

#[test]
fn selected_winter_cards_keep_both_caption_lines_readable_with_custom_accents() {
    for name in ["ny", "ny_dark"] {
        for accent in ["", "000000", "ffffff", "42de96", "11664d", "fbbc04", "90adfa"] {
            let p = w::palette_with(name, accent, "");
            let fill = selection_fill(&p);
            for text in [p.text, p.muted] {
                assert_eq!(w::legible_ink(text, fill), text, "{name} {accent}");
            }
            if [p.text, p.muted].iter().all(|&c| w::legible_ink(c, p.sel) == c) {
                assert_eq!(fill, p.sel, "{name} {accent}");
            }
        }
    }
}

#[test]
fn clip_title_retains_the_same_words_in_both_library_views() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    ctx.run_ui(Default::default(), |ui| {
        for (name, first, available) in [
            ("Большая гонка — решающий поворот", "Большая гонка…", "Большая гонка — реша…"),
            ("First moments of the stream", "First moments…", "First moments o…"),
        ] {
            for font in [w::f(w::T_TEXT), w::fb(15.)] {
                let width = ui.painter().layout_no_wrap(available.into(), font.clone(), Color32::WHITE).size().x;
                assert_eq!(clip_title(ui.painter(), name, font.clone(), width), first);
                assert_eq!(clip_title(ui.painter(), name, font, 1600.), name);
            }
        }
    }).textures_delta.clear();
}

#[test]
fn opening_a_preview_does_not_shift_the_library_sideways() {
    let ctx = egui::Context::default();
    let first_card_x = |available| {
        let mut left = None;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(996., 680.))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let area = ui.available_rect_before_wrap();
            grid(ui, Id::unique("stable-grid"), 9, available, |_, i, rect| {
                if i == 0 {
                    left = Some(rect.left());
                }
                if i == 3 {
                    let inset = left.unwrap() - area.left();
                    assert!((area.right() - rect.right() - inset).abs() <= 1.);
                }
            });
        }).textures_delta.clear();
        left.unwrap()
    };
    assert_eq!(first_card_x(610.), first_card_x(450.));
}

#[test]
fn card_grid_reserves_room_for_titles_and_stays_inside_the_viewport() {
    for viewport in [400., 590., 674., 736., 996., 1190., 1556., 2196., 3476.] {
        let (cols, width, height) = geometry(viewport);
        assert!(width >= 216., "{viewport} -> {cols} × {width}");
        let used = (width + COLUMN_GAP) * cols as f32 - COLUMN_GAP;
        assert!(used <= viewport - 12. && viewport - used < 13. + cols as f32);
        assert!(((width - 8.) * 9. / 16. - (height - CAPTION)).abs() <= 0.5);
    }
}
