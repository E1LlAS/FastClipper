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
pub const GAP_XL: f32 = 24.0;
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
const PAD_X: f32 = 13.0;
/// Ширина колонки подписей в формах настроек.
pub const FORM_LABEL: f32 = 280.0;

pub(crate) mod accent_ui;
mod glass;
mod ui_icons;
mod icon_transition;
mod icon_ink;
pub(crate) use glass::{number, glass_group, light_action, choice_face, paint_control_surface, paint_glass_backdrop, paint_main_surface, section_frame, GlassCombo, GlassUi};

#[derive(Clone, Copy)]
pub struct Pal {
    pub glass: bool,
    pub glass_opaque: bool,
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
            glass_opaque: false,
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
            glass_opaque: false,
            // светлая морозная тема: льдисто-голубой фон, почти белые карточки, тёмно-синий текст и праздничный красный акцент
            dark: false,
            bg: hex(0xbfe0ff),
            side: hex(0xcfe8ff),
            card: hex(0xe6f3ff),
            field: hex(0xcfe6fd),
            soft: hex(0xb4d6f8),
            soft_hover: hex(0x9cc7f2),
            border: hex(0x94bde6),
            text: hex(0x0f2440),
            muted: hex(0x3f5878),
            accent: hex(0xd92b3a),
            accent_hover: hex(0xbf1f2e),
            on_accent: hex(0xffffff),
            sel: hex(0xfad4d8),
            // опасное действие темнее и холоднее акцента, чтобы «Удалить» не путалось с главной кнопкой
            danger: hex(0x9c1230),
            danger_soft: hex(0xf3dde3),
            ok: hex(0x1b7a4a),
            live: hex(0xe53935),
            idle: hex(0x86aed6),
            stripe: hex(0xd6ebff),
            // лого и в новогодней теме остаётся родным фиолетовым
            logo: hex(0x9146ff),
            logo_eyes: Color32::WHITE,
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: true,
        },
        "ny_dark" => Pal {
            glass: false,
            glass_opaque: false,
            // зимняя ночь: тёмно-синий, тот же праздничный красный
            dark: true,
            bg: hex(0x0b1626),
            side: hex(0x0f1c30),
            card: hex(0x13233b),
            field: hex(0x0d1a2c),
            soft: hex(0x1c3150),
            soft_hover: hex(0x264168),
            border: hex(0x27405f),
            text: hex(0xe8f1fb),
            muted: hex(0x8ea5c2),
            accent: hex(0xe23b48),
            accent_hover: hex(0xc92a37),
            on_accent: hex(0xffffff),
            sel: hex(0x4a1c28),
            danger: hex(0xff7a88),
            danger_soft: hex(0x3a1823),
            ok: hex(0x3ecf80),
            live: hex(0xff4a3a),
            idle: hex(0x3b5373),
            stripe: hex(0x10203a),
            logo: hex(0x9146ff),
            logo_eyes: Color32::WHITE,
            helper: crate::logo::HelperStyle::new("", 0),
            scenes: Default::default(),
            festive: true,
        },
        "oled" => Pal {
            glass: false,
            glass_opaque: false,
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
            glass_opaque: false,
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
        v.push(("ny", "New Year"));
        v.push(("ny_dark", "New Year Dark"));
    }
    v
}

pub(crate) fn theme_picker_key(theme: &str) -> &str {
    if theme == "glass_light" { "glass_dark" } else { theme }
}

pub(crate) fn pick_theme<'a>(key:&'a str, previous:&str) -> &'a str {
    if key=="glass_dark" && !palette(previous).dark { "glass_light" } else { key }
}

/// Miniature workspace previews use the same palettes as the editor.
/// The selected style keeps its true accent and current light/dark variant.
fn theme_gallery(ui:&mut Ui,p:&Pal,names:&[&str],selected:&mut usize)->bool {
    let themes=themes();
    let before=*selected;
    let gap=10.;
    let width=((ui.available_width()+gap)/names.len() as f32-gap).floor().min(160.);
    ui.horizontal(|ui|{
        ui.spacing_mut().item_spacing.x=gap;
        for (i,(&name,&(key,_))) in names.iter().zip(&themes).enumerate() {
            let on=i==*selected;
            let sample=palette(pick_theme(key,if p.dark {"dark"}else{"light"}));
            let skin=if on {p}else{&sample};
            let (r,resp)=ui.allocate_exact_size(vec2(width,99.),Sense::click());
            resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),on,name));
            let pane=Rect::from_min_size(r.min,r.size()-vec2(0.,26.));
            let paint=ui.painter();
            let hover=if ui_icons::Skin::load(ui.ctx()).hover(ui,true) {ui.ctx().animate_bool_with_time(resp.id.with("tile"),resp.hovered(),0.12)}else{if resp.hovered(){1.}else{0.}};
            let edge=if p.glass {p.text}else{legible_ink(p.accent,p.card)};
            let ink=if on {p.text}else{p.muted};
            paint.rect_filled(pane,10,skin.bg);
            inset(ui,p,pane,9,press_depth(ui,&resp));
            let canvas=pane.shrink(8.);
            let tile=|x:f32,y:f32,w:f32,h:f32,c:Color32|{
                let pt=canvas.min+vec2(canvas.width()*x,canvas.height()*y);
                paint.rect_filled(Rect::from_min_size(pt,vec2(w*canvas.width(),h*canvas.height())),3,c);
            };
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
            if skin.glass {
                let lens=glass::Lens::soft(pane,skin,10.);
                glass::paint(ui,skin,lens,Some(&resp));
            }
            paint.rect_stroke(pane,10,Stroke::new(if on {1.8}else{1.},if on {edge}else{p.text.gamma_multiply(0.16+0.38*hover)}),StrokeKind::Inside);
            if resp.has_focus(){paint.rect_stroke(pane.expand(3.),12,Stroke::new(1.5,p.text),StrokeKind::Outside);}
            paint.text(r.center_bottom()-vec2(0.,11.),Align2::CENTER_CENTER,name,if on{fb(T_TEXT)}else{f(T_TEXT)},ink);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){*selected=i;}
        }
    });
    before!=*selected
}

/// Keeps theme choices readable at small window widths and with long theme names.
pub(crate) fn theme_picker(ui: &mut Ui, p: &Pal, id: &'static str, names: &[&str], selected: &mut usize) -> bool {
    if id=="theme" && !names.is_empty() && ui.available_width()>=names.len() as f32*119. {
        return theme_gallery(ui,p,names,selected);
    }
    if seg_width(ui,names) <= ui.available_width() {
        return seg(ui,p,id,names,selected);
    }
    let old = *selected;
    egui::ComboBox::from_id_salt(id).selected_text(names.get(old).copied().unwrap_or_default())
        .width(ui.available_width().clamp(90.,260.)).show_combo(ui, |ui| {
            for (i,&name) in names.iter().enumerate() { ui.fc_value(selected,i,name); }
        });
    *selected != old
}

/// Новогоднее поверх окна: красно-белая гирлянда вдоль верха и снег. Нажатиям не мешает. У лого своя гирлянда и колпак.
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
                let on = ((t / 0.85) as usize + k) % 2 == 0;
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

/// Хеш для раскладки гирлянды: одно и то же число для одной пары, от кадра не зависит.
fn garland_hash(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B).wrapping_add(0xC2B2_AE35);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

/// Точки подвеса вдоль одной стороны: от `from` до `to`, пролёты разной длины `min..min+var`.
/// Раскладка идёт от `from`, поэтому при изменении размера окна меняется только дальний конец.
/// `first` > 0 – первый пролёт заданной длины (зона лого).
fn garland_stops(out: &mut Vec<f32>, from: f32, to: f32, first: f32, min: f32, var: f32, seed: u32) {
    out.clear();
    out.push(from);
    let mut x = from;
    if first > 0.0 && from + first + min * 0.6 < to {
        x = from + first;
        out.push(x);
    }
    loop {
        let len = min + var * garland_hash(seed, out.len() as u32);
        if x + len + min * 0.6 > to {
            break;
        }
        x += len;
        out.push(x);
    }
    // остаток у дальнего угла слишком длинный – делим пополам
    if to - x > min + var {
        out.push((x + to) * 0.5);
    }
    out.push(to);
}

/// Гирлянда по периметру окна, будто её развесили руками: провод идёт по часовой стрелке от левого
/// верхнего угла (верх, правый бок, низ, левый бок), пролёты разной длины и провиса, в точках подвеса
/// гвоздики, кое-где провод обмотан петелькой. Лампочки красные и зелёные строго по очереди, у каждой
/// своё место, длина ножки, размер и наклон, они едва заметно покачиваются. Яркость – из `garland_glow`.
/// Рамка тонкая: сверху до ~14 px, по бокам и снизу до ~10 px. В зоне лого лампочек нет.
fn garland_frame(ctx: &egui::Context, pnt: &egui::Painter, area: Rect, now: f64) {
    use egui::Pos2;
    use std::f32::consts::TAU;
    if area.width() < 240.0 || area.height() < 240.0 {
        return;
    }
    #[derive(Clone, Copy)]
    struct Span {
        a: Pos2,
        b: Pos2,
        /// куда и насколько провисает середина
        sag: Vec2,
        skew: f32,
        /// 0 верх, 1 правый бок, 2 низ, 3 левый бок
        side: u8,
        seed: u32,
        bulbs: u8,
    }
    let t = now as f32;
    let dark = ctx.global_style().visuals.dark_mode;
    let h = garland_hash;
    let (l, r, tp, bt) = (area.left() + 4.0, area.right() - 4.0, area.top() + 3.5, area.bottom() - 5.0);

    // ---- раскладка: пролёты по ходу провода ----
    let mut spans: Vec<Span> = Vec::with_capacity(72);
    let mut st: Vec<f32> = Vec::with_capacity(32);
    let count = |len: f32, pitch: f32| (len / pitch).round().clamp(1.0, 6.0) as u8;
    // характер пролёта: изредка заметно слабее натянут или почти в струну
    let slack = |seed: u32| {
        let v = h(seed, 2);
        if v < 0.18 { 1.45 } else if v > 0.85 { 0.35 } else { 1.0 }
    };

    // верх: слева направо; первый пролёт над лого, короткий провис и без лампочек
    garland_stops(&mut st, l, r, 72.0, 56.0, 78.0, 11);
    let n = st.len();
    let ny = |i: usize| if i == 0 || i == n - 1 { tp } else { area.top() + 1.0 + 3.2 * h(12, i as u32).powi(2) };
    for i in 0..n - 1 {
        let (a, b) = (pos2(st[i], ny(i)), pos2(st[i + 1], ny(i + 1)));
        let (len, seed) = (b.x - a.x, 1000 + i as u32);
        let logo = i == 0 && n > 2;
        let depth = if logo { 1.6 } else { ((2.2 + 3.6 * h(seed, 1)) * (len / 95.0).clamp(0.7, 1.15) * slack(seed)).min(area.top() + 9.3 - a.y.max(b.y)).min(6.2) };
        spans.push(Span { a, b, sag: vec2(0.0, depth), skew: 0.84 + 0.36 * h(seed, 3), side: 0, seed, bulbs: if logo { 0 } else { count(len, 38.0 + 22.0 * h(seed, 4)) } });
    }
    // правый бок: сверху вниз, провод слегка выгибается внутрь окна, ниже середины
    garland_stops(&mut st, tp, bt, 0.0, 54.0, 52.0, 21);
    let n = st.len();
    let nx = |i: usize| if i == 0 || i == n - 1 { r } else { area.right() - 1.5 - 1.8 * h(22, i as u32) };
    for i in 0..n - 1 {
        let (a, b) = (pos2(nx(i), st[i]), pos2(nx(i + 1), st[i + 1]));
        let (len, seed) = (b.y - a.y, 2000 + i as u32);
        let depth = ((0.8 + 3.2 * h(seed, 1)) * slack(seed)).min(4.6);
        spans.push(Span { a, b, sag: vec2(-depth, 0.0), skew: 1.15 + 0.3 * h(seed, 3), side: 1, seed, bulbs: count(len, 38.0 + 18.0 * h(seed, 4)) });
    }
    // низ: раскладка от левого угла, провод идёт справа налево и лежит на раме: у гвоздиков приподнят, между ними ложится плашмя
    garland_stops(&mut st, l, r, 0.0, 84.0, 70.0, 31);
    let n = st.len();
    let ny = |i: usize| if i == 0 || i == n - 1 { bt } else { area.bottom() - 3.5 - 3.0 * h(32, i as u32) };
    for i in (0..n - 1).rev() {
        let (a, b) = (pos2(st[i + 1], ny(i + 1)), pos2(st[i], ny(i)));
        let (len, seed) = (a.x - b.x, 3000 + i as u32);
        let depth = 3.0 + 6.0 * h(seed, 1);
        spans.push(Span { a, b, sag: vec2(0.0, depth), skew: 0.84 + 0.36 * h(seed, 3), side: 2, seed, bulbs: count(len, 50.0 + 22.0 * h(seed, 4)) });
    }
    // левый бок: раскладка от верхнего угла, провод идёт снизу вверх; верхний пролёт рядом с лого без лампочек
    garland_stops(&mut st, tp, bt, 62.0, 54.0, 52.0, 41);
    let n = st.len();
    let nx = |i: usize| if i == 0 || i == n - 1 { l } else { area.left() + 1.5 + 1.8 * h(42, i as u32) };
    for i in (0..n - 1).rev() {
        let (a, b) = (pos2(nx(i + 1), st[i + 1]), pos2(nx(i), st[i]));
        let (len, seed) = (a.y - b.y, 4000 + i as u32);
        let logo = i == 0 && n > 2;
        let depth = if logo { 1.2 } else { ((0.8 + 3.2 * h(seed, 1)) * slack(seed)).min(4.6) };
        spans.push(Span { a, b, sag: vec2(depth, 0.0), skew: 0.9 - 0.2 * h(seed, 3), side: 3, seed, bulbs: if logo { 0 } else { count(len, 38.0 + 18.0 * h(seed, 4)) } });
    }

    let floor = area.bottom() - 1.8;
    let at = |s: &Span, f: f32| -> Pos2 {
        let g = f.powf(s.skew);
        let mut p = s.a + (s.b - s.a) * f + s.sag * (4.0 * g * (1.0 - g));
        if s.side == 2 {
            p.y = p.y.min(floor - 0.6 * (f * 9.0 + s.seed as f32).sin().abs());
        }
        p
    };

    // ---- провод одной ломаной ----
    let wire = if dark { Color32::from_rgba_unmultiplied(44, 132, 88, 235) } else { Color32::from_rgba_unmultiplied(18, 84, 52, 235) };
    let wire_st = Stroke::new(1.2, wire);
    let mut line: Vec<Pos2> = Vec::with_capacity(spans.len() * 9 + 2);
    for s in &spans {
        let seg = (((s.b - s.a).length() / 11.0).ceil() as usize).clamp(5, 12);
        for j in 0..seg {
            line.push(at(s, j as f32 / seg as f32));
        }
    }
    line.push(spans[0].a);
    pnt.add(egui::Shape::line(line, wire_st));

    // ---- подвес: петельки и гвоздики, в правом верхнем углу хвостик ----
    let inward = [vec2(0.0, 1.0), vec2(-1.0, 0.0), vec2(0.0, -1.0), vec2(1.0, 0.0)];
    let (pin, pin_rim) = (hex(0xe2bd62), hex(0x3b2a10));
    for (i, s) in spans.iter().enumerate() {
        let corner = i == 0 || spans[i - 1].side != s.side;
        if !corner && s.bulbs > 0 && h(s.seed, 9) < 0.2 {
            // провод обмотан вокруг гвоздика
            pnt.circle_stroke(s.a + inward[s.side as usize] * 2.3, 2.1, wire_st);
        }
        if corner && s.side == 1 {
            // свободный конец провода свисает в углу и чуть качается
            let sw = 0.9 * (t * 0.8 + 1.0).sin();
            let (p1, p2, p3) = (s.a + vec2(-3.4, 3.2), s.a + vec2(-5.4 + sw * 0.4, 7.5), s.a + vec2(-5.0 + sw, 12.0));
            pnt.line_segment([s.a, p1], wire_st);
            pnt.line_segment([p1, p2], wire_st);
            pnt.line_segment([p2, p3], wire_st);
            // вилка на конце
            pnt.rect_filled(Rect::from_center_size(p3 + vec2(0.0, 2.0), vec2(3.6, 4.6)), 1.0, if dark { hex(0x2f7d55) } else { hex(0x0e3d27) });
        }
        if corner && s.side == 3 {
            // запас провода смотан колечком в левом нижнем углу
            pnt.circle_stroke(s.a + vec2(3.6, -4.0), 3.0, wire_st);
            pnt.circle_stroke(s.a + vec2(4.6, -3.2), 2.3, wire_st);
        }
        pnt.circle_filled(s.a, 1.9, pin_rim.gamma_multiply(0.9));
        pnt.circle_filled(s.a, 1.2, pin);
    }

    // ---- лампочки ----
    let total: usize = spans.iter().map(|s| s.bulbs as usize).sum();
    let cw: usize = spans.iter().filter(|s| s.side < 2).map(|s| s.bulbs as usize).sum();
    // цвет на верху и правом боку считаем от левого верхнего угла по ходу провода, на низу и левом боку –
    // от того же угла против хода: при изменении размера окна цвета не перескакивают. Если на стыке
    // в правом нижнем углу встретились два одинаковых, первую лампочку низа пропускаем.
    let skip = if cw > 0 && total > cw && (cw - 1) % 2 == (total - cw) % 2 { cw } else { usize::MAX };
    // те же лампочки, что на гирлянде лого: цвет и тёмный ободок
    let bulbs = [(hex(0xff4a3a), hex(0x52060e)), (hex(0x3de66a), hex(0x05341a))];
    let socket = Stroke::new(1.7, if dark { hex(0x1d5a3c) } else { hex(0x0e3d27) });
    let mut k = 0usize;
    for s in &spans {
        for j in 0..s.bulbs as u32 {
            let idx = k;
            k += 1;
            if idx == skip {
                continue;
            }
            let bs = s.seed * 8 + j;
            let hb = |q: u32| h(bs, q);
            let f = (j as f32 + 0.5 + (hb(1) - 0.5) * 0.7) / s.bulbs as f32;
            let p = at(s, f);
            // наклон ножки: сверху и по бокам лампочка висит, внизу лежит на раме
            let sway = (0.10 * (t * (0.55 + 0.5 * hb(2)) + hb(3) * TAU).sin() + 0.04 * (t * (1.3 + 0.8 * hb(4)) + hb(5) * TAU).sin()) * if s.side == 2 { 0.3 } else { 1.0 };
            let d = match s.side {
                0 => Vec2::angled(TAU * 0.25 + (hb(6) - 0.5) * 0.8 + sway),
                1 => Vec2::angled(TAU * 0.25 + 0.15 + 0.5 * hb(6) + sway),
                3 => Vec2::angled(TAU * 0.25 - 0.15 - 0.5 * hb(6) + sway),
                _ => {
                    let a = (0.75 + 0.45 * hb(6)) * if hb(7) < 0.5 { -1.0 } else { 1.0 } + sway;
                    vec2(a.sin(), -a.cos())
                }
            };
            let rad = 2.5 + 0.8 * hb(8);
            let stem = if s.side == 2 { 2.6 + 1.0 * hb(9) } else { 2.9 + 1.5 * hb(9) };
            let mut c = p + d * stem;
            // рамка тонкая: лампочка не уходит вглубь окна и не обрезается краем
            c.x = c.x.clamp(area.left() + rad + 0.6, area.right() - rad - 0.6);
            c.y = c.y.clamp(area.top() + rad + 0.6, area.bottom() - rad - 0.6);
            match s.side {
                0 => c.y = c.y.min(area.top() + 11.0),
                1 => c.x = c.x.max(area.right() - 7.5),
                2 => c.y = c.y.max(area.bottom() - 7.0),
                _ => c.x = c.x.min(area.left() + 7.5),
            }
            let par = if idx < cw { idx % 2 } else { (total - idx) % 2 };
            let (col, rim) = bulbs[par];
            let glow = garland_glow(now, idx, total);
            let halo = if s.side == 0 { 1.0 } else { 0.85 };
            pnt.circle_filled(c, 9.0 * halo, col.gamma_multiply(0.06 + 0.10 * glow));
            pnt.circle_filled(c, 6.0 * halo, col.gamma_multiply(0.10 + 0.16 * glow));
            pnt.line_segment([p, c], socket);
            // колба каплей: круг и носик поменьше по направлению ножки
            let tip = c + d * (rad * 0.62);
            pnt.circle_filled(c, rad + 0.6, rim.gamma_multiply(0.85));
            pnt.circle_filled(tip, rad * 0.66 + 0.6, rim.gamma_multiply(0.85));
            let lit = col.gamma_multiply(0.42 + 0.58 * glow);
            pnt.circle_filled(c, rad, lit);
            pnt.circle_filled(tip, rad * 0.66, lit);
            pnt.circle_filled(c + vec2(-0.8, -0.8), 0.75, Color32::from_white_alpha((40.0 + 90.0 * glow) as u8));
        }
    }
}

pub fn snow(ctx: &egui::Context, now: f64) {
    let area = ctx.content_rect();
    let pnt = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("snow")));
    let t = now as f32;
    // гирлянда по всему периметру окна
    garland_frame(ctx, &pnt, area, now);
    // снег: у каждой снежинки свой размер, скорость и своё качание из двух синусов, плюс общий ветер,
    // который медленно меняет направление. После каждого пролёта снежинка появляется в новом месте,
    // поэтому «столбиков» нет. Много мелких дальних и несколько крупных мягких ближних.
    // хороший хеш: соседние номера снежинок дают несвязанные числа
    let hash = |i: u32, k: u32| {
        let mut x = i.wrapping_mul(0x9E37_79B1) ^ k.wrapping_mul(0x85EB_CA6B).wrapping_add(0xC2B2_AE35);
        x ^= x >> 16;
        x = x.wrapping_mul(0x7FEB_352D);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846C_A68B);
        x ^= x >> 16;
        (x >> 8) as f32 / 16_777_216.0
    };
    let (aw, ah) = (area.width().max(1.0), area.height() + 24.0);
    // ветер: сумма двух медленных волн, направление меняется раз в 10–20 секунд
    let wind = 70.0 * (t * 0.31).sin() + 45.0 * (t * 0.17 + 1.3).sin();
    let shade = hex(0x5d82ab);
    for i in 0..100u32 {
        let h = |k: u32| hash(i, k);
        // глубина в квадрате: мелких дальних много, крупных ближних мало
        let depth = h(1) * h(1);
        let speed = 16.0 + 52.0 * depth + 8.0 * h(2);
        let path = t * speed + h(3) * ah * 7.0;
        let lap = (path / ah).floor();
        // лёгкие порывы: скорость падения чуть гуляет
        let y = path - lap * ah - 12.0 + 5.0 * (t * (0.5 + h(4)) + h(5) * 6.283).sin();
        // на каждом пролёте своё место по ширине
        let x0 = hash(i.wrapping_add(7919), lap as u32) * aw;
        let sway = (10.0 + 32.0 * h(6)) * (t * (0.13 + 0.35 * h(7)) + h(8) * 6.283).sin() + (3.0 + 10.0 * h(9)) * (t * (0.6 + 0.9 * h(10)) + h(11) * 6.283).sin();
        let x = (x0 + sway + wind * (0.35 + 0.9 * depth)).rem_euclid(aw);
        let r = 1.0 + 2.5 * depth;
        let c = pos2(area.left() + x, area.top() + y);
        // над карточкой с содержимым снег бледнее, чтобы не мешал читать
        let over = x > 300.0 && y > 56.0 && y < ah - 80.0;
        let k = (0.55 + 0.45 * depth) * if over { 0.5 } else { 1.0 };
        if depth > 0.55 {
            // крупная ближняя снежинка мягкая: два полупрозрачных круга вокруг ядра
            pnt.circle_filled(c, r * 2.1, shade.gamma_multiply(0.10 * k));
            pnt.circle_filled(c, r * 1.5, Color32::from_white_alpha((110.0 * k) as u8));
        }
        // холодная тень под снежинкой: белое ядро читается и на голубом фоне, и на белой карточке
        pnt.circle_filled(c, r + 0.9, shade.gamma_multiply(0.55 * k));
        pnt.circle_filled(c, r, Color32::from_white_alpha((250.0 * k.max(0.6)) as u8));
    }
    // окно не в фокусе или свёрнуто – снег и гирлянда замирают и компьютер не грузят
    if ctx.input(|i| i.focused) {
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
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

fn contrast_ratio(a: Color32, b: Color32) -> f32 {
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
    p.glass_opaque = cfg.glass_opaque;
    p.scenes = cfg.scenes;
    p.helper = crate::logo::HelperStyle::new(&cfg.helper_color, cfg.helper_eyes);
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
    // без своего цвета лого повторяет акцент; в новогодней теме остаётся родным фиолетовым
    p.logo = parse_hex(logo).unwrap_or(if p.festive { p.logo } else { p.accent });
    p
}

/// Маленькое окно программы в выбранных цветах: лого, вкладки, кнопка, выбранная строка.
pub fn theme_preview(ui: &mut Ui, p: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(340.0, 200.0), Sense::hover());
    let pnt = ui.painter();
    pnt.rect_filled(r, CornerRadius::same(12), p.bg);
    // Keep the sample's rounded silhouette and reserve the gradient for the interior.
    if p.glass { paint_glass_backdrop(pnt, r.shrink(8.0), p); }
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
    pnt.text(add.center(), Align2::CENTER_CENTER, "Добавить", fb(10.5), p.on_accent);
    // вкладки
    let seg = Rect::from_min_size(pos2(side.right() + 34.0, r.top() + 12.0), vec2(170.0, 24.0));
    if p.glass { paint_control_surface(pnt,seg,p,8); } else { pnt.rect_filled(seg, CornerRadius::same(8), p.soft); }
    let pill = Rect::from_min_size(seg.min + vec2(3.0, 3.0), vec2(58.0, 18.0));
    pnt.rect_filled(pill, CornerRadius::same(6), p.accent);
    pnt.text(pill.center(), Align2::CENTER_CENTER, "Клипы", fb(10.5), p.on_accent);
    pnt.text(pos2(pill.right() + 30.0, pill.center().y), Align2::CENTER_CENTER, "Редактор", fb(10.5), p.text);
    pnt.text(pos2(pill.right() + 84.0, pill.center().y), Align2::CENTER_CENTER, "Записи", fb(10.5), p.text);
    // карточка со списком
    let card = Rect::from_min_max(pos2(side.right() + 10.0, seg.bottom() + 10.0), r.max - vec2(10.0, 10.0));
    paint_main_surface(pnt, card, p, 10);
    for i in 0..3 {
        let row = Rect::from_min_size(card.min + vec2(8.0, 8.0 + 26.0 * i as f32), vec2(card.width() - 16.0, 22.0));
        pnt.rect_filled(row, CornerRadius::same(6), if i == 1 { p.sel } else if i == 2 { p.stripe } else { p.card });
        pnt.text(row.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, ["Огонь", "Хороший", "Средний"][i], fb(10.5), grade_color(p, ["Огонь", "Хороший", "Средний"][i]));
        pnt.rect_filled(Rect::from_min_size(row.left_center() + vec2(70.0, -2.0), vec2(90.0 - 14.0 * i as f32, 4.0)), CornerRadius::same(2), p.muted.gamma_multiply(0.6));
    }
    let b1 = Rect::from_min_size(pos2(card.left() + 8.0, card.bottom() - 32.0), vec2(74.0, 22.0));
    if !glass::paint(ui, p, glass::Lens { rect: b1, fill: p.accent, ink: p.on_accent, radius: 8., tint: 0.88 }, None) {
        pnt.rect_filled(b1, CornerRadius::same(7), p.accent);
    }
    pnt.text(b1.center(), Align2::CENTER_CENTER, "Редактор", fb(10.5), p.on_accent);
    let b2 = Rect::from_min_size(pos2(b1.right() + 6.0, b1.top()), vec2(66.0, 22.0));
    if !glass::paint(ui, p, glass::Lens::soft(b2, p, 8.), None) {
        pnt.rect_filled(b2, CornerRadius::same(7), p.soft);
    }
    pnt.text(b2.center(), Align2::CENTER_CENTER, "Открыть", fb(10.5), p.text);
}

/// Затемнение позади открытого окна. В новогодней теме оно синее: чёрное делало голубой фон серым.
pub fn backdrop(p: &Pal) -> Color32 {
    if p.festive && !p.dark { Color32::from_rgba_unmultiplied(30, 90, 160, 70) } else { Color32::from_black_alpha(100) }
}

/// Кружок цвета: выбранный обведён кольцом.
pub fn swatch(ui: &mut Ui, p: &Pal, col: Color32, on: bool, hint: &str) -> Response {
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

pub fn palette_swatch(ui: &mut Ui, p: &Pal, custom: Option<Color32>) -> Response {
    let hint = "Свой цвет — открыть палитру";
    if let Some(col) = custom {
        swatch(ui, p, col, true, hint)
    } else {
        let resp = swatch(ui, p, p.soft, false, hint);
        let c = resp.rect.center();
        for k in 0..12 {
            let a = k as f32 / 12.0 * std::f32::consts::TAU;
            let col: Color32 = egui::epaint::Hsva::new(k as f32 / 12.0, 0.85, 1.0, 1.0).into();
            ui.painter().circle_filled(c + vec2(a.cos(), a.sin()) * 7.5, 2.6, col);
        }
        resp
    }
}

/// Значки площадок в карточке. Геометрия в точках egui масштабируется вместе с интерфейсом.
pub fn platform_icon(ui: &mut Ui, login: &str) -> Response {
    let site = crate::kick::site(login);
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
    paint_platform(ui, r, site);
    resp.on_hover_text(site)
}

pub fn paint_platform(ui: &Ui, r: Rect, site: &str) {
    if ui.is_rect_visible(r) {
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
                // Ступенчатая K.
                for (x, y, w, h) in [
                    (4., 4., 4., 12.), (8., 8., 4., 4.),
                    (10., 6., 4., 2.), (12., 4., 4., 2.),
                    (10., 12., 4., 2.), (12., 14., 4., 2.),
                ] {
                    painter.rect_filled(rect(x, y, w, h), 0, hex(0x0b0e0f));
                }
            }
            "YouTube" => {
                painter.rect_filled(rect(0., 3., 20., 14.), 4, hex(0xff0033));
                poly(&[(8., 6.5), (14., 10.), (8., 13.5)], Color32::WHITE);
            }
            _ => {
                painter.rect_filled(r, 5, hex(0x9146ff));
                poly(&[(3., 6.), (6., 3.), (17., 3.), (17., 11.),
                       (12., 16.), (3., 16.)], hex(0x180d27));
                poly(&[(6., 15.), (10., 15.), (6., 19.)], hex(0x180d27));
                poly(&[(6., 4.), (16., 4.), (16., 10.), (13., 13.), (6., 13.)], Color32::WHITE);
                poly(&[(8.5, 12.), (12., 12.), (8.5, 15.5)], Color32::WHITE);
                for x in [9., 12.5] {
                    painter.rect_filled(rect(x, 6., 1.5, 4.), 0, hex(0x180d27));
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
        "Следить за всеми" => return Some('\u{e220}'),
        "Не следить" => return Some('\u{e224}'),
        "Собрать клипы зрителей" | "Клипы зрителей у всех" => return Some('\u{e4d6}'),
        "Разобрать запись стрима" => return Some('\u{e792}'),
        "Вставить ссылку на клип" => return Some('\u{e2e2}'),
        "Скопировать описание" => return Some('\u{e1ca}'),
        "Журнал работы" => return Some('\u{e34e}'),
        "Показать клипы" => return Some('\u{eae0}'),
        "Скачать клип" => return Some('\u{e20c}'),
        "Назад" | "К моим клипам" | "Назад к настройкам" => return Some('\u{e058}'),
        "Дополнительно" => return Some('\u{e136}'),
        "Свернуть" => return Some('\u{e13c}'),
        _ => {}
    }
    if text.starts_with("Найти моменты") {
        return Some('\u{e6a2}');
    }
    if text.starts_with("Готовые клипы") {
        return Some('\u{eae0}');
    }
    if text.starts_with("Обновить до") {
        return Some('\u{e20c}');
    }
    let c = match text {
        // вкладки и разделы
        "Клипы" => '\u{eae0}',
        "Редактор" => '\u{e3b4}',
        "Все" => '\u{e296}',
        "Записи" | "Из записей" | "Показать записи" => '\u{e792}',
        "YouTube" => '\u{e4fc}',
        "Видео" | "Фильмы" => '\u{e8c2}',
        "Настройки" => '\u{e270}',
        "Сохранение" => '\u{e248}', // FloppyDisk
        "Эфир" => '\u{e0f2}',       // Broadcast
        "Внешний вид" => '\u{e6c8}', // Palette
        "Нейросети" => '\u{e74e}',
        "Программа" => '\u{e5da}',  // AppWindow
        "Журнал" => '\u{e34e}',
        "Карточки" => '\u{e296}',
        "Список" => '\u{e2f0}',
        "Рамки" => '\u{e1d4}',
        "Надписи" => '\u{e48a}',
        "Субтитры" => '\u{e1a4}',
        "Вырезать кусок" => '\u{eae0}',
        "Вернуть кусок" => '\u{e08a}',
        "Баннер" | "Медиа" => '\u{e2ca}',
        "СДВГ-видео" | "Фоновое видео" | "Фон" => '\u{e5a2}',
        "Звук" => '\u{e44a}',
        "Режиссёр" => '\u{e6b6}',
        "Развернуть дорожки" => '\u{e466}',
        "Обычный вид" => '\u{e462}',
        "Картинка" => '\u{e432}',
        "Размытие" => '\u{e210}',
        "Новая" | "Добавить область" => '\u{e3d4}',
        "Отменить" => '\u{e08a}',
        "Вернуть" => '\u{e08c}',
        "К списку клипов" => '\u{e058}',
        "Исходные" | "Обычные" => '\u{e792}',
        "В работе" => '\u{e19a}',
        "История" => '\u{e19a}',
        "Продолжить" => '\u{e3d0}',
        "Готовые" | "Отредактированные" => '\u{e182}',
        "Все вместе" => '\u{e296}',
        "Найти ролик" | "Найти на YouTube" => '\u{e30c}',
        "Клипы зрителей" => '\u{e4d6}',
        // действия
        "Стоп" | "Остановить" => '\u{e46c}',
        "Добавить" | "Добавить в слежение" | "Добавить клип" | "Добавить фразу на текущем кадре" | "Вшить" | "Добавить в клип" | "Добавить фразу" => '\u{e3d4}',
        "Включить все" => '\u{e220}',
        "Выключить все" => '\u{e224}',
        "На Twitch" => '\u{e5ce}',
        "На YouTube" => '\u{e4fc}',
        "Клипы зрителей у всех" => '\u{e4d6}',
        "Готово" => '\u{e182}',
        "Начать" => '\u{e06c}',
        "Вернуть родные цвета" | "Сбросить" => '\u{e038}',
        "Палитра" => '\u{e6c8}',
        "Где взять токен" => '\u{e2d6}',
        "Свой ключ на dev.twitch.tv" => '\u{e2d6}',
        "Распознать речь" => '\u{e326}',
        "Скачать сток" | "Скачать видео" | "Скачать набор" => '\u{e20c}',
        "Перезапустить" => '\u{e094}',
        "Выбрать все" => '\u{e746}',
        "Очистить все" | "Убрать все" => '\u{ec54}',
        "Открыть" | "Смотреть" => '\u{e3d0}',
        "Сохранить клип" => '\u{e248}',
        "Показать в папке сохранённый клип" | "Показать в папке" => '\u{e256}',
        "Добавить стримеров в онлайне" => '\u{e0f2}',
        "Пауза" => '\u{e39e}',
        "В проводнике" | "В папке" | "Открыть папку" => '\u{e256}',
        "Рабочий стол" | "На стол" | "Папка" | "Папка шрифтов" => '\u{e24a}',
        "Источник" => '\u{e5de}',
        "Описание" => '\u{e23a}',
        "Удалить" | "Убрать рамку" | "Удалить выбранное" | "Удалить FastClipper" => '\u{e4a6}',
        "Отмена" => '\u{e4f6}',
        "Сохранить" => '\u{e248}',
        "Сохранить как пресет" | "Сохранить как шаблон" => '\u{e0ea}',
        "Поставить" | "Применить" => '\u{e182}',
        "Выбрать" => '\u{e24a}',
        "Разобрать по ссылке" => '\u{e2e2}',
        "Найти" => '\u{e30c}',
        "Показать, где чат" => '\u{e178}',
        "Выбрать файл" | "Файл" | "Свой файл" => '\u{e23a}',
        "Найти моменты" => '\u{e6a2}',
        "Вставить" => '\u{e196}',
        "Подключить" => '\u{e946}',
        "Отключить" => '\u{eb56}',
        "Обновить" => '\u{e094}',
        "Начало здесь" => '\u{e062}',
        "Конец здесь" => '\u{e064}',
        "Сбросить рамки" => '\u{e038}',
        "Новая папка" => '\u{e25e}',
        "Вставить видео" | "Добавить видео" => '\u{e3d4}',
        "Разделить" => '\u{eae0}',
        "Дублировать" => '\u{e1ca}',
        "Монтаж" => '\u{e792}',
        "Добавить рамку" => '\u{e3d4}',
        "По центру" => '\u{e50a}',
        "Здесь" | "Там, где сейчас кадр" => '\u{e1d6}',
        "Показать" => '\u{e220}',
        "Склеить со следующей" => '\u{e2e6}',
        "Скопировать" | "Скопировать диагностику" => '\u{e1ca}',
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
    match text {
        "✕" => (Some('\u{e4f6}'), ""),
        "▸" => (Some('\u{e13a}'), ""),
        "−" => (Some('\u{e32a}'), ""),
        "+" => (Some('\u{e3d4}'), ""),
        "↑" => (Some('\u{e08e}'), ""),
        "↓" => (Some('\u{e03e}'), ""),
        _ => (icon_for(text), text),
    }
}

/// Ширина содержимого кнопки или сегмента: иконка 16 px, зазор, подпись.
fn content_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    let (ic, label) = icon_parts(text);
    let tw = if label.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE).size().x };
    match (ic.is_some() || text == "Ещё", label.is_empty()) {
        (true, true) => ICON,
        (true, false) => ICON + ICON_GAP + tw,
        _ => tw,
    }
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
    let mut x = (center.x - content_width(ui, text, font.clone()) / 2.0).round();
    if text == "Ещё" {
        let at = pos2(x + ICON / 2.0, center.y);
        let skin = ui_icons::Skin::load(ui.ctx());
        blend_icon(ui, skin, '\u{e1fe}', state, false, |glyph, opacity| {
            let ink = icon_col.gamma_multiply(opacity);
            if glyph == '\u{e1fe}' {
                // Keep the original three dots independent of the UI font.
                for offset in [-4.5, 0.0, 4.5] {
                    ui.painter().circle_filled(at + vec2(offset, 0.), 1.35, ink);
                }
            } else {
                paint_centered_glyph(ui, at, glyph, ICON + 1.0, ink);
            }
        });
        x += ICON + ICON_GAP;
    } else if let Some(base) = glyph.or(ic) {
        let ink = if icon_ink::protected(base) { col } else { icon_col };
        paint_ui_icon(ui, pos2(x + ICON / 2.0, center.y), base, ICON + 1.0, ink, state, text == "Клипы");
        x += ICON + ICON_GAP;
    }
    if !label.is_empty() {
        let g=ui.painter().layout_no_wrap(label.to_string(),font,col);
        let bounds=g.mesh_bounds;
        if bounds.is_finite() && bounds.is_positive() {
            let tx=if ic.is_none() && glyph.is_none() && text!="Ещё" {center.x-bounds.center().x} else {x};
            ui.painter().galley(pos2(tx,center.y-bounds.center().y),g,col);
        }
    }
}

#[test]
fn desktop_folder_keeps_one_center_while_the_shape_and_active_pack_change() {
    let ctx=egui::Context::default();
    let ink=Color32::WHITE;
    let anchor=pos2(90.0,40.0);
    let mut bounds=vec![];
    let mut rendered=vec![];
    for glyph in ['\u{e24a}', '\u{e25a}', '\u{e256}', '\u{e260}'] {
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui| ui_icons::Skin::folder(ui,anchor,17.0,ink,glyph));
        out.textures_delta.clear();
        let p=out.shapes.iter().find_map(|x| match &x.shape {
            egui::Shape::Path(p) if p.closed => Some(&p.points),
            _=>None,
        }).unwrap();
        bounds.push(egui::Rect::from_points(p));
        rendered.push(p.clone());
    }
    assert!(bounds.iter().all(|r| r.center()==anchor && *r==bounds[0]));
    for (i,p) in rendered.iter().enumerate() {
        assert!(!rendered[..i].contains(p));
    }
    assert_eq!(icon_for("Рабочий стол"),Some('\u{e24a}'));
    assert!(!ui_icons::subtle_fallback('\u{e24a}'));
    assert!(ui_icons::subtle_fallback('\u{e19a}'));
}

#[test]
fn vkui_cog_uses_one_texture_and_fixed_center_at_rest_and_after_half_turn() {
    let ctx = egui::Context::default();
    let ink = Color32::from_rgb(0x52,0x9e,0xf4);
    let anchor = pos2(90.0,40.0);
    let mut meshes = vec![];
    for progress in [0.0, 0.17, 1.0] {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(ui_icons::Skin::gear(ui,anchor,17.0,ink,progress));
        });
        out.textures_delta.clear();
        let mesh = out.shapes.iter().find_map(|item| match &item.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh),
            _ => None,
        }).unwrap();
        assert!(mesh.calc_bounds().center().distance(anchor) < 0.001);
        assert!(mesh.vertices.iter().all(|v| v.color == ink));
        meshes.push(mesh.clone());
    }
    assert!(meshes.windows(2).all(|p| p[0].texture_id == p[1].texture_id));
    for (v0,v1) in meshes[0].vertices.iter().zip(&meshes[2].vertices) {
        assert!(v1.pos.distance(anchor - (v0.pos-anchor)) < 0.001);
        assert_eq!(v0.uv,v1.uv);
    }
    assert_ne!(meshes[0].vertices, meshes[1].vertices);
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

pub(crate) fn resolve_icon(ui: &Ui, base: char, hovered: bool) -> char {
    let skin = ui_icons::Skin::load(ui.ctx());
    skin.glyph(base, skin.hover(ui, hovered), false)
}

fn local_icon_phase(
    ui: &Ui, skin: ui_icons::Skin, state: Option<(Id, bool)>, key: &'static str, seconds: f64,
) -> f32 {
    state.map_or(0.0, |(id, hovered)| {
        icon_transition::phase(ui, id.with(key), skin.hover(ui, true), hovered, seconds)
    })
}

fn blend_icon(
    ui: &Ui, skin: ui_icons::Skin, base: char, state: Option<(Id, bool)>,
    clips: bool, mut paint: impl FnMut(char, f32),
) {
    let old = skin.glyph(base, false, clips);
    let new = skin.glyph(base, true, clips);
    if old == new {
        paint(old, 1.0);
        return;
    }
    let phase = local_icon_phase(ui, skin, state, "icon_shape", icon_transition::SWAP_SECONDS);
    let (a, b) = icon_transition::weights(phase);
    if a > 0.0 { paint(old, a); }
    if b > 0.0 { paint(new, b); }
}

fn paint_centered_glyph(ui: &Ui, at: egui::Pos2, glyph: char, size: f32, ink: Color32) {
    let g = ui.painter().layout_no_wrap(glyph.to_string(), f(size), ink);
    ui.painter().galley(at - g.mesh_bounds.center().to_vec2(), g, ink);
}

fn paint_ui_icon(
    ui: &Ui, at: egui::Pos2, base: char, size: f32, ink: Color32,
    state: Option<(Id, bool)>, clips: bool,
) {
    let skin = ui_icons::Skin::load(ui.ctx());
    // Rotate the SVG dial only, around its original (12,12) centre.
    if base == '\u{e270}' {
        let progress = state.map_or(0.0, |(id, hovered)| {
            icon_transition::gear_turn(ui, id.with("cog_rotation"), skin.hover(ui, true), hovered)
        });
        if !ui_icons::Skin::gear(ui, at, size, ink, progress) {
            paint_centered_glyph(ui, at, base, size, ink);
        }
        return;
    }
    if base == '\u{e210}' {
        // The editor tool's outline becomes a filled droplet. Reusing the
        // actual slot keeps pointer motion separate from accent or selection.
        let phase=local_icon_phase(ui,skin,state,"blur_tool_shape",icon_transition::SWAP_SECONDS);
        let (old,new)=icon_transition::weights(phase);
        if old>0. {paint_centered_glyph(ui,at,base,size,ink.gamma_multiply(old));}
        if new>0. {
            let at_xy=|x,y|at+vec2(x,y)*size;
            // Flat, convex lower arc and pointed convex top at one fixed center.
            let points=[at_xy(0.,-0.45),at_xy(0.30,-0.10),at_xy(0.37,0.07),
                at_xy(0.35,0.26),at_xy(0.23,0.40),at_xy(0.,0.46),
                at_xy(-0.23,0.40),at_xy(-0.35,0.26),at_xy(-0.37,0.07),at_xy(-0.30,-0.10)];
            ui.painter().add(egui::Shape::convex_polygon(points.to_vec(),ink.gamma_multiply(new),Stroke::NONE));
        }
        return;
    }
    let has_swap = skin.glyph(base, false, clips) != skin.glyph(base, true, clips);
    let emphasis = if !skin.route && !has_swap && ui_icons::subtle_fallback(base) {
        let phase = local_icon_phase(ui, skin, state, "icon_emphasis", icon_transition::EMPHASIS_SECONDS);
        icon_transition::ease(phase)
    } else {
        0.0
    };
    let actual_center = at - vec2(0., emphasis * 0.85);
    let glyph_size = size;
    blend_icon(ui, skin, base, state, clips, |glyph, opacity| {
        let ink = ink.gamma_multiply(opacity);
        if base == '\u{e24a}' {
            ui_icons::Skin::folder(ui, actual_center, glyph_size, ink, glyph);
        } else {
            paint_centered_glyph(ui, actual_center, glyph, glyph_size, ink);
        }
    });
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

/// Non-interactive decorative icons take the active set without assuming hover.
pub fn icon(ui: &Ui, center: egui::Pos2, c: char, size: f32, col: Color32) {
    paint_ui_icon(ui, center, c, size, col, None, false);
}

/// Follow the same flap transition as the desktop tile, including reverse hover.
pub(crate) fn folder_mark_offset(ui: &Ui, id: Id, hovered: bool) -> egui::Vec2 {
    let skin = ui_icons::Skin::load(ui.ctx());
    let base = '\u{e24a}';
    let mut offset = egui::Vec2::ZERO;
    let mut total = 0.;
    blend_icon(ui,skin,base,Some((id.with(base),hovered)),false,|glyph,weight| {
        let point = match glyph {
            '\u{e256}' => vec2(8., 10.),
            '\u{e25a}' | '\u{e260}' => vec2(10., 10.),
            _ => vec2(16., 11.),
        };
        offset += point * weight;
        total += weight;
    });
    offset / total.max(0.001)
}

/// Directly painted controls share the existing response's stable ID and hit box.
pub(crate) fn icon_hover_for(
    ui: &Ui, center: egui::Pos2, base: char, size: f32, col: Color32, id: Id, hovered: bool,
) {
    paint_ui_icon(ui, center, base, size, col, Some((id.with(base), hovered)), false);
}

// Compatibility for the folder-tile follow-up while it is applied independently.
pub(crate) fn icon_hover(ui: &Ui, center: egui::Pos2, base: char, size: f32, col: Color32, hovered: bool) {
    let id = ui.next_auto_id().with("folder_tile_icon");
    icon_hover_for(ui, center, base, size, col, id, hovered);
}

/// Compact route pickers preserve the native selectable row and reserve a fixed
/// icon slot. Drawing after the response makes the whole row a hover target.
pub(crate) fn menu_icon_label(ui: &mut Ui, p: &Pal, current: bool, text: &str) -> Response {
    let Some(base) = icon_for(text) else { return ui.fc_choice(current, text) };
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
        paint_ui_icon(ui, center, base, ICON + 1.0, ink, Some((resp.id, resp.hovered())), text == "Клипы");
    }
    resp
}

pub mod ui_fonts;

pub fn setup_fonts(ctx: &egui::Context) { ui_fonts::setup(ctx,"auto"); }

pub fn f(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn fb(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply_style(ctx: &egui::Context, p: &Pal) {
    glass::configure(ctx, p);
    ctx.all_styles_mut(|s| {
        s.interaction.tooltip_delay = 0.12;
        s.visuals = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let v = &mut s.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.extreme_bg_color = p.field;
        v.faint_bg_color = p.stripe;
        v.override_text_color = Some(p.text);
        v.selection.bg_fill = p.accent.gamma_multiply(0.55);
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        v.hyperlink_color = link_ink(p);
        v.window_corner_radius = CornerRadius::same(if p.glass {20} else {14});
        v.window_stroke = Stroke::new(1.0, p.border);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(if p.glass {14} else {8});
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
    let ink=link_ink(p);
    ui.scope(|ui| {
        ui.visuals_mut().hyperlink_color=ink;
        ui.add(egui::Link::new(egui::RichText::new(label).font(f(T_HINT)).color(ink)))
    }).inner
}

pub fn setup_hyperlink(ui: &mut Ui, p: &Pal, label: &str, url: &str) -> Response {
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
    let (_, label) = icon_parts(text);
    if label.is_empty() {
        return CTL_H;
    }
    (content_width(ui, text, fb(T_TEXT)) + PAD_X * 2.0).ceil()
}

/// Кнопка, которая в тесном ряду сжимается до одной иконки, а подпись уходит в подсказку.
pub fn button_compact(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, compact: bool) -> Response {
    match icon_parts(text).0 {
        Some(c) if compact => {
            let (rect, resp) = ui.allocate_exact_size(vec2(CTL_H + 4.0, CTL_H), Sense::click());
            paint_button(ui, p, rect, &resp, &c.to_string(), kind, true);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), text));
            resp.on_hover_text(text)
        }
        _ => button(ui, p, text, kind),
    }
}

pub fn paint_button(ui: &Ui, p: &Pal, rect: Rect, resp: &Response, text: &str, kind: Kind, enabled: bool) {
    paint_button_glyph(ui, p, rect, resp, (text, text), kind, enabled, None);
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
        && ui.style().animation_time>0. && ui.input(|i|i.focused)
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
        let _=ctx.run_ui(egui::RawInput{time:Some(time),focused:true,..Default::default()},|ui|{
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
    if depth <= 0. || glass::active(p) { return; }
    let face = rect.shrink(1.);
    let shade=if p.dark {32.} else {22.};
    ui.painter().rect_filled(face,radius,Color32::from_black_alpha((shade*depth) as u8));
}

fn paint_button_glyph(
    ui: &Ui, p: &Pal, rect: Rect, resp: &Response, (text, label): (&str, &str), kind: Kind,
    enabled: bool, glyph_override: Option<char>,
) {
    let enabled = enabled && ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if !ui.is_rect_visible(rect) {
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
    let r = rect;
    let fill = lerp(bg, bg_h, h);
    let backdrop = if bg == Color32::TRANSPARENT { lerp(p.card, bg_h, h) } else { fill };
    let fg = if enabled { legible_ink(fg, backdrop) } else { fg };
    let lens = glass::Lens {
        rect: r, fill: backdrop, ink: fg, radius: r.height()*0.5,
        tint: match kind { Kind::Accent => 0.94 + h * 0.05, Kind::Soft => 0.47 + h * 0.15, _ => 0.76 },
    };
    // Destructive inline controls stay unframed. All rectangular actions share the same optics.
    if kind == Kind::Ghost || text == "×" || text == "✕" {
        if enabled && h>0. {
            ui.painter().rect_filled(r.shrink(2.),8,bg_h.gamma_multiply(h*0.68));
        }
    } else if !glass::paint(ui, p, glass::Lens { tint:if enabled {lens.tint} else {0.15}, ..lens }, enabled.then_some(resp)) {
        ui.painter().rect_filled(r, CornerRadius::same(if p.glass {16} else {9}), if enabled { fill } else { fill.gamma_multiply(0.5) });
    }
    inset(ui,p,r,if p.glass {15} else {8},down);

    if enabled && resp.has_focus() && !resp.hovered() {
        ui.painter().rect_stroke(r.shrink(2.0), CornerRadius::same(if p.glass {14} else {7}), Stroke::new(1.5, fg), egui::StrokeKind::Inside);
    }
    let fg = if enabled { fg } else { lerp(p.card,p.text,0.61) };
    let glyph = if matches!(text,"✕"|"×") {
        icon_parts("✕").0
    } else {
        text.chars().next().filter(|c| text.len() == c.len_utf8() && ('\u{e000}'..='\u{f8ff}').contains(c))
    };
    let state = if enabled {
        Some((resp.id, resp.hovered()))
    } else {
        icon_transition::clear_gear(ui, resp.id.with("cog_rotation"));
        for key in ["icon_shape", "icon_emphasis"] {
            icon_transition::phase(ui, resp.id.with(key), false, false, 1.0);
        }
        None
    };
    let has_icon = glyph.is_some() || icon_parts(text).0.is_some() || matches!(text, "‹" | "›" | "Ещё");
    let icon_col = if enabled && has_icon && matches!(kind, Kind::Accent | Kind::Soft) {
        accent_glyph_between(p, fg, bg, bg_h, backdrop, kind == Kind::Accent)
    } else { fg };
    match glyph {
        Some(c) => paint_ui_icon(ui, r.center(), c, ICON + 1.0,
            if icon_ink::protected(c) { fg } else { icon_col }, state, false),
        None if matches!(text, "‹" | "›") => {
            let arrow = if text == "‹" { '\u{e138}' } else { '\u{e13a}' };
            paint_ui_icon(ui, r.center(), arrow, ICON + 1.0, icon_col, state, false);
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
    let h = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    let lens = glass::Lens { fill: lerp(p.soft, p.soft_hover, h), ..glass::Lens::soft(r, p, size * 0.38) };
    if !glass::paint(ui, p, lens, Some(&resp)) {
        ui.painter().rect_filled(r, CornerRadius::same((size * 0.28) as u8), lens.fill);
    } else if resp.has_focus() {
        ui.painter().rect_stroke(r.shrink(2.), 9, Stroke::new(1.5, p.text), StrokeKind::Inside);
    }
    // самолётик из значка Telegram: тот же контур со складкой, залит одним цветом.
    // Контур вогнутый, поэтому рисуется заранее разбитым на треугольники, а тонкая линия по краю сглаживает его.
    let s = size * 0.56 / 13.03;
    let o = r.center() - vec2(11.05 * s, 12.62 * s);
    let col = p.text;
    let mut mesh = egui::Mesh::default();
    for q in TG_PTS {
        mesh.colored_vertex(pos2(o.x + q[0] * s, o.y + q[1] * s), col);
    }
    for t in TG_TRI {
        mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
    }
    let outline: Vec<egui::Pos2> = TG_PTS.iter().map(|q| pos2(o.x + q[0] * s, o.y + q[1] * s)).collect();
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().add(egui::Shape::closed_line(outline, Stroke::new(0.7, col)));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text("Telegram-канал FastClipper: новости и обновления")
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
    if p.glass {
        let painter=ui.painter();
        let hover=boxes.iter().find(|(_,r)|r.hovered()).map_or(&boxes[0].1,|(_,r)|r);
        let rail=glass::Lens {rect,fill:p.soft,ink:p.text,radius:rect.height()*0.5,tint:0.39};
        glass::rail(ui,p,rail,id,hover);
        let selected_ink=p.text;
        if let Some((_,resp))=boxes.get(*cur) {
            let lens=glass::Lens{rect:pill,fill:p.sel,ink:selected_ink,radius:pill.height()*0.5,tint:0.87};
            if !glass::paint(ui,p,lens,Some(resp)){
                painter.rect_filled(pill,13,p.sel);
            }

        }
        for (i,(hit,resp)) in boxes.iter().enumerate() {
            let selected=i==*cur;
            let ink=if !resp.enabled(){p.muted} else if selected {selected_ink} else if !resp.hovered() {p.muted} else {p.text};
            resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),selected,items[i]));
            inset(ui,p,*hit,12,press_depth(ui,resp));
            paint_content_with_icon(ui,hit.center(),items[i],font.clone(),ink,ink,Some((resp.id,resp.hovered())));
            if resp.has_focus() && !resp.hovered() {
                painter.rect_stroke(hit.shrink(1.),12,Stroke::new(1.5,ink),StrokeKind::Inside);
            }
        }
        return changed;
    }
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
        resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),i==c&&!none,items[i]));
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
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = glide(ui,resp.id.with("toggle"),f32::from(*on),0.17);
    let pnt = ui.painter();
    let fill=if p.glass {lerp(p.card,p.text,0.16+0.74*t)}else{lerp(if p.dark { p.soft_hover } else { p.idle }, p.accent, t)};
    let lens = glass::Lens { rect, fill:Color32::TRANSPARENT, ink:p.text, radius: 11., tint:0.42+0.54*t };
    if !glass::paint(ui, p, lens, Some(&resp)) {
        pnt.rect_filled(rect, CornerRadius::same(11), fill);
    }
    inset(ui,p,rect,10,press_depth(ui,&resp));
    let cx = rect.left() + 11.0 + t * (rect.width() - 22.0);
    let knob=if glass::active(p) {lerp(p.muted,p.text,t)} else if p.glass {lerp(p.text,p.card,t)} else {Color32::WHITE};
    pnt.circle_filled(pos2(cx, rect.center().y), 8.0,knob);
    if glass::active(p) && t>0.1 {
        let left=rect.left_center()+vec2(11.,0.);
        pnt.line_segment([left-vec2(0.,3.4*t),left+vec2(0.,3.4*t)],Stroke::new(1.7,p.text.gamma_multiply(t)));
    }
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
    let t = if ui_icons::Skin::load(ui.ctx()).hover(ui,true) {ui.ctx().animate_bool_with_time(resp.id, *on, 0.14)} else {if *on {1.}else{0.}};
    let b = Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(18.0));
    let pnt = ui.painter();
    let fill=if p.glass {lerp(p.card,p.text,0.04+0.94*t)}else{lerp(p.soft_hover,p.accent,t)};
    let lens = glass::Lens { rect: b, fill:Color32::TRANSPARENT, ink:p.text, radius: 5.2, tint: 0.62+0.34*t };
    if !glass::paint(ui, p, lens, Some(&resp)) {
        pnt.rect_filled(b, CornerRadius::same(5), fill);
    }
    inset(ui,p,b,4,press_depth(ui,&resp));
    // пустая галочка обведена: на чёрном фоне OLED и в светлой теме заливки одной мало
    if t < 0.95 && !glass::active(p) {
        pnt.rect_stroke(b, CornerRadius::same(5), Stroke::new(1.0, p.muted.gamma_multiply(0.6 * (1.0 - t))), StrokeKind::Inside);
    }
    if t > 0.05 {
        let s = Stroke::new(2.1, (if glass::active(p){p.text} else if p.glass {p.card} else {p.on_accent}).gamma_multiply(t));
        let (a, m, z) = (pos2(b.left() + 4.5, b.center().y), pos2(b.left() + 7.8, b.bottom() - 5.0), pos2(b.right() - 4.0, b.top() + 5.0));
        let draw=ease_out(t);
        pnt.line_segment([a, a+(m-a)*(draw/0.36).min(1.)], s);
        if draw>0.36 {pnt.line_segment([m, m+(z-m)*((draw-0.36)/0.64)], s);}
    }
    resp.widget_info(||egui::WidgetInfo::selected(egui::Role::CheckBox,resp.enabled(),*on,text));
    if resp.has_focus() && !resp.hovered() {
        pnt.rect_stroke(b.expand(2.), 7, Stroke::new(1.5, p.text), StrokeKind::Outside);
    }
    let y=if galley.mesh_bounds.is_finite(){galley.mesh_bounds.center().y}else{galley.size().y/2.};
    pnt.galley(pos2(rect.left()+26.,rect.center().y-y),galley,p.text);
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

/// Поле ввода высотой как кнопка. width — полная ширина поля вместе с полями внутри.
pub fn input(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, width: f32) -> Response {
    input_ex(ui, p, text, hint, width, false, true)
}

pub fn input_ex(ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, width: f32, password: bool, enabled: bool) -> Response {
    let input=egui::TextEdit::singleline(text)
            .hint_text(egui::RichText::new(hint).font(f(T_TEXT)).color(p.muted))
            .password(password)
            .desired_width(width.max(40.0))
            .min_size(vec2(0.0, CTL_H))
            .vertical_align(egui::Align::Center)
            .margin(vec2(10.0, 6.0))
            .font(f(T_TEXT));
    edit_field(ui,p,enabled,input.background_color(p.field))
}

pub(crate) fn edit_field(ui:&mut Ui,p:&Pal,enabled:bool,input:egui::TextEdit<'_>)->Response {
    let slot=glass::active(p).then(||ui.painter().add(egui::Shape::Noop));
    let field=ui.add_enabled(enabled, if slot.is_some() {
        input.frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10,6)))
    }else{input});
    if let Some(slot)=slot {glass::behind_input(ui,p,&field,slot);}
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
    let (r, _) = ui.allocate_exact_size(vec2(width, CTL_H), Sense::hover());
    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(r.left_center(), Align2::LEFT_CENTER, text, f(T_TEXT), if muted { p.muted } else { p.text });
}

/// Пустое состояние списка: иконка, строка и подсказка по центру свободного места.
pub fn empty(ui: &mut Ui, p: &Pal, ic: char, title: &str, hint: &str) {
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
    let id = ui.id().with("fc_picker");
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
        let r = edit_field(ui,p,true,egui::TextEdit::singleline(&mut txt).id(hid).desired_width(110.0).min_size(vec2(0.0, CTL_H)).vertical_align(egui::Align::Center).margin(vec2(10.0, 6.0)).font(FontId::monospace(13.0)).background_color(p.field));
        if r.changed() {
            if let Some(c) = parse_hex(&txt) {
                *col = c;
                changed = true;
            }
        }
        ui.data_mut(|d| d.insert_temp(hid, txt));
        label(ui, p, "код цвета, например #9146ff", T_HINT, true);
    });
    changed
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
    egui::Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(GAP_L as i8)
}

pub fn panel(p: &Pal) -> egui::Frame {
    let fill = if glass::active(p) { p.field.gamma_multiply(0.59) } else { p.field };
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
        format!("{sign}{whole}{fraction} с")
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
    let field = if unit == " с" {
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

/// Кнопка, которая может быть выключенной на вид: тусклая и без подсветки. Нажатие всё равно приходит,
/// чтобы показать подсказку, чего не хватает. compact — сжать до иконки, как в `button_compact`.
pub fn button_dim(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, enabled: bool, compact: bool) -> Response {
    ui.add_enabled_ui(enabled,|ui|match icon_parts(text).0 {
        Some(c) if compact => {
            let (rect, resp) = ui.allocate_exact_size(vec2(CTL_H + 4.0, CTL_H), Sense::click());
            paint_button(ui, p, rect, &resp, &c.to_string(), kind, enabled);
            resp.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,resp.enabled(),text));
            resp.on_hover_text(text)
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

pub(crate) fn static_editor_icons<R>(ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> R) -> R {
    ui_icons::Skin::with_hover_policy(ui, true, draw)
}

pub(crate) fn fixed_route_icons<R>(ui:&mut Ui,draw:impl FnOnce(&mut Ui)->R)->R {
    ui_icons::Skin::fixed_route_region(ui,draw)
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
        if compact {
            let icon=mark.unwrap_or('\u{e1ca}').to_string();
            paint_button(ui,p,rect,&response,&icon,Kind::Soft,enabled);
        } else {
            paint_button_glyph(ui,p,rect,&response,(label,label),Kind::Soft,enabled,mark);
        }
        response.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(),
            if marked {format!("{label} · скопировано")} else {label.to_owned()}));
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
fn only_scoped_active_editor_tools_and_global_routes_have_semantic_hover() {
    let ctx=egui::Context::default();
    ctx.run_ui(egui::RawInput::default(),|ui|{
        let ordinary=resolve_icon(ui,'\u{e3d0}',true);
        assert_ne!(ordinary,'\u{e3d0}');
        static_editor_icons(ui,|ui|{
            for c in ['\u{e3d0}','\u{e39e}','\u{e1ca}','\u{e1fe}','\u{e210}','\u{e3d4}','\u{e32a}'] {
                assert_eq!(resolve_icon(ui,c,true),c);
            }
            editor_tools_hover(ui,|ui|{
                for label in ["Рамки","Надписи","Субтитры","Медиа","Фоновое видео","Фон","Картинка"] {
                    let base=icon_for(label).unwrap();
                    // Tools without an equivalent alternate keep their semantic glyph.
                    assert_eq!(resolve_icon(ui,base,true)!=base,matches!(label,"Надписи"|"Медиа"),"{label}");
                }
            });
            assert_eq!(resolve_icon(ui,'\u{e3d0}',true),'\u{e3d0}');
        });
        fixed_route_icons(ui, |ui|{
            assert_ne!(resolve_icon(ui,'\u{e19a}',true),'\u{e19a}');
            assert_eq!(resolve_icon(ui,'\u{e19a}',false),'\u{e19a}');
        });
        assert_eq!(resolve_icon(ui,'\u{e19a}',true),'\u{e19a}');
    }).textures_delta.clear();
}

/// Маленький значок подсказки: длинное пояснение живёт в его тултипе.
pub fn help(ui: &mut Ui, p: &Pal, text: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    help_at(ui, p, r.center(), resp.id, resp.hovered());
    resp.on_hover_text(text)
}

pub fn help_at(ui: &Ui, p: &Pal, c: egui::Pos2, id: Id, hovered: bool) {
    let skin = ui_icons::Skin::load(ui.ctx());
    let phase = local_icon_phase(ui, skin, Some((id, hovered)), "help_mark", icon_transition::SWAP_SECONDS);
    let neutral = lerp(p.muted, p.text, icon_transition::ease(phase));
    let col = if ui.is_enabled() {
        accent_glyph_between(p, neutral, p.card, p.soft_hover, p.card, false)
    } else { neutral };
    skin.help_outline(ui, c, 17.0, col);
    let (question, check) = icon_transition::weights(phase);
    if question > 0.0 { skin.help_mark(ui, c, 17.0, col.gamma_multiply(question), false); }
    if check > 0.0 { skin.help_mark(ui, c, 17.0, col.gamma_multiply(check), true); }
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
        let r = frame
            .show(ui, |ui| {
                ui.set_max_width(max_w);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(20.0, 22.0), Sense::hover());
                    let c = ir.center();
                    ui.painter().circle_filled(c, 9.0, col);
                    let on = if kind == 0 { p.on_accent } else if p.dark { hex(0x18181b) } else { Color32::WHITE };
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
                        act = button(ui, p, a, Kind::Accent).clicked();
                    }
                });
            })
            .response;
        if !act && r.interact(Sense::click()).clicked() {
            close = true;
        }
    });
    (act, close)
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
fn settings_hover_rotates_only_the_dial_in_focused_window() {
    use egui::Pos2;
    for name in ["glass_dark","glass_light","dark","light","oled"] {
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
            let gear=out.shapes.iter().find_map(|s|match &s.shape {
                egui::Shape::Mesh(m) if m.texture_id!=egui::TextureId::default()=>Some((m.calc_bounds().center(),m.vertices[0].pos)),
                _=>None,
            }).unwrap();
            out.textures_delta.clear();
            (r,gear.0,gear.1)
        };
        let outside=pos2(390.,80.);
        let (r,center,corner)=frame(1.,outside);
        frame(1.02,r.center());
        let mut moved=false;
        for i in 1..=35 {
            let (btn,axis,vertex)=frame(1.02+i as f64/60.,if i<17 {r.center()}else{outside});
            assert_eq!(r,btn);
            assert!(axis.distance(center)<0.01);
            moved|=vertex.distance(corner)>0.25;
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
        let icons: Vec<_> = out.shapes.iter().filter_map(|item| match &item.shape {
            egui::Shape::Text(t) => Some(t.visual_bounding_rect().center()),
            egui::Shape::Mesh(gear) if gear.texture_id != egui::TextureId::default() =>
                Some(gear.calc_bounds().center()),
            _ => None,
        }).collect();
        assert_eq!(icons.len(), 2);
        for (center, icon) in centers.iter().zip(icons) {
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
                let _ = ctx.run_ui(input, |ui| {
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
fn icon_sets_fallback_emphasizes_history_and_find_without_reflow_or_bounce() {
    fn draw(ctx: &egui::Context, p: &Pal, text: &str, time: f64, cursor: Option<egui::Pos2>)
        -> (Rect, egui::Pos2, egui::Pos2)
    {
        let glyph = icon_for(text).unwrap().to_string();
        let mut rect = Rect::NOTHING;
        let mut out = ctx.run_ui(egui::RawInput {
            time: Some(time),
            events: cursor.into_iter().map(egui::Event::PointerMoved).collect(),
            ..Default::default()
        }, |ui| { rect = button(ui, p, text, Kind::Soft).rect; });
        let center = |s: &str| out.shapes.iter().find_map(|part| match &part.shape {
            egui::Shape::Text(t) if t.galley.job.text == s => Some(t.visual_bounding_rect().center()),
            _ => None,
        }).unwrap();
        let result = (rect, center(text), center(&glyph));
        out.textures_delta.clear();
        result
    }

    let p = palette("dark");
    for text in ["История","Найти моменты"] {
        let ctx = egui::Context::default();
        setup_fonts(&ctx);
        let idle = draw(&ctx, &p, text, 0.0, None);
        draw(&ctx, &p, text, 0.1, Some(idle.0.center()));
        let mut hovered = idle;
        for i in 1..16 {
            hovered = draw(&ctx, &p, text, 0.1 + f64::from(i) / 30.0, None);
        }
        assert_eq!(hovered.0, idle.0, "hitbox {text}");
        assert_eq!(hovered.1, idle.1, "label {text}");
        assert!(hovered.2.y < idle.2.y && idle.2.y - hovered.2.y < 1.5, "emphasis {text}");
        let held = draw(&ctx, &p, text, 1.0, None);
        assert!(held.2.distance(hovered.2) < 0.2, "stays still {text}");
        let mut cfg = crate::store::Config::default();
        cfg.logo_calm = true;
        sync_icon_skin(&ctx, &cfg);
        let calm = draw(&ctx, &p, text, 1.1, None);
        assert_eq!(calm.2, idle.2, "calm {text}");
    }

    for base in ["Стоп", "Удалить", "Сбросить", "YouTube"] {
        assert!(!ui_icons::subtle_fallback(icon_for(base).unwrap()), "protected {base}");
    }
}
