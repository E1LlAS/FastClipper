//! App-owned UI-font copies. Never read or remove a path derived from a display name.
use sha2::{Digest, Sha256};
use skrifa::{MetadataProvider as _, instance::{LocationRef, Size}, outline::{DrawSettings, Hinting, OutlinePen}};
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_FONTS: usize = 12;
const KEY_PREFIX: &str = "file:";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImportedFont {
    pub sha256: String,
    pub label: String,
}

impl ImportedFont {
    pub fn key(&self) -> String { format!("{KEY_PREFIX}{}", self.sha256) }

    pub fn display_name(&self) -> String { crate::tf!("Файл: {}", clean_label(&self.label)) }
}

pub fn selected<'a>(fonts: &'a [ImportedFont], key: &str) -> Option<&'a ImportedFont> {
    let digest = key.strip_prefix(KEY_PREFIX).filter(|s| is_digest(s))?;
    fonts.iter().take(MAX_FONTS).find(|font| font.sha256 == digest)
}

pub fn directory() -> PathBuf { crate::store::app_dir().join("ui-fonts") }

fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn clean_label(label: &str) -> String {
    let name: String = label.chars()
        .filter(|&c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
        .take(64).collect();
    if name.trim().is_empty() { crate::t("Мой шрифт").into() } else { name.trim().to_owned() }
}

fn app_copy(dir: &Path, sha256: &str) -> Option<PathBuf> {
    is_digest(sha256).then(|| dir.join(format!("{sha256}.font")))
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points can redirect an apparent local path.
        if meta.file_attributes() & 0x400 != 0 { return true; }
    }
    meta.file_type().is_symlink()
}

fn directory_exists(dir: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => Ok(()),
        Ok(_) => Err(std::io::Error::other(crate::t("не обычная папка"))),
        Err(error) => Err(error),
    }
}

fn read_local(path: &Path, max: u64) -> Result<Vec<u8>, &'static str> {
    let info = fs::symlink_metadata(path).map_err(|_| crate::t("Не удалось открыть файл шрифта."))?;
    if !info.is_file() || is_link(&info) {
        return Err(crate::t("Выбери обычный локальный файл шрифта, не ссылку."));
    }
    let file = fs::File::open(path).map_err(|_| crate::t("Не удалось прочитать файл шрифта."))?;
    let opened = file.metadata().map_err(|_| crate::t("Не удалось прочитать файл шрифта."))?;
    if !opened.is_file() || is_link(&opened) {
        return Err(crate::t("Выбери обычный локальный файл шрифта, не ссылку."));
    }
    if opened.len() > max { return Err(crate::t("Файл шрифта больше 16 МБ.")); }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).map_err(|_| crate::t("Не удалось прочитать файл шрифта."))?;
    if bytes.len() as u64 > max { return Err(crate::t("Файл шрифта больше 16 МБ.")); }
    Ok(bytes)
}

#[derive(Default)]
struct OutlineProbe {
    points: usize,
    invalid: bool,
}
impl OutlineProbe {
    fn point(&mut self, x: f32, y: f32) {
        self.points += 1;
        self.invalid |= !x.is_finite() || !y.is_finite() || x.abs() > 4096. || y.abs() > 4096.;
    }
}
impl OutlinePen for OutlineProbe {
    fn move_to(&mut self, x: f32, y: f32) { self.point(x,y); }
    fn line_to(&mut self, x: f32, y: f32) { self.point(x,y); }
    fn quad_to(&mut self, x: f32, y: f32, x1: f32, y1: f32) { self.point(x,y); self.point(x1,y1); }
    fn curve_to(&mut self, x: f32, y: f32, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.point(x,y); self.point(x1,y1); self.point(x2,y2);
    }
    fn close(&mut self) {}
}

/// Test table bounds, Unicode mapping, metrics and representative outlines in egui's reader.
fn validate(bytes: &[u8]) -> Option<bool> {
    if !matches!(bytes.get(..4)?, b"\0\x01\0\0" | b"OTTO" | b"true") { return None; }
    let tables = u16::from_be_bytes(bytes.get(4..6)?.try_into().ok()?) as usize;
    if !(1..=128).contains(&tables) { return None; }
    let table_dir = bytes.get(12..12 + 16 * tables)?;
    for table in table_dir.chunks_exact(16) {
        let start = u32::from_be_bytes(table[8..12].try_into().ok()?) as usize;
        let len = u32::from_be_bytes(table[12..16].try_into().ok()?) as usize;
        bytes.get(start..start.checked_add(len)?)?;
    }
    let font = skrifa::FontRef::new(bytes).ok()?;
    let charmap = font.charmap();
    let outlines = font.outline_glyphs();
    outlines.format()?;
    let size = Size::new(16.);
    let loc = LocationRef::default();
    let metrics = font.metrics(size, loc);
    if ![metrics.ascent, metrics.descent, metrics.leading].into_iter().all(|v| v.is_finite() && v.abs() < 1024.)
        || metrics.ascent - metrics.descent <= 1.0 {
        return None;
    }
    let mut seen = 0;
    for c in "AaBбЁёЖжЯя0129".chars() {
        let Some(glyph) = charmap.map(c).filter(|&id| id != skrifa::GlyphId::NOTDEF) else { continue; };
        let mut probe = OutlineProbe::default();
        let outline = outlines.get(glyph)?;
        if outline.draw_memory_size(Hinting::None) > 1024 * 1024 { return None; }
        outline.draw(DrawSettings::unhinted(size, loc), &mut probe).ok()?;
        if probe.invalid || probe.points > 16384 { return None; }
        seen += usize::from(probe.points > 0);
    }
    // A symbol-only or blank face cannot change text in the UI.
    if seen == 0 { return None; }
    Some(super::RUSSIAN.chars().all(|c| charmap.map(c).is_some_and(|id| id != skrifa::GlyphId::NOTDEF)))
}

pub(super) fn load(dir: &Path, font: &ImportedFont) -> Option<(Vec<u8>, bool)> {
    directory_exists(dir).ok()?;
    let bytes = read_local(&app_copy(dir, &font.sha256)?, MAX_BYTES).ok()?;
    if digest(&bytes) != font.sha256 { return None; }
    let has_cyrillic = validate(&bytes)?;
    Some((bytes, has_cyrillic))
}

pub fn import(dir: &Path, source: &Path, fonts: &[ImportedFont]) -> Result<ImportedFont, &'static str> {
    #[cfg(windows)]
    if source.components().next().is_some_and(|c| matches!(c, std::path::Component::Prefix(prefix)
        if matches!(prefix.kind(), std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..) | std::path::Prefix::DeviceNS(..)))) {
        return Err(crate::t("Выбери файл с этого компьютера, не с сетевого адреса."));
    }
    let ext = source.extension().and_then(|s| s.to_str()).unwrap_or_default();
    if !ext.eq_ignore_ascii_case("ttf") && !ext.eq_ignore_ascii_case("otf") {
        return Err(crate::t("Выбери шрифт в формате .TTF или .OTF."));
    }
    let bytes = read_local(source, MAX_BYTES)?;
    validate(&bytes).ok_or(crate::t("Не удалось открыть шрифт. Нужен исправный файл .TTF или .OTF."))?;
    let sha256 = digest(&bytes);
    let known = fonts.iter().take(MAX_FONTS).find(|font| font.sha256 == sha256);
    if known.is_none() && fonts.len() >= MAX_FONTS {
        return Err(crate::t("Можно добавить до 12 шрифтов. Удали ненужный и повтори."));
    }
    let font = known.cloned().unwrap_or_else(|| ImportedFont {
        sha256,
        label: clean_label(&source.file_stem().unwrap_or_default().to_string_lossy()),
    });
    let io_error = crate::t("Не удалось сохранить копию шрифта.");
    let owned = app_copy(dir, &font.sha256).ok_or(io_error)?;
    fs::create_dir_all(dir).map_err(|_| io_error)?;
    directory_exists(dir).map_err(|_| io_error)?;
    if load(dir, &font).is_some() { return Ok(font); }

    let tmp = dir.join(format!(".import-{:032x}.part", rand::random::<u128>()));
    let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|_| io_error)?;
    let written = output.write_all(&bytes).and_then(|_| output.sync_all());
    drop(output);
    if written.and_then(|_| fs::rename(&tmp, &owned)).is_err() {
        let _ = fs::remove_file(tmp);
        return Err(io_error);
    }
    Ok(font)
}

pub fn remove(dir: &Path, font: &ImportedFont) -> Result<(), &'static str> {
    let error = crate::t("Не удалось удалить копию шрифта.");
    match directory_exists(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(error),
    }
    let path = app_copy(dir, &font.sha256).ok_or(error)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(error),
    }
}
