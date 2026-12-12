//! Рисование текста на картинках: надписи и субтитры. Одни и те же картинки идут в окно и в сохранённый клип.
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, VariableFont};
use image::{Rgba, RgbaImage};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Шрифты Windows для надписей: название и файл. Bahnschrift берётся жирным начертанием.
pub const FONT_FILES: &[(&str, &str)] = &[
    ("Impact", "impact.ttf"),
    ("Bahnschrift Bold", "bahnschrift.ttf"),
    ("Arial Black", "ariblk.ttf"),
    ("Arial Bold", "arialbd.ttf"),
    ("Segoe UI Bold", "segoeuib.ttf"),
    ("Comic Sans", "comicbd.ttf"),
    ("Verdana Bold", "verdanab.ttf"),
];

pub const COLORS: &[(&str, [u8; 3])] = &[
    ("Белый", [255, 255, 255]), ("Жёлтый", [255, 212, 0]), ("Золотой", [255, 184, 28]), ("Оранжевый", [255, 128, 0]), ("Красный", [255, 59, 59]),
    ("Розовый", [255, 92, 170]), ("Фиолетовый", [160, 92, 255]), ("Голубой", [64, 190, 255]), ("Бирюзовый", [0, 222, 190]), ("Зелёный", [60, 222, 92]),
    ("Лаймовый", [190, 255, 40]), ("Чёрный", [0, 0, 0]),
];

/// Цвет по названию из списка или свой цвет в виде «#rrggbb» (из палитры).
pub fn color(name: &str) -> [u8; 3] {
    if let Some(h) = name.strip_prefix('#') {
        if h.len() == 6 {
            if let Ok(v) = u32::from_str_radix(h, 16) {
                return [(v >> 16) as u8, (v >> 8) as u8, v as u8];
            }
        }
    }
    COLORS.iter().find(|c| c.0 == name).map(|c| c.1).unwrap_or([255, 255, 255])
}

pub fn fonts_dir() -> PathBuf {
    PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts")
}

/// Шрифт из списка: название, файл, номер в коллекции .ttc, есть ли кириллица, откуда взят.
#[derive(Clone, Debug)]
pub struct FontEntry {
    pub name: String,
    pub path: PathBuf,
    pub index: u32,
    pub cyr: bool,
    /// 0 — основные (жирные для клипов), 1 — свои из папки «Шрифты», 2 — остальные шрифты Windows
    pub group: u8,
}

/// Папка для своих шрифтов: что туда положили (.ttf, .otf, .ttc), появится в списке.
pub fn user_fonts_dir() -> PathBuf {
    let p = crate::store::app_dir().join("Шрифты");
    let _ = std::fs::create_dir_all(&p);
    p
}

fn be16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?]))
}

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
}

/// Читает кусок файла: только нужные таблицы, чтобы не грузить большие шрифты целиком.
fn read_at(f: &mut std::fs::File, off: u64, len: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut b = vec![0u8; len];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// Название шрифта (полное имя из таблицы name) и есть ли в нём кириллица (таблица OS/2).
fn font_info(f: &mut std::fs::File, base: u64) -> Option<(String, bool)> {
    let head = read_at(f, base, 12)?;
    let n = be16(&head, 4)? as usize;
    let dir = read_at(f, base + 12, n * 16)?;
    let mut name_t = None;
    let mut os2_t = None;
    for i in 0..n {
        let o = i * 16;
        let tag = &dir[o..o + 4];
        let (off, len) = (be32(&dir, o + 8)? as u64, be32(&dir, o + 12)? as usize);
        if tag == b"name" {
            name_t = Some((off, len));
        } else if tag == b"OS/2" {
            os2_t = Some((off, len));
        }
    }
    let (off, len) = name_t?;
    let nt = read_at(f, off, len.min(1 << 20))?;
    let count = be16(&nt, 2)? as usize;
    let store = be16(&nt, 4)? as usize;
    let mut best: Option<(i32, String)> = None;
    for i in 0..count {
        let r = 6 + i * 12;
        let (plat, enc, lang, id) = (be16(&nt, r)?, be16(&nt, r + 2)?, be16(&nt, r + 4)?, be16(&nt, r + 6)?);
        let (l, o) = (be16(&nt, r + 8)? as usize, be16(&nt, r + 10)? as usize);
        if id != 4 && id != 1 {
            continue;
        }
        let raw = nt.get(store + o..store + o + l)?;
        let text = if plat == 3 || plat == 0 {
            let u: Vec<u16> = raw.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        } else if plat == 1 && enc == 0 {
            raw.iter().map(|&c| c as char).collect()
        } else {
            continue;
        };
        // полное имя на английском лучше всего, потом русское, потом что есть
        let score = (if id == 4 { 10 } else { 0 }) + match (plat, lang) {
            (3, 0x409) => 5,
            (3, 0x419) => 4,
            (3, _) | (0, _) => 2,
            _ => 1,
        };
        if !text.trim().is_empty() && best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, text.trim().to_string()));
        }
    }
    let cyr = os2_t.and_then(|(o, l)| if l >= 46 { read_at(f, o, 46) } else { None }).and_then(|b| be32(&b, 42)).map(|r| r & (1 << 9) != 0).unwrap_or(true);
    best.map(|b| (b.1, cyr))
}

/// Все шрифты файла: у .ttc их несколько.
fn fonts_in_file(path: &Path) -> Vec<(u32, String, bool)> {
    let Ok(mut f) = std::fs::File::open(path) else { return vec![] };
    let Some(head) = read_at(&mut f, 0, 12) else { return vec![] };
    if &head[0..4] == b"ttcf" {
        let n = be32(&head, 8).unwrap_or(0).min(32) as usize;
        let Some(offs) = read_at(&mut f, 12, n * 4) else { return vec![] };
        (0..n).filter_map(|i| {
            let o = be32(&offs, i * 4)? as u64;
            font_info(&mut f, o).map(|(name, cyr)| (i as u32, name, cyr))
        }).collect()
    } else {
        font_info(&mut f, 0).map(|(name, cyr)| vec![(0, name, cyr)]).unwrap_or_default()
    }
}

fn scan_dir(dir: &Path, group: u8, out: &mut Vec<FontEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| ["ttf", "otf", "ttc"].contains(&x.to_string_lossy().to_lowercase().as_str())))
        .collect();
    files.sort();
    for path in files {
        for (index, name, cyr) in fonts_in_file(&path) {
            if !out.iter().any(|e| e.name.eq_ignore_ascii_case(&name)) {
                out.push(FontEntry { name, path: path.clone(), index, cyr, group });
            }
        }
    }
}

fn scan() -> Vec<FontEntry> {
    let mut out: Vec<FontEntry> = FONT_FILES
        .iter()
        .filter(|f| fonts_dir().join(f.1).is_file())
        .map(|f| FontEntry { name: f.0.into(), path: fonts_dir().join(f.1), index: 0, cyr: true, group: 0 })
        .collect();
    let mut own = vec![];
    scan_dir(&user_fonts_dir(), 1, &mut own);
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        scan_dir(&PathBuf::from(local).join(r"Microsoft\Windows\Fonts"), 1, &mut own);
    }
    let mut sys = vec![];
    scan_dir(&fonts_dir(), 2, &mut sys);
    for list in [own, sys] {
        let mut list: Vec<FontEntry> = list.into_iter().filter(|e| !out.iter().any(|o| o.name.eq_ignore_ascii_case(&e.name))).collect();
        list.sort_by_key(|e| (!e.cyr, e.name.to_lowercase()));
        out.extend(list);
    }
    out
}

fn list_cell() -> &'static Mutex<Option<Arc<Vec<FontEntry>>>> {
    static LIST: OnceLock<Mutex<Option<Arc<Vec<FontEntry>>>>> = OnceLock::new();
    LIST.get_or_init(Default::default)
}

/// Список шрифтов: основные, свои, потом все шрифты Windows. Сканируется один раз.
pub fn list() -> Arc<Vec<FontEntry>> {
    let mut l = list_cell().lock().unwrap();
    l.get_or_insert_with(|| Arc::new(scan())).clone()
}

/// Перечитать папки шрифтов (после того как добавили свои).
pub fn rescan() -> usize {
    let fresh = Arc::new(scan());
    let n = fresh.len();
    *list_cell().lock().unwrap() = Some(fresh);
    n
}

/// Копирует файлы шрифтов в папку «Шрифты» и обновляет список. Возвращает, сколько добавлено.
pub fn add_files(files: &[PathBuf]) -> usize {
    let dir = user_fonts_dir();
    let n = files.iter().filter(|f| f.file_name().is_some_and(|name| std::fs::copy(f, dir.join(name)).is_ok())).count();
    rescan();
    n
}

/// Какие шрифты есть на этом компьютере: названия в порядке списка.
pub fn available() -> Vec<String> {
    list().iter().map(|e| e.name.clone()).collect()
}

pub fn font(name: &str) -> Option<Arc<FontVec>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<FontVec>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(f) = cache.lock().unwrap().get(name) {
        return f.clone();
    }
    let all = list();
    let e = all.iter().find(|e| e.name == name).or_else(|| all.first())?;
    let main = e.group == 0;
    let f = std::fs::read(&e.path).ok().and_then(|b| FontVec::try_from_vec_and_index(b, e.index).ok()).map(|mut f| {
        // основные шрифты берутся жирными; у своих начертание как в файле
        if main {
            f.set_variation(b"wght", 700.0);
        }
        Arc::new(f)
    });
    cache.lock().unwrap().insert(name.into(), f.clone());
    f
}

/// Ширина строки в пикселях.
pub fn width(f: &FontVec, size: f32, text: &str) -> f32 {
    let sf = f.as_scaled(PxScale::from(size));
    let mut w = 0.0;
    let mut prev = None;
    for ch in text.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            w += sf.kern(p, id);
        }
        w += sf.h_advance(id);
        prev = Some(id);
    }
    w
}

/// Высота заглавных букв и опускания: (ascent, descent) от базовой линии.
pub fn vmetrics(f: &FontVec, size: f32) -> (f32, f32) {
    let sf = f.as_scaled(PxScale::from(size));
    (sf.ascent(), sf.descent())
}

/// Маска покрытия текста: ширина, высота и значения 0..1. Базовая линия на `base` от верха маски.
fn mask(f: &FontVec, size: f32, text: &str, pad: i32) -> (usize, usize, Vec<f32>, f32) {
    let sf = f.as_scaled(PxScale::from(size));
    let (asc, desc) = (sf.ascent(), sf.descent());
    let w = (width(f, size, text).ceil() as i32 + pad * 2).max(1) as usize;
    let h = ((asc - desc).ceil() as i32 + pad * 2).max(1) as usize;
    let base = pad as f32 + asc;
    let mut m = vec![0f32; w * h];
    let mut x = pad as f32;
    let mut prev = None;
    for ch in text.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            x += sf.kern(p, id);
        }
        let g = id.with_scale_and_position(PxScale::from(size), ab_glyph::point(x, base));
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| {
                let px = b.min.x as i32 + gx as i32;
                let py = b.min.y as i32 + gy as i32;
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let i = py as usize * w + px as usize;
                    m[i] = (m[i] + c).min(1.0);
                }
            });
        }
        x += sf.h_advance(id);
        prev = Some(id);
    }
    (w, h, m, base)
}

/// Расширяет маску на r пикселей (обводка): квадрат и ромб вместе дают почти круг.
fn dilate(w: usize, h: usize, m: &[f32], r: usize) -> Vec<f32> {
    if r == 0 {
        return m.to_vec();
    }
    let mut a = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (lo, hi) = (x.saturating_sub(r), (x + r).min(w - 1));
            a[y * w + x] = m[y * w + lo..=y * w + hi].iter().copied().fold(0.0, f32::max);
        }
    }
    let mut sq = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (lo, hi) = (y.saturating_sub(r), (y + r).min(h - 1));
            let mut v = 0f32;
            for yy in lo..=hi {
                v = v.max(a[yy * w + x]);
            }
            sq[y * w + x] = v;
        }
    }
    // срезаем углы квадрата ромбом радиуса r*1.41, чтобы обводка была круглее
    let rr = (r as f32 * 1.41) as i32;
    let mut out = sq.clone();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let i = (y as usize) * w + x as usize;
            if sq[i] <= m[i] {
                continue;
            }
            let mut v = 0f32;
            'o: for dy in -(r as i32)..=(r as i32) {
                let yy = y + dy;
                if yy < 0 || yy >= h as i32 {
                    continue;
                }
                let span = rr - dy.abs();
                for dx in [-span.min(r as i32), 0, span.min(r as i32)] {
                    let xx = x + dx;
                    if xx >= 0 && xx < w as i32 {
                        v = v.max(m[yy as usize * w + xx as usize]);
                        if v >= 1.0 {
                            break 'o;
                        }
                    }
                }
            }
            out[i] = v.max(sq[i] * 0.85);
        }
    }
    out
}

fn blend(img: &mut RgbaImage, x: i32, y: i32, c: [u8; 3], a: f32) {
    if a <= 0.0 || x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let p = img.get_pixel_mut(x as u32, y as u32);
    let sa = a.min(1.0);
    let da = p[3] as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return;
    }
    for k in 0..3 {
        p[k] = ((c[k] as f32 * sa + p[k] as f32 * da * (1.0 - sa)) / oa).round() as u8;
    }
    p[3] = (oa * 255.0).round() as u8;
}

pub struct TextStyle {
    pub fill: [u8; 3],
    pub stroke: Option<([u8; 3], usize)>,
    pub alpha: f32,
}

/// Рисует строку: левый край x, базовая линия y. Возвращает ширину.
pub fn draw(img: &mut RgbaImage, f: &FontVec, size: f32, text: &str, x: f32, y: f32, st: &TextStyle) -> f32 {
    let pad = st.stroke.map(|s| s.1 as i32 + 2).unwrap_or(2);
    draw_padded(img, f, size, text, x, y, st, pad)
}

/// Надписи могут выступать за ширину набора. Маске нужны те же поля, что и слою.
pub fn draw_padded(img: &mut RgbaImage, f: &FontVec, size: f32, text: &str, x: f32, y: f32, st: &TextStyle, pad: i32) -> f32 {
    let (w, h, m, base) = mask(f, size, text, pad);
    let ox = (x - pad as f32).round() as i32;
    let oy = (y - base).round() as i32;
    if let Some((sc, r)) = st.stroke {
        let s = dilate(w, h, &m, r);
        for yy in 0..h {
            for xx in 0..w {
                blend(img, ox + xx as i32, oy + yy as i32, sc, s[yy * w + xx] * st.alpha);
            }
        }
    }
    for yy in 0..h {
        for xx in 0..w {
            blend(img, ox + xx as i32, oy + yy as i32, st.fill, m[yy * w + xx] * st.alpha);
        }
    }
    w as f32 - pad as f32 * 2.0
}

pub fn fill_rounded(img: &mut RgbaImage, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, c: Rgba<u8>) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    for y in (y0.floor() as i32).max(0)..(y1.ceil() as i32).min(h) {
        for x in (x0.floor() as i32).max(0)..(x1.ceil() as i32).min(w) {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = fx.clamp(x0 + r, x1 - r);
            let cy = fy.clamp(y0 + r, y1 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let a = (r - d + 0.5).clamp(0.0, 1.0);
            if a > 0.0 {
                blend(img, x, y, [c[0], c[1], c[2]], a * c[3] as f32 / 255.0);
            }
        }
    }
}
