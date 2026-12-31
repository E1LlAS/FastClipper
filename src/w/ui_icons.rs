//! Stable icon geometry with app-owned, semantic pointer transitions. Accent changes only ink.
use egui::{Color32, Context, Id, Pos2, Ui};

/// Studio groups use +/− as disclosure markers. Do not reinterpret a
/// numeric adjustment or a name beginning with a sign as a group.
pub(super) fn disclosure(label: &str) -> Option<(bool, &str)> {
    let (open, title) = if let Some(title) = label.strip_prefix("+  ") {
        (false, title)
    } else {
        (true, label.strip_prefix("−  ")?)
    };
    let plain = title.strip_suffix(" · в клипе").or_else(|| title.strip_suffix(" · in clip")).unwrap_or(title);
    ["Личные данные", "Автокадрирование", "Удалить фон", "Разделить аудио"]
        .iter().any(|key| plain == *key || plain == crate::t(key))
        .then_some((open, title))
}

/// Keep the action's name on the button even when its visible content is
/// a single symbol. A full label from the caller always takes precedence.
pub(super) fn button_name(label: &str, kind: super::Kind) -> &str {
    crate::t(original_name(label, kind))
}

fn original_name(label: &str, kind: super::Kind) -> &str {
    match label {
        "✕" | "×" | "\u{e4f6}" if kind == super::Kind::Ghost => "Удалить",
        "✕" | "×" | "\u{e4f6}" => "Убрать",
        "‹" | "\u{e138}" => "Назад",
        "›" | "\u{e13a}" => "Дальше",
        "←" => "Предыдущая область",
        "→" => "Следующая область",
        "‹ Пик" => "Предыдущий пик",
        "Пик ›" => "Следующий пик",
        "Вид" => "Вид редактора",
        "▸" => "К фразе",
        "↑" | "\u{e08e}" => "Переместить вверх",
        "↓" | "\u{e03e}" => "Переместить вниз",
        "+" => "Увеличить",
        "−" | "\u{e32a}" => "Уменьшить",
        "\u{e3d4}" => "Добавить",
        "\u{e270}" => "Настройки",
        "\u{e1fe}" => "Ещё действия",
        "\u{e3d0}" => "Воспроизвести",
        "\u{e39e}" => "Пауза",
        "\u{e1ca}" => "Скопировать",
        "\u{e4a6}" => "Удалить",
        "\u{e136}" => "Развернуть",
        "\u{e13c}" => "Свернуть",
        _ => label,
    }
}

/// A shared optical axis for single-line captions. The text box includes
/// leading, while the full ink bounds change with descenders (e.g. «История»).
/// Sample the actual cap and lowercase glyphs at this font's current DPI.
/// egui caches the same two-letter galley across controls and frames.
pub(crate) fn label_top(p: &egui::Painter, line: &egui::Galley, y: f32) -> f32 {
    let fallback = || y - if line.mesh_bounds.is_positive() && line.mesh_bounds.is_finite() {
        line.mesh_bounds.center().y
    } else {
        line.size().y * 0.5
    };
    let [row] = line.rows.as_slice() else { return fallback() };
    let Some(first) = row.glyphs.first() else { return fallback() };
    let Some(section) = line.job.sections.first() else { return fallback() };
    let sample = p.layout_no_wrap("Нн".into(), section.format.font_id.clone(), Color32::WHITE);
    let Some(probe) = sample.rows.first() else { return fallback() };
    let [cap, lower] = probe.glyphs.as_slice() else { return fallback() };
    if cap.uv_rect.size.y <= 0. || lower.uv_rect.size.y <= 0. { return fallback(); }
    let scale = p.pixels_per_point();
    let mid = |top: f32, height: f32| (top * scale).round() / scale + height * 0.5;
    let cap_mid = mid(cap.uv_rect.offset.y, cap.uv_rect.size.y);
    let lower_mid = mid(lower.uv_rect.offset.y, lower.uv_rect.size.y);
    let axis = row.pos.y + first.pos.y + (cap_mid + lower_mid) * 0.5;
    y - axis
}

/// Optical correction for the bundled font's narrow and wide outliers.
/// The button still reserves the same slot at every scale and state.
pub(super) fn optical_size(glyph: char, size: f32) -> f32 {
    let extra = match glyph {
        '\u{e48a}' | '\u{eae2}' => 2., // narrow T and drag grip
        '\u{e2f2}' | '\u{eadc}' | '\u{ebe0}' | '\u{e8c0}' => 1., // lists and film reel
        '\u{e4d6}' => -1., // two heads span almost the full em
        _ => return size,
    };
    size + extra * (size / 17.).min(1.) * ((26. - size) * 0.25).clamp(0., 1.)
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Skin {
    pub(super) calm: bool,
}

impl Skin {
    pub(super) fn from_cfg(cfg: &crate::store::Config) -> Self {
        Self {
            calm: cfg.logo_calm,
        }
    }

    fn key() -> Id { Id::unique("fc_app_icon_skin") }

    pub(super) fn store(self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(Self::key(), self));
    }

    pub(super) fn load(ctx: &Context) -> Self {
        ctx.data(|d| d.get_temp(Self::key()).unwrap_or_default())
    }

    pub(super) fn with_hover_policy<R>(ui: &mut Ui, static_icons: bool, draw: impl FnOnce(&mut Ui) -> R) -> R {
        let ctx = ui.ctx().clone();
        let key = Id::unique("fc_static_icon_region");
        let previous = ctx.data_mut(|d| {
            let previous = d.get_temp::<bool>(key).unwrap_or_default();
            d.insert_temp(key, static_icons);
            previous
        });
        let result = draw(ui);
        ctx.data_mut(|d| d.insert_temp(key, previous));
        result
    }

    pub(super) fn hover(self, ui: &Ui, hovered: bool) -> bool {
        hovered && !self.calm && ui.is_enabled() && super::motion(ui)
            && !ui.ctx().data(|d| d.get_temp::<bool>(Id::unique("fc_static_icon_region")).unwrap_or_default())
    }

    pub(super) fn help_outline(self, ui: &Ui, at: Pos2, size: f32, ink: Color32) {
        super::symbols::help_outline(ui.painter(), at, size, ink);
    }

    pub(super) fn help_mark(self, ui: &Ui, at: Pos2, size: f32, ink: Color32, phase: f32) {
        super::symbols::help_mark(ui.painter(), at, size, ink, phase);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::w::{self, Kind};
    use ab_glyph::{Font, FontRef};
    use egui::{Rect, pos2};

    #[test]
    fn icon_actions_are_animated_in_every_material_without_glyph_swaps() {
        let ctx = Context::default();
        let font = FontRef::try_from_slice(include_bytes!("../../assets/Phosphor.ttf")).unwrap();
        let labels = [
            "Клипы", "Записи", "Рабочий стол", "Видео", "Редактор", "История",
            "Карточки", "Список", "Отбор", "Выбрать все", "Шаблон и экспорт", "Режиссёр", "Найти моменты",
            "Рамки", "Надписи", "Субтитры", "Медиа", "Фоновое видео", "Картинка", "Размытие",
            "Сохранение", "Эфир", "Внешний вид", "Нейросети", "Программа", "Нагрузка",
            "Хранилище", "OBS Studio", "Горячие клавиши", "Подключить", "Отключить", "Настройки",
        ];
        let base = labels.map(|label| w::icon_for(label).unwrap());
        for (i, glyph) in base.iter().copied().enumerate() {
            assert_ne!(font.glyph_id(glyph).0, 0, "{}", labels[i]);
            assert!(!base[..i].contains(&glyph), "{}", labels[i]);
        }
        for theme in ["glass_dark", "light", "glass_light", "dark", "ny", "ny_dark", "oled"] {
            let p = w::palette(theme);
            w::apply_style(&ctx, &p);
            w::sync_icon_skin(&ctx, &crate::store::Config::default());
            ctx.run_ui(Default::default(),|ui| {
                for &c in &base {
                    for phase in [0.,0.35,1.] {
                        let at=pos2(32.,32.);
                        let ink=Color32::WHITE;
                        let drawn=w::symbols::paint(ui.painter(),at,17.,ink,c,phase);
                        assert!(drawn,"{theme}: {c:?}");
                    }
                }
            }).textures_delta.clear();
        }
    }

    #[test]
    fn unrelated_actions_do_not_share_symbols_in_the_same_view() {
        let font = FontRef::try_from_slice(include_bytes!("../../assets/Phosphor.ttf")).unwrap();
        for row in [
            ["Продолжить монтаж","Смотреть","Продолжить проект"],
            ["Очередь","Расшифровки","Журнал"],
            ["Рабочий стол","В папке","Папка"],
            ["К монтажу","В окно","Вид"],
        ] {
            let codes = row.map(|label| w::icon_for(label).unwrap());
            for (i,c) in codes.iter().enumerate() {
                assert_ne!(font.glyph_id(*c).0,0,"{}",row[i]);
                assert!(!codes[..i].contains(c),"{}",row[i]);
            }
        }
        assert_eq!(w::icon_for("Продолжить"), w::icon_for("Смотреть"));
        assert_eq!(w::icon_for("Рабочий стол"),Some('\u{e560}'));
        assert_eq!(w::icon_for("Редактор"),Some('\u{e3b4}'));
    }

    #[test]
    fn share_copy_buttons_keep_the_same_icon() {
        for action in ["Скопировать название", "Скопировать описание", "Скопировать подпись целиком"] {
            assert_eq!(w::icon_parts(action).0, Some('\u{e1ca}'), "{action}");
        }
    }

    #[test]
    fn compact_buttons_keep_spoken_actions_instead_of_symbols() {
        for label in ["✕", "×", "‹", "›", "‹ Пик", "Пик ›", "▸", "←", "→", "↑", "↓", "+", "−"] {
            assert_ne!(button_name(label, Kind::Soft), label);
        }
        for action in ["Выбрать все", "Показать в папке", "На стол", "Скопировать описание"] {
            assert_eq!(button_name(action, Kind::Soft), action);
        }
        assert_eq!(button_name("✕", Kind::Ghost), "Удалить");
        assert_ne!(button_name("‹", Kind::Soft), button_name("›", Kind::Soft));
    }

    #[test]
    fn editor_groups_and_audio_actions_fit_their_original_rows() {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let font = FontRef::try_from_slice(include_bytes!("../../assets/Phosphor.ttf")).unwrap();
        let actions = ["Убрать звук", "Вернуть звук", "Запикать", "Добавить аудио", "Настроить аудио"];
        for action in actions {
            assert_ne!(font.glyph_id(w::icon_for(action).unwrap()).0, 0, "{action}");
            assert_eq!(button_name(action, Kind::Soft), action);
        }
        assert_ne!(w::icon_for("Сохранить как шаблон"), w::icon_for("Шаблон и экспорт"));
        assert_eq!(disclosure("+  2 с"), None);
        assert_eq!(disclosure("−"), None);
        let title = "Автокадрирование · в клипе";
        assert_eq!(w::icon_parts(&format!("+  {title}")), (Some('\u{e13a}'), title));
        assert_eq!(w::icon_parts(&format!("−  {title}")), (Some('\u{e136}'), title));
        for scale in [1., 1.25, 1.5, 2.] {
            let mut raw = egui::RawInput::default();
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
            let mut widths = [0.; 3];
            ctx.run_ui(raw, |ui| {
                let width = |name: &str| w::button_width(ui, name);
                widths[0] = width("Убрать звук") + width("Запикать") + width("Настроить аудио")
                    + 2. * ui.spacing().item_spacing.x;
                widths[1] = width(&format!("+  {title}"));
                widths[2] = width(&format!("−  {title}"));
            }).textures_delta.clear();
            assert!(widths[0] <= 440., "audio at {scale}: {widths:?}");
            assert!(widths[1] <= 270., "group at {scale}: {widths:?}");
            assert_eq!(widths[1], widths[2]);
        }
    }

    #[test]
    fn small_icons_and_labels_keep_their_centres_at_windows_scales() {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let at = pos2(170., 44.);
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let mut baseline_px = None;
            for label in ["Клипы", "Записи", "Рабочий стол", "Видео", "Редактор", "История",
                          "Список", "Карточки", "Найти моменты", "Режиссёр"] {
                let mut raw = egui::RawInput::default();
                raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
                let mut reference = 0.;
                let mut out = ctx.run_ui(raw, |ui| {
                    // Measure independent rasterized glyphs, without including
                    // accents and tails specific to each caption.
                    let middle = |s: &str| {
                        let g = ui.painter().layout_no_wrap(s.into(), w::fb(w::T_TEXT), Color32::WHITE);
                        g.mesh_bounds.center().y - g.rows[0].glyphs[0].pos.y
                    };
                    reference = (middle("Н") + middle("н")) * 0.5;
                    w::paint_content_with_icon(
                        ui, at, label, w::fb(w::T_TEXT), Color32::WHITE, Color32::WHITE, None,
                    );
                });
                out.textures_delta.clear();
                assert!((out.pixels_per_point - scale).abs() < 0.001);
                let visible = |s: &str| out.shapes.iter().find_map(|part| match &part.shape {
                    egui::Shape::Text(t) if t.galley.job.text == s => Some(t.visual_bounding_rect()),
                    _ => None,
                }).unwrap();
                let icon = out.shapes.iter().filter_map(|s| match &s.shape {
                    egui::Shape::Circle(_) | egui::Shape::LineSegment{..} | egui::Shape::Path(_)
                        => Some(s.shape.visual_bounding_rect()),
                    _ => None,
                }).fold(Rect::NOTHING,Rect::union);
                let text = visible(label);
                assert!(icon.width() > 5. && icon.height() > 5., "{label} {scale}");
                assert!(text.left() - icon.right() >= 4., "{label} {scale}");
                let baseline = out.shapes.iter().find_map(|part| match &part.shape {
                    egui::Shape::Text(t) if t.galley.job.text == label => {
                        let row = &t.galley.rows[0];
                        Some(t.pos.y + row.pos.y + row.glyphs[0].pos.y)
                    }
                    _ => None,
                }).unwrap();
                let px = (baseline * scale).round();
                assert_eq!(*baseline_px.get_or_insert(px), px, "{label} {scale}");
                assert!((px + reference * scale - at.y * scale).abs() <= 0.51, "{label} {scale}");
                assert!((icon.center().y - at.y).abs() < 0.75, "{label} {scale}");
            }
        }
    }

    #[test]
    fn changing_accent_has_no_effect_on_resting_or_hovered_icon_geometry() {
        let tones = [("", ""), ("azure", "529ef4"), ("fuchsia", "d76abe"),
            ("indigo", "1d49a7"), ("spectrum", "ffc000"), ("mono", "000000"),
            ("scarlet", "f10200"), ("honey", "e6cb57"), ("lime", "bcce61"), ("", "15aa86")];
        for theme in ["dark", "light", "glass_light", "glass_dark", "ny", "ny_dark", "oled"] {
            for calm in [false, true] {
                let mut cfg = crate::store::Config { theme: theme.into(), logo_calm: calm, ..Default::default() };
                let expected = Skin::from_cfg(&cfg);
                for (id, value) in tones {
                    cfg.accent_preset = id.into();
                    cfg.accent = value.into();
                    let actual = Skin::from_cfg(&cfg);
                    assert!(actual == expected, "{theme} {id} {value}");
                    assert_eq!(actual.calm,calm);
                }
            }
        }
    }
}
