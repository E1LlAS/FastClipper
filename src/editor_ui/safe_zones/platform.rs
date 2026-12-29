//! Illustrative feed controls. These are plain paint commands, never widgets.
use super::*;
use egui::{FontId, Painter};

const WHITE: Color32 = Color32::WHITE;
const SHADE: Color32 = Color32::from_black_alpha(155);

// The app's bundled Phosphor face is first in both UI font families.
// Use its vector pictograms, not emoji whose appearance varies by system.
const SEARCH: &str = "\u{e30c}";
const NOTES: &str = "\u{e340}";
const SHARE: &str = "\u{ed52}";
const COMMENT: &str = "\u{e168}";
const HEART: &str = "\u{e2a8}";

// An open 3 × 3 grid. Shared vertices keep the shading continuous behind
// the right-hand controls, especially where they cross the caption band.
pub(super) fn scrim(pen: &Painter, frame: Rect, safe: Rect) {
    let x = [frame.left(), safe.left(), safe.right(), frame.right()];
    let y = [frame.top(), safe.top(), safe.bottom(), frame.bottom()];
    // Add independent horizontal and vertical ramps. Each quad stays
    // planar, so its two triangles have no visible diagonal on white footage.
    let opacity = [162, 82, 82, 171].map(|a| [a - 20, a, a, a + 70]);
    let mut mesh = egui::Mesh::default();
    for (row, y) in y.into_iter().enumerate() {
        for (col, x) in x.into_iter().enumerate() {
            mesh.colored_vertex(pos2(x, y), Color32::from_black_alpha(opacity[row][col]));
        }
    }
    for i in [0, 1, 2, 4, 6, 8, 9, 10] {
        mesh.add_triangle(i, i + 1, i + 5);
        mesh.add_triangle(i, i + 5, i + 4);
    }
    pen.add(mesh);
}

pub(super) fn paint(pen: &Painter, site: Platform, frame: Rect, safe: Rect) {
    // Scale like a phone on portrait footage. In a horizontal frame, height
    // limits how much space the six controls on the right can use.
    let scale = frame.width().min(frame.height() * 0.68).min(1200.);
    let top = Rect::from_min_max(frame.min, pos2(frame.right(), safe.top() - 3.));
    let right = Rect::from_min_max(pos2(safe.right() + 3., safe.top()), frame.max);
    let bottom = Rect::from_min_max(
        pos2(frame.left(), safe.bottom() + 3.),
        pos2(safe.right(), frame.bottom()),
    );
    header(&pen.with_clip_rect(top), site, top, scale);
    actions(&pen.with_clip_rect(right), site, right, scale);
    caption(&pen.with_clip_rect(bottom), site, bottom, scale);
}

// A system fallback can supply punctuation but leave the Cyrillic glyphs
// empty. Consolas and egui's bundled Hack both cover these short labels.
fn line(pen: &Painter, text: &str, font: FontId, color: Color32) -> Arc<egui::Galley> {
    let size = font.size;
    let line = pen.layout_no_wrap(text.into(), font, color);
    if !line.mesh_bounds.is_positive()
        || line
            .rows
            .iter()
            .flat_map(|r| &r.glyphs)
            .any(|g| g.chr.is_alphabetic() && g.uv_rect.size.y <= 0.)
    {
        return pen.layout_no_wrap(text.into(), FontId::monospace(size), color);
    }
    line
}

// Use actual ink bounds, including for imported UI fonts. Skip optional
// content that cannot fit instead of clipping the end of a word or icon.
fn label(
    pen: &Painter,
    area: Rect,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Option<Rect> {
    let line = line(pen, text, font, color);
    let ink = line.mesh_bounds;
    if !ink.is_finite()
        || !ink.is_positive()
        || ink.width() > area.width()
        || ink.height() > area.height()
    {
        return None;
    }
    let slot = align.align_size_within_rect(ink.size(), area);
    let origin = slot.min - ink.min.to_vec2();
    pen.galley_with_override_text_color(origin + vec2(0., 1.), line.clone(), SHADE);
    pen.galley(origin, line, color);
    Some(slot)
}

fn icon(pen: &Painter, at: Pos2, size: f32, glyph: &str) {
    label(
        pen,
        Rect::from_center_size(at, Vec2::splat(size + 2.)),
        Align2::CENTER_CENTER,
        glyph,
        w::f(size),
        WHITE,
    );
}

fn header(pen: &Painter, site: Platform, area: Rect, s: f32) {
    let size = (s * 0.08).max(14.).min(area.height());
    let y = area.center().y.min(area.top() + s * 0.095);
    let left = pos2(area.left() + s * 0.075, y);
    let right = pos2(area.right() - s * 0.075, y);
    let font = (s * 0.052).max(11.).min(area.height());
    let slot = |a, b| Rect::from_min_max(pos2(a, y - size / 2.), pos2(b, y + size / 2.));
    match site {
        Platform::TikTok => {
            icon(pen, left, size, "\u{e754}"); // live TV
            icon(pen, right, size, SEARCH);
            let x = area.center().x + s * 0.02;
            let gap = s * 0.022;
            let font = w::fb((s * 0.045).max(10.5));
            let (bounds, align) = if label(
                pen,
                slot(left.x + size, x - gap),
                Align2::RIGHT_CENTER,
                crate::t("Подписки"),
                font.clone(),
                Color32::from_white_alpha(215),
            )
            .is_some()
            {
                (slot(x + gap, right.x - size), Align2::LEFT_CENTER)
            } else {
                (slot(left.x + size, right.x - size), Align2::CENTER_CENTER)
            };
            if let Some(active) = label(pen, bounds, align, crate::t("Для вас"), font, WHITE) {
                let underline = active.center_bottom() + vec2(0., (0.014 * s).max(2.));
                let width = active.width() * 0.44;
                pen.rect_filled(
                    Rect::from_center_size(underline, vec2(width, (s * 0.006).max(1.))),
                    2,
                    WHITE,
                );
            }
        }
        Platform::Shorts => {
            icon(pen, left, size, "\u{e058}"); // back
            label(
                pen,
                slot(left.x + size * 0.84, right.x - size * 2.2),
                Align2::LEFT_CENTER,
                "Shorts",
                w::fb(font),
                WHITE,
            );
            icon(pen, right - vec2(size * 1.5, 0.), size, SEARCH);
            icon(pen, right, size, "\u{e208}"); // vertical ellipsis
        }
        Platform::Reels => {
            if let Some(r) = label(
                pen,
                slot(left.x - size * 0.42, right.x - size * 1.5),
                Align2::LEFT_CENTER,
                "Reels",
                w::fb(font),
                WHITE,
            ) {
                icon(
                    pen,
                    r.right_center() + vec2(size * 0.48, 0.),
                    size * 0.62,
                    "\u{e136}",
                );
            }
            icon(pen, right, size, "\u{e10e}"); // camera
        }
        Platform::Off => {}
    }
}

fn avatar(pen: &Painter, at: Pos2, size: f32, follow: bool) {
    let r = size * 0.5;
    pen.circle(
        at,
        r,
        Color32::from_rgb(77, 88, 106),
        Stroke::new((size * 0.05).max(1.), WHITE),
    );
    pen.circle_filled(at - vec2(0., r * 0.24), r * 0.34, WHITE);
    let shoulders = Rect::from_center_size(at + vec2(0., r * 0.45), vec2(r * 1.16, r * 0.44));
    pen.rect_filled(shoulders, (r * 0.22).round() as u8, WHITE);
    if follow {
        let c = at + vec2(0., r);
        pen.circle_filled(c, r * 0.48, Color32::from_rgb(251, 48, 85));
        for v in [Vec2::X, Vec2::Y] {
            let d = v * r * 0.25;
            pen.line_segment([c - d, c + d], Stroke::new((r * 0.12).max(1.), WHITE));
        }
    }
}

// TikTok's filled marks need to read differently from the Reels outlines.
fn tiktok(pen: &Painter, at: Pos2, size: f32, glyph: &str) {
    let point = |x, y| at + vec2(x, y) * (size / 24.);
    let circle = |x, y, r, color| pen.circle_filled(point(x, y), r * size / 24., color);
    let triangle = |a, b, c| {
        pen.add(egui::Shape::convex_polygon(
            vec![a, b, c],
            WHITE,
            Stroke::NONE,
        ))
    };
    match glyph {
        "" => avatar(pen, at, size, true),
        HEART => {
            circle(-4.6, -3., 5.7, WHITE);
            circle(4.6, -3., 5.7, WHITE);
            triangle(point(-9.8, -0.8), point(9.8, -0.8), point(0., 10.));
            triangle(point(-8., -3.2), point(8., -3.2), point(0., 3.));
        }
        "\u{e16c}" => {
            circle(0., -1., 9.4, WHITE);
            triangle(point(-7., 10.), point(-6., 4.), point(3., 5.));
            for x in [-4.5, 0., 4.5] {
                circle(x, -1., 1.24, Color32::from_gray(60));
            }
        }
        "\u{e0ea}" => {
            pen.rect_filled(
                Rect::from_min_max(point(-7.4, -9.4), point(7.4, 5.8)),
                (size * 0.076).round() as u8,
                WHITE,
            );
            for x in [-7.4, 7.4] {
                triangle(point(x, 3.), point(x, 9.8), point(-x, 1.));
            }
        }
        _ => icon(pen, at, size, glyph),
    }
}

fn actions(pen: &Painter, site: Platform, area: Rect, s: f32) {
    let items = match site {
        Platform::TikTok => [
            ("", ""),
            (HEART, "12,4K"),
            ("\u{e16c}", "218"),
            ("\u{e0ea}", "972"),
            (SHARE, "86"),
        ],
        Platform::Shorts => [
            ("\u{e48e}", crate::t("12 тыс.")),
            ("\u{e48c}", crate::t("Дизлайк")),
            (COMMENT, "218"),
            (SHARE, crate::t("Поделиться")),
            ("\u{e094}", crate::t("Ремикс")),
        ],
        Platform::Reels => [
            (HEART, "12,4K"),
            (COMMENT, "218"),
            ("\u{e3f6}", "86"),
            ("\u{e398}", "174"),
            ("\u{e1fe}", ""),
        ],
        Platform::Off => return,
    };
    let x = area.right() - (area.width() / 2.).min(s * 0.08);
    let size = (s * 0.09).max(14.).min(area.width() - 3.);
    let step = (s * 0.165).max(22.).min((area.height() - size * 2.) / 5.);
    let base = pos2(x, area.bottom() - (s * 0.084).max(size * 0.85));
    let count = (s * 0.032).max(9.5);
    for (i, (glyph, text)) in items.into_iter().enumerate() {
        let at = base - vec2(0., (5 - i) as f32 * step);
        if site == Platform::TikTok {
            tiktok(pen, at, size, glyph);
        } else {
            icon(pen, at, size, glyph);
        }
        if !text.is_empty() && step >= size + count + 2. {
            let slot = Rect::from_center_size(
                at + vec2(0., (size + count) * 0.5),
                vec2((area.right() - x) * 2. - 2., step - size - 1.),
            );
            let font = if glyph == SHARE && site == Platform::Shorts {
                (s * 0.025).max(9.5)
            } else {
                count
            };
            if label(pen, slot, Align2::CENTER_CENTER, text, w::fb(font), WHITE).is_none() && i == 0
            {
                label(pen, slot, Align2::CENTER_CENTER, "12K", w::fb(count), WHITE);
            }
        }
    }

    // Sound thumbnail, circular on TikTok and square on Shorts / Reels.
    if site == Platform::TikTok {
        pen.circle_filled(base, size * 0.56, Color32::from_gray(25));
        pen.circle_stroke(base, size * 0.44, Stroke::new(1., Color32::from_gray(80)));
    } else {
        pen.rect(
            Rect::from_center_size(base, Vec2::splat(size * 0.94)),
            (size * 0.17) as u8,
            Color32::from_gray(40),
            Stroke::new((size * 0.06).max(1.), WHITE),
            StrokeKind::Inside,
        );
    }
    icon(pen, base, size * 0.66, NOTES);
}

fn caption(pen: &Painter, site: Platform, area: Rect, s: f32) {
    let x = area.left() + s * 0.043;
    let end = area.right() - s * 0.018;
    let body = (s * 0.04).max(10.5);
    let leading = (s * 0.068).max(15.);
    let music = area.height() >= leading * 3.8;
    let bottom = area.bottom() - (s * 0.071).max(leading * 0.7);
    let y = if music { bottom - leading } else { bottom };
    let title = y - leading * 1.25;
    let row = |x, y| Rect::from_min_max(pos2(x, y - leading * 0.46), pos2(end, y + leading * 0.46));
    let mut name = x;
    if site != Platform::TikTok {
        let size = (s * 0.088).max(14.);
        avatar(pen, pos2(x + size * 0.5, title), size, false);
        name += size + s * 0.022;
    }
    let author = if site == Platform::Reels {
        crate::t("автор")
    } else {
        crate::t("@автор")
    };
    if let Some(r) = label(
        pen,
        row(name, title),
        Align2::LEFT_CENTER,
        author,
        w::fb(body * 1.05),
        WHITE,
    ) && site != Platform::TikTok
    {
        let pill = line(pen, crate::t("Подписаться"), w::fb((body * 0.84).max(9.5)), WHITE);
        let size = vec2(pill.size().x + body * 1.45, leading);
        let at = pos2(r.right() + body * 0.7 + size.x / 2., title);
        let rect = Rect::from_center_size(at, size);
        if area.contains_rect(rect)
            && pill.mesh_bounds.is_finite()
            && pill.mesh_bounds.is_positive()
            && pill.mesh_bounds.height() + 2. < size.y
        {
            let solid = site == Platform::Shorts;
            let radius = if solid { size.y / 2. } else { size.y * 0.25 };
            let fg = if solid { Color32::BLACK } else { WHITE };
            let bg = if solid {
                WHITE
            } else {
                Color32::from_black_alpha(32)
            };
            pen.rect(
                rect,
                radius as u8,
                bg,
                Stroke::new((s * 0.0025).max(1.), WHITE),
                StrokeKind::Inside,
            );
            pen.galley_with_override_text_color(at - pill.mesh_bounds.center().to_vec2(), pill, fg);
        }
    }
    if label(
        pen,
        row(x, y),
        Align2::LEFT_CENTER,
        crate::t("Описание ролика…"),
        w::f(body),
        WHITE,
    )
    .is_none()
    {
        label(
            pen,
            row(x, y),
            Align2::LEFT_CENTER,
            crate::t("Описание…"),
            w::f(body),
            WHITE,
        );
    }
    if music {
        icon(pen, pos2(x + body * 0.47, bottom), body * 1.16, NOTES);
        let area = row(x + body * 1.45, bottom);
        let font = w::f((body * 0.9).max(9.5));
        if label(
            pen,
            area,
            Align2::LEFT_CENTER,
            crate::t("Оригинальный звук"),
            font.clone(),
            WHITE,
        )
        .is_none()
        {
            label(pen, area, Align2::LEFT_CENTER, crate::t("Звук"), font, WHITE);
        }
    }
}
