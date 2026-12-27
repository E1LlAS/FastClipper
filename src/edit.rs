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

mod text_layout;
mod caption_timing;
mod caption_censor;
mod blur_sequence;
mod acceleration;
pub(crate) mod audio_tools;
pub(crate) mod clip_review;
mod scenes;
mod framing;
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
pub const MODES: &[(&str, &str)] = &[("На весь экран", "fill"), ("Вебка + игра", "split"), ("С размытым фоном", "fit"), ("Вырезать область", "crop")];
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
        "fill" => "Кадр 9:16 вырезается из ролика без полос. Кликни или тяни по ролику, чтобы сдвинуть рамку, или тяни картинку прямо на «Что получится».",
        "crop" => "Выдели нужную область на исходнике. Рамка сохранит размер вертикального видео.",
        "split" => "Области ролика встают друг под другом: вебка сверху, игра снизу. Выбери рамку и выдели её на ролике, углы тянутся мышью.",
        "wide" => "Горизонтальный клип 1920 × 1080. В кадре весь ролик или выбранная область. По краям размытый фон.",
        "fit" => "Ролик целиком по центру, по краям размытый фон. Можно выделить область мышью. На «Что получится» колесо мыши приближает ролик, мышью его можно двигать.",
        _ => "Размер видео задаёт выделенная область. Справа можно двигать картинку и менять масштаб.",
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
    fn shaped_graph(self, src: &str, tag: &str, canvas: (u32,u32), fit: Option<(u32,u32)>, mirror: bool, x: &str, y: &str, exact: Option<(u32,u32)>) -> String {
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
        let flip = if mirror { "hflip," } else { "" };
        // Как в предпросмотре, поверх зеркального фона овала и круга 14 % чёрного.
        let shade=if self.dim_backdrop() {"drawbox=color=black@0.14:t=fill,"} else {""};
        let (bw,bh) = (even(w as f64 / 4.0).max(32), even(h as f64 / 4.0).max(32));
        format!("{src}split[sa{tag}][sb{tag}];\
            [sa{tag}]scale={bw}:{bh}:force_original_aspect_ratio=increase,crop={bw}:{bh},{flip}boxblur=6:2,eq=brightness=-0.08,{shade}scale={w}:{h}:flags=bilinear[bg{tag}];\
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
        for px in rgba.chunks_exact_mut(4) {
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
    #[serde(default,skip_serializing_if="studio::Studio::empty")]
    pub(crate) studio: studio::Studio,
    pub output: crate::export_queue::Options,
    pub template_duration: f64,
    pub template_music: Option<Music>,
    pub template_voice: bool,
    pub name: String,
    pub mode: String,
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

    /// Высота основной части клипа: вся высота или без СДВГ-видео.
    pub fn main_h(&self) -> u32 {
        if self.has_sdvg() { 1920 - self.sdvg_h } else { 1920 }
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

    /// Ставит найденную раскладку. Вебка на весь кадр – «С размытым фоном». Вебка рядом с игрой – «Вебка + игра»:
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
                rest.sort_by(|a, b| area(&self.rects[*a].rect).partial_cmp(&area(&self.rects[*b].rect)).unwrap());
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
        let p = if p.blurs.iter().any(|area| area.auto) {
            cleaned = {
                let mut copy = p.clone();
                copy.retain_manual_regions();
                copy
            };
            &cleaned
        } else { p };
        let mut miss = vec![];
        self.output = p.output;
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
                miss.push(format!("фоновое видео {}",Path::new(st).file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()));
            }
        }
        // без файла фоновое видео не включается: иначе размер клипа и цепочка для сохранения расходятся
        self.sdvg = p.sdvg && self.stock.is_some();
        self.load_scenes(&p.scenes);
        let fonts = paint::available();
        if let Some(sub) = &p.sub {
            self.sub = sub.clone();
            if !fonts.contains(&self.sub.font) {
                miss.push(format!("шрифт {}", self.sub.font));
                self.sub.font = fonts.first().cloned().unwrap_or_default();
            }
        }
        self.texts = p.texts.clone();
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
            let Target::Blur(i) = t.target else { return None };
            let mut curve = t.clone();
            curve.target = Target::Blur((*own_map.get(i)?)?);
            Some(curve)
        }).collect();
        self.blurs.clone_from(&p.blurs);
        self.visual_coverage = None;
        self.look = p.look.clone();
        for t in &mut self.texts {
            if !fonts.contains(&t.font) {
                miss.push(format!("шрифт {}", t.font));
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
        if self.banners.len() < p.banners.len() {
            miss.push("часть медиа".into());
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
                        miss.push("аудиодорожка шаблона".into());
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

    // ---------- надписи ----------

    /// Смежные дорожки надписей объединяем в один прозрачный кадр.
    fn text_layer(&self, ow: u32, oh: u32, texts: &[&Text], states: &[Option<TextSt>]) -> RgbaImage {
        let mut layer = RgbaImage::new(ow, oh);
        for (&t, st) in texts.iter().zip(states) {
            let Some(st) = st else { continue };
            let Some(mut im) = t.image(ow, oh, st.chars) else { continue };
            let (x, y, w, h) = t.placement((ow, oh), im.dimensions(), *st);
            if im.dimensions() != (w, h) {
                im = image::imageops::resize(&im, w, h, image::imageops::FilterType::Triangle);
            }
            if st.alpha < 0.995 {
                for px in im.pixels_mut() {
                    px[3] = (px[3] as f32 * st.alpha.max(0.0)).round() as u8;
                }
            }
            image::imageops::overlay(&mut layer, &im, x, y);
        }
        layer
    }

    /// Надписи для ffmpeg: кадры состояний и список «какой кадр сколько идёт». late переводит секунду отрезка во время клипа с остановками.
    fn text_frames(&self, work: &Path, ow: u32, oh: u32, total: f64, late: &dyn Fn(f64) -> f64, tracks: &[usize]) -> Result<Option<PathBuf>, String> {
        let Some(&group) = tracks.first() else { return Ok(None); };
        let texts: Vec<_> = tracks.iter().map(|&i| &self.texts[i]).collect();
        let frames = (total * 30.0).round().max(1.0) as i64;
        let windows: Vec<_> = texts.iter().map(|t| {
            let (start,end) = visible_interval(t.at,t.length,self.span())?;
            let (start,end) = (late(start),late(end).min(total));
            (start < end).then_some((start,end))
        }).collect();
        if windows.iter().all(Option::is_none) { return Ok(None); }
        let mut files: HashMap<Vec<Option<(i32, i32, i32, i32, i32)>>, String> = HashMap::new();
        let mut seq: Vec<(String, i64)> = vec![];
        for f in 0..frames {
            let tt = f as f64 / 30.0;
            let states: Vec<Option<TextSt>> = texts.iter().zip(&windows).enumerate().map(|(k,(t, window))| {
                let (start,end) = (*window)?;
                if tt + 1e-8 < start || tt + 1e-8 >= end { return None; }
                let elapsed=(tt-start).max(0.)+(-t.at).max(0.);
                t.state(elapsed,end-start+(-t.at).max(0.)).map(|st|self.studio.label(tracks[k],elapsed,st))
            }).collect();
            let key: Vec<Option<(i32, i32, i32, i32, i32)>> = states.iter().map(|s| s.map(|x| x.key())).collect();
            let path = match files.get(&key) {
                Some(p) => p.clone(),
                None => {
                    let path = work.join(format!("txt{group}_{}.png", files.len()));
                    self.text_layer(ow, oh, &texts, &states).save(&path).map_err(|e| format!("Не удалось сохранить слой надписей: {e}"))?;
                    let p = format!("txt{group}_{}.png", files.len());
                    files.insert(key, p.clone());
                    p
                }
            };
            match seq.last_mut() {
                Some(l) if l.0 == path => l.1 += 1,
                _ => seq.push((path, 1)),
            }
        }
        let list = work.join(format!("texts{group}.txt"));
        // Без явной частоты PNG получают шкалу 25 fps и могут сдвинуть
        // появление и исчезновение надписи на один кадр. Микросекунды
        // считаем от начала, чтобы не копить погрешность коротких кадров.
        let mut text = String::from("ffconcat version 1.0\n");
        let (mut count, mut prev_us) = (0_i64, 0_i64);
        for (p, n) in &seq {
            count += *n;
            let us = (count * 1_000_000 + 15) / 30;
            text += &format!("file '{p}'\noption framerate 30\nduration {:.6}\n", (us-prev_us) as f64 / 1e6);
            prev_us = us;
        }
        text += &format!("file '{}'\noption framerate 30\n", seq.last().ok_or("Не удалось собрать кадры надписей")?.0);
        std::fs::write(&list, text).map_err(|e| format!("Не удалось записать список кадров надписей. {}", crate::store::disk_hint(&e)))?;
        Ok(Some(list))
    }

    // ---------- субтитры ----------

    pub fn sub_text(&self, p: &Phrase) -> String {
        let text = self.caption_text(p);
        if self.sub.upper { text.to_uppercase() } else { text.into_owned() }
    }

    pub fn sub_at(&self, pos: f64) -> Option<&Phrase> {
        self.sub_index_at(pos).map(|i| &self.subs[i])
    }

    pub fn sub_strip_h(&self, w: u32) -> u32 {
        let extra=if self.sub.plate {2.*self.sub.pad_y as f32}else{0.};
        (((self.sub.size.clamp(8.,240.)*2.8+extra)*w as f32/1080.) as u32 /2*2+8).max(16)
    }

    /// Размер шрифта: как в настройке, но длинная фраза сжимается до ширины кадра.
    pub fn sub_px(&self, text: &str, w: u32) -> f32 {
        let Some(f) = paint::font(&self.sub.font) else { return 20.0 };
        let mut size = (self.sub.size * w as f32 / 1080.0).max(8.0);
        let pad=if self.sub.plate{self.sub.pad_x as f32*w as f32/1080.}else{0.};
        let space=(w as f32*0.94-2.*pad).max(1.);
        size*= (space/paint::width(&f,size,text).max(1.)).min(1.);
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
        let dur = (p.t1 - p.t0).max(f64::EPSILON);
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
        // An entrance effect can hide the entire cue if only one or two
        // samples exist. Keep word highlighting on its original clock.
        if p.t1 - p.t0 <= 2. / 30. && !sub_live_anim(anim) {
            return rest;
        }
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
            let k=w as f32/1080.;
            let px=self.sub.pad_x as f32*k;
            let py=self.sub.pad_y as f32*k;
            let [r,g,b]=paint::color(&self.sub.plate_color);
            let x0=left-px;let x1=left+total+px;
            let y0=basey-cap-py;let y1=basey+(-desc).min(base*0.25)+py;
            let radius=(self.sub.radius as f32*k).min(0.499*(x1-x0).min(y1-y0)).max(0.);
            paint::fill_rounded(&mut im,x0,y0,x1,y1,radius,Rgba([r,g,b,(2.55*self.sub.plate_alpha.min(100) as f32*alpha).round() as u8]));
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

    fn mapped_pauses(&self) -> Vec<(f64, f64)> {
        self.pauses().into_iter().map(|(t,d)| (self.cm(t),Self::frames(d))).collect()
    }

    fn mapped_with(&self, rel: f64, pauses: &[(f64, f64)]) -> f64 {
        let r = self.cm(rel.clamp(0., self.span().max(0.)));
        r + pauses.iter().filter(|(t,_)| *t < r).map(|(_,d)| *d).sum::<f64>()
    }

    /// Секунды от начала отрезка → время слоя после вырезок и остановок.
    /// Скорость применяется к уже собранному видео с его слоями.
    pub fn mapped_time(&self, rel: f64) -> f64 {
        self.mapped_with(rel, &self.mapped_pauses())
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
        (self.span() - self.cut_total() + self.stop_total()) / self.speed
    }

    // ---------- баннеры и остановки ----------

    /// Остановки клипа под баннеры: [(секунда отрезка, сколько стоим)], совпавшие склеены.
    pub fn pauses(&self) -> Vec<(f64, f64)> {
        self.pauses_except(None)
    }

    pub fn pauses_except(&self, skip: Option<usize>) -> Vec<(f64, f64)> {
        let span = self.span();
        let mut v: Vec<(f64, f64)> = self.banners.iter().enumerate()
            .filter(|(i,b)| Some(*i) != skip && b.pause && b.t < span && !self.cut_inside(b.t))
            .map(|(_,b)| (b.t,b.d)).collect();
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
            "fill" | "crop" => self.fill_rect(),
            _ => self.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]),
        }
    }

    fn crop_size(&self, r: Rect4) -> (u32,u32) {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let cw = (((r[2] - r[0]) * w) as u32 / 2 * 2).max(2);
        let ch = (((r[3] - r[1]) * h) as u32 / 2 * 2).max(2);
        (cw,ch)
    }

    fn crop_pixels(&self, r: Rect4) -> [u32; 4] {
        let (w, h) = self.size;
        let (cw,ch) = self.crop_size(r);
        let x = (r[0] * w as f64) as u32;
        let y = (r[1] * h as f64) as u32;
        if self.mode == "fill" {
            // Make the 4:2:0 alignment explicit even on RGB/4:4:4 input.
            [x.min(w.saturating_sub(cw)) & !1, y.min(h.saturating_sub(ch)) & !1, cw, ch]
        } else {
            [x, y, cw, ch]
        }
    }

    fn px(&self, r: Rect4) -> String {
        let [x, y, cw, ch] = self.crop_pixels(r);
        format!("crop={cw}:{ch}:{x}:{y}")
    }

    /// Цепочка фильтров ffmpeg и дополнительные входы (после клипа) в том же порядке.
    #[cfg(test)]
    fn graph(&self, work: &Path, imgs: &[Option<String>]) -> (String, Vec<String>, String) {
        self.try_graph(work, imgs).unwrap()
    }

    #[cfg(test)]
    pub(crate) fn try_graph(&self, work: &Path, banner_imgs: &[Option<String>]) -> Result<(String, Vec<String>, String), String> {
        self.try_graph_studio(work,banner_imgs,&std::sync::atomic::AtomicBool::new(false),&|_|{})
    }

    pub(crate) fn try_graph_studio(&self,work:&Path,banner_imgs:&[Option<String>],stop:&std::sync::atomic::AtomicBool,step:&dyn Fn(String))
        -> Result<(String,Vec<String>,String),String>{
        self.graph_layers(banner_imgs,studio::render::Export{work,stop,step,frames:&|_,_|{}},None)
    }

    fn layout_graph(&self, mh:u32) -> String {
        if let Some((canvas,crop,bounds))=self.single_layout() {
            self.placed_graph(canvas,crop,bounds)
        } else {match self.mode.as_str() {
            mode if mode != "split" && self.shape != FrameShape::Rect => {
                let crop = if matches!(mode,"fill"|"crop") { self.fill_rect() } else { self.crop.unwrap_or([0.,0.,1.,1.]) };
                let canvas = if matches!(mode,"frame"|"wide") { self.out_size() } else { (1080,mh) };
                let skin = self.look.skin_filter().map(|f| f + ",").unwrap_or_default();
                self.shape.shaped_graph(&format!("[0:v]{},{skin}", self.px(crop)), "m", canvas,
                    matches!(mode,"fit"|"wide").then(|| self.crop_size(crop)), !matches!(mode,"fit"|"wide"), "(W-w)/2", "(H-h)/2", None)
            }
            "fill" | "crop" => format!("[0:v]{},{}scale=1080:{mh}:flags=lanczos,setsar=1[m]", self.px(self.fill_rect()), self.look.skin_filter().map(|f| f + ",").unwrap_or_default()),
            "split" => self.scene_graph(mh),
            "fit" | "wide" => {
                let (width,mh)=if self.mode=="wide"{self.out_size()}else{(1080,mh)};
                let pre = self.crop.map(|c| format!("{},", self.px(c))).unwrap_or_default();
                format!(
                    "[0:v]{pre}{sk}split[a][b];[a]scale={small}:{q}:force_original_aspect_ratio=increase,crop={small}:{q},boxblur=6:2,scale={width}:{mh}:flags=bilinear,eq=brightness=-0.08[bg];[b]scale={width}:{mh}:force_original_aspect_ratio=decrease:flags=lanczos[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,setsar=1[m]",
                    small=width/4, q = mh / 4,
                    sk = self.look.skin_filter().map(|f| f + ",").unwrap_or_default()
                )
            }
            _ => {
                let pre = self.crop.map(|c| format!("{},", self.px(c))).unwrap_or_default();
                format!("[0:v]{pre}{}scale=trunc(iw/2)*2:trunc(ih/2)*2,setsar=1[m]", self.look.skin_filter().map(|f| f + ",").unwrap_or_default())
            }
        }}
    }

    fn graph_layers(&self,banner_imgs:&[Option<String>],studio:studio::render::Export<'_>, progress:Option<&Progress>) -> Result<(String, Vec<String>, String), String> {
        let work=studio.work;
        studio::check(studio.stop)?;
        let camera=if self.studio.needs_frames(){Some(studio.camera(self)?)}else{None};
        let mh = self.main_h();
        let mut inputs: Vec<String> = vec![];
        let mut chain = if camera.is_some(){"[0:v]null[m]".to_string()}
            else if self.portrait_canvas() && !self.scenes.is_empty() { self.scene_graph(mh) }
            else { self.layout_graph(mh) };
        // вырезка: кадры и звук вырезанных участков выбрасываются в самом начале, дальше вся цепочка
        // живёт во времени уже урезанного клипа, а секунды отрезка переводятся в него через cm
        let cuts = self.cuts();
        // полуоткрытый интервал с запасом на округление: between берёт обе границы, и на каждой вырезке
        // пропадал лишний кадр — картинка уезжала вперёд звука
        let between = |v: &[(f64, f64)]| v.iter().map(|(a, b)| format!("gte(t,{a:.3}-0.001)*lt(t,{b:.3}-0.001)")).collect::<Vec<_>>().join("+");
        if !cuts.is_empty() {
            chain = format!("[0:v]fps=30,select='not({})',setpts=N/(30*TB)[cv];{}", between(&cuts), chain.replace("[0:v]", "[cv]"));
        }
        if camera.is_none() && let Some(cf) = self.look.color_filter() {
            chain = format!("[0:v]{cf}[cc];{}", chain.replace("[0:v]", "[cc]"));
        }
        // После обрезки может остаться меньше 40 мс закрытого слова.
        // Экспорт и плеер должны обрабатывать даже такой короткий хвост одинаково.
        let replacement = if self.has_audio { crate::censor::filter(&self.ranges, 0.0, self.span()) } else { None };
        let mut abase = "[0:a]".to_string();
        if self.has_audio && (!cuts.is_empty() || replacement.is_some()) {
            // сначала глушим (время ещё исходное), потом вырезаем
            let mute = replacement.as_deref().unwrap_or("anull");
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
            chain += &format!(";[1:v]scale=1080:{sh}:force_original_aspect_ratio=increase,crop=1080:{sh}:(iw-1080)*{px:.3}:(ih-{sh})*{py:.3},setsar=1,fps=30[s];{order}vstack=inputs=2:shortest=1[ms]");
            inputs.extend(["-stream_loop".into(), "-1".into(), "-t".into(), format!("{:.6}", self.span() + 0.1), "-i".into(), stock.clone()]);
            cur = "ms".into();
        }
        if let Some(path)=camera{
            let idx=1+inputs.iter().filter(|v|*v=="-i").count();
            inputs.extend(["-i".into(),path.to_string_lossy().to_string()]);
            chain=chain.replace("[0:v]",&format!("[{idx}:v]"));
        }
        let (ow, oh) = self.out_size();
        let span = self.span();
        let span_out = span - self.cut_total();
        let pauses = self.mapped_pauses();
        let late_all = |rel: f64| self.mapped_with(rel,&pauses);
        let total = span_out + pauses.iter().map(|x| x.1).sum::<f64>();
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
                    if *t - prev < 0.000125 {
                        // При остановке на первом кадре или сразу после вырезки
                        // нет аудио до паузы. Пустой atrim лишает apad метки PTS.
                        // Одного обнулённого отсчёта хватает, чтобы сохранить формат.
                        chain += &format!(";[q{i}]atrim=end_sample=1,asetpts=PTS-STARTPTS,volume=0,apad=whole_dur={d:.6}[r{i}]");
                    } else {
                        chain += &format!(";[q{i}]atrim=start={prev:.6}:end={t:.6},asetpts=PTS-STARTPTS,apad=pad_dur={d:.6}[r{i}]");
                        prev = *t;
                    }
                }
                chain += &format!(";[q{n}]atrim=start={prev:.6},asetpts=PTS-STARTPTS[r{n}]");
                chain += &format!(";{}concat=n={}:v=0:a=1[aout]", (0..=n).map(|i| format!("[r{i}]")).collect::<String>(), n + 1);
                amap = "[aout]".into();
            }
        }
        // громкость клипа: тот же множитель, что слышен при просмотре
        if self.has_audio && (self.volume - 1.0).abs() > 0.01 && self.studio.track(AnimationTarget::Sound,AnimationParam::Volume).is_none() {
            let src = if amap == "0:a?" { "[0:a]".to_string() } else { amap.clone() };
            chain += &format!(";{src}volume={:.2}[avol]", self.volume.clamp(0.0, 3.0));
            amap = "[avol]".into();
        }
        let mut bsound: Vec<String> = vec![];
        let count_inputs = |v: &Vec<String>| v.iter().filter(|a| *a == "-i").count();
        // Рисуем от нижней дорожки к верхней. Файлы подключаются по мере
        // обхода, поэтому у видео и его звука всегда один и тот же индекс.
        let mut tracks = self.video_tracks().into_iter().rev().peekable();
        while let Some(track) = tracks.next() {
            match track {
                VideoTrack::Blur(i) => {
                    let area = &self.blurs[i];
                    if self.blurs.len()>16 && area.feather && area.strength==100. && ow>=64 && oh>=64 && self.studio.track(AnimationTarget::Blur(i),AnimationParam::Strength).is_none() {
                        let mut group=vec![i];
                        while let Some(&VideoTrack::Blur(j))=tracks.peek(){
                            if !self.blurs[j].feather || self.blurs[j].strength!=100. || self.studio.track(AnimationTarget::Blur(j),AnimationParam::Strength).is_some() {break}
                            group.push(j);
                            tracks.next();
                        }
                        let list = self.blur_sequence(work, &group, total, &late_all)
                            .map_err(|reason| format!("Не удалось подготовить размытие: {reason}"))?;
                        let idx=1+count_inputs(&inputs);
                        inputs.extend(["-f".into(),"concat".into(),"-safe".into(),"0".into(),"-i".into(),list.to_string_lossy().into()]);
                        let radius=(ow.min(oh)/18).max(1);
                        let chroma=radius/2;
                        chain+=&format!(";[{cur}]split[main{i}][copy{i}];[copy{i}]boxblur={radius}:2:{chroma}:2[soft{i}];[{idx}:v]fps=30,scale={ow}:{oh}:flags=bilinear,format=gray[alpha{i}];[soft{i}][alpha{i}]alphamerge[hidden{i}];[main{i}][hidden{i}]overlay=eof_action=pass[blurred{i}]");
                        cur=format!("blurred{i}");
                        continue;
                    }
                    let Some(([x,y,right,bottom],pad)) = area.patch(ow,oh) else { continue; };
                    let Some((a,b)) = visible_interval(area.at,area.length,span) else { continue; };
                    let (start,end) = (late_all(a),late_all(b));
                    if end <= start { continue; }
                    let (w,h) = (right-x,bottom-y);
                    let active = format!("gte(t,{start:.9}-0.0000001)*lt(t,{end:.9}-0.0000001)");
                    let blur=self.blur_filter(i,start,end,&active);
                    let mask = if pad > 0 {
                        let [l,t,r,d] = area.pixel_rect(ow,oh).unwrap();
                        let dx = format!("max(0,max({}-X-0.5,X+0.5-{}))",l-x,r-x);
                        let dy = format!("max(0,max({}-Y-0.5,Y+0.5-{}))",t-y,d-y);
                        // Only evaluate the static alpha plane once. alphamerge repeats it.
                        format!("[soft{i}];nullsrc=s={w}x{h},trim=end_frame=1,format=gray,geq=lum='127.5*(1+cos(PI*min(1,hypot({dx},{dy})/{pad})))'[mask{i}];[soft{i}][mask{i}]alphamerge")
                    } else {String::new()};
                    chain += &format!(
                        ";[{cur}]split=2[base{i}][roi{i}];[roi{i}]crop={w}:{h}:{x}:{y},\
                         {blur}{mask}[patch{i}];\
                         [base{i}][patch{i}]overlay=x={x}:y={y}:enable='{active}':eof_action=pass[blurred{i}]"
                    );
                    cur = format!("blurred{i}");
                }
                VideoTrack::Banner(k) => {
                    let bn = &self.banners[k];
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
                    let idx = 1 + count_inputs(&inputs);
                    let anim = bn.anim.as_str();
                    // «Выскакивает» у картинки — заранее посчитанные кадры: масштаб по времени ffmpeg в scale не берёт
                    let pop = anim == "Выскакивает" && !bn.video;
                    let same_out = bn.out != "Растворяется" && bn.out != "Без анимации";
                    let pop_list = if pop { Self::pop_frames(work, k, img, bw as u32, bh as u32, bn.d, same_out) } else { None };
                    if bn.video {
                        if let Some(decoder) = ff::webm_decoder(&bn.path) {
                            inputs.extend(["-c:v".into(), decoder.into()]);
                        }
                        inputs.extend(["-t".into(), format!("{:.6}", bn.d + 0.1), "-i".into(), bn.path.clone()]);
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
                    let lin_in = format!("min(1,max(0,(t-{t0:.9})/{SLIDE}))");
                    let lin = if same_out { format!("min({lin_in},min(1,max(0,({t1:.9}-t)/{SLIDE})))") } else { lin_in };
                    let out = format!("(1-pow(1-{lin},3))");
                    let (xe, ye) = match anim {
                        "Выезжает сверху" => (format!("{x}"), format!("{y}-({y}+{bh})*(1-{out})")),
                        "Выезжает сбоку" => (format!("{x}+({ow}-{x})*(1-{out})"), format!("{y}")),
                        "Проявляется" | "Выскакивает" | "Без анимации" => (format!("{x}"), format!("{y}")),
                        _ => (format!("{x}"), format!("{y}+({oh}-{y})*(1-{out})")),
                    };
                    let slide=(anim=="Выезжает сбоку",matches!(anim,"Выезжает сверху"|"Выезжает снизу"),out.as_str());
                    let (xe,ye)=self.studio.banner_expr(k,t0,(ow,oh),xe,ye,slide);
                    let fades_in = anim == "Проявляется" || (anim == "Выскакивает" && pop_list.is_none());
                    let mut fade = if fades_in { format!(",fade=t=in:st={t0:.9}:d={SLIDE}:alpha=1") } else { String::new() };
                    if bn.out == "Растворяется" || (same_out && fades_in) {
                        fade += &format!(",fade=t=out:st={:.2}:d={SLIDE}:alpha=1", (t1 - SLIDE).max(t0));
                    }
                    // Размываем уже собранный нижний план, пока идёт этот баннер.
                    // Интервал [t0,t1) общий с overlay, включая смежные остановки.
                    let active = format!("gte(t,{t0:.9}-0.0000001)*lt(t,{t1:.9}-0.0000001)");
                    if bn.pause && bn.blur {
                        chain += &format!(";[{cur}]boxblur=luma_radius='min(26,min(w,h)/2)':luma_power=2:chroma_radius='min(13,min(cw,ch)/2)':chroma_power=2:enable='{active}'[fog{k}]");
                        cur = format!("fog{k}");
                    }
                    let key = bn.chroma.map(|c| c.filter(k)).unwrap_or_default();
                    let fps = if pop_list.is_some() { "fps=30," } else { "" };
                    chain += &format!(
                        ";[{idx}:v]{fps}scale={bw}:{bh},format=rgba,{key}settb=AVTB,setpts=PTS-STARTPTS+floor({t0:.9}/TB){fade}[bn{k}];[{cur}][bn{k}]overlay=x='{xe}':y='{ye}':eof_action=pass:eval=frame:enable='{active}'[l{k}]"
                    );
                    cur = format!("l{k}");
                }
                VideoTrack::Text(i) => {
                    let mut group = vec![i];
                    while let Some(&VideoTrack::Text(j)) = tracks.peek() {
                        group.push(j);
                        tracks.next();
                    }
                    if let Some(list) = self.text_frames(work, ow, oh, total, &late_all, &group)? {
                        let idx = 1 + count_inputs(&inputs);
                        inputs.extend(["-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), list.to_string_lossy().into()]);
                        chain += &format!(";[{idx}:v]fps=30,format=rgba[tx{i}];[{cur}][tx{i}]overlay=0:0:eof_action=pass:format=auto[tv{i}]");
                        cur = format!("tv{i}");
                    }
                }
                VideoTrack::Subs => {
                    // субтитры: готовые картинки одной дорожкой
                    if !self.subs.is_empty() {
                        if let Some(meter) = progress { meter.begin(Stage::Captions); }
                        let list = self.sub_frames(work, ow, total, &late_all, &|done, count| {
                            studio::check(studio.stop)?;
                            if let Some(meter) = progress { meter.frames(done, count); }
                            Ok(())
                        })?;
                        if let Some(meter) = progress {
                            meter.begin(if self.studio.privacy.areas.is_empty() { Stage::Prepare } else { Stage::Assemble });
                        }
                        if let Some(list) = list {
                            let sh = self.sub_strip_h(ow) as i64;
                            let sy = ((self.sub.y * oh as f64) as i64 - sh / 2).clamp(0, (oh as i64 - sh).max(0));
                            let idx = 1 + count_inputs(&inputs);
                            inputs.extend(["-f".into(), "concat".into(), "-safe".into(), "0".into(), "-i".into(), list.to_string_lossy().into()]);
                            chain += &format!(";[{idx}:v]fps=30,format=rgba[sbt];[{cur}][sbt]overlay=0:{sy}:eof_action=pass:format=auto[sv]");
                            cur = "sv".into();
                        }
                    }
                }
            }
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
        // своё аудио: идёт по кругу до конца клипа, начинается со своей секунды, подмешивается к звуку клипа
        // файл могли подменить другим без звука: проверяем ещё раз, иначе ffmpeg упадёт с непонятной ошибкой
        if let Some(m) = self.music.as_ref().filter(|m| m.vol > 0.005 && Path::new(&m.path).is_file() && ff::probe(&m.path).2) {
            let at = late_all(m.at.clamp(0.0, span));
            let end = m.length.map_or(total, |d| late_all((m.at+d).min(span))).min(total);
            if at < total - 0.1 {
                let idx = 1 + count_inputs(&inputs);
                if m.repeat {
                    inputs.extend(["-stream_loop".into(), "-1".into(), "-t".into(), format!("{:.6}", m.from.max(0.) + end - at + 0.1)]);
                }
                inputs.extend(["-i".into(), m.path.clone()]);
                chain += &format!(
                    ";[{idx}:a]atrim=start={:.2},asetpts=PTS-STARTPTS,volume={:.2},adelay={}:all=1,atrim=0:{end:.2}[mus]",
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
        studio.privacy(self,total,&mut chain,&mut inputs,&mut cur)?;
        if (self.speed - 1.0).abs() > 0.001 {
            chain += &format!(";[{cur}]settb=AVTB,setpts=(PTS-STARTPTS)/{:.4}[speedv]", self.speed);
            cur = "speedv".into();
            let aud = if amap == "0:a?" { self.has_audio.then_some("[0:a]") } else { Some(amap.as_str()) };
            if let Some(aud) = aud {
                chain += &format!(";{aud}{}[speeda]", ff::tempo_filter(self.speed));
                amap = "[speeda]".into();
            }
        }
        // Align the output grid to the clip clock. Otherwise a fractional
        // source frame after -ss can shift an entire recovered section.
        chain += &format!(";[{cur}]fps=30:start_time=0,format=yuv420p[v]");
        // Здесь уже собраны все ветки, включая музыку, ускорение и цензуру.
        // Выбор относится только к исходному файлу, индекс 0.
        if let Some(track) = self.audio_track.filter(|_| self.has_audio) {
            chain = chain.replace("[0:a]", &format!("[0:a:{track}]"));
            if amap == "0:a?" { amap = format!("0:a:{track}"); }
        }
        if self.has_audio && self.improve_audio {
            let input = self.audio_track.map_or_else(|| "[0:a]".to_string(), |t| format!("[0:a:{t}]"));
            if chain.contains(&input) {
                chain = format!("{input}{}[cleanvoice];{}", audio_tools::ENHANCE, chain.replace(&input, "[cleanvoice]"));
            } else {
                chain += &format!(";{input}{}[cleanvoice]", audio_tools::ENHANCE);
                amap = "[cleanvoice]".into();
            }
        }
        self.studio_audio(&mut chain,&mut amap)?;
        Ok((chain, inputs, amap))
    }

    /// Субтитры для ffmpeg: картинки состояний и список «какая картинка сколько кадров идёт».
    fn sub_frames(&self, work: &Path, ow: u32, total: f64, late: &dyn Fn(f64) -> f64,
                  report: &dyn Fn(u32, u32) -> Result<(), String>) -> Result<Option<PathBuf>, String> {
        let frames = (total * 30.0).round().max(1.0) as i64;
        let items = self.caption_runs(total, frames, late);
        if items.is_empty() {
            return Ok(None);
        }
        if paint::available().is_empty() { return Err("Не найден шрифт для субтитров.".into()); }
        let (cuts, pauses) = (self.cuts(), self.mapped_pauses());
        let mut seq: Vec<(String, i64)> = vec![];
        // Each phrase has a small set of distinct animation states. Keep only
        // those in the active phrase instead of scanning all prior frames.
        let mut files = std::collections::HashMap::<_, String>::new();
        let mut next_file = 0usize;
        let count = items.iter().map(|run| run.end - run.start).sum::<i64>().min(i64::from(u32::MAX)) as u32;
        let mut rendered = 0u32;
        report(0, count)?;
        let empty = work.join("sub_empty.png");
        RgbaImage::new(ow, self.sub_strip_h(ow)).save(&empty).map_err(|e| format!("Не удалось подготовить слой субтитров: {e}"))?;
        let put = |seq: &mut Vec<(String, i64)>, p: &str, n: i64| {
            if n > 0 {
                match seq.last_mut() {
                    Some(l) if l.0 == p => l.1 += n,
                    _ => seq.push((p.to_string(), n)),
                }
            }
        };
        let mut cur = 0i64;
        for caption_timing::Run { start: f0, end: f1, index: pi } in items {
            put(&mut seq, &empty.to_string_lossy(), f0 - cur);
            let p = &self.subs[pi];
            files.clear();
            for f in f0..f1 {
                // Resume a covered cue at its original age, including across
                // a trim, a cut or a frozen video frame during a banner.
                let source = studio::render::original_time(f as f64 / 30., self.a, &cuts, &pauses);
                let mut st = self.sub_state(p, Some((source - p.t0).max(0.)));
                if f1 - f0 == 1 && (st.alpha == 0. || st.chars == 0) {
                    st = self.sub_state(p, None);
                }
                let path = match files.entry(st.key()) {
                    std::collections::hash_map::Entry::Occupied(x) => x.into_mut(),
                    std::collections::hash_map::Entry::Vacant(x) => {
                        let path = work.join(format!("sub{next_file}.png"));
                        next_file += 1;
                        self.sub_image(p, ow, st).save(&path).map_err(|e| format!("Не удалось сохранить кадр субтитров: {e}"))?;
                        x.insert(path.to_string_lossy().into_owned())
                    }
                };
                put(&mut seq, path, 1);
                rendered = rendered.saturating_add(1);
                report(rendered, count)?;
            }
            cur = f1;
        }
        put(&mut seq, &empty.to_string_lossy(), frames - cur);
        let list = work.join("subs.txt");
        let mut text = String::from("ffconcat version 1.0\n");
        // PNG streams otherwise default to 25 fps. Derive durations from
        // absolute frame boundaries so single-frame cues cannot drift away.
        let (mut count, mut prev_us) = (0_i64, 0_i64);
        for (p, n) in &seq {
            let name = Path::new(p).file_name().ok_or("Нет имени кадра субтитров")?.to_string_lossy().to_string();
            count += *n;
            let us = (count * 1_000_000 + 15) / 30;
            text += &format!("file '{name}'\noption framerate 30\nduration {:.6}\n", (us-prev_us) as f64 / 1e6);
            prev_us = us;
        }
        text += &format!("file '{}'\noption framerate 30\n", Path::new(&seq.last().ok_or("Не удалось собрать кадры субтитров")?.0).file_name().ok_or("Нет имени последнего кадра субтитров")?.to_string_lossy());
        std::fs::write(&list, text).map_err(|e| format!("Не удалось записать список кадров субтитров. {}", crate::store::disk_hint(&e)))?;
        Ok(Some(list))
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
        // CLI принимает явный путь и при повторном прогоне заменяет прежний
        // результат только после успешной сборки. Исходники всегда защищены.
        if let Ok(existing) = out.canonicalize() {
            let inputs = std::iter::once(self.path.as_str())
                .chain(self.music.iter().map(|m| m.path.as_str()))
                .chain(self.banners.iter().map(|b| b.path.as_str()))
                .chain(self.studio.cutouts.iter().filter_map(|c|c.external()))
                .chain(self.stock.as_deref());
            if inputs.into_iter().any(|src| Path::new(src).canonicalize().is_ok_and(|p| p == existing))
                || self.studio_assets().iter().any(|src|src.canonicalize().is_ok_and(|p|p==existing)) {
                return Err("нельзя сохранить клип поверх исходника. Выбери другое имя.".into());
            }
        }
        self.publish_export(out, step, true, &Progress::default(), None)
    }

    pub fn export_new(&self, out: &Path, step: &dyn Fn(String)) -> Result<f64, String> {
        self.export_tracked(out, step, &Progress::default())
    }

    pub fn export_tracked(&self, out:&Path, step:&dyn Fn(String), progress:&Progress) -> Result<f64,String> {
        self.publish_export(out,step,false,progress,None)
    }

    /// Expected timeline, independent of the streams found in the output.
    /// Music on a silent source is padded to the end by graph_layers. A video
    /// overlay with sound is allowed to end before the main picture.
    pub(crate) fn export_audio_end(&self,duration:f64)->Option<f64> {
        let speed=bounded_speed(self.speed);
        if self.has_audio || self.music.as_ref().is_some_and(|m|
            m.vol>0.005 && self.mapped_time(m.at)<duration*speed-0.1) {
            return Some(duration);
        }
        self.banners.iter().enumerate()
            .filter(|(_,b)|b.video && b.sound && b.vol>0.01 && b.t<self.span() && !self.cut_inside(b.t))
            .map(|(i,b)| {
                let length=if b.max>0. {b.d.min(b.max)} else {b.d};
                ((self.cm(b.t)+self.shift(i)+length)/speed).min(duration)
            })
            .filter(|t|*t>0.)
            .max_by(f64::total_cmp)
    }

    fn publish_export(&self, out: &Path, step: &dyn Fn(String), replace: bool, progress:&Progress,
        fragments:Option<&crate::export_queue::fragments::Workspace>) -> Result<f64, String> {
        let (pending,duration)=self.verified_export(out,step,progress,fragments,None)?;
        if replace {
            std::fs::rename(pending.path(), out)
        } else {
            pending.publish_new(out)
        }.map_err(|e|format!("не удалось записать готовое видео. {}", crate::store::disk_hint(&e)))?;
        crate::logo::job_scenes::screening(out);
        Ok(duration)
    }

    /// Keep the verified file private until its new name and identity are
    /// recorded by the queue. Direct exports publish it immediately.
    pub(crate) fn verified_export(&self, out:&Path, step:&dyn Fn(String), progress:&Progress,
        fragments:Option<&crate::export_queue::fragments::Workspace>,
        attempt:Option<crate::export_queue::staging::Attempt<'_>>) -> Result<(crate::store::PendingFile,f64), String> {
        crate::diagnostics::record(format_args!("Подготовка | вход={:?} выход={:?} длина={:.2}с улучшение={}", self.size, self.out_size(), self.out_dur(), self.look.sharp));
        progress.check()?;
        use crate::store::{disk_hint, PendingFile};
        if !self.path.starts_with("https://") && !self.path.starts_with("http://") && !Path::new(&self.path).is_file() {
            return Err("исходный файл недоступен. Проверь папку или восстанови его через историю.".into());
        }
        if self.banners.iter().any(|b| !Path::new(&b.path).is_file()) {
            return Err("файл добавленного медиа недоступен. Верни его в папку или замени в редакторе.".into());
        }
        if self.music.as_ref().is_some_and(|m| !Path::new(&m.path).is_file()) {
            return Err("добавленное аудио недоступно. Верни или замени файл.".into());
        }
        if self.has_sdvg() && self.stock.as_ref().is_some_and(|s| !Path::new(s).is_file()) {
            return Err("фоновое видео недоступно. Выбери его заново.".into());
        }
        let ext = out.extension().and_then(|v| v.to_str()).unwrap_or_default();
        if !crate::store::ExportFormat::ALL.iter().any(|f| f.extension()==ext) {
            return Err("Неизвестный формат экспорта".into());
        }
        let (pending, handle) = PendingFile::create(out, ext)
            .map_err(|e|format!("не удалось создать файл в папке экспорта. {}", disk_hint(&e)))?;
        if let Some(job)=attempt {
            job.track(&pending,&handle).map_err(|error|
                format!("Не удалось записать журнал экспорта. {}",disk_hint(&error)))?;
        }
        drop(handle);
        let duration = if let Some(workspace) = fragments {
            crate::export_queue::fragments::render(self,pending.path(),workspace,progress)?
        } else { self.render_to(pending.path(), step,progress)? };
        progress.begin(Stage::Verify);
        progress.check()?;
        let tmp = pending.path().to_string_lossy();
        let actual = ff::export_duration(&tmp,&progress.stop);
        progress.check()?;
        if !crate::export_queue::fragments::duration_matches(duration,actual) {
            return Err("Длительность видео не совпала с монтажом. Проверь исходник и свободное место.".into());
        }
        let readable=ff::decodes_export_edges(&tmp,actual,&progress.stop);
        progress.check()?;
        if !readable {
            return Err("Не удалось прочитать начало или конец сохранённого видео. Неполный файл не опубликован.".into());
        }
        crate::export_queue::fragments::verify(pending.path(),duration,fragments.is_some(),self.export_audio_end(duration),progress)?;
        progress.begin(Stage::Publish);
        progress.check()?;
        Ok((pending,duration))
    }

    /// FFmpeg запускается с -y, поэтому ему передаётся только наш временный файл.
    pub(crate) fn render_to(&self, out: &Path, step: &dyn Fn(String),progress:&Progress) -> Result<f64, String> {
        progress.check()?;
        if self.span() - self.cut_total() < 0.5 {
            return Err("вырезано почти всё. Убери или укороти вырезанные куски.".into());
        }
        if !SPEED_RANGE.contains(&self.speed) {
            let mut corrected = self.clone();
            corrected.speed = bounded_speed(self.speed);
            return corrected.render_to(out, step,progress);
        }
        if self.src_ss.is_none() && let Some(mix)=&self.studio.mix {mix.validate(self)?;}
        if self.look.sharp {
            // сначала отрезок вдвое чётче, потом обычная сборка из него: рамки заданы долями кадра и не съезжают
            let work = std::env::temp_dir().join(format!("fc_up_{:08x}", rand::random::<u32>()));
            std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let r = crate::upscale::segment(&self.path, self.a, self.span(), &work, step,progress).and_then(|(up, w, h)| {
                let mut e2 = self.clone();
                e2.look.sharp = false;
                e2.path = up.to_string_lossy().to_string();
                e2.size = (w, h);
                e2.src_ss = Some(0.0);
                step("Сохраняю клип…".into());
                e2.render_to(out, step,progress)
            });
            let _ = std::fs::remove_dir_all(&work);
            return r.map_err(|e| if e == "остановлено" { e } else { format!("чёткость нейросетью не получилась: {e}") });
        }
        let work = std::env::temp_dir().join(format!("fc_edit_{:08x}", rand::random::<u32>()));
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        // картинки баннеров: у видео-баннера своя дорожка, у картинки — сам файл
        let imgs: Vec<Option<String>> = self.banners.iter().map(|b| Some(b.path.clone())).collect();
        crate::diagnostics::record(format_args!("Сборка фильтров редактора"));
        let extra=self.studio.needs_frames()||!self.studio.privacy.areas.is_empty();
        progress.begin(if extra {Stage::Assemble} else {Stage::Prepare});
        let report=|i:usize,n:usize|progress.frames(i.min(u32::MAX as usize) as u32,n.min(u32::MAX as usize) as u32);
        let studio=studio::render::Export{work:&work,stop:&progress.stop,step,frames:&report};
        let (mut graph, inputs, amap) = self.graph_layers(&imgs,studio,Some(progress)).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&work);
        })?;
        let fragment = progress.fragment();
        let dur = fragment.map(|part| part.frames as f64 / 30.).unwrap_or_else(||self.out_dur());
        let target = self.output.size(self.out_size());
        if let Some(part) = fragment {
            // Keep at least one second of preroll before the fps filter. Only
            // the planned half-open frame interval is written to the fragment.
            graph += &format!(";[v]trim=start_frame={}:end_frame={},setpts=N/(30*TB)[slice]",part.preroll,part.preroll+part.frames);
        }
        let video = if fragment.is_some() { "[slice]" } else { "[v]" };
        let video = if target != self.out_size() {
            graph += &format!(";{video}scale={}:{}:flags=lanczos,setsar=1[resized]",target.0,target.1);
            "[resized]"
        } else { video };
        let gf = work.join("graph.txt");
        if let Err(e) = std::fs::write(&gf, &graph) {
            let _ = std::fs::remove_dir_all(&work);
            return Err(crate::store::disk_hint(&e));
        }
        let workers=crate::performance::threads().clamp(1,4).to_string();
        let mut head: Vec<String> = vec!["-filter_complex_threads".into(), workers.clone(), "-threads:v".into(), workers];
        let seek=self.src_ss.unwrap_or(self.a);
        // A zero input seek discards the AAC priming packet on some MP4 files.
        if seek > 0.0000005 { head.extend(["-ss".into(),format!("{seek:.6}")]); }
        head.extend(["-t".into(),format!("{:.6}",self.span()),"-i".into(),self.path.clone()]);
        head.extend(inputs);
        let selected = if progress.gpu_allowed() { ff::compat_export_encoder(target, &progress.stop) } else { None };
        let (mut alternate, compatibility_args) = match selected {
            Some((exe, args)) => (Some(exe), Some(args)),
            None => (None, None),
        };
        let tail_for = |gpu: bool| -> (Vec<String>, bool) {
            let (v, used) = if let Some(args) = compatibility_args.as_ref().filter(|_| gpu) {
                let mut args = args.clone();
                if let Some(q) = args.iter().position(|v| v == "-cq") {
                    args[q+1] = self.output.quality.crf().to_string();
                }
                (args, true)
            } else { ff::video_args(self.output.quality.crf(), false, gpu && progress.gpu_allowed()) };
            let mut t = ["-map", video].map(String::from).to_vec();
            if fragment.is_none() {
                t.extend(["-map", &amap, "-c:a", "aac", "-b:a", "192k"].map(String::from));
            } else { t.push("-an".into()); }
            t.extend(["-t".to_string(),format!("{dur:.6}")]);
            t.extend(v);
            if !out.extension().is_some_and(|ext| ext=="mkv") {
                t.extend(["-movflags", "+faststart"].map(String::from));
            }
            t.push(out.to_string_lossy().into_owned());
            (t, used)
        };
        crate::diagnostics::record(format_args!("Выбор ускорения и кодировщика"));
        // The compatibility binary's OpenCL filters are not assumed to be available.
        let plan = if !progress.gpu_allowed() { acceleration::Plan::default() }
            else if alternate.is_some() { acceleration::Plan { opencl: false, encoder: true } }
            else { acceleration::plan(self.out_size(),dur,&graph,progress) };
        let (mut tail, mut on_gpu) = tail_for(plan.encoder);
        let mut opencl=plan.opencl;
        let accelerated=work.join("graph-opencl.txt");
        if opencl {
            let graph_gpu=acceleration::accelerate(&graph,self.out_size());
            opencl=graph_gpu!=graph && std::fs::write(&accelerated,graph_gpu).is_ok();
        }
        let ready = |r:&std::process::Output| ff::ok(r) && out.metadata().is_ok_and(|m|m.is_file() && m.len()>0);
        let mut last = String::new();
        let mut ok = false;
        crate::diagnostics::record(format_args!("Монтаж | фон={} баннеров={} сцен={} субтитров={} размытий={} музыка={} скорость={:.2}",
            self.has_sdvg(), self.banners.len(), self.scenes.len(), self.subs.len(), self.blurs.len(), self.music.is_some(), self.speed));
        let stop_retry = |r: &std::process::Output| {
            !progress.can_retry_startup() || ff::stalled(r) || ff::memory_error(r.status.code(), &r.stderr)
        };
        // цепочку отдаём файлом: в командной строке Windows длинная не помещается; старый ffmpeg знает другой ключ
        for way in [vec!["-/filter_complex".to_string(), gf.to_string_lossy().into()], vec!["-filter_complex_script".into(), gf.to_string_lossy().into()], vec!["-filter_complex".into(), graph.clone()]] {
            let option_error = |r: &std::process::Output| graph_option_unsupported(&way[0], &r.stderr);
            let mut args = head.clone();
            args.extend(way.clone());
            args.extend(tail.clone());
            if progress.cancelled() { break; }
            let mut r = if opencl && way[0]!="-filter_complex" {
                let mut hw=acceleration::DEVICE.map(String::from).to_vec();
                hw.extend(head.clone());
                hw.extend([way[0].clone(),accelerated.to_string_lossy().into_owned()]);
                hw.extend(tail.clone());
                let result=progress.ffmpeg(Stage::Encode,dur,&hw);
                if ready(&result) || stop_retry(&result) || option_error(&result) {result}else{
                    opencl=false;
                    progress.ffmpeg(Stage::Encode,dur,&args)
                }
            }else{progress.ffmpeg_with(alternate.as_deref(),Stage::Encode,dur,&args)};
            if progress.cancelled() { break; }
            // видеокарта не справилась: тот же клип на процессоре
            let retry_hardware = !ff::stalled(&r) && !ff::memory_error(r.status.code(), &r.stderr)
                && (progress.can_retry_startup()
                    || (progress.can_retry_hardware_init() && ff::known_hardware_init_failure(&r.stderr)));
            if on_gpu && !ready(&r) && retry_hardware && !option_error(&r) {
                crate::diagnostics::record(format_args!("Ошибка аппаратного экспорта, повтор на CPU"));
                step("Аппаратный кодировщик не запустился. Сохраняю на процессоре…".into());
                on_gpu = false;
                progress.allow_gpu(false);
                alternate = None;
                tail = tail_for(false).0;
                let mut args = head.clone();
                args.extend(way.clone());
                args.extend(tail.clone());
                r = progress.ffmpeg(Stage::Encode,dur,&args);
            }
            if ready(&r) {
                ok = true;
                break;
            }
            if ff::stalled(&r) {
                last = "Экспорт остановлен. За 5 минут FFmpeg не продвинулся ни на кадр. Подробности в журнале работы.".into();
                break;
            }
            if ff::memory_error(r.status.code(), &r.stderr) {
                crate::diagnostics::record(format_args!("FFmpeg | ошибка выделения памяти | {:.1}%", progress.snapshot().fraction * 100.));
                last = "FFmpeg не смог выделить память. Закрой тяжёлые программы и попробуй сохранить короткий отрезок. Подробности в журнале работы.".into();
                break;
            }
            last = export_error(&r.stderr);
            // другой ключ пробуем, только если ffmpeg не узнал этот; настоящая ошибка повторится и с другим ключом
            if stop_retry(&r) || !option_error(&r) {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&work);
        progress.check()?;
        if ok {
            Ok(dur)
        } else {
            Err(if last.is_empty() { "видео не удалось обработать".into() } else { last })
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
        "на диске нет места. Освободи место в папке экспорта и на системном диске."
    } else if s.contains("permission denied") || s.contains("access is denied") {
        "файл занят или закрыт для записи. Закрой его в другой программе и проверь права на папку."
    } else if s.contains("file name too long") || s.contains("filename too long") || s.contains("os error 206") {
        "путь слишком длинный. Выбери папку экспорта ближе к корню диска."
    } else if s.contains("no such file") || s.contains("error opening input") {
        "не удалось открыть исходник или добавленные медиа. Проверь их в папке проекта."
    } else if s.contains("ffmpeg не запустился") {
        "не удалось запустить обработку видео. Проверь установку FFmpeg."
    } else if s.contains("invalid data found") || s.contains("moov atom not found") {
        "исходник или добавленное видео повреждено. Проверь воспроизведение файла."
    } else if s.contains("filter") {
        "не удалось применить эффекты. Проверь добавленные медиа и повтори экспорт."
    } else {
        "видео не удалось обработать. Проверь исходник и свободное место на диске."
    }.to_owned()
}

#[cfg(test)]
mod range_tests {
    use super::*;

    #[test]
    fn fill_preview_and_export_share_pixel_bounds_without_moving_the_pan_control() {
        let mut e = Edit { size:(320,180), fill_x:0.63, shape:FrameShape::Rounded, ..Default::default() };
        let uv = [150. / 320., 0., 250. / 320., 1.];
        for placed in [false,true] {
            e.set_placement(0, placed.then_some([0.5,0.5,0.9]));
            let regions = e.regions_at(720.,1280.,0.);
            assert!(regions.iter().any(|(_,s)| matches!(s,Src::Frame(r) if *r==uv)));
            assert!(regions.iter().any(|(_,s)| matches!(s,Src::Mirror(r) if *r==uv)));
            assert_eq!(e.px(e.fill_rect()),"crop=100:180:150:0");
            assert_eq!(e.fill_x,0.63);
        }
        e.fill_x=0.632; // 151.615 px is the same chroma-aligned sample as 150.975.
        assert_eq!(e.px(e.fill_rect()),"crop=100:180:150:0");
        e.fill_x=0.635;
        assert_eq!(e.px(e.fill_rect()),"crop=100:180:152:0");
        e.set_placement(0,None);
        e.shape=FrameShape::Rect;
        for (mode,size,canvas) in [
            ("wide",(320,180),(1920,1080)),
            ("wide",(1920,1080),(1920,1080)),
            ("frame",(640,360),(640,360)),
            ("fill",(360,640),(1080,1920)),
        ] {
            e.mode=mode.into();
            e.size=size;
            assert_eq!(e.out_size(),canvas);
            let (w,h)=(canvas.0 as f32,canvas.1 as f32);
            let regions=e.regions_at(w,h,0.);
            assert!(regions.iter().any(|(dst,s)| *dst==[0.,0.,w,h]
                && matches!(s,Src::Frame(r) if *r==[0.,0.,1.,1.])));
        }
    }

    #[test]
    #[ignore = "тест выбора аудиодорожки в реальном FFmpeg"]
    fn export_uses_selected_audio_track_not_first_track() {
        let dir = std::env::temp_dir().join(format!("fc_voices_{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input=dir.join("two-voices.mp4");
        let done=ff::run(&["-f","lavfi","-i","testsrc2=s=320x180:r=30:d=2",
            "-f","lavfi","-i","sine=frequency=440:duration=2",
            "-f","lavfi","-i","sine=frequency=880:duration=2","-map","0:v:0","-map","1:a:0","-map","2:a:0",
            "-metadata:s:a:0","language=rus","-metadata:s:a:1","language=eng","-disposition:a:0","default",
            "-c:v","libx264","-preset","ultrafast","-c:a","aac",&input.to_string_lossy()]);
        assert!(ff::ok(&done),"{}",ff::err_text(&done));
        let (mut ed, voices)=Edit::open_with_voices(&input.to_string_lossy());
        assert_eq!(voices.len(),2);
        assert!(voices[0].default);
        ed.audio_track=Some(1);
        for format in crate::store::ExportFormat::ALL {
        let output=dir.join(format!("chosen-voice.{}",format.extension()));
        ed.export(&output).unwrap();
        let decoded=ff::run(&["-ss","0.20","-i",&output.to_string_lossy(),"-map","0:a:0","-t","0.50",
            "-ar","8000","-ac","1","-c:a","pcm_s16le","-f","s16le","-"]);
        assert!(ff::ok(&decoded),"{}",ff::err_text(&decoded));
        let samples: Vec<_>=decoded.stdout.chunks_exact(2).map(|p|i16::from_le_bytes([p[0],p[1]])).collect();
        let rising=samples.windows(2).filter(|w|w[0]<=0 && w[1]>0).count();
        let hz=8000.*rising as f64/samples.len() as f64;
        assert!((hz-880.).abs()<5., "дорожка: {hz:.2} Гц");
        let bytes = std::fs::read(&output).unwrap();
        match format {
            crate::store::ExportFormat::Mkv => assert!(bytes.starts_with(&[0x1a,0x45,0xdf,0xa3])),
            crate::store::ExportFormat::Mov => assert_eq!(&bytes[4..12],b"ftypqt  "),
            _ => assert_eq!(&bytes[4..8],b"ftyp"),
        }
        std::fs::OpenOptions::new().write(true).open(&output).unwrap().set_len(bytes.len() as u64-1).unwrap();
        assert!(!ff::decodes_export_edges(&output.to_string_lossy(),2.,&std::sync::atomic::AtomicBool::new(false)));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "Двухминутный экспорт с FFmpeg и ffprobe"]
    fn export_two_minutes_with_looping_background() {
        let dir = std::env::temp_dir().join(format!("fc_loop_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("source.mp4");
        let bg = dir.join("stock.mp4");
        for (path, src) in [(&input,"color=navy:s=1280x720:r=30:d=120"), (&bg,"testsrc2=s=160x90:r=30:d=3")] {
            let r = ff::run(&["-f","lavfi","-i",src,"-f","lavfi","-i","sine=frequency=440",
                "-shortest","-c:v","libx264","-preset","ultrafast","-c:a","aac",&path.to_string_lossy()]);
            assert!(ff::ok(&r), "{}", ff::err_text(&r));
        }
        let mut ed = Edit::open(&input.to_string_lossy());
        ed.mode = "fill".into();
        ed.sdvg = true;
        ed.stock = Some(bg.to_string_lossy().into_owned());
        ed.sdvg_h = 640;
        ed.b = 120.;
        let out = dir.join("result.mp4");
        ed.export(&out).unwrap();
        let (duration, size, audio) = ff::probe(&out.to_string_lossy());
        assert_eq!(size, (1080,1920));
        assert!(audio && (duration-120.).abs() < 0.1, "{duration} audio={audio}");
        let last = ff::run(&["-ss","119.9","-i",&out.to_string_lossy(),"-frames:v","1","-f","rawvideo","-pix_fmt","gray","-"]);
        assert_eq!(last.stdout.len(), 1080*1920);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn blur_times_geometry_and_preset_round_trip() {
        let mut edit: Edit = serde_json::from_str(r#"{"b":3.0,"dur":3.0}"#).unwrap();
        let old: Preset = serde_json::from_str(r#"{"name":"old"}"#).unwrap();
        assert!(old.blurs.is_empty() && edit.blurs.is_empty());
        assert!(old.track_order.is_empty() && edit.track_order.is_empty());
        assert_eq!(edit.video_tracks(), vec![VideoTrack::Subs]);
        let mut area = BlurRegion { auto:false,review:false,feather:false, rect: [-0.5, 0.1, 0.5, 1.1], strength: 150., at: -0.5, length: Some(1.25) };
        assert_eq!(area.pixel_rect(320,180), Some([0,18,160,180]));
        assert_eq!(area.radius(1080,1920), 60);
        assert_eq!(visible_interval(area.at,area.length,3.), Some((0.,0.75)));
        assert_eq!(visible_interval(-3.,Some(2.),3.), None);
        assert_eq!(visible_interval(3.,None,3.), None);
        assert_eq!(visible_interval(2.,Some(9.),3.), Some((2.,3.)));
        edit.blurs.push(area.clone());
        edit.track_order = vec![VideoTrack::Blur(0), VideoTrack::Blur(0), VideoTrack::Banner(1), VideoTrack::Text(3)];
        assert_eq!(edit.video_tracks(), vec![VideoTrack::Blur(0), VideoTrack::Subs]);
        area.rect = [0.8, 0., 0.4, 1.];
        assert_eq!(area.pixel_rect(320,180),None);
        area.rect = [0., f64::NAN, 1., 1.];
        assert_eq!(area.pixel_rect(320,180),None);
        area.rect = [0.,0.,2./320.,1.];
        assert_eq!(area.radius(320,180),0);
        area.rect = [0.,0.,4./320.,1.];
        assert_eq!(area.radius(320,180),1);
        let saved: Edit = serde_json::from_str(&serde_json::to_string(&edit).unwrap()).unwrap();
        let preset: Preset = serde_json::from_str(&serde_json::to_string(&saved.to_preset("blur")).unwrap()).unwrap();
        let mut reopened = Edit::default();
        reopened.apply_preset(&preset);
        assert_eq!(reopened.blurs,edit.blurs);
        assert_eq!(reopened.video_tracks(),edit.video_tracks());
    }

    #[test]
    fn pause_at_start_keeps_censored_tail_after_silence() {
        if ff::ffmpeg().is_none() { return; }
        let mut e = Edit {
            mode: "frame".into(), size: (160,90), b: 1.0, dur: 1.0, has_audio: true,
            ..Default::default()
        };
        e.ranges.push(Range { t0: -0.2, t1: 0.02, cut: false, beep: crate::censor::DEFAULT, sound: crate::censor::Sound::Low });
        e.banners.push(Banner {
            path: String::new(), x: 0.5, y: 0.5, w: 0.1, t: 0.0, d: 0.5, max: 60.,
            video: false, pause: true, aspect: 1., anim: "Без анимации".into(),
            out: "Без анимации".into(), vol: 0., sound: false, blur: false, chroma: None,
        });
        let (graph, _, audio) = e.graph(&std::env::temp_dir(), &[None]);
        let source = "color=s=160x90:r=30:d=1[out0];aevalsrc=0.25:s=48000:d=1[out1]";
        // Keep both graph outputs scheduled. FFmpeg 7.1 can assert with
        // a nullsink in this fixture when just its PCM output is mapped.
        let result = ff::run(&["-filter_complex_threads","1","-f","lavfi","-i",source,
            "-filter_complex",&graph,"-map",&audio,"-f","f32le","-","-map","[v]","-f","null","-"]);
        assert!(ff::ok(&result), "{}", ff::err_text(&result));
        let pcm: Vec<_> = result.stdout.chunks_exact(4).map(|p| f32::from_le_bytes(p.try_into().unwrap())).collect();
        assert_eq!(pcm.len(), 72_000);
        assert!(pcm[..24_000].iter().all(|v| v.abs() < 1e-6));
        let peak = pcm[24_000..24_960].iter().fold(0.0_f32, |m,x| m.max(x.abs()));
        assert!((0.115..0.119).contains(&peak), "{peak}");
        assert!((pcm[25_000] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn wide_output_fits_original() {
        let e = Edit {mode:"wide".into(),size:(320,240),a:0.,b:1.,dur:1.,has_audio:false,..Default::default()};
        assert_eq!(e.out_size(), (1920,1080));
        assert_eq!(e.regions(1920.,1080.)[1].0,[240.,0.,1680.,1080.]);
        if ff::ffmpeg().is_none() {return;}
        let (graph,_,_)=e.graph(&std::env::temp_dir(),&[]);
        let result=ff::run(&["-filter_complex_threads","1","-f","lavfi","-i","testsrc2=s=320x240:r=5:d=1",
            "-filter_complex",&graph,"-map","[v]","-frames:v","1","-pix_fmt","gray","-f","rawvideo","-"]);
        assert!(ff::ok(&result),"{}",String::from_utf8_lossy(&result.stderr));
        assert_eq!(result.stdout.len(),1920*1080);
    }

    #[test]
    fn many_masks_share_one_track_and_follow_motion() {
        if ff::ffmpeg().is_none() {return;}
        let work=std::env::temp_dir().join(format!("fc_masks_{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&work).unwrap();
        let e=Edit{mode:"frame".into(),size:(160,96),a:0.,b:3.,dur:3.,has_audio:false,
            blurs:(0..48).map(|i|BlurRegion{
                rect:if i<24{[0.1,0.2,0.4,0.8]}else{[0.6,0.2,0.9,0.8]},
                at:0.4+i as f64/30.,length:Some(1./30.),strength:100.,auto:false,review:false,feather:true
            }).collect(),..Default::default()};
        let (graph,inputs,_) =e.graph(&work,&[]);
        assert_eq!(graph.matches("boxblur").count(),1,"{graph}");
        let mut args=vec!["-filter_complex_threads","1","-f","lavfi","-i",
            "nullsrc=s=160x96:r=30:d=3,geq=lum='if(mod(X,2),235,16)':cb=128:cr=128"];
        args.extend(inputs.iter().map(String::as_str));
        args.extend(["-filter_complex",&graph,"-map","[v]","-an","-pix_fmt","gray","-f","rawvideo","-"]);
        let result=ff::run(&args);
        let _=std::fs::remove_dir_all(&work);
        assert!(ff::ok(&result),"{}",String::from_utf8_lossy(&result.stderr));
        let px=|f:usize,x:usize|result.stdout[(f*96+48)*160+x];
        assert!(px(5,40)<10 && px(20,40)>100 && px(20,120)<10 && px(48,120)>100 && px(48,40)<10 && px(70,120)<10);
    }

    #[test]
    fn soft_mask_fades_after_core_and_stops_with_layer() {
        if ff::ffmpeg().is_none() {return;}
        let e = Edit {
            mode:"frame".into(),size:(96,96),a:0.,b:1.,dur:1.,has_audio:false,
            blurs:vec![BlurRegion {rect:[0.25,0.25,0.75,0.75],strength:100.,
                auto:false,review:false,feather:true,at:0.2,length:Some(0.5)}],..Default::default()
        };
        let (graph,_,_) = e.graph(&std::env::temp_dir(),&[]);
        let source = "nullsrc=s=96x96:r=30:d=1,geq=lum='if(mod(X,2),235,16)':cb=128:cr=128";
        let result=ff::run(&["-filter_complex_threads","1","-f","lavfi","-i",source,
            "-filter_complex",&graph,"-map","[v]","-an","-pix_fmt","gray","-f","rawvideo","-"]);
        assert!(ff::ok(&result),"{}",String::from_utf8_lossy(&result.stderr));
        let px=|f:usize,x:usize|result.stdout[(f*96+48)*96+x];
        assert!(px(1,24)<5 && px(26,24)<5 && px(12,8)<5);
        assert!((40..90).contains(&px(12,16)));
        assert!((110..145).contains(&px(12,24)));
        assert_eq!(px(12,24),px(12,48));
    }

    #[test]
    fn blur_render_clips_to_rectangle_and_obeys_cut_pause_and_speed() {
        if ff::ffmpeg().is_none() { return; }
        let dir = std::env::temp_dir().join(format!("fc_blur_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let image = dir.join("square.png");
        image::RgbaImage::from_pixel(32,32,image::Rgba([255;4])).save(&image).unwrap();
        let mut e = Edit {
            mode: "frame".into(), size: (320,180), a: 0., b: 3., dur: 3., speed: 2., has_audio: false,
            ..Default::default()
        };
        e.ranges.push(Range { t0: 0.4, t1: 0.8, cut: true, beep: 0., sound: Default::default() });
        e.banners.push(Banner {
            path: image.to_string_lossy().into_owned(), x: 0.5, y: 0.5, w: 0.1, t: 1.2,
            d: 0.6, max: 60., video: false, pause: true, aspect: 1.,
            anim: "Без анимации".into(), out: "Без анимации".into(), vol: 0., sound: false, blur: false, chroma: None,
        });
        let region = |rect,at,length| BlurRegion { auto:false,review:false,feather:false, rect, at, length: Some(length), strength: 100. };
        e.blurs = vec![
            region([0.1,0.2,0.6,0.8],1.,0.7),
            region([0.4,0.2,0.9,0.8],1.2,1.2),
            region([0.,0.,0.2,0.2],-0.2,0.5),
            region([0.,0.,4./320.,4./180.],0.,3.),
            region([0.,0.,1.,1.],0.5,0.2), // полностью вырезано
        ];
        assert_eq!(e.mapped_time(-1.),0.);
        assert!((e.mapped_time(1.2)-0.8).abs() < 1e-8);
        assert!((e.mapped_time(1.7)-1.9).abs() < 1e-8);
        assert!((e.mapped_time(4.)-3.2).abs() < 1e-8);
        let (graph,inputs,_) = e.graph(&dir, &[Some(e.banners[0].path.clone())]);
        let source = "nullsrc=s=320x180:r=30:d=3,geq=lum='if(mod(floor(X/2),2),230,20)':cb=128:cr=128";
        let mut args = vec!["-filter_complex_threads","1","-f","lavfi","-i",source];
        args.extend(inputs.iter().map(String::as_str));
        args.extend(["-filter_complex",&graph,"-map","[v]","-an","-pix_fmt","gray","-f","rawvideo","-"]);
        let result = ff::run(&args);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(ff::ok(&result),"{}",String::from_utf8_lossy(&result.stderr));
        let raw = &result.stdout;
        assert!((47*320*180..=49*320*180).contains(&raw.len()));
        let px = |f:usize,x:usize,y:usize| raw[(f*180+y)*320+x];
        let sharp = |f,x,y| px(f,x,y).abs_diff(px(f,x+2,y)) > 160;
        // Две области пересекаются. С учётом скорости ×2 первая видна
        // с 0,30 до 0,95 с, вторая с 0,40 до 1,30 с. Кадр 16 внутри паузы.
        for (frame,left,right) in [(3,true,true),(11,false,true),(16,false,false),
                                   (24,false,false),(33,true,false),(43,true,true)] {
            assert!(sharp(frame,16,90) && sharp(frame,304,90));
            assert_eq!(sharp(frame,64,90),left,"Слева, кадр {frame}");
            assert_eq!(sharp(frame,240,90),right,"Справа, кадр {frame}");
            assert_eq!(sharp(frame,136,90),left && right,"Пересечение, кадр {frame}");
        }
        assert!(!sharp(3,32,20) && sharp(11,32,20));
        // Белый баннер поверх двух размытий остаётся непрозрачным до края.
        assert!(px(16,144,90) > 240 && px(16,143,90) < 160);
    }

    #[test]
    fn text_exit_preserves_legacy_titles_and_short_phrases() {
        let mut t: Text = serde_json::from_str(r#"{"text":"слово","font":"","size":60,"color":"Белый","x":0.5,"y":0.5}"#).unwrap();
        assert_eq!(t.out, TEXT_OUTS[0]);
        assert_eq!(t.state(0.99, 1.), Some(TextSt::REST));
        for out in &TEXT_OUTS[1..] {
            t.out = out.to_string();
            for anim in TEXT_ANIMS {
                t.anim = anim.to_string();
                let mid = t.state(0.1, 0.2).unwrap();
                assert_eq!(mid.alpha, 1.);
                assert_eq!(mid.chars, -1);
                assert!(t.state(0.19, 0.2).unwrap().alpha < 1.);
                assert_eq!(t.state(0.2, 0.2).unwrap().alpha, 0.);
            }
            let saved = serde_json::to_string(&t).unwrap();
            assert_eq!(serde_json::from_str::<Text>(&saved).unwrap().out, *out);
        }
    }

    #[test]
    #[ignore = "Renders all text exits with FFmpeg"]
    fn export_text_exits() {
        let font = paint::available().into_iter().find(|f| f.contains("Arial") && paint::font(f).is_some())
            .or_else(|| paint::available().into_iter().find(|f| paint::font(f).is_some())).unwrap();
        let temp = crate::live::SessionDir::new("text_out").unwrap();
        let count = TEXT_OUTS.len()-1;
        let duration = count as f64 * 1.6;
        let texts = TEXT_OUTS.iter().skip(1).enumerate().map(|(i,out)| Text {
            text: out.to_string(), font: font.clone(), size: 96., color: "Белый".into(),
            x:0.5, y:0.5, anim: "Проявляется".into(), out: out.to_string(),
            at: i as f64 * 1.6, length: Some(1.5),
        }).collect();
        let e = Edit { mode: "frame".into(), size:(640,360), dur:duration, b:duration, texts, has_audio:false, ..Default::default() };
        let (graph,inputs,_) = e.graph(&temp.0,&[]);
        let source = format!("color=c=0x171323:s=640x360:r=30:d={duration}");
        let mut args = vec!["-filter_complex_threads","1","-f","lavfi","-i",&source];
        args.extend(inputs.iter().map(String::as_str));
        let path = temp.0.join("exit.mp4");
        args.extend(["-filter_complex",&graph,"-map","[v]","-an","-pix_fmt","yuv420p","-c:v","libx264","-threads","2","-crf","16",path.to_str().unwrap()]);
        let result=ff::run(&args);
        assert!(ff::ok(&result),"{}",ff::err_text(&result));
        let decode=ff::run(&["-i",path.to_str().unwrap(),"-vf","scale=320:180","-pix_fmt","gray","-f","rawvideo","-"]);
        assert!(ff::ok(&decode));
        let levels: Vec<usize> = decode.stdout.chunks_exact(320*180).map(|p| p.iter().filter(|v| **v>110).count()).collect();
        assert_eq!(levels.len(),count*48);
        for (i,f) in levels.chunks_exact(48).enumerate() {
            println!("{}: {} {} {} {}",TEXT_OUTS[i+1],f[27],f[39],f[44],f[45]);
            assert!(f[27]>50 && f[44]<f[27]/2 && f[45..].iter().all(|n| *n==0));
        }
        if let Ok(dest) = std::env::var("FC_EXIT_DEMO") { std::fs::copy(path,dest).unwrap(); }
    }

    #[test]
    fn text_over_blur_renders_only_on_exact_frames() {
        if ff::ffmpeg().is_none() { return; }
        let Some(font) = paint::available().into_iter().find(|name| paint::font(name).is_some()) else { return; };
        let dir = std::env::temp_dir().join(format!("fc_text_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let e = Edit {
            mode: "frame".into(), size: (320,180), dur: 1.2, b: 1.2, has_audio: false,
            blurs: vec![BlurRegion { auto:false,review:false,feather:false, rect: [0.25,0.2,0.75,0.8], strength: 100., at: 0., length: None }],
            texts: vec![Text { text: "TEST".into(), font, size: 124., color: "Белый".into(),
                x: 0.5, y: 0.5, anim: no_anim(), out: "Без анимации".into(), at: 0.3, length: Some(0.6) }],
            ..Default::default()
        };
        let (graph,inputs,_) = e.graph(&dir, &[]);
        let source = "nullsrc=s=320x180:r=30:d=1.2,geq=lum='if(mod(floor(X/2),2),230,20)':cb=128:cr=128";
        let mut args = vec!["-filter_complex_threads","1","-f","lavfi","-i",source];
        args.extend(inputs.iter().map(String::as_str));
        args.extend(["-filter_complex",&graph,"-map","[v]","-an","-pix_fmt","gray","-f","rawvideo","-"]);
        let result = ff::run(&args);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(ff::ok(&result),"{}",String::from_utf8_lossy(&result.stderr));
        assert_eq!(result.stdout.len(),36*320*180);
        for (frame,px) in result.stdout.chunks_exact(320*180).enumerate() {
            let white = (52..128).any(|y| px[y*320+100..y*320+220].iter().any(|&v| v>225));
            assert_eq!(white,(9..27).contains(&frame),"Надпись на кадре {frame}");
            assert!(px[90*320+16].abs_diff(px[90*320+18]) > 160);
            assert!((105..=150).contains(&px[48*320+160]));
        }
    }

    #[test]
    fn banner_blur_follows_track_order_on_adjacent_pauses() {
        if ff::ffmpeg().is_none() { return; }
        let Some(font) = paint::available().into_iter().find(|name| paint::font(name).is_some()) else { return; };
        use VideoTrack as V;
        let dir = std::env::temp_dir().join(format!("fc_tracks_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let square = dir.join("square.png");
        image::RgbaImage::from_pixel(32,32,image::Rgba([255;4])).save(&square).unwrap();
        let clip = dir.join("tone.mkv");
        let generated = ff::run(&["-f","lavfi","-i","color=white:s=32x32:r=30:d=0.3",
            "-f","lavfi","-i","sine=frequency=440:sample_rate=48000:duration=0.3",
            "-c:v","ffv1","-c:a","pcm_s16le",clip.to_str().unwrap()]);
        assert!(ff::ok(&generated),"{}",String::from_utf8_lossy(&generated.stderr));
        let banner = |x, pause:bool, video:bool| Banner {
            path: (if video { &clip } else { &square }).to_string_lossy().into_owned(),
            x, y: 0.5, w: 0.05, t: if pause { 0.3 } else { 0. },
            d: if pause { 0.3 } else { 1.8 }, max: 60., video, pause, aspect: 1.,
            anim: no_anim(), out: no_anim(), vol: 1., sound: video, blur: pause, chroma: None,
        };
        let label = |x| Text { text: "TEST".into(), font: font.clone(), size: 96., color: "Белый".into(),
            x, y: 0.2, anim: no_anim(), out: "Без анимации".into(), at: 0., length: None };
        let mut e = Edit {
            mode: "frame".into(), size: (320,180), dur: 1.2, b: 1.2, has_audio: false,
            banners: vec![banner(0.1,false,false),banner(0.4,true,true),banner(0.6,true,false),banner(0.9,false,false)],
            texts: vec![label(0.25),label(0.75)],
            subs: vec![Phrase { t0: 0., t1: 1.2, text: "SUB".into() }],
            sub: SubStyle { font, y: 0.8, anim: no_anim(), size: 86., ..Default::default() },
            ..Default::default()
        };
        assert_eq!(e.video_tracks(),vec![V::Banner(3),V::Banner(2),V::Banner(1),V::Banner(0),V::Text(1),V::Text(0),V::Subs]);
        // Переносим левую надпись и левый квадрат над обоими баннерами.
        e.track_order = vec![V::Text(0),V::Banner(0),V::Banner(2),V::Banner(1),V::Banner(3),V::Text(1),V::Subs];
        let imgs: Vec<_> = e.banners.iter().map(|b| Some(b.path.clone())).collect();
        let (graph,inputs,audio) = e.graph(&dir, &imgs);
        assert_eq!(audio,"[amx]");
        let sound = dir.join("out.pcm");
        let mut args = vec!["-filter_complex_threads","1","-f","lavfi","-i","color=black:s=320x180:r=30:d=1.2"];
        args.extend(inputs.iter().map(String::as_str));
        args.extend(["-filter_complex",&graph,"-map","[v]","-frames:v","60","-an","-pix_fmt","gray","-f","rawvideo","-",
            "-map",&audio,"-vn","-f","s16le",sound.to_str().unwrap()]);
        let result = ff::run(&args);
        assert!(ff::ok(&result),"{}",String::from_utf8_lossy(&result.stderr));
        let pcm = std::fs::read(&sound).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(pcm[..28000].iter().all(|&b| b==0) && pcm[30000..55000].iter().any(|&b| b!=0));
        assert_eq!(result.stdout.len(),54*320*180);
        for (frame,px) in result.stdout.chunks_exact(320*180).enumerate() {
            let sharp = |x:usize,y:usize| (y-24..y+24).any(|row| px[row*320+x-54..row*320+x+54].iter().any(|&v| v>225));
            let active = (9..27).contains(&frame);
            assert!(sharp(80,36) && px[90*320+32]>225, "Передний план, кадр {frame}");
            assert_eq!(sharp(240,36),!active,"Надпись, кадр {frame}");
            assert_eq!(sharp(160,142),!active,"Субтитры, кадр {frame}");
            assert_eq!(px[90*320+288]>225,!active,"Нижнее медиа, кадр {frame}");
            assert_eq!(px[90*320+128]>225,(9..18).contains(&frame),"Первый баннер, кадр {frame}");
            assert_eq!(px[90*320+192]>225,(18..27).contains(&frame),"Второй баннер, кадр {frame}");
        }
    }

    #[test]
    fn failed_export_keeps_both_source_and_previous_result() {
        let dir = std::env::temp_dir().join(format!("fc_export_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("input.mp4");
        let out = dir.join("out.mp4");
        std::fs::write(&input, b"source").unwrap();
        std::fs::write(&out, b"previous").unwrap();
        let edit = Edit {
            path: input.to_string_lossy().to_string(), a: 0.0, b: 0.1, dur: 0.1,
            ..Default::default()
        };
        assert!(edit.export(&input).unwrap_err().contains("поверх исходника"));
        assert!(edit.export(&out).unwrap_err().contains("вырезано"));
        assert_eq!(std::fs::read(&input).unwrap(), b"source");
        assert_eq!(std::fs::read(&out).unwrap(), b"previous");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_hints_never_echo_ffmpeg_input() {
        let msg = export_error(b"Permission denied: https://example.invalid/?token=test");
        assert!(msg.contains("занят"));
        assert!(!msg.contains("token"));
        assert!(export_error(b"No space left on device").contains("нет места"));
    }

    #[test]
    fn frame_shapes_keep_old_files_and_independent_slots() {
        let mut old: Edit = serde_json::from_str(r#"{"mode":"split","rects":[{"name":"Камера","rect":[0,0,1,1],"weight":40},{"name":"Игра","rect":[0,0,1,1],"weight":60}]}"#).unwrap();
        assert_eq!(old.frame_shape(0), FrameShape::Rect);
        assert_eq!(old.shape, FrameShape::Rect);
        old.rects[0].shape = FrameShape::Circle;
        old.rects[1].shape = FrameShape::Rounded;
        old.shape = FrameShape::Oval;
        let saved: Edit = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        let preset: Preset = serde_json::from_str(&serde_json::to_string(&saved.to_preset("test")).unwrap()).unwrap();
        let mut reopened = Edit::default();
        reopened.apply_preset(&preset);
        assert_eq!(reopened.frame_shape(0), FrameShape::Circle);
        assert_eq!(reopened.frame_shape(1), FrameShape::Rounded);
        reopened.mode = "fit".into();
        assert_eq!(reopened.frame_shape(0), FrameShape::Oval);
    }

    #[test]
    #[ignore = "FFmpeg"]
    fn scene_export_boundary() {
        let dir = std::env::temp_dir().join(format!("fc_scene_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input=dir.join("input.mp4");
        let out=dir.join("out.mp4");
        assert!(ff::ok(&ff::run(&["-f","lavfi","-i","color=red:s=320x180:r=30:d=2,drawbox=x=160:y=0:w=160:h=180:c=blue:t=fill","-c:v","libx264",&input.to_string_lossy()])));
        let mut e=Edit::open(&input.to_string_lossy());
        e.mode="split".into();
        e.default_rects();
        e.active=1;
        assert!(e.remove_rect());
        e.rects[0].rect=[0.,0.,0.5,1.];
        assert!(e.split_scene(1.));
        e.rects[0].rect=[0.5,0.,1.,1.];
        e.export(&out).unwrap();
        let raw=ff::run(&["-i",&out.to_string_lossy(),"-vf","scale=2:2","-pix_fmt","rgb24","-f","rawvideo","-"]);
        assert_eq!(raw.stdout.len(),60*12);
        assert!(raw.stdout[29*12]>200 && raw.stdout[30*12+2]>200);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "Проверка пикселей и длительности сохранённого видео через FFmpeg"]
    fn frame_shapes_export_matches_preview() {
        let dir = std::env::temp_dir().join(format!("fc_shapes_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("input.mp4");
        let result = ff::run(&["-f","lavfi","-i","color=c=white:s=320x180:r=30:d=0.8",
            "-c:v","libx264","-pix_fmt","yuv420p",&input.to_string_lossy()]);
        assert!(ff::ok(&result));
        let mut edit = Edit::open(&input.to_string_lossy());
        use FrameShape::*;
        for (mode, shape) in [("frame",Rect),("frame",Rounded),("frame",Circle),("frame",Oval),
                              ("frame",RoundedAt(42)),("frame",Portrait),
                              ("split",Circle),("fit",Oval),("fill",Rounded)] {
            edit.mode = mode.to_string();
            edit.shape = shape;
            edit.rects[0].shape = Circle;
            edit.rects[0].free = true;
            edit.rects[1].shape = Rounded;
            let out = dir.join(format!("{mode}_{shape:?}.mp4"));
            edit.export(&out).unwrap();
            if mode == "frame" && shape == Rect {
                edit.export(&out).unwrap();
                let ui_out = dir.join("Готовый клип.mp4");
                edit.export_new(&ui_out, &|_| {}).unwrap();
                assert!((ff::media_duration(&ui_out.to_string_lossy()) - 0.8).abs() < 0.06);
            }
            let (duration, (w,h),_) = ff::probe(&out.to_string_lossy());
            assert_eq!((w,h),edit.out_size());
            assert!((duration-0.8).abs() < 0.06, "{mode} {shape:?} {duration}");
            let raw = ff::run(&["-ss","0.25","-i",&out.to_string_lossy(),"-frames:v","1","-pix_fmt","gray","-f","rawvideo","-"]);
            assert_eq!(raw.stdout.len(), (w*h) as usize);
            let bright = |x:u32,y:u32| raw.stdout[(y*w+x) as usize] > 245;
            assert_eq!(bright(1,1),shape == Rect, "{mode} {shape:?}");
            if mode == "split" {
                assert!(bright(w/2,h/4) && bright(w/2,h*3/4));
                assert!(!bright(2,h/2+2));
            } else {
                assert!(bright(w/2,h/2));
            }
            if mode == "frame" {
                assert_eq!(bright(40,90),!matches!(shape,Circle|Portrait));
                assert_eq!(bright(19,33),matches!(shape,Rect|Rounded|RoundedAt(_)));
                if shape==Portrait {assert!(!bright(80,90) && bright(92,90));}
                if shape==RoundedAt(42) {assert!(!bright(12,12) && bright(42,12));}
                if shape==Rounded {assert!(bright(12,12));}
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tempo_preserves_every_speed_step() {
        assert_eq!(bounded_speed(0.0), 0.5);
        assert_eq!(bounded_speed(90.0), 5.0);
        assert_eq!(bounded_speed(f64::NAN), 1.0);
        for n in 50..=500 {
            let speed = n as f64 / 100.0;
            let tempo = ff::tempo_filter(speed);
            let product = tempo.split(',').map(|s| {
                let part = s.strip_prefix("atempo=").unwrap().parse::<f64>().unwrap();
                assert!((0.5..=2.0).contains(&part));
                part
            }).product::<f64>();
            assert!((product - speed).abs() < 1e-8);
        }
    }

    // У дорожек заведомо разная частота. Проверяем сам экспорт, включая
    // фильтры, а не только строку аргументов FFmpeg.
    #[test]
    #[ignore = "Требуется локальный ffmpeg"]
    fn cinema_exports_selected_voice() {
        let dir = std::env::temp_dir().join(format!("fc_voice_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("voices.mkv");
        let create = ff::run(&["-f","lavfi","-i","testsrc2=s=180x320:r=30:d=2",
            "-f","lavfi","-i","sine=frequency=440:sample_rate=48000:duration=2",
            "-f","lavfi","-i","sine=frequency=880:sample_rate=48000:duration=2",
            "-map","0:v","-map","1:a","-map","2:a","-metadata:s:a:0","language=eng",
            "-metadata:s:a:1","language=rus","-metadata:s:a:1","title=Дубляж",
            "-disposition:a:0","default","-disposition:a:1","0","-c:v","libx264","-c:a","aac",&input.to_string_lossy()]);
        assert!(ff::ok(&create),"{}",ff::err_text(&create));
        let (mut ed,voices)=Edit::open_with_voices(&input.to_string_lossy());
        assert_eq!(ed.audio_track, Some(0));
        assert_eq!(voices[1].label(1),"Русский · Дубляж");
        ed.audio_track=Some(1);
        for (i,speed) in [1.0,1.35].into_iter().enumerate() {
            let out=dir.join(format!("result{i}.mp4"));
            ed.speed=speed;
            ed.export(&out).unwrap();
            let path=out.to_string_lossy();
            assert_eq!(ff::editor_info(&path).2.len(),1);
            let audio=ff::run(&["-ss","0.25","-i",&path,"-t","1","-vn","-ac","1","-ar","48000","-f","f32le","-"]);
            assert!(ff::ok(&audio));
            let samples:Vec<_>=audio.stdout.chunks_exact(4).map(|p|f32::from_le_bytes(p.try_into().unwrap())).collect();
            let hz=samples.windows(2).filter(|s|s[0]<0. && s[1]>=0.).count();
            println!("{speed}x: {hz} Hz");
            assert!((865..=895).contains(&hz),"{hz} Hz");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "Требуются локальные ffmpeg и ffprobe"]
    fn speed_export_audio_video() {
        let dir = std::env::temp_dir().join(format!("fc_tempo_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input = dir.join("input.mp4");
        let result = ff::run(&["-f", "lavfi", "-i", "testsrc2=s=180x320:r=30:d=10",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=10",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", &input.to_string_lossy()]);
        assert!(ff::ok(&result));
        let mut e = Edit::open(&input.to_string_lossy());
        e.mode = "frame".into();
        {
            let mut player = crate::player::Player::default();
            player.set_volume(0.0);
            player.open(&e.path, e.size);
            let last = ff::run(&["-i", &e.path, "-vf", "select=eq(n\\,299)", "-frames:v",
                "1", "-an", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
            assert_eq!(last.stdout.len(), 180*320*3);
            player.seek(4.0);
            std::thread::sleep(std::time::Duration::from_millis(8));
            let started = std::time::Instant::now();
            for step in 0..=100 { player.seek(step as f64 / 10.0); }
            let submitted = started.elapsed();
            let end_frame = loop {
                if let Some(frame) = player.poll() { break frame; }
                assert!(player.pending_frame() && started.elapsed().as_secs_f64()<5.0, "last frame missing");
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            assert_eq!(end_frame.pos,10.0);
            assert!(end_frame.rgb == last.stdout, "the preview should display the last frame");
            println!("101 seeks queued in {submitted:?}, exact last frame in {:?}",started.elapsed());
            player.set_speed(5.0);
            player.play(0.0, 10.0);
            let start = std::time::Instant::now();
            let mut first: Option<f64> = None;
            let mut frames = 0;
            let mut drift = 0.0f64;
            while player.playing && start.elapsed().as_secs_f64() < 8.0 {
                if let Some(frame) = player.poll() {
                    if let Some(base) = first {
                        drift = drift.max((start.elapsed().as_secs_f64() - base - frame.pos/5.0f64).abs());
                    } else { first = Some(start.elapsed().as_secs_f64()); }
                    frames += 1;
                }
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
            let elapsed = start.elapsed().as_secs_f64() - first.unwrap();
            println!("preview 5x: {frames} frames in {elapsed:.3}s, {} max drift {drift:.3}s", player.clock_name());
            assert!(player.ended && frames >= 40 && player.pos >= 9.8 && (elapsed - 2.0).abs() < 0.40);
            let slow = dir.join("one-fps.mp4");
            let slow = slow.to_string_lossy();
            assert!(ff::ok(&ff::run(&["-f","lavfi","-i","testsrc2=s=180x320:r=1:d=3",
                "-c:v","libx264","-pix_fmt","yuv420p",&slow])));
            let reference = ff::run(&["-i",&slow,"-vf","select=eq(n\\,2)","-frames:v","1","-pix_fmt","rgb24","-f","rawvideo","-"]);
            player.open(&slow,e.size);
            player.seek(3.0);
            let begin = std::time::Instant::now();
            loop {
                if let Some(frame) = player.poll() {
                    assert!(frame.pos == 3.0 && frame.rgb == reference.stdout);
                    println!("1 fps: exact last frame in {:?}",begin.elapsed());
                    break;
                }
                assert!(player.pending_frame() && begin.elapsed().as_secs_f64()<5.0);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        for speed in [0.5, 1.0, 1.25, 1.5, 2.0, 3.75, 5.0] {
            e.speed = speed;
            let out = dir.join(format!("test_{speed}.mp4"));
            let target = e.export(&out).unwrap();
            assert!((target - 10.0 / speed).abs() < 0.001);
            let info = ff::hide(&mut std::process::Command::new("ffprobe")).args(["-v", "error", "-show_entries",
                "stream=codec_type,duration,nb_frames", "-of", "json"]).arg(&out).output().unwrap();
            let streams = serde_json::from_slice::<serde_json::Value>(&info.stdout).unwrap();
            println!("{speed}× expected {target:.3} s, {}", streams["streams"]);
            for kind in ["video", "audio"] {
                let stream = streams["streams"].as_array().unwrap().iter().find(|s| s["codec_type"] == kind).unwrap();
                let real: f64 = stream["duration"].as_str().unwrap().parse().unwrap();
                assert!((real - target).abs() < 0.04, "{kind} at {speed}× {real} vs {target}");
            }
        }
        // Те же ручки дорожек в одном проекте с паузой, вырезкой и звуком.
        e.speed = 5.0;
        e.ranges.push(Range { t0:4.0, t1:5.0, cut:true, beep: 0.0, sound: Default::default() });
        e.music = Some(Music { path:e.path.clone(), vol:0.2, at:0.5, from:0.0, dur:10.0, repeat:false, length:Some(2.0) });
        e.banners.push(Banner { path:e.path.clone(), x:0.5, y:0.5, w:0.4, t:2.0, d:1.0, max:10.0, video:true,
            pause:true, aspect:180.0/320.0, anim:"Без анимации".into(), out:"Без анимации".into(), vol:0.4, sound:true, blur:true, chroma: None });
        if let Some(font) = paint::available().into_iter().next() {
            e.texts.push(Text { text:"Заголовок".into(), font, size:28.0, color:"Белый".into(), x:0.5, y:0.15,
                anim:"Без анимации".into(), out: "Без анимации".into(), at:0.5, length:Some(2.0) });
            e.subs.push(crate::subs::Phrase { t0:1.0, t1:3.0, text:"Проверка".into() });
        }
        let out = dir.join("combined.mp4");
        let duration = e.export(&out).unwrap();
        let (actual,_,audio) = ff::probe(&out.to_string_lossy());
        println!("composite: {duration:.3} s, actual {actual:.3} s, audio {audio}");
        assert!(audio && (duration-2.0).abs()<0.001 && (actual-duration).abs()<0.04);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn caption_generation_reports_real_visible_frames_and_accepts_cancellation() {
        let dir = std::env::temp_dir().join(format!("fc_caption_meter_{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let mut edit = Edit { a: 3., b: 4., dur: 6., ..Default::default() };
        for (t0,t1) in [(0.,1.5),(2.5,3.8),(3.5,3.9),(5.,6.)] {
            edit.subs.push(crate::subs::Phrase{ t0, t1, text:"Кадр".into() });
        }
        let log = std::cell::RefCell::new(Vec::new());
        let observer = |done,total| { log.borrow_mut().push((done,total)); Ok(()) };
        let list = edit.sub_frames(&dir, 180, 1., &|t|t, &observer).unwrap().unwrap();
        assert!(list.exists());
        assert_eq!(log.into_inner(), (0..=27).map(|i|(i,27)).collect::<Vec<_>>());
        let cancel = |done,_| if done == 2 { Err("stop".into()) } else { Ok(()) };
        let err=edit.sub_frames(&dir, 180, 1., &|t|t, &cancel).unwrap_err();
        assert_eq!(err, "stop");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cuts_map_time() {
        let mut e = Edit { a: 10.0, b: 30.0, ..Default::default() };
        e.ranges = vec![Range { t0: 5.0, t1: 8.0, cut: true, beep: 0.0, sound: Default::default() }, Range { t0: 7.0, t1: 9.0, cut: true, beep: 0.0, sound: Default::default() }, Range { t0: 12.0, t1: 13.0, cut: false, beep: 0.0, sound: Default::default() }, Range { t0: 18.0, t1: 40.0, cut: true, beep: 0.0, sound: Default::default() }];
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

#[test]
fn text_overlay_distinguishes_hidden_from_failed_preparation() {
    let mut edit = Edit { b: 2., ..Default::default() };
    let hidden = std::env::temp_dir().join(format!("fc-overlay-no-parent-{:016x}", rand::random::<u64>()));
    edit.texts.push(Text { text: "Test".into(), font: String::new(), size: 14., color: "#ffffff".into(), x:0.5,y:0.5,
        anim:no_anim(), out:no_anim(), at:4.0, length:None });
    assert!(matches!(edit.text_frames(&hidden,32,32,2.,&|a|a,&[0]),Ok(None)));
    edit.texts[0].at = 0.0;
    assert!(edit.text_frames(&hidden,32,32,2.,&|a|a,&[0]).is_err());
}
