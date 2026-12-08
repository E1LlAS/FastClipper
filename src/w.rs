//! Тема, шрифты и свои виджеты с плавной анимацией: кнопки, переключатели, сегменты, поля.
use egui::{
    epaint::text::{FontTweak, VariationCoords},
    pos2, vec2, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub side: Color32,
    pub card: Color32,
    pub field: Color32,
    pub soft: Color32,
    pub soft_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub sel: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub ok: Color32,
    pub live: Color32,
    pub idle: Color32,
    pub stripe: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn palette(theme: &str) -> Pal {
    match theme {
        "light" => Pal {
            dark: false,
            bg: hex(0xf3f3f6),
            side: hex(0xffffff),
            card: hex(0xffffff),
            field: hex(0xf0f0f4),
            soft: hex(0xe9e9ef),
            soft_hover: hex(0xdcdce4),
            border: hex(0xe1e1e8),
            text: hex(0x18181b),
            muted: hex(0x6c6c78),
            accent: hex(0x9146ff),
            accent_hover: hex(0x7a2fe6),
            on_accent: hex(0xffffff),
            sel: hex(0xe2d4ff),
            danger: hex(0xd64545),
            danger_soft: hex(0xfbe4e4),
            ok: hex(0x1f9d5b),
            live: hex(0xe53935),
            idle: hex(0xb5b5c0),
            stripe: hex(0xf6f6f9),
        },
        "oled" => Pal {
            dark: true,
            bg: hex(0x000000),
            side: hex(0x000000),
            card: hex(0x08080a),
            field: hex(0x121215),
            soft: hex(0x17171b),
            soft_hover: hex(0x232329),
            border: hex(0x1d1d22),
            text: hex(0xf2f2f4),
            muted: hex(0x93939e),
            accent: hex(0x9146ff),
            accent_hover: hex(0xa66bff),
            on_accent: hex(0xffffff),
            sel: hex(0x3a2470),
            danger: hex(0xff6b6b),
            danger_soft: hex(0x2e1417),
            ok: hex(0x4cc38a),
            live: hex(0xff4d4d),
            idle: hex(0x44444c),
            stripe: hex(0x0d0d10),
        },
        _ => Pal {
            dark: true,
            bg: hex(0x18181b),
            side: hex(0x1f1f23),
            card: hex(0x232329),
            field: hex(0x2b2b32),
            soft: hex(0x32323a),
            soft_hover: hex(0x3f3f48),
            border: hex(0x34343c),
            text: hex(0xefeff1),
            muted: hex(0xa3a3ae),
            accent: hex(0x9146ff),
            accent_hover: hex(0xa66bff),
            on_accent: hex(0xffffff),
            sel: hex(0x4a2f86),
            danger: hex(0xff6b6b),
            danger_soft: hex(0x4a2326),
            ok: hex(0x4cc38a),
            live: hex(0xff4d4d),
            idle: hex(0x5c5c66),
            stripe: hex(0x27272e),
        },
    }
}

pub fn grade_color(p: &Pal, g: &str) -> Color32 {
    match (g, p.dark) {
        ("Огонь", true) => hex(0xff7a45),
        ("Огонь", false) => hex(0xd9480f),
        ("Хороший", true) => hex(0x4cc38a),
        ("Хороший", false) => hex(0x1f9d5b),
        ("Средний", true) => hex(0xe0b34d),
        ("Средний", false) => hex(0xb7791f),
        _ => hex(0x8a8f98),
    }
}

pub fn grade_icon(g: &str) -> &'static str {
    match g {
        "Огонь" => "\u{e242}",
        "Хороший" => "\u{e48e}",
        "Средний" => "\u{e43a}",
        _ => "\u{e330}",
    }
}

/// Линейные иконки Phosphor (MIT, assets/Phosphor.ttf) для кнопок, вкладок и сегментов по их подписи.
pub fn icon_for(text: &str) -> Option<char> {
    let c = match text.trim_end_matches('…') {
        // вкладки и разделы
        "Клипы" => '\u{eae0}',
        "Редактор" => '\u{e3b4}',
        "Записи" | "Показать записи" => '\u{e792}',
        "YouTube" => '\u{e4fc}',
        "Фильмы" => '\u{e8c2}',
        "Настройки" => '\u{e270}',
        "База стримеров" => '\u{e1de}',
        "Журнал" => '\u{e34e}',
        "Рамки" => '\u{e626}',
        "Надписи" => '\u{e48a}',
        "Субтитры" => '\u{e1a8}',
        "Баннер" => '\u{e622}',
        "СДВГ-видео" => '\u{e5a2}',
        "Обычные" => '\u{e792}',
        "Отредактированные" => '\u{e3b4}',
        "Все вместе" => '\u{e464}',
        "Найти ролик" => '\u{e30c}',
        "Клипы зрителей" => '\u{e4d6}',
        // действия
        "Стоп" | "Остановить" => '\u{e46c}',
        "Добавить" | "Добавить в слежение" => '\u{e3d4}',
        "Выбрать все" => '\u{e746}',
        "Очистить все" | "Убрать все" => '\u{ec54}',
        "Открыть" | "Смотреть" => '\u{e3d0}',
        "Сохранить клип" => '\u{e248}',
        "Показать в папке сохранённый клип" => '\u{e256}',
        "Добавить стримеров в онлайне" => '\u{e0f2}',
        "Пауза" => '\u{e39e}',
        "В папке" | "Открыть папку" => '\u{e256}',
        "Папка" | "Папка шрифтов" => '\u{e24a}',
        "Источник" => '\u{e5de}',
        "Описание" => '\u{e0a8}',
        "Удалить" | "Убрать рамку" => '\u{e4a6}',
        "Отмена" => '\u{e4f6}',
        "Сохранить" => '\u{e248}',
        "Сохранить как пресет" => '\u{e0ea}',
        "Поставить" | "Выбрать" => '\u{e182}',
        "Разобрать по ссылке" => '\u{e2e2}',
        "Найти" => '\u{e30c}',
        "Показать, где чат" => '\u{e178}',
        "Файл" | "Свой файл" => '\u{e236}',
        "Найти моменты" => '\u{e6a2}',
        "Вставить" => '\u{e196}',
        "Подключить" => '\u{e946}',
        "Отключить" => '\u{eb56}',
        "Обновить" | "Обновить базу" => '\u{e094}',
        "Начало здесь" => '\u{e062}',
        "Конец здесь" => '\u{e064}',
        "Сбросить рамки" => '\u{e038}',
        "Добавить рамку" => '\u{e626}',
        "По центру" => '\u{e50a}',
        "Здесь" | "Там, где сейчас кадр" => '\u{e1d6}',
        "Показать" => '\u{e220}',
        "Склеить со следующей" => '\u{e2e6}',
        "Вшить" => '\u{e1a4}',
        "Скопировать" => '\u{e1ca}',
        "Добавить шрифт" => '\u{e6ee}',
        "Добавить картинку" => '\u{e2ca}',
        _ => return None,
    };
    Some(c)
}

/// Подпись с иконкой: одиночные знаки (✕ ▸ − +) меняются на иконку, у слов иконка встаёт слева.
pub fn with_icon(text: &str) -> String {
    match text {
        "✕" => "\u{e4f6}".into(),
        "▸" => "\u{e13a}".into(),
        "−" => "\u{e32a}".into(),
        "+" => "\u{e3d4}".into(),
        _ => match icon_for(text) {
            Some(c) => format!("{c}  {text}"),
            None => text.to_string(),
        },
    }
}

/// Bahnschrift: полужирный для текста, жирный для заголовков и кнопок. Эмодзи — из Segoe UI Emoji.
pub fn setup_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let dir = crate::paint::fonts_dir();
    let mut prop = vec![];
    let mut bold = vec![];
    if let Ok(b) = std::fs::read(dir.join("SegUIVar.ttf")) {
        // Segoe UI Variable: обычный текст — 400, кнопки, вкладки и заголовки — 600
        let b: egui::epaint::text::Blob = Arc::new(b);
        for (name, wght) in [("ui", 400.0), ("ui_bold", 600.0)] {
            let fd = FontData::from_blob(b.clone(), 0).tweak(FontTweak { coords: VariationCoords::new([(b"wght", wght), (b"opsz", 10.5)]), ..Default::default() });
            defs.font_data.insert(name.into(), Arc::new(fd));
        }
        prop.push("ui".to_string());
        bold.push("ui_bold".to_string());
    } else if let Ok(b) = std::fs::read(dir.join("bahnschrift.ttf")) {
        let b: egui::epaint::text::Blob = Arc::new(b);
        for (name, wght) in [("bahn", 600.0), ("bahn_bold", 700.0)] {
            let fd = FontData::from_blob(b.clone(), 0).tweak(FontTweak { coords: VariationCoords::new([(b"wght", wght)]), ..Default::default() });
            defs.font_data.insert(name.into(), Arc::new(fd));
        }
        prop.push("bahn".to_string());
        bold.push("bahn_bold".to_string());
    } else if let Ok(b) = std::fs::read(dir.join("segoeuib.ttf")) {
        defs.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(b)));
        prop.push("segoe".into());
        bold.push("segoe".into());
    }
    if let Ok(b) = std::fs::read(dir.join("seguiemj.ttf")) {
        defs.font_data.insert("emoji".into(), Arc::new(FontData::from_owned(b)));
        prop.push("emoji".into());
        bold.push("emoji".into());
    }
    if let Ok(b) = std::fs::read(dir.join("seguisym.ttf")) {
        defs.font_data.insert("sym".into(), Arc::new(FontData::from_owned(b)));
        prop.push("sym".into());
        bold.push("sym".into());
    }
    // иконки Phosphor лежат в личной зоне Юникода. Ставим их первыми: в Segoe UI Symbol и Emoji
    // в той же зоне свои значки, и они перебивали бы иконки. Буквы в Phosphor нет, текст идёт дальше.
    let icons = FontData::from_static(include_bytes!("../assets/Phosphor.ttf")).tweak(FontTweak { y_offset_factor: 0.06, ..Default::default() });
    defs.font_data.insert("icons".into(), Arc::new(icons));
    prop.insert(0, "icons".into());
    bold.insert(0, "icons".into());
    let base = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let f = defs.families.entry(FontFamily::Proportional).or_default();
    *f = prop.iter().cloned().chain(base.iter().cloned()).collect();
    defs.families.insert(FontFamily::Name("bold".into()), bold.into_iter().chain(base).collect());
    if let Ok(b) = std::fs::read(dir.join("consola.ttf")) {
        defs.font_data.insert("mono".into(), Arc::new(FontData::from_owned(b)));
        defs.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    }
    ctx.set_fonts(defs);
}

pub fn f(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn fb(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply_style(ctx: &egui::Context, p: &Pal) {
    ctx.all_styles_mut(|s| {
        s.visuals = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let v = &mut s.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.extreme_bg_color = p.field;
        v.faint_bg_color = p.stripe;
        v.override_text_color = Some(p.text);
        v.selection.bg_fill = p.accent.gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        v.hyperlink_color = p.accent;
        v.window_corner_radius = CornerRadius::same(14);
        v.window_stroke = Stroke::new(1.0, p.border);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(8);
            w.fg_stroke = Stroke::new(1.0, p.text);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        v.widgets.inactive.bg_fill = p.soft;
        v.widgets.inactive.weak_bg_fill = p.soft;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.bg_fill = p.soft_hover;
        v.widgets.hovered.weak_bg_fill = p.soft_hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.6));
        v.widgets.active.bg_fill = p.accent;
        v.widgets.active.weak_bg_fill = p.accent;
        v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.slider_width = 160.0;
        s.animation_time = 0.18;
        s.text_styles.insert(egui::TextStyle::Body, f(14.0));
        s.text_styles.insert(egui::TextStyle::Button, fb(14.0));
        s.text_styles.insert(egui::TextStyle::Small, f(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, fb(20.0));
        s.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(13.0));
    });
}

pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Accent,
    Soft,
    Danger,
    Ghost,
}

/// Кнопка с плавной подсветкой при наведении и лёгким нажатием.
pub fn button(ui: &mut Ui, p: &Pal, text: &str, kind: Kind) -> Response {
    button_sized(ui, p, text, kind, 0.0)
}

pub fn button_sized(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, min_w: f32) -> Response {
    let font = fb(13.5);
    let galley = ui.painter().layout_no_wrap(with_icon(text), font, p.text);
    let size = vec2((galley.size().x + 26.0).max(min_w), 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_button(ui, p, rect, &resp, text, kind, true);
    resp
}

pub fn paint_button(ui: &Ui, p: &Pal, rect: Rect, resp: &Response, text: &str, kind: Kind, enabled: bool) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let h = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered() && enabled, 0.12);
    let down = ui.ctx().animate_bool_with_time(resp.id.with("d"), resp.is_pointer_button_down_on(), 0.08);
    let (bg, bg_h, fg) = match kind {
        Kind::Accent => (p.accent, p.accent_hover, p.on_accent),
        Kind::Soft => (p.soft, p.soft_hover, p.text),
        Kind::Danger => (p.danger_soft, lerp(p.danger_soft, p.danger, 0.25), p.danger),
        Kind::Ghost => (Color32::TRANSPARENT, p.danger_soft, p.danger),
    };
    let r = rect.shrink(down * 1.2);
    let fill = lerp(bg, bg_h, h);
    ui.painter().rect_filled(r, CornerRadius::same(9), if enabled { fill } else { fill.gamma_multiply(0.5) });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, with_icon(text), fb(13.5), if enabled { fg } else { fg.gamma_multiply(0.5) });
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Сегменты с плашкой, которая плавно переезжает к выбранному. Возвращает true, если выбор сменился.
pub fn seg(ui: &mut Ui, p: &Pal, id: impl std::hash::Hash + std::fmt::Debug, items: &[&str], cur: &mut usize) -> bool {
    let font = fb(13.0);
    let items: Vec<String> = items.iter().map(|t| with_icon(t)).collect();
    let widths: Vec<f32> = items.iter().map(|t| ui.painter().layout_no_wrap(t.clone(), font.clone(), p.text).size().x + 24.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 32.0), Sense::hover());
    let id = Id::unique(("seg", id));
    let mut changed = false;
    let mut x = rect.left() + 3.0;
    let mut boxes = vec![];
    for (i, w) in widths.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(*w, rect.height() - 6.0));
        let resp = ui.interact(r, id.with(i), Sense::click());
        if resp.clicked() && *cur != i {
            *cur = i;
            changed = true;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        boxes.push((r, resp));
        x += w;
    }
    let c = (*cur).min(items.len().saturating_sub(1));
    // Плашка тянется: ближний к цели край едет быстро, дальний догоняет. Ширина не «надувается».
    let ctx = ui.ctx().clone();
    let (tl, tr) = (boxes[c].0.left(), boxes[c].0.right());
    let prev_l = ctx.data(|d| d.get_temp::<f32>(id.with("tl"))).unwrap_or(tl);
    // направление запоминается при смене цели и держится, пока плашка едет
    let mut right = ctx.data(|d| d.get_temp::<bool>(id.with("dir"))).unwrap_or(true);
    if (tl - prev_l).abs() > 0.5 {
        right = tl > prev_l;
        ctx.data_mut(|d| d.insert_temp(id.with("dir"), right));
    }
    let (fast, slow) = (0.16, 0.30);
    let l = ctx.animate_value_with_time(id.with("l"), tl, if right { slow } else { fast });
    let r_ = ctx.animate_value_with_time(id.with("r"), tr, if right { fast } else { slow });
    ctx.data_mut(|d| d.insert_temp(id.with("tl"), tl));
    let pnt = ui.painter();
    pnt.rect_filled(rect, CornerRadius::same(10), p.soft);
    let pill = Rect::from_min_max(pos2(l.min(r_ - 8.0), rect.top() + 3.0), pos2(r_.max(l + 8.0), rect.bottom() - 3.0));
    pnt.rect_filled(pill, CornerRadius::same(8), if p.dark { p.accent } else { p.sel });
    for (i, (r, resp)) in boxes.iter().enumerate() {
        let hv = ui.ctx().animate_bool_with_time(resp.id.with("hv"), resp.hovered() && i != c, 0.12);
        if hv > 0.0 {
            pnt.rect_filled(*r, CornerRadius::same(8), p.soft_hover.gamma_multiply(hv * 0.7));
        }
        // цвет текста меняется только у выбранной вкладки, проезжающая плашка соседей не перекрашивает
        let on = ui.ctx().animate_bool_with_time(resp.id.with("on"), i == c, 0.2);
        let col = if p.dark { lerp(p.text, p.on_accent, on) } else { p.text };
        pnt.text(r.center(), Align2::CENTER_CENTER, &items[i], font.clone(), col);
    }
    changed
}

/// Переключатель с плавно едущим кружком.
pub fn toggle(ui: &mut Ui, p: &Pal, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.18);
    let pnt = ui.painter();
    pnt.rect_filled(rect, CornerRadius::same(11), lerp(p.soft_hover, p.accent, t));
    let cx = rect.left() + 11.0 + t * (rect.width() - 22.0);
    pnt.circle_filled(pos2(cx, rect.center().y), 8.0, if p.dark { Color32::WHITE } else { lerp(hex(0x3b3b44), Color32::WHITE, t) });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Галочка с подписью.
pub fn check(ui: &mut Ui, p: &Pal, on: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), f(13.5), p.text);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(26.0 + galley.size().x, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.15);
    let b = Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(18.0));
    let pnt = ui.painter();
    pnt.rect_filled(b, CornerRadius::same(5), lerp(p.soft_hover, p.accent, t));
    if t > 0.05 {
        let s = Stroke::new(2.2, Color32::WHITE.gamma_multiply(t));
        let (a, m, z) = (pos2(b.left() + 4.5, b.center().y), pos2(b.left() + 7.8, b.bottom() - 5.0), pos2(b.right() - 4.0, b.top() + 5.0));
        pnt.line_segment([a, m], s);
        pnt.line_segment([m, z], s);
    }
    pnt.galley(pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn input(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(egui::RichText::new(hint).color(p.muted))
            .desired_width(width)
            .margin(vec2(10.0, 7.0))
            .font(f(14.0))
            .background_color(p.field),
    )
}

pub fn label(ui: &mut Ui, p: &Pal, text: impl Into<String>, size: f32, muted: bool) -> Response {
    ui.label(egui::RichText::new(text.into()).font(f(size)).color(if muted { p.muted } else { p.text }))
}

pub fn title(ui: &mut Ui, p: &Pal, text: impl Into<String>, size: f32) -> Response {
    ui.label(egui::RichText::new(text.into()).font(fb(size)).color(p.text))
}

pub fn wrap(ui: &mut Ui, p: &Pal, text: impl Into<String>, size: f32, muted: bool) {
    ui.add(egui::Label::new(egui::RichText::new(text.into()).font(f(size)).color(if muted { p.muted } else { p.text })).wrap());
}

pub fn card(p: &Pal) -> egui::Frame {
    egui::Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(12)
}

pub fn panel(p: &Pal) -> egui::Frame {
    egui::Frame::new().fill(p.field).corner_radius(CornerRadius::same(12)).inner_margin(12)
}

pub fn slider_u32(ui: &mut Ui, v: &mut u32, lo: u32, hi: u32, suffix: &str) -> bool {
    ui.add(egui::Slider::new(v, lo..=hi).suffix(suffix)).changed()
}

/// Число с кнопками − и +: можно вписать руками.
pub fn stepper(ui: &mut Ui, p: &Pal, v: &mut f64, step: f64, lo: f64, hi: f64, dec: usize, unit: &str) -> bool {
    let mut changed = false;
    if button_sized(ui, p, "−", Kind::Soft, 32.0).clicked() {
        *v = (*v - step).clamp(lo, hi);
        changed = true;
    }
    let r = ui.add(egui::DragValue::new(v).range(lo..=hi).speed(step / 4.0).fixed_decimals(dec).suffix(unit));
    changed |= r.changed();
    if button_sized(ui, p, "+", Kind::Soft, 32.0).clicked() {
        *v = (*v + step).clamp(lo, hi);
        changed = true;
    }
    changed
}

pub fn line(ui: &mut Ui, p: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.border);
}

pub fn dot(ui: &Ui, c: egui::Pos2, r: f32, col: Color32) {
    ui.painter().circle_filled(c, r, col);
}

pub fn outline(ui: &Ui, r: Rect, col: Color32, w: f32, rad: u8) {
    ui.painter().rect_stroke(r, CornerRadius::same(rad), Stroke::new(w, col), StrokeKind::Inside);
}
