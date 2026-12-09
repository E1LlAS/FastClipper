//! Модель редактора без окна: виды клипа, рамки, надписи, баннеры, СДВГ-видео, субтитры, сборка ffmpeg и сохранение.
use crate::ff;
use crate::paint::{self, TextStyle};
use crate::subs::{Phrase, Word};
use image::{Rgba, RgbaImage};
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SDVG_H: u32 = 640;
pub const SLIDE: f64 = 0.35;
pub const SUB_IN: f64 = 0.2;
pub const MODES: &[(&str, &str)] = &[("На весь экран", "fill"), ("Вебка + игра", "split"), ("С размытым фоном", "fit"), ("Вырезать область", "frame")];
pub const SUB_ANIMS: &[&str] = &[
    "Выскакивает", "Подсветка слова", "Караоке", "Слово крупнее", "Проявляется", "Выезжает снизу", "Выезжает сбоку", "Падает сверху", "Прыгает",
    "Пульсирует", "Дрожит", "Печатается", "Без анимации",
];
/// Анимации, где по фразе бежит текущее слово.
pub fn sub_words_anim(a: &str) -> bool {
    matches!(a, "Подсветка слова" | "Караоке" | "Слово крупнее")
}
/// Анимации, которые идут всю фразу, а не только при появлении.
pub fn sub_live_anim(a: &str) -> bool {
    sub_words_anim(a) || matches!(a, "Пульсирует" | "Дрожит")
}
/// Анимации надписей: первые идут один раз при появлении, «Пульсирует» и «Дрожит» повторяются всё время.
pub const TEXT_ANIMS: &[&str] = &["Без анимации", "Проявляется", "Выскакивает", "Выезжает снизу", "Выезжает сбоку", "Падает сверху", "Печатается", "Пульсирует", "Дрожит"];
pub const TEXT_IN: f64 = 0.45;
pub const IMG_EXT: &[&str] = &["png", "jpg", "jpeg", "webp"];
pub const VID_EXT: &[&str] = &["mp4", "mov", "mkv", "webm"];
pub const AUD_EXT: &[&str] = &["mp3", "wav", "ogg", "m4a", "flac", "aac", "opus"];

/// Участок клипа, который вырезается целиком или остаётся без звука. Секунды от начала отрезка.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub t0: f64,
    pub t1: f64,
    /// true — участок вырезан из клипа, false — картинка идёт, звука нет.
    pub cut: bool,
}

/// Своё аудио под клип.
#[derive(Clone, Debug, PartialEq)]
pub struct Music {
    pub path: String,
    /// Громкость трека: 1.0 — как в файле.
    pub vol: f32,
    /// С какой секунды клипа трек начинает играть.
    pub at: f64,
    /// Сколько секунд от начала трека пропустить.
    pub from: f64,
    /// Длина файла в секундах.
    pub dur: f64,
    /// Играть по кругу, если аудио короче клипа. Голосовому или звуку это не нужно, музыке — бывает.
    pub repeat: bool,
}

impl Music {
    /// Сколько секунд аудио звучит с места включения: без повтора — до конца файла.
    pub fn plays(&self) -> f64 {
        // длина неизвестна (ffmpeg её не назвал): считаем, что аудио хватит до конца клипа
        if self.repeat || self.dur <= 0.0 { f64::INFINITY } else { (self.dur - self.from).max(0.0) }
    }
}

pub fn hint(mode: &str) -> &'static str {
    match mode {
        "fill" => "Кадр 9:16 вырезается из ролика без полос. Кликни или тяни по ролику, чтобы сдвинуть рамку, или тяни картинку прямо на «Что получится».",
        "split" => "Области ролика встают друг под другом: вебка сверху, игра снизу. Выбери рамку и выдели её на ролике, углы тянутся мышью.",
        "fit" => "Ролик целиком по центру, по краям размытый фон. Можно выделить область мышью. На «Что получится» колесо мыши приближает ролик, мышью его можно двигать.",
        _ => "Сохраняется только выделенная область, как есть, без поворота в вертикаль.",
    }
}

pub fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}

pub type Rect4 = [f64; 4];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameRect {
    pub name: String,
    pub rect: Rect4,
    pub weight: f64,
    /// Свободная обрезка: область любой формы целиком вписывается в своё место в клипе,
    /// пустые края заполняет сильно размытое зеркало этой же области.
    #[serde(default)]
    pub free: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    pub font: String,
    pub size: f32,
    pub color: String,
    pub x: f64,
    pub y: f64,
    /// анимация из TEXT_ANIMS
    #[serde(default = "no_anim")]
    pub anim: String,
    /// с какой секунды отрезка видна надпись
    #[serde(default)]
    pub at: f64,
}

fn no_anim() -> String {
    TEXT_ANIMS[0].into()
}

/// Состояние надписи в момент времени: масштаб, прозрачность, сдвиг по x и y (доли кадра), сколько букв видно (-1 — все).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSt {
    pub scale: f32,
    pub alpha: f32,
    pub dx: f32,
    pub dy: f32,
    pub chars: i32,
}

impl TextSt {
    pub const REST: TextSt = TextSt { scale: 1.0, alpha: 1.0, dx: 0.0, dy: 0.0, chars: -1 };
    pub fn key(&self) -> (i32, i32, i32, i32, i32) {
        ((self.scale * 100.0).round() as i32, (self.alpha * 100.0).round() as i32, (self.dx * 1000.0).round() as i32, (self.dy * 1000.0).round() as i32, self.chars)
    }
}

/// Состояние фразы субтитров: масштаб, прозрачность, сдвиг вниз (доли размера), подсвеченное слово, сдвиг вбок (доли ширины), сколько букв видно.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubSt {
    pub scale: f32,
    pub alpha: f32,
    pub drop: f32,
    pub word: i32,
    pub dx: f32,
    pub chars: i32,
}

impl SubSt {
    pub fn key(&self) -> (i32, i32, i32, i32, i32, i32) {
        ((self.scale * 100.0) as i32, (self.alpha * 100.0) as i32, (self.drop * 100.0) as i32, self.word, (self.dx * 100.0) as i32, self.chars)
    }
}

impl Text {
    /// Как выглядит надпись через u секунд после своего появления. None — надписи ещё нет.
    pub fn state(&self, u: f64) -> Option<TextSt> {
        if u < 0.0 {
            return None;
        }
        let k = (u / TEXT_IN).clamp(0.0, 1.0) as f32;
        let e = 1.0 - (1.0 - k).powi(3);
        let r = |v: f32| (v * 100.0).round() / 100.0;
        let pop = |k: f32| 0.55 + 0.45 * (1.0 - (1.0 - k).powi(3)) + 0.12 * (std::f32::consts::PI * k).sin();
        let mut st = TextSt::REST;
        match self.anim.as_str() {
            "Проявляется" => st.alpha = r(k),
            "Выскакивает" if k < 1.0 => {
                st.scale = r(pop(k));
                st.alpha = r((k * 3.0).min(1.0));
            }
            "Выезжает снизу" => {
                st.dy = r(0.35 * (1.0 - e));
                st.alpha = r((k * 2.0).min(1.0));
            }
            "Выезжает сбоку" => {
                st.dx = r(-0.8 * (1.0 - e));
                st.alpha = r((k * 2.0).min(1.0));
            }
            "Падает сверху" => {
                // падает и чуть подпрыгивает
                let b = if k < 0.7 { -0.3 * (1.0 - k / 0.7).powi(2) } else { -0.025 * (std::f32::consts::PI * (k - 0.7) / 0.3).sin() };
                st.dy = r(b);
                st.alpha = r((k * 3.0).min(1.0));
            }
            "Печатается" => {
                let n = self.text.chars().count();
                let per = (1.2 / n.max(1) as f64).min(0.07);
                st.chars = ((u / per) as usize).min(n) as i32;
                if st.chars as usize >= n {
                    st.chars = -1;
                }
            }
            "Пульсирует" => {
                // сначала выскакивает, потом мягко дышит раз в секунду
                if k < 1.0 {
                    st.scale = r(pop(k));
                    st.alpha = r((k * 3.0).min(1.0));
                } else {
                    let ph = ((u - TEXT_IN) * 30.0).round() / 30.0;
                    st.scale = r(1.0 + 0.07 * (2.0 * std::f64::consts::PI * ph).sin() as f32);
                }
            }
            "Дрожит" => {
                let f = ((u * 30.0).round() as i64).rem_euclid(30) as f32;
                // псевдослучайная дрожь с периодом в секунду
                st.dx = ((f * 12.9898).sin() * 43758.545).fract() * 0.012 - 0.006;
                st.dy = ((f * 78.233).sin() * 12345.678).fract() * 0.008 - 0.004;
                st.dx = (st.dx * 1000.0).round() / 1000.0;
                st.dy = (st.dy * 1000.0).round() / 1000.0;
            }
            _ => {}
        }
        Some(st)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Banner {
    pub path: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub t: f64,
    pub d: f64,
    pub max: f64,
    pub video: bool,
    pub pause: bool,
    pub aspect: f64,
    /// анимация появления из BANNER_ANIMS
    #[serde(default = "banner_anim_default")]
    pub anim: String,
    /// как баннер уходит, из BANNER_OUTS
    #[serde(default = "banner_out_default")]
    pub out: String,
    /// громкость звука видео-баннера: 1.0 — как в файле
    #[serde(default = "banner_vol_default")]
    pub vol: f32,
    /// у видео-баннера есть звуковая дорожка
    #[serde(default)]
    pub sound: bool,
    /// пока клип стоит ради баннера, фон размыт
    #[serde(default)]
    pub blur: bool,
}

pub const BANNER_ANIMS: &[&str] = &["Выезжает снизу", "Выезжает сверху", "Выезжает сбоку", "Проявляется", "Выскакивает", "Без анимации"];

/// Как баннер уходит в конце: зеркально появлению, растворяется или просто пропадает.
pub const BANNER_OUTS: &[&str] = &["Так же, как появился", "Растворяется", "Без анимации"];

fn banner_anim_default() -> String {
    BANNER_ANIMS[0].into()
}

fn banner_out_default() -> String {
    BANNER_OUTS[0].into()
}

fn banner_vol_default() -> f32 {
    1.0
}

/// Появление баннера через k секунд после старта: (сдвиг x в ширинах кадра, сдвиг y в высотах кадра от места до края,
/// прозрачность, масштаб). Одна формула для окна «Что получится» и для сохранённого клипа.
pub fn banner_in(anim: &str, k: f64) -> (f64, f64, f64, f64) {
    let e = (k / SLIDE).clamp(0.0, 1.0);
    let out = 1.0 - (1.0 - e).powi(3);
    match anim {
        "Выезжает сверху" => (0.0, -(1.0 - out), 1.0, 1.0),
        "Выезжает сбоку" => (1.0 - out, 0.0, 1.0, 1.0),
        "Проявляется" => (0.0, 0.0, e, 1.0),
        "Выскакивает" => (0.0, 0.0, e.min(1.0), 0.6 + 0.4 * out + 0.08 * (std::f64::consts::PI * e).sin()),
        "Без анимации" => (0.0, 0.0, 1.0, 1.0),
        _ => (0.0, 1.0 - out, 1.0, 1.0),
    }
}

/// Баннер через k секунд после начала, когда до его конца осталось left секунд: появление и уход.
/// Те же четыре числа, что у banner_in. Одна формула для окна «Что получится» и для сохранённого клипа.
pub fn banner_at(anim: &str, out: &str, k: f64, left: f64) -> (f64, f64, f64, f64) {
    if left < SLIDE && left < k {
        match out {
            "Без анимации" => (0.0, 0.0, 1.0, 1.0),
            "Растворяется" => (0.0, 0.0, (left / SLIDE).clamp(0.0, 1.0), 1.0),
            _ => banner_in(anim, left.max(0.0)),
        }
    } else {
        banner_in(anim, k)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubStyle {
    pub font: String,
    pub size: f32,
    pub color: String,
    pub y: f64,
    pub upper: bool,
    pub anim: String,
    pub hi: String,
    pub plate: bool,
}

impl Default for SubStyle {
    fn default() -> Self {
        let fonts = paint::available();
        Self {
            font: fonts.first().map(|s| s.to_string()).unwrap_or_default(),
            size: 72.0,
            color: "Белый".into(),
            y: 0.7,
            upper: true,
            anim: SUB_ANIMS[0].into(),
            hi: "Жёлтый".into(),
            plate: false,
        }
    }
}

/// Картинка клипа: цвет, сглаживание кожи на вебке и чёткость нейросетью. Ползунки цвета от -100 до 100.
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Look {
    pub bright: i32,
    pub contrast: i32,
    pub sat: i32,
    pub warm: i32,
    pub skin: bool,
    pub skin_k: u32,
    pub sharp: bool,
}

impl Look {
    pub fn color_on(&self) -> bool {
        self.bright != 0 || self.contrast != 0 || self.sat != 0 || self.warm != 0
    }

    pub fn reset_color(&mut self) {
        (self.bright, self.contrast, self.sat, self.warm) = (0, 0, 0, 0);
    }

    /// Ключи ffmpeg для цвета. eq работает в яркости и цвете, colorbalance сдвигает средние тона.
    pub fn color_filter(&self) -> Option<String> {
        if !self.color_on() {
            return None;
        }
        let (b, c, s, w) = (self.bright as f32 / 100.0, self.contrast as f32 / 100.0, self.sat as f32 / 100.0, self.warm as f32 / 100.0);
        let mut f = format!("eq=brightness={:.3}:contrast={:.3}:saturation={:.3}", b * 0.2, 1.0 + c * 0.5, (1.0 + s * 0.8).max(0.0));
        if self.warm != 0 {
            f += &format!(",colorbalance=rm={:.3}:bm={:.3}", w * 0.12, -w * 0.12);
        }
        Some(f)
    }

    /// Сглаживание кожи: размывает только ровные места (кожу), края и детали остаются.
    pub fn skin_filter(&self) -> Option<String> {
        if !self.skin || self.skin_k == 0 {
            return None;
        }
        let k = self.skin_k.min(100) as f32 / 100.0;
        Some(format!("smartblur=lr={:.2}:ls={:.2}:lt={:.1}:cr={:.2}:cs={:.2}:ct={:.1}", 1.5 + 3.0 * k, 0.3 + 0.7 * k, 4.0 + 12.0 * k, 1.0 + 2.0 * k, 0.2 + 0.5 * k, 3.0 + 8.0 * k))
    }

    /// То же для превью: меняет кадр RGB прямо в памяти. `skin_rect` – доли кадра, где сглаживать.
    pub fn apply_rgb(&self, w: usize, h: usize, rgb: &mut [u8], skin_rect: Option<Rect4>) {
        if self.color_on() {
            let (b, c, s, wm) = (self.bright as f32 / 100.0 * 0.2, 1.0 + self.contrast as f32 / 100.0 * 0.5, (1.0 + self.sat as f32 / 100.0 * 0.8).max(0.0), self.warm as f32 / 100.0 * 0.06);
            for px in rgb.chunks_exact_mut(3) {
                let (r, g, bl) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
                let y = 0.299 * r + 0.587 * g + 0.114 * bl;
                let y2 = (y - 0.5) * c + 0.5 + b;
                let f = |v: f32, d: f32| (((y2 + (v - y) * s) + d).clamp(0.0, 1.0) * 255.0) as u8;
                px[0] = f(r, wm);
                px[1] = f(g, 0.0);
                px[2] = f(bl, -wm);
            }
        }
        if let (Some(rc), true) = (skin_rect, self.skin && self.skin_k > 0) {
            let k = self.skin_k.min(100) as f32 / 100.0;
            let (x0, y0) = ((rc[0] * w as f64) as usize, (rc[1] * h as f64) as usize);
            let (x1, y1) = (((rc[2] * w as f64) as usize).min(w), ((rc[3] * h as f64) as usize).min(h));
            if x1 <= x0 + 4 || y1 <= y0 + 4 {
                return;
            }
            let src: Vec<u8> = rgb.to_vec();
            let rad = (1.0 + 2.0 * k) as i32;
            let th = 10.0 + 30.0 * k;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 3;
                    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
                    for dy in -rad..=rad {
                        for dx in -rad..=rad {
                            let (xx, yy) = ((x as i32 + dx).clamp(x0 as i32, x1 as i32 - 1) as usize, (y as i32 + dy).clamp(y0 as i32, y1 as i32 - 1) as usize);
                            let j = (yy * w + xx) * 3;
                            // только похожие соседи: так размывается кожа, а края лица и глаз остаются
                            let d = (src[j] as f32 - src[i] as f32).abs() + (src[j + 1] as f32 - src[i + 1] as f32).abs() + (src[j + 2] as f32 - src[i + 2] as f32).abs();
                            if d < th {
                                for c in 0..3 {
                                    sum[c] += src[j + c] as f32;
                                }
                                n += 1.0;
                            }
                        }
                    }
                    for c in 0..3 {
                        let v = sum[c] / n;
                        rgb[i + c] = (src[i + c] as f32 * (1.0 - k * 0.85) + v * k * 0.85) as u8;
                    }
                }
            }
        }
    }
}

/// Сохранённая настройка редактора: как стоят рамки, вид клипа, СДВГ, субтитры, надписи, баннеры.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub mode: String,
    pub rects: Vec<FrameRect>,
    pub crop: Option<Rect4>,
    pub fill_x: f64,
    pub sdvg: bool,
    pub sdvg_top: bool,
    pub sdvg_h: u32,
    pub sdvg_pan: [f64; 2],
    pub stock: Option<String>,
    pub sub: Option<SubStyle>,
    pub texts: Vec<Text>,
    pub banners: Vec<Banner>,
    pub volume: f32,
    pub look: Look,
}

/// Файл пресетов: список и какой ставить каждому новому клипу.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Presets {
    pub list: Vec<Preset>,
    pub auto: Option<String>,
}

impl Presets {
    fn path() -> PathBuf {
        crate::store::app_dir().join("presets.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(crate::store::app_dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = Self::path().with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, Self::path());
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&Preset> {
        self.list.iter().find(|p| p.name == name)
    }

    /// Сохраняет пресет; пресет с тем же названием заменяется.
    pub fn put(&mut self, p: Preset) {
        match self.list.iter_mut().find(|x| x.name == p.name) {
            Some(x) => *x = p,
            None => self.list.push(p),
        }
        self.save();
    }

    pub fn remove(&mut self, name: &str) {
        self.list.retain(|p| p.name != name);
        if self.auto.as_deref() == Some(name) {
            self.auto = None;
        }
        self.save();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layer {
    Text(usize),
    Banner(usize),
    Sdvg,
    Subs,
}

/// Откуда берётся картинка участка результата.
#[derive(Clone, Copy, Debug)]
pub enum Src {
    Frame([f32; 4]),
    /// Размытое зеркало этой части ролика: фон под свободной рамкой.
    Mirror([f32; 4]),
    Blur,
    Stock([f32; 4]),
    Black,
}

#[derive(Clone)]
pub struct Edit {
    pub path: String,
    pub dur: f64,
    pub size: (u32, u32),
    pub has_audio: bool,
    pub a: f64,
    pub b: f64,
    pub mode: String,
    pub crop: Option<Rect4>,
    pub fill_x: f64,
    pub rects: Vec<FrameRect>,
    pub active: usize,
    pub texts: Vec<Text>,
    pub banners: Vec<Banner>,
    pub layer: Option<Layer>,
    pub sdvg: bool,
    pub sdvg_top: bool,
    pub sdvg_h: u32,
    pub sdvg_pan: [f64; 2],
    pub stock: Option<String>,
    pub stock_size: (u32, u32),
    pub subs: Vec<Phrase>,
    pub words: Vec<Word>,
    pub sub: SubStyle,
    /// Громкость клипа: 1.0 — как в исходнике.
    pub volume: f32,
    /// Вырезанные и заглушённые участки.
    pub ranges: Vec<Range>,
    pub music: Option<Music>,
    /// цвет, кожа, чёткость
    pub look: Look,
    /// с какой секунды файла читать отрезок при сохранении (None – с начала отрезка `a`)
    pub src_ss: Option<f64>,
}

impl Default for Edit {
    fn default() -> Self {
        let mut e = Self {
            path: String::new(),
            dur: 0.0,
            size: (1280, 720),
            has_audio: true,
            a: 0.0,
            b: 0.0,
            mode: "fill".into(),
            crop: None,
            fill_x: 0.5,
            rects: vec![],
            active: 0,
            texts: vec![],
            banners: vec![],
            layer: None,
            sdvg: false,
            sdvg_top: false,
            sdvg_h: SDVG_H,
            sdvg_pan: [0.5, 0.5],
            stock: None,
            stock_size: (16, 9),
            subs: vec![],
            words: vec![],
            sub: SubStyle::default(),
            volume: 1.0,
            ranges: vec![],
            music: None,
            look: Look::default(),
            src_ss: None,
        };
        e.default_rects();
        e
    }
}

impl Edit {
    pub fn open(path: &str) -> Self {
        let (dur, size, has_audio) = ff::probe(path);
        let mut e = Self { path: path.into(), dur, size, has_audio, a: 0.0, b: dur, ..Default::default() };
        e.mode = if size.1 > size.0 { "frame".into() } else { "fill".into() };
        e.default_rects();
        e
    }

    pub fn span(&self) -> f64 {
        self.b - self.a
    }

    pub fn has_sdvg(&self) -> bool {
        self.sdvg && self.mode != "frame"
    }

    /// Высота основной части клипа: вся высота или без СДВГ-видео.
    pub fn main_h(&self) -> u32 {
        if self.has_sdvg() { 1920 - self.sdvg_h } else { 1920 }
    }

    pub fn out_size(&self) -> (u32, u32) {
        if self.mode == "frame" {
            let (w, h) = self.size;
            let [x0, y0, x1, y1] = self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            (even((x1 - x0) * w as f64), even((y1 - y0) * h as f64))
        } else {
            (1080, 1920)
        }
    }

    pub fn heights(&self, total: u32) -> Vec<u32> {
        let sum: f64 = self.rects.iter().map(|r| r.weight).sum::<f64>().max(1e-9);
        let mut hs: Vec<u32> = self.rects.iter().map(|r| even(total as f64 * r.weight / sum)).collect();
        let head: u32 = hs[..hs.len() - 1].iter().sum();
        *hs.last_mut().unwrap() = total.saturating_sub(head).max(2);
        hs
    }

    pub fn shares(&self) -> Vec<f64> {
        let t: f64 = self.rects.iter().map(|r| r.weight).sum::<f64>().max(1e-9);
        self.rects.iter().map(|r| r.weight * 100.0 / t).collect()
    }

    /// Выбранная рамка занимает pct процентов высоты, остальные делят остаток в прежней пропорции.
    pub fn set_share(&mut self, i: usize, pct: f64) {
        let n = self.rects.len();
        if i >= n {
            return;
        }
        let pct = pct.round().max(10.0).min((100.0 - 10.0 * (n as f64 - 1.0)).max(10.0));
        let sh = self.shares();
        let rest = (sh.iter().sum::<f64>() - sh[i]).max(1e-9);
        let mut new: Vec<f64> = (0..n).map(|j| if j == i { pct } else { (sh[j] / rest * (100.0 - pct)).max(10.0) }).collect();
        let over = new.iter().sum::<f64>() - 100.0;
        if over > 0.01 {
            // лишнее снимается с тех, у кого есть запас над 10%, по размеру запаса: ни одна доля не уходит ниже 10
            let slack: f64 = (0..n).filter(|j| *j != i).map(|j| new[j] - 10.0).sum::<f64>().max(1e-9);
            for j in (0..n).filter(|j| *j != i) {
                new[j] = (new[j] - over * (new[j] - 10.0) / slack).max(10.0);
            }
        }
        for (r, w) in self.rects.iter_mut().zip(new) {
            r.weight = w;
        }
        self.refit();
    }

    /// Подгоняет рамку (доли кадра) под соотношение ширины к высоте ratio в пикселях.
    pub fn aspect(&self, rect: Rect4, ratio: f64) -> Rect4 {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let [x0, y0, x1, y1] = rect;
        let mut pw = (0.05 * w).max((x1 - x0) * w);
        let mut ph = pw / ratio;
        if ph > h {
            ph = h;
            pw = h * ratio;
        }
        if pw > w {
            pw = w;
            ph = w / ratio;
        }
        let (cx, cy) = ((x0 + x1) / 2.0 * w, (y0 + y1) / 2.0 * h);
        let px0 = (cx - pw / 2.0).clamp(0.0, (w - pw).max(0.0));
        let py0 = (cy - ph / 2.0).clamp(0.0, (h - ph).max(0.0));
        [px0 / w, py0 / h, (px0 + pw) / w, (py0 + ph) / h]
    }

    /// Рамка с углом в (ax, ay), тянется к (x, y) и держит соотношение сторон ratio (в пикселях).
    pub fn anchored(&self, ax: f64, ay: f64, x: f64, y: f64, ratio: f64) -> Rect4 {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let mut pw = (0.05 * w).max(((x - ax).abs() * w).max((y - ay).abs() * h * ratio));
        let (sx, sy) = (x >= ax, y >= ay);
        let room_w = if sx { (1.0 - ax) * w } else { ax * w };
        let room_h = if sy { (1.0 - ay) * h } else { ay * h };
        pw = pw.min(room_w).min(room_h * ratio);
        let ph = pw / ratio;
        let x0 = if sx { ax * w } else { ax * w - pw };
        let y0 = if sy { ay * h } else { ay * h - ph };
        [x0 / w, y0 / h, (x0 + pw) / w, (y0 + ph) / h]
    }

    pub fn refit(&mut self) {
        let hs = self.heights(self.main_h());
        for i in 0..self.rects.len() {
            if !self.rects[i].free {
                self.rects[i].rect = self.aspect(self.rects[i].rect, 1080.0 / hs[i] as f64);
            }
        }
    }

    pub fn default_rects(&mut self) {
        self.rects = vec![
            FrameRect { name: "Камера".into(), rect: [0.64, 0.62, 1.0, 1.0], weight: 50.0, free: false },
            FrameRect { name: "Игра".into(), rect: [0.0, 0.0, 1.0, 1.0], weight: 50.0, free: false },
        ];
        self.active = 0;
        self.refit();
    }

    /// Ставит найденную раскладку. Вебка на весь кадр – «С размытым фоном». Вебка рядом с игрой – «Вебка + игра»:
    /// камера 1 к 1, если её доля в клипе получается от 20 до 50%, иначе режется по ширине (слишком тонкая)
    /// или по высоте (слишком узкая) вокруг лица; игра – самая крупная часть кадра нужной формы без вебки.
    pub fn apply_layout(&mut self, l: &crate::camfind::Layout) {
        use crate::camfind::Layout;
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let mh = self.main_h() as f64;
        match l {
            Layout::Full => {
                self.mode = "fit".into();
                self.crop = None;
            }
            Layout::NoCam => {
                // одно окно на весь экран, по центру кадра
                self.mode = "fill".into();
                self.fill_x = 0.5;
            }
            Layout::Unknown => {
                self.mode = "split".into();
                self.default_rects();
            }
            Layout::Split { cam, face } => {
                let [mut x0, mut y0, mut x1, mut y1] = *cam;
                let asp = (x1 - x0) * w / ((y1 - y0) * h).max(1.0);
                let mut share = 1080.0 / asp / mh;
                let (fcx, fcy) = ((face[0] + face[2]) / 2.0, (face[1] + face[3]) / 2.0);
                if share < 0.2 {
                    // вебка слишком тонкая и широкая: режем по ширине вокруг лица
                    share = 0.2;
                    let pw = (y1 - y0) * h * (1080.0 / (share * mh)) / w;
                    let nx0 = (fcx - pw / 2.0).clamp(x0, x1 - pw);
                    (x0, x1) = (nx0, nx0 + pw);
                } else if share > 0.5 {
                    // вебка слишком узкая и высокая: режем по высоте, лицо чуть выше середины
                    share = 0.5;
                    let ph = (x1 - x0) * w / (1080.0 / (share * mh)) / h;
                    let ny0 = (fcy - ph * 0.42).clamp(y0, y1 - ph);
                    (y0, y1) = (ny0, ny0 + ph);
                }
                let cam_r = [x0, y0, x1, y1];
                // игра: прямоугольник формы своего места, как можно крупнее, без вебки и ближе к середине
                let ratio = 1080.0 / (mh * (1.0 - share));
                let (mut gw, mut gh) = (h * ratio / w, 1.0);
                if gw > 1.0 {
                    gw = 1.0;
                    gh = w / ratio / h;
                }
                let overlap = |gx: f64, gy: f64| {
                    let ix = ((gx + gw).min(x1) - gx.max(x0)).max(0.0);
                    let iy = ((gy + gh).min(y1) - gy.max(y0)).max(0.0);
                    ix * iy
                };
                let mut best = (f64::MAX, f64::MAX, 0.0, 0.0);
                for i in 0..=100 {
                    let gx = (1.0 - gw) * i as f64 / 100.0;
                    for j in 0..=20 {
                        let gy = (1.0 - gh) * j as f64 / 20.0;
                        let key = (overlap(gx, gy), (gx + gw / 2.0 - 0.5).abs() + (gy + gh / 2.0 - 0.5).abs());
                        if key.0 < best.0 - 1e-6 || (key.0 <= best.0 + 1e-6 && key.1 < best.1) {
                            best = (key.0, key.1, gx, gy);
                        }
                    }
                }
                let game = [best.2, best.3, best.2 + gw, best.3 + gh];
                self.rects = vec![
                    FrameRect { name: "Камера".into(), rect: cam_r, weight: share * 100.0, free: false },
                    FrameRect { name: "Игра".into(), rect: game, weight: (1.0 - share) * 100.0, free: false },
                ];
                self.active = 0;
                self.mode = "split".into();
                self.refit();
            }
        }
    }

    pub fn rename(&mut self) {
        let n = self.rects.len();
        let cams = n - 1;
        for i in 0..cams {
            self.rects[i].name = if cams == 1 { "Камера".into() } else { format!("Камера {}", i + 1) };
            self.rects[i].weight = if n >= 3 { 100.0 / (n as f64 + 1.0) } else { 50.0 };
        }
        let used: f64 = self.rects[..cams].iter().map(|r| r.weight).sum();
        self.rects[cams].weight = 100.0 - used;
    }

    pub fn add_rect(&mut self) -> bool {
        if self.rects.len() >= 4 {
            return false;
        }
        let n = self.rects.len() - 1;
        let y = 0.2 * (n as f64 - 1.0);
        self.rects.insert(n, FrameRect { name: String::new(), rect: [0.64, y, 1.0, y + 0.36], weight: 25.0, free: false });
        self.rename();
        self.refit();
        self.active = n;
        self.mode = "split".into();
        true
    }

    pub fn remove_rect(&mut self) -> bool {
        if self.rects.len() <= 2 || self.active == self.rects.len() - 1 {
            return false;
        }
        self.rects.remove(self.active);
        self.rename();
        self.refit();
        self.active = 0;
        true
    }

    pub fn fill_rect(&self) -> Rect4 {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let fw = (h * 1080.0 / self.main_h() as f64 / w).min(1.0);
        let x0 = (self.fill_x - fw / 2.0).clamp(0.0, (1.0 - fw).max(0.0));
        [x0, 0.0, x0 + fw, 1.0]
    }

    /// Рамки, которые можно двигать в текущем виде: [(индекс, рамка)], выбранная первой.
    pub fn editable(&self) -> Vec<(usize, Rect4)> {
        match self.mode.as_str() {
            "split" => {
                let area = |r: &Rect4| (r[2] - r[0]) * (r[3] - r[1]);
                let mut rest: Vec<usize> = (0..self.rects.len()).filter(|i| *i != self.active).collect();
                rest.sort_by(|a, b| area(&self.rects[*a].rect).partial_cmp(&area(&self.rects[*b].rect)).unwrap());
                std::iter::once(self.active).chain(rest).map(|i| (i, self.rects[i].rect)).collect()
            }
            "fill" => vec![(0, self.fill_rect())],
            _ => self.crop.map(|c| vec![(0, c)]).unwrap_or_default(),
        }
    }

    pub fn set_rect(&mut self, i: usize, r: Rect4) {
        match self.mode.as_str() {
            "split" => self.rects[i].rect = r,
            "fill" => self.fill_x = (r[0] + r[2]) / 2.0,
            _ => self.crop = Some(r),
        }
    }

    // ---------- футажи на результате ----------

    /// Какой футаж под точкой (x, y) результата w x h: (номер рамки, где он на результате, какая часть ролика в нём).
    pub fn footage_at(&self, w: f32, h: f32, x: f32, y: f32) -> Option<(usize, [f32; 4], Rect4)> {
        let frames: Vec<([f32; 4], [f32; 4])> = self.regions(w, h).into_iter().filter_map(|(d, s)| if let Src::Frame(uv) = s { Some((d, uv)) } else { None }).collect();
        frames.iter().enumerate().find(|(_, (d, _))| x >= d[0] && x <= d[2] && y >= d[1] && y <= d[3]).map(|(i, (d, uv))| (i, *d, [uv[0] as f64, uv[1] as f64, uv[2] as f64, uv[3] as f64]))
    }

    /// Двигает картинку в рамке i вслед за мышью: сдвиг (dx, dy) в пикселях результата, рамка на результате dst.
    pub fn move_footage(&mut self, i: usize, start: Rect4, dst: [f32; 4], dx: f32, dy: f32) {
        let (dw, dh) = ((dst[2] - dst[0]).max(1.0) as f64, (dst[3] - dst[1]).max(1.0) as f64);
        let (uw, uh) = (start[2] - start[0], start[3] - start[1]);
        let x0 = (start[0] - dx as f64 / dw * uw).clamp(0.0, (1.0 - uw).max(0.0));
        let y0 = (start[1] - dy as f64 / dh * uh).clamp(0.0, (1.0 - uh).max(0.0));
        self.set_rect(i, [x0, y0, x0 + uw, y0 + uh]);
    }

    /// Приближает (k < 1) или отдаляет (k > 1) картинку в рамке i колесом мыши. В «Заполнить» и «Как в рамке» размер не меняется.
    pub fn zoom_footage(&mut self, i: usize, k: f64) -> bool {
        let r = match self.mode.as_str() {
            "split" => self.rects.get(i).map(|x| x.rect),
            "fit" => Some(self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0])),
            _ => None,
        };
        let Some(r) = r else { return false };
        let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
        let (w, h) = ((r[2] - r[0]) * k, (r[3] - r[1]) * k);
        if self.mode == "fit" && w >= 0.999 && h >= 0.999 {
            self.crop = None;
            return true;
        }
        let (w, h) = if w > 1.0 || h > 1.0 { let m = w.max(h); (w / m, h / m) } else { (w, h) };
        if w < 0.06 || h < 0.06 {
            return false;
        }
        let x0 = (cx - w / 2.0).clamp(0.0, (1.0 - w).max(0.0));
        let y0 = (cy - h / 2.0).clamp(0.0, (1.0 - h).max(0.0));
        let nr = [x0, y0, x0 + w, y0 + h];
        if self.mode == "split" {
            let ratio = (r[2] - r[0]) * self.size.0 as f64 / ((r[3] - r[1]) * self.size.1 as f64).max(1e-9);
            self.rects[i].rect = self.aspect(nr, ratio);
        } else {
            self.crop = Some(nr);
        }
        true
    }

    // ---------- пресеты ----------

    /// Пресет из того, как сейчас настроен клип: вид, рамки, СДВГ, субтитры, надписи, баннеры, громкость.
    pub fn to_preset(&self, name: &str) -> Preset {
        Preset {
            name: name.trim().to_string(),
            mode: self.mode.clone(),
            rects: self.rects.clone(),
            crop: self.crop,
            fill_x: self.fill_x,
            sdvg: self.sdvg,
            sdvg_top: self.sdvg_top,
            sdvg_h: self.sdvg_h,
            sdvg_pan: self.sdvg_pan,
            stock: self.stock.clone(),
            sub: Some(self.sub.clone()),
            texts: self.texts.clone(),
            banners: self.banners.clone(),
            volume: self.volume,
            look: self.look.clone(),
        }
    }

    /// Ставит пресет на этот клип. Возвращает, чего не нашлось (удалённые баннеры, стоки, шрифты).
    pub fn apply_preset(&mut self, p: &Preset) -> Vec<String> {
        let mut miss = vec![];
        let vertical = self.mode == "frame" && self.size.1 > self.size.0;
        if !(vertical && p.mode != "frame") || p.mode == "fill" {
            self.mode = p.mode.clone();
        }
        if p.rects.len() >= 2 {
            self.rects = p.rects.clone();
            self.active = 0;
        }
        self.crop = p.crop;
        self.fill_x = p.fill_x;
        self.sdvg = p.sdvg;
        self.sdvg_top = p.sdvg_top;
        self.sdvg_h = if p.sdvg_h == 0 { SDVG_H } else { p.sdvg_h };
        self.sdvg_pan = p.sdvg_pan;
        if let Some(st) = &p.stock {
            if Path::new(st).is_file() {
                self.stock = Some(st.clone());
            } else {
                miss.push(format!("фоновое видео {}",Path::new(st).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()));
            }
        }
        // без файла фоновое видео не включается: иначе размер клипа и цепочка для сохранения расходятся
        self.sdvg = p.sdvg && self.stock.is_some();
        let fonts = paint::available();
        if let Some(sub) = &p.sub {
            self.sub = sub.clone();
            if !fonts.contains(&self.sub.font) {
                miss.push(format!("шрифт {}", self.sub.font));
                self.sub.font = fonts.first().cloned().unwrap_or_default();
            }
        }
        self.texts = p.texts.clone();
        self.look = p.look.clone();
        let span0 = self.span();
        for t in &mut self.texts {
            if !fonts.contains(&t.font) {
                miss.push(format!("шрифт {}", t.font));
                t.font = fonts.first().cloned().unwrap_or_default();
            }
            t.at = t.at.min((span0 - 0.5).max(0.0));
        }
        let span = self.span();
        self.banners = p.banners.iter().filter(|b| Path::new(&b.path).is_file()).cloned().map(|mut b| { b.t = b.t.min((span - 0.5).max(0.0)); b.sound = b.video && ff::probe(&b.path).2; b }).collect();
        if self.banners.len() < p.banners.len() {
            miss.push("часть медиа".into());
        }
        self.volume = if p.volume > 0.0 { p.volume } else { 1.0 };
        self.layer = None;
        self.refit();
        miss.dedup();
        miss
    }

    // ---------- СДВГ ----------

    /// Где СДВГ-видео на результате высотой H: (y0, y1).
    pub fn sdvg_box(&self, h: f32) -> (f32, f32) {
        let sh = h * self.sdvg_h as f32 / 1920.0;
        if self.sdvg_top { (0.0, sh) } else { (h - sh, h) }
    }

    /// Какая часть стока видна при заполнении области w x h (доли картинки стока).
    pub fn stock_uv(&self, w: f32, h: f32) -> [f32; 4] {
        let (iw, ih) = (self.stock_size.0.max(1) as f32, self.stock_size.1.max(1) as f32);
        let k = (w / iw).max(h / ih);
        let (vw, vh) = (w / k / iw, h / k / ih);
        let x = (1.0 - vw) * self.sdvg_pan[0] as f32;
        let y = (1.0 - vh) * self.sdvg_pan[1] as f32;
        [x, y, x + vw, y + vh]
    }

    /// Участки результата шириной w и высотой h: (прямоугольник, откуда картинка).
    pub fn regions(&self, w: f32, h: f32) -> Vec<([f32; 4], Src)> {
        let mut out = vec![];
        let (mut top, mut mh) = (0.0, h);
        if self.has_sdvg() {
            let (y0, y1) = self.sdvg_box(h);
            mh = h - (y1 - y0);
            top = if self.sdvg_top { y1 } else { 0.0 };
            let src = if self.stock.is_some() { Src::Stock(self.stock_uv(w, y1 - y0)) } else { Src::Black };
            out.push(([0.0, y0, w, y1], src));
        }
        let f = |r: Rect4| [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32];
        match self.mode.as_str() {
            "fill" => out.push(([0.0, top, w, top + mh], Src::Frame(f(self.fill_rect())))),
            "split" => {
                let hs = self.heights(1920);
                let total: u32 = hs.iter().sum();
                let mut y = top;
                let last = self.rects.len() - 1;
                for (idx, (r, hh)) in self.rects.iter().zip(hs).enumerate() {
                    let part = mh * hh as f32 / total as f32;
                    if r.free {
                        // область целиком, по краям её же размытое зеркало
                        let pw = (r.rect[2] - r.rect[0]) as f32 * self.size.0 as f32;
                        let ph = (r.rect[3] - r.rect[1]) as f32 * self.size.1 as f32;
                        let k = (w / pw.max(1.0)).min(part / ph.max(1.0));
                        let (fw, fh) = (pw * k, ph * k);
                        out.push(([0.0, y, w, y + part], Src::Mirror(f(r.rect))));
                        // область прижата к соседней части (камера сверху – вниз, к игре; нижняя – вверх),
                        // размытое заполнение остаётся только с дальней стороны
                        let y0 = if idx < last { y + part - fh } else { y };
                        let x0 = (w - fw) / 2.0;
                        out.push(([x0, y0, x0 + fw, y0 + fh], Src::Frame(f(r.rect))));
                    } else {
                        out.push(([0.0, y, w, y + part], Src::Frame(f(r.rect))));
                    }
                    y += part;
                }
            }
            _ => {
                let c = self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
                let pw = (c[2] - c[0]) as f32 * self.size.0 as f32;
                let ph = (c[3] - c[1]) as f32 * self.size.1 as f32;
                let k = (w / pw).min(mh / ph);
                let (fw, fh) = (pw * k, ph * k);
                out.push(([0.0, top, w, top + mh], if self.mode == "fit" { Src::Blur } else { Src::Black }));
                let (x0, y0) = ((w - fw) / 2.0, top + (mh - fh) / 2.0);
                out.push(([x0, y0, x0 + fw, y0 + fh], Src::Frame(f(c))));
            }
        }
        out
    }

    // ---------- надписи ----------

    /// Картинка надписи в масштабе клипа шириной ow и её размер.
    pub fn text_image(&self, t: &Text, ow: u32) -> Option<RgbaImage> {
        self.text_image_n(t, ow, -1)
    }

    /// То же, но видны только первые chars букв (-1 — все); размер картинки как у всей надписи.
    pub fn text_image_n(&self, t: &Text, ow: u32, chars: i32) -> Option<RgbaImage> {
        let f = paint::font(&t.font)?;
        let size = (t.size * ow as f32 / 1080.0).max(6.0);
        let tw = paint::width(&f, size, &t.text);
        let (asc, desc) = paint::vmetrics(&f, size);
        let pad = (size / 10.0).ceil() + 4.0;
        let mut im = RgbaImage::new((tw + pad * 2.0).ceil() as u32 + 2, (asc - desc + pad * 2.0).ceil() as u32 + 2);
        let fill = paint::color(&t.color);
        let stroke = if fill == [0, 0, 0] { [255, 255, 255] } else { [0, 0, 0] };
        let shown: String = if chars >= 0 { t.text.chars().take(chars as usize).collect() } else { t.text.clone() };
        paint::draw(&mut im, &f, size, &shown, pad, pad + asc, &TextStyle { fill, stroke: Some((stroke, (size / 14.0).max(1.0) as usize)), alpha: 1.0 });
        Some(im)
    }

    /// Все надписи на прозрачном кадре ow x oh в момент out секунд итогового клипа.
    fn text_layer(&self, ow: u32, oh: u32, states: &[Option<TextSt>]) -> RgbaImage {
        let mut layer = RgbaImage::new(ow, oh);
        for (t, st) in self.texts.iter().zip(states) {
            let Some(st) = st else { continue };
            let Some(mut im) = self.text_image_n(t, ow, st.chars) else { continue };
            if (st.scale - 1.0).abs() > 0.005 {
                let (w, h) = ((im.width() as f32 * st.scale).round().max(1.0) as u32, (im.height() as f32 * st.scale).round().max(1.0) as u32);
                im = image::imageops::resize(&im, w, h, image::imageops::FilterType::Triangle);
            }
            if st.alpha < 0.995 {
                for px in im.pixels_mut() {
                    px[3] = (px[3] as f32 * st.alpha.max(0.0)).round() as u8;
                }
            }
            let cx = (t.x + st.dx as f64) * ow as f64;
            let cy = (t.y + st.dy as f64) * oh as f64;
            image::imageops::overlay(&mut layer, &im, (cx - im.width() as f64 / 2.0) as i64, (cy - im.height() as f64 / 2.0) as i64);
        }
        layer
    }

    /// Надписи для ffmpeg: кадры состояний и список «какой кадр сколько идёт». late переводит секунду отрезка во время клипа с остановками.
    fn text_frames(&self, work: &Path, ow: u32, oh: u32, total: f64, late: &dyn Fn(f64) -> f64) -> Option<PathBuf> {
        let frames = (total * 30.0).round().max(1.0) as i64;
        let starts: Vec<f64> = self.texts.iter().map(|t| late(t.at.clamp(0.0, self.span().max(0.0)))).collect();
        let mut files: HashMap<Vec<Option<(i32, i32, i32, i32, i32)>>, String> = HashMap::new();
        let mut seq: Vec<(String, i64)> = vec![];
        for f in 0..frames {
            let tt = f as f64 / 30.0;
            let states: Vec<Option<TextSt>> = self.texts.iter().zip(&starts).map(|(t, s0)| t.state(tt - s0)).collect();
            let key: Vec<Option<(i32, i32, i32, i32, i32)>> = states.iter().map(|s| s.map(|x| x.key())).collect();
            let path = match files.get(&key) {
                Some(p) => p.clone(),
                None => {
                    let path = work.join(format!("txt{}.png", files.len()));
                    self.text_layer(ow, oh, &states).save(&path).ok()?;
                    let p = path.file_name()?.to_string_lossy().to_string();
                    files.insert(key, p.clone());
                    p
                }
            };
            match seq.last_mut() {
                Some(l) if l.0 == path => l.1 += 1,
                _ => seq.push((path, 1)),
            }
        }
        let list = work.join("texts.txt");
        let mut text = String::from("ffconcat version 1.0
");
        for (p, n) in &seq {
            text += &format!("file '{p}'
duration {:.5}
", *n as f64 / 30.0);
        }
        text += &format!("file '{}'
", seq.last()?.0);
        std::fs::write(&list, text).ok()?;
        Some(list)
    }

    // ---------- субтитры ----------

    pub fn sub_text(&self, p: &Phrase) -> String {
        if self.sub.upper { p.text.to_uppercase() } else { p.text.clone() }
    }

    pub fn sub_at(&self, pos: f64) -> Option<&Phrase> {
        self.subs.iter().find(|x| x.t0 <= pos && pos < x.t1)
    }

    pub fn sub_strip_h(&self, w: u32) -> u32 {
        ((self.sub.size * w as f32 / 1080.0 * 2.8) as u32 / 2 * 2 + 8).max(16)
    }

    /// Размер шрифта: как в настройке, но длинная фраза сжимается до ширины кадра.
    pub fn sub_px(&self, text: &str, w: u32) -> f32 {
        let Some(f) = paint::font(&self.sub.font) else { return 20.0 };
        let mut size = (self.sub.size * w as f32 / 1080.0).max(8.0);
        for _ in 0..12 {
            if paint::width(&f, size, text) <= w as f32 * 0.92 {
                break;
            }
            size *= 0.92;
        }
        size.max(6.0)
    }

    /// Какое слово фразы звучит через u секунд после начала: время делится по длине слов.
    pub fn sub_word(&self, p: &Phrase, u: f64) -> i32 {
        let text = self.sub_text(p);
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return -1;
        }
        let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
        let dur = (p.t1 - p.t0).max(0.05);
        let mut acc = 0.0;
        for (i, w) in words.iter().enumerate() {
            acc += (w.chars().count() + 1) as f64 / total as f64 * dur;
            if u < acc {
                return i as i32;
            }
        }
        words.len() as i32 - 1
    }

    /// Состояние анимации фразы через u секунд после начала. None — в покое.
    pub fn sub_state(&self, p: &Phrase, u: Option<f64>) -> SubSt {
        let anim = self.sub.anim.as_str();
        let word = if sub_words_anim(anim) { self.sub_word(p, u.unwrap_or(0.0).max(0.0)) } else { -1 };
        let rest = SubSt { scale: 1.0, alpha: 1.0, drop: 0.0, word, dx: 0.0, chars: -1 };
        let Some(u) = u else { return rest };
        if anim == "Печатается" {
            let n = self.sub_text(p).chars().count();
            let dur = (p.t1 - p.t0).max(0.2);
            let per = (dur * 0.6 / n.max(1) as f64).min(0.045);
            let c = ((u / per) as usize).min(n);
            return SubSt { chars: if c >= n { -1 } else { c as i32 }, ..rest };
        }
        let r2 = |v: f32| (v * 100.0).round() / 100.0;
        let tt = u as f32;
        match anim {
            // идут всю фразу; значения округлены, поэтому кадров в сохранении немного
            "Пульсирует" => return SubSt { scale: r2(1.0 + 0.06 * (tt * std::f32::consts::TAU * 1.6).sin()), ..rest },
            "Дрожит" => return SubSt { dx: r2(0.006 * (tt * 47.0).sin()), drop: r2(0.04 * (tt * 39.0).cos()), ..rest },
            _ => {}
        }
        if anim == "Без анимации" || sub_words_anim(anim) || u >= SUB_IN * if anim == "Прыгает" { 2.5 } else { 1.0 } {
            return rest;
        }
        let k = (u / SUB_IN).clamp(0.0, 1.0) as f32;
        let e = 1.0 - (1.0 - k).powi(3);
        match anim {
            "Падает сверху" => SubSt { alpha: r2((k * 2.0).min(1.0)), drop: r2(-0.6 * (1.0 - e)), ..rest },
            "Прыгает" => {
                let kb = (u / (SUB_IN * 2.5)).clamp(0.0, 1.0) as f32;
                SubSt { alpha: r2((kb * 5.0).min(1.0)), drop: r2(-0.45 * (1.0 - kb) * (kb * std::f32::consts::PI * 3.0).sin().abs()), ..rest }
            }
            "Выскакивает" => SubSt { scale: r2(0.6 + 0.4 * e + 0.1 * (std::f32::consts::PI * k).sin()), alpha: r2((k * 3.0).min(1.0)), ..rest },
            "Проявляется" => SubSt { alpha: r2(k), ..rest },
            "Выезжает сбоку" => SubSt { alpha: r2((k * 2.0).min(1.0)), dx: r2(-0.6 * (1.0 - e)), ..rest },
            _ => SubSt { alpha: r2((k * 2.0).min(1.0)), drop: r2(0.35 * (1.0 - e)), ..rest },
        }
    }

    /// Полоса шириной w с фразой в заданном состоянии, прозрачный фон. Одна и та же для окна и для клипа.
    pub fn sub_image(&self, p: &Phrase, w: u32, st: SubSt) -> RgbaImage {
        let SubSt { scale, alpha, drop, word, dx, chars } = st;
        let sh = self.sub_strip_h(w);
        let mut im = RgbaImage::new(w, sh);
        let text = self.sub_text(p);
        let Some(f) = paint::font(&self.sub.font) else { return im };
        if text.trim().is_empty() {
            return im;
        }
        let base = self.sub_px(&text, w);
        let size = (base * scale).max(6.0);
        let fill = paint::color(&self.sub.color);
        let dark = if fill == [0, 0, 0] { [255, 255, 255] } else { [0, 0, 0] };
        let stroke = (size / 11.0).max(1.0) as usize;
        let total = paint::width(&f, size, &text);
        let (asc, desc) = paint::vmetrics(&f, size);
        let left = w as f32 / 2.0 - total / 2.0 + dx * w as f32;
        let cap = asc * 0.72;
        let basey = sh as f32 / 2.0 + cap / 2.0 + drop * base;
        if self.sub.plate {
            let pad = base * 0.32;
            paint::fill_rounded(&mut im, left - pad, basey - cap - pad * 0.9, left + total + pad, basey + (-desc).min(base * 0.25) + pad * 0.6, base * 0.28, Rgba([0, 0, 0, (150.0 * alpha) as u8]));
        }
        // «Печатается»: место под фразу то же, видны только первые буквы
        let shown: String = if chars >= 0 { text.chars().take(chars as usize).collect() } else { text.clone() };
        if !self.sub.plate {
            let off = (size / 14.0).max(1.0);
            paint::draw(&mut im, &f, size, &shown, left + off, basey + off * 2.0, &TextStyle { fill: [0, 0, 0], stroke: Some(([0, 0, 0], stroke)), alpha: 0.47 * alpha });
        }
        let st = TextStyle { fill, stroke: Some((dark, stroke)), alpha };
        paint::draw(&mut im, &f, size, &shown, left, basey, &st);
        if word >= 0 {
            let parts: Vec<&str> = text.split(' ').collect();
            let idx: Vec<usize> = parts.iter().enumerate().filter(|(_, w)| !w.is_empty()).map(|(i, _)| i).collect();
            let hi = TextStyle { fill: paint::color(&self.sub.hi), stroke: Some((dark, stroke)), alpha };
            let at = |i: usize| left + paint::width(&f, size, &(parts[..i].join(" ") + if i > 0 { " " } else { "" }));
            match self.sub.anim.as_str() {
                // караоке: все уже сказанные слова в цвете подсветки
                "Караоке" => {
                    for &i in idx.iter().take(word as usize + 1) {
                        paint::draw(&mut im, &f, size, parts[i], at(i), basey, &hi);
                    }
                }
                // текущее слово крупнее и в цвете подсветки, по центру своего места
                "Слово крупнее" => {
                    if let Some(&i) = idx.get(word as usize) {
                        let big = size * 1.22;
                        let (w0, w1) = (paint::width(&f, size, parts[i]), paint::width(&f, big, parts[i]));
                        let st_big = TextStyle { fill: paint::color(&self.sub.hi), stroke: Some((dark, (big / 11.0).max(1.0) as usize)), alpha };
                        paint::draw(&mut im, &f, big, parts[i], at(i) - (w1 - w0) / 2.0, basey + cap * 0.11, &st_big);
                    }
                }
                _ => {
                    if let Some(&i) = idx.get(word as usize) {
                        paint::draw(&mut im, &f, size, parts[i], at(i), basey, &hi);
                    }
                }
            }
        }
        im
    }

    // ---------- вырезанные и заглушённые участки ----------

    /// Участки одного вида внутри отрезка, по порядку, пересекающиеся склеены.
    fn merged(&self, cut: bool) -> Vec<(f64, f64)> {
        let span = self.span();
        let mut v: Vec<(f64, f64)> = self.ranges.iter().filter(|r| r.cut == cut).map(|r| (r.t0.clamp(0.0, span), r.t1.clamp(0.0, span))).filter(|r| r.1 - r.0 > 0.04).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut out: Vec<(f64, f64)> = vec![];
        for (a, b) in v {
            match out.last_mut() {
                Some(l) if a <= l.1 + 0.01 => l.1 = l.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }

    pub fn cuts(&self) -> Vec<(f64, f64)> {
        self.merged(true)
    }

    pub fn mutes(&self) -> Vec<(f64, f64)> {
        self.merged(false)
    }

    pub fn cut_total(&self) -> f64 {
        self.cuts().iter().map(|c| c.1 - c.0).sum()
    }

    /// Секунда отрезка → секунда клипа после вырезки: всё, что вырезано раньше, вычитается.
    /// Место внутри вырезанного участка попадает на его стык.
    pub fn cm(&self, t: f64) -> f64 {
        t - self.cuts().iter().map(|(a, b)| (t.min(*b) - a).max(0.0)).sum::<f64>()
    }

    /// Вырезан ли этот момент отрезка; если да — где участок кончается.
    pub fn cut_at(&self, t: f64) -> Option<f64> {
        self.cuts().into_iter().find(|(a, b)| t >= *a && t < *b - 0.02).map(|c| c.1)
    }

    /// Попало ли начало медиа внутрь вырезанного куска. Ровно на его начале — нет: в готовом клипе это стык,
    /// и медиа, поставленное туда кнопкой «Здесь», должно остаться.
    pub fn cut_inside(&self, t: f64) -> bool {
        self.cuts().iter().any(|(a, b)| t > *a + 0.02 && t < *b - 0.02)
    }

    pub fn muted_at(&self, t: f64) -> bool {
        self.mutes().iter().any(|(a, b)| t >= *a && t < *b)
    }

    /// Сколько длится готовый клип: отрезок без вырезанного плюс остановки под медиа.
    pub fn out_dur(&self) -> f64 {
        self.span() - self.cut_total() + self.stop_total()
    }

    // ---------- баннеры и остановки ----------

    /// Остановки клипа под баннеры: [(секунда отрезка, сколько стоим)], совпавшие склеены.
    pub fn pauses(&self) -> Vec<(f64, f64)> {
        let span = self.span();
        let mut v: Vec<(f64, f64)> = self.banners.iter().filter(|b| b.pause && b.t < span && !self.cut_inside(b.t)).map(|b| (b.t, b.d)).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut out: Vec<(f64, f64)> = vec![];
        for (t, d) in v {
            match out.last_mut() {
                Some(l) if (l.0 - t).abs() < 0.05 => l.1 += d,
                _ => out.push((t, d)),
            }
        }
        out
    }

    fn frames(d: f64) -> f64 {
        (d * 30.0).round().max(1.0) / 30.0
    }

    pub fn stop_total(&self) -> f64 {
        self.pauses().iter().map(|p| Self::frames(p.1)).sum()
    }

    /// На сколько секунд баннер k уезжает позже из-за остановок перед ним.
    pub fn shift(&self, k: usize) -> f64 {
        let me = (self.banners[k].t, k);
        let span = self.span();
        self.banners.iter().enumerate().filter(|(j, b)| *j != k && b.pause && b.t < span && !self.cut_inside(b.t) && (b.t, *j) < me).map(|(_, b)| b.d).sum()
    }

    // ---------- сборка для ffmpeg ----------

    /// Где сглаживать кожу: рамка «Камера» (или первая) в виде «Вебка + игра», иначе видимая часть кадра.
    pub fn skin_rect(&self) -> Rect4 {
        match self.mode.as_str() {
            "split" => self.rects.iter().find(|r| r.name.to_lowercase().contains("камер")).or(self.rects.first()).map(|r| r.rect).unwrap_or([0.0, 0.0, 1.0, 1.0]),
            "fill" => self.fill_rect(),
            _ => self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]),
        }
    }

    fn px(&self, r: Rect4) -> String {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let cw = (((r[2] - r[0]) * w) as u32 / 2 * 2).max(2);
        let ch = (((r[3] - r[1]) * h) as u32 / 2 * 2).max(2);
        format!("crop={cw}:{ch}:{}:{}", (r[0] * w) as u32, (r[1] * h) as u32)
    }

    /// Цепочка фильтров ffmpeg и дополнительные входы (после клипа) в том же порядке.
    pub fn graph(&self, work: &Path, banner_imgs: &[Option<String>]) -> (String, Vec<String>, String) {
        let mh = self.main_h();
        let mut inputs: Vec<String> = vec![];
        let mut chain = match self.mode.as_str() {
            "fill" => format!("[0:v]{},{}scale=1080:{mh}:flags=lanczos,setsar=1[m]", self.px(self.fill_rect()), self.look.skin_filter().map(|f| f + ",").unwrap_or_default()),
            "split" => {
                let n = self.rects.len();
                let cam = self.rects.iter().position(|r| r.name.to_lowercase().contains("камер")).unwrap_or(0);
                let skin = |k: usize| if k == cam { self.look.skin_filter().map(|f| f + ",").unwrap_or_default() } else { String::new() };
                let mut parts = vec![format!("[0:v]split={n}{}", (0..n).map(|k| format!("[i{k}]")).collect::<String>())];
                let last = self.rects.len() - 1;
                for (k, (r, h)) in self.rects.iter().zip(self.heights(mh)).enumerate() {
                    if r.free {
                        // прижата к соседней части: камера сверху – вниз, нижняя – вверх
                        let oy = if k < last { "H-h" } else { "0" };
                        // область целиком по центру, фон — она же: увеличена до краёв, отзеркалена и сильно размыта
                        // boxblur не берёт радиус больше половины меньшей стороны, поэтому фон не ниже 32 точек
                        let q = even(h as f64 / 4.0).max(32);
                        parts.push(format!(
                            "[i{k}]{},{}split[fa{k}][fb{k}];[fa{k}]scale=270:{q}:force_original_aspect_ratio=increase,crop=270:{q},hflip,boxblur=8:2,scale=1080:{h}:flags=bilinear,eq=brightness=-0.08[bg{k}];[fb{k}]scale=1080:{h}:force_original_aspect_ratio=decrease:flags=lanczos[fg{k}];[bg{k}][fg{k}]overlay=(W-w)/2:{oy},setsar=1[p{k}]",
                            self.px(r.rect),
                            skin(k)
                        ));
                    } else {
                        parts.push(format!("[i{k}]{},{}scale=1080:{h}:flags=lanczos,setsar=1[p{k}]", self.px(r.rect), skin(k)));
                    }
                }
                parts.push(format!("{}vstack=inputs={n}[m]", (0..n).map(|k| format!("[p{k}]")).collect::<String>()));
                parts.join(";")
            }
            "fit" => {
                let pre = self.crop.map(|c| format!("{},", self.px(c))).unwrap_or_default();
                format!(
                    "[0:v]{pre}{sk}split[a][b];[a]scale=270:{q}:force_original_aspect_ratio=increase,crop=270:{q},boxblur=6:2,scale=1080:{mh}:flags=bilinear,eq=brightness=-0.08[bg];[b]scale=1080:{mh}:force_original_aspect_ratio=decrease:flags=lanczos[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,setsar=1[m]",
                    q = mh / 4,
                    sk = self.look.skin_filter().map(|f| f + ",").unwrap_or_default()
                )
            }
            _ => {
                let pre = self.crop.map(|c| format!("{},", self.px(c))).unwrap_or_default();
                format!("[0:v]{pre}{}scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1[m]", self.look.skin_filter().map(|f| f + ",").unwrap_or_default())
            }
        };
        // вырезка: кадры и звук вырезанных участков выбрасываются в самом начале, дальше вся цепочка
        // живёт во времени уже урезанного клипа, а секунды отрезка переводятся в него через cm
        let cuts = self.cuts();
        // полуоткрытый интервал с запасом на округление: between берёт обе границы, и на каждой вырезке
        // пропадал лишний кадр — картинка уезжала вперёд звука
        let between = |v: &[(f64, f64)]| v.iter().map(|(a, b)| format!("gte(t,{a:.3}-0.001)*lt(t,{b:.3}-0.001)")).collect::<Vec<_>>().join("+");
        if !cuts.is_empty() {
            chain = format!("[0:v]fps=30,select='not({})',setpts=N/(30*TB)[cv];{}", between(&cuts), chain.replace("[0:v]", "[cv]"));
        }
        if let Some(cf) = self.look.color_filter() {
            chain = format!("[0:v]{cf}[cc];{}", chain.replace("[0:v]", "[cc]"));
        }
        let mutes = self.mutes();
        let mut abase = "[0:a]".to_string();
        if self.has_audio && (!cuts.is_empty() || !mutes.is_empty()) {
            // сначала глушим (время ещё исходное), потом вырезаем
            let mute = if mutes.is_empty() { "anull".to_string() } else { format!("volume=0:enable='{}'", between(&mutes)) };
            // оставшиеся куски звука режутся точно по отсчётам и склеиваются: aselect выбрасывал звук целыми
            // кадрами по ~23 мс, и на каждой вырезке звук расходился с картинкой
            let mut keep: Vec<(f64, f64)> = vec![];
            let mut from = 0.0;
            for (a, b) in &cuts {
                if *a - from > 0.001 {
                    keep.push((from, *a));
                }
                from = *b;
            }
            if self.span() - from > 0.001 {
                keep.push((from, self.span()));
            }
            if cuts.is_empty() || keep.is_empty() {
                chain += &format!(";[0:a]{mute}[ab]");
            } else if keep.len() == 1 {
                chain += &format!(";[0:a]{mute},atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[ab]", keep[0].0, keep[0].1);
            } else {
                let n = keep.len();
                chain += &format!(";[0:a]{mute},asplit={n}{}", (0..n).map(|i| format!("[ck{i}]")).collect::<String>());
                for (i, (a, b)) in keep.iter().enumerate() {
                    chain += &format!(";[ck{i}]atrim=start={a:.3}:end={b:.3},asetpts=PTS-STARTPTS[cp{i}]");
                }
                chain += &format!(";{}concat=n={n}:v=0:a=1[ab]", (0..n).map(|i| format!("[cp{i}]")).collect::<String>());
            }
            abase = "[ab]".into();
        }
        let mut cur = "m".to_string();
        if let (true, Some(stock)) = (self.has_sdvg(), &self.stock) {
            let sh = self.sdvg_h;
            let [px, py] = self.sdvg_pan;
            let order = if self.sdvg_top { "[s][m]" } else { "[m][s]" };
            chain += &format!(";[1:v]scale=1080:{sh}:force_original_aspect_ratio=increase,crop=1080:{sh}:(iw-1080)*{px:.3}:(ih-{sh})*{py:.3},setsar=1,fps=30[s];{order}vstack=inputs=2[ms]");
            inputs.extend(["-stream_loop".into(), "-1".into(), "-i".into(), stock.clone()]);
            cur = "ms".into();
        }
        let (ow, oh) = self.out_size();
        let span = self.span();
        let span_out = span - self.cut_total();
        let pauses: Vec<(f64, f64)> = self.pauses().into_iter().map(|(t, d)| (self.cm(t), d)).collect();
        let mut amap = if abase == "[0:a]" { "0:a?".to_string() } else { abase.clone() };
        if !pauses.is_empty() {
            // клип замирает на кадре, где начинается баннер: кадр повторяется, пока идёт баннер
            let (mut loops, mut acc) = (vec![], 0.0);
            for (t, d) in &pauses {
                let n = (d * 30.0).round().max(1.0) as u64;
                loops.push(format!("loop=loop={n}:size=1:start={}", ((t + acc) * 30.0).round().max(0.0) as u64));
                acc += n as f64 / 30.0;
            }
            chain += &format!(";[{cur}]fps=30,{},setpts=N/(30*TB)[fz]", loops.join(","));
            cur = "fz".into();
            if self.has_audio {
                let n = pauses.len();
                chain += &format!(";{abase}asplit={}{}", n + 1, (0..=n).map(|i| format!("[q{i}]")).collect::<String>());
                let mut prev = 0.0;
                for (i, (t, d)) in pauses.iter().enumerate() {
                    let end = (prev + 0.05f64).max(*t);
                    chain += &format!(";[q{i}]atrim=start={prev:.3}:end={end:.3},asetpts=PTS-STARTPTS,apad=pad_dur={:.3}[r{i}]", Self::frames(*d));
                    prev = end;
                }
                chain += &format!(";[q{n}]atrim=start={prev:.3},asetpts=PTS-STARTPTS[r{n}]");
                chain += &format!(";{}concat=n={}:v=0:a=1[aout]", (0..=n).map(|i| format!("[r{i}]")).collect::<String>(), n + 1);
                amap = "[aout]".into();
            }
        }
        // пока клип стоит ради баннера с размытием, кадр под баннером размыт
        let blurs: Vec<String> = self
            .banners
            .iter()
            .enumerate()
            .filter(|(_, b)| b.pause && b.blur && b.t < span && !self.cut_inside(b.t))
            .map(|(k, b)| {
                let t0 = self.cm(b.t) + self.shift(k);
                format!("between(t,{:.2},{:.2})", t0, t0 + b.d)
            })
            .collect();
        if !blurs.is_empty() {
            chain += &format!(";[{cur}]boxblur=luma_radius='min(26,min(w,h)/2)':luma_power=2:chroma_radius='min(13,min(cw,ch)/2)':chroma_power=2:enable='{}'[bl]", blurs.join("+"));
            cur = "bl".into();
        }
        // громкость клипа: тот же множитель, что слышен при просмотре
        if self.has_audio && (self.volume - 1.0).abs() > 0.01 {
            let src = if amap == "0:a?" { "[0:a]".to_string() } else { amap.clone() };
            chain += &format!(";{src}volume={:.2}[avol]", self.volume.clamp(0.0, 3.0));
            amap = "[avol]".into();
        }
        let mut bsound: Vec<String> = vec![];
        for (k, bn) in self.banners.iter().enumerate() {
            let Some(Some(img)) = banner_imgs.get(k) else { continue };
            // медиа, которое начинается внутри вырезанного куска, вырезано вместе с ним
            if bn.t >= span || self.cut_inside(bn.t) {
                continue;
            }
            let bw = even(bn.w * ow as f64);
            let bh = even(bw as f64 / bn.aspect.max(0.01));
            let x = (bn.x * ow as f64 - bw as f64 / 2.0) as i64;
            let y = (bn.y * oh as f64 - bh as f64 / 2.0) as i64;
            let t0 = self.cm(bn.t) + self.shift(k);
            let t1 = t0 + bn.d;
            let idx = 1 + inputs.iter().filter(|a| *a == "-i").count();
            let anim = bn.anim.as_str();
            // «Выскакивает» у картинки — заранее посчитанные кадры: масштаб по времени ffmpeg в scale не берёт
            let pop = anim == "Выскакивает" && !bn.video;
            let same_out = bn.out != "Растворяется" && bn.out != "Без анимации";
            let pop_list = if pop { Self::pop_frames(work, k, img, bw as u32, bh as u32, bn.d, same_out) } else { None };
            if bn.video {
                if bn.path.to_lowercase().ends_with(".webm") {
                    inputs.extend(["-c:v".into(), "libvpx-vp9".into()]);
                }
                inputs.extend(["-i".into(), bn.path.clone()]);
            } else if let Some(list) = &pop_list {
                inputs.extend(["-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), list.to_string_lossy().into()]);
            } else {
                inputs.extend(["-loop".into(), "1".into(), "-framerate".into(), "30".into(), "-t".into(), format!("{:.2}", bn.d), "-i".into(), img.clone()]);
            }
            // звук видео-баннера идёт со своей секунды и со своей громкостью
            // файл баннера могли заменить другим с тем же именем, поэтому звук проверяется ещё раз перед сборкой
            if bn.video && bn.sound && bn.vol > 0.01 && ff::probe(&bn.path).2 {
                chain += &format!(";[{idx}:a]atrim=0:{:.2},asetpts=PTS-STARTPTS,adelay={}:all=1,volume={:.2}[ba{k}]", bn.d, (t0 * 1000.0).round() as u64, bn.vol.clamp(0.0, 2.0));
                bsound.push(format!("[ba{k}]"));
            }
            // баннер начинается на своей секунде, появляется за SLIDE секунд выбранной анимацией,
            // а в конце уходит: так же, как появился, растворяясь или сразу
            let lin_in = format!("min(1,max(0,(t-{t0:.2})/{SLIDE}))");
            let lin = if same_out { format!("min({lin_in},min(1,max(0,({t1:.2}-t)/{SLIDE})))") } else { lin_in };
            let out = format!("(1-pow(1-{lin},3))");
            let (xe, ye) = match anim {
                "Выезжает сверху" => (format!("{x}"), format!("{y}-({y}+{bh})*(1-{out})")),
                "Выезжает сбоку" => (format!("{x}+({ow}-{x})*(1-{out})"), format!("{y}")),
                "Проявляется" | "Выскакивает" | "Без анимации" => (format!("{x}"), format!("{y}")),
                _ => (format!("{x}"), format!("{y}+({oh}-{y})*(1-{out})")),
            };
            let fades_in = anim == "Проявляется" || (anim == "Выскакивает" && pop_list.is_none());
            let mut fade = if fades_in { format!(",fade=t=in:st={t0:.2}:d={SLIDE}:alpha=1") } else { String::new() };
            if bn.out == "Растворяется" || (same_out && fades_in) {
                fade += &format!(",fade=t=out:st={:.2}:d={SLIDE}:alpha=1", (t1 - SLIDE).max(t0));
            }
            let fps = if pop_list.is_some() { "fps=30," } else { "" };
            chain += &format!(
                ";[{idx}:v]{fps}scale={bw}:{bh},format=rgba,setpts=PTS-STARTPTS+{t0:.2}/TB{fade}[bn{k}];[{cur}][bn{k}]overlay=x='{xe}':y='{ye}':eof_action=pass:eval=frame:enable='between(t,{t0:.2},{t1:.2})'[l{k}]"
            );
            cur = format!("l{k}");
        }
        // звук баннеров подмешивается к звуку клипа, громкость клипа не меняется
        if !bsound.is_empty() {
            if self.has_audio {
                let src = if amap == "0:a?" { "[0:a]".to_string() } else { amap.clone() };
                chain += &format!(";{src}{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0,alimiter=limit=0.97[amx]", bsound.concat(), bsound.len() + 1);
            } else if bsound.len() == 1 {
                chain += &format!(";{}anull[amx]", bsound[0]);
            } else {
                chain += &format!(";{}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0[amx]", bsound.concat(), bsound.len());
            }
            amap = "[amx]".into();
        }
        let count_inputs = |v: &Vec<String>| v.iter().filter(|a| *a == "-i").count();
        // надписи: кадры с анимацией одной дорожкой (без анимации это одна картинка на весь клип)
        let stops_all: Vec<(f64, f64)> = pauses.iter().map(|(t, d)| (*t, Self::frames(*d))).collect();
        // секунда отрезка → секунда готового клипа: минус вырезанное раньше, плюс остановки раньше
        let late_all = |rel: f64| {
            let r = self.cm(rel);
            r + stops_all.iter().filter(|(t, _)| *t < r).map(|x| x.1).sum::<f64>()
        };
        if !self.texts.is_empty() {
            let total = span_out + stops_all.iter().map(|x| x.1).sum::<f64>();
            if let Some(list) = self.text_frames(work, ow, oh, total, &late_all) {
                let idx = 1 + count_inputs(&inputs);
                inputs.extend(["-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), list.to_string_lossy().into()]);
                chain += &format!(";[{idx}:v]fps=30,format=rgba[tx];[{cur}][tx]overlay=0:0:eof_action=pass:format=auto[tv]");
                cur = "tv".into();
            }
        }
        // субтитры: готовые картинки одной дорожкой
        if !self.subs.is_empty() && !paint::available().is_empty() {
            let stops: Vec<(f64, f64)> = pauses.iter().map(|(t, d)| (*t, Self::frames(*d))).collect();
            let late = |rel: f64| {
                let r = self.cm(rel);
                r + stops.iter().filter(|(t, _)| *t < r).map(|x| x.1).sum::<f64>()
            };
            if let Some(list) = self.sub_frames(work, ow, span_out + stops.iter().map(|x| x.1).sum::<f64>(), &late) {
                let sh = self.sub_strip_h(ow) as i64;
                let sy = ((self.sub.y * oh as f64) as i64 - sh / 2).clamp(0, (oh as i64 - sh).max(0));
                let idx = 1 + count_inputs(&inputs);
                inputs.extend(["-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), list.to_string_lossy().into()]);
                chain += &format!(";[{idx}:v]fps=30,format=rgba[sbt];[{cur}][sbt]overlay=0:{sy}:eof_action=pass:format=auto[sv]");
                cur = "sv".into();
            }
        }
        // своё аудио: идёт по кругу до конца клипа, начинается со своей секунды, подмешивается к звуку клипа
        // файл могли подменить другим без звука: проверяем ещё раз, иначе ffmpeg упадёт с непонятной ошибкой
        if let Some(m) = self.music.as_ref().filter(|m| m.vol > 0.005 && Path::new(&m.path).is_file() && ff::probe(&m.path).2) {
            let total = span_out + stops_all.iter().map(|x| x.1).sum::<f64>();
            let at = late_all(m.at.clamp(0.0, span));
            if at < total - 0.1 {
                let idx = 1 + count_inputs(&inputs);
                if m.repeat {
                    inputs.extend(["-stream_loop".into(), "-1".into()]);
                }
                inputs.extend(["-i".into(), m.path.clone()]);
                chain += &format!(
                    ";[{idx}:a]atrim=start={:.2},asetpts=PTS-STARTPTS,volume={:.2},adelay={}:all=1,atrim=0:{total:.2}[mus]",
                    m.from.max(0.0),
                    m.vol.clamp(0.0, 3.0),
                    (at * 1000.0).round() as u64
                );
                if amap != "0:a?" {
                    // звук уже собран раньше (клип, остановки, звук медиа): подмешиваем к нему, иначе та ветка повисала
                    // без звука в исходнике аудио может кончиться раньше клипа: дотягиваем тишиной до его длины
                    if !self.has_audio {
                        chain += &format!(";[mus]apad=whole_dur={total:.2}[musp]");
                    }
                    let mus = if self.has_audio { "[mus]" } else { "[musp]" };
                    let dur = if self.has_audio { "first" } else { "longest" };
                    chain += &format!(";{amap}{mus}amix=inputs=2:duration={dur}:dropout_transition=0:normalize=0,alimiter=limit=0.97[amu]");
                } else if self.has_audio {
                    chain += ";[0:a][mus]amix=inputs=2:duration=first:dropout_transition=0:normalize=0,alimiter=limit=0.97[amu]";
                } else {
                    chain += &format!(";[mus]apad=whole_dur={total:.2}[amu]");
                }
                amap = "[amu]".into();
            }
        }
        chain += &format!(";[{cur}]fps=30,format=yuv420p[v]");
        (chain, inputs, amap)
    }

    /// Субтитры для ffmpeg: картинки состояний и список «какая картинка сколько кадров идёт».
    fn sub_frames(&self, work: &Path, ow: u32, total: f64, late: &dyn Fn(f64) -> f64) -> Option<PathBuf> {
        let span = self.span();
        let mut items: Vec<(i64, i64, &Phrase)> = self
            .subs
            .iter()
            .filter_map(|p| {
                let (r0, r1) = ((p.t0 - self.a).max(0.0), (p.t1 - self.a).min(span));
                (r1 - r0 >= 0.05).then(|| ((late(r0) * 30.0).round() as i64, (late(r1) * 30.0).round() as i64, p))
            })
            .collect();
        if items.is_empty() {
            return None;
        }
        items.sort_by_key(|x| x.0);
        let frames = (total * 30.0).round().max(1.0) as i64;
        let mut seq: Vec<(String, i64)> = vec![];
        let mut files: Vec<((usize, (i32, i32, i32, i32, i32, i32)), String)> = vec![];
        let empty = work.join("sub_empty.png");
        RgbaImage::new(ow, self.sub_strip_h(ow)).save(&empty).ok()?;
        let put = |seq: &mut Vec<(String, i64)>, p: &str, n: i64| {
            if n > 0 {
                match seq.last_mut() {
                    Some(l) if l.0 == p => l.1 += n,
                    _ => seq.push((p.to_string(), n)),
                }
            }
        };
        let mut cur = 0i64;
        for k in 0..items.len() {
            let (f0, f1, p) = items[k];
            let f0 = f0.max(cur);
            let lim = if k + 1 < items.len() { items[k + 1].0 } else { frames };
            let f1 = f1.min(frames).min(lim);
            if f1 <= f0 {
                continue;
            }
            put(&mut seq, &empty.to_string_lossy(), f0 - cur);
            let pi = self.subs.iter().position(|x| std::ptr::eq(x, p)).unwrap_or(0);
            for f in f0..f1 {
                let st = self.sub_state(p, Some((f - f0) as f64 / 30.0));
                let key = (pi, st.key());
                let path = match files.iter().find(|x| x.0 == key) {
                    Some(x) => x.1.clone(),
                    None => {
                        let path = work.join(format!("sub{}.png", files.len()));
                        self.sub_image(p, ow, st).save(&path).ok()?;
                        let s = path.to_string_lossy().to_string();
                        files.push((key, s.clone()));
                        s
                    }
                };
                put(&mut seq, &path, 1);
            }
            cur = f1;
        }
        put(&mut seq, &empty.to_string_lossy(), frames - cur);
        let list = work.join("subs.txt");
        let mut text = String::from("ffconcat version 1.0\n");
        for (p, n) in &seq {
            let name = Path::new(p).file_name()?.to_string_lossy().to_string();
            text += &format!("file '{name}'\nduration {:.5}\n", *n as f64 / 30.0);
        }
        text += &format!("file '{}'\n", Path::new(&seq.last()?.0).file_name()?.to_string_lossy());
        std::fs::write(&list, text).ok()?;
        Some(list)
    }

    /// Кадры «Выскакивает» для картинки-баннера: первые SLIDE секунд картинка растёт с отскоком и проявляется,
    /// дальше стоит целиком. Возвращает список для concat.
    fn pop_frames(work: &Path, k: usize, img: &str, bw: u32, bh: u32, d: f64, out: bool) -> Option<std::path::PathBuf> {
        let src = image::open(img).ok()?.to_rgba8();
        let full = image::imageops::resize(&src, bw.max(2), bh.max(2), image::imageops::FilterType::Triangle);
        let n = (SLIDE * 30.0).ceil() as usize;
        let mut text = String::from("ffconcat version 1.0\n");
        for i in 0..n {
            let (_, _, a, s) = banner_in("Выскакивает", i as f64 / 30.0);
            let sw = ((bw as f64 * s).round() as u32).max(2);
            let sh = ((bh as f64 * s).round() as u32).max(2);
            let small = image::imageops::resize(&src, sw, sh, image::imageops::FilterType::Triangle);
            let mut canvas = image::RgbaImage::new(bw.max(2), bh.max(2));
            let ox = (bw as i64 - sw as i64) / 2;
            let oy = (bh as i64 - sh as i64) / 2;
            image::imageops::overlay(&mut canvas, &small, ox, oy);
            for px in canvas.pixels_mut() {
                px.0[3] = (px.0[3] as f64 * a) as u8;
            }
            let f = work.join(format!("pop{k}_{i:03}.png"));
            canvas.save(&f).ok()?;
            text += &format!("file '{}'\nduration {:.5}\n", f.file_name()?.to_string_lossy(), 1.0 / 30.0);
        }
        let f = work.join(format!("pop{k}_full.png"));
        full.save(&f).ok()?;
        let name = f.file_name()?.to_string_lossy().to_string();
        if out && d > 2.0 * n as f64 / 30.0 + 0.1 {
            // уход: те же кадры в обратном порядке в самом конце
            text += &format!("file '{name}'\nduration {:.3}\n", (d - 2.0 * n as f64 / 30.0).max(0.1));
            for i in (0..n).rev() {
                text += &format!("file 'pop{k}_{i:03}.png'\nduration {:.5}\n", 1.0 / 30.0);
            }
            text += &format!("file 'pop{k}_000.png'\n");
        } else {
            text += &format!("file '{name}'\nduration {:.3}\nfile '{name}'\n", (d - n as f64 / 30.0).max(0.1));
        }
        let list = work.join(format!("pop{k}.txt"));
        std::fs::write(&list, text).ok()?;
        Some(list)
    }

    /// Сохраняет клип. Работает долго, вызывать в фоне. Возвращает путь и длину итогового клипа.
    pub fn export(&self, out: &Path) -> Result<f64, String> {
        self.export_with(out, &|_| {})
    }

    /// Сохранение со строкой хода работы: её видно, пока нейросеть улучшает кадры.
    pub fn export_with(&self, out: &Path, step: &dyn Fn(String)) -> Result<f64, String> {
        if self.look.sharp {
            // сначала отрезок вдвое чётче, потом обычная сборка из него: рамки заданы долями кадра и не съезжают
            let work = std::env::temp_dir().join(format!("fc_up_{:08x}", rand::random::<u32>()));
            std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let r = crate::upscale::segment(&self.path, self.a, self.span(), &work, step).and_then(|(up, w, h)| {
                let mut e2 = self.clone();
                e2.look.sharp = false;
                e2.path = up.to_string_lossy().to_string();
                e2.size = (w, h);
                e2.src_ss = Some(0.0);
                step("Сохраняю клип…".into());
                e2.export(out)
            });
            let _ = std::fs::remove_dir_all(&work);
            return r.map_err(|e| if e == "остановлено" { e } else { format!("чёткость нейросетью не получилась: {e}") });
        }
        let work = std::env::temp_dir().join(format!("fc_edit_{:08x}", rand::random::<u32>()));
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        // картинки баннеров: у видео-баннера своя дорожка, у картинки — сам файл
        let imgs: Vec<Option<String>> = self.banners.iter().map(|b| Some(b.path.clone())).collect();
        let (graph, inputs, amap) = self.graph(&work, &imgs);
        let dur = self.out_dur();
        if self.span() - self.cut_total() < 0.5 {
            let _ = std::fs::remove_dir_all(&work);
            return Err("вырезано почти всё: в клипе ничего не осталось. Убери или укороти вырезанные куски".into());
        }
        let gf = work.join("graph.txt");
        std::fs::write(&gf, &graph).map_err(|e| e.to_string())?;
        let mut head: Vec<String> = vec!["-ss".into(), format!("{:.2}", self.src_ss.unwrap_or(self.a)), "-t".into(), format!("{:.2}", self.span()), "-i".into(), self.path.clone()];
        head.extend(inputs);
        let tail_for = |gpu: bool| -> (Vec<String>, bool) {
            let (v, used) = ff::video_args(18, false, gpu);
            let mut t: Vec<String> = ["-map", "[v]", "-map", &amap, "-t", &format!("{dur:.2}")].iter().map(|s| s.to_string()).collect();
            t.extend(v);
            t.extend(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", &out.to_string_lossy()].iter().map(|s| s.to_string()));
            (t, used)
        };
        let (mut tail, mut on_gpu) = tail_for(true);
        let mut last = String::new();
        let mut ok = false;
        // цепочку отдаём файлом: в командной строке Windows длинная не помещается; старый ffmpeg знает другой ключ
        for way in [vec!["-/filter_complex".to_string(), gf.to_string_lossy().into()], vec!["-filter_complex_script".into(), gf.to_string_lossy().into()], vec!["-filter_complex".into(), graph.clone()]] {
            let mut args = head.clone();
            args.extend(way.clone());
            args.extend(tail.clone());
            let mut r = ff::run(&args);
            // видеокарта не справилась: тот же клип на процессоре
            if on_gpu && !(ff::ok(&r) && out.exists()) {
                on_gpu = false;
                tail = tail_for(false).0;
                let mut args = head.clone();
                args.extend(way.clone());
                args.extend(tail.clone());
                r = ff::run(&args);
            }
            if ff::ok(&r) && out.exists() {
                ok = true;
                break;
            }
            last = ff::err_text(&r);
            // другой ключ пробуем, только если ffmpeg не узнал этот; настоящая ошибка повторится и с другим ключом
            let all = String::from_utf8_lossy(&r.stderr);
            if !(all.contains("Unrecognized option") || all.contains("Option not found")) {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&work);
        if ok {
            Ok(dur)
        } else {
            // недописанный файл не должен остаться рядом с готовыми клипами
            let _ = std::fs::remove_file(out);
            Err(if last.is_empty() { "видео не удалось обработать".into() } else { last })
        }
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn cuts_map_time() {
        let mut e = Edit { a: 10.0, b: 30.0, ..Default::default() };
        e.ranges = vec![Range { t0: 5.0, t1: 8.0, cut: true }, Range { t0: 7.0, t1: 9.0, cut: true }, Range { t0: 12.0, t1: 13.0, cut: false }, Range { t0: 18.0, t1: 40.0, cut: true }];
        // пересекающиеся склеены, выходящий за отрезок обрезан по его концу
        assert_eq!(e.cuts(), vec![(5.0, 9.0), (18.0, 20.0)]);
        assert_eq!(e.mutes(), vec![(12.0, 13.0)]);
        assert!((e.cut_total() - 6.0).abs() < 1e-9);
        assert!((e.cm(4.0) - 4.0).abs() < 1e-9);
        assert!((e.cm(7.0) - 5.0).abs() < 1e-9, "внутри вырезанного — на стык");
        assert!((e.cm(10.0) - 6.0).abs() < 1e-9);
        assert!((e.cm(20.0) - 14.0).abs() < 1e-9);
        assert_eq!(e.cut_at(6.0), Some(9.0));
        assert_eq!(e.cut_at(9.0), None);
        assert!(e.muted_at(12.5) && !e.muted_at(13.5));
        assert!((e.out_dur() - 14.0).abs() < 1e-9);
    }
}
