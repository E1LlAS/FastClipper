//! Модель редактора без окна: виды клипа, рамки, надписи, баннеры, СДВГ-видео, субтитры, сборка ffmpeg и сохранение.
use crate::ff;
use crate::export_progress::{Progress,Stage};
use crate::paint::{self, TextStyle};
use crate::subs::{Phrase, Word};
use image::{Rgba, RgbaImage};
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;

mod timing;
mod layer_frames;
mod filters;
mod render;
mod text_layout;
mod audio_source;
mod overlay_source;
mod caption_timing;
mod caption_paint;
mod caption_censor;
mod caption_translation;
mod blur_sequence;
mod acceleration;
pub(crate) mod audio_tools;
pub(crate) mod clip_review;
mod scenes;
mod framing;
mod edges;
pub(crate) use edges::EdgeFill;
mod placement;
pub(crate) mod speech_trim;
pub(crate) mod camera_motion;
pub(crate) mod studio;
use studio::keys::{Target as AnimationTarget, Param as AnimationParam};
use scenes::FrameScene;

pub const SDVG_H: u32 = 640;
pub const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.5..=5.0;
pub fn bounded_speed(speed: f64) -> f64 {
    if speed.is_finite() { speed.clamp(*SPEED_RANGE.start(), *SPEED_RANGE.end()) } else { 1.0 }
}
pub const SLIDE: f64 = 0.35;
pub const SUB_IN: f64 = 0.2;
pub const MODES: &[(&str, &str)] = &[("На весь экран", "fill"), ("Вебка + игра", "split"), ("Вписать целиком", "fit"), ("Вырезать область", "crop")];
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
pub const TEXT_OUTS: &[&str] = &["Без анимации", "Затухает", "Уменьшается", "Уезжает вниз", "Уезжает вверх", "Уезжает влево", "Уезжает вправо", "Стирается"];
pub const IMG_EXT: &[&str] = &["png", "jpg", "jpeg", "webp"];
pub const VID_EXT: &[&str] = &["mp4", "mov", "mkv", "webm"];
pub const AUD_EXT: &[&str] = &["mp3", "wav", "ogg", "m4a", "flac", "aac", "opus"];

/// Участок клипа, который вырезается целиком или остаётся без звука. Секунды от начала отрезка.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub t0: f64,
    pub t1: f64,
    /// true — участок вырезан из клипа, false — картинка идёт, звука нет.
    pub cut: bool,
    /// Уровень сигнала для замены речи. У старых участков остаётся тишина.
    #[serde(default)]
    pub beep: f32,
    /// Вид сигнала. Нулевая громкость сохраняет тишину при любом выборе.
    #[serde(default)]
    pub sound: crate::censor::Sound,
}

/// Своё аудио под клип.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// Ограничение дорожки на шкале. Без него звучит до конца трека или клипа.
    #[serde(default)]
    pub length: Option<f64>,
}

impl Music {
    /// Сколько секунд аудио звучит с места включения: без повтора — до конца файла.
    pub fn plays(&self) -> f64 {
        // длина неизвестна (ffmpeg её не назвал): считаем, что аудио хватит до конца клипа
        let available = if self.repeat || self.dur <= 0.0 { f64::INFINITY } else { (self.dur - self.from).max(0.0) };
        available.min(self.length.unwrap_or(f64::INFINITY))
    }
}

pub fn hint(mode: &str) -> &'static str {
    match mode {
        "fill" => crate::t("Кадр 9:16 вырезается из ролика без полос. Кликни или тяни по ролику, чтобы сдвинуть рамку, или тяни картинку прямо на «Что получится»."),
        "crop" => crate::t("Выдели нужную область на исходнике. Рамка сохранит размер вертикального видео."),
        "split" => crate::t("Области ролика встают друг под другом: вебка сверху, игра снизу. Выбери рамку и выдели её на ролике, углы тянутся мышью."),
        "wide" => crate::t("Горизонтальный клип 1920 × 1080. По краям можно оставить чёрные поля или размыть фон."),
        "fit" => crate::t("Ролик целиком по центру. По краям можно оставить чёрные поля или размыть фон. Можно выделить область мышью. На «Что получится» колесо мыши приближает ролик, мышью его можно двигать."),
        _ => crate::t("Размер видео задаёт выделенная область. Справа можно двигать картинку и менять масштаб."),
    }
}

pub fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}

pub type Rect4 = [f64; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameShape {
    #[default]
    Rect,
    Rounded,
    Circle,
    Oval,
    /// Явный радиус в процентах короткой стороны. Старое Rounded остаётся 18 %.
    RoundedAt(u8),
    /// Овал с соотношением 4:5. Старые проекты с Oval всегда следуют размеру рамки.
    Portrait,
}

impl FrameShape {
    pub fn dim_backdrop(self)->bool {
        matches!(self, Self::Circle|Self::Oval|Self::Portrait)
    }

    pub fn rounded_pct(self) -> Option<u8> {
        match self {
            Self::Rounded => Some(18),
            Self::RoundedAt(n) => Some(n.clamp(1, 50)),
            _ => None,
        }
    }

    pub fn mask_aspect(self) -> Option<f32> {
        match self {
            Self::Circle => Some(1.0),
            Self::Portrait => Some(0.8),
            _ => None,
        }
    }

    // FFmpeg вычисляет маску один раз. alphamerge повторяет её до конца потока,
    // дорожки текста, медиа и субтитров накладываются уже после этой операции.
    fn alpha_distance(self,fw:u32,fh:u32)->String {
        let x = "abs(X+0.5-W/2)";
        let v = "abs(Y+0.5-H/2)";
        let radius = fw.min(fh) as f64 / 2.0;
        match self {
            Self::Rounded | Self::RoundedAt(_) => {
                let r = radius * f64::from(self.rounded_pct().unwrap_or(18)) / 50.;
                format!("{r:.3}-hypot(max(0,{x}-W/2+{r:.3}),max(0,{v}-H/2+{r:.3}))")
            }
            Self::Circle => format!("{radius}-hypot({x},{v})"),
            Self::Oval | Self::Portrait => format!("{radius}*(1-hypot({x}*2/W,{v}*2/H))"),
            Self::Rect => unreachable!("обычная рамка не требует маски"),
        }
    }
    fn shaped_graph(self, src: &str, tag: &str, canvas: (u32,u32), fit: Option<(u32,u32)>, backdrop: &str, x: &str, y: &str, exact: Option<(u32,u32)>) -> String {
        let (w,h) = canvas;
        let (fw,fh) = if let Some((sw,sh)) = fit {
            let k = (w as f64 / sw.max(1) as f64).min(h as f64 / sh.max(1) as f64);
            (even(sw as f64 * k).min(w), even(sh as f64 * k).min(h))
        } else { (w,h) };
        // Берём центр без растяжения лица. Положение у стыка задаётся после обрезки.
        let (crop, fw, fh) = if let Some(aspect) = self.mask_aspect() {
            let a = aspect as f64;
            (format!("crop='min(iw,ih*{a:.3})':'min(ih,iw/{a:.3})',"),
                fw.min(even(fh as f64*a)), fh.min(even(fw as f64/a)))
        } else { (String::new(),fw,fh) };
        let (fw,fh) = exact.unwrap_or((fw,fh));
        let distance=self.alpha_distance(fw,fh);
        format!("{src}split[sa{tag}][sb{tag}];\
            [sa{tag}]{backdrop}[bg{tag}];\
            [sb{tag}]{crop}scale={fw}:{fh}:flags=lanczos,setsar=1[fg{tag}];\
            nullsrc=s={fw}x{fh}:r=1,format=gray,trim=end_frame=1,geq=lum='clip(({distance}+0.5)*255,0,255)'[alpha{tag}];\
            [fg{tag}][alpha{tag}]alphamerge[oval{tag}];\
            [bg{tag}][oval{tag}]overlay={x}:{y},setsar=1[{tag}]")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameRect {
    /// Centre relative to the main output area, plus scale of the fitted crop.
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub placement: Option<[f32;3]>,
    pub name: String,
    pub rect: Rect4,
    pub weight: f64,
    #[serde(default)]
    pub shape: FrameShape,
    /// Свободная обрезка: область любой формы целиком вписывается в своё место в клипе,
    /// пустые края заполняет сильно размытое зеркало этой же области.
    #[serde(default)]
    pub free: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Text {
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub(crate) chat: Option<crate::chat_lines::ChatGroup>,
    pub text: String,
    pub font: String,
    pub size: f32,
    pub color: String,
    pub x: f64,
    pub y: f64,
    /// анимация из TEXT_ANIMS
    #[serde(default = "no_anim")]
    pub anim: String,
    #[serde(default = "no_anim")]
    pub out: String,
    /// с какой секунды отрезка видна надпись
    #[serde(default)]
    pub at: f64,
    #[serde(default)]
    pub length: Option<f64>,
}

/// Область в долях готового кадра. Время относительно начала отрезка
/// с исходной скоростью, как у надписи. При обрезке слева at бывает < 0.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BlurRegion {
    pub rect: Rect4,
    pub strength: f64,
    #[serde(default)]
    pub feather: bool,
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub review: bool,
    #[serde(default)]
    pub at: f64,
    #[serde(default)]
    pub length: Option<f64>,
}

impl BlurRegion {
    /// Исключаем пустые области, нечисловые координаты и перевёрнутые
    /// границы. Для YUV 4:2:0 округляем внутрь до чётных границ, чтобы
    /// фильтр не менял ни одной соседней пары пикселей вне выделения.
    pub fn pixel_rect(&self, ow: u32, oh: u32) -> Option<[u32; 4]> {
        if !self.rect.iter().all(|v| v.is_finite()) { return None; }
        let edge = |v: f64, size: u32, start: bool| {
            let p = v.clamp(0., 1.) * size as f64 / 2.;
            let n = if start { (p - 1e-8).ceil() } else { (p + 1e-8).floor() };
            (n as u32).min(size / 2) * 2
        };
        let [l,t,r,b] = self.rect;
        let (x0,y0) = (edge(l,ow,true), edge(t,oh,true));
        let (x1,y1) = (edge(r,ow,false), edge(b,oh,false));
        (x1.saturating_sub(x0) >= 4 && y1.saturating_sub(y0) >= 4).then_some([x0,y0,x1,y1])
    }

    // The full-strength core stays fixed, even when the falloff meets the canvas edge.
    pub fn patch(&self, ow:u32, oh:u32) -> Option<([u32;4],u32)> {
        let core @ [l,t,r,b] = self.pixel_rect(ow,oh)?;
        if !self.feather { return Some((core,0)); }
        let pad = ((r-l).min(b-t)/6).clamp(2,48)*2;
        Some(([l.saturating_sub(pad),t.saturating_sub(pad),
               (r+pad).min(ow & !1),(b+pad).min(oh & !1)],pad))
    }

    pub fn radius(&self, ow: u32, oh: u32) -> u32 {
        let Some([l,t,r,b]) = self.pixel_rect(ow,oh) else { return 0; };
        let k = if self.strength.is_finite() { self.strength.clamp(1.,100.) } else { 1. };
        let radius = (k * ow.min(oh) as f64 / 1800.).round() as u32;
        // Диаметр 2r+1 должен помещаться в обе стороны прямоугольника.
        radius.clamp(1, (r-l).min(b-t) / 2 - 1)
    }
}

/// Сначала вычисляем исходный конец. Если обрезали начало клипа,
/// у видимой части остаётся только остаток длительности.
fn visible_interval(at: f64, length: Option<f64>, span: f64) -> Option<(f64, f64)> {
    if !at.is_finite() || length.is_some_and(|d| !d.is_finite() || d <= 0.) { return None; }
    let start = at.max(0.);
    let end = length.map_or(span, |d| (at+d).min(span));
    (start < end).then_some((start,end))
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
    pub chat_mask: u16,
}

impl TextSt {
    pub const REST: TextSt = TextSt { scale: 1.0, alpha: 1.0, dx: 0.0, dy: 0.0, chars: -1, chat_mask: 0 };
    pub fn key(&self) -> (i32, i32, i32, i32, i32, u16) {
        ((self.scale * 100.0).round() as i32, (self.alpha * 100.0).round() as i32, (self.dx * 1000.0).round() as i32, (self.dy * 1000.0).round() as i32, self.chars, self.chat_mask)
    }
}

/// The second language has its own cursor on the same cue clock. Offsets
/// refer to the full layout, including any explicit or wrapped source lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TranslationCursor {
    first_char: usize,
    word: i32,
    chars: i32,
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
    translation: Option<TranslationCursor>,
}

impl SubSt {
    pub fn key(&self) -> (i32, i32, i32, i32, i32, i32, Option<TranslationCursor>) {
        ((self.scale * 100.0) as i32, (self.alpha * 100.0) as i32, (self.drop * 100.0) as i32,
         self.word, (self.dx * 100.0) as i32, self.chars, self.translation)
    }
}

impl Text {
    /// Как выглядит надпись через u секунд после своего появления. None — надписи ещё нет.
    pub fn state(&self, u: f64, duration: f64) -> Option<TextSt> {
        if u < 0.0 {
            return None;
        }
        // Даже на короткой дорожке оставляем время на чтение всей надписи.
        let exit = self.out != TEXT_OUTS[0];
        let budget = (duration - 1. / 30.).max(0.);
        let intro = if exit { (duration * 0.4).min(budget * 0.5) }
            else { (duration * 0.6).min(budget) };
        if intro <= 0. { return Some(TextSt::REST); }
        let enter = TEXT_IN.min(intro);
        let k = (u / enter).clamp(0.0, 1.0) as f32;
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
                let n = self.text.graphemes(true).count();
                let per = (intro.min(1.2) / n.max(1) as f64).min(0.07);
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
                    let ph = ((u - enter) * 30.0).round() / 30.0;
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
        if exit && duration - u < enter {
            let left = ((duration - u) / enter).clamp(0., 1.) as f32;
            let progress = 1. - left;
            let shift = progress.powi(3);
            match self.out.as_str() {
                "Затухает" => st.alpha = r(left * left * (3. - 2. * left)),
                "Стирается" => {
                    let n = self.text.graphemes(true).count();
                    st.chars = (n as f32 * left).round() as i32;
                    st.alpha = r((left * 4.).min(1.));
                }
                "Уменьшается" => {
                    st.scale = r(st.scale * (1. - 0.8 * progress.powi(2)));
                    st.alpha = r(left);
                }
                "Уезжает вниз" | "Уезжает вверх" | "Уезжает влево" | "Уезжает вправо" => {
                    match self.out.as_str() {
                        "Уезжает вниз" => st.dy += r(shift),
                        "Уезжает вверх" => st.dy -= r(shift),
                        "Уезжает влево" => st.dx -= r(shift),
                        _ => st.dx += r(shift),
                    }
                    st.alpha = r((left * 2.).min(1.));
                }
                _ => {}
            }
        }
        Some(st)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChromaKey {
    pub color: [u8; 3],
    pub tolerance: u8,
    pub softness: u8,
}

impl Default for ChromaKey {
    fn default() -> Self {
        Self { color: [0, 255, 0], tolerance: 20, softness: 8 }
    }
}

impl ChromaKey {
    fn limits(self) -> (f64, f64) {
        (self.tolerance.clamp(1, 100) as f64 / 100., self.softness.min(100) as f64 / 100.)
    }

    pub fn apply(self, rgba: &mut [u8]) {
        let (threshold, blend) = self.limits();
        let [r, g, b] = self.color.map(f64::from);
        for px in rgba.as_chunks_mut::<4>().0 {
            let dr = px[0] as f64 - r;
            let dg = px[1] as f64 - g;
            let db = px[2] as f64 - b;
            let distance = ((dr*dr + dg*dg + db*db) / (3. * 255. * 255.)).sqrt();
            if distance <= threshold {
                px[3] = 0;
            } else if distance < threshold + blend {
                px[3] = (px[3] as f64 * (distance - threshold) / blend) as u8;
            }
        }
    }

    // colorkey replaces alpha. Multiply its mask by the original alpha before fades.
    fn filter(self, k: usize) -> String {
        let (threshold, blend) = self.limits();
        let [r, g, b] = self.color;
        format!("split=3[baseck{k}][oldck{k}][rgbck{k}];[oldck{k}]alphaextract[oa{k}];[rgbck{k}]colorkey=0x{r:02x}{g:02x}{b:02x}:{threshold}:{blend},alphaextract[ka{k}];[oa{k}][ka{k}]blend=all_mode=multiply[maskck{k}];[baseck{k}][maskck{k}]alphamerge,")
    }
}

#[test]
fn chroma_preserves_alpha_and_softens_the_edge() {
    let mut px = [0,255,0,255, 255,0,0,128, 0,0,255,0, 106,255,0,200];
    ChromaKey::default().apply(&mut px);
    assert_eq!([px[3], px[7], px[11]], [0,128,0]);
    assert!((95..105).contains(&px[15]));
    ChromaKey { color: [255,0,0], softness: 0, ..Default::default() }.apply(&mut px);
    assert_eq!(px[7], 0);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Banner {
    #[serde(default)]
    pub chroma: Option<ChromaKey>,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionMode {
    #[default]
    Original,
    Translated,
    Both,
}

impl CaptionMode {
    fn is_original(&self) -> bool { *self == Self::Original }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SubStyle {
    pub plate_color:String,
    pub plate_alpha:u8,
    pub pad_x:u8, pub pad_y:u8,pub radius:u8,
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
            plate_color:"Чёрный".into(),plate_alpha:59,pad_x:23,pad_y:16,radius:20,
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
            for px in rgb.as_chunks_mut::<3>().0 {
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
    #[serde(default,skip_serializing_if="studio::Studio::empty")]
    pub(crate) studio: studio::Studio,
    pub output: crate::export_queue::Options,
    pub template_duration: f64,
    pub template_music: Option<Music>,
    pub template_voice: bool,
    pub name: String,
    pub mode: String,
    #[serde(default, skip_serializing_if = "EdgeFill::blurred")]
    pub(crate) edges: EdgeFill,
    pub shape: FrameShape,
    pub rects: Vec<FrameRect>,
    #[serde(default)]
    pub center_stack: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<FrameScene>,
    pub crop: Option<Rect4>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) alternate_crop: Option<Rect4>,
    pub fill_x: f64,
    pub placements: [Option<[f32;3]>;4],
    pub sdvg: bool,
    pub sdvg_top: bool,
    pub sdvg_h: u32,
    pub sdvg_pan: [f64; 2],
    pub stock: Option<String>,
    pub sub: Option<SubStyle>,
    pub texts: Vec<Text>,
    pub blurs: Vec<BlurRegion>,
    pub track_order: Vec<VideoTrack>,
    pub banners: Vec<Banner>,
    pub volume: f32,
    pub look: Look,
}

impl Preset {
    /// Detection results are bound to their source. A legacy preset can have
    /// detections interleaved with authored regions, including animated ones.
    pub(crate) fn retain_manual_regions(&mut self) {
        let mut next = 0;
        let map: Vec<_> = self.blurs.iter().map(|area| {
            if area.auto { None } else {
                let index = next;
                next += 1;
                Some(index)
            }
        }).collect();
        self.blurs.retain(|area| !area.auto);
        self.track_order.retain_mut(|track| {
            if let VideoTrack::Blur(i) = track {
                let Some(Some(index)) = map.get(*i) else { return false };
                *i = *index;
            }
            true
        });
        self.studio.remap_blurs(&map);
        // Messages, including ones entered manually, belong to this clip.
        // Remove in reverse order to keep label curves and layer indices paired.
        for i in (0..self.texts.len()).rev() {
            if self.texts[i].chat.is_none() { continue; }
            self.texts.remove(i);
            self.studio.remove_object(AnimationTarget::Label(i));
            self.track_order.retain_mut(|track| {
                if let VideoTrack::Text(index) = track {
                    if *index == i { return false; }
                    if *index > i { *index -= 1; }
                }
                true
            });
        }
    }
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
        crate::store::read_user_json(&Self::path()).unwrap_or_default()
    }

    fn commit_at(&mut self, next: Self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
        crate::store::write_json(path, &next)?;
        *self = next;
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Preset> {
        self.list.iter().find(|p| p.name == name)
    }

    /// The published state, not the attempted modification, drives the UI.
    pub fn put(&mut self, p: Preset) -> std::io::Result<()> {
        let mut next = self.clone();
        match next.list.iter_mut().find(|x| x.name == p.name) {
            Some(x) => *x = p,
            None => next.list.push(p),
        }
        self.commit_at(next, &Self::path())
    }

    pub fn set_auto(&mut self, name: Option<String>) -> std::io::Result<()> {
        let next = Self { auto: name, ..self.clone() };
        self.commit_at(next, &Self::path())
    }

    pub fn remove(&mut self, name: &str) -> std::io::Result<()> {
        let mut next = self.clone();
        next.list.retain(|p| p.name != name);
        if next.auto.as_deref() == Some(name) {
            next.auto = None;
        }
        self.commit_at(next, &Self::path())
    }
}

#[test]
fn corrupted_presets_stay_unchanged_and_usable_presets_advance_only_on_success() {
    use std::io::Write;
    let (tmp, mut file) = crate::store::PendingFile::create(&std::env::temp_dir().join("presets.json"),"json").unwrap();
    file.write_all(b"old broken bytes").unwrap();
    drop(file);
    let path = tmp.path();
    assert!(crate::store::read_user_json::<Presets>(path).is_none());
    let mut before = Presets { auto: Some("old".into()), ..Default::default() };
    let next = Presets { auto: Some("new".into()), ..Default::default() };
    assert!(before.commit_at(next.clone(), path).is_err());
    assert_eq!(before.auto.as_deref(), Some("old"));
    assert_eq!(std::fs::read(path).unwrap(), b"old broken bytes");
    let (fresh, file) = crate::store::PendingFile::create(&std::env::temp_dir().join("presets.json"),"json").unwrap();
    drop(file);
    before.commit_at(next, fresh.path()).unwrap();
    assert_eq!(before.auto.as_deref(), Some("new"));
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layer {
    Text(usize),
    Blur(usize),
    Banner(usize),
    Sdvg,
    Subs,
}

/// Порядок дорожек в редакторе и шаблоне — от переднего плана к фону.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VideoTrack {
    Banner(usize),
    Text(usize),
    Subs,
    Blur(usize),
}

/// Откуда берётся картинка участка результата.
#[derive(Clone, Copy, Debug)]
pub enum Src {
    Frame([f32; 4]),
    /// Размытое зеркало этой части ролика: фон под свободной рамкой.
    Mirror([f32; 4]),
    Backdrop(usize, [f32;4]),
    Blur,
    Stock([f32; 4]),
    Black,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    /// Source seconds in the untrimmed project. Not rendered or applied to other clips.
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub(crate) markers: Vec<f64>,
    #[serde(default,skip_serializing_if="studio::Studio::empty")]
    pub(crate) studio: studio::Studio,
    pub output: crate::export_queue::Options,
    #[serde(skip_serializing_if="Option::is_none")]
    pub(crate) reel: Option<crate::editor_ui::sequence::Reel>,
    pub path: String,
    pub dur: f64,
    pub size: (u32, u32),
    pub has_audio: bool,
    /// Номер среди звуковых дорожек файла, в терминах FFmpeg 0:a:N.
    #[serde(skip_serializing_if="Option::is_none")]
    pub audio_track: Option<usize>,
    pub a: f64,
    pub b: f64,
    pub mode: String,
    #[serde(default, skip_serializing_if = "EdgeFill::blurred")]
    pub(crate) edges: EdgeFill,
    pub shape: FrameShape,
    pub crop: Option<Rect4>,
    pub fill_x: f64,
    pub placements: [Option<[f32;3]>;4],
    pub rects: Vec<FrameRect>,
    #[serde(default)]
    pub center_stack: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<FrameScene>,
    #[serde(default)]
    pub scene: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) portrait: Option<framing::Framing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) alternate_crop: Option<Rect4>,
    pub active: usize,
    pub texts: Vec<Text>,
    pub blurs: Vec<BlurRegion>,
    pub track_order: Vec<VideoTrack>,
    pub banners: Vec<Banner>,
    #[serde(skip)]
    pub layer: Option<Layer>,
    pub sdvg: bool,
    pub sdvg_top: bool,
    pub sdvg_h: u32,
    pub sdvg_pan: [f64; 2],
    pub stock: Option<String>,
    pub stock_size: (u32, u32),
    pub subs: Vec<Phrase>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caption_language: String,
    #[serde(default, skip_serializing_if = "CaptionMode::is_original")]
    pub caption_mode: CaptionMode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) speaker_colors: bool,
    pub words: Vec<Word>,
    /// Old projects without this key keep their original, audio-only edits.
    #[serde(default)]
    pub(crate) mask_subtitles: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) caption_marks: Vec<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) speech_origin: Option<crate::editor_ui::SpeechOrigin>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) speech_signals: Vec<crate::editor_ui::SpeechSignal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) visual_coverage: Option<crate::editor_ui::VisualCoverage>,
    pub sub: SubStyle,
    /// Громкость клипа: 1.0 — как в исходнике.
    pub volume: f32,
    pub improve_audio: bool,
    pub speed: f64,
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
            output: Default::default(),
            studio: Default::default(),
            markers:vec![],
            reel:None,
            path: String::new(),
            dur: 0.0,
            size: (1280, 720),
            has_audio: true,
            audio_track: None,
            a: 0.0,
            b: 0.0,
            mode: "fill".into(),
            edges: EdgeFill::default(),
            shape: FrameShape::Rect,
            crop: None,
            fill_x: 0.5,
            placements: [None;4],
            center_stack: true, rects: vec![], scenes: vec![], scene: 0, portrait: None, alternate_crop: None,
            active: 0,
            texts: vec![],
            blurs: vec![],
            track_order: vec![],
            banners: vec![],
            layer: None,
            sdvg: false,
            sdvg_top: false,
            sdvg_h: SDVG_H,
            sdvg_pan: [0.5, 0.5],
            stock: None,
            stock_size: (16, 9),
            subs: vec![],
            caption_language: String::new(),
            caption_mode: CaptionMode::Original,
            speaker_colors: false,
            words: vec![],
            mask_subtitles: true,
            caption_marks: vec![],
            speech_origin: None,
            speech_signals: vec![],
            visual_coverage: None,
            sub: SubStyle::default(),
            volume: 1.0,
            improve_audio: false,
            speed: 1.0,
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
    /// Исключаем устаревшие индексы и повторы. В старых проектах порядок
    /// пуст, а место для субтитров сохраняется даже до распознавания речи.
    pub fn video_tracks(&self) -> Vec<VideoTrack> {
        use VideoTrack::*;
        let default = (0..self.banners.len()).rev().map(Banner)
            .chain((0..self.texts.len()).rev().map(Text))
            .chain(std::iter::once(Subs))
            .chain((0..self.blurs.len()).rev().map(Blur));
        if self.track_order.is_empty() { return default.collect(); }
        let mut seen = std::collections::HashSet::new();
        self.track_order.iter().copied().chain(default).filter(|&track| {
            let valid = match track {
                Banner(i) => i < self.banners.len(),
                Text(i) => i < self.texts.len(),
                Subs => true,
                Blur(i) => i < self.blurs.len(),
            };
            valid && seen.insert(track)
        }).collect()
    }

    pub fn open(path: &str) -> Self {
        Self::open_with_voices(path).0
    }

    pub fn open_with_voices(path: &str) -> (Self, Vec<crate::cinema::Voice>) {
        Self::from_probe(path, ff::editor_info(path))
    }

    pub(crate) fn from_probe(path:&str, (dur, size, voices): (f64, (u32, u32), Vec<crate::cinema::Voice>)) -> (Self, Vec<crate::cinema::Voice>) {
        let audio_track = (voices.len()>1).then(||voices.iter().position(|v|v.default).unwrap_or(0));
        let mut e = Self { path: path.into(), dur, size, has_audio: !voices.is_empty(), audio_track, a: 0.0, b: dur, ..Default::default() };
        e.mode = if size.1 > size.0 { "frame".into() } else { "fill".into() };
        e.default_rects();
        (e, voices)
    }

    pub fn span(&self) -> f64 {
        self.b - self.a
    }

    pub fn frame_shape(&self, index: usize) -> FrameShape {
        if self.mode == "split" {
            self.rects.get(index).map(|r| r.shape).unwrap_or_default()
        } else {
            self.shape
        }
    }

    pub fn has_sdvg(&self) -> bool {
        self.sdvg && !matches!(self.mode.as_str(),"frame"|"wide")
    }

    // Current controls set an even height. Old files may omit the field
    // or contain a value outside the video. Preview and FFmpeg must agree.
    pub(crate) fn stock_height(&self) -> u32 {
        match self.sdvg_h {
            2..=1918 => self.sdvg_h / 2 * 2,
            _ => SDVG_H,
        }
    }

    /// Высота основной части клипа: вся высота или без СДВГ-видео.
    pub fn main_h(&self) -> u32 {
        if self.has_sdvg() { 1920 - self.stock_height() } else { 1920 }
    }

    pub fn out_size(&self) -> (u32, u32) {
        if self.mode=="wide" { (1920,1080) } else if self.mode == "frame" {
            self.crop_size(self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]))
        } else {
            (1080, 1920)
        }
    }

    pub fn heights(&self, total: u32) -> Vec<u32> {Self::rect_heights(&self.rects,total)}
    fn rect_heights(rects:&[FrameRect],total:u32)->Vec<u32>{
        if rects.is_empty() {return Vec::new();}
        let sum: f64 = rects.iter().map(|r| r.weight).sum::<f64>().max(1e-9);
        let mut hs: Vec<u32> = rects.iter().map(|r| even(total as f64 * r.weight / sum)).collect();
        let head: u32 = hs[..hs.len() - 1].iter().sum();
        *hs.last_mut().unwrap() = total.saturating_sub(head).max(2);
        hs
    }

    fn fitted_panel(&self, r: &FrameRect, h: u32) -> (u32,u32) {
        let (mut width,mut height)=(1080,h);
        if r.free {
            let (x,y)=self.crop_size(r.rect);
            let scale=(1080./x as f64).min(h as f64/y as f64);
            width=even(x as f64*scale).min(1080);
            height=even(y as f64*scale).min(h);
        }
        if let Some(aspect)=r.shape.mask_aspect() {
            width=width.min(even(height as f64*aspect as f64));
            height=height.min(even(width as f64/aspect as f64));
        }
        (width,height)
    }

    // Width, visible height, panel height including the outside padding.
    // Keep frame weights and source crops untouched when toggling alignment.
    fn centered_panels(&self, rects: &[FrameRect], total: u32) -> Option<Vec<(u32,u32,u32)>> {
        if !self.center_stack || rects.len()<2 { return None; }
        let mut panels:Vec<_> = rects.iter().zip(Self::rect_heights(rects,total)).map(|(r,h)| {
            let (width,height)=self.fitted_panel(r,h);
            (width,height,height)
        }).collect();
        let spare=total.saturating_sub(panels.iter().map(|p|p.1).sum());
        if spare==0 {return None;}
        let top=spare/4*2;
        panels[0].2+=top;
        panels.last_mut().unwrap().2+=spare-top;
        Some(panels)
    }

    pub fn shares(&self) -> Vec<f64> {
        let t: f64 = self.rects.iter().map(|r| r.weight).sum::<f64>().max(1e-9);
        self.rects.iter().map(|r| r.weight * 100.0 / t).collect()
    }

    /// Выбранная рамка занимает pct процентов высоты, остальные делят остаток в прежней пропорции.
    pub fn set_share(&mut self, i: usize, pct: f64) {
        let n = self.rects.len();
        if n < 2 || i >= n {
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
            FrameRect { placement: None, name: "Камера".into(), rect: [0.64, 0.62, 1.0, 1.0], weight: 50.0, free: false, shape: FrameShape::Rect },
            FrameRect { placement: None, name: "Игра".into(), rect: [0.0, 0.0, 1.0, 1.0], weight: 50.0, free: false, shape: FrameShape::Rect },
        ];
        self.active = 0;
        self.refit();
    }

    /// Ставит найденную раскладку. Вебка на весь кадр – «Вписать целиком». Вебка рядом с игрой – «Вебка + игра»:
    /// камера 1 к 1, если её доля в клипе получается от 20 до 50%, иначе режется по ширине (слишком тонкая)
    /// или по высоте (слишком узкая) вокруг лица; игра – самая крупная часть кадра нужной формы без вебки.
    pub fn apply_layout(&mut self, l: &crate::camfind::Layout) {
        use crate::camfind::Layout;
        if !matches!(l, Layout::Unknown) {
            self.restore_portrait();
            self.localize_framing();
            if self.mode == "crop" { self.set_framing("fit"); }
        }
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
            // No evidence of a webcam. Never manufacture a second view of a
            // random corner or overwrite a user's existing composition.
            Layout::Unknown => {}
            Layout::Split { cam, face, player } => {
                let [mut x0, mut y0, mut x1, mut y1] = *cam;
                let asp = (x1 - x0) * w / ((y1 - y0) * h).max(1.0);
                let mut share = 1080.0 / asp / mh;
                let (fcx, fcy) = ((face[0] + face[2]) / 2.0, (face[1] + face[3]) / 2.0);
                let mut free = false;
                if share < 0.2 {
                    // вебка слишком тонкая и широкая: режем по ширине вокруг лица
                    share = 0.2;
                    let pw = (y1 - y0) * h * (1080.0 / (share * mh)) / w;
                    if pw >= (face[2]-face[0]) * 1.18 {
                        let nx0 = (fcx - pw / 2.0).clamp(x0, (x1 - pw).max(x0));
                        (x0, x1) = (nx0, nx0 + pw);
                    } else { free = true; }
                } else if share > 0.5 {
                    // вебка слишком узкая и высокая: режем по высоте, лицо чуть выше середины
                    share = 0.5;
                    let ph = (x1 - x0) * w / (1080.0 / (share * mh)) / h;
                    if ph >= (face[3]-face[1]) * 1.4 {
                        let ny0 = (fcy - ph * 0.42).clamp(y0, (y1 - ph).max(y0));
                        (y0, y1) = (ny0, ny0 + ph);
                    } else { free = true; }
                }
                let cam_r = [x0, y0, x1, y1];
                // Высота совпадает с реальным округлением при экспорте.
                let game_h = (mh - even(mh*share) as f64).max(2.);
                let mut game = player.unwrap_or_else(|| crate::camfind::game_region(*cam, 1080.0*h/(game_h*w), self.size));
                // Keep the inset out of the lower panel if it overlaps a narrow side strip.
                if player.is_some() && cam[1]<game[3] && cam[3]>game[1] {
                    let margin = (game[2]-game[0])*0.15;
                    if cam[2]>=game[2] && cam[0]>game[2]-margin {game[2]=game[2].min(cam[0]);}
                    if cam[0]<=game[0] && cam[2]<game[0]+margin {game[0]=game[0].max(cam[2]);}
                }
                let shape_cam = if self.mode=="split" {self.rects.iter().find(|r|r.name!="Игра").map(|r|r.shape).unwrap_or_default()} else {self.shape};
                let shape_game = if self.mode == "split" { self.rects.iter().find(|r|r.name=="Игра").map(|r|r.shape).unwrap_or_default() }
                    else { FrameShape::Rect };
                self.rects = vec![
                    FrameRect { placement: None, name: "Камера".into(), rect: cam_r, weight: share * 100.0, free, shape: shape_cam },
                    FrameRect { placement: None, name: "Игра".into(), rect: game, weight: (1.0 - share) * 100.0, free: player.is_some(), shape: shape_game },
                ];
                self.active = 0;
                self.mode = "split".into();
            }
        }
        if !matches!(l, Layout::Unknown) { self.save_scene(); }
    }

    fn name_cameras(&mut self) {
        let cams=self.rects.iter().filter(|r|r.name!="Игра").count();
        for (i,r) in self.rects.iter_mut().filter(|r|r.name!="Игра").enumerate() {
            r.name=if cams==1 {"Камера".into()} else {format!("Камера {}",i+1)};
        }
    }

    pub fn add_rect(&mut self) -> bool {
        let n=self.rects.len();
        if n>=4 {return false;}
        let game=self.rects.iter().position(|r|r.name=="Игра");
        let index=game.unwrap_or(n);
        let y=0.2*index.saturating_sub(1) as f64;
        let (name,rect)=if game.is_some(){("Камера",[0.64,y,1.,y+0.36])}else{("Игра",[0.,0.,1.,1.])};
        let weight=if n<2 {50.}else{100./(n as f64+2.)};
        self.studio.insert_frame(index);
        self.rects.insert(index,FrameRect{placement:None,name:name.into(),rect,weight,free:false,shape:FrameShape::Rect});
        self.name_cameras();
        self.active=index;
        self.mode="split".into();
        self.set_share(index,weight);
        true
    }

    pub fn remove_rect(&mut self) -> bool {
        if self.rects.len()<=1 || self.active>=self.rects.len(){return false;}
        self.studio.remove_object(AnimationTarget::Frame(self.active));
        self.rects.remove(self.active);
        self.active=self.active.min(self.rects.len()-1);
        self.name_cameras();
        let shares=self.shares();
        for (r,share) in self.rects.iter_mut().zip(shares) {r.weight=share;}
        self.refit();
        true
    }

    pub fn fill_rect(&self) -> Rect4 {
        if self.mode == "crop" { return self.portrait_crop(self.crop.unwrap_or([0.,0.,1.,1.])); }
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
                rest.sort_by(|a, b| area(&self.rects[*a].rect).total_cmp(&area(&self.rects[*b].rect)));
                std::iter::once(self.active).chain(rest).map(|i| (i, self.rects[i].rect)).collect()
            }
            "fill" | "crop" => vec![(0, self.fill_rect())],
            _ => self.crop.map(|c| vec![(0, c)]).unwrap_or_default(),
        }
    }

    pub fn set_rect(&mut self, i: usize, r: Rect4) {
        match self.mode.as_str() {
            "split" => self.rects[i].rect = r,
            "fill" => self.fill_x = (r[0] + r[2]) / 2.0,
            "crop" => self.crop = Some(self.portrait_crop(r)),
            _ => self.crop = Some(r),
        }
    }

    // ---------- футажи на результате ----------

    /// Какой футаж под точкой (x, y) результата w x h: (номер рамки, где он на результате, какая часть ролика в нём).
    pub fn footage_at(&self, w: f32, h: f32, x: f32, y: f32) -> Option<(usize, [f32; 4], Rect4)> {
        if self.has_sdvg() {
            let (a,b)=self.sdvg_box(h);
            if y>=a && y<b {return None;}
        }
        let frames: Vec<([f32; 4], [f32; 4])> = self.regions(w, h).into_iter().filter_map(|(d, s)| if let Src::Frame(uv) = s { Some((d, uv)) } else { None }).collect();
        frames.iter().enumerate().rev().find(|(_, (d, _))| x >= d[0] && x <= d[2] && y >= d[1] && y <= d[3]).map(|(i, (d, uv))| (i, *d, [uv[0] as f64, uv[1] as f64, uv[2] as f64, uv[3] as f64]))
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
            "fit" | "wide" | "crop" => Some(self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0])),
            _ => None,
        };
        let Some(r) = r else { return false };
        let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
        let (w, h) = ((r[2] - r[0]) * k, (r[3] - r[1]) * k);
        if matches!(self.mode.as_str(),"fit"|"wide") && w >= 0.999 && h >= 0.999 {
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
        let mut preset = Preset {
            output: self.output,
            studio: self.studio_preset(),
            template_duration: self.span(),
            template_music: self.music.clone(),
            template_voice: self.improve_audio,
            name: name.trim().to_string(),
            mode: self.mode.clone(),
            edges: self.edges,
            shape: self.shape,
            center_stack: self.center_stack, rects: self.rects.clone(), scenes:self.preset_scenes(),
            crop: self.crop,
            alternate_crop: self.alternate_crop,
            fill_x: self.fill_x,
            placements: self.placements,
            sdvg: self.sdvg,
            sdvg_top: self.sdvg_top,
            sdvg_h: self.sdvg_h,
            sdvg_pan: self.sdvg_pan,
            stock: self.stock.clone(),
            sub: Some(self.sub.clone()),
            texts: self.texts.clone(),
            blurs: self.blurs.clone(),
            track_order: self.track_order.clone(),
            banners: self.banners.clone(),
            volume: self.volume,
            look: self.look.clone(),
        };
        preset.retain_manual_regions();
        preset
    }

    /// Ставит пресет на этот клип. Возвращает, чего не нашлось (удалённые баннеры, стоки, шрифты).
    pub fn apply_preset(&mut self, p: &Preset) -> Vec<String> {
        self.apply_preset_with_audio(p, true)
    }

    pub(crate) fn apply_preset_with_audio(&mut self, p: &Preset, audio: bool) -> Vec<String> {
        let missing = self.apply_preset_settings(p, audio);
        // Batch jobs can verify legacy presets before building the export.
        // Interactive previews get current track metadata from their decoder.
        for banner in &mut self.banners {
            if banner.video { banner.sound = ff::probe(&banner.path).2; }
        }
        missing
    }

    pub(crate) fn apply_preset_in_editor(&mut self, p: &Preset) -> Vec<String> {
        self.apply_preset_settings(p, true)
    }

    fn apply_preset_settings(&mut self, p: &Preset, audio: bool) -> Vec<String> {
        use studio::keys::Target;
        let cleaned;
        let p = if p.blurs.iter().any(|area| area.auto) || p.texts.iter().any(|t| t.chat.is_some()) {
            cleaned = {
                let mut copy = p.clone();
                copy.retain_manual_regions();
                copy
            };
            &cleaned
        } else { p };
        let mut miss = vec![];
        self.output = p.output;
        self.edges = p.edges;
        let vertical = self.mode == "frame" && self.size.1 > self.size.0;
        if !(vertical && p.mode != "frame") || matches!(p.mode.as_str(),"fill"|"wide") {
            self.mode = p.mode.clone();
        }
        self.scenes.clear();
        self.portrait = None;
        self.scene=0;
        if (1..=4).contains(&p.rects.len()) {
            self.center_stack = p.center_stack;
            self.rects = p.rects.clone();
            self.active = 0;
        }
        self.crop = p.crop;
        self.alternate_crop = p.alternate_crop;
        self.shape = p.shape;
        self.fill_x = p.fill_x;
        self.placements = p.placements;
        self.sdvg = p.sdvg;
        self.sdvg_top = p.sdvg_top;
        self.sdvg_h = if p.sdvg_h == 0 { SDVG_H } else { p.sdvg_h };
        self.sdvg_pan = p.sdvg_pan;
        if let Some(st) = &p.stock {
            if Path::new(st).is_file() {
                self.stock = Some(st.clone());
            } else {
                miss.push(crate::tf!("фоновое видео {}",Path::new(st).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()));
            }
        }
        // без файла фоновое видео не включается: иначе размер клипа и цепочка для сохранения расходятся
        self.sdvg = p.sdvg && self.stock.is_some();
        self.load_scenes(&p.scenes);
        let fonts = paint::available();
        if let Some(sub) = &p.sub {
            self.sub = sub.clone();
            if !fonts.contains(&self.sub.font) {
                miss.push(crate::tf!("шрифт {}", self.sub.font));
                self.sub.font = fonts.first().cloned().unwrap_or_default();
            }
        }
        // Keep the destination's messages, including their local animation and
        // front-to-back order. Load template keys before appending these layers
        // so even a stale label index in an older preset cannot target a chat.
        let old_order = if self.texts.iter().any(|t| t.chat.is_some()) {
            self.video_tracks()
        } else {
            Vec::new()
        };
        let mut own_chats = Vec::new();
        let mut chat_map = vec![None; self.texts.len()];
        for (i, text) in self.texts.drain(..).enumerate() {
            if text.chat.is_some() {
                chat_map[i] = Some(p.texts.len() + own_chats.len());
                own_chats.push(text);
            }
        }
        self.texts.clone_from(&p.texts);
        // Preserve the destination clip's detections and associated curves.
        // Rechecking is required after a template can change frame geometry.
        let mut own_regions = Vec::new();
        let mut own_map = vec![None; self.blurs.len()];
        for (i, mut area) in self.blurs.drain(..).enumerate() {
            if area.auto {
                own_map[i] = Some(p.blurs.len() + own_regions.len());
                area.review = true;
                own_regions.push(area);
            }
        }
        let own_keys: Vec<_> = self.studio.tracks.iter().filter_map(|t| {
            let target = match t.target {
                Target::Blur(i) => Target::Blur((*own_map.get(i)?)?),
                Target::Label(i) => Target::Label((*chat_map.get(i)?)?),
                _ => return None,
            };
            let mut curve = t.clone();
            curve.target = target;
            Some(curve)
        }).collect();
        self.blurs.clone_from(&p.blurs);
        self.visual_coverage = None;
        self.look = p.look.clone();
        for t in &mut self.texts {
            if !fonts.contains(&t.font) {
                miss.push(crate::tf!("шрифт {}", t.font));
                t.font = fonts.first().cloned().unwrap_or_default();
            }
        }
        let span = self.span();
        self.banners.clear();
        let mut indices = vec![None; p.banners.len()];
        for (i, source) in p.banners.iter().enumerate() {
            if !Path::new(&source.path).is_file() { continue; }
            indices[i] = Some(self.banners.len());
            let mut b = source.clone();
            b.t = b.t.min((span - 0.5).max(0.0));
            b.sound &= b.video;
            self.banners.push(b);
        }
        self.load_studio_keys(p,&indices);
        self.blurs.extend(own_regions);
        self.studio.tracks.extend(own_keys);
        self.track_order = p.track_order.iter().filter_map(|&track| match track {
            VideoTrack::Banner(i) => indices.get(i).copied().flatten().map(VideoTrack::Banner),
            other => Some(other),
        }).collect();
        if !own_chats.is_empty() {
            // Reinsert into the old slots where possible. If the replacement
            // has fewer layers, the remaining groups stack in the same order.
            let mut order = self.video_tracks();
            for (slot, track) in old_order.into_iter().enumerate() {
                if let VideoTrack::Text(i) = track && let Some(j) = chat_map[i] {
                    order.insert(slot.min(order.len()), VideoTrack::Text(j));
                }
            }
            self.texts.extend(own_chats);
            self.track_order = order;
        }
        if self.banners.len() < p.banners.len() {
            miss.push(crate::t("часть медиа").into());
        }
        if audio {
            // Before 1.1 zero also represented a missing setting. New templates
            // serialize their duration and can explicitly request mute.
            self.volume = if p.template_duration <= 0. && p.volume <= 0. {
                1.
            } else {
                p.volume.clamp(0., 3.)
            };
            if p.template_duration > 0. {
                self.improve_audio = p.template_voice;
                match p.template_music.as_ref() {
                    Some(track) if !Path::new(&track.path).is_file() => {
                        miss.push(crate::t("аудиодорожка шаблона").into());
                    }
                    track => self.music = track.cloned(),
                }
            }
        }
        self.layer = None;
        self.refit();
        miss.dedup();
        miss
    }

    // ---------- СДВГ ----------

    /// Где СДВГ-видео на результате высотой H: (y0, y1).
    pub fn sdvg_box(&self, h: f32) -> (f32, f32) {
        let sh = h * self.stock_height() as f32 / 1920.0;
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
        self.regions_for(w,h,&self.rects)
    }

    /// The rendered preview follows source time without writing back into
    /// the selectable, editable camera keyframes.
    pub fn regions_at(&self, w:f32, h:f32, source_at:f64) -> Vec<([f32;4], Src)> {
        let geometry=self.scene_geometry(self.scene_at(source_at));
        let shot=geometry.as_ref().unwrap_or(self);
        let regions=if shot.mode == "split" {
            let rects=self.preview_scene(source_at);
            shot.regions_for(w,h,&rects)
        } else {
            shot.regions(w,h)
        };
        if self.studio.needs_frames(){self.studio_regions(w,h,source_at,regions)}else{regions}
    }

    fn regions_for(&self, w:f32, h:f32, rects:&[FrameRect]) -> Vec<([f32;4], Src)> {
        let mut layers = self.frame_layers(w, h, rects);
        self.edges.apply(&mut layers);
        layers
    }

    fn frame_layers(&self, w:f32, h:f32, rects:&[FrameRect]) -> Vec<([f32;4], Src)> {
        let mut out = vec![];
        let (mut top, mut mh) = (0.0, h);
        if self.has_sdvg() {
            let (y0, y1) = self.sdvg_box(h);
            mh = h - (y1 - y0);
            top = if self.sdvg_top { y1 } else { 0.0 };
            let src = if self.stock.is_some() { Src::Stock(self.stock_uv(w, y1 - y0)) } else { Src::Black };
            out.push(([0.0, y0, w, y1], src));
        }
        let f = |r: Rect4| {
            // A fractional source pixel can be many pixels on the portrait
            // canvas. Sample the exact crop used by FFmpeg, leaving the pan
            // control, full-frame sources and animated split regions intact.
            if self.mode == "fill" && r != [0., 0., 1., 1.] {
                let [x, y, cw, ch] = self.crop_pixels(r);
                let (w, h) = (self.size.0.max(2) as f32, self.size.1.max(2) as f32);
                [x as f32 / w, y as f32 / h, (x + cw) as f32 / w, (y + ch) as f32 / h]
            } else {
                r.map(|v| v as f32)
            }
        };
        if let Some(((cw,ch),crop,[x,y,right,bottom]))=self.single_layout(){
            let (sx,sy)=(w/cw as f32,mh/ch as f32);
            let bg=if matches!(self.mode.as_str(),"fit"|"wide"){Src::Blur}
                else if self.shape!=FrameShape::Rect {Src::Mirror(f(crop))}else{Src::Black};
            out.push(([0.,top,w,top+mh],bg));
            out.push(([x as f32*sx,top+y as f32*sy,right as f32*sx,top+bottom as f32*sy],Src::Frame(f(crop))));
            return out;
        }
        match self.mode.as_str() {
            "fill" | "crop" => {
                if self.shape != FrameShape::Rect {
                    out.push(([0.0, top, w, top + mh], Src::Mirror(f(self.fill_rect()))));
                }
                out.push(([0.0, top, w, top + mh], Src::Frame(f(self.fill_rect()))));
            }
            "split" => {
                if rects.is_empty() { return out; }
                if rects.iter().any(|r| r.placement.is_some()) {
                    let panels=self.output_panels(rects,self.main_h());
                    let sy=mh/self.main_h() as f32;
                    let sx=w/1080.;
                    let mut y=0;
                    for (i,panel) in panels.iter().enumerate() {
                        out.push(([0.,top+y as f32*sy,w,top+(y+panel.slot) as f32*sy],Src::Backdrop(i,f(rects[i].rect))));
                        y+=panel.slot;
                    }
                    for (panel,r) in panels.iter().zip(rects) {
                        let [x,y,right,bottom]=panel.bounds;
                        out.push(([x as f32*sx,top+y as f32*sy,right as f32*sx,top+bottom as f32*sy],Src::Frame(f(r.rect))));
                    }
                    return out;
                }
                if let Some(panels)=self.centered_panels(rects,self.main_h()) {
                    let unit=mh/self.main_h() as f32;
                    let mut y=top;
                    for (i,(r,(fw,fh,slot))) in rects.iter().zip(panels).enumerate() {
                        let x0=w*(1080-fw) as f32/2160.;
                        let y0=if i==0 {y+unit*(slot-fh) as f32} else {y};
                        let end=y+unit*slot as f32;
                        if fw<1080 || fh<slot || r.shape!=FrameShape::Rect {
                            out.push(([0.,y,w,end],Src::Mirror(f(r.rect))));
                        }
                        out.push(([x0,y0,w-x0,y0+unit*fh as f32],Src::Frame(f(r.rect))));
                        y=end;
                    }
                    return out;
                }
                let hs = Self::rect_heights(rects,self.main_h());
                let total: u32 = hs.iter().sum();
                let mut y = top;
                let last = rects.len() - 1;
                for (idx, (r, hh)) in rects.iter().zip(hs).enumerate() {
                    let part = mh * hh as f32 / total as f32;
                    if r.free {
                        // область целиком, по краям её же размытое зеркало
                        let pw = (r.rect[2] - r.rect[0]) as f32 * self.size.0 as f32;
                        let ph = (r.rect[3] - r.rect[1]) as f32 * self.size.1 as f32;
                        let k = (w / pw.max(1.0)).min(part / ph.max(1.0));
                        let (fw, fh) = (pw * k, ph * k);
                        let fh = r.shape.mask_aspect().map_or(fh, |a|fh.min(fw/a));
                        out.push(([0.0, y, w, y + part], Src::Mirror(f(r.rect))));
                        // область прижата к соседней части (камера сверху – вниз, к игре; нижняя – вверх),
                        // размытое заполнение остаётся только с дальней стороны
                        let y0 = if last==0 {y+(part-fh)*0.5} else if idx < last { y + part - fh } else { y };
                        let x0 = (w - fw) / 2.0;
                        out.push(([x0, y0, x0 + fw, y0 + fh], Src::Frame(f(r.rect))));
                    } else {
                        if r.shape != FrameShape::Rect {
                            out.push(([0.0, y, w, y + part], Src::Mirror(f(r.rect))));
                        }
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
                out.push(([0.0, top, w, top + mh], if matches!(self.mode.as_str(),"fit"|"wide") { Src::Blur }
                    else if self.shape != FrameShape::Rect { Src::Mirror(f(c)) } else { Src::Black }));
                let (x0, y0) = ((w - fw) / 2.0, top + (mh - fh) / 2.0);
                out.push(([x0, y0, x0 + fw, y0 + fh], Src::Frame(f(c))));
            }
        }
        out
    }

    // ---------- сборка для ffmpeg ----------

    /// Где сглаживать кожу: рамка «Камера» (или первая) в виде «Вебка + игра», иначе видимая часть кадра.
    pub fn skin_rect(&self) -> Rect4 {
        match self.mode.as_str() {
            "split" => self.rects.iter().find(|r| r.name.to_lowercase().contains("камер")).or(self.rects.first()).map(|r| r.rect).unwrap_or([0.0, 0.0, 1.0, 1.0]),
            "fill" | "crop" => self.fill_rect(),
            _ => self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]),
        }
    }

}

// Строки FFmpeg могут содержать локальные пути, URL с токенами и текст субтитров.
#[test]
fn detect_export_allocation_failure() {
    assert!(ff::memory_error(Some(-12), b""));
    assert!(ff::memory_error(Some(1), b"Cannot allocate memory"));
    assert!(!ff::memory_error(Some(1), b"encoder not found"));
    assert!(!ff::memory_error(Some(1), b"No space left on device"));
}

pub(crate) fn graph_option_unsupported(option: &str, stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr);
    let name = option.trim_start_matches('-');
    text.lines().any(|line| {
        (line.contains("Unrecognized option") || line.contains("Option not found"))
            && (line.contains(&format!("'{name}'")) || line.contains(&format!("'{option}'")))
    })
}

#[test]
fn graph_option_retry_does_not_demote_hardware_for_unrelated_errors() {
    assert!(graph_option_unsupported("-/filter_complex", b"Unrecognized option '/filter_complex'.\nError splitting the argument list: Option not found"));
    assert!(!graph_option_unsupported("-/filter_complex", b"Unrecognized option 'preset'.\nError splitting the argument list: Option not found"));
    assert!(!graph_option_unsupported("-filter_complex_script", b"Cannot open filter_complex_script: Permission denied"));
}

fn export_error(stderr: &[u8]) -> String {
    let s = String::from_utf8_lossy(stderr).to_lowercase();
    if s.contains("no space left") || s.contains("disk full") || s.contains("нет места") {
        crate::t("на диске нет места. Освободи место в папке экспорта и на системном диске.")
    } else if s.contains("permission denied") || s.contains("access is denied") {
        crate::t("файл занят или закрыт для записи. Закрой его в другой программе и проверь права на папку.")
    } else if s.contains("file name too long") || s.contains("filename too long") || s.contains("os error 206") {
        crate::t("путь слишком длинный. Выбери папку экспорта ближе к корню диска.")
    } else if s.contains("no such file") || s.contains("error opening input") {
        crate::t("не удалось открыть исходник или добавленные медиа. Проверь их в папке проекта.")
    } else if s.contains("ffmpeg не запустился") {
        crate::t("не удалось запустить обработку видео. Проверь установку FFmpeg.")
    } else if s.contains("invalid data found") || s.contains("moov atom not found") {
        crate::t("исходник или добавленное видео повреждено. Проверь воспроизведение файла.")
    } else if s.contains("filter") {
        crate::t("не удалось применить эффекты. Проверь добавленные медиа и повтори экспорт.")
    } else {
        crate::t("видео не удалось обработать. Проверь исходник и свободное место на диске.")
    }.to_owned()
}

#[cfg(test)]
mod range_tests;

#[test]
fn applying_a_preset_keeps_only_the_clips_own_chat_layers_and_curves() {
    use crate::chat_lines::{ChatGroup, ChatLine};
    use studio::keys::{Curve, Key, Param, Target, Track};
    use VideoTrack::{Subs, Text as Row};

    fn label(name: &str, chat: bool) -> Text {
        let mut t = Text {
            chat: None, text: name.into(), font: "Segoe UI Bold".into(), size: 52.,
            color: "#ffffff".into(), x: 0.4, y: 0.7, anim: no_anim(), out: no_anim(),
            at: 2., length: Some(3.),
        };
        if chat {
            let mut group = ChatGroup::default();
            let mut line = ChatLine::new(2., "Guest", name, Some([41, 52, 63])).unwrap();
            line.manual = name == "own-2";
            assert!(group.push(&mut t.at, 2., line));
            t.length = Some(group.length());
            t.chat = Some(group);
        }
        t
    }
    let curve = |index, value| Track {
        target: Target::Label(index),
        param: Param::Opacity,
        keys: vec![Key { at: 1.25, value, curve: Curve::Hold }],
    };
    let mut edit = Edit {
        b: 10., dur: 10.,
        texts: vec![label("old", false), label("own-1", true), label("old-2", false), label("own-2", true)],
        track_order: vec![Row(1), Subs, Row(3), Row(2), Row(0)],
        ..Default::default()
    };
    edit.studio.tracks = vec![curve(0, 10.), curve(1, 21.), curve(3, 43.)];
    let first = edit.texts[1].chat.clone();
    let second = edit.texts[3].chat.clone();
    let mut preset = edit.to_preset("template");
    // Simulate an older template with a foreign chat and an orphan label key.
    preset.texts = vec![label("foreign", true), label("new", false)];
    preset.track_order = vec![Row(0), Subs, Row(1), Row(2)];
    preset.studio.tracks = vec![curve(0, 90.), curve(1, 60.), curve(2, 80.)];
    for _ in 0..2 {
        edit.apply_preset_in_editor(&preset);
        assert_eq!(edit.texts.len(), 3);
        assert_eq!(edit.texts[0].text, "new");
        assert_eq!(edit.texts[1].chat, first);
        assert_eq!(edit.texts[2].chat, second);
        assert_eq!(edit.video_tracks(), [Row(1), Subs, Row(2), Row(0)]);
        assert_eq!(edit.studio.tracks, [curve(0, 60.), curve(1, 21.), curve(2, 43.)]);
    }
    let exported = edit.to_preset("clean");
    assert_eq!(exported.texts.len(), 1);
    assert_eq!(exported.studio.tracks, [curve(0, 60.)]);
    assert_eq!(exported.track_order, [Subs, Row(0)]);
}

#[test]
fn text_overlay_distinguishes_hidden_from_failed_preparation() {
    let mut edit = Edit { b: 2., ..Default::default() };
    let hidden = std::env::temp_dir().join(format!("fc-overlay-no-parent-{:016x}", rand::random::<u64>()));
    edit.texts.push(Text { chat: None, text: "Test".into(), font: String::new(), size: 14., color: "#ffffff".into(), x:0.5,y:0.5,
        anim:no_anim(), out:no_anim(), at:4.0, length:None });
    assert!(matches!(edit.text_frames(&hidden,32,32,2.,&|a|a,&[0]),Ok(None)));
    edit.texts[0].at = 0.0;
    assert!(edit.text_frames(&hidden,32,32,2.,&|a|a,&[0]).is_err());
}
