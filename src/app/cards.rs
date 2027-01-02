use super::{fit_text, media_duration};
use crate::w::{self, Pal};
use egui::{Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use unicode_segmentation::UnicodeSegmentation;

const COLUMN_GAP: f32 = 8.;
const ROW_GAP: f32 = 8.;
const CAPTION: f32 = 54.;
const MEDIA_INSET: f32 = 4.;
const EDIT_MARK: f32 = 16.;

pub(super) fn draft_duration_hint(clip: &crate::store::Clip, duration: f64) -> Option<String> {
    if clip.edited() || !clip.duration.is_finite() || clip.duration <= 0. || clip.duration == duration {
        return None;
    }
    let source = media_duration(clip.duration);
    let edit = media_duration(duration);
    (source != edit).then(|| format!("{} {edit} · {} {source}", crate::t("Монтаж"), crate::t("Исходник")))
}

pub(super) fn media_rect(rect: Rect) -> Rect {
    Rect::from_min_size(
        rect.min + vec2(MEDIA_INSET, MEDIA_INSET),
        vec2(rect.width() - 2. * MEDIA_INSET, rect.height() - CAPTION),
    )
}

fn geometry(available: f32) -> (usize, f32, f32) {
    // Measure the visible covers, not the transparent selection padding.
    // Keep fractional column widths so the last edge never drifts on wide displays.
    let span = available.max(40.) + 2. * MEDIA_INSET + COLUMN_GAP;
    // At 1280 × 720 with the sidebar, four 16:9 covers leave room for both
    // rows of captions and batch actions. Never reflow columns on selection.
    let cols = (span / 260.).round().min((span / (216. + COLUMN_GAP)).floor()).max(1.) as usize;
    let width = span / cols as f32 - COLUMN_GAP;
    let height = ((width - 2. * MEDIA_INSET) * 9. / 16.).round() + CAPTION;
    (cols, width, height)
}

// Keep the first two rows readable before spending space on a duplicate
// preview. This never changes the cover aspect ratio or the column count.
pub(super) fn detail_height(width: f32, room: f32, count: usize) -> f32 {
    let (columns, _, height) = geometry(width);
    let rows = count.div_ceil(columns).min(2) as f32;
    let spare = (room - rows * height - (rows - 1.) * ROW_GAP - w::GAP_S).floor();
    if spare >= super::PREVIEW_H { super::PREVIEW_H }
    else if spare >= 24. { spare.min(36.) }
    else { 0. }
}

// Do not leave a sliver of a title or a floating score hotspot at a
// scroll boundary. Keep title and metadata visibility independent.
fn line_visible(clip: Rect, y: f32, half_height: f32) -> bool {
    y - half_height >= clip.top() && y + half_height <= clip.bottom()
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

// Shorten the account first, leaving the clip origin intact. Episode
// captions and other user-provided metadata retain their original order.
fn clip_meta(paint:&egui::Painter, meta:&str, font:egui::FontId, width:f32) -> String {
    if let Some((name,source)) = meta.rsplit_once("  ·  ")
        && ["Эфир","Зрители","Запись","Редактор","Файл","Сайт","YouTube","Проект"]
            .iter().any(|key| crate::t(key) == source)
    {
        let span = |s: &str| paint.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x;
        if span(meta) <= width { return meta.to_owned(); }
        let tail = format!(" · {source}");
        let room = width - span(&tail);
        if room >= 18. {
            let visible = clip_title(paint, name, font.clone(), room);
            if visible.trim_end_matches('…').graphemes(true).count() >= 2 || visible == name {
                return format!("{visible}{tail}");
            }
        }
        return fit_text(paint, source, font, width, false);
    }
    fit_text(paint,meta,font,width,false)
}

// Keep a short preposition with the following word, including at a soft
// line break. Never hide a title consisting of just that word.
pub(super) fn title_break(mut text: &str) -> &str {
    while let Some((head, tail)) = text.rsplit_once(char::is_whitespace) {
        let head = head.trim_end();
        if head.is_empty() || !matches!(tail,
            "с" | "к" | "в" | "у" | "о" | "и" | "а" | "но" | "на" | "за" | "по" | "из" | "до"
            | "a" | "an" | "and" | "the" | "in" | "of" | "to" | "or" | "on" | "at" | "with")
        { break; }
        text = head;
    }
    text
}

// Prefer whole words, but don't lose half the line to one long word.
// For numbered takes the suffix often carries the only distinguishing detail.
pub(super) fn clip_title(paint: &egui::Painter, name: &str, font: egui::FontId, width: f32) -> String {
    let measure = |s: &str| paint.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x;
    if measure(name) <= width {
        return name.to_owned();
    }
    let ending = name.rfind([' ', '_', '-']).map_or("", |i| &name[i..]);
    let suffix = if ending.contains(|c: char| c.is_ascii_digit()) && measure(ending) <= width * 0.32 {
        ending
    } else { "" };
    let source = &name[..name.len() - suffix.len()];
    let clean = |c: char| c.is_whitespace() || matches!(c, '—' | '–' | '·' | '-' | ':' | ',' | '|');
    let truncate = |text: &str| format!("{}…{suffix}", text.trim_end_matches(clean));
    let breaks: Vec<_> = source.grapheme_indices(true).map(|(i, _)| i).collect();
    let n = breaks.partition_point(|&i| measure(&truncate(&source[..i])) <= width);
    if n < 2 { return if measure("…") <= width { "…".into() } else { String::new() }; }
    let i = breaks[n - 1];
    let prefix = &source[..i];
    let whole = if source[i..].starts_with(char::is_whitespace) {
        prefix
    } else {
        prefix.rsplit_once(char::is_whitespace).map_or("", |(w, _)| w)
    };
    let end = if !whole.is_empty() && measure(&truncate(whole)) >= width * 0.80 {
        whole
    } else { prefix };
    truncate(title_break(end.trim_end_matches(clean)))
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

pub(super) fn preview_ink(p: &Pal, preferred: Color32) -> Color32 {
    let surface = if p.glass { w::glass_text_limit(p) } else { p.field };
    rating_ink(preferred, surface)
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

// A clickable score or a checkbox receives pointer events independently.
// Retain the parent highlight without changing who handles the click.
pub(super) fn item_hovered(ui: &Ui, resp: &egui::Response) -> bool {
    resp.hovered() || (resp.enabled() && ui.rect_contains_pointer(resp.rect))
}

pub(super) fn table_row(ui: &Ui, p: &Pal, resp: &egui::Response, selected: bool, last: bool) -> LibraryInk {
    let r = resp.rect;
    let paint = ui.painter();
    // Virtual rows can change identity after a filter. Selection follows
    // the current item immediately, while hover belongs to the row.
    let active = item_hovered(ui, resp);
    let hover = w::glass_progress(ui, resp.id.with("row-hover"), active);
    let ink = library_ink(p, f32::from(selected), hover);
    if selected || hover > 0. {
        paint.rect_filled(r, 0, ink.wash);
    }
    if resp.has_focus() && !active {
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

// In a column the first visible letter should line up, even when the
// regular and bold typefaces have different left side bearings.
pub(super) fn column_text(
    paint: &egui::Painter, at: egui::Pos2, label: std::sync::Arc<egui::Galley>, ink: Color32,
) {
    let bearing = label.mesh_bounds.left().clamp(0., 2.);
    paint.galley(at - vec2(bearing, label.size().y * 0.5), label, ink);
}

fn origin_width(paint: &egui::Painter, size: f32, ink: Color32) -> f32 {
    [crate::t("Первичная"), crate::t("Оценка ИИ")].into_iter()
        .map(|s| paint.layout_no_wrap(s.into(), w::f(size), ink).size().x)
        .fold(0., f32::max)
}

/// A sortable list puts the grade first. The same three positions apply to
/// every row regardless of language, number of digits or selection state.
pub(super) fn score_cell(
    ui: &Ui, resp: &egui::Response, cell: Rect, grade: &str, score: &str, origin: &str, status: &str,
    (color, secondary): (Color32, Color32),
) {
    let paint = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
    let mid = cell.center().y;
    let label = paint.layout_no_wrap(origin.into(), w::f(w::T_HINT), secondary);
    let digits = paint.layout_no_wrap("100".into(), w::fb(w::T_TEXT), color).size().x;
    let label_width = origin_width(&paint, w::T_HINT, secondary).max(label.size().x);
    let number_end = cell.left() + 18. + digits;
    let source_left = number_end + 6.;
    let stacked = source_left + label_width > cell.right();
    let y = if stacked || !status.is_empty() { mid - 8.5 } else { mid };
    grade_mark(ui, pos2(cell.left() + 6.5, y), grade, 16., color, resp.id.with("grade"),
        item_hovered(ui, resp) || resp.has_focus());
    paint.text(pos2(number_end, y), Align2::RIGHT_CENTER, score, w::fb(w::T_TEXT), color);
    let at = if stacked { pos2(cell.left(), mid + 8.5) } else { pos2(source_left, y) };
    column_text(&paint, at, label, secondary);
    if !status.is_empty() {
        let font = w::f(w::T_HINT);
        let room = (cell.right() - source_left).max(0.);
        let text = fit_text(&paint, status, font.clone(), room, false);
        let extra = paint.layout_no_wrap(text, font, secondary);
        column_text(&paint, pos2(source_left, if stacked { y } else { mid + 8.5 }), extra, secondary);
    }
}

// show_rows may already have virtualised the clicked row away when the
// preview opens. Calculate its bounds from the first rendered row instead.
pub(super) fn reveal_row(ui: &Ui, first: usize, target: Option<usize>, height: f32) {
    let Some(target) = target else { return };
    let stride = height + ui.spacing().item_spacing.y;
    let y = ui.cursor().top() + (target as f32 - first as f32) * stride;
    let rect = Rect::from_min_size(pos2(ui.clip_rect().center().x, y), vec2(1., height));
    if !ui.clip_rect().contains_rect(rect) {
        let align = (height > ui.clip_rect().height()).then_some(egui::Align::Max);
        ui.scroll_to_rect(rect, align);
    }
}

pub(super) fn grid(ui: &mut Ui, id: Id, count: usize, h: f32, reveal: Option<usize>,
                   mut item: impl FnMut(&mut Ui, usize, Rect)) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), h.max(40.)), Sense::hover());
    // The selection wash and scroll handle live in the panel's existing
    // 16 pt padding. Keep their space reserved with and without a scrollbar.
    let mut viewport = area.expand2(vec2(MEDIA_INSET, 0.));
    viewport.max.x += 10.;
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(viewport)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    inner.set_clip_rect(viewport.intersect(ui.clip_rect()));
    inner.spacing_mut().scroll.floating = true;
    inner.spacing_mut().scroll.bar_width = 8.;
    let (cols, width, height) = geometry(area.width());
    inner.spacing_mut().item_spacing.y = ROW_GAP;
    let rows = count.div_ceil(cols);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(&mut inner, height, rows, |ui, range| {
            reveal_row(ui, range.start, reveal.map(|i| i / cols), height);
            for row in range {
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                for col in 0..cols {
                    let i = row * cols + col;
                    if i >= count {
                        break;
                    }
                    let rect = Rect::from_min_size(
                        line.min + vec2((width + COLUMN_GAP) * col as f32, 0.),
                        vec2(width, height),
                    );

                    // Skip a thin slice of the next row at the bottom of the
                    // scroller. The space and scroll target are still reserved.
                    if ui.is_rect_visible(rect) && media_rect(rect).top() + w::GAP_M <= ui.clip_rect().bottom() {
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
    pub score: Option<ScoreBadge>,
    pub viewer_mark: bool,
    pub multi_select: bool,
    pub duration: f64,
    pub selected: bool,
    pub cover: Option<&'a egui::TextureHandle>,
    pub cover_failed: bool,
}

pub(super) fn cover_placeholder(ui: &Ui, media: Rect, ink: Color32, failed: bool) {
    let mid = media.center();
    let paint = ui.painter_at(media);
    if failed {
        if media.height() < 70. || media.width() < 155. {
            paint.text(mid, Align2::CENTER_CENTER, "\u{e792}", w::f(16.), ink);
            return;
        }
        paint.text(mid - vec2(0., 11.), Align2::CENTER_CENTER, "\u{e792}", w::f(23.), ink);
        paint.text(mid + vec2(0., 14.), Align2::CENTER_CENTER, crate::t("Превью недоступно"), w::f(w::T_HINT), ink);
        return;
    }
    // One quiet loading cue for both queued and decoding frames. It does
    // not force a full-rate redraw, and respects reduced motion.
    let phase = w::motion(ui).then(|| {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        ui.input(|i| (i.time * 5.) as usize % 4)
    });
    for i in 0..3 {
        let alpha = if phase.is_none_or(|a| a == i) { 0.95 } else { 0.45 };
        paint.circle_filled(mid + vec2((i as f32 - 1.) * 9., 0.), 2.4, ink.gamma_multiply(alpha));
    }
}

/// Paint from the right edge inwards. A longer label must not move the
/// icon or the last digit, and only the value and icon carry the grade colour.
#[derive(Clone, Copy)]
pub(super) struct ScoreBadge {
    origin: &'static str,
    points: Option<i32>,
    glyph: char,
    pub color: Color32,
}

impl ScoreBadge {
    pub(super) fn for_clip(clip: &crate::store::Clip, p: &Pal, pending: bool) -> Self {
        let (origin, points) = clip.score_caption(pending);
        let grade = clip.rating_grade();
        let audio = clip.neural_review.is_none() && crate::score::sound_only_details(&clip.why).is_some();
        let glyph = if audio { '\u{e33c}' } else { w::grade_icon(grade).chars().next().unwrap() };
        Self { origin, points, glyph, color: w::grade_color(p, grade) }
    }

    pub(super) fn draw(
        self, ui: &Ui, paint: &egui::Painter, right: egui::Pos2, size: f32,
        (accent, neutral): (Color32, Color32), id: Id, hovered: bool,
    ) -> f32 {
        let Some(value) = self.points else {
            return paint.text(right, Align2::RIGHT_CENTER, self.origin, w::f(size), neutral).width();
        };
        let icon = size + 2.;
        let number_at = right - vec2(icon + 3., 0.);
        let digits = paint.layout_no_wrap("100".into(), w::fb(size), accent).size().x;
        let label = paint.layout_no_wrap(self.origin.into(), w::f(size), neutral);
        let width = origin_width(paint, size, neutral).max(label.size().x);
        let start = number_at - vec2(digits + 6. + width, 0.);
        column_text(paint, start, label, neutral);
        paint.text(number_at, Align2::RIGHT_CENTER, value.to_string(), w::fb(size), accent);
        w::icon_hover_for(ui, right - vec2(icon * 0.5, 0.), self.glyph, icon, accent, id, hovered);
        right.x - start.x
    }
}

impl Card<'_> {
    pub fn draw(self, ui: &mut Ui, p: &Pal, rect: Rect) -> (egui::Response, Option<Rect>) {
        let (resp, score, _) = self.draw_with_selection(ui, p, rect, false, false);
        (resp, score)
    }

    pub fn draw_with_selection(
        self, ui: &mut Ui, p: &Pal, rect: Rect, selecting: bool, edited_time: bool,
    ) -> (egui::Response, Option<Rect>, Rect) {
        let resp = ui
            .interact(rect, self.id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), self.selected, self.title)
        });
        let show_other_marks = selecting && self.multi_select;
        if p.glass {
            let (score_zone, time_zone) = self.glass_card(ui, p, rect, &resp, show_other_marks, edited_time);
            return (resp, score_zone, time_zone);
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
        let active = item_hovered(ui, &resp);
        let k = w::glide(ui, resp.id.with("lift"), f32::from(active), 0.13);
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
            cover_placeholder(ui, media, rating_ink(p.muted, p.field), self.cover_failed);
        }
        let focus = resp.has_focus() && !active;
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
                    resp.id.with("selected-mark"), active || resp.has_focus());
            }
        }
        if viewer_mark {
            chat_marker(&paint, rect, frame);
        }
        let mut time_zone = Rect::NOTHING;
        if duration.is_finite() && duration > 0. {
            let label = paint.layout_no_wrap(media_duration(duration), w::fb(12.), Color32::WHITE);
            let mark = if edited_time { EDIT_MARK } else { 0. };
            let badge = Rect::from_min_max(
                media.max - label.size() - vec2(19. + mark, 13.),
                media.max - vec2(7., 7.),
            );
            if paint.clip_rect().contains_rect(badge) {
                time_zone = badge;
                paint.rect_filled(badge, 5, Color32::from_black_alpha(205));
                if edited_time {
                    w::icon(ui, badge.left_center() + vec2(12., 0.), '\u{e3b4}', 13., Color32::WHITE);
                }
                paint.galley(badge.min + vec2(6. + mark, 3.), label, Color32::WHITE);
            }
        }
        let at = pos2(frame.left(), rect.bottom() - 35.);

        if line_visible(paint.clip_rect(), at.y, 10.) {
            paint.text(
                at,
                Align2::LEFT_CENTER,
                clip_title(&paint, title, w::fb(15.), frame.width()),
                w::fb(15.),
                p.text,
            );
        }
        if !line_visible(paint.clip_rect(), at.y + 20., 9.) { return (resp, None, time_zone); }
        let neutral = rating_ink(p.muted, caption_bg);
        let score_width = score.map(|badge| {
            badge.draw(ui, &paint, pos2(frame.right(), at.y + 20.), 13.,
                (rating_ink(badge.color, caption_bg), neutral),
                resp.id.with("grade"), active || resp.has_focus())
        });
        let free = frame.width() - score_width.map_or(0., |width| width + 12.);
        if free >= 18. {
            paint.text(
                at + vec2(0., 20.),
                Align2::LEFT_CENTER,
                clip_meta(&paint, meta, w::f(13.), free),
                w::f(13.),
                neutral,
            );
        }
        let score_zone = score_width.map(|width| score_zone(rect, width));
        (resp, score_zone, time_zone)
    }

    fn glass_card(
        &self, ui: &Ui, p: &Pal, rect: Rect, resp: &egui::Response, selecting: bool, edited_time: bool,
    ) -> (Option<Rect>, Rect) {
        let paint = ui.painter_at(rect);
        let active = item_hovered(ui, resp);
        let focus = resp.has_focus() && !active;
        let picked = w::glass_progress(ui, resp.id.with("card-picked"), self.selected);
        let hover = w::glass_progress(ui, resp.id.with("card-hover"), active);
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
            cover_placeholder(ui, media, ink.secondary, self.cover_failed);
        }

        // A contrasting hairline remains visible even when the frame and
        // wallpaper are close in luminance, in either glass theme.
        let outline = picked.max(f32::from(focus));
        if outline > 0. {
            let edge = media.expand(1.);
            let backing = if p.dark { Color32::BLACK } else { Color32::WHITE };
            paint.rect_stroke(edge, 7, Stroke::new(3., backing.gamma_multiply(0.58 * outline)), StrokeKind::Inside);
            paint.rect_stroke(edge, 7, Stroke::new(1.5, p.text.gamma_multiply(0.95 * outline)), StrokeKind::Inside);
        }
        let visible = if selecting { 1. } else if self.multi_select { picked.max(hover).max(f32::from(focus)) } else { picked };
        w::glass_card_mark(ui, p, resp, selection_zone(rect), picked, visible);
        // Keep time and rating in the caption, readable even with a bright,
        // vertical or letterboxed cover. The two rows truncate independently.
        let left = media.left();
        let right = media.right();
        let caption = |y: f32, text: &str, font: egui::FontId, color: Color32, reserved: f32, title: bool| {
            let free = right - left - reserved;
            if free >= 18. {
                let label = if title { clip_title(&paint, text, font.clone(), free) }
                    else { clip_meta(&paint, text, font.clone(), free) };
                let clip = rect.with_max_x(left + free).intersect(paint.clip_rect());
                paint.with_clip_rect(clip).text(pos2(left, y), Align2::LEFT_CENTER, label, font, color);
            }
        };
        let y = rect.bottom() - 35.;
        let mut time_zone = Rect::NOTHING;
        if line_visible(paint.clip_rect(), y, 10.) {
            let time_width = if self.duration.is_finite() && self.duration > 0. {
                time_zone = paint.text(pos2(right, y), Align2::RIGHT_CENTER, media_duration(self.duration),
                    w::fb(w::T_HINT), ink.secondary);
                if edited_time {
                    time_zone.min.x -= EDIT_MARK;
                    w::icon(ui, time_zone.left_center() + vec2(6., 0.), '\u{e3b4}', 13., ink.secondary);
                }
                time_zone.width() + 9.
            } else { 0. };
            caption(y, self.title, w::fb(14.5), p.text, time_width, true);
        }
        if self.viewer_mark {
            chat_marker(&paint, rect, media);
        }
        let y = rect.bottom() - 15.;
        if !line_visible(paint.clip_rect(), y, 9.) { return (None, time_zone); }
        let score_width = self.score.map(|badge| {
            badge.draw(ui, &paint, pos2(right, y), w::T_HINT,
                (rating_ink(badge.color, ink.limit), ink.secondary),
                resp.id.with("grade"), active || resp.has_focus())
        });
        caption(y, self.meta, w::f(w::T_HINT), ink.secondary, score_width.map_or(0., |x| x + 9.), false);
        if focus {
            paint.hline(left..=right, rect.bottom() - 1., Stroke::new(1.5, p.text));
        }
        (score_width.map(|width| score_zone(rect, width)), time_zone)
    }
}

fn chat_marker(paint: &egui::Painter, rect: Rect, frame: Rect) {
    let right = frame.right() - 7.;
    let room = right - selection_zone(rect).right() - 6. - 12.;
    let name = fit_text(paint, crate::t("Метка чата"), w::fb(12.), room, false);
    let label = paint.layout_no_wrap(name, w::fb(12.), Color32::WHITE);
    let size = label.size() + vec2(12., 10.);
    let center = pos2(right - size.x * 0.5, selection_zone(rect).center().y);
    let badge = Rect::from_center_size(center, size);
    if !paint.clip_rect().contains_rect(badge) { return; }
    paint.rect_filled(badge, 5, Color32::from_black_alpha(198));
    paint.galley(badge.min + vec2(6., 5.), label, Color32::WHITE);
}

// Use the painted width, including any leading glyph, in both card themes.
fn score_zone(rect: Rect, width: f32) -> Rect {
    Rect::from_min_max(rect.right_bottom() - vec2(width + 14., 29.), rect.right_bottom()).intersect(rect)
}

// Plain and glass cards share the same caption baseline. Keep the hover
// hint off the title, the score's own button and clipped rows.
pub(super) fn metadata_zone(rect: Rect, clip: Rect, score: Option<Rect>) -> Rect {
    let y = rect.bottom() - 15.;
    if !line_visible(clip, y, 9.) { return Rect::NOTHING; }
    let frame = media_rect(rect);
    let right = score.map_or(frame.right(), |s| s.left() - 3.);
    if right - frame.left() < 18. { return Rect::NOTHING; }
    Rect::from_min_max(pos2(frame.left(), y - 9.), pos2(right, y + 9.)).intersect(clip)
}

#[test]
fn draft_time_compares_visible_lengths_and_skips_export_cards() {
    let mut clip = crate::store::Clip { source: "Файл".into(), duration: 4., ..Default::default() };
    assert_eq!(
        draft_duration_hint(&clip, 3.),
        Some(format!("{} 0:03 · {} 0:04", crate::t("Монтаж"), crate::t("Исходник")))
    );
    assert!(draft_duration_hint(&clip, 3.96).is_none());
    clip.source = "Редактор".into();
    assert!(draft_duration_hint(&clip, 3.).is_none());
    clip.source = "Файл".into();
    clip.duration = 0.;
    assert!(draft_duration_hint(&clip, 3.).is_none());
}

#[test]
fn draft_time_mark_fits_narrow_cards_and_reserves_the_title_or_preview_space() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let card = Rect::from_min_size(pos2(32., 16.), vec2(216., 175.));
    for theme in ["dark", "glass_light", "glass_dark", "ny"] {
        let p = w::palette(theme);
        w::apply_style(&ctx, &p);
        let mut plain = Rect::NOTHING;
        for edited in [false, true] {
            let mut zone = Rect::NOTHING;
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                zone = Card {
                    id: ui.scope_id().with("draft-duration"), title: "Test with a very long title for a narrow card", meta: "studio",
                    score: None, viewer_mark: false, multi_select: true, duration: 3603., selected: false,
                    cover: None, cover_failed: false,
                }.draw_with_selection(ui, &p, card, false, edited).2;
            });
            frame.textures_delta.clear();
            assert!(zone.is_positive() && card.contains_rect(zone), "{theme} {zone:?}");
            assert_eq!(media_rect(card).contains_rect(zone), !p.glass);
            assert!(!zone.intersects(metadata_zone(card, card, None)));
            if edited {
                assert!((zone.width() - plain.width() - EDIT_MARK).abs() < 0.1);
                assert_eq!(zone.right(), plain.right());
            }
            plain = zone;
            let title = frame.shapes.iter().find_map(|s| {
                let egui::Shape::Text(t) = &s.shape else { return None };
                t.galley.job.text.starts_with("Test").then(|| t.visual_bounding_rect())
            }).expect("visible title");
            assert!(!title.intersects(zone), "{theme} {title:?} {zone:?}");
        }
    }
}

#[test]
fn metadata_hint_stays_on_its_line_and_off_the_score_button() {
    let card = Rect::from_min_size(pos2(573., 162.), vec2(221., 174.));
    let grade = score_zone(card, 108.);
    let text = metadata_zone(card, card, Some(grade));
    assert!(text.contains(pos2(597., 321.)));
    assert!(!text.contains(pos2(597., 301.)));
    assert!(!text.intersects(grade));
    assert!(!metadata_zone(card, card.with_max_y(327.), None).is_positive());
    assert!(metadata_zone(card, card, None).contains(pos2(751., 321.)));
}

#[test]
fn rating_source_is_neutral_and_the_value_stays_next_to_the_right_icon() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    for theme in ["dark", "light", "glass_light", "glass_dark", "ny", "ny_dark"] {
        let p = w::palette(theme);
        w::apply_style(&ctx, &p);
        let mut last_digit = None;
        let mut first_letter = None;
        for (origin, points) in [("Первичная", 9), ("Оценка ИИ", 96), ("Initial", 100), ("AI score", 89)] {
            let rect = Rect::from_min_size(pos2(34., 30.), vec2(216., 175.));
            let mut zone = None;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                zone = Card {
                    id: ui.scope_id().with("score-order"), title: "Тест", meta: "studio  ·  Эфир",
                    score: Some(ScoreBadge { origin, points: Some(points), glyph: '\u{e242}', color: w::grade_color(&p, "Огонь") }),
                    viewer_mark: false, multi_select: false, duration: 12., selected: false,
                    cover: None, cover_failed: false,
                }.draw(ui, &p, rect).1;
            });
            out.textures_delta.clear();
            let label = |text: &str| out.shapes.iter().find_map(|s| {
                let egui::Shape::Text(t) = &s.shape else { return None };
                (t.galley.job.text == text).then(|| (t.galley.rect.translate(t.pos.to_vec2()), t.galley.job.sections[0].format.color, t.visual_bounding_rect()))
            }).unwrap_or_else(|| panic!("{theme} missing {text}"));
            let (source, muted, ink) = label(origin);
            let (value, accent, _) = label(&points.to_string());
            let left = *first_letter.get_or_insert(ink.left());
            assert!((ink.left() - left).abs() <= 1., "{theme} {origin} {left} {ink:?}");
            assert_ne!(muted, accent, "{theme} {origin}");
            assert!(source.right() + 4. <= value.left(), "{theme} {source:?} {value:?}");
            let right = *last_digit.get_or_insert(value.right());
            assert!((value.right() - right).abs() <= 0.5);
            let space = media_rect(rect).right() - value.right();
            assert!((16.0..=19.0).contains(&space), "{theme} {space}");
            assert!(zone.unwrap().contains_rect(source.union(value)));
        }
    }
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
        for grade in ["Огонь", "Хороший", "Средний", "Слабый"] {
            let ink = preview_ink(&p, w::grade_color(&p, grade));
            assert!(w::contrast_ratio(ink, w::glass_text_limit(&p)) >= 4.5, "{theme} {grade}");
        }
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
fn clip_title_prefers_words_without_wasting_space_in_both_library_views() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    ctx.run_ui(Default::default(), |ui| {
        for (name, first, available) in [
            ("Большая гонка — решающий поворот", "Большая гонка — реша…", "Большая гонка — реша…"),
            ("First moments of the stream", "First moments…", "First moments o…"),
            ("Секунды финиша и повтор с другой камеры", "Секунды финиша и повтор…", "Секунды финиша и повтор с…"),
            ("Highlights from the last lap of the race", "Highlights from the last lap…", "Highlights from the last lap of the…"),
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
fn clip_title_keeps_take_numbers_and_never_splits_a_grapheme() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    ctx.run_ui(Default::default(), |ui| {
        let name = "Семеи\u{306}ная эстафета 👨‍👩‍👧‍👦 и финальная попытка 178";
        for width in (0..440).step_by(2) {
            let font = w::fb(15.);
            let text = clip_title(ui.painter(), name, font.clone(), width as f32);
            let size = ui.painter().layout_no_wrap(text.clone(), font, Color32::WHITE).size().x;
            assert!(size <= width as f32, "{text} occupies {size} of {width}");
            if let Some((prefix, _)) = text.split_once('…') {
                assert!(name.grapheme_indices(true).any(|(i, _)| i == prefix.len()));
            }
            if width >= 160 { assert!(text.ends_with(" 178"), "{text}"); }
        }
    }).textures_delta.clear();
}

#[test]
fn narrow_cards_do_not_show_a_lone_ellipsis_in_place_of_the_channel_name() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    ctx.run_ui(Default::default(), |ui| {
        let paint = ui.painter();
        let font = w::f(13.);
        let name = "katerina_stream  ·  Эфир";
        for width in 55..=245 {
            let result = clip_meta(paint, name, font.clone(), width as f32);
            assert!(!result.starts_with('…') && result.ends_with("Эфир"), "{width}: {result}");
            let line = paint.layout_no_wrap(result.clone(), font.clone(), Color32::WHITE);
            assert!(line.size().x <= width as f32 + 0.5, "{width}: {result}");
            if width >= 100 { assert!(result.starts_with("ka"), "{width}: {result}"); }
            if width >= 215 { assert_eq!(result, name); }
        }
    }).textures_delta.clear();
}

#[test]
fn narrow_library_reserves_two_rows_before_repeating_the_selected_cover() {
    // Clip grid after the header, with the two-row batch toolbar open.
    for (width, batch_height, expected) in [(720., 377., 3), (900., 410., 4), (986., 458., 4)] {
        let (columns, _, height) = geometry(width);
        assert_eq!(columns, expected);
        let needs = 2. * height + ROW_GAP;
        assert!(needs <= batch_height, "{columns} columns need {needs} pt at {width}");
        let single = batch_height + w::GAP_S + w::CTL_H;
        let detail = detail_height(width, single, 6);
        assert!(detail >= 24. && needs + w::GAP_S + detail <= single);
        assert_eq!(detail_height(width, needs, 6), 0.);
        assert_eq!(detail_height(width, single, 1), super::PREVIEW_H);
        assert_eq!(detail_height(width, 810., 40), super::PREVIEW_H);
    }
}

#[test]
fn partially_clipped_card_labels_never_leave_glyphs_or_an_invisible_score_target() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let card = Rect::from_min_size(pos2(32., 16.), vec2(228., 180.));
    for theme in ["light", "glass_light", "dark", "glass_dark"] {
        let p = w::palette(theme);
        w::apply_style(&ctx, &p);
        for (inset, title, rating) in [(43., false, false), (24., true, false), (0., true, true)] {
            let mut clickable = false;
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                ui.set_clip_rect(card.with_max_y(card.bottom() - inset));
                clickable = Card {
                    id: ui.scope_id().with("clipped-card"), title: "Test", meta: "studio",
                    score: Some(ScoreBadge { origin: "Initial", points: Some(96), glyph: '\u{e242}', color: p.text }),
                    viewer_mark: false, multi_select: false, duration: 12., selected: false,
                    cover: None, cover_failed: false,
                }.draw(ui, &p, card).1.is_some();
            });
            frame.textures_delta.clear();
            let painted = |label: &str| frame.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == label)
            });
            assert_eq!(painted("Test"), title, "{theme} {inset}");
            assert_eq!(painted("Initial"), rating, "{theme} {inset}");
            assert_eq!(clickable, rating, "{theme} {inset}");
        }
    }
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
            grid(ui, Id::unique("stable-grid"), 9, available, None, |_, i, rect| {
                if i == 0 {
                    left = Some(media_rect(rect).left());
                    assert!((media_rect(rect).left() - area.left()).abs() <= 0.1);
                }
                if i == 3 {
                    assert!((area.right() - media_rect(rect).right()).abs() <= 0.1);
                }
            });
        }).textures_delta.clear();
        left.unwrap()
    };
    assert_eq!(first_card_x(610.), first_card_x(450.));
}

#[test]
fn card_grid_reserves_room_for_titles_and_stays_inside_the_viewport() {
    for viewport in (400..=3600).map(|w| w as f32 / 1.01) {
        let (cols, width, height) = geometry(viewport);
        assert!(width >= 216., "{viewport} -> {cols} × {width}");
        let used = (width + COLUMN_GAP) * cols as f32 - COLUMN_GAP;
        assert!((viewport - (used - 2. * MEDIA_INSET)).abs() < 0.01);
        assert!(((width - 8.) * 9. / 16. - (height - CAPTION)).abs() <= 0.5);
    }
}
