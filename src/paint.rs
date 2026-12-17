//! Рисование текста на картинках: надписи и субтитры. Одни и те же картинки идут в окно и в сохранённый клип.
use ab_glyph::{Font, FontVec, PxScale, ScaleFont, VariableFont};
use image::{Rgba, RgbaImage};
use sha2::{Digest, Sha256};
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
fn read_at(f: &mut (impl std::io::Read + std::io::Seek), off: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(std::io::SeekFrom::Start(off)).ok()?;
    let mut b = vec![0u8; len];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

/// Название шрифта (полное имя из таблицы name) и есть ли в нём кириллица (таблица OS/2).
fn font_info(f: &mut (impl std::io::Read + std::io::Seek), base: u64) -> Option<(String, bool)> {
    let head = read_at(f, base, 12)?;
    let n = be16(&head, 4)? as usize;
    if !(1..=128).contains(&n) { return None; }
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
    fonts_in(&mut f)
}

fn fonts_in(f: &mut (impl std::io::Read + std::io::Seek)) -> Vec<(u32, String, bool)> {
    let Some(head) = read_at(f, 0, 12) else { return vec![] };
    if &head[0..4] == b"ttcf" {
        let n = be32(&head, 8).unwrap_or(0).min(32) as usize;
        let Some(offs) = read_at(f, 12, n * 4) else { return vec![] };
        (0..n).filter_map(|i| {
            let o = be32(&offs, i * 4)? as u64;
            font_info(f, o).map(|(name, cyr)| (i as u32, name, cyr))
        }).collect()
    } else {
        font_info(f, 0).map(|(name, cyr)| vec![(0, name, cyr)]).unwrap_or_default()
    }
}

const MAX_IMPORT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_RENDER_FONT_BYTES: u64 = 96 * 1024 * 1024;

fn font_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    ["ttf", "otf", "ttc"].into_iter().find(|candidate| ext.eq_ignore_ascii_case(candidate))
}

fn copy_id(path: &Path) -> Option<&str> {
    let hex = path.file_stem()?.to_str()?.strip_prefix("fc-")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then_some(hex)
}

fn plain(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return false; }
    }
    !meta.file_type().is_symlink()
}

fn read_font(path: &Path, limit: u64, local_copy: bool) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    if local_copy {
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file() || !plain(&meta) { return Err(std::io::Error::other("not a local font file")); }
    }
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit || (local_copy && !plain(&meta)) {
        return Err(std::io::Error::other("invalid font size or type"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit { return Err(std::io::Error::other("font exceeds size limit")); }
    Ok(bytes)
}

fn scan_dir(dir: &Path, group: u8, local_copy: bool, out: &mut Vec<FontEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = rd.flatten().filter_map(|entry| {
        let path = entry.path();
        font_ext(&path)?;
        let meta = if local_copy { std::fs::symlink_metadata(&path) } else { std::fs::metadata(&path) }.ok()?;
        if !meta.is_file() || (local_copy && !plain(&meta)) { return None; }
        // Keep legacy fonts with existing project names ahead of new copies.
        // New-but-identically named faces gain a separate display label below.
        let new = local_copy && copy_id(&path).is_some();
        let added_at = new.then(|| meta.created().or_else(|_| meta.modified()).ok()).flatten();
        Some((new, added_at, path))
    }).collect();
    files.sort();
    for (_, _, path) in files {
        for (index, name, cyr) in fonts_in_file(&path) {
            let duplicate = out.iter().any(|e| e.name.eq_ignore_ascii_case(&name));
            let name = if duplicate {
                let Some(id) = local_copy.then(|| copy_id(&path)).flatten() else { continue };
                format!("{name} · {}-{}", &id[..8], index + 1)
            } else { name };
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
    let count = out.len();
    // Include built-in choices in duplicate detection so an imported face
    // cannot silently take over the name used by older edits.
    scan_dir(&user_fonts_dir(), 1, true, &mut out);
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        scan_dir(&PathBuf::from(local).join(r"Microsoft\Windows\Fonts"), 1, false, &mut out);
    }
    out[count..].sort_by_key(|e| (!e.cyr, e.name.to_lowercase()));
    let count = out.len();
    scan_dir(&fonts_dir(), 2, false, &mut out);
    out[count..].sort_by_key(|e| (!e.cyr, e.name.to_lowercase()));
    out
}

#[derive(Default)]
struct FontState {
    list: Option<Arc<Vec<FontEntry>>>,
    loaded: HashMap<(PathBuf, u32, bool), Option<Arc<FontVec>>>,
    generation: u64,
}
impl FontState {
    fn refresh(&mut self, fonts: Vec<FontEntry>) {
        self.list = Some(Arc::new(fonts));
        self.loaded.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}
fn font_state() -> &'static Mutex<FontState> {
    static STATE: OnceLock<Mutex<FontState>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

/// Список шрифтов: основные, свои, потом все шрифты Windows. Сканируется один раз.
pub fn list() -> Arc<Vec<FontEntry>> {
    font_state().lock().unwrap().list.get_or_insert_with(|| Arc::new(scan())).clone()
}

/// Перечитать папки и сбросить загруженные, в том числе ранее отсутствовавшие, начертания.
pub fn rescan() -> usize {
    let fresh = scan();
    let n = fresh.len();
    font_state().lock().unwrap().refresh(fresh);
    n
}

/// Copies are content-addressed so an import cannot replace an earlier file.
/// Publish a complete staged file without replacing an existing destination.
fn import_copy(dir: &Path, source: &Path) -> std::io::Result<PathBuf> {
    use std::io::{Error, Write as _};
    #[cfg(windows)]
    if source.components().next().is_some_and(|c| matches!(c, std::path::Component::Prefix(p)
        if matches!(p.kind(), std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..) | std::path::Prefix::DeviceNS(..)))) {
        return Err(Error::other("fonts must be local"));
    }
    let ext = font_ext(source).ok_or_else(|| Error::other("font extension"))?;
    let bytes = read_font(source, MAX_IMPORT_BYTES, true)?;
    let count = if bytes.get(..4) == Some(b"ttcf") {
        be32(&bytes, 8).filter(|n| (1..=32).contains(n)).ok_or_else(|| Error::other("font collection"))?
    } else { 1 };
    if !(0..count).all(|index| ab_glyph::FontRef::try_from_slice_and_index(&bytes, index).is_ok()) {
        return Err(Error::other("invalid font"));
    }
    if !fonts_in(&mut std::io::Cursor::new(&bytes)).iter().any(|(index, _, _)| *index < count) {
        return Err(Error::other("missing font name"));
    }
    std::fs::create_dir_all(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() || !plain(&meta) { return Err(Error::other("not an owned font folder")); }
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let dest = dir.join(format!("fc-{hash}.{ext}"));
    // Use the managed-file publisher (also supports Windows volumes
    // without hard links), never a truncating copy into the destination.
    let part = dir.join(format!(".fc-import-{:032x}.part", rand::random::<u128>()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
    let saved = f.write_all(&bytes);
    drop(f);
    let published = saved.and_then(|_| match crate::store::publish_created(&part, &dest) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let same = read_font(&dest, MAX_IMPORT_BYTES, true).ok().is_some_and(|stored| stored == bytes);
            if same { Ok(()) } else { Err(e) }
        }
        Err(e) => Err(e),
    });
    let _ = std::fs::remove_file(part);
    published.map(|_| dest)
}

/// Копирует файлы шрифтов в папку «Шрифты» и обновляет список.
pub fn add_files(files: &[PathBuf]) -> usize {
    let dir = user_fonts_dir();
    let successful = files.iter().filter(|file| import_copy(&dir, file).is_ok()).count();
    rescan();
    successful
}

/// Какие шрифты есть на этом компьютере: названия в порядке списка.
pub fn available() -> Vec<String> {
    list().iter().map(|e| e.name.clone()).collect()
}

pub fn font(name: &str) -> Option<Arc<FontVec>> {
    // Publish a cache entry only if the list was not refreshed while it loaded.
    // The key includes file, face index and variation, not requested text.
    let (key, generation) = {
        let mut state = font_state().lock().unwrap();
        let all = state.list.get_or_insert_with(|| Arc::new(scan()));
        let selection = all.iter().find(|e| e.name == name).or_else(|| all.first())?;
        let key = (selection.path.clone(), selection.index, selection.group == 0);
        if let Some(f) = state.loaded.get(&key) { return f.clone(); }
        (key, state.generation)
    };
    let f = read_font(&key.0, MAX_RENDER_FONT_BYTES, false).ok()
        .and_then(|b| FontVec::try_from_vec_and_index(b, key.1).ok()).map(|mut f| {
            if key.2 { f.set_variation(b"wght", 700.0); }
            Arc::new(f)
        });
    let mut state = font_state().lock().unwrap();
    if state.generation == generation { state.loaded.insert(key, f.clone()); }
    f
}

#[cfg(test)]
mod import_tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    #[test]
    fn imports_two_different_faces_with_the_same_file_name_without_replacing_either() {
        let temp = Tmp(std::env::temp_dir().join(format!("fc-font-import-{:016x}", rand::random::<u64>())));
        for name in ["one", "two"] { std::fs::create_dir_all(temp.0.join(name)).unwrap(); }
        let mut candidates = egui::FontDefinitions::default().font_data.into_values().filter(|data| {
            ab_glyph::FontRef::try_from_slice(data.font.as_ref().as_ref()).is_ok()
        });
        let a = candidates.next().unwrap();
        let b = candidates.find(|data| data.font.as_ref().as_ref() != a.font.as_ref().as_ref()).unwrap();
        let f1 = temp.0.join("one/face.ttf");
        let f2 = temp.0.join("two/face.ttf");
        let dest = temp.0.join("owned");
        std::fs::write(&f1, a.font.as_ref().as_ref()).unwrap();
        std::fs::write(&f2, b.font.as_ref().as_ref()).unwrap();
        let p1 = import_copy(&dest, &f1).unwrap();
        let p2 = import_copy(&dest, &f2).unwrap();
        assert_ne!(p1, p2);
        assert_eq!(std::fs::read(&p1).unwrap(), std::fs::read(&f1).unwrap());
        assert_eq!(std::fs::read(&p2).unwrap(), std::fs::read(&f2).unwrap());
        assert_eq!(import_copy(&dest, &f1).unwrap(), p1);
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
        let entries = &mut vec![];
        scan_dir(&dest, 1, true, entries);
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn refreshing_the_render_font_list_clears_stale_hits_and_remembered_misses() {
        let key = (PathBuf::from("face.ttf"), 1, false);
        let mut state = FontState::default();
        state.loaded.insert(key, None);
        state.refresh(vec![]);
        assert!(state.loaded.is_empty());
        assert_eq!(state.generation, 1);
        assert!(state.list.as_ref().unwrap().is_empty());
    }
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
