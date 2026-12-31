//! Тема, шрифты и свои виджеты с плавной анимацией: кнопки, переключатели, сегменты, поля.
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
};

// ---------- дизайн-система: один набор отступов, высот и кеглей на всю программу ----------

/// Отступы: 4 / 8 / 12 / 16 / 24.
pub const GAP_XS: f32 = 4.0;
pub const GAP_S: f32 = 8.0;
pub const GAP_M: f32 = 12.0;
pub const GAP_L: f32 = 16.0;
/// Высота любого элемента управления: кнопка, поле, сегменты, список.
pub const CTL_H: f32 = 32.0;
/// Кегли: подсказка, обычный текст и кнопки, заголовок блока, заголовок окна.
pub const T_HINT: f32 = 12.5;
pub const T_TEXT: f32 = 13.5;
pub const T_HEAD: f32 = 15.0;
pub const T_TITLE: f32 = 18.0;
/// Иконка в кнопке и зазор между иконкой и подписью.
const ICON: f32 = 16.0;
const ICON_GAP: f32 = 7.0;
/// Поля кнопки слева и справа.
pub(crate) const PAD_X: f32 = 13.0;
/// Ширина колонки подписей в формах настроек.
pub const FORM_LABEL: f32 = 280.0;

pub(crate) mod accent_ui;
mod glass;
pub(crate) mod winter;
mod ui_icons;
pub(crate) use ui_icons::label_top;
mod icon_transition;
mod symbols;
mod icon_ink;
pub(crate) use glass::{glass_motion_picker, glass_card_mark, glass_progress, glass_interval, glass_pan, glass_piece};
pub(crate) use glass::{paint_glass_mascot, paint_overlay_surfaces, glass_nav, shutdown_glass, wall_picker, number, glass_group, input_group, light_action, choice_face, paint_control_surface, paint_glass_backdrop, paint_main_surface, section_frame, GlassCombo, GlassUi};

#[derive(Clone, Copy)]
pub struct Pal {
    pub glass: bool,
    pub(crate) glass_wall: glass::Wall,
    /// Optional pigment for a single group of refracting controls.
    pub(crate) glass_tint: Option<Color32>,
    pub(crate) glass_motion: glass::GlassMotion,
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
    /// Цвет квадрата лого: свой или тот же, что акцент.
    pub logo: Color32,
    pub logo_eyes: Color32,
    pub helper: crate::logo::HelperStyle,
    pub scenes: crate::store::ScenePrefs,
    /// Новогодняя тема: колпак на лого, гирлянда и снег.
    pub festive: bool,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn palette(theme: &str) -> Pal {
    let mut p = match theme {
        "glass_light" => glass::palette(false),
        "glass_dark" => glass::palette(true),
        "light" => Pal {
            glass: false,
            glass_wall: Default::default(),
            glass_tint: None,
            glass_motion: Default::default(),
            dark: false,
            bg: hex(0xf3f3f6),
            side: hex(0xffffff),
            card: hex(0xffffff),
            field: hex(0xf0f0f4),
            soft: hex(0xe9e9ef),
            soft_hover: hex(0xdcdce4),
            border: hex(0xe1e1e8),
            text: hex(0x18181b),
            muted: hex(0x60606f),
            accent: hex(0x9146ff),
            accent_hover: hex(0x7a2fe6),
            on_accent: hex(0xffffff),
            sel: hex(0xe2d4ff),
            danger: hex(0xc53030),
            danger_soft: hex(0xfbe4e4),
            ok: hex(0x1f9d5b),
            live: hex(0xe53935),
            idle: hex(0xb5b5c0),
            stripe: hex(0xf6f6f9),
            logo: hex(0x9146ff),
            logo_eyes: Color32::WHITE,
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: false,
        },
        // временная: видна в списке тем только с 1 декабря по 14 января
        "ny" => Pal {
            glass: false,
            glass_wall: Default::default(),
            glass_tint: None,
            glass_motion: Default::default(),
            dark: false,
            bg: hex(0xd3e4e3),
            side: hex(0xe2ede9),
            card: hex(0xfbfdfc),
            field: hex(0xf1f6f4),
            soft: hex(0xe0ede8),
            soft_hover: hex(0xc9e2d9),
            border: hex(0xc0d4cd),
            text: hex(0x102d28),
            muted: hex(0x486057),
            accent: hex(0x146048),
            accent_hover: hex(0x0d4c38),
            on_accent: hex(0xffffff),
            sel: hex(0xd7ece6),
            danger: hex(0xa82332),
            danger_soft: hex(0xf8dedb),
            ok: hex(0x176849),
            live: hex(0xd33038),
            idle: hex(0x82958a),
            stripe: hex(0xf1f7f4),
            logo: hex(0x146048),
            logo_eyes: Color32::WHITE,
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: true,
        },
        "ny_dark" => Pal {
            glass: false,
            glass_wall: Default::default(),
            glass_tint: None,
            glass_motion: Default::default(),
            dark: true,
            bg: hex(0x0c1516),
            side: hex(0x101c1d),
            card: hex(0x142324),
            field: hex(0x0b1718),
            soft: hex(0x213736),
            soft_hover: hex(0x2d4845),
            border: hex(0x2b4444),
            text: hex(0xf4f8f6),
            muted: hex(0xacc4c1),
            accent: hex(0xf3cc89),
            accent_hover: hex(0xffdfab),
            on_accent: hex(0x201904),
            sel: hex(0x394433),
            danger: hex(0xff8890),
            danger_soft: hex(0x4c2025),
            ok: hex(0x75deb3),
            live: hex(0xff6868),
            idle: hex(0x789588),
            stripe: hex(0x192c2c),
            logo: hex(0xf3cc89),
            logo_eyes: hex(0x142324),
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: true,
        },
        "oled" => Pal {
            glass: false,
            glass_wall: Default::default(),
            glass_tint: None,
            glass_motion: Default::default(),
            dark: true,
            bg: hex(0x000000),
            side: hex(0x000000),
            card: hex(0x08080a),
            field: hex(0x121215),
            soft: hex(0x17171b),
            soft_hover: hex(0x232329),
            border: hex(0x26262c),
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
            logo: hex(0x9146ff),
            logo_eyes: Color32::WHITE,
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: false,
        },
        _ => Pal {
            glass: false,
            glass_wall: Default::default(),
            glass_tint: None,
            glass_motion: Default::default(),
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
            logo: hex(0x9146ff),
            logo_eyes: Color32::WHITE,
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: false,
        },
    };
    tune_button_contrast(&mut p);
    p
}

/// Идёт ли новогодний сезон: с 1 декабря по 14 января. Вне сезона новогодней темы в списке нет.
pub fn ny_season() -> bool {
    use chrono::Datelike;
    let d = chrono::Local::now();
    d.month() == 12 || (d.month() == 1 && d.day() <= 14)
}

/// Темы, доступные сейчас: (ключ, название).
pub fn themes() -> Vec<(&'static str, &'static str)> {
    let mut v = vec![
        ("light", "Светлая"), ("dark", "Тёмная"), ("oled", "OLED"),
        ("glass_dark", "Liquid Glass"),
    ];
    if ny_season() {
        v.push(("ny", "Снежное утро"));
        v.push(("ny_dark", "Хвойная ночь"));
    }
    v
}

fn theme_picker_key(theme: &str) -> &str {
    if theme == "glass_light" { "glass_dark" } else { theme }
}

fn pick_theme<'a>(key:&'a str, previous:&str) -> &'a str {
    if key=="glass_dark" && !palette(previous).dark { "glass_light" } else { key }
}

/// The welcome dialog and Appearance share the same previews and hit targets.
/// Measure the selected (bold) labels too so a click never changes the grid.
pub(crate) fn theme_picker(ui: &mut Ui, p: &Pal, current: &str) -> Option<&'static str> {
    let options = themes();
    let selected = theme_picker_key(current);
    let compact = ui.available_width() < 119. * options.len() as f32 - 10.;
    let gap = if compact { 8. } else { 10. };
    let font = if compact { 12. } else { T_TEXT };
    let min_width = options.iter().map(|(_, label)| {
        let label = crate::t(label);
        [f(font), fb(font)].into_iter().map(|font| {
            ui.painter().layout_no_wrap(label.into(), font, p.text).size().x.ceil() + 2.
        }).fold(0., f32::max)
    }).fold(if compact { 82. } else { 109. }, f32::max);
    let room = ((ui.available_width() + gap) / (min_width + gap)).floor().max(1.) as usize;
    let rows = options.len().div_ceil(room);
    let columns = options.len().div_ceil(rows);
    let width = ((ui.available_width() + gap) / columns as f32 - gap).floor().clamp(1., 160.);
    let height = (width * 0.56).clamp(46., 73.);
    let mut choice = None;
    for row in 0..rows {
      ui.horizontal(|ui|{
        ui.spacing_mut().item_spacing.x=gap;
        let count = (options.len() - row * columns).min(columns);
        let used = (width + gap) * count as f32 - gap;
        ui.add_space(((ui.available_width() - used) * 0.5).max(0.));
        for &(key, name) in options.iter().skip(row * columns).take(columns) {
            let name = crate::t(name);
            let on = key == selected;
            let target = pick_theme(key, current);
            let sample = palette(target);
            let skin=if on {p}else{&sample};
            let (r,resp)=ui.allocate_exact_size(vec2(width,height+24.),Sense::click());
            resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),on,name));
            let pane=Rect::from_min_size(r.min,vec2(width,height));
            let paint=ui.painter();
            let hover=if ui_icons::Skin::load(ui.ctx()).hover(ui,true) {ui.ctx().animate_bool_with_time(resp.id.with("tile"),resp.hovered(),0.12)}else{if resp.hovered(){1.}else{0.}};
            let edge=if p.glass {p.text}else{legible_ink(p.accent,p.card)};
            let ink=if on {p.text}else{p.muted};
            if !skin.glass {
                paint.rect_filled(pane,10,skin.bg);
                inset(ui,p,pane,9,press_depth(ui,&resp));
            }
            let canvas=pane.shrink(if width < 110. { 6. } else { 8. });
            let tile=|x:f32,y:f32,w:f32,h:f32,c:Color32|{
                let pt=canvas.min+vec2(canvas.width()*x,canvas.height()*y);
                paint.rect_filled(Rect::from_min_size(pt,vec2(w*canvas.width(),h*canvas.height())),3,c);
            };
            if skin.glass {
                glass::preview(ui,skin,p.glass_wall,pane.shrink(1.),&resp);
            } else {
            let low=lerp(skin.bg,skin.text,0.12);
            let mid=lerp(skin.bg,skin.text,0.31);
            tile(0.,0.,1.,0.13,low);
            tile(0.33,0.,0.19,0.13,skin.accent);
            tile(0.,0.21,0.61,0.52,low);
            tile(0.65,0.21,0.35,0.52,low);
            tile(0.67,0.26,0.30,0.07,mid);
            tile(0.67,0.4,0.19,0.07,mid);
            tile(0.,0.82,0.42,0.15,skin.accent);
            tile(0.45,0.82,0.55,0.15,mid);
            }
            paint.rect_stroke(pane,10,Stroke::new(if on {1.8}else{1.},if on {edge}else{p.text.gamma_multiply(0.16+0.38*hover)}),StrokeKind::Inside);
            if resp.has_focus(){paint.rect_stroke(pane.expand(3.),12,Stroke::new(1.5,p.text),StrokeKind::Outside);}
            paint.text(r.center_bottom()-vec2(0.,11.),Align2::CENTER_CENTER,name,if on{fb(font)}else{f(font)},ink);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                choice = Some(target);
            }
        }
      });
    }
    choice
}

#[cfg(test)]
#[test]
fn theme_previews_are_clickable_in_both_languages() {
    use crate::i18n::{self, Language};
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Shape};
    for (language, current, expected) in [
        (Language::Ru, "oled", "glass_dark"),
        (Language::En, "light", "glass_light"),
    ] {
        i18n::set(language);
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let p = palette(current);
        apply_style(&ctx, &p);
        let frame = |events| {
            let input = RawInput {
                focused: true,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 400.))),
                events,
                ..Default::default()
            };
            let mut selected = None;
            let mut output = ctx.run_ui(input, |ui| {
                ui.set_width(568.);
                selected = theme_picker(ui, &p, current);
            });
            output.textures_delta.clear();
            let mut labels = Vec::new();
            for entry in output.shapes {
                if let Shape::Text(line) = entry.shape {
                    labels.push((line.galley.text().to_owned(), line.galley.rect.translate(line.pos.to_vec2())));
                }
            }
            (selected, labels)
        };
        let (choice, labels) = frame(vec![]);
        assert!(choice.is_none());
        for (_, name) in themes() {
            assert!(labels.iter().any(|(label, _)| label == crate::t(name)), "missing {name}");
        }
        let (_, glass) = labels.iter().find(|(name, _)| name == "Liquid Glass").unwrap();
        // Click inside the thumbnail, well above the label.
        let pos = glass.center() - vec2(0., 34.);
        let press = |pressed| Event::PointerButton {
            pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(pos), press(true)]);
        assert_eq!(frame(vec![press(false)]).0, Some(expected));
    }
    i18n::set(Language::Ru);
}


fn adaptive_picker(ui: &mut Ui, p: &Pal, id: &'static str, names: &[&str], selected: &mut usize) -> bool {
    if seg_width(ui,names) <= ui.available_width() {
        return seg(ui,p,id,names,selected);
    }
    let old = *selected;
    egui::ComboBox::from_id_salt(id).selected_text(crate::t(names.get(old).copied().unwrap_or_default()))
        .width(ui.available_width().clamp(90.,260.)).show_combo(ui, |ui| {
            for (i,&name) in names.iter().enumerate() { ui.fc_value(selected,i,crate::t(name)); }
        });
    *selected != old
}

/// Подсветка на гирлянде Фастика.
/// Яркость лампочки гирлянды 0..1. Гирлянда живая: режимы сменяются в случайном порядке
/// и держатся разное время, переход между ними плавный, а у каждой лампочки свой лёгкий «дребезг».
/// `k` – номер лампочки по ходу провода, `n` – сколько их всего. Гирлянда окна и гирлянда лого
/// зовут одну функцию с одним временем, поэтому работают в одном режиме.
pub fn garland_glow(now: f64, k: usize, n: usize) -> f32 {
    use std::f32::consts::TAU;
    const SLOT: f64 = 6.5;
    let h = |a: u32, b: u32| {
        let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B).wrapping_add(0xC2B2_AE35);
        x ^= x >> 16;
        x = x.wrapping_mul(0x7FEB_352D);
        x ^= x >> 15;
        (x >> 8) as f32 / 16_777_216.0
    };
    let x = k as f32 / n.max(2).saturating_sub(1) as f32;
    let mode = |slot: u32, t: f32| -> f32 {
        match (h(slot, 7) * 6.0) as u32 {
            // красные и зелёные по очереди
            0 => {
                let ph = (t / 0.85).fract();
                let on = ((t / 0.85) as usize + k).is_multiple_of(2);
                let edge = (ph / 0.18).min(1.0);
                if on { 0.12 + 0.88 * edge } else { 1.0 - 0.88 * edge }
            }
            // загораются одна за другой слева направо, потом так же гаснут обратно
            1 => {
                let ph = (t / 2.6).fract();
                let front = if ph < 0.42 { ph / 0.42 } else if ph < 0.5 { 1.0 } else if ph < 0.92 { 1.0 - (ph - 0.5) / 0.42 } else { 0.0 };
                0.1 + 0.9 * ((front * 1.15 - x) / 0.07).clamp(0.0, 1.0)
            }
            // искры: все тлеют, отдельные лампочки вспыхивают как попало
            2 => {
                let step = (t / 0.32) as u32;
                let ph = (t / 0.32).fract();
                let spark = |s: u32| if h(k as u32 * 31 + s, slot) > 0.72 { 1.0 } else { 0.0 };
                0.28 + 0.72 * (spark(step) * (1.0 - ph) + spark(step + 1) * ph)
            }
            // дыхание: вся гирлянда медленно разгорается и притухает, с лёгкой волной по проводу
            3 => 0.2 + 0.8 * (0.5 - 0.5 * (TAU * (t / 3.2 - x * 0.35)).cos()),
            // бегущие огни: горит каждая третья, огонёк перескакивает дальше
            4 => {
                let ph = (t / 0.26).fract();
                let d = ((k + 300 - (t / 0.26) as usize % 3) % 3) as f32;
                if d == 0.0 { 1.0 - 0.5 * ph } else if d == 1.0 { 0.12 + 0.5 * ph } else { 0.12 }
            }
            // спокойное мерцание: каждая в своём ритме
            _ => 0.45 + 0.55 * (0.5 + 0.5 * (t * (1.3 + (k % 5) as f32 * 0.23) + k as f32 * 1.7).sin()),
        }
    };
    let slot = (now / SLOT) as u32;
    let t = (now % SLOT) as f32;
    // время режима считаем от начала всей серии одинаковых отрезков, чтобы он не дёргался на стыке
    let cur = mode(slot, t);
    let fade = ((t - (SLOT as f32 - 1.1)) / 1.1).clamp(0.0, 1.0);
    let v = if fade > 0.0 { cur + (mode(slot + 1, t - SLOT as f32) - cur) * fade * fade * (3.0 - 2.0 * fade) } else { cur };
    // живость: у каждой лампочки свой слабый дребезг
    let jitter = 0.94 + 0.06 * ((now as f32) * (5.0 + (k % 7) as f32) + k as f32 * 2.3).sin();
    (v * jitter).clamp(0.0, 1.0)
}

/// Готовые цвета акцента и лого, как цветные темы в Discord. Первый — родной фиолетовый.
pub const ACCENTS: &[(&str, u32)] = &[
    ("Фиолетовый", 0x9146ff), ("Синий", 0x5865f2), ("Голубой", 0x2aabee), ("Бирюзовый", 0x1abc9c), ("Зелёный", 0x23a55a),
    ("Жёлтый", 0xf0b232), ("Оранжевый", 0xf57731), ("Красный", 0xed4245), ("Розовый", 0xeb459e),
];

pub fn parse_hex(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    u32::from_str_radix(s, 16).ok().map(hex)
}

pub fn to_hex(c: Color32) -> String {
    format!("{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn luma(c: Color32) -> f32 {
    (0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) / 255.0
}

fn relative_luminance(c: Color32) -> f32 {
    fn linear(channel: u8) -> f32 {
        let c = channel as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }
    0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
}

pub(crate) fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(crate) fn audio_slider_rail(p: &Pal) -> Color32 {
    // Slider affordance needs non-text contrast against the sheet itself.
    // Keep using the theme's neutral ink and stop as soon as the target is met.
    (0..=20).find_map(|step| {
        let c=lerp(p.card,p.muted,step as f32/20.);
        (contrast_ratio(c,p.card)>=3.2).then_some(c)
    }).unwrap_or_else(||legible_ink(p.muted,p.card))
}

#[test]
fn editor_audio_slider_rail_is_legible_in_shipped_themes() {
    for (theme,_) in themes() {
        let p=palette(theme);
        assert!(contrast_ratio(audio_slider_rail(&p),p.card)>=3.0,"{theme}");
    }
}

pub(crate) fn legible_ink(preferred: Color32, fill: Color32) -> Color32 {
    if contrast_ratio(preferred, fill) >= 4.5 { return preferred; }
    if contrast_ratio(Color32::WHITE, fill) > contrast_ratio(Color32::BLACK, fill) {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn tune_button_contrast(p: &mut Pal) {
    p.on_accent = legible_ink(p.on_accent, p.accent);
    // Keep a single ink color throughout the hover animation; avoid a white-to-black flash.
    if contrast_ratio(p.on_accent, p.accent_hover) < 4.5 {
        let shade = if p.on_accent == Color32::WHITE { Color32::BLACK } else { Color32::WHITE };
        p.accent_hover = lerp(p.accent, shade, 0.16);
    }
}

/// Тема со своим цветом акцента и лого. Пустая строка — родной цвет; пустой цвет лого — как акцент.
pub fn configured(theme: &str, cfg: &crate::store::Config) -> Pal {
    let named = !accent_ui::locked(theme) && accent_ui::has_named_preset(cfg);
    let mut p = palette_with_source(theme, &accent_ui::effective_hex(theme, cfg), &cfg.logo_color, named);
    // The mascot inherits accessible contrast ink, unless its colour is explicit.
    if cfg.logo_color.is_empty() && !p.festive && (named || p.glass) {
        p.logo_eyes = p.on_accent;
    }
    p.glass_wall = glass::Wall::from_key(&cfg.glass_wallpaper);
    p.glass_motion = glass::GlassMotion::from_key(&cfg.glass_motion);
    p.scenes = cfg.scenes;
    // Glass takes the wallpaper and its contrast ink. Remember the custom
    // solid colour for the other themes; explicit eye choices still apply.
    if p.glass {
        p.helper.eyes = match cfg.helper_eyes {
            1 => Color32::BLACK,
            2 => Color32::WHITE,
            _ => p.logo_eyes,
        };
    } else {
        p.helper = crate::logo::HelperStyle::new(&cfg.helper_color, cfg.helper_eyes);
    }
    p
}

pub fn palette_with(theme: &str, accent: &str, logo: &str) -> Pal {
    palette_with_source(theme,accent,logo,false)
}

fn palette_with_source(theme: &str, accent: &str, logo: &str, exact: bool) -> Pal {
    let mut p = palette(theme);
    if !p.glass && let Some(a) = parse_hex(accent) {
        p.accent = a;
        p.accent_hover = if p.dark { lerp(a, Color32::WHITE, 0.18) } else { lerp(a, Color32::BLACK, 0.16) };
        if exact && p.accent_hover == a {
            p.accent_hover = lerp(a, if p.dark { Color32::BLACK } else { Color32::WHITE }, 0.14);
        }
        p.on_accent = if luma(a) > 0.68 { hex(0x18181b) } else { Color32::WHITE };
        p.sel = lerp(p.card, a, if p.dark { 0.38 } else { 0.24 });
        // акцент почти сливается с фоном (белый в светлой теме, чёрный в тёмной): заливки делаем заметнее
        if !exact && (luma(a) - luma(p.card)).abs() < 0.12 {
            let vis = lerp(a, p.text, 0.35);
            p.accent = vis;
            p.accent_hover = lerp(vis, p.text, 0.15);
            p.on_accent = if luma(vis) > 0.6 { hex(0x18181b) } else { Color32::WHITE };
            p.sel = lerp(p.card, vis, 0.3);
        }
    }
    tune_button_contrast(&mut p);
    // Если цвет логотипа не задан, используем палитру зимней темы или выбранный акцент.
    p.logo = parse_hex(logo).unwrap_or(if p.festive { p.logo } else { p.accent });
    if p.festive { p.logo_eyes = legible_ink(p.logo_eyes, p.logo); }
    p
}

/// Маленькое окно программы в выбранных цветах: лого, вкладки, кнопка, выбранная строка.
pub fn theme_preview(ui: &mut Ui, p: &Pal) {
    let (r,resp) = ui.allocate_exact_size(vec2(340.,200.),Sense::hover());
    let pnt=ui.painter();
    if p.glass {
        glass::preview(ui,p,p.glass_wall,r,&resp);
        let logo=Rect::from_center_size(r.center(),Vec2::splat(72.));
        let glass = glass::paint_sample_mascot(pnt, p, logo, 20., r);
        if !glass { pnt.rect_filled(logo,20,p.logo); }
        let eye=if glass { p.logo_eyes } else { legible_ink(p.logo_eyes,p.logo) };
        for x in [-9.6,9.6] {
            pnt.rect_filled(Rect::from_center_size(logo.center()+vec2(x,0.),vec2(8.,25.)),4,eye);
        }
        return;
    }
    pnt.rect_filled(r,12,p.bg);
    pnt.rect_stroke(r, CornerRadius::same(12), Stroke::new(1.0, p.border), StrokeKind::Inside);
    // левая панель с лого и кнопкой
    let side = Rect::from_min_max(r.min, pos2(r.left() + 96.0, r.bottom()));
    pnt.rect_filled(side, CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, p.side);
    let lg = Rect::from_min_size(side.min + vec2(12.0, 12.0), vec2(26.0, 26.0));
    pnt.rect_filled(lg, CornerRadius::same(7), p.logo);
    for cx in [0.38, 0.64] {
        pnt.rect_filled(Rect::from_center_size(pos2(lg.left() + 26.0 * cx, lg.center().y), vec2(3.4, 9.4)), CornerRadius::same(2), p.logo_eyes);
    }
    pnt.text(pos2(lg.right() + 6.0, lg.center().y), Align2::LEFT_CENTER, "Fast", fb(11.0), p.text);
    for (i, on) in [true, false, false].iter().enumerate() {
        let row = Rect::from_min_size(side.min + vec2(12.0, 52.0 + 24.0 * i as f32), vec2(72.0, 18.0));
        pnt.rect_filled(row, CornerRadius::same(6), p.soft);
        pnt.circle_filled(row.left_center() + vec2(9.0, 0.0), 3.5, if *on { p.live } else { p.idle });
        pnt.rect_filled(Rect::from_min_size(row.left_center() + vec2(18.0, -2.0), vec2(40.0 - 8.0 * i as f32, 4.0)), CornerRadius::same(2), p.muted.gamma_multiply(0.6));
    }
    let add = Rect::from_min_size(pos2(side.left() + 12.0, side.bottom() - 34.0), vec2(72.0, 22.0));
    pnt.rect_filled(add, CornerRadius::same(7), p.accent);
    pnt.text(add.center(), Align2::CENTER_CENTER, crate::t("Добавить"), fb(10.5), p.on_accent);
    // вкладки
    let seg = Rect::from_min_size(pos2(side.right() + 34.0, r.top() + 12.0), vec2(170.0, 24.0));
    pnt.rect_filled(seg,8,p.soft);
    let pill = Rect::from_min_size(seg.min + vec2(3.0, 3.0), vec2(58.0, 18.0));
    pnt.rect_filled(pill, CornerRadius::same(6), p.accent);
    pnt.text(pill.center(), Align2::CENTER_CENTER, crate::t("Клипы"), fb(10.5), p.on_accent);
    pnt.text(pos2(pill.right() + 30.0, pill.center().y), Align2::CENTER_CENTER, crate::t("Редактор"), fb(10.5), p.text);
    pnt.text(pos2(pill.right() + 84.0, pill.center().y), Align2::CENTER_CENTER, crate::t("Записи"), fb(10.5), p.text);
    // карточка со списком
    let card = Rect::from_min_max(pos2(side.right() + 10.0, seg.bottom() + 10.0), r.max - vec2(10.0, 10.0));
    paint_main_surface(pnt, card, p, 10);
    for i in 0..3 {
        let row = Rect::from_min_size(card.min + vec2(8.0, 8.0 + 26.0 * i as f32), vec2(card.width() - 16.0, 22.0));
        pnt.rect_filled(row, CornerRadius::same(6), if i == 1 { p.sel } else if i == 2 { p.stripe } else { p.card });
        pnt.text(row.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, [crate::t("Огонь"), crate::t("Хороший"), crate::t("Средний")][i], fb(10.5), grade_color(p, ["Огонь", "Хороший", "Средний"][i]));
        pnt.rect_filled(Rect::from_min_size(row.left_center() + vec2(70.0, -2.0), vec2(90.0 - 14.0 * i as f32, 4.0)), CornerRadius::same(2), p.muted.gamma_multiply(0.6));
    }
    let b1 = Rect::from_min_size(pos2(card.left() + 8.0, card.bottom() - 32.0), vec2(74.0, 22.0));
    pnt.rect_filled(b1,7,p.accent);
    pnt.text(b1.center(), Align2::CENTER_CENTER, crate::t("Редактор"), fb(10.5), p.on_accent);
    let b2 = Rect::from_min_size(pos2(b1.right() + 6.0, b1.top()), vec2(66.0, 22.0));
    pnt.rect_filled(b2,7,p.soft);
    pnt.text(b2.center(), Align2::CENTER_CENTER, crate::t("Открыть"), fb(10.5), p.text);
}

/// Затемнение позади открытого окна. В новогодней теме оно синее: чёрное делало голубой фон серым.
pub fn backdrop(p: &Pal) -> Color32 {
    if p.festive && !p.dark { Color32::from_rgba_unmultiplied(30, 90, 160, 70) } else { Color32::from_black_alpha(100) }
}

/// Кружок цвета: выбранный обведён кольцом.
pub fn swatch(ui: &mut Ui, p: &Pal, col: Color32, on: bool, hint: &str) -> Response {
    let hint = crate::t(hint);
    let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),on,hint));
    let k = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.15);
    let h = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().circle_filled(r.center(), 9.0 + h, col);
    ui.painter().circle_stroke(r.center(), 9.0 + h, Stroke::new(1.0, p.muted.gamma_multiply(0.45)));
    if k > 0.0 {
        ui.painter().circle_stroke(r.center(), 13.0, Stroke::new(2.0, p.text.gamma_multiply(k)));
    }
    if resp.has_focus() {
        // Shape differs from the round selected marker and remains visible on any swatch.
        ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.5,p.text), StrokeKind::Inside);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(hint)
}

// Only the colour samples move. Two opposite waves keep the centre stationary.
fn hue_dot(k: usize, phase: f32) -> Vec2 {
    use std::f32::consts::{PI, TAU};
    let t = (phase * 1.32 - (k % 6) as f32 * 0.064).clamp(0., 1.);
    let f = t * t * (3. - 2. * t);
    let angle = k as f32 * (TAU / 12.) + (PI / 3.) * f;
    vec2(angle.cos(), angle.sin()) * (7.5 + 1.65 * (PI * f).sin())
}

pub fn palette_swatch(ui: &mut Ui, p: &Pal, custom: Option<Color32>) -> Response {
    let hint = crate::t("Свой цвет — открыть палитру");
    if let Some(col) = custom {
        swatch(ui, p, col, true, hint)
    } else {
        let resp = swatch(ui, p, p.soft, false, hint);
        let c = resp.rect.center();
        let phase = timed_symbol_phase(ui, resp.id.with("hue_wheel"),
            resp.enabled() && (resp.hovered() || resp.has_focus()), 0.38);
        for k in 0..12 {
            let col: Color32 = egui::epaint::Hsva::new(k as f32 / 12.0, 0.85, 1.0, 1.0).into();
            ui.painter().circle_filled(c + hue_dot(k, phase), 2.6, col);
        }
        resp
    }
}

/// Значки площадок в карточке. Геометрия в точках egui масштабируется вместе с интерфейсом.
pub fn platform_icon(ui: &mut Ui, login: &str) -> Response {
    let site = crate::kick::site(login);
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
    paint_platform_hover(ui, r, site, resp.id, resp.hovered());
    resp.on_hover_text(site)
}

pub fn paint_platform(ui: &Ui, r: Rect, site: &str) {
    paint_platform_hover(ui, r, site, ui.next_auto_id(), ui.rect_contains_pointer(r));
}

pub(crate) fn paint_platform_hover(ui: &Ui, r: Rect, site: &str, id: Id, hovered: bool) {
    if ui.is_rect_visible(r) {
        let t = symbol_phase(ui, id.with(("platform", site)), hovered);
        let k = t * t * (3. - 2. * t);
        let pulse = 4. * k * (1. - k);
        let painter = ui.painter();
        let point = |x, y| r.min + vec2(x, y);
        let rect = |x, y, w, h| Rect::from_min_size(point(x, y), vec2(w, h));
        let poly = |points: &[(f32, f32)], color| {
            let vertices = points.iter().map(|&(x, y)| point(x, y)).collect();
            painter.add(egui::Shape::convex_polygon(vertices, color, Stroke::NONE));
        };
        match site {
            "Kick" => {
                painter.rect_filled(r, 5, hex(0x53fc18));
                // Extend the two stepped arms from the fixed stem.
                let reach = 2.25 * k;
                for (x, y, w, h) in [
                    (4., 4., 4., 12.), (8., 8., 4. + reach * 0.5, 4.),
                    (10. + reach * 0.5, 6., 4. + reach * 0.5, 2.), (12. + reach, 4., 4., 2.),
                    (10. + reach * 0.5, 12., 4. + reach * 0.5, 2.), (12. + reach, 14., 4., 2.),
                ] {
                    painter.rect_filled(rect(x, y, w, h), 0, hex(0x0b0e0f));
                }
            }
            "YouTube" => {
                painter.rect_filled(rect(0., 3., 20., 14.), 4, hex(0xff0033));
                let run = 1.1 * k + 1.85 * pulse;
                poly(&[(8. + run, 6.5), (14. + run, 10.), (8. + run, 13.5)], Color32::WHITE);
            }
            _ => {
                painter.rect_filled(r, 5, hex(0x9146ff));
                poly(&[(3., 6.), (6., 3.), (17., 3.), (17., 11.),
                       (12., 16.), (3., 16.)], hex(0x180d27));
                poly(&[(6., 15.), (10., 15.), (6., 19.)], hex(0x180d27));
                poly(&[(6., 4.), (16., 4.), (16., 10.), (13., 13.), (6., 13.)], Color32::WHITE);
                poly(&[(8.5, 12.), (12., 12.), (8.5, 15.5)], Color32::WHITE);
                let blink = 1.55 * pulse * pulse;
                for x in [9., 12.5] {
                    painter.rect_filled(rect(x + 0.55 * k, 6. + blink, 1.5, 4. - 2. * blink), 0, hex(0x180d27));
                }
            }
        }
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
        _ => "\u{e48c}",
    }
}

/// Линейные иконки Phosphor (MIT, assets/Phosphor.ttf) для кнопок, вкладок и сегментов по их подписи.
pub fn icon_for(text: &str) -> Option<char> {
    let text = text.trim_end_matches('…');
    // счётчик в скобках в конце подписи («Обычные (3)») на иконку не влияет
    let text = match text.rfind(" (") {
        Some(i) if text.ends_with(')') && text[i + 2..text.len() - 1].chars().all(|c| c.is_ascii_digit()) => &text[..i],
        _ => text,
    };
    match text {
        "Скрыть кнопку OBS" => return Some('\u{e224}'),
        "Собрать клипы зрителей" | "Клипы зрителей у всех" => return Some('\u{e4d6}'),
        "Разобрать запись стрима" => return Some('\u{e792}'),
        "Вставить ссылку на клип" | "Клип по ссылке Twitch или Kick" => return Some('\u{e2e2}'),
        "Журнал работы" => return Some('\u{e34e}'),
        name if name.strip_prefix("Сохранить ").and_then(|v|v.strip_suffix(" с"))
            .or_else(|| name.strip_prefix("Save ").and_then(|v| v.strip_suffix(" s")))
            .and_then(|v|v.parse::<u32>().ok()).is_some_and(|n|(1..=120).contains(&n)) => return Some('\u{eae0}'),
        "Показать клипы" => return Some('\u{eae0}'),
        "Скачать клип" => return Some('\u{e20c}'),
        name if name.starts_with("К отбору · ") || name.starts_with("Back to review · ") => return Some('\u{e058}'),
        "Назад" | "К отбору" | "К монтажу" | "К моим клипам" | "Назад к настройкам" | "Свернуть панель стримеров" => return Some('\u{e058}'),
        "Вперёд" => return Some('\u{e06c}'),
        "К дорожкам" => return Some('\u{e466}'),
        "Дополнительно" | "Развернуть" => return Some('\u{e136}'),
        "Свернуть" => return Some('\u{e13c}'),
        _ => {}
    }
    if text.starts_with("Найти моменты") || text.starts_with("Find highlights") {
        return Some('\u{ebe0}'); // ListMagnifyingGlass
    }
    if text.starts_with("Готовые клипы") {
        return Some('\u{eae0}');
    }
    if text.starts_with("Обновить до") || text.starts_with("Update to ") {
        return Some('\u{e20c}');
    }
    let c = match text {
        // вкладки и разделы
        "Клипы" => '\u{eae0}',
        "Редактор" | "В редактор" | "Открыть редактор" | "Монтаж файла" | "Продолжить монтаж" | "Открыть снова" => '\u{e3b4}',
        "Все" => '\u{e466}',
        "Записи" | "Из записей" | "Показать записи" => '\u{e792}',
        "YouTube" => '\u{e4fc}',
        "Видео" | "Фильмы" => '\u{e8c2}',
        "Настройки" => '\u{e270}',
        "Сохранение" => '\u{e248}', // FloppyDisk
        "Эфир" => '\u{e0f2}',       // Broadcast
        "Стримеры" => '\u{e4d6}',
        "Внешний вид" => '\u{e6c8}', // Palette
        "По оценке" => '\u{e444}',
        "Нейросети" | "Оценка ИИ" | "Оценить с ИИ" | "ИИ" => '\u{e74e}',
        "По ссылке" => '\u{e2e2}',
        "Метки чата" => '\u{e178}',
        "Индекс" | "Расшифровки" | "Добавить в индекс" => '\u{eb50}',
        "Вид" => '\u{e6d6}',
        "В окно" => '\u{e09e}',
        "Очередь" => '\u{e6ac}',
        "Поиск" => '\u{e30c}',
        "Разобрать запись" => '\u{e792}',
        "Шаблон и экспорт" | "Шаблон" => '\u{e6d6}', // Layout
        "На Kick" => '\u{e5de}',
        "Нагрузка" => '\u{e628}',
        "Хранилище" => '\u{e29e}',
        "Горячие клавиши" => '\u{e2d8}',
        "OBS Studio" => '\u{e4da}', // VideoCamera, independent of the connection state
        "Программа" => '\u{e5da}',  // AppWindow
        "Журнал" => '\u{e34e}',
        "Отбор" | "Продолжить отбор" | "Итоги отбора" => '\u{e184}', // CheckCircle
        "Карточки" => '\u{e0f6}', // Cards
        "Список" => '\u{e2f2}',   // ListBullets
        "Рамки" => '\u{e1d4}',
        "Надписи" => '\u{e48a}',
        "Субтитры" => '\u{e1a4}',
        "Вырезать кусок" | "Создать клип" => '\u{eae0}',
        "Вернуть кусок" => '\u{e08a}',
        "Баннер" | "Медиа" | "Библиотека" | "Своя обложка" | "Обложка" | "Готовлю обложку" => '\u{e2ca}',
        "Кадр" => '\u{e1d4}',
        "Выбрать видео" => '\u{e8c2}',
        "Добавить аккаунт" => '\u{e3d4}',
        "Убрать из набора" => '\u{e32a}',
        "Корзина" => '\u{e4a6}',
        "Подборка" | "Собрать в один ролик" | "Склеить" => '\u{e466}',
        "Сбросить правки" => '\u{e038}',
        "Изменить границы" | "Границы" => '\u{e1d4}',
        "Тепловая карта" | "Построить карту" => '\u{e802}',
        "СДВГ-видео" | "Фоновое видео" | "Фон" => '\u{e5a2}',
        "Звук" => '\u{e44a}',
        "Убрать звук" => '\u{e456}', // SpeakerSimpleSlash
        "Вернуть звук" => '\u{e44a}',
        "Запикать" => '\u{e802}', // Waveform
        "Добавить аудио" => '\u{e33c}',
        "Настроить аудио" => '\u{e432}',
        "Режиссёр" => '\u{e8c0}', // FilmReel
        "Развернуть дорожки" | "К проекту" | "Продолжить проект" | "Проект" => '\u{e466}',
        "Обычный вид" => '\u{e462}',
        "Картинка" => '\u{e432}',
        "Размытие" => '\u{e210}',
        "Новая" | "Добавить область" => '\u{e3d4}',
        "Отменить" | "Шаг назад" => '\u{e08a}',
        "Вернуть" => '\u{e08c}',
        "К списку клипов" => '\u{e058}',
        "Исходные" | "Обычные" => '\u{e792}',
        "В работе" => '\u{e19a}',
        "История" => '\u{e19a}',
        "Продолжить" | "Продолжить отсюда" | "С начала отрезка" | "Воспроизвести" => '\u{e3d0}',
        "Готовые" | "Отредактированные" => '\u{e182}',
        "Все вместе" => '\u{e466}',
        "Найти ролик" | "Найти на YouTube" => '\u{e30c}',
        "Клипы зрителей" => '\u{e4d6}',
        // действия
        "Стоп" | "Остановить" | "Стоп звука" | "Остановить поиск пауз" => '\u{e46c}',
        "Найти паузы" => '\u{e30c}',
        "Добавить" | "Добавить канал" | "Добавить клип" | "Добавить фразу на текущем кадре" | "Вшить" | "Добавить в клип" | "Добавить фразу" => '\u{e3d4}',
        "Включить все" => '\u{e220}',
        "Выключить все" => '\u{e224}',
        "На Twitch" => '\u{e5ce}',
        "На YouTube" => '\u{e4fc}',
        "Клипы зрителей у всех" => '\u{e4d6}',
        "Готово" => '\u{e182}',
        "Начать" => '\u{e06c}',
        "Вернуть родные цвета" | "Сбросить" | "Сбросить отбор" => '\u{e038}',
        "Палитра" => '\u{e6c8}',
        "Где взять токен" => '\u{e2d6}',
        "Свой ключ на dev.twitch.tv" => '\u{e2d6}',
        "Распознать речь" => '\u{e326}',
        "Скачать сток" | "Скачать видео" | "Скачать набор" => '\u{e20c}',
        "Перезапустить" => '\u{e094}',
        "Выбрать все" => '\u{eadc}', // ListChecks
        "Очистить все" | "Убрать все" => '\u{ec54}',
        "Открыть" | "Открыть во вкладках" | "Смотреть" | "Запустить" => '\u{e3d0}',
        "Сохранить клип" | "Сохранить как пресет" | "Сохранить как шаблон" => '\u{e248}',
        "Показать в папке сохранённый клип" | "Показать в папке" => '\u{e256}',
        "Добавить стримеров в онлайне" => '\u{e0f2}',
        "Пауза" => '\u{e39e}',
        "В проводнике" | "В папке" | "Открыть папку" | "Показать JPG" | "Показать файл" => '\u{e256}',
        "Рабочий стол" | "На стол" | "На стол FastClipper" => '\u{e560}',
        "Папка" | "Папка шрифтов" => '\u{e24a}',
        "Источник" => '\u{e5de}',
        "Описание" => '\u{e23a}',
        "Удалить" | "Убрать рамку" | "Удалить выбранное" | "Удалить FastClipper" => '\u{e4a6}',
        "Отмена" => '\u{e4f6}',
        "Сохранить" | "Сохранить JPG" | "Сохранить обложку" => '\u{e248}',
        "Поставить" | "Применить" => '\u{e182}',
        "Выбрать" => '\u{e24a}',
        "Разобрать по ссылке" => '\u{e2e2}',
        "Найти" => '\u{e30c}',
        "Показать, где чат" => '\u{e178}',
        "Выбрать файл" | "Файл" | "Свой файл" => '\u{e23a}',
        "Вставить" => '\u{e196}',
        "Подключить" => '\u{e946}',
        "Отключить" => '\u{eb56}',
        "Обновить" | "Обновить превью" | "Пересчитать" | "Проверить индекс" => '\u{e094}',
        "Начало здесь" => '\u{e062}',
        "Конец здесь" => '\u{e064}',
        "В начало" => '\u{e5a4}', // SkipBack
        "В конец" => '\u{e5a6}',  // SkipForward
        "Сбросить рамки" => '\u{e038}',
        "Новая папка" => '\u{e25e}',
        "Вставить видео" => '\u{e8c2}',
        "Добавить видео" | "Добавить запись" => '\u{e3d4}',
        "Разделить" => '\u{eae0}',
        "Дублировать" => '\u{e1ca}',
        "Монтаж" => '\u{e792}',
        "Добавить рамку" => '\u{e3d4}',
        "По центру" => '\u{e50a}',
        "Здесь" | "Там, где сейчас кадр" => '\u{e1d6}',
        "Показать" => '\u{e220}',
        "Склеить со следующей" => '\u{e2e6}',
        "Скопировать" | "Скопировать диагностику" | "Скопировать название"
        | "Скопировать описание" | "Скопировать подпись целиком" => '\u{e1ca}',
        "Добавить шрифт" => '\u{e6ee}',
        "Добавить картинку" => '\u{e2ca}',
        "Telegram-канал" => '\u{e398}',
        "Проверить обновления" => '\u{e094}',
        _ => return None,
    };
    Some(c)
}

/// Иконка и подпись порознь: одиночные знаки (✕ ▸ − +) — это только иконка, у слов иконка встаёт слева.
pub fn icon_parts(text: &str) -> (Option<char>, &str) {
    let (glyph, label) = original_icon_parts(text);
    (glyph, crate::t(label))
}

fn original_icon_parts(text: &str) -> (Option<char>, &str) {
    if let Some((expanded, title)) = ui_icons::disclosure(text) {
        return (Some(if expanded { '\u{e136}' } else { '\u{e13a}' }), title);
    }
    match text {
        "✕" | "×" => (Some('\u{e4f6}'), ""),
        "▸" => (Some('\u{e13a}'), ""),
        "−" => (Some('\u{e32a}'), ""),
        "+" => (Some('\u{e3d4}'), ""),
        "←" => (Some('\u{e058}'), ""),
        "→" => (Some('\u{e06c}'), ""),
        "‹ Пик" => (Some('\u{e138}'), "Пик"),
        "Пик ›" => (Some('\u{e13a}'), "Пик"),
        "↑" => (Some('\u{e08e}'), ""),
        "↓" => (Some('\u{e03e}'), ""),
        _ => (icon_for(text), text),
    }
}

/// Ширина содержимого кнопки или сегмента: иконка 16 px, зазор, подпись.
fn content_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    // These controls predate the vector arrows. Preserve their original advances
    // so the playhead readout and neighbouring actions never wrap earlier.
    if matches!(text, "‹ Пик" | "Пик ›") && !crate::i18n::english() {
        return ui.painter().layout_no_wrap(text.to_owned(), font, Color32::WHITE).size().x;
    }
    let (ic, label) = icon_parts(text);
    let tw = if label.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE).size().x };
    match (ic.is_some() || matches!(text, "Ещё" | "More"), label.is_empty()) {
        (true, true) => ICON,
        (true, false) => ICON + ICON_GAP + tw,
        _ => tw,
    }
}

/// Labels paired with independently painted icons keep a common baseline.
pub(crate) fn icon_label(
    paint: &egui::Painter, at: egui::Pos2, align: Align2,
    text: impl ToString, font: FontId, ink: Color32,
) -> Rect {
    let line = paint.layout_no_wrap(text.to_string(), font, ink);
    let x = align.anchor_size(at, line.size()).left();
    let origin = pos2(x, label_top(paint, &line, at.y));
    let rect = Rect::from_min_size(origin, line.size());
    paint.galley(origin, line, ink);
    rect
}

/// Рисует иконку и подпись по центру, сохраняя один и тот же слот значка.
fn paint_content_with_icon(
    ui: &Ui, center: egui::Pos2, text: &str, font: FontId, col: Color32, icon_col: Color32,
    state: Option<(Id, bool)>,
) {
    paint_content_with_glyph(ui, center, text, font, col, icon_col, state, None);
}

fn paint_content_with_glyph(
    ui: &Ui, center: egui::Pos2, text: &str, font: FontId, col: Color32, icon_col: Color32,
    state: Option<(Id, bool)>, glyph: Option<char>,
) {
    let (ic, label) = icon_parts(text);
    let icon = glyph.or(ic).or_else(|| matches!(text, "Ещё" | "More").then_some('\u{e1fe}'));
    // Measure visible ink once. The allocated width still uses the advance,
    // so custom font bearings never move the neighbours or their hit targets.
    let line = (!label.is_empty())
        .then(|| ui.painter().layout_no_wrap(label.to_string(), font, col))
        .filter(|g| g.mesh_bounds.is_finite() && g.mesh_bounds.is_positive());
    let (slot, gap, side) = match text {
        "‹ Пик" => (12., 1., 1.),
        "Пик ›" => (12., 1., -1.),
        _ => (ICON, ICON_GAP, 1.),
    };
    if let Some(base) = icon {
        let ink = if icon_ink::protected(base) { col } else { icon_col };
        let shift = line.as_ref().map_or(0., |g| (g.mesh_bounds.width() + gap) * 0.5);
        paint_ui_icon(ui, center - vec2(side * shift, 0.), base, slot + 1., ink, state);
    }
    if let Some(g) = line {
        let shift = if icon.is_some() { side * (slot + gap) * 0.5 } else { 0. };
        let x = center.x + shift - g.mesh_bounds.center().x;
        ui.painter().galley(pos2(x, label_top(ui.painter(), &g, center.y)), g, col);
    }
}

#[test]
fn desktop_folder_flap_moves_inside_the_fixed_tab_and_baseline() {
    let ctx=egui::Context::default();
    let anchor=pos2(90.0,40.0);
    let mut previous=None;
    for phase in [0.,0.25,0.5,0.75,1.] {
        let mut out=ctx.run_ui(Default::default(),|ui| {
            assert!(symbols::paint(ui.painter(),anchor,17.,Color32::WHITE,'\u{e24a}',phase));
        });
        out.textures_delta.clear();
        let geometry:Vec<_>=out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Path(path) => Some(path.points.clone()),
            _=>None,
        }).collect();
        let r=geometry.iter().map(|pts|Rect::from_points(pts)).fold(Rect::NOTHING,Rect::union);
        assert!(r.center().distance(anchor)<0.01);
        assert!((r.width()-20.1*17./24.).abs()<0.01);
        assert!((r.height()-15.4*17./24.).abs()<0.01);
        assert_ne!(previous.as_ref(),Some(&geometry));
        previous=Some(geometry);
    }
    assert_eq!(icon_for("Рабочий стол"),Some('\u{e560}'));
    assert_eq!(icon_for("На стол"),icon_for("Рабочий стол"));
    assert_eq!(icon_for("Папка"),Some('\u{e24a}'));
}

#[test]
fn vector_cog_rotates_about_the_bore_and_keeps_all_six_teeth_in_the_slot() {
    let ctx = egui::Context::default();
    let ink = Color32::from_rgb(0x52, 0x9e, 0xf4);
    let anchor = pos2(90.0, 40.0);
    for size in [14., 16., 17., 24., 36.] {
        let mut rims = vec![];
        for step in 0..=20 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert!(symbols::paint(ui.painter(), anchor, size, ink, '\u{e270}', step as f32 / 20.));
            });
            out.textures_delta.clear();
            let mut bore = false;
            for item in out.shapes {
                let b = item.shape.visual_bounding_rect();
                assert!(egui::Rect::from_center_size(anchor, vec2(size, size)).contains_rect(b));
                match item.shape {
                    egui::Shape::Circle(c) => {
                        assert_eq!(c.center, anchor);
                        assert_eq!(c.stroke.color, ink);
                        assert!(c.radius > c.stroke.width);
                        bore = true;
                    }
                    egui::Shape::Path(rim) => {
                        assert!(rim.closed);
                        assert_eq!(rim.points.len(), 6 * 8);
                        assert!(b.center().distance(anchor) < 0.001);
                        rims.push(rim.points);
                    }
                    _ => panic!("unexpected gear primitive"),
                }
            }
            assert!(bore);
        }
        assert_eq!(rims.len(), 21);
        assert!(rims.windows(2).all(|p| p[0] != p[1]));
        for (&a, &b) in rims[0].iter().zip(&rims[20]) {
            assert!(b.distance(anchor - (a - anchor)) < 0.001);
        }
    }
}

#[test]
fn hue_wheel_keeps_its_pivot_and_changes_each_dot_inside_the_swatch() {
    for tick in 0..=100 {
        let phase = tick as f32 / 100.;
        for k in 0..6 {
            let x = hue_dot(k, phase);
            assert!(x.length() + 2.6 < 12.);
            assert!((x + hue_dot(k + 6, phase)).length() < 0.0001);
            if tick == 50 { assert!((x - hue_dot(k, 0.)).length() > 2.); }
        }
    }
}

#[test]
fn peak_chevrons_stay_on_the_leading_and_trailing_sides() {
    let ctx=egui::Context::default();
    let ink=Color32::from_rgb(12,65,123);
    for (text,side) in [("‹ Пик",-1.),("Пик ›",1.)] {
        let anchor=pos2(90.,40.);
        let mut out=ctx.run_ui(Default::default(),|ui| {
            paint_content_with_icon(ui,anchor,text,fb(T_TEXT),ink,ink,None)
        });
        out.textures_delta.clear();
        let mut label=None;
        let mut arrow=Rect::NOTHING;
        for s in &out.shapes {
            match &s.shape {
                egui::Shape::Text(t) => {
                    assert_eq!(t.galley.text(), "Пик");
                    label=Some(t.galley.mesh_bounds.translate(t.pos.to_vec2()));
                }
                egui::Shape::Path(_) | egui::Shape::Circle(_) => {
                    arrow=arrow.union(s.shape.visual_bounding_rect());
                }
                _ => {}
            }
        }
        let label=label.unwrap();
        assert!(arrow.is_positive() && !label.intersects(arrow));
        assert!((arrow.center().x-label.center().x)*side>0.);
        assert!((arrow.center().y-label.center().y).abs()<=1.);
    }
}

#[test]
fn more_control_draws_exactly_three_dots_instead_of_a_font_glyph() {
    let ctx=egui::Context::default();
    let ink=Color32::from_rgb(12,65,123);
    let mut out=ctx.run_ui(egui::RawInput::default(),|ui| {
        paint_content_with_icon(ui,pos2(90.0,40.0),"Ещё",fb(T_TEXT),ink,ink,None)
    });
    let count=out.shapes.iter().filter(|s| matches!(&s.shape,egui::Shape::Circle(c)
        if c.radius==1.35 && c.center.y==40.0 && c.fill==ink)).count();
    out.textures_delta.clear();
    assert_eq!(count,3);
}

pub(crate) fn sync_icon_skin(ctx: &egui::Context, cfg: &crate::store::Config) {
    ui_icons::Skin::from_cfg(cfg).store(ctx);
}

/// One clock per existing control. Position and labels stay outside the gesture.
/// Idle icons do not allocate timers or request redraws.
pub(crate) fn symbol_phase(ui: &Ui, id: Id, hovered: bool) -> f32 {
    timed_symbol_phase(ui, id, hovered, icon_transition::GESTURE_SECONDS)
}

fn timed_symbol_phase(ui: &Ui, id: Id, hovered: bool, seconds: f64) -> f32 {
    let key = id.with("gesture");
    if !hovered && !icon_transition::has_phase(ui, key) {return 0.;}
    let allowed = ui_icons::Skin::load(ui.ctx()).hover(ui,true);
    icon_transition::phase(ui, key, allowed, hovered, seconds)
}

fn paint_centered_glyph(ui: &Ui, at: egui::Pos2, glyph: char, size: f32, ink: Color32) {
    let font = f(ui_icons::optical_size(glyph, size));
    let g = ui.painter().layout_no_wrap(glyph.to_string(), font, ink);
    if g.mesh_bounds.is_finite() && g.mesh_bounds.is_positive() {
        ui.painter().galley(at - g.mesh_bounds.center().to_vec2(), g, ink);
    }
}

fn paint_ui_icon(
    ui: &Ui, at: egui::Pos2, base: char, size: f32, ink: Color32,
    state: Option<(Id, bool)>,
) {
    if !ui.is_rect_visible(Rect::from_center_size(at,vec2(size,size))) {return;}
    let phase = state.map_or(0., |(id, over)| {
        if base == '\u{e270}' {
            let skin = ui_icons::Skin::load(ui.ctx());
            icon_transition::gear_turn(ui, id.with("cog_rotation"), skin.hover(ui, true), over)
        } else {
            timed_symbol_phase(ui, id.with(base), over, symbols::duration(base))
        }
    });
    if !symbols::paint(ui.painter(),at,ui_icons::optical_size(base,size),ink,base,phase) {
        // A custom font or a third-party label may contain a private glyph.
        paint_centered_glyph(ui,at,base,size,ink);
    }
}

/// On an explicitly known surface, choose accent ink without tinting the label.
pub(crate) fn accent_glyph_ink(p: &Pal, neutral: Color32, surface: Color32, primary: bool) -> Color32 {
    icon_ink::resolve(p.accent, neutral, &[surface], surface, primary)
}

/// Keep one tint throughout a control's idle/hover surfaces when possible.
pub(crate) fn accent_glyph_between(p: &Pal, neutral: Color32, idle: Color32, hover: Color32,
    surface: Color32, primary: bool) -> Color32
{
    icon_ink::resolve(p.accent, neutral, &[idle, hover], surface, primary)
}

/// Artwork that has no enclosing control follows only the visible ink slot,
/// without intercepting clicks, focus, drags or accessibility navigation.
pub fn icon(ui: &Ui, center: egui::Pos2, c: char, size: f32, col: Color32) {
    let rect=Rect::from_center_size(center,vec2(size,size));
    if !ui.is_rect_visible(rect) {return;}
    let id=ui.scope_id().with(("art", c, center.x.round() as i32, center.y.round() as i32));
    let over=ui.rect_contains_pointer(rect) && !ui.ctx().egui_is_using_pointer();
    paint_ui_icon(ui, center, c, size, col, Some((id,over)));
}

/// Project the desktop mark onto the very same moving flap, also on reversal.
pub(crate) fn folder_mark_offset(ui: &Ui, id: Id, hovered: bool) -> egui::Vec2 {
    let k=icon_transition::ease(symbol_phase(ui,id.with('\u{e24a}'),hovered));
    vec2(16. - 6.*k, 11. - k)
}

/// Directly painted controls share the existing response's stable ID and hit box.
pub(crate) fn icon_hover_for(
    ui: &Ui, center: egui::Pos2, base: char, size: f32, col: Color32, id: Id, hovered: bool,
) {
    paint_ui_icon(ui, center, base, size, col, Some((id, hovered)));
}

/// Compact route pickers preserve the native selectable row and reserve a fixed
/// icon slot. Drawing after the response makes the whole row a hover target.
pub(crate) fn menu_icon_label(ui: &mut Ui, p: &Pal, current: bool, text: &str) -> Response {
    let Some(base) = icon_for(text) else { return ui.fc_choice(current, crate::t(text)) };
    let text = crate::t(text);
    let at = std::cell::Cell::new(None);
    let atom = egui::Atom::paint(vec2(ICON, 17.), |_, args| at.set(Some(args.rect.center())));
    let resp = ui.fc_add(true, egui::Button::selectable(current, (atom, text)), current);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), current, text));
    if let Some(center) = at.get() {
        let visuals = ui.style().interact_selectable(&resp, current);
        let neutral = visuals.fg_stroke.color;
        let window = ui.visuals().window_fill;
        let selected = lerp(window, p.accent, f32::from(ui.visuals().selection.bg_fill.a()) / 255.0);
        let active = resp.has_focus() || resp.is_pointer_button_down_on() || resp.clicked();
        let fill = if current { selected } else if active || resp.hovered() {
            visuals.weak_bg_fill
        } else { window };
        let ink = if !resp.enabled() || icon_ink::protected(base) { neutral }
            else if current || active { accent_glyph_ink(p, neutral, fill, true) }
            else { accent_glyph_between(p, neutral, window, p.soft_hover, fill, false) };
        paint_ui_icon(ui, center, base, ICON + 1.0, ink, Some((resp.id, resp.hovered() || resp.has_focus())));
    }
    resp
}

pub mod ui_fonts;

#[cfg(test)]
pub fn setup_fonts(ctx: &egui::Context) { ui_fonts::setup(ctx,"auto"); }

pub fn f(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn fb(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub(crate) fn sync_glass_controls(ctx: &egui::Context, p: &Pal) {
    glass::configure(ctx, p);
}

pub fn apply_style(ctx: &egui::Context, p: &Pal) {
    sync_glass_controls(ctx, p);
    ctx.all_styles_mut(|s| {
        s.interaction.tooltip_delay = 0.12;
        // The native ScrollArea gradient is opaque even on glass. It leaves
        // a rectangular strip across the wallpaper at the scroll boundary.
        s.spacing.scroll.fade.strength = if p.glass { 0. } else {
            egui::style::ScrollFadeStyle::default().strength
        };
        s.visuals = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let v = &mut s.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.extreme_bg_color = p.field;
        v.faint_bg_color = p.stripe;
        v.override_text_color = Some(p.text);
        // TextEdit takes its hint from the theme, even for coloured RichText.
        if p.festive && !p.dark {
            v.weak_text_color = Some(p.muted);
        }
        v.selection.bg_fill = p.accent.gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        v.hyperlink_color = link_ink(p);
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
        if p.glass {glass::style(v,p);}
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = CTL_H;
        s.spacing.slider_width = 160.0;
        s.animation_time = 0.18;
        s.text_styles.insert(egui::TextStyle::Body, f(T_TEXT));
        s.text_styles.insert(egui::TextStyle::Button, fb(T_TEXT));
        s.text_styles.insert(egui::TextStyle::Small, f(T_HINT));
        s.text_styles.insert(egui::TextStyle::Heading, fb(T_TITLE));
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
    let size = vec2(button_width(ui, text).max(min_w), CTL_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_button(ui, p, rect, &resp, text, kind, true);
    resp
}

/// Для временно недоступной функции, а не для кнопки-подсказки.
/// Some(reason) отключает само действие для мыши и клавиатуры.
pub fn feature_control(
    ui: &mut Ui,
    unavailable: Option<&str>,
    widget: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    let resp = ui.add_enabled_ui(unavailable.is_none(), widget).inner;
    if let Some(reason) = unavailable {
        resp.on_disabled_hover_text(reason)
    } else {
        resp
    }
}

pub fn feature_button(
    ui: &mut Ui, p: &Pal, text: &str, kind: Kind, unavailable: Option<&str>,
) -> Response {
    feature_control(ui, unavailable, |ui| button(ui, p, text, kind))
}

pub(crate) fn glass_text_limit(p:&Pal)->Color32 {
    if glass::active(p) {glass::room_bounds(p.dark)[usize::from(p.dark)]} else {p.card}
}

fn link_ink(p: &Pal) -> Color32 {
    // Links may sit on the panel, card, text field, or tinted hover surface.
    // Keep the theme's hue and change only as much as the contrast requires.
    let room = if glass::active(p) { glass::room_bounds(p.dark) } else { [p.bg, p.card] };
    let surfaces = [p.bg, p.side, p.card, p.field, p.soft, p.soft_hover, room[0], room[1]].map(relative_luminance);
    let worst = |ink| {
        let l = relative_luminance(ink);
        surfaces.iter().map(|&bg| (l.max(bg) + 0.05) / (l.min(bg) + 0.05)).fold(f32::INFINITY, f32::min)
    };
    if worst(p.accent) >= 4.5 { return p.accent; }
    let endpoint = if worst(Color32::WHITE) >= worst(Color32::BLACK) { Color32::WHITE } else { Color32::BLACK };
    // Small steps with actual 8-bit colors avoid rounding below the threshold.
    (1..=64).map(|i| lerp(p.accent, endpoint, i as f32 / 64.))
        .find(|&ink| worst(ink) >= 4.5).unwrap_or(endpoint)
}

pub fn setup_link(ui: &mut Ui, p: &Pal, label: &str) -> Response {
    let label = crate::t(label);
    let ink=link_ink(p);
    ui.scope(|ui| {
        ui.visuals_mut().hyperlink_color=ink;
        ui.add(egui::Link::new(egui::RichText::new(label).font(f(T_HINT)).color(ink)))
    }).inner
}

pub fn setup_hyperlink(ui: &mut Ui, p: &Pal, label: &str, url: &str) -> Response {
    let label = crate::t(label);
    let ink=link_ink(p);
    ui.scope(|ui| {
        ui.visuals_mut().hyperlink_color=ink;
        ui.add(egui::Hyperlink::from_label_and_url(
            egui::RichText::new(label).font(f(T_HINT)).color(ink), url))
    }).inner
}

/// Some((reason, remedy_label)) disables the action and draws an independent link
/// inside the tooltip. The same link is in the normal focus order for keyboard users.
/// The bool reports help activation, never activation of the unavailable control.
pub fn feature_control_help(
    ui: &mut Ui,
    p: &Pal,
    unavailable: Option<(&str, &str)>,
    widget: impl FnOnce(&mut Ui) -> Response,
) -> (Response, bool) {
    let resp = ui.add_enabled_ui(unavailable.is_none(), widget).inner;
    let Some((reason, link_label)) = unavailable else { return (resp, false) };

    let mut popup_clicked = false;
    let resp = resp.on_disabled_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width.min(300.0));
        ui.label(reason);
        popup_clicked = setup_link(ui, p, link_label).clicked();
    });
    let inline_clicked = setup_link(ui, p, link_label)
        .on_hover_text(reason)
        .clicked();
    (resp, popup_clicked || inline_clicked)
}

pub fn feature_button_help(
    ui: &mut Ui, p: &Pal, text: &str, kind: Kind, unavailable: Option<(&str, &str)>,
) -> (Response, bool) {
    feature_control_help(ui, p, unavailable, |ui| button(ui, p, text, kind))
}

/// Ширина кнопки с такой подписью: по ней считают место для поля рядом.
pub fn button_width(ui: &Ui, text: &str) -> f32 {
    if matches!(text, "‹" | "›") {
        return CTL_H;
    }
    if matches!(text, "←" | "→") {
        return (ui.painter().layout_no_wrap(text.into(), fb(T_TEXT), Color32::WHITE).size().x + 2. * PAD_X).ceil();
    }
    let (_, label) = icon_parts(text);
    if label.is_empty() {
        return CTL_H;
    }
    // Chevron ink is much narrower than its slot. Reclaim that space in
    // the inspector, especially for groups with an applied-state suffix.
    let pad = if ui_icons::disclosure(text).is_some() { 8. } else { PAD_X };
    (content_width(ui, text, fb(T_TEXT)) + pad * 2.).ceil()
}

/// Кнопка, которая в тесном ряду сжимается до одной иконки, а подпись уходит в подсказку.
pub fn button_compact(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, compact: bool) -> Response {
    match icon_parts(text).0 {
        Some(c) if compact => {
            let (rect, resp) = ui.allocate_exact_size(vec2(CTL_H + 4.0, CTL_H), Sense::click());
            paint_button_glyph(ui, p, rect, &resp, (&c.to_string(), text), kind, true, None);
            resp.on_hover_text(ui_icons::button_name(text, kind))
        }
        _ => button(ui, p, text, kind),
    }
}

/// Reuse the text and shortcut of an existing action while distinguishing
/// the destination (e.g. editor tabs rather than video playback).
pub(crate) fn destination_button(ui: &mut Ui, p: &Pal, label: &str, destination: &str, kind: Kind, compact: bool) -> Response {
    let Some(icon) = icon_for(destination) else { return button_compact(ui, p, label, kind, compact) };
    let width = if compact { CTL_H + 4. } else { button_width(ui,label) };
    let (rect,resp) = ui.allocate_exact_size(vec2(width,CTL_H),Sense::click());
    if compact {
        paint_button_glyph(ui,p,rect,&resp,(&icon.to_string(),label),kind,true,None);
        resp.on_hover_text(crate::t(label))
    } else {
        paint_button_glyph(ui,p,rect,&resp,(label,label),kind,true,Some(icon));
        resp
    }
}

/// Centre caller-drawn contents on the same optical surface as the button.
/// The stable response rectangle remains the hit target and popup anchor.
pub(crate) fn painted_rect(ui: &Ui, p: &Pal, resp: &Response, r: Rect) -> Rect {
    if p.glass && resp.enabled() && ui.is_enabled() { glass::button_rect(ui,p,resp,r) } else {r}
}

/// In glass the accent is a surface colour. Fine strokes need foreground ink.
pub(crate) fn mark(p: &Pal) -> Color32 {
    if p.glass { p.text } else { p.accent }
}

pub fn paint_button(ui: &Ui, p: &Pal, rect: Rect, resp: &Response, text: &str, kind: Kind, enabled: bool) {
    paint_button_glyph(ui, p, rect, resp, (text, text), kind, enabled, None);
}

/// Keep the action of a field's trailing cross unambiguous to keyboard and
/// screen reader users, including fields where clearing also closes results.
pub(crate) fn clear_button(ui: &mut Ui, p: &Pal, name: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(CTL_H), Sense::click());
    paint_button_glyph(ui, p, r, &resp, ("✕", name), Kind::Soft, true, None);
    resp.on_hover_text(name)
}

/// Standard button frame and one accessible name for caller-painted vector content.
pub(crate) fn paint_named_button_frame(ui: &Ui, p: &Pal, rect: Rect, resp: &Response,
    label: &str, kind: Kind, enabled: bool,
) {
    paint_button_glyph(ui, p, rect, resp, ("", label), kind, enabled, None);
}

// A complete click may arrive between two paints. Keep its release visible
// without moving the label, the pointer target or the surrounding layout.
pub(crate) fn motion(ui:&Ui)->bool {
    !crate::logo::CALM.load(std::sync::atomic::Ordering::Relaxed)
        && !crate::performance::gaming() && ui.style().animation_time>0. && ui.input(|i|i.focused)
}

// Track the current destination, so rapid changes resume from the displayed position.
pub(crate) fn glide(ui:&Ui,id:Id,goal:f32,duration:f32)->f32{
    let now=ui.input(|i|i.time);
    let enabled=motion(ui) && duration>0.;
    let value=ui.ctx().data_mut(|d|{
        let state=d.get_temp_mut_or_insert_with::<(f32,f32,f64)>(id,||(goal,goal,now));
        if !enabled || now<state.2 {
            *state=(goal,goal,now);
            return goal;
        }
        let t=((now-state.2) as f32/duration).clamp(0.,1.);
        let at=if t>=1. {state.1} else {state.0+(state.1-state.0)*ease_out(t)};
        if goal!=state.1 {*state=(at,goal,now);}
        at
    });
    if value!=goal {ui.ctx().request_repaint();}
    value
}

#[test]
fn glide_retargets_without_jumps_and_obeys_reduced_motion(){
    let ctx=egui::Context::default();
    let sample=|time:f64,goal:f32,enabled:bool|{
        let mut v=-1.;
        ctx.run_ui(egui::RawInput{time:Some(time),focused:true,..Default::default()},|ui|{
            ui.style_mut().animation_time=if enabled {0.2}else{0.};
            v=glide(ui,Id::unique("rail_test"),goal,0.2);
        }).textures_delta.clear();
        v
    };
    assert_eq!(sample(0.,0.,true),0.);
    assert_eq!(sample(0.01,6.,true),0.);
    let mid=sample(0.06,6.,true);
    assert!(mid>0. && mid<6.);
    assert_eq!(sample(0.06,1.,true),mid);
    let back=sample(0.08,1.,true);
    assert!(back<mid && back>1.);
    assert_eq!(sample(0.4,1.,true),1.);
    assert_eq!(sample(0.41,5.,false),5.);
    assert_eq!(sample(0.42,5.,true),5.);
}

pub(crate) fn press_depth(ui: &Ui, resp: &Response) -> f32 {
    if !resp.enabled() { return 0.; }
    let pressed = resp.is_pointer_button_down_on() || resp.clicked();
    let key = resp.id.with("press_release");
    let now = ui.input(|i| i.time);
    let at = ui.ctx().data(|d| d.get_temp::<f64>(key));
    if !ui_icons::Skin::load(ui.ctx()).hover(ui, true) {
        if at.is_some() { ui.ctx().data_mut(|d| d.remove::<f64>(key)); }
        return f32::from(pressed);
    }
    if pressed {
        ui.ctx().data_mut(|d| d.insert_temp(key, now));
        if resp.clicked() { ui.ctx().request_repaint(); }
        return 1.;
    }
    let Some(at) = at else { return 0.; };
    let t = (now - at) / 0.145;
    if !(0.0..1.0).contains(&t) {
        ui.ctx().data_mut(|d| d.remove::<f64>(key));
        return 0.;
    }
    ui.ctx().request_repaint();
    (1. - t as f32).powi(2)
}

fn inset(ui: &Ui, p: &Pal, rect: Rect, radius: u8, depth: f32) {
    if depth <= 0. || p.glass { return; }
    let face = rect.shrink(1.);
    let shade=if p.dark {32.} else {22.};
    ui.painter().rect_filled(face,radius,Color32::from_black_alpha((shade*depth) as u8));
}

// UI tests address the actual interactive rect by its stable action label.
// This is independent of text shaping, the current animation and theme.
#[cfg(test)]
pub(crate) fn remember_button(ui:&Ui,label:&str,rect:Rect) {
    let pass=ui.ctx().cumulative_pass_nr();
    let bounds=rect.intersect(ui.clip_rect());
    if !bounds.is_positive(){return;}
    let id=Id::unique(("test_controls",label));
    ui.ctx().data_mut(|d| {
        let targets=d.get_temp_mut_or_default::<(u64,Vec<Rect>)>(id);
        if targets.0!=pass {targets.0=pass;targets.1.clear();}
        targets.1.push(bounds);
    });
}

#[cfg(test)]
pub(crate) fn test_button_rects(ctx:&egui::Context,label:&str)->Vec<Rect>{
    let id=Id::unique(("test_controls",label));
    let now=ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64,Vec<Rect>)>(id))
        .filter(|(pass,_)|*pass==now||*pass+1==now)
        .map_or_else(Vec::new,|(_,rects)|rects)
}

#[cfg(test)]
pub(crate) fn test_button_rect(ctx:&egui::Context,label:&str)->Option<Rect>{
    test_button_rects(ctx,label).last().copied()
}

fn paint_button_glyph(
    ui: &Ui, p: &Pal, rect: Rect, resp: &Response, (text, label): (&str, &str), kind: Kind,
    enabled: bool, glyph_override: Option<char>,
) {
    let enabled = enabled && ui.is_enabled();
    // Cancelling an export is distinct from stepping back through edits.
    let glyph_override = glyph_override.or_else(|| {
        (kind == Kind::Danger && text == "Отменить").then_some('\u{e4f6}')
    });
    resp.widget_info(|| {
        if let Some((expanded, title)) = ui_icons::disclosure(label) {
            let verb = if expanded { crate::t("Свернуть") } else { crate::t("Развернуть") };
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, crate::tf!("{verb} настройки «{title}»"))
        } else {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, ui_icons::button_name(label, kind))
        }
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    #[cfg(test)]
    remember_button(ui,label,rect);
    #[cfg(debug_assertions)]
    crate::selftest::usability::track(ui.ctx(), label, rect);
    let state = if enabled {
        Some((resp.id, resp.hovered() || resp.has_focus()))
    } else {
        icon_transition::clear_gear(ui, resp.id.with("cog_rotation"));
        if let Some(base) = glyph_override.or_else(||icon_parts(text).0)
            .or_else(|| if matches!(text,"‹"|"›"|"Ещё") {
                Some(match text { "‹"=>'\u{e138}',"›"=>'\u{e13a}',_=>'\u{e1fe}' })
            } else { text.chars().next().filter(|ch|ch.len_utf8()==text.len()) })
        {
            icon_transition::clear(ui,resp.id.with(base).with("gesture"));
        }
        None
    };
    if p.glass {
        glass::action(ui,p,rect,resp,text,kind,enabled,glyph_override,state);
        return;
    }
    let h = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered() && enabled, 0.12);
    let down = if enabled { press_depth(ui,resp) } else { 0. };
    let (bg, bg_h, fg) = match kind {
        Kind::Accent => (p.accent, p.accent_hover, p.on_accent),
        Kind::Soft => (p.soft, p.soft_hover, p.text),
        Kind::Danger => (p.danger_soft, lerp(p.danger_soft, p.danger, 0.25), p.danger),
        Kind::Ghost => (Color32::TRANSPARENT, p.danger_soft, p.danger),
    };
    let r=rect;
    let fill = lerp(bg, bg_h, h);
    let backdrop = if bg == Color32::TRANSPARENT { lerp(p.card, bg_h, h) } else { fill };
    let fg = if enabled { legible_ink(fg, backdrop) } else { fg };
    if kind == Kind::Ghost || text == "×" || text == "✕" {
        if enabled && h>0. {
            ui.painter().rect_filled(r.shrink(2.),8,bg_h.gamma_multiply(h*0.68));
        }
    } else {
        ui.painter().rect_filled(r,9,if enabled{fill}else{fill.gamma_multiply(0.5)});
    }
    inset(ui,p,r,8,down);
    if enabled && resp.has_focus() && !resp.hovered() {
        ui.painter().rect_stroke(r.shrink(2.),7,Stroke::new(1.5,fg),StrokeKind::Inside);
    }
    let fg = if enabled { fg } else { lerp(p.card,p.text,0.61) };
    let glyph = if matches!(text,"✕"|"×") {
        icon_parts("✕").0
    } else {
        text.chars().next().filter(|c| text.len() == c.len_utf8() && ('\u{e000}'..='\u{f8ff}').contains(c))
    };
    let has_icon = glyph.is_some() || icon_parts(text).0.is_some() || matches!(text, "‹" | "›" | "Ещё");
    let icon_col = if enabled && has_icon && matches!(kind, Kind::Accent | Kind::Soft) {
        accent_glyph_between(p, fg, bg, bg_h, backdrop, kind == Kind::Accent)
    } else { fg };
    match glyph {
        Some(c) => paint_ui_icon(ui, r.center(), c, ICON + 1.0,
            if icon_ink::protected(c) { fg } else { icon_col }, state),
        None if matches!(text, "‹" | "›") => {
            let arrow = if text == "‹" { '\u{e138}' } else { '\u{e13a}' };
            paint_ui_icon(ui, r.center(), arrow, ICON + 1.0, icon_col, state);
        }
        None => paint_content_with_glyph(ui, r.center(), text, fb(T_TEXT), fg, icon_col, state, glyph_override),
    }
    if resp.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

// Контур самолётика Telegram в координатах значка 24x24 и его разбиение на треугольники.
#[rustfmt::skip]
const TG_PTS: [[f32; 2]; 165] = [[16.906, 7.224], [16.939, 7.224], [16.979, 7.227], [17.023, 7.231], [17.071, 7.239], [17.122, 7.249], [17.174, 7.264], [17.226, 7.282], [17.277, 7.304], [17.326, 7.332], [17.371, 7.364], [17.542, 7.689], [17.547, 7.720], [17.552, 7.758], [17.556, 7.801], [17.561, 7.848], [17.564, 7.898], [17.566, 7.950], [17.568, 8.003], [17.568, 8.057], [17.566, 8.110], [17.562, 8.161], [17.491, 8.806], [17.390, 9.583], [17.264, 10.460], [17.120, 11.406], [16.964, 12.389], [16.801, 13.380], [16.637, 14.346], [16.479, 15.257], [16.332, 16.081], [16.202, 16.788], [16.147, 17.040], [16.083, 17.259], [16.011, 17.445], [15.933, 17.601], [15.849, 17.730], [15.761, 17.832], [15.669, 17.910], [15.574, 17.965], [15.478, 18.001], [15.382, 18.018], [15.178, 18.020], [14.982, 17.992], [14.792, 17.935], [14.607, 17.856], [14.424, 17.757], [14.242, 17.643], [14.059, 17.518], [13.872, 17.386], [13.680, 17.250], [13.482, 17.116], [13.178, 16.915], [12.896, 16.728], [12.632, 16.549], [12.378, 16.378], [12.131, 16.210], [11.885, 16.042], [11.635, 15.872], [11.375, 15.696], [11.100, 15.512], [10.804, 15.316], [10.505, 15.092], [10.311, 14.885], [10.210, 14.692], [10.188, 14.508], [10.235, 14.331], [10.338, 14.156], [10.485, 13.980], [10.662, 13.799], [10.859, 13.609], [11.062, 13.406], [11.196, 13.278], [11.468, 13.024], [11.843, 12.675], [12.285, 12.262], [12.759, 11.817], [13.230, 11.369], [13.662, 10.950], [14.019, 10.591], [14.267, 10.323], [14.369, 10.176], [14.373, 10.148], [14.372, 10.105], [14.365, 10.056], [14.357, 10.031], [14.346, 10.007], [14.332, 9.984], [14.313, 9.964], [14.291, 9.948], [14.267, 9.936], [14.243, 9.928], [14.217, 9.924], [14.164, 9.923], [14.112, 9.930], [14.064, 9.940], [13.985, 9.980], [13.811, 10.085], [13.542, 10.256], [13.178, 10.493], [12.719, 10.795], [12.166, 11.162], [11.517, 11.595], [10.774, 12.093], [9.936, 12.656], [9.003, 13.285], [8.860, 13.379], [8.721, 13.463], [8.584, 13.536], [8.449, 13.599], [8.318, 13.652], [8.189, 13.695], [8.063, 13.728], [7.940, 13.751], [7.819, 13.763], [7.701, 13.765], [7.561, 13.756], [7.402, 13.735], [7.225, 13.704], [7.036, 13.664], [6.838, 13.617], [6.634, 13.564], [6.428, 13.506], [6.224, 13.446], [6.026, 13.385], [5.836, 13.325], [5.616, 13.255], [5.407, 13.189], [5.214, 13.125], [5.040, 13.061], [4.886, 12.994], [4.757, 12.922], [4.654, 12.843], [4.582, 12.754], [4.542, 12.652], [4.539, 12.536], [4.555, 12.471], [4.588, 12.406], [4.636, 12.340], [4.701, 12.274], [4.783, 12.208], [4.880, 12.142], [4.994, 12.075], [5.124, 12.008], [5.270, 11.941], [5.432, 11.873], [6.446, 11.431], [7.391, 11.021], [8.265, 10.642], [9.070, 10.293], [9.805, 9.976], [10.470, 9.691], [11.064, 9.436], [11.590, 9.212], [12.045, 9.020], [12.430, 8.859], [13.353, 8.477], [14.132, 8.158], [14.781, 7.896], [15.315, 7.687], [15.748, 7.525], [16.095, 7.404], [16.370, 7.319], [16.587, 7.264], [16.761, 7.234]];
#[rustfmt::skip]
const TG_TRI: [[u16; 3]; 163] = [[164, 0, 1], [164, 1, 2], [164, 2, 3], [164, 3, 4], [164, 4, 5], [164, 5, 6], [164, 6, 7], [164, 7, 8], [164, 8, 9], [164, 9, 10], [164, 10, 11], [164, 11, 12], [164, 12, 13], [164, 13, 14], [164, 14, 15], [164, 15, 16], [164, 16, 17], [164, 17, 18], [164, 18, 19], [164, 19, 20], [164, 20, 21], [164, 21, 22], [164, 22, 23], [164, 23, 24], [164, 24, 25], [164, 25, 26], [164, 26, 27], [164, 27, 28], [164, 28, 29], [164, 29, 30], [164, 30, 31], [164, 31, 32], [164, 32, 33], [164, 33, 34], [164, 34, 35], [164, 35, 36], [164, 36, 37], [164, 37, 38], [164, 38, 39], [164, 39, 40], [164, 40, 41], [164, 41, 42], [164, 42, 43], [164, 43, 44], [164, 44, 45], [164, 45, 46], [164, 46, 47], [164, 47, 48], [164, 48, 49], [164, 49, 50], [164, 50, 51], [164, 51, 52], [164, 52, 53], [164, 53, 54], [164, 54, 55], [164, 55, 56], [164, 56, 57], [164, 57, 58], [164, 58, 59], [164, 59, 60], [164, 60, 61], [164, 61, 62], [62, 63, 64], [62, 64, 65], [62, 65, 66], [62, 66, 67], [62, 67, 68], [62, 68, 69], [62, 69, 70], [62, 70, 71], [62, 71, 72], [62, 72, 73], [62, 73, 74], [62, 74, 75], [62, 75, 76], [62, 76, 77], [62, 77, 78], [62, 78, 79], [62, 79, 80], [164, 62, 80], [164, 80, 81], [164, 81, 82], [164, 82, 83], [164, 83, 84], [164, 84, 85], [164, 85, 86], [164, 86, 87], [164, 87, 88], [164, 88, 89], [164, 89, 90], [164, 90, 91], [164, 91, 92], [164, 92, 93], [164, 93, 94], [164, 94, 95], [164, 95, 96], [164, 96, 97], [164, 97, 98], [164, 98, 99], [164, 99, 100], [164, 100, 101], [164, 101, 102], [164, 102, 103], [164, 103, 104], [164, 104, 105], [164, 105, 106], [164, 106, 107], [164, 107, 108], [164, 108, 109], [164, 109, 110], [164, 110, 111], [164, 111, 112], [164, 112, 113], [164, 113, 114], [164, 114, 115], [164, 115, 116], [164, 116, 117], [164, 117, 118], [164, 118, 119], [164, 119, 120], [164, 120, 121], [164, 121, 122], [164, 122, 123], [164, 123, 124], [164, 124, 125], [164, 125, 126], [164, 126, 127], [164, 127, 128], [164, 128, 129], [164, 129, 130], [164, 130, 131], [164, 131, 132], [164, 132, 133], [164, 133, 134], [164, 134, 135], [164, 135, 136], [164, 136, 137], [164, 137, 138], [164, 138, 139], [164, 139, 140], [164, 140, 141], [164, 141, 142], [164, 142, 143], [164, 143, 144], [164, 144, 145], [164, 145, 146], [164, 146, 147], [164, 147, 148], [164, 148, 149], [164, 149, 150], [164, 150, 151], [164, 151, 152], [164, 152, 153], [164, 153, 154], [164, 154, 155], [164, 155, 156], [164, 156, 157], [164, 157, 158], [164, 158, 159], [164, 159, 160], [164, 160, 161], [164, 161, 162], [162, 163, 164]];

/// Квадратная кнопка с самолётиком: открывает Telegram-канал приложения.
pub fn tg_button(ui: &mut Ui, p: &Pal, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let r=if p.glass {
        let face=glass::button_rect(ui,p,&resp,r);
        glass::paint(ui,p,face,glass::Face::Button,Some(&resp));
        glass::focus(ui,p,&resp,face);
        face
    }else{
        let h=ui.ctx().animate_bool_with_time(resp.id.with("h"),resp.hovered(),0.12);
        ui.painter().rect_filled(r,CornerRadius::same((size*0.28) as u8),lerp(p.soft,p.soft_hover,h));
        r
    };
    // самолётик из значка Telegram: тот же контур со складкой, залит одним цветом.
    // Контур вогнутый, поэтому рисуется заранее разбитым на треугольники, а тонкая линия по краю сглаживает его.
    let s = size * 0.56 / 13.03;
    let phase = symbol_phase(ui, resp.id.with("plane"), resp.hovered() || resp.has_focus());
    let tip = icon_transition::ease(phase);
    let bank = (std::f32::consts::PI * phase).sin();
    let turn = egui::emath::Rot2::from_angle(-0.2 * bank);
    let at = r.center() + vec2(1.7 * tip - 1.1 * bank, -1.65 * tip - 0.6 * bank) * size / 32.;
    let project = |q: &[f32;2]| at + turn * vec2((q[0] - 11.05) * s, (q[1] - 12.62) * s);
    let col = p.text;
    let mut mesh = egui::Mesh::default();
    for q in TG_PTS {
        mesh.colored_vertex(project(&q), col);
    }
    for t in TG_TRI {
        mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
    }
    let outline: Vec<egui::Pos2> = TG_PTS.iter().map(project).collect();
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().add(egui::Shape::closed_line(outline, Stroke::new(0.7, col)));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(crate::t("Telegram-канал FastClipper: новости и обновления"))
}

/// Сегменты с плашкой, которая плавно переезжает к выбранному. Возвращает true, если выбор сменился.
pub fn seg(ui: &mut Ui, p: &Pal, id: impl std::hash::Hash + std::fmt::Debug, items: &[&str], cur: &mut usize) -> bool {
    seg_padded(ui, p, id, items, cur, 12.0)
}

pub fn seg_padded(ui: &mut Ui, p: &Pal, id: impl std::hash::Hash + std::fmt::Debug, items: &[&str], cur: &mut usize, padding: f32) -> bool {
    let widths = segment_widths(ui, items, padding);
    seg_row(ui, p, Id::unique(("seg", id)), items, cur, &widths, false, false)
}

/// Не обрезает подписи, если крупный системный масштаб или импортированный шрифт
/// не позволяют уместить ряд. ID сегментов не меняются при смене ширины.
pub fn seg_fit(
    ui: &mut Ui, p: &Pal, id: impl std::hash::Hash + std::fmt::Debug, items: &[&str],
    cur: &mut usize,
) -> bool {
    let widths = segment_widths(ui, items, 12.0);
    let id = Id::unique(("seg", id));
    if widths.iter().sum::<f32>() + 6.0 <= ui.available_width() {
        seg_row(ui, p, id, items, cur, &widths, false, false)
    } else {
        egui::ScrollArea::horizontal()
            .id_salt(id.with("fit"))
            .show(ui, |ui| seg_row(ui, p, id, items, cur, &widths, true, false))
            .inner
    }
}

/// Keep the icons and hit targets stationary while the selection moves.
pub(crate) fn seg_stationary(
    ui:&mut Ui,p:&Pal,id:impl std::hash::Hash + std::fmt::Debug,items:&[&str],cur:&mut usize,
    padding:f32,
)->bool {
    let widths=segment_widths(ui,items,padding);
    let id=Id::unique(("seg",id));
    if widths.iter().sum::<f32>()+6. <= ui.available_width()+0.5 {
        seg_row(ui,p,id,items,cur,&widths,false,true)
    } else {
        egui::ScrollArea::horizontal().id_salt(id.with("fit"))
            .show(ui,|ui|seg_row(ui,p,id,items,cur,&widths,true,true)).inner
    }
}

fn segment_widths(ui: &Ui, items: &[&str], padding: f32) -> Vec<f32> {
    let font = fb(T_TEXT);
    items.iter().map(|t| (content_width(ui, t, font.clone()) + 2.0 * padding).ceil()).collect()
}

fn seg_row(
    ui: &mut Ui, p: &Pal, id: Id, items: &[&str], cur: &mut usize,
    widths: &[f32], scroll_focused: bool, stationary: bool,
) -> bool {
    if items.is_empty() {
        return false;
    }
    let font = fb(T_TEXT);
    let total: f32 = widths.iter().sum::<f32>() + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, CTL_H), Sense::hover());
    let mut changed = false;
    let mut x = rect.left() + 3.0;
    let mut boxes = vec![];
    for (i, w) in widths.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(*w, rect.height() - 6.0));
        let resp = ui.interact(r, id.with(i), Sense::click());
        if stationary {
            let hint = match items[i] {
                "Клипы" => Some("Мои клипы и черновики"),
                "Записи" => Some("Записи эфиров"),
                "Рабочий стол" => Some("Папки и ярлыки внутри FastClipper"),
                "Видео" => Some("Видео с компьютера и сайтов"),
                _ => None,
            };
            if let Some(hint) = hint {
                resp.clone().on_hover_text(crate::t(hint));
            }
        }
        if scroll_focused && resp.gained_focus() {
            resp.scroll_to_me(Some(egui::Align::Center));
        }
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
    if p.glass {
        glass::segments(ui,p,rect,id,items,*cur,&boxes);
        return changed;
    }
    // One rigid, eased indicator. Keep its trajectory in local coordinates.
    // If this row has no active item (e.g. Settings), leave it where it was.
    let none=*cur>=items.len();
    let c=(*cur).min(items.len()-1);
    let anchor=id.with(("choice",items.len(),rect.width().to_bits()));
    let hit=boxes[c].0;
    let (center,width)=(hit.center().x-rect.left(),hit.width());
    let last=anchor.with("last");
    let (x,w)=if none {
        ui.ctx().data(|d|d.get_temp::<(f32,f32)>(last)).unwrap_or((center,width))
    }else{
        ui.ctx().data_mut(|d|d.insert_temp(last,(center,width)));
        (center,width)
    };
    let duration=if stationary {0.165}else{0.14};
    let x=glide(ui,anchor.with("x"),x,duration);
    let w=glide(ui,anchor.with("w"),w,duration);
    let pill=Rect::from_center_size(pos2(rect.left()+x,hit.center().y),vec2(w,hit.height()));
    let show=glide(ui,anchor.with("show"),f32::from(!none),0.105);
    let pnt = ui.painter();
    pnt.rect_filled(rect, CornerRadius::same(10), p.soft);
    pnt.rect_filled(pill, CornerRadius::same(7), p.accent.gamma_multiply(show));
    let idle_icon = accent_glyph_between(p, p.text, p.soft, p.soft_hover, p.soft, false);
    // A selected navigation tab still has its unchanged high-contrast label.
    // Its accompanying icon can retain more color than an icon-only action.
    let selected_icon = accent_glyph_ink(p, p.on_accent, p.accent, false);
    for (i, (r, resp)) in boxes.iter().enumerate() {
        let hv = glide(ui,resp.id.with("hv"),f32::from(resp.hovered() && (i != c || none) && !pill.contains(r.center())),0.1);
        if hv > 0.0 {
            pnt.rect_filled(*r, CornerRadius::same(7), p.soft_hover.gamma_multiply(hv * 0.7));
        }
        resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),i==c&&!none,crate::t(items[i])));
        inset(ui,p,*r,6,press_depth(ui,resp));
        let under=pill.contains(r.center()) && show>0.5;
        let col=if under {p.on_accent}else{p.text};
        // The travelling selection pill is not always under its target label.
        // Contrast follows the painted surface at the icon, not the selection index.
        let icon_col = if !resp.enabled() { col }
            else if icon_parts(items[i]).0.is_some() || items[i] == "Ещё" {
                let x = (r.center().x - content_width(ui, items[i], font.clone()) / 2.0).round() + ICON / 2.0;
                let on_pill = pill.contains(pos2(x, r.center().y)) && show > 0.0;
                if on_pill && show > 0.995 && hv < 0.005 {
                    selected_icon
                } else if on_pill {
                    let actual = lerp(lerp(p.soft, p.accent, show), p.soft_hover, hv * 0.7);
                    accent_glyph_ink(p, col, actual, false)
                } else { idle_icon }
            } else { col };
        paint_content_with_icon(ui, r.center(), items[i], font.clone(), col, icon_col, Some((resp.id, resp.hovered())));
        if resp.has_focus() && !resp.hovered(){
            ui.painter().rect_stroke(r.shrink(1.0),CornerRadius::same(5),
                Stroke::new(1.5,if i==c&&!none {p.on_accent}else{p.text}),StrokeKind::Inside);
        }
    }
    changed
}

/// Ширина ряда сегментов с такими подписями: нужна, чтобы поставить ряд по центру.
pub fn seg_width(ui: &Ui, items: &[&str]) -> f32 {
    6.0 + items.iter().map(|t| (content_width(ui, t, fb(T_TEXT)) + 24.0).ceil()).sum::<f32>()
}

/// Переключатель с плавно едущим кружком.
pub fn toggle(ui: &mut Ui, p: &Pal, on: &mut bool) -> Response {
    toggle_height(ui,p,on,22.)
}

pub(crate) fn toggle_height(ui: &mut Ui,p: &Pal,on: &mut bool,hit_height: f32) -> Response {
    let (target, mut resp) = ui.allocate_exact_size(vec2(40.0, hit_height.max(22.)), Sense::click());
    let rect=Rect::from_center_size(target.center(), vec2(40.,22.));
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(||egui::WidgetInfo::selected(egui::Role::CheckBox,resp.enabled(),*on,""));
    if p.glass {
        glass::switch(ui,p,rect,&resp,*on);
        return resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let t=glide(ui,resp.id.with("toggle"),f32::from(*on),0.17);
    let pnt=ui.painter();
    pnt.rect_filled(rect,11,lerp(if p.dark {p.soft_hover}else{p.idle},p.accent,t));
    inset(ui,p,rect,10,press_depth(ui,&resp));
    let cx=rect.left()+11.+t*(rect.width()-22.);
    pnt.circle_filled(pos2(cx,rect.center().y),8.,Color32::WHITE);
    if resp.has_focus() && !resp.hovered() {
        pnt.rect_stroke(rect.expand(2.0),CornerRadius::same(13),egui::Stroke::new(1.5,p.text),egui::StrokeKind::Outside);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Галочка с подписью.
pub fn check(ui: &mut Ui, p: &Pal, on: &mut bool, text: &str) -> Response {
    let text = crate::t(text);
    let available=ui.available_width();
    let galley=if ui.layout().main_dir().is_vertical() {
        ui.painter().layout(text.to_string(),f(T_TEXT),p.text,(available-26.).max(60.))
    } else {
        ui.painter().layout_no_wrap(text.to_string(),f(T_TEXT),p.text)
    };
    let (rect, mut resp) = ui.allocate_exact_size(vec2(26.0 + galley.size().x, CTL_H.max(galley.size().y+6.)), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let b=Rect::from_center_size(pos2(rect.left()+9.,rect.center().y),Vec2::splat(18.));
    let pnt=ui.painter();
    resp.widget_info(||egui::WidgetInfo::selected(egui::Role::CheckBox,resp.enabled(),*on,text));
    if p.glass {
        glass::checkbox(ui,p,b,&resp,*on);
    }else{
        let t=if ui_icons::Skin::load(ui.ctx()).hover(ui,true){ui.ctx().animate_bool_with_time(resp.id,*on,0.14)}else{f32::from(*on)};
        pnt.rect_filled(b,5,lerp(p.soft_hover,p.accent,t));
        inset(ui,p,b,4,press_depth(ui,&resp));
        if t<0.95 {pnt.rect_stroke(b,5,Stroke::new(1.,p.muted.gamma_multiply(0.6*(1.-t))),StrokeKind::Inside);}
        if t>0.05 {
            let s=Stroke::new(2.1,p.on_accent.gamma_multiply(t));
            let (a,m,z)=(pos2(b.left()+4.5,b.center().y),pos2(b.left()+7.8,b.bottom()-5.),pos2(b.right()-4.,b.top()+5.));
            let draw=ease_out(t);
            pnt.line_segment([a,a+(m-a)*(draw/0.36).min(1.)],s);
            if draw>0.36 {pnt.line_segment([m,m+(z-m)*((draw-0.36)/0.64)],s);}
        }
        if resp.has_focus() && !resp.hovered(){
            pnt.rect_stroke(b.expand(2.),7,Stroke::new(1.5,p.text),StrokeKind::Outside);
        }
    }
    let top = label_top(pnt, &galley, rect.center().y);
    pnt.galley(pos2(rect.left()+26.,top),galley,p.text);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    fn type_after_change(initial: &str, event: egui::Event, shift: bool, expected: &str) {
        let ctx = egui::Context::default();
        let p = palette("dark");
        let mut text = initial.to_owned();
        for (frame, events) in [vec![], vec![event], vec![], vec![egui::Event::Text("н".into())]].into_iter().enumerate() {
            let mut events = events;
            events.insert(0, egui::Event::ModifiersChanged(egui::Modifiers {
                shift: shift && frame == 1, ..Default::default()
            }));
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| {
                let clear = !text.is_empty();
                let r = input_row(ui, &p, &mut text, "", |ui| {
                    let _ = button(ui, &p, "Найти", Kind::Accent);
                    if clear {
                        let _ = button(ui, &p, "✕", Kind::Soft);
                    }
                });
                if frame == 0 {
                    r.request_focus();
                } else {
                    assert!(r.has_focus(), "focus lost on frame {frame}");
                }
            }).textures_delta.clear();
        }
        assert_eq!(text, expected);
    }

    #[test]
    fn focus_after_first_letter() {
        type_after_change("", egui::Event::Text("И".into()), true, "Ин");
        type_after_change("", egui::Event::Text("и".into()), false, "ин");
    }

    #[test]
    fn focus_after_last_backspace() {
        type_after_change("И", egui::Event::Key {
            key: egui::Key::Backspace, physical_key: None, pressed: true,
            repeat: false, modifiers: Default::default(),
        }, false, "н");
    }
}

pub(crate) fn field_stroke(p: &Pal, focused: bool, hovered: bool) -> Stroke {
    // Platform cards supply their own paper and ink, independent of the
    // surrounding theme. Ordinary glass can sit on any part of the wallpaper.
    let backdrop = match (p.glass, p.glass_tint) {
        // The concave lip in liquid.frag is brighter than the black pigment.
        // Its brightest resting edge still lies in the dark room's range.
        (true, Some(Color32::BLACK)) => glass::room_bounds(true)[1],
        (true, Some(color)) => lerp(color, p.text, 0.04),
        (true, None) => lerp(glass_text_limit(p), p.text, 0.10),
        (false, Some(_)) => p.card,
        (false, None) => p.side,
    };
    let surfaces = [p.field, p.card, p.bg, backdrop].map(relative_luminance);
    let enough = |ink| {
        let l = relative_luminance(ink);
        surfaces.iter().all(|&bg| (l.max(bg) + 0.05) >= 3.15 * (l.min(bg) + 0.05))
    };
    if focused {
        let ink = if enough(p.accent) { p.accent } else { p.text };
        return Stroke::new(1.5, ink);
    }
    // Start from the field's own tint. Stop at the first neutral that
    // separates it from both adjacent surfaces, even with an OLED theme.
    let idle = (1..=24).map(|i| lerp(p.field, p.muted, i as f32 / 24.))
        .find(|&ink| enough(ink)).unwrap_or(p.text);
    Stroke::new(1., if hovered { lerp(idle, p.text, 0.36) } else { idle })
}

fn field_edge(ui: &Ui, p: &Pal, field: &Response, rect: Rect) {
    if field.enabled() && ui.is_enabled() && ui.is_rect_visible(rect) {
        let edge = field_stroke(p, field.has_focus(), field.hovered());
        ui.painter().rect_stroke(rect, if p.glass { 10 } else { 8 }, edge, StrokeKind::Inside);
    }
}

#[test]
fn idle_field_edges_contrast_with_both_surfaces() {
    for theme in ["dark", "light", "oled", "ny", "ny_dark", "glass_dark", "glass_light"] {
        for accent in ["", "000000", "ffffff", "959595"] {
            let p = palette_with(theme, accent, "");
            let idle = field_stroke(&p, false, false);
            let hover = field_stroke(&p, false, true);
            let focus = field_stroke(&p, true, false);
            assert_ne!(idle.color, hover.color, "{theme}");
            assert!(focus.width > idle.width);
            for stroke in [idle, hover, focus] {
                for surface in [p.field, p.card, p.side, p.bg, glass_text_limit(&p)] {
                    assert!(contrast_ratio(stroke.color, surface) >= 3., "{theme} {accent} {surface:?}");
                }
            }
        }
    }
}

#[test]
fn snow_fields_keep_a_legible_hint_and_idle_edge() {
    for theme in ["ny", "ny_dark"] {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let p = palette(theme);
        let edge = field_stroke(&p, false, false).color;
        apply_style(&ctx, &p);
        let mut field = Rect::NOTHING;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            assert!(contrast_ratio(ui.visuals().weak_text_color(), p.field) >= 4.5);
            assert!(contrast_ratio(edge, p.field) >= 3.);
            assert!(contrast_ratio(edge, p.card) >= 3.);
            field = input_row(ui, &p, &mut String::new(), "Фраза во всех записях", |ui| {
                button(ui, &p, "Поиск", Kind::Accent);
            }).rect;
        });
        out.textures_delta.clear();
        assert_eq!(field.height(), CTL_H);
        let edges = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.rect == field && r.stroke == Stroke::new(1., edge) && r.stroke_kind == StrokeKind::Inside));
        assert_eq!(edges.count(), 1, "{theme}");
    }
}

/// Поле ввода высотой как кнопка. width — полная ширина поля вместе с полями внутри.
pub fn input(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, width: f32) -> Response {
    input_ex(ui, p, text, hint, width, false, true)
}

pub fn input_ex(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, width: f32, password: bool, enabled: bool) -> Response {
    let hint = crate::t(hint);
    let input = egui::TextEdit::singleline(text)
        .hint_text(egui::RichText::new(hint).font(f(T_TEXT)).color(p.muted))
        .password(password)
        .desired_width(width.max(40.0))
        .font(f(T_TEXT));
    singleline_field(ui, p, enabled, input)
}

pub(crate) fn singleline_field(ui: &mut Ui, p: &Pal, enabled: bool, input: egui::TextEdit<'_>) -> Response {
    // TextEdit centres its line box, while buttons centre the visible ink.
    // The difference changes with the active UI face and pixel scale. Keep
    // the total vertical padding fixed so neither the caret nor the hit area
    // changes when the placeholder gives way to text.
    let paint = ui.painter();
    let regular = paint.layout_no_wrap("H".into(), f(T_TEXT), Color32::WHITE);
    let bold = paint.layout_no_wrap("H".into(), fb(T_TEXT), Color32::WHITE);
    let shift = (regular.size().y * 0.5 + label_top(paint, &bold, 0.)
        + bold.mesh_bounds.center().y - regular.mesh_bounds.center().y)
        .round_ties_even().clamp(-4., 4.) as i8;
    let margin = egui::Margin { left: 10, right: 10, top: 6 + shift, bottom: 6 - shift };
    let input = input.min_size(vec2(0., CTL_H)).align(egui::Align2::LEFT_CENTER);
    add_edit_field(ui, p, enabled, input, margin)
}

pub(crate) fn edit_field(ui: &mut Ui, p: &Pal, enabled: bool, input: egui::TextEdit<'_>) -> Response {
    add_edit_field(ui, p, enabled, input, egui::Margin::symmetric(10, 6))
}

fn add_edit_field(
    ui: &mut Ui, p: &Pal, enabled: bool, input: egui::TextEdit<'_>, margin: egui::Margin,
) -> Response {
    let slot = p.glass.then(|| ui.painter().add(egui::Shape::Noop));
    // Keep the frame geometry constant. The focus stroke is painted inward
    // so the text, caret and neighbouring actions never move on focus.
    let mut frame = egui::Frame::NONE.inner_margin(margin);
    if !p.glass { frame = frame.fill(p.field).corner_radius(8); }
    let field = ui.add_enabled(enabled, input.frame(frame));
    if let Some(slot) = slot { glass::behind_input(ui, p, &field, slot); }
    field_edge(ui, p, &field, field.rect);
    field
}

/// Ряд «поле и кнопки»: кнопки встают справа, поле занимает всё остальное место. Ряд не вылезает за край.
/// Кнопки в замыкании добавляются справа налево.
pub fn input_row(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, buttons: impl FnOnce(&mut Ui)) -> Response {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Переменное число кнопок (например, очистка) не должно менять ID поля.
        ui.scope(buttons);
        let w = ui.available_width();
        input(ui, p, text, hint, w)
    })
    .inner
}

/// Ряд «поле и кнопки» для пароля или токена: текст в поле скрыт точками.
pub fn secret_row(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, buttons: impl FnOnce(&mut Ui)) -> Response {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.scope(buttons);
        let w = ui.available_width();
        input_ex(ui, p, text, hint, w, true, true)
    })
    .inner
}

/// Ряд «путь и кнопки»: путь показан в сером поле, руками не правится.
pub fn path_row(ui: &mut Ui, p: &Pal, path: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        buttons(ui);
        let w = ui.available_width();
        let mut s = path.to_string();
        input_ex(ui, p, &mut s, "", w, false, false);
    });
}

/// Подпись в форме: колонка одной ширины, текст по середине строки.
pub fn form_label(ui: &mut Ui, p: &Pal, text: &str, width: f32, muted: bool) {
    let text = crate::t(text);
    let (r, _) = ui.allocate_exact_size(vec2(width, CTL_H), Sense::hover());
    let ink = if muted { p.muted } else { p.text };
    let paint = ui.painter_at(r);
    let line = paint.layout_no_wrap(text.into(), f(T_TEXT), ink);
    let y = label_top(&paint, &line, r.center().y);
    paint.galley(pos2(r.left(), y), line, ink);
}

/// Пустое состояние списка: иконка, строка и подсказка по центру свободного места.
pub fn empty(ui: &mut Ui, p: &Pal, ic: char, title: &str, hint: &str) {
    let (title, hint) = (crate::t(title), crate::t(hint));
    let r = ui.available_rect_before_wrap();
    let c = pos2(r.center().x, r.top() + (r.height() * 0.42).clamp(60.0, 400.0));
    icon(ui, c - vec2(0.0, 34.0), ic, 36.0, p.idle);
    ui.painter().text(c + vec2(0.0, 6.0), Align2::CENTER_CENTER, title, fb(T_HEAD), p.text);
    if !hint.is_empty() {
        let g = ui.painter().layout(hint.to_string(), f(T_HINT), p.muted, (r.width() - 48.0).min(520.0));
        ui.painter().galley(pos2(c.x - g.size().x / 2.0, c.y + 22.0), g, p.muted);
    }
}

/// Своя палитра: квадрат насыщенности и яркости, полоса оттенка и поле #rrggbb. Возвращает true, если цвет сменили.
pub fn color_picker(ui: &mut Ui, p: &Pal, col: &mut Color32, width: f32, height: f32) -> bool {
    use egui::epaint::{Hsva, Mesh};
    let id = ui.scope_id().with("fc_picker");
    // оттенок помним сами: у серого и чёрного его из цвета не восстановить, ползунок прыгал бы в ноль
    // вместе с оттенком помним цвет, который сами выставили: если снаружи он тот же, оттенок наш
    let mut hsv: [f32; 3] = ui
        .data(|d| d.get_temp::<([f32; 3], Color32)>(id))
        .filter(|(_, c)| *c == *col)
        .map(|(h, _)| h)
        .unwrap_or_else(|| {
            let h = Hsva::from(*col);
            [h.h, h.s, h.v]
        });
    let mut changed = false;
    let (sq, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    if let Some(pp) = resp.interact_pointer_pos() {
        hsv[1] = ((pp.x - sq.left()) / sq.width()).clamp(0.0, 1.0);
        hsv[2] = 1.0 - ((pp.y - sq.top()) / sq.height()).clamp(0.0, 1.0);
        changed = true;
    }
    const N: u32 = 24;
    let mut mesh = Mesh::default();
    for yi in 0..=N {
        for xi in 0..=N {
            let (s, v) = (xi as f32 / N as f32, 1.0 - yi as f32 / N as f32);
            mesh.colored_vertex(pos2(sq.left() + s * sq.width(), sq.top() + (1.0 - v) * sq.height()), Hsva::new(hsv[0], s, v, 1.0).into());
            if xi < N && yi < N {
                let i = yi * (N + 1) + xi;
                mesh.add_triangle(i, i + 1, i + N + 1);
                mesh.add_triangle(i + 1, i + N + 1, i + N + 2);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(sq, CornerRadius::same(2), Stroke::new(1.0, p.border), StrokeKind::Inside);
    let now: Color32 = Hsva::new(hsv[0], hsv[1], hsv[2], 1.0).into();
    let knob = pos2(sq.left() + hsv[1] * sq.width(), sq.top() + (1.0 - hsv[2]) * sq.height());
    let pnt = ui.painter().with_clip_rect(sq.expand(10.0));
    pnt.circle_filled(knob, 9.0, now);
    pnt.circle_stroke(knob, 9.0, Stroke::new(2.0, Color32::WHITE));
    pnt.circle_stroke(knob, 10.5, Stroke::new(1.0, Color32::from_black_alpha(120)));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    ui.add_space(GAP_XS);
    // полоса оттенка
    let (hb, hresp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
    if let Some(pp) = hresp.interact_pointer_pos() {
        hsv[0] = ((pp.x - hb.left()) / hb.width()).clamp(0.0, 0.999);
        changed = true;
    }
    let bar = hb.shrink2(vec2(0.0, 4.0));
    let mut mesh = Mesh::default();
    const H: u32 = 48;
    for i in 0..=H {
        let t = i as f32 / H as f32;
        let c: Color32 = Hsva::new(t.min(0.999), 1.0, 1.0, 1.0).into();
        let x = bar.left() + t * bar.width();
        mesh.colored_vertex(pos2(x, bar.top()), c);
        mesh.colored_vertex(pos2(x, bar.bottom()), c);
        if i < H {
            mesh.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
            mesh.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    let hk = pos2(bar.left() + hsv[0] * bar.width(), bar.center().y);
    let pure: Color32 = Hsva::new(hsv[0], 1.0, 1.0, 1.0).into();
    ui.painter().circle_filled(hk, 9.0, pure);
    ui.painter().circle_stroke(hk, 9.0, Stroke::new(2.0, Color32::WHITE));
    ui.painter().circle_stroke(hk, 10.5, Stroke::new(1.0, Color32::from_black_alpha(120)));
    if hresp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if changed {
        // цвет считается после ползунка оттенка: раньше брался до него, и ползунок отскакивал назад
        *col = Hsva::new(hsv[0], hsv[1], hsv[2], 1.0).into();
    }
    ui.data_mut(|d| d.insert_temp(id, (hsv, *col)));
    ui.add_space(GAP_S);
    // код цвета: можно вписать или вставить свой
    ui.horizontal(|ui| {
        let (chip, _) = ui.allocate_exact_size(vec2(CTL_H, CTL_H), Sense::hover());
        ui.painter().rect_filled(chip, CornerRadius::same(9), *col);
        ui.painter().rect_stroke(chip, CornerRadius::same(9), Stroke::new(1.0, p.border), StrokeKind::Inside);
        let hid = id.with("hex");
        let focused = ui.memory(|m| m.has_focus(hid));
        let mut txt = if focused { ui.data(|d| d.get_temp::<String>(hid)).unwrap_or_default() } else { format!("#{}", to_hex(*col)) };
        let r = singleline_field(ui, p, true, egui::TextEdit::singleline(&mut txt)
            .id(hid).desired_width(110.0).font(FontId::monospace(13.0)));
        if r.changed()
            && let Some(c) = parse_hex(&txt) {
            *col = c;
            changed = true;
            }
        ui.data_mut(|d| d.insert_temp(hid, txt));
        label(ui, p, crate::t("код цвета, например #9146ff"), T_HINT, true);
    });
    changed
}

/// Keep function names at the leading edge and the exact model names at
/// the trailing edge. Only stack when both labels would no longer fit.
pub(crate) fn model_heading(ui:&mut Ui,p:&Pal,feature:&str,model:&str)->(egui::Rect,egui::Rect) {
    let a=ui.painter().layout_no_wrap(feature.to_owned(),fb(T_TEXT),p.text).size().x.ceil();
    let b=ui.painter().layout_no_wrap(model.to_owned(),f(T_TEXT),p.muted).size().x.ceil();
    let left=|ui:&mut Ui|ui.add(egui::Label::new(egui::RichText::new(feature).font(fb(T_TEXT)).color(p.text)).wrap()).rect;
    let right=|ui:&mut Ui|ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
        ui.add(egui::Label::new(egui::RichText::new(model).font(f(T_TEXT)).color(p.muted)).wrap()).rect
    }).inner;
    if ui.available_width() < a+b+GAP_L {
        let first=left(ui);
        let second=ui.horizontal(|ui|right(ui)).inner;
        (first, second)
    } else {
        ui.horizontal(|ui|{let first=left(ui);(first,right(ui))}).inner
    }
}

/// Keep the action under its model, including on narrow first-run panels.
/// Move actions to the next line when status and buttons would collide.
pub(crate) fn model_details(
    ui: &mut Ui, p: &Pal, status: &str, speech: bool, buttons: &[&str],
    action: impl FnOnce(&mut Ui),
) {
    let gap = ui.spacing().item_spacing.x;
    let actions = buttons.iter().map(|name| button_width(ui, name)).sum::<f32>()
        + buttons.len().saturating_sub(1) as f32 * gap;
    let message = |ui: &mut Ui| {
        ui.set_min_height(CTL_H);
        wrap(ui, p, status, T_HINT, true);
        if speech { speech_help(ui, p); }
    };
    let trailing = |ui: &mut Ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true), action);
    };
    let room = ui.available_width() - actions - GAP_L;
    let min_status = ui.painter().layout_no_wrap(status.into(), f(T_HINT), p.muted).size().x
        + if speech { 22. + gap } else { 0. };
    if room < min_status.min(170.) {
        ui.horizontal_wrapped(message);
        ui.horizontal(trailing);
    } else {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2(room, CTL_H),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), message);
            trailing(ui);
        });
    }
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

/// An egui modal remembers the previous content height, including a short
/// loading state. Give the viewport its current budget on every frame.
/// Vertical auto-shrink still fits short dialogs to their actual contents.
pub(crate) fn modal_scroll(height: f32) -> egui::ScrollArea {
    egui::ScrollArea::vertical().min_scrolled_height(height).max_height(height)
}

/// Keep wrapped action rows outside the scrolling content of a dialog.
pub(crate) fn modal_footer_space(ui: &Ui, labels: &[&str]) -> f32 {
    let gap = ui.spacing().item_spacing;
    let mut used = 0.;
    let mut rows = 1;
    for label in labels {
        let width = button_width(ui, label);
        if used > 0. && used + width > ui.available_width() {
            rows += 1;
            used = 0.;
        }
        used += width + gap.x;
    }
    GAP_S + rows as f32 * (CTL_H + gap.y)
}

pub fn card(p: &Pal) -> egui::Frame {
    if p.glass {
        // Start with an opaque fallback: no text or video can bleed through
        // a dialog during its sizing pass, transition, or on a lost GL device.
        return egui::Frame::new().fill(p.card)
            .stroke(Stroke::new(1., Color32::TRANSPARENT)).corner_radius(17).inner_margin(GAP_L as i8);
    }
    egui::Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(GAP_L as i8)
}

pub fn panel(p: &Pal) -> egui::Frame {
    let fill = if glass::active(p) { p.text.gamma_multiply(0.038) } else { p.field };
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(12)).inner_margin(GAP_M as i8)
}

pub fn slider_u32(ui: &mut Ui, v: &mut u32, lo: u32, hi: u32, suffix: &str) -> bool {
    number(ui,egui::Slider::new(v, lo..=hi).suffix(suffix)).changed()
}

/// Короткие интервалы оставляем в секундах. Сначала округляем всё значение,
/// чтобы при переходе через минуту не появлялось «0:60.00».
pub fn time_label(seconds: f64, decimals: usize) -> String {
    let decimals = decimals.min(3);
    let scale = 10_u64.pow(decimals as u32);
    let ticks = (seconds.abs() * scale as f64).round() as u64;
    let whole = ticks / scale;
    let sign = if seconds < 0.0 && ticks > 0 { "-" } else { "" };
    let fraction = if decimals == 0 { String::new() } else { format!(".{:0decimals$}", ticks % scale) };
    if whole < 60 {
        crate::tf!("{sign}{whole}{fraction} с")
    } else if whole < 3600 {
        format!("{sign}{}:{:02}{fraction}", whole / 60, whole % 60)
    } else {
        format!("{sign}{}:{:02}:{:02}{fraction}", whole / 3600, whole / 60 % 60, whole % 60)
    }
}

/// Принимает секунды, М:СС и Ч:ММ:СС. Знак относится ко всему интервалу.
pub fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().trim_end_matches(['с', 's']).trim().replace(',', ".");
    let (sign, text) = if let Some(t) = text.strip_prefix(['-', '−']) {
        (-1.0, t)
    } else {
        (1.0, text.strip_prefix('+').unwrap_or(&text))
    };
    let mut parts = text.rsplit(':');
    let seconds = parts.next()?;
    if !seconds.bytes().all(|c| c.is_ascii_digit() || c == b'.') { return None; }
    let seconds = seconds.parse::<f64>().ok()?;
    if !seconds.is_finite() { return None; }
    let Some(minutes) = parts.next() else { return Some(sign * seconds); };
    let integer = |s: &str| s.bytes().all(|c| c.is_ascii_digit()).then(|| s.parse::<u32>().ok()).flatten();
    let minutes = integer(minutes)?;
    let hours = match parts.next() {
        Some(h) if minutes < 60 => integer(h)?,
        Some(_) => return None,
        None => 0,
    };
    if seconds >= 60.0 || parts.next().is_some() { return None; }
    Some(sign * (hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds))
}

pub fn time_field(value: &mut f64, decimals: usize) -> egui::DragValue<'_> {
    egui::DragValue::new(value).fixed_decimals(decimals)
        .custom_formatter(move |v, _| time_label(v, decimals))
        .custom_parser(parse_time).update_while_editing(false)
}

#[cfg(test)]
mod time_tests {
    use super::{parse_time, time_label};

    #[test]
    fn displays_clocks_without_invalid_seconds_at_rounding_boundaries() {
        assert_eq!(time_label(0.5, 2), "0.50 с");
        assert_eq!(time_label(59.999, 2), "1:00.00");
        assert_eq!(time_label(574.5, 2), "9:34.50");
        assert_eq!(time_label(600.0, 1), "10:00.0");
        assert_eq!(time_label(3599.96, 1), "1:00:00.0");
        assert_eq!(time_label(-3610.25, 2), "-1:00:10.25");
        assert_eq!(time_label(10800.0, 0), "3:00:00");
    }

    #[test]
    fn accepts_seconds_or_clock_in_time_fields() {
        for value in ["574.5", "574,50 с", "9:34,5", "0:09:34.50"] {
            assert_eq!(parse_time(value), Some(574.5));
        }
        assert_eq!(parse_time("−1:00:10,25"), Some(-3610.25));
        for invalid in ["", ":", "1:", "1:60", "1:60:00", "1:0:0:0", "NaN", "inf", "1:-03", "1.5:00"] {
            assert_eq!(parse_time(invalid), None);
        }
    }
}

/// Число с кнопками − и +: можно вписать руками.
pub fn stepper(ui: &mut Ui, p: &Pal, v: &mut f64, step: f64, lo: f64, hi: f64, dec: usize, unit: &str) -> bool {
    let mut changed = false;
    if button_sized(ui, p, "−", Kind::Soft, CTL_H).clicked() {
        *v = (*v - step).clamp(lo, hi);
        changed = true;
    }
    let field = if matches!(unit, " с" | " s") {
        time_field(v, dec)
    } else {
        egui::DragValue::new(v).fixed_decimals(dec).suffix(unit)
    };
    let r = number(ui,field.range(lo..=hi).speed(step / 4.0));
    changed |= r.changed();
    if button_sized(ui, p, "+", Kind::Soft, CTL_H).clicked() {
        *v = (*v + step).clamp(lo, hi);
        changed = true;
    }
    changed
}

/// A fixed-height track for both queues. At zero, leave it empty instead of
/// painting a minimum-width accent that would imply completed work.
pub(crate) fn queue_progress(ui: &mut Ui, p: &Pal, fraction: f32) {
    let (track, response) = ui.allocate_exact_size(vec2(ui.available_width(), 5.), Sense::hover());
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::Role::ProgressIndicator);
        if fraction.is_finite() {
            info.value = Some((fraction.clamp(0., 1.) as f64 * 100.).floor());
        }
        info
    });
    ui.painter().rect_filled(track, 3., p.soft_hover);
    if fraction.is_finite() && fraction > 0. {
        let mut fill = track;
        fill.set_width(track.width() * fraction.min(1.));
        ui.painter().rect_filled(fill, 3., mark(p));
    }
}

pub fn line(ui: &mut Ui, p: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.border);
}

pub fn dot(ui: &Ui, c: egui::Pos2, r: f32, col: Color32) {
    ui.painter().circle_filled(c, r, col);
}

/// Кнопка, которая может быть выключенной на вид: тусклая и без подсветки. Нажатие всё равно приходит,
/// чтобы показать подсказку, чего не хватает. compact — сжать до иконки, как в `button_compact`.
pub fn button_dim(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, enabled: bool, compact: bool) -> Response {
    ui.add_enabled_ui(enabled,|ui|match icon_parts(text).0 {
        Some(c) if compact => {
            let (rect, resp) = ui.allocate_exact_size(vec2(CTL_H + 4.0, CTL_H), Sense::click());
            paint_button_glyph(ui, p, rect, &resp, (&c.to_string(), text), kind, enabled, None);
            // Reordering supplies its own direction-specific hint.
            if matches!(text, "↑" | "↓") { resp } else { resp.on_hover_text(ui_icons::button_name(text, kind)) }
        }
        _ => {
            let (rect, resp) = ui.allocate_exact_size(vec2(button_width(ui, text), CTL_H), Sense::click());
            paint_button(ui, p, rect, &resp, text, kind, enabled);
            resp
        }
    }).inner
}

/// Кнопка заданной ширины: для рядов, где две кнопки делят место по длине своих подписей.
pub fn button_exact(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, width: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, CTL_H), Sense::click());
    paint_button(ui, p, rect, &resp, text, kind, true);
    resp
}

/// Keep the action's accessible name and stable test key when only its
/// compact caption or icon fits. The same painter handles every theme.
pub(crate) fn compact_action(
    ui: &mut Ui, p: &Pal, action: &str, display: &str, width: f32,
) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(width, CTL_H), Sense::click());
    paint_button_glyph(ui, p, r, &resp, (display, action), Kind::Soft, true, None);
    resp
}

#[cfg(test)]
pub(crate) fn static_editor_icons<R>(ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> R) -> R {
    ui_icons::Skin::with_hover_policy(ui, true, draw)
}

pub(crate) fn fixed_route_icons<R>(ui:&mut Ui,draw:impl FnOnce(&mut Ui)->R)->R {
    ui_icons::Skin::with_hover_policy(ui,false,draw)
}

pub(crate) fn editor_tools_hover<R>(ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> R) -> R {
    ui_icons::Skin::with_hover_policy(ui, false, draw)
}

/// Give feedback only for a nonempty payload actually queued to the native clipboard.
pub(crate) fn clipboard_button(
    ui: &mut Ui, p: &Pal, label: &str, enabled: bool, compact: bool, payload: impl FnOnce() -> Option<String>,
) -> (Response, bool) {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(if compact {CTL_H+4.} else {button_width(ui,label)}, CTL_H), Sense::click());
        let key = response.id.with("clipboard_queued");
        let now = ui.input(|i| i.time);
        let previous=ui.ctx().data(|d| d.get_temp::<f64>(key)).is_some_and(|t|(0.0..1.15).contains(&(now-t)));
        let text=if enabled && (response.clicked() || previous){payload().filter(|s|!s.trim().is_empty())}else{None};
        let stamp=text.as_ref().map(egui::Id::unique);
        if response.clicked() || stamp.is_none() || stamp!=ui.ctx().data(|d|d.get_temp::<egui::Id>(key.with("text"))){
            ui.ctx().data_mut(|d|d.remove::<f64>(key));
        }
        let queued=enabled && response.clicked() && text
            .is_some_and(|text| {
                ui.ctx().copy_text(text);
                ui.ctx().data_mut(|d|{d.insert_temp(key,now);d.insert_temp(key.with("text"),stamp.unwrap());});
                true
            });
        let marked = enabled && ui.ctx().data(|d| d.get_temp::<f64>(key))
            .is_some_and(|t| (0.0..1.15).contains(&(now-t)));
        if marked { ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(1.15)); }
        let mark=marked.then_some('\u{e182}');
        let spoken = marked.then(|| crate::tf!("{label} · скопировано"));
        let name = spoken.as_deref().unwrap_or(label);
        if compact {
            let icon=mark.unwrap_or('\u{e1ca}').to_string();
            paint_button_glyph(ui,p,rect,&response,(&icon,name),Kind::Soft,enabled,None);
        } else {
            paint_button_glyph(ui,p,rect,&response,(label,name),Kind::Soft,enabled,mark);
        }
        (response, queued)
    }).inner
}

#[test]
fn editor_copy_only_acknowledges_a_nonempty_native_clipboard_command() {
    use egui::{Event, OutputCommand, PointerButton, RawInput};
    for compact in [false,true] {
        let ctx=egui::Context::default();
        setup_fonts(&ctx);
        let p=palette("dark");
        apply_style(&ctx,&p);
        let mut at=pos2(14.,14.);
        let mut id=Id::unique("clipboard_fixture");
        let mut queued=false;
        let mut run=|t,events,enabled,payload:&str|{
            let mut out=ctx.run_ui(RawInput{events,time:Some(t),..Default::default()},|ui|{
                let (response,ok)=static_editor_icons(ui,|ui|
                    clipboard_button(ui,&p,"Скопировать",enabled,compact,||Some(payload.into())));
                at=response.rect.center();
                id=response.id;
                queued=ok;
            });
            out.textures_delta.clear();
            (out,at,id,queued)
        };
        let (_,at,id,_)=run(0.,vec![],true,"Отрывок нового клипа");
        let down=|pressed|Event::PointerButton{pos:at,button:PointerButton::Primary,pressed,modifiers:Default::default()};
        let (hover,_,_,queued)=run(0.1,vec![Event::PointerMoved(at)],true,"Отрывок нового клипа");
        assert!(!queued && hover.platform_output.commands.is_empty());
        assert!(ctx.data(|d| d.get_temp::<f64>(id.with("clipboard_queued"))).is_none());
        run(0.2,vec![down(true)],true,"   ");
        let (empty,_,_,queued)=run(0.3,vec![down(false)],true,"   ");
        assert!(!queued && empty.platform_output.commands.is_empty());
        run(0.4,vec![down(true)],true,"Отрывок нового клипа");
        let (actual,_,_,queued)=run(0.5,vec![down(false)],true,"Отрывок нового клипа");
        assert!(queued);
        assert!(actual.platform_output.commands.iter().any(|cmd|matches!(cmd,OutputCommand::CopyText(text) if text=="Отрывок нового клипа")));
        assert_eq!(ctx.data(|d|d.get_temp::<f64>(id.with("clipboard_queued"))),Some(0.5));
        run(0.6,vec![],true,"Другой текст");
        assert!(ctx.data(|d|d.get_temp::<f64>(id.with("clipboard_queued"))).is_none());
    }
}

#[test]
fn disabled_editor_scope_restores_the_parent_motion_policy() {
    let ctx=egui::Context::default();
    ctx.run_ui(egui::RawInput {focused:true,..Default::default()},|ui|{
        let allowed=|ui:&Ui|ui_icons::Skin::load(ui.ctx()).hover(ui,true);
        assert!(allowed(ui));
        static_editor_icons(ui,|ui|{
            assert!(!allowed(ui));
            editor_tools_hover(ui,|ui|assert!(allowed(ui)));
            assert!(!allowed(ui));
        });
        fixed_route_icons(ui,|ui|assert!(allowed(ui)));
        assert!(allowed(ui));
        ui.add_enabled_ui(false,|ui|editor_tools_hover(ui,|ui|assert!(!allowed(ui))));
    }).textures_delta.clear();
}

mod speech;
pub(crate) use speech::{speech_choices, speech_help, speech_picker, speech_ready};

/// Маленький значок подсказки: длинное пояснение живёт в его тултипе.
pub fn help(ui: &mut Ui, p: &Pal, text: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    help_at(ui, p, r.center(), resp.id, resp.hovered());
    resp.on_hover_text(crate::t(text))
}

pub fn help_at(ui: &Ui, p: &Pal, c: egui::Pos2, id: Id, hovered: bool) {
    let skin = ui_icons::Skin::load(ui.ctx());
    let phase = symbol_phase(ui, id.with("question"), hovered);
    let neutral = lerp(p.muted, p.text, icon_transition::ease(phase));
    let col = if ui.is_enabled() && !p.glass {
        accent_glyph_between(p, neutral, p.card, p.soft_hover, p.card, false)
    } else { neutral };
    skin.help_outline(ui, c, 17.0, col);
    skin.help_mark(ui, c, 17.0, col, phase);
}

/// Всплывающая плашка с итогом действия: стоит над нижним краем карточки, поверх всего.
/// kind: 0 — обычное, 1 — получилось, 2 — не получилось. k — видимость от 0 до 1.
/// Возвращает (нажата кнопка действия, плашку закрыли).
pub fn toast(ctx: &egui::Context, p: &Pal, anchor: egui::Pos2, max_w: f32, text: &str, kind: u8, action: Option<&str>, k: f32) -> (bool, bool) {
    let col = match kind {
        1 => p.ok,
        2 => p.danger,
        _ => p.accent,
    };
    let (mut act, mut close) = (false, false);
    let pos = anchor + vec2(0.0, (1.0 - k) * 12.0);
    egui::Area::new(Id::unique("fc_toast")).order(egui::Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(pos).constrain(false).show(ctx, |ui| {
        ui.multiply_opacity(k);
        let fill = if p.dark { lerp(p.card, Color32::WHITE, 0.07) } else { p.card };
        let frame = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0, lerp(p.border, col, 0.55)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 })
            .shadow(egui::Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 45 }) });
        let mut action_left = None;
        let r = glass::notification(ui, p, frame, |ui| {
            ui.set_max_width(max_w);
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(20.0, 22.0), Sense::hover());
                let c = ir.center();
                let badge = Rect::from_center_size(c, vec2(18., 18.));
                let on = if glass::paint(ui, p, badge, glass::Face::Thumb, None) {
                    if kind == 0 { p.text } else { col }
                } else {
                    ui.painter().circle_filled(c, 9.0, col);
                    if kind == 0 { p.on_accent } else if p.dark { hex(0x18181b) } else { Color32::WHITE }
                };
                if kind == 1 {
                    let s = Stroke::new(2.0, on);
                    let m = c + vec2(-1.2, 3.2);
                    ui.painter().line_segment([c + vec2(-4.2, 0.2), m], s);
                    ui.painter().line_segment([m, c + vec2(4.4, -3.4)], s);
                } else {
                    ui.painter().text(c + vec2(0.0, -0.5), Align2::CENTER_CENTER, if kind == 2 { "!" } else { "i" }, fb(13.0), on);
                }
                let tw = max_w - 40.0 - action.map(|a| button_width(ui, a) + 12.0).unwrap_or(0.0);
                let g = ui.painter().layout(text.to_string(), f(T_TEXT), p.text, tw.max(120.0));
                let (tr, _) = ui.allocate_exact_size(vec2(g.size().x, g.size().y.max(22.0)), Sense::hover());
                ui.painter().galley(pos2(tr.left(), tr.center().y - g.size().y / 2.0), g, p.text);
                if let Some(a) = action {
                    ui.add_space(4.0);
                    let response = button(ui, p, a, Kind::Accent);
                    action_left = Some(response.rect.left());
                    act = response.clicked();
                }
            });
        })
            .response;
        // The last registered hit area wins in egui. A click over the
        // action must never also match the dismiss area of the notification.
        let mut dismiss = r.rect;
        if let Some(left) = action_left {
            dismiss.max.x = (left - 4.0).max(dismiss.min.x);
        }
        close = ui.interact(dismiss, r.id.with("dismiss"), Sense::click()).clicked() && !act;
    });
    (act, close)
}


#[test]
fn toast_uses_a_single_optical_body_for_each_notice_and_keeps_plain_themes() {
    fn inspect(shape: &egui::Shape, bodies: &mut usize, fills: &mut usize) {
        match shape {
            egui::Shape::Callback(c) if c.rect.width() > 200. => *bodies += 1,
            egui::Shape::Rect(r) if r.rect.width() > 200. && r.fill != Color32::TRANSPARENT => *fills += 1,
            egui::Shape::Vec(children) => {
                for child in children { inspect(child, bodies, fills); }
            }
            _ => {}
        }
    }
    for name in ["glass_dark", "glass_light", "light", "ny_dark"] {
        let p = palette(name);
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        apply_style(&ctx, &p);
        for kind in 0..=2 {
            for step in 0..5 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 640.))),
                    time: Some(f64::from(kind) + step as f64 * 0.1),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let action = (kind == 0).then_some("Вернуть");
                    toast(ui.ctx(), &p, pos2(480., 620.), 580.,
                        "Кнопка скрыта. Вернуть её можно в «Настройки → OBS Studio».",
                        kind, action, if step == 4 { 0.5 } else { 1. });
                    paint_overlay_surfaces(ui.ctx(), &p);
                });
                out.textures_delta.clear();
                if step < 3 { continue; }
                let (mut bodies, mut fills) = (0, 0);
                for item in &out.shapes { inspect(&item.shape, &mut bodies, &mut fills); }
                assert_eq!(bodies, usize::from(p.glass), "{name} {kind} {step}");
                assert_eq!(fills == 0, p.glass, "{name} {kind} {step}");
            }
        }
    }
}

#[test]
fn toast_click_dispatches_only_the_action_under_the_pointer() {
    use egui::{Event, PointerButton};
    for (theme, label, dismiss) in [
        ("dark", "Вернуть", false),
        ("light", "Открыть клип", false),
        ("ny_dark", "К клипам", false),
        ("dark", "Вернуть", true),
        ("glass_dark", "Вернуть", false),
        ("glass_dark", "Вернуть", true),
        ("glass_light", "Вернуть", false),
        ("glass_light", "Вернуть", true),
    ] {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let p = palette(theme);
        apply_style(&ctx, &p);
        let message = "Кнопка скрыта. Вернуть её можно в «Настройки → OBS Studio».";
        let message = if p.glass { message } else { "Кнопка скрыта" };
        let mut target = None;
        let mut result = vec![];
        for step in 0..7 {
            let mut raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960.,640.))),
                focused: true,
                time: Some(0.1 * step as f64),
                ..Default::default()
            };
            if step >= 4 {
                let pos = target.expect("toast text should be on screen");
                raw.events.push(Event::PointerMoved(pos));
                if step >= 5 {
                    raw.events.push(Event::PointerButton {
                        pos, button: PointerButton::Primary, pressed: step == 5,
                        modifiers: Default::default(),
                    });
                }
            }
            let mut out = ctx.run_ui(raw, |ui| {
                let event = toast(ui.ctx(), &p, pos2(480.,620.), 580., message, 0, Some(label), 1.);
                if event != (false, false) { result.push(event); }
            });
            out.textures_delta.clear();
            for shape in out.shapes {
                if let egui::Shape::Text(t) = shape.shape
                    && t.galley.text() == (if dismiss {message} else {label})
                {
                    target = Some(t.galley.rect.translate(t.pos.to_vec2()).center());
                }
            }
        }
        assert_eq!(result, [(!dismiss,dismiss)], "{theme}, {label}, dismiss={dismiss}");
    }
}

#[test]
fn short_click_releases_without_layout_shift() {
    use egui::{Event,PointerButton};
    let ctx = egui::Context::default();
    let frame = |time, events| {
        let mut sample = (Rect::NOTHING,0.);
        let mut output = ctx.run_ui(egui::RawInput{focused:true,time:Some(time),events,..Default::default()},|ui|{
            let (r,resp) = ui.allocate_exact_size(vec2(120.,32.),Sense::click());
            sample = (r,press_depth(ui,&resp));
        });
        output.textures_delta.clear();
        sample
    };
    let (r,_) = frame(0.,vec![]);
    let pos = r.center();
    let button = |pressed| Event::PointerButton{pos,pressed,button:PointerButton::Primary,modifiers:Default::default()};
    frame(0.1,vec![Event::PointerMoved(pos)]);
    assert_eq!(frame(0.2,vec![button(true),button(false)]),(r,1.));
    let (rect,mid) = frame(0.26,vec![]);
    assert_eq!(rect,r);
    assert!(mid > 0. && mid < 1.);
    assert_eq!(frame(0.4,vec![]),(r,0.));
}

#[test]
fn glass_segments_have_one_moving_lens_and_no_backing_strip() {
    for name in ["glass_light", "glass_dark"] {
        for selected in [None, Some(0), Some(1)] {
            let ctx = egui::Context::default();
            setup_fonts(&ctx);
            let p = palette(name);
            apply_style(&ctx, &p);
            let mut active = selected.unwrap_or(usize::MAX);
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(380., 120.))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                seg_row(ui, &p, Id::unique("optical-tabs"), &["Клипы", "Записи"],
                    &mut active, &[90., 90.], false, false);
            });
            // No renderer is attached to this layout-only context.
            out.textures_delta.clear();
            let mut passes = 0;
            for item in out.shapes {
                match item.shape {
                    egui::Shape::Callback(call) => {
                        assert!(call.rect.width() < 150., "full strip behind selection");
                        passes += 1;
                    }
                    egui::Shape::Rect(area) if area.fill != Color32::TRANSPARENT => {
                        assert!(area.rect.width() < 150., "solid backing behind glass");
                    }
                    _ => {}
                }
            }
            assert_eq!(passes, usize::from(selected.is_some()), "{name} {selected:?}");
        }
    }
}

#[test]
fn settings_hover_rotates_the_dial_without_moving_the_target_in_every_theme() {
    use egui::Pos2;
    for name in ["glass_dark","glass_light","dark","light","oled","ny","ny_dark"] {
        let ctx=egui::Context::default();
        setup_fonts(&ctx);
        let p=palette(name);
        apply_style(&ctx,&p);
        let frame=|time:f64, point:Pos2| {
            let input=egui::RawInput{
                time:Some(time),focused:true,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(460.,120.))),
                events:vec![egui::Event::PointerMoved(point)],..Default::default()
            };
            let mut r=Rect::NOTHING;
            let mut out=ctx.run_ui(input,|ui|{
                r=button(ui,&p,"Настройки",Kind::Soft).rect;
            });
            // The profile is a closed path, with an independent, concentric bore.
            // Inspect the actual tooth, not a corner of the old texture quad.
            out.textures_delta.clear();
            let (axis, tooth) = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Path(path) if path.closed && path.points.len() == 6 * 8 => {
                    Some((Rect::from_points(&path.points).center(), path.points[0]))
                }
                _ => None,
            }).expect("settings tooth profile is missing");
            assert!(out.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Circle(c) if c.center.distance(axis) < 0.001
                    && !c.stroke.is_empty() && c.radius > c.stroke.width)));
            (r, axis, tooth)
        };
        let outside=pos2(390.,80.);
        let (r,center,corner)=frame(1.,outside);
        frame(1.02,r.center());
        let mut moved=false;
        for i in 1..=35 {
            let (btn,axis,vertex)=frame(1.02+i as f64/60.,if i<17 {r.center()}else{outside});
            assert_eq!(r,btn);
            assert!(axis.distance(center) < if p.glass {4.0} else {0.01});
            let angle_change = ((vertex-axis).normalized()-(corner-center).normalized()).length();
            moved |= angle_change > 0.1;
        }
        assert!(moved,"{name}");
        assert!(frame(3.,outside).2.distance(corner)<0.01);
    }
}

#[test]
fn streamer_controls_center_visible_icons() {
    let ctx = egui::Context::default();
    setup_fonts(&ctx);
    let p = palette("dark");
    for kind in [Kind::Soft, Kind::Accent] {
        let mut centers = Vec::new();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            centers.clear();
            ui.horizontal(|ui| {
                centers.push(button_compact(ui, &p, "Настройки", kind, true).rect.center());
                centers.push(button_sized(ui, &p, "✕", Kind::Ghost, 28.0).rect.center());
            });
        });
        out.textures_delta.clear();
        let mut gear=Rect::NOTHING;
        let mut close=Rect::NOTHING;
        for item in &out.shapes {
            match &item.shape {
                egui::Shape::Path(path) if path.closed && path.points.len() == 6 * 8 =>
                    gear = gear.union(item.shape.visual_bounding_rect()),
                egui::Shape::LineSegment{..} | egui::Shape::Path(_) =>
                    close = close.union(item.shape.visual_bounding_rect()),
                _=>{}
            }
        }
        assert!(gear.is_positive() && close.is_positive());
        for (center,icon) in centers.iter().zip([gear.center(),close.center()]) {
            assert!(center.distance(icon) <= 0.75, "{center:?} {icon:?}");
        }
    }
}

#[test]
fn action_contrast_survives_builtin_themes_and_custom_colors() {
    for theme in ["", "light", "ny", "ny_dark", "oled"] {
        for accent in ["", "777777", "00aa00", "ff8800", "9146ff", "ffffff", "000000"] {
            let p = palette_with(theme, accent, "");
            for i in 0..=20 {
                let fill = lerp(p.accent, p.accent_hover, i as f32 / 20.);
                assert!(contrast_ratio(p.on_accent, fill) >= 4.5, "{theme}, {accent}, {i}");
            }
            assert!(contrast_ratio(p.muted, p.card) >= 4.5);
            assert!(contrast_ratio(p.muted, p.soft) >= 4.5);
        }
    }
}

#[cfg(test)]
mod feature_controls_tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, RawInput, Shape};

    fn frame(ctx: &egui::Context, events: Vec<Event>, draw: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let mut out = ctx.run_ui(RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 320.))),
            events,
            ..Default::default()
        }, draw);
        out.textures_delta.clear();
        out
    }

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
    }

    fn pointer(pos: egui::Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn labels(out: &egui::FullOutput, candidate: &str) -> Vec<egui::Pos2> {
        fn find(shape: &Shape, candidate: &str, results: &mut Vec<egui::Pos2>) {
            match shape {
                Shape::Text(t) if t.galley.job.text == candidate => results.push(t.visual_bounding_rect().center()),
                Shape::Vec(group) => group.iter().for_each(|s| find(s, candidate, results)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        out.shapes.iter().for_each(|s| find(&s.shape, candidate, &mut found));
        found
    }

    #[test]
    fn winter_search_hint_and_value_align_with_button_ink() {
        for theme in ["ny", "ny_dark"] {
            for selection in ["auto", "segoe", "arial", "bahn", "builtin"] {
                let ctx = egui::Context::default();
                ui_fonts::setup(&ctx, selection);
                let p = palette(theme);
                apply_style(&ctx, &p);
                for scale in [1., 1.25, 1.5, 2.] {
                    ctx.set_pixels_per_point(scale);
                    // Identical capitals let us compare visible ink without descenders.
                    for mut value in [String::new(), "HH".to_owned()] {
                        let out = frame(&ctx, vec![], |ui| {
                            input_row(ui, &p, &mut value, "HH", |ui| {
                                button(ui, &p, "HH", Kind::Accent);
                            });
                        });
                        let ink = labels(&out, "HH");
                        assert_eq!(ink.len(), 2, "{theme} {value:?}");
                        assert!((ink[0].y - ink[1].y).abs() <= 1., "{theme} {selection} {scale} {value:?} {ink:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn disabled_action_does_not_activate_with_pointer_or_keyboard() {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let p = palette("dark");
        let reason = "Модели нет. Скачай её в настройках.";
        let mut pos = egui::Pos2::ZERO;
        let mut id = egui::Id::NULL;
        let mut clicks = 0;
        let mut draw = |events, unavailable, clicks: &mut i32| {
            frame(&ctx, events, |ui| {
                let r = feature_button(ui, &p, "Анализ", Kind::Accent, unavailable);
                assert_eq!(r.enabled(), unavailable.is_none());
                pos = r.rect.center();
                id = r.id;
                *clicks += i32::from(r.clicked());
            });
            (pos, id)
        };
        let (pos, id) = draw(vec![], None, &mut clicks);
        // Losing availability while a user already had a button focused must be safe too.
        ctx.memory_mut(|m| m.request_focus(id));
        let (_, disabled_id) = draw(vec![key(Key::Enter)], Some(reason), &mut clicks);
        assert_eq!(disabled_id, id);
        draw(vec![Event::PointerMoved(pos), pointer(pos,true)], Some(reason), &mut clicks);
        draw(vec![Event::PointerMoved(pos), pointer(pos,false)], Some(reason), &mut clicks);
        draw(vec![key(Key::Tab),key(Key::Enter)], Some(reason), &mut clicks);
        assert_eq!(clicks, 0);
        draw(vec![], None, &mut clicks);
        draw(vec![Event::PointerMoved(pos), pointer(pos,true)], None, &mut clicks);
        draw(vec![Event::PointerMoved(pos), pointer(pos,false)], None, &mut clicks);
        assert_eq!(clicks, 1);
        ctx.memory_mut(|m| m.request_focus(id));
        draw(vec![key(Key::Enter)], None, &mut clicks);
        assert_eq!(clicks, 2);
    }

    #[test]
    fn help_opens_after_a_short_hover() {
        for theme in ["oled","glass_light","glass_dark"] {
            let ctx = egui::Context::default();
            setup_fonts(&ctx);
            let p = palette(theme);
            apply_style(&ctx, &p);
            let draw = |time, events| {
                let mut center = egui::Pos2::ZERO;
                let mut visible = false;
                let input = egui::RawInput { time: Some(time), events, focused: true, ..Default::default() };
                ctx.run_ui(input, |ui| {
                    let r = help(ui, &p, "Чувствительность");
                    center = r.rect.center();
                    visible = r.is_tooltip_open();
                }).textures_delta.clear();
                (center, visible)
            };
            let (at, _) = draw(1., vec![]);
            draw(1.1, vec![Event::PointerMoved(at)]);
            assert!(!draw(1.15, vec![]).1);
            draw(1.24, vec![]);
            assert!(draw(1.26, vec![]).1, "{theme}");
        }
    }

    #[test]
    fn disabled_tooltip_link_is_hoverable_clickable_and_not_the_action() {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        ctx.global_style_mut(|s| {
            s.interaction.tooltip_delay = 0.;
            s.interaction.show_tooltips_only_when_still = false;
        });
        let p = palette("dark");
        let reason = "Сначала скачай модель.";
        let link = "Открыть настройки";
        let mut pos = egui::Pos2::ZERO;
        let mut links = 0;
        let mut draw = |events, links: &mut i32| {
            let frame = frame(&ctx, events, |ui| {
                ui.horizontal(|ui|{
                    let (r, help) = feature_button_help(ui, &p, "Анализ", Kind::Accent, Some((reason,link)));
                    assert!(!r.enabled());
                    assert!(!r.clicked());
                    pos = r.rect.center();
                    *links += i32::from(help);
                });
            });
            (frame, pos)
        };
        let (_, pos) = draw(vec![], &mut links);
        draw(vec![Event::PointerMoved(pos)], &mut links);
        draw(vec![], &mut links);
        let (hovered, _) = draw(vec![], &mut links);
        assert_eq!(labels(&hovered, reason).len(), 1);
        let destinations = labels(&hovered, link);
        assert_eq!(destinations.len(), 2, "inline link and link inside tooltip");
        let at = destinations.into_iter().max_by(|a,b| a.y.total_cmp(&b.y)).unwrap();
        assert!(at.y > pos.y + 15.);
        draw(vec![Event::PointerMoved(at)], &mut links);
        draw(vec![pointer(at,true)], &mut links);
        draw(vec![pointer(at,false)], &mut links);
        assert_eq!(links, 1);
        // Without any mouse hovering, Tab+Enter still reaches the inline remedy.
        ctx.memory_mut(|m| {
            if let Some(focused)=m.focused() { m.surrender_focus(focused); }
        });
        draw(vec![Event::PointerGone], &mut links);
        draw(vec![key(Key::Tab)], &mut links);
        draw(vec![key(Key::Enter)], &mut links);
        assert_eq!(links, 2);
    }
}

#[test]
fn link_ink_preserves_accent_and_stays_legible_on_theme_surfaces() {
    for theme in ["", "light", "ny", "ny_dark", "oled"] {
        for accent in ["", "777777", "00aa00", "ff8800", "9146ff", "ffffff", "000000"] {
            let p = palette_with(theme, accent, "");
            let ink = link_ink(&p);
            for surface in [p.bg, p.side, p.card, p.field, p.soft, p.soft_hover] {
                assert!(contrast_ratio(ink, surface) >= 4.5, "{theme}, {accent}");
            }
        }
        let p = palette(theme);
        assert!(link_ink(&p) != Color32::BLACK && link_ink(&p) != Color32::WHITE, "{theme}");
    }
}

#[test]
fn history_and_search_move_without_swapping_glyphs_or_reflowing_labels() {
    fn draw(ctx:&egui::Context,p:&Pal,text:&str,time:f64,cursor:Option<egui::Pos2>)
        ->(Rect,egui::Pos2,Vec<egui::Shape>)
    {
        let mut rect=Rect::NOTHING;
        let mut out=ctx.run_ui(egui::RawInput{
            focused:true,time:Some(time),
            events:cursor.into_iter().map(egui::Event::PointerMoved).collect(),
            ..Default::default()
        },|ui|rect=button(ui,p,text,Kind::Soft).rect);
        out.textures_delta.clear();
        let mut center=None;
        let mut parts=vec![];
        for part in out.shapes {
            match part.shape {
                egui::Shape::Text(t) => {
                    assert_eq!(t.galley.job.text,text);
                    center=Some(t.visual_bounding_rect().center());
                }
                shape @ (egui::Shape::Circle(_)|egui::Shape::Path(_)|egui::Shape::LineSegment{..}) => parts.push(shape),
                _=>{}
            }
        }
        assert!(!parts.is_empty(),"{text}");
        (rect,center.unwrap(),parts)
    }
    let p=palette("dark");
    for text in ["История","Найти моменты"] {
        let ctx=egui::Context::default();
        setup_fonts(&ctx);
        let idle=draw(&ctx,&p,text,0.,None);
        draw(&ctx,&p,text,0.1,Some(idle.0.center()));
        let mut hovered=draw(&ctx,&p,text,0.125,None);
        for i in 1..16 {
            hovered=draw(&ctx,&p,text,0.1+f64::from(i)/30.,None);
            assert_eq!(hovered.0,idle.0,"hitbox {text}");
            assert_eq!(hovered.1,idle.1,"label {text}");
        }
        assert_ne!(hovered.2,idle.2,"articulation {text}");
        assert_eq!(draw(&ctx,&p,text,1.,None).2,hovered.2,"finite {text}");
        sync_icon_skin(&ctx,&crate::store::Config{logo_calm:true,..Default::default()});
        assert_eq!(draw(&ctx,&p,text,1.1,None).2,idle.2,"calm {text}");
    }
}
