//! Экран редактора: ролик с рамками, шкала времени, инструменты и окно «Что получится».
use crate::w::{GlassCombo as _, GlassUi as _};
use crate::censor::{self, Sound};
use crate::edit::{self, Banner, Edit, Layer, Presets, Rect4, Src, Text, MODES, SUB_ANIMS, TEXT_ANIMS};
use crate::engine::{Engine, Event, Notice, RenderedClip};
use crate::extra;
use crate::{edit::FrameShape, frame_ui};
use crate::library::Library;
use crate::paint;
use crate::player::Player;
use crate::store::{self, Clip, Shared};
use crate::subs::{self, Phrase};
use crate::w::{self, Kind, Pal};
use egui::{pos2, vec2, Align2, Color32, ColorImage, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

mod projects;
mod background;
mod open;
mod camera;
mod undo;
mod workspace;
mod favorites;
use favorites::Favorite;
mod hints;
mod transport;
mod sound;
mod playback;
mod source_view;
mod speech;
mod captions;
mod chat;
mod media;
mod tools;
mod output;
mod qa;
pub(crate) mod file_drop;
mod asset_preview;
mod autosave;
mod commands;
mod view_modes;
mod safe_zones;
mod framing;
use crate::bindings::Action as KeyAction;
mod overlays;
mod studio;
pub(crate) mod sequence;
mod placement;
mod tracks;
mod timeline;
mod canvas;
mod track_selection;
mod camera_motion;
mod speech_trim;
mod speaker_colors;
mod translation;
mod subtitle_panel;
mod caption_rows;
mod scenes;
mod snap;
use edit::VideoTrack;
use overlays::{Timing, BlurDrag};

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimelineGroup { Audio, More }

#[derive(Default)]
struct TimelineTools {
    open: Option<TimelineGroup>,
    restore: Option<TimelineGroup>,
    keys: [Option<egui::Id>; 6],
    clicked_item: bool,
}

const TOOLS: &[&str] = &["Рамки", "Надписи", "Субтитры", "Медиа", "Фоновое видео", "Картинка", "Размытие", "Чат"];
const CHAT_TOOL: usize = 7;
// Keep saved tool identifiers stable, but group text and chat in the toolbar.
const TOOL_ORDER: [usize; TOOLS.len()] = [0, 1, 2, CHAT_TOOL, 3, 4, 5, BLUR_TOOL];
const BLUR_TOOL: usize = 6;
/// Ширина колонки подписей в панелях инструментов: поля встают ровно друг под другом.
const TOOL_LABEL: f32 = 92.0;
/// Ниже этой высоты «Что получится» не сжимается: дальше прокручивается то, что стоит под ним.
// Below this, three fixed-width columns leave too little room for editor controls.
const EDITOR_REFLOW_WIDTH: f32 = 940.;
// Keep the timeline at least 400 pt and the inspector at least 340 pt before switching to pages.
const EDITOR_TABBED_WIDTH: f32 = 760.;
/// Высота поля описания: две с половиной строки, длинный текст прокручивается внутри и не толкает кнопки вниз.
const DESC_H: f32 = 46.0;
/// Высота шкалы времени: метки, отрезок клипа и три дорожки.
/// Сколько шагов помнит «Отменить».
const UNDO_MAX: usize = 50;
/// Затемнение ролика вне рамок: видно, что попадёт в клип.
const DIM: u8 = 120;
/// Тёмная подложка под линиями и ручками: они читаются на любом кадре и при любом цвете акцента.
const UNDER: u8 = 150;

// A common stage for source and output, sharing a single time ruler.
fn studio_columns(area:Rect, wide_output:bool)->[Rect;3] {
    let gap=12.;
    let inspector=(area.width()*0.275).clamp(304.,388.);
    let stage=(area.width()-inspector-gap*2.).max(0.);
    // Equal-height 16:9 and 9:16 pictures share their width in a 256:81
    // ratio. Retain the compact layout, but let a large portrait preview
    // use the available screen instead of stopping at a fixed 342 points.
    let equal_height = stage * (81. / 337.);
    let height_limit = (area.height() - 214.).max(0.) * 9. / 16.;
    let portrait_limit = equal_height.min(height_limit).max(342.);
    let output = if wide_output { stage * 0.47 } else {
        (stage * 0.31).clamp(202., portrait_limit).min(stage * 0.49)
    };
    let left=Rect::from_min_size(area.min,vec2(stage-output,area.height()));
    let mid=Rect::from_min_size(pos2(left.right()+gap,area.top()),vec2(output,area.height()));
    let right=Rect::from_min_max(pos2(mid.right()+gap,area.top()),area.max);
    [left,mid,right]
}

#[test]
fn studio_keeps_both_monitors_and_the_inspector_separate() {
    for w in [940.,1060.,1250.,1400.,1750.,2392.,3672.] {
        for wide in [false,true] {
            let area=Rect::from_min_size(pos2(16.,110.),vec2(w,485.));
            let [source,result,tools]=studio_columns(area,wide);
            assert_eq!(source.left(),area.left());
            assert_eq!(tools.right(),area.right());
            assert!((result.left()-source.right()-12.).abs()<0.01);
            assert!((tools.left()-result.right()-12.).abs()<0.01);
            assert!([source,tools,result].iter().all(|r| r.top()==area.top() && r.height()==area.height()));
            assert!(source.width()>result.width());
            assert!(tools.width()>=303.99 && result.width()>=201.99);
        }
    }
}

#[test]
fn large_monitor_uses_two_legible_previews_without_stealing_inspector_width() {
    for (width, height) in [(2392.,1200.), (3672.,1900.)] {
        let area=Rect::from_min_size(egui::Pos2::ZERO,vec2(width,height));
        let [source,result,tools]=studio_columns(area,false);
        assert!(result.width() > 465.);
        assert!((source.width()*9./16. - result.width()*16./9.).abs() < 0.1);
        assert!((tools.width()-388.).abs()<0.1);
        let short=Rect::from_min_size(area.min,vec2(width,530.));
        assert_eq!(studio_columns(short,false)[1].width(),342.);
        assert_eq!(studio_columns(area,true)[1].width(),studio_columns(short,true)[1].width());
    }
}

/// За что взяли рамку на ролике.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Body,
    /// уголок: 0 — левый верхний, 1 — правый верхний, 2 — левый нижний, 3 — правый нижний
    Corner(usize),
    /// сторона: 0 — левая, 1 — правая, 2 — верхняя, 3 — нижняя
    Edge(usize),
}

#[derive(Clone, Copy)]
enum Grab {
    Move(usize, [f64; 2], edit::Rect4),
    Size(usize, [f64; 2]),
    /// сторона рамки со свободной обрезкой: номер рамки и сторона, как в Part::Edge
    Edge(usize, usize),
    New([f64; 2]),
}

/// Что выбрано на шкале времени из действий над временем: вырезанный кусок, кусок без звука или аудио.
#[derive(Clone, Copy, PartialEq)]
enum TimeSel {
    Range(usize),
    Music,
}

/// Слова меняются только при загрузке, распознавании, удалении фраз и отмене.
/// Во время воспроизведения сверяем только занятые интервалы и версию словаря.
struct CensorMatches {
    revision: u64,
    trim: (f64, f64),
    occupied: Vec<(f64, f64)>,
    proposed: Vec<edit::Range>,
}

impl CensorMatches {
    fn current(&self, edit: &Edit, revision: u64) -> bool {
        self.revision == revision && self.trim == (edit.a, edit.b)
            && self.occupied.len() == edit.ranges.len()
            && self.occupied.iter().copied().eq(edit.ranges.iter().map(|r| (r.t0, r.t1)))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LineDrag {
    A(f64),
    B(f64),
    Pos,
    /// кусок: номер, что тянем (0 — целиком, 1 — начало, 2 — конец), смещение от начала куска
    Range(usize, u8, f64),
    /// аудио: смещение от места, где оно включается
    Music(u8, f64),
    Banner(usize, u8, f64, f64, f64),
    /// фраза субтитров: номер, что тянем (0 — целиком, 1 — начало, 2 — конец), смещение от начала фразы
    Sub(usize, u8, f64),
    /// Снимок на момент нажатия сохраняет исходную длину даже у края шкалы.
    Overlay(Layer, u8, f64, Timing),
}

#[derive(Clone, Copy, PartialEq)]
enum Lane { Banner, Text, Sub, Music, Blur }

/// 0 — перенос, 1 — левый край, 2 — правый. У короткой полосы
/// оставляем середину свободной, ручки выбранной полосы выносим наружу.
fn lane_hit(items: &[(f32, f32)], selected: Option<usize>, px: f32, l: f32, r: f32) -> Option<(usize, u8)> {
    lane_hit_where(items, selected, px, l, r, |_| true)
}

fn lane_hit_where(
    items: &[(f32, f32)], selected: Option<usize>, px: f32, l: f32, r: f32,
    in_row: impl Fn(usize) -> bool,
) -> Option<(usize, u8)> {
    let hit = |i: usize, outside: bool| {
        let &(a,b) = items.get(i)?;
        if !in_row(i) { return None; }
        if a > r || b < l { return None; }
        let narrow = b - a < 28.0;
        // Координаты совпадают с нарисованной полосой, включая минимальную ширину.
        // У короткой полосы даже её крайняя видимая точка доступна для переноса.
        if narrow && (a..=b).contains(&px) { return Some((i,0)); }
        let pad = if narrow { 0.0 } else { 8.0 };
        let outer = if outside { 9.0 } else { 0.0 };
        if a >= l && px >= a - outer && px <= a + pad { return Some((i,1)); }
        if b <= r && px <= b + outer && px >= b - pad { return Some((i,2)); }
        (px >= a && px <= b).then_some((i,0))
    };
    selected.and_then(|i| hit(i,true))
        .or_else(|| (0..items.len()).rev().find_map(|i| hit(i,false)))
        .or_else(|| (0..items.len()).rev().find_map(|i| hit(i,true)))
}

fn grips(painter: &egui::Painter, rect: Rect, ends: (f32,f32), l: f32, r: f32, color: Color32) {
    for (edge, dir) in [(ends.0, -1.0), (ends.1, 1.0)] {
        if !(l..=r).contains(&edge) { continue; }
        let shift = if ends.1 - ends.0 < 28.0 { 4.0 } else { -2.0 };
        let grip = Rect::from_center_size(pos2(edge + shift*dir, rect.center().y), vec2(7.0, rect.height()-2.0));
        painter.rect_filled(grip, CornerRadius::same(3), color);
        painter.line_segment([grip.center()-vec2(0.0,3.5), grip.center()+vec2(0.0,3.5)], Stroke::new(1.25, Color32::from_gray(110)));
    }
}

fn lane_label(painter: &egui::Painter, rect: Rect, name: &str, ink: Color32) {
    let area = rect.intersect(painter.clip_rect());
    if area.width() < 10.0 { return; }
    let narrow = area.width() < 28.0;
    let pad = if narrow { 0.0 } else { 7.0 };
    let font = w::fb(if narrow { 10.0 } else { 11.0 });
    let mut job = egui::text::LayoutJob::simple_singleline(name.replace(['\n','\r']," "),font,ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(area.width()-2.0*pad);
    let galley = painter.layout_job(job);
    let left = if narrow { area.center().x - galley.size().x/2.0 } else { area.left() + pad };
    painter.with_clip_rect(area).galley(pos2(left,area.center().y-galley.size().y/2.0),galley,ink);
}

/// Время под мышью включает паузы других баннеров. Свою паузу переносим
/// вместе с баннером, иначе он застревает в том месте, где был до захвата.
fn drag_banner(edit: &mut Edit, i: usize, mode: u8, target: f64, exact:bool) {
    let quantize = |t:f64| if exact { t } else { (t*100.).round()/100. };
    let Some(bn) = edit.banners.get(i) else { return };
    let span = edit.span();
    let limit = (span - 0.1).max(0.0);
    let cap = bn.max.max(0.1);
    let start = bn.t + edit.shift(i);
    let end = start + bn.d;
    if mode == 2 {
        let available = if bn.pause { cap } else { (span + edit.pauses().iter().map(|p| p.1).sum::<f64>() - start).min(cap).max(0.1) };
        edit.banners[i].d = quantize(target-start).clamp(0.1,available);
        return;
    }
    let mut others: Vec<_> = edit.banners.iter().enumerate()
        .filter(|(k,b)| *k != i && b.pause && b.t < span && !edit.cut_inside(b.t))
        .map(|(_,b)| (b.t,b.d)).collect();
    others.sort_by(|a,b| a.0.total_cmp(&b.0));
    let min_start = (end-cap).max(0.0);
    let max_start = (end-0.1).max(min_start);
    let mut at = if mode == 1 { target.clamp(min_start,max_start) } else { target };
    let mut offset = 0.0;
    for (base,hold) in others {
        if exact && ((at-base).abs()<1e-8 || (at-base-hold).abs()<1e-8) {
            // Оба края стоп-кадра соответствуют одной секунде исходника.
            // При равном времени shift упорядочивает баннеры по индексу.
            // Если нужен другой край, берём ближайшее представимое время
            // с нужной стороны, без видимого отступа в 0,01 секунды.
            let equal = base + edit.banners.iter().enumerate()
                .filter(|(k,b)| *k != i && b.pause && b.t < span && !edit.cut_inside(b.t) && (b.t,*k)<(base,i))
                .map(|(_,b)| b.d).sum::<f64>();
            let difference = at+offset-equal;
            at = if difference > 1e-8 { base.next_up() }
                else if difference < -1e-8 { base.next_down() } else { base };
            break;
        }
        if at < base { break; }
        if at <= base + hold {
            // Начало нельзя поставить внутрь другой вставки. Выбираем
            // ближайшую разрешённую сторону, не сдвигая противоположный край.
            let before = (base-0.01).max(0.0);
            let can_after = mode != 1 || offset+base+hold+0.01 <= max_start;
            let can_before = mode != 1 || offset+before >= min_start;
            at = if can_after && (!can_before || at-base >= hold/2.0) { base+0.01 } else { before };
            break;
        }
        at -= hold;
        offset += hold;
    }
    let at = quantize(at).clamp(0.0,limit);
    let original = bn.t;
    edit.banners[i].t = at;
    if mode == 1 {
        let length = end-at-edit.shift(i);
        if length < 0.1-1e-6 || length > cap+1e-6 {
            edit.banners[i].t = original;
        } else {
            edit.banners[i].d = length.clamp(0.1,cap);
        }
    }
}

fn drag_interval(start: f64, end: f64, mode: u8, value: f64, span: f64, cap: f64) -> (f64,f64) {
    let min = 0.1_f64.min(span).min(cap).max(0.0);
    let len = (end - start).clamp(min, span.min(cap).max(min));
    let v = value;
    match mode {
        1 => {
            let b = end.clamp(min, span.max(min));
            let a = v.clamp((b-cap).max(0.0), (b-min).max(0.0));
            (a,b-a)
        }
        2 => {
            let a = start.clamp(0.0, (span-min).max(0.0));
            (a,(v-a).clamp(min, cap.min(span-a).max(min)))
        }
        _ => (v.clamp(0.0, (span-len).max(0.0)), len)
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Draft {
    #[serde(default)]
    recording: Option<Clip>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    source: Option<SourceId>,
    edit: Edit,
    desc: String,
    baseline: String,
    position: f64,
    sub_per: usize,
}

const CLEAN_PROJECT_PREFIX: &str = "local-project-clean-";

pub(crate) fn new_clean_project_id() -> String {
    format!("{CLEAN_PROJECT_PREFIX}{:032x}", rand::random::<u128>())
}

impl Draft {
    fn opened_baseline(&self) -> String {
        // Legacy batch copies and clean forks shared the same ID format and
        // metadata. Preserve ambiguous saved projects even if their current
        // edits differ from the original baseline. New clean forks opt out.
        if self.recording.as_ref().is_some_and(|clip| {
            clip.id.starts_with("local-project-") && !clip.id.starts_with(CLEAN_PROJECT_PREFIX)
        }) {
            return String::new();
        }
        self.baseline.clone()
    }
}

struct DraftBackoff {
    reason: String,
    failures: u8,
    next: std::time::Instant,
}
impl DraftBackoff {
    fn failed(previous:Option<&Self>,now:std::time::Instant)->Self {
        let failures=previous.map_or(1,|b|b.failures.saturating_add(1));
        let delay=match failures {1=>3,2=>10,_=>30};
        Self {reason:String::new(),failures,next:now+std::time::Duration::from_secs(delay)}
    }
}

fn draft_path(id: &str) -> PathBuf {
    store::app_dir().join("drafts").join(format!("{}.json", store::safe_name(id)))
}

#[cfg(test)]
fn isolated_draft_test() -> Option<PathBuf> {
    const CHILD: &str = "FC_ISOLATED_DRAFT_TEST";
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = PathBuf::from(dir);
        assert_eq!(store::app_dir(), dir.join("profile"));
        return Some(dir);
    }
    let dir = crate::export_queue::testkit::temporary();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
        .env(CHILD, &dir.0)
        .env("FC_PROFILE_DIR", dir.0.join("profile"))
        .env("FC_TEST", &dir.0)
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    None
}

fn draft_stamp(e: &Edit, desc: &str) -> String {
    let mut draft=format!("{}\n{}", stamp(e), desc.trim());
    if e.speech_origin.is_some() || !e.speech_signals.is_empty() || e.visual_coverage.is_some() {
        use std::hash::{Hash, Hasher};
        let mut h=std::collections::hash_map::DefaultHasher::new();
        let evidence=serde_json::to_vec(&(&e.speech_origin,&e.speech_signals,&e.visual_coverage)).unwrap_or_default();
        evidence.hash(&mut h);
        draft.push_str(&format!("\n/analysis/{:016x}",h.finish()));
    }
    draft
}

struct SpeechRequest {
    started: std::time::Instant,
    model: &'static str,
    origin: SpeechOrigin,
    captions: Option<Vec<Phrase>>,
}
impl SpeechRequest {
    fn current(&self, e:&Edit)->bool {
        self.origin.matches_request(e) && self.captions.as_ref().is_none_or(|before| *before==e.subs)
    }
}

enum CamAnswer {
    Single(crate::camfind::Layout),
    Shots(Result<Vec<(f64,crate::camfind::Layout)>,String>),
}

struct CamJob {
    progress: Option<Arc<std::sync::atomic::AtomicUsize>>,
    path: String,
    result: std::sync::mpsc::Receiver<CamAnswer>,
    requested: Option<(String, usize)>,
    active: Arc<AtomicBool>,
    file: Option<(u64, std::time::SystemTime)>,
}

impl Drop for CamJob {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
    }
}

fn cam_file(path: &str) -> Option<(u64, std::time::SystemTime)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(),m.modified().ok()?))
}

type SilenceKey = (String, f64, f64, usize);
type SilenceResult = Result<Vec<(f64, f64)>, String>;

struct DuplicateScan {
    id: String,
    stop: Arc<AtomicBool>,
    checked: Arc<std::sync::atomic::AtomicUsize>,
    total: usize,
    rx: std::sync::mpsc::Receiver<Result<edit::clip_review::DuplicateResult,String>>,
}
impl Drop for DuplicateScan {
    fn drop(&mut self) { self.stop.store(true,Ordering::Relaxed); }
}

struct ExportProblem {
    clip_id: String,
    detail: String,
    // A created MP4 is not equivalent to a committed catalog entry.
    pending_output: Option<String>,
    registration_failed: bool,
}

impl ExportProblem {
    fn title(&self) -> &'static str {
        if self.registration_failed { crate::t("Видео создано, но не в библиотеке") } else { crate::t("Экспорт не завершён") }
    }
}

pub struct EditorUi {
    pub(crate) keys:crate::bindings::Bindings,
    ruler_focus:Option<egui::Id>,
    screen:view_modes::Screen,
    drop_areas:file_drop::Areas,
    /// поиск вебки идёт в фоне: какой файл и откуда придёт ответ
    cam_each_frame: bool,
    cam_job: Option<CamJob>,
    motion_job: Option<camera_motion::MotionJob>,
    trim_job: Option<speech_trim::TrimJob>,
    speaker_job: Option<speaker_colors::Job>,
    translation: translation::State,
    speaker_note: String,
    /// найденные раскладки по файлам: повторное открытие клипа не ищет заново
    opened_horizontal: bool,
    cam_cache: HashMap<String, ((u64, std::time::SystemTime), crate::camfind::Layout)>,
    /// клипы, открытые в редакторе разом: между ними переключаются стрелками в заголовке
    pub queue: Vec<Clip>,
    /// Черновики привязаны к клипу, а не к текущей очереди редактора.
    drafts: HashMap<String, Draft>,
    unread_draft: bool,
    board: Option<sequence::Board>,
    active_source: Option<SourceId>,
    pub(crate) extend_request: Option<Clip>,
    draft_baseline: String,
    draft_last: String,
    draft_at: std::time::Instant,
    draft_retry: std::collections::HashSet<String>,
    removed_drafts: std::collections::HashSet<String>,
    draft_backoff: HashMap<String,DraftBackoff>,
    writes: autosave::Writes,
    /// клипы очереди, сохранённые в этом заходе: в ленте у них зелёная галочка
    saved_ids: std::collections::HashSet<String>,
    store: Shared,
    eng: Engine,
    ctx: egui::Context,
    pub e: Edit,
    clip: Option<Clip>,
    player: Player,
    pub(crate) shelf: crate::cinema::Shelf,
    pub(crate) voices: Vec<crate::cinema::Voice>,
    frame_img: Option<(usize, usize, Vec<u8>)>,
    /// кадр до цвета и кожи: на паузе ползунки «Картинки» перерисовывают его заново
    frame_raw: Option<(usize, usize, Vec<u8>)>,
    look_seen: (edit::Look, Rect4),
    frame_tex: Option<TextureHandle>,
    frame_blurs: Vec<frame_ui::Backdrop>,
    blur_preview: crate::blur_preview::BlurPreview,
    blur_drag: Option<BlurDrag>,
    /// Увеличенное превью. Исходник — 0, результат — 1. Обычный вид хранится отдельно.
    large_preview: Option<usize>,
    compact_lanes: bool,
    layout_status: Option<(&'static str, String, String)>,
    stock_img: Option<(usize, usize, Vec<u8>)>,
    stock_tex: Option<TextureHandle>,
    /// СДВГ-видео в окне «Что получится» играет вместе с клипом
    stock_play: crate::player::StockLoop,
    previews: asset_preview::Previews,
    banner_previews: HashMap<usize, BannerPreview>,
    textures: HashMap<String, (TextureHandle, [usize; 2], Arc<RgbaImage>)>,
    tool: usize,
    guide: favorites::Guide,
    grab: Option<Grab>,
    line_drag: Option<LineDrag>,
    held_caption_rows: Option<caption_rows::Layout>,
    magnet: snap::Magnet,
    track_drag: Option<VideoTrack>,
    out_drag: Option<(Pos2, [f64; 2], bool)>,
    div_drag: Option<usize>,
    scene_drag: Option<usize>,
    /// на сколько точек выше или ниже границы её взяли: линия не прыгает под курсор
    div_off: f32,
    /// измеренная высота всего, что стоит под «Что получится»: по ней считается высота результата
    desc: String,
    chat: chat::Panel,
    text_input: String,
    text_font: String,
    text_color: usize,
    /// Свой цвет надписи из палитры («#rrggbb»); пока он задан, кружок из списка не выбран.
    text_hex: Option<String>,
    text_size: f32,
    text_anim: usize,
    text_out: usize,
    presets: Presets,
    preset_pick: String,
    preset_name: String,
    /// тянем картинку в рамке на «Что получится»: номер рамки, с какой части ролика начали, где рамка на результате
    foot_drag: Option<(usize, Rect4, [f32; 4], Option<placement::Grab>)>,
    banner_files: Vec<String>,
    banner_pick: usize,
    library: Library,
    picking_bg: Option<usize>,
    bn_next: Banner,
    bn_prepare: bool,
    bn_library: Option<BannerPlacement>,
    stock_files: Vec<String>,
    stock_dl: usize,
    stock_busy: bool,
    /// «Отменить» у скачивания фоновых видео.
    stock_stop: Arc<AtomicBool>,
    /// Индикатор скачивания: когда началось, что качается и сколько готово (в тысячных, 0 — ещё неизвестно).
    stock_t0: Option<std::time::Instant>,
    stock_what: String,
    stock_pct: Arc<std::sync::atomic::AtomicUsize>,
    sub_quality: usize,
    sub_lang: usize,
    sub_per: usize,
    sub_sel: Option<usize>,
    sub_list_h: f32,
    timeline_zoom: f64,
    timeline_start: f64,
    lane_hint: Option<String>,
    stock_revision:u64,
    exit_problem:Option<String>,
    sealed_exit:bool,
    draft_exit_once:Option<(u64,Vec<u8>)>,
    track_selection: track_selection::Selection,
    tracks_expanded: bool,
    tracks_sidebar: bool,
    tracks_sidebar_tab: usize,
    tracks_preview: usize,
    tracks_preview_ratio: Option<f32>,
    last_seek: std::time::Instant,
    scroll_tools: bool,
    sub_note: (String, bool),
    sub_busy: bool,
    sub_events: Option<crossbeam_channel::Receiver<Event>>,
    sub_stop: Arc<AtomicBool>,
    sub_request: Option<SpeechRequest>,
    auto_blur: auto_blur::Scan,
    studio:studio::State,
    director: director::Director,
    timeline_tools: TimelineTools,
    pause_scan: Option<(SilenceKey, std::sync::mpsc::Receiver<SilenceResult>, Arc<AtomicBool>)>,
    pause_review: Option<(SilenceKey, Vec<(f64, f64)>)>,
    audio_ab: Option<crate::audio::Audio>,
    subtitle_query: String,
    semantic_scan: Option<(u64, std::sync::mpsc::Receiver<Result<Vec<usize>, String>>)>,
    semantic_matches: Option<(u64, Vec<usize>)>,
    pub(crate) semantic_probe: edit::clip_review::SemanticProbe,
    duplicate_scan: Option<DuplicateScan>,
    duplicate_matches: Vec<String>,
    /// Повторный поиск мата не меняет ни фразы, ни слова для пересборки субтитров.
    censor_words: Option<(SpeechOrigin, Vec<subs::Word>)>,
    censor_matches: Option<CensorMatches>,
    /// Выбор для новых сигналов. Существующие хранят свой звук в Range.
    beep_sound: Sound,
    batch: Option<batch::Batch>,
    export_check: Option<crate::export_queue::Preflight>,
    active_exports: Vec<output::SubmittedExport>,
    pending_exports: Vec<(String,String,crate::export_queue::Ticket)>,
    exporting: Option<Arc<crate::export_progress::Progress>>,
    export_error: Option<ExportProblem>,
    output_options: bool,
    narrow_page: usize,
    narrow_tool_view: Option<(usize, usize)>,
    last_saved: Option<String>,
    pub want_editor: bool,
    /// нажали «К списку клипов»: приложение должно открыть вкладку «Клипы»
    pub from_desktop:bool,
    pub want_clips: bool,
    pub(crate) review_position: Option<(usize, usize)>,
    pub(crate) want_review: bool,
    /// клип только что сохранён и с тех пор не менялся: показываем «Клип сохранён»
    saved_ok: bool,
    /// отпечаток клипа в момент, когда нажали «Сохранить клип»
    export_stamp: String,
    assets_at: f64,
    /// Раскрытый выбор формы. Состояние не входит в черновик и шаблон.
    shape_panel: Option<String>,
    /// Развёрнут блок «Вид субтитров».
    sub_style_open: bool,
    /// шаги для «Отменить» и «Вернуть»: клип до правки, клип после отменённой правки,
    /// последний запомненный клип и его отпечаток
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    hist_base: Edit,
    hist_stamp: String,
    /// когда в последний раз смотрели папку своих шрифтов и какой она была
    fonts_at: f64,
    fonts_seen: Option<std::time::SystemTime>,
    /// клип отличается от последнего запомненного шага: считается раз в кадр в track_history
    dirty: bool,
    /// до какого момента шаг истории не запоминается: щелчки колеса подряд идут одним шагом
    hist_hold: f64,
    /// Просмотр стоит на баннере с остановкой: (номер баннера, когда встал).
    bn_hold: Option<BannerHold>,
    last_hold_end: Option<f64>,
    /// Место клипа на прошлом кадре: по нему видно, что просмотр дошёл до баннера с остановкой.
    bn_prev: f64,
    audition_end: Option<f64>,
    /// Своё аудио в окне просмотра: играет, пока идёт ролик.
    music_audio: Option<crate::audio::Audio>,
    music_vol: Arc<std::sync::atomic::AtomicU32>,
    time_sel: Option<TimeSel>,
    /// Куда тянут линию просмотра: линия рисуется здесь сразу, кадр ролика догоняет.
    scrub: Option<f64>,
    /// какой файл сейчас сохраняется: ответ о сохранении относится к нему, а не к открытому позже клипу
    export_id: String,
}

struct BannerPlacement {
    settings: Banner,
    manual: bool,
}

#[derive(Default)]
struct BannerPreview {
    token: u64,
    source: Option<Arc<RgbaImage>>,
    chroma: Option<edit::ChromaKey>,
    path: String,
    playback: crate::player::MediaPlayback,
    texture: Option<TextureHandle>,
    image: Option<Arc<RgbaImage>>,
    audio: Option<crate::audio::Audio>,
    volume: Arc<std::sync::atomic::AtomicU32>,
    audio_speed: f64,
}

#[derive(Clone, Copy)]
struct BannerHold {
    index: usize,
    elapsed: f64,
    running_since: Option<std::time::Instant>,
}

impl BannerHold {
    fn new(index: usize) -> Self {
        Self { index, elapsed: 0.0, running_since: Some(std::time::Instant::now()) }
    }

    fn time(self, speed: f64) -> f64 {
        self.elapsed + self.running_since.map_or(0.0, |since| since.elapsed().as_secs_f64() * speed)
    }
}

impl BannerPreview {
    fn update(&mut self, ctx: &egui::Context, banner: &Banner, media: &asset_preview::Cached, time: f64, playing: bool, speed: f64) -> Option<(egui::TextureId, Arc<RgbaImage>)> {
        if self.path != banner.path || self.token != media.token {
            *self = Self::default();
            self.token = media.token;
            self.path.clone_from(&banner.path);
            self.playback.prepared(&banner.path, media.frame.decoder);
        }
        let (restart, frame) = self.playback.update(&banner.path, banner.aspect, time, playing, speed);
        if playing || self.playback.waiting() {
            ctx.request_repaint_after(std::time::Duration::from_millis(32));
        }
        if restart || !playing || !banner.sound || banner.vol < 0.01 || self.audio_speed != speed {
            self.audio = None;
        }
        self.volume.store(banner.vol.to_bits(), Ordering::Relaxed);
        if let Some(frame) = frame {
            self.source = RgbaImage::from_raw(frame.size[0] as u32, frame.size[1] as u32, frame.rgba).map(Arc::new);
            self.image = None;
        }
        if self.image.is_none() || self.chroma != banner.chroma {
            let mut pixels = self.source.clone()?;
            if let Some(key) = banner.chroma {
                key.apply(Arc::make_mut(&mut pixels).as_mut());
            }
            self.chroma = banner.chroma;
            let image = ColorImage::from_rgba_unmultiplied([pixels.width() as usize, pixels.height() as usize], pixels.as_raw());
            self.image = Some(pixels);
            match &mut self.texture {
                Some(texture) => texture.set(image, TextureOptions::LINEAR),
                None => self.texture = Some(ctx.load_texture("media preview", image, TextureOptions::LINEAR)),
            }
            if playing && banner.sound && banner.vol >= 0.01 && self.audio.is_none() && banner.d - time > 0.05 {
                self.audio = Some(crate::audio::Audio::start_under(&banner.path, time, banner.d - time, self.volume.clone(), false, speed));
                self.audio_speed = speed;
            }
        }
        Some((self.texture.as_ref()?.id(),self.image.clone()?))
    }
}

/// Кнопка, которая выглядит выключенной, пока ей нечего делать. Нажатие всё равно приходит: можно подсказать, чего не хватает.
fn btn_if(ui: &mut Ui, p: &Pal, text: &str, kind: Kind, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w::button_width(ui, text), w::CTL_H), Sense::click());
    w::paint_button(ui, p, rect, &resp, text, kind, enabled);
    resp
}

/// Подсказка с прежней зоной наведения и общим значком вопроса.
fn help(ui: &mut Ui, p: &Pal, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    let h = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    if !p.glass { ui.painter().circle_filled(r.center(), 10.0, w::lerp(p.soft, p.soft_hover, h)); }
    w::help_at(ui, p, r.center(), resp.id, resp.enabled() && resp.hovered());
    resp.on_hover_text(tip)
}

/// Одна строка пояснения и «?» с подробностями.
fn hint_help(ui: &mut Ui, p: &Pal, line: &str, tip: &str) {
    ui.horizontal(|ui| {
        help(ui, p, tip);
        ui.add(egui::Label::new(egui::RichText::new(line).font(w::f(w::T_HINT)).color(p.muted)).wrap());
    });
}

fn sample_banner(image: &RgbaImage, rect: Rect, pos: Pos2) -> Option<[u8; 3]> {
    if !rect.is_positive() || !rect.contains(pos) || image.width() == 0 || image.height() == 0 {
        return None;
    }
    let uv = (pos - rect.min) / rect.size();
    let x = ((uv.x * image.width() as f32) as u32).min(image.width() - 1);
    let y = ((uv.y * image.height() as f32) as u32).min(image.height() - 1);
    let [r, g, b, a] = image.get_pixel(x, y).0;
    (a != 0).then_some([r, g, b])
}

#[test]
fn sample_scaled_banner_without_background() {
    let rect = Rect::from_min_size(pos2(-20., 10.), vec2(80., 30.));
    let mut image = RgbaImage::new(4, 2);
    image.put_pixel(3, 1, image::Rgba([15, 155, 67, 255]));
    assert_eq!(sample_banner(&image, rect, pos2(51., 33.)), Some([15, 155, 67]));
    assert_eq!(sample_banner(&image, rect, rect.max), Some([15, 155, 67]));
    assert_eq!(sample_banner(&image, rect, pos2(10., 20.)), None);
    assert_eq!(sample_banner(&image, rect, pos2(61., 33.)), None);
}

/// Отпечаток всего, что человек правит в клипе. Пока он тот же, запоминать новый шаг для «Отменить» незачем.
fn stamp(e: &Edit) -> String {
    let frames=if e.scenes.is_empty(){&e.rects[..]}else{&[]};
    let (mode,shape,crop,fill_x,placements,center)=e.stable_framing();
    let mut stamp=format!("{:?}", ((e.a, e.b, mode, shape, crop, fill_x, placements, frames, &e.scenes), (&e.texts, &e.banners, &e.blurs, &e.track_order), (e.sdvg, e.sdvg_top, e.sdvg_h, e.sdvg_pan, &e.stock), (&e.subs, &e.sub, e.volume, e.speed), (&e.ranges, &e.music, e.improve_audio), &e.look));
    if !e.stable_edges().blurred() {stamp.push_str("/black-edges");}
    if let Some(view)=&e.portrait {stamp.push_str(&format!("/portrait/{view:?}"));}
    if e.scenes.is_empty() && let Some(rect)=e.alternate_crop {stamp.push_str(&format!("/other-crop/{rect:?}"));}
    if !e.markers.is_empty() {stamp.push_str(&format!("/markers/{:?}", e.markers));}
    if e.mask_subtitles {stamp.push_str("/mask-subtitles");}
    if e.speaker_colors {stamp.push_str("/speaker-colors");}
    if !e.caption_language.is_empty() || e.caption_mode != edit::CaptionMode::Original {
        stamp.push_str(&format!("/caption-translation/{:?}/{:?}", e.caption_language, e.caption_mode));
    }
    if !e.caption_marks.is_empty() {stamp.push_str(&format!("/caption-marks/{:?}",e.caption_marks));}
    if !e.studio.empty(){stamp.push_str(&format!("/studio/{:016x}",e.studio.fingerprint(false)));}
    if e.output!=Default::default(){stamp.push_str(&format!("/output/{:?}",e.output));}
    if e.reel.is_some(){stamp.push_str(&e.path);}
    if center {stamp.push_str("/center-stack");}
    if let Some(n)=e.audio_track {stamp.push_str(&format!("/audio/{n}"));}
    stamp
}

fn folder(store: &Shared, name: &str) -> PathBuf {
    let p = Path::new(&store.lock().unwrap().cfg.out_dir).join(name);
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Files in our media folders carry a content digest for de-duplication.
/// Only shorten the display label, never a path used to load a draft or render.
fn media_label(path: &Path, extension: bool) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let folder = path.parent().and_then(Path::file_name).and_then(|v| v.to_str());
    let managed = matches!(folder, Some("баннеры" | "стоки")) || path.components().count() == 1;
    if managed && let Some((base, tail)) = stem.rsplit_once('-')
        && !base.is_empty() && tail.len() == 64 && tail.bytes().all(|b| b.is_ascii_hexdigit()) {
        if extension && let Some(ext) = path.extension() {
            return format!("{base}.{}", ext.to_string_lossy());
        }
        return base.to_owned();
    }
    if extension {name.into_owned()} else {stem.into_owned()}
}

#[test]
fn managed_media_digest_is_only_hidden_in_the_label() {
    let digest = "d3".repeat(32);
    let name = format!("Второй ролик 2-{digest}.mp4");
    let banner = Path::new("клипы/баннеры").join(&name);
    assert_eq!(media_label(&banner, false), "Второй ролик 2");
    assert_eq!(media_label(&banner, true), "Второй ролик 2.mp4");
    assert_eq!(media_label(Path::new(&name), true), "Второй ролик 2.mp4");
    assert_eq!(media_label(&Path::new("originals").join(&name), true), name);
    assert_eq!(media_label(Path::new("стоки/video-2026.mp4"), true), "video-2026.mp4");
    assert_eq!(banner.file_name().unwrap().to_string_lossy(), name);
}

fn list_files(dir: &Path, exts: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.rsplit_once('.').is_some_and(|(_, x)| exts.contains(&x.to_lowercase().as_str())))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn source_time(at: f64, start: f64, pauses: &[(f64,f64)]) -> f64 {
    let mut t = at;
    for &(offset, duration) in pauses {
        let base = start + offset;
        if t <= base + duration { return t.min(base); }
        t -= duration;
    }
    t
}

fn inserted_time(source: f64, start: f64, pauses: &[(f64, f64)]) -> f64 {
    source + pauses.iter().filter(|(at, _)| start + at < source).map(|(_, d)| *d).sum::<f64>()
}

const RULER_KEYS: &str = "Шкала времени (F6) · ←/→: 1/30 с · Shift + ←/→: 1 с · Home/End: границы записи · Shift + Home/End: поставить начало/конец клипа";

fn t_fmt(sec: f64) -> String {
    let tenths = (sec.max(0.0) * 10.0).round() as u64;
    if tenths >= 36_000 {
        format!("{}:{:02}:{:02}.{}", tenths / 36_000, tenths / 600 % 60, tenths / 10 % 60, tenths % 10)
    } else {
        format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
    }
}

// Do not round a 467 ms source up to the 500 ms export threshold.
// Use the same precision on both sides so the time field keeps its width.
fn clock_time(sec: f64, length: f64) -> String {
    if length > 0. && length < 1. {
        let millis = (sec.clamp(0., length) * 1000.).floor() as u64;
        format!("0:00.{millis:03}")
    } else {
        t_fmt(sec)
    }
}

fn parse_speed(text: &str) -> Option<f64> {
    let n: f64 = text.trim().trim_end_matches(['×', 'x', 'х']).trim().replace(',', ".").parse().ok()?;
    n.is_finite().then_some(n)
}

/// Сегменты и произвольная скорость используют одно значение. Между пресетами подсветки нет.
fn speed_row(ui: &mut Ui, p: &Pal, current: f64, width: f32) -> (egui::Response, f64) {
    const VALUES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];
    let mut preset = VALUES.iter().position(|v| (v - current).abs() < 0.0001).unwrap_or(VALUES.len());
    ui.spacing_mut().item_spacing.x = 6.0;
    if width >= 285.0 {
        w::label(ui, p, crate::t("Скорость"), w::T_HINT, true);
    }
    let padding = if width >= 380.0 { 10.0 } else if width >= 285.0 { 7.0 } else { 5.0 };
    let clicked = w::seg_padded(ui, p, "clip_speed", &["1×", "1.25×", "1.5×", "2×"], &mut preset, padding);
    let mut value = if clicked { VALUES[preset] } else { current };
    let response = crate::w::number(ui,egui::DragValue::new(&mut value).range(edit::SPEED_RANGE)
        .min_size(vec2(58.0, w::CTL_H)).speed(0.01).fixed_decimals(2)
        .custom_formatter(|n, _| if VALUES.contains(&n) { crate::t("Своя…").to_string() } else { format!("{n:.2}×") })
        .custom_parser(parse_speed).update_while_editing(false))
        .on_hover_text(crate::t("Своя скорость. Нажми и введи число или потяни мышью."));
    if !p.glass {
        let outline = if response.has_focus() || response.hovered() { p.accent } else { w::lerp(p.border, p.muted, 0.55) };
        ui.painter().rect_stroke(response.rect, CornerRadius::same(8), Stroke::new(1.0, outline), StrokeKind::Inside);
    }
    (response, if clicked { VALUES[preset] } else { (value * 100.0).round() / 100.0 })
}

#[cfg(test)]
mod speed_tests;

#[cfg(test)]
mod censor_ui_tests;

#[cfg(test)]
mod responsive_editor_tests;

impl EditorUi {
    pub fn new(store: Shared, eng: Engine, ctx: egui::Context) -> Self {
        let fonts = paint::available();
        let font = fonts.first().map(|s| s.to_string()).unwrap_or_default();
        let mut drafts=HashMap::new();
        let mut unread_draft=false;
        match std::fs::read_dir(store::app_dir().join("drafts")){
            Ok(dir)=>for item in dir {
                let Ok(file)=item else {unread_draft=true;continue};
                let path=file.path();
                if !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("json")){continue;}
                let Some(id)=path.file_stem().and_then(|stem|stem.to_str()) else{unread_draft=true;continue;};
                let Some(mut draft)=store::read_user_json::<Draft>(&path) else{unread_draft=true;continue;};
                draft.edit.speed=edit::bounded_speed(draft.edit.speed);
                if drafts.insert(id.to_owned(),draft).is_some(){unread_draft=true;}
            },
            Err(err) if err.kind()==std::io::ErrorKind::NotFound=>{},
            Err(_)=>unread_draft=true,
        }
        if !drafts.is_empty() {
            projects::recover_missing_cards(&mut drafts, &store.lock().unwrap().clips);
        }
        Self {
            keys:Default::default(),
            ruler_focus:None, screen:Default::default(), drop_areas:Default::default(),
            cam_each_frame: false,
            cam_job: None,
            motion_job: None,
            trim_job: None,
            speaker_job: None,
            translation: Default::default(),
            speaker_note: String::new(),
            opened_horizontal: false,
            cam_cache: HashMap::new(),
            queue: vec![],
            drafts, unread_draft,
            board:None,
            active_source: None,
            extend_request: None,
            draft_baseline: String::new(),
            draft_last: String::new(),
            draft_at: std::time::Instant::now(),
            draft_retry: Default::default(),
            removed_drafts: Default::default(),
            writes: Default::default(),
            draft_backoff: Default::default(),
            saved_ids: Default::default(),
            store,
            eng,
            ctx,
            e: Edit::default(),
            clip: None,
            player: Player::default(),
            shelf: crate::cinema::Shelf::load(),
            voices: vec![],
            frame_img: None,
            frame_raw: None,
            look_seen: Default::default(),
            frame_tex: None,
            frame_blurs: Vec::new(),
            stock_tex: None,
            stock_img: None,
            blur_preview: Default::default(),
            blur_drag: None,
            large_preview: None,
            compact_lanes: false,
            layout_status: None,
            stock_play: Default::default(),
            previews: Default::default(),
            banner_previews: HashMap::new(),
            textures: HashMap::new(),
            tool: 0,
            guide: Default::default(),
            grab: None,
            line_drag: None,
            held_caption_rows: None,
            magnet: Default::default(),
            track_drag: None,
            out_drag: None,
            div_drag: None,
            scene_drag: None,
            div_off: 0.0,
            desc: String::new(),
            chat: Default::default(),
            text_input: String::new(),
            text_font: font,
            text_color: 0,
            text_hex: None,
            text_size: 80.0,
            text_anim: 0,
            text_out: 0,
            presets: Presets::load(),
            preset_pick: String::new(),
            preset_name: String::new(),
            foot_drag: None,
            banner_files: vec![],
            banner_pick: 0,
            library: Library::default(),
            picking_bg: None,
            bn_prepare: false,
            bn_library: None,
            bn_next: Banner { path: String::new(), x: 0.5, y: 0.78, w: 0.7, t: 1.0, d: 5.0, max: 60.0, video: false, pause: false, aspect: 4.0, anim: edit::BANNER_ANIMS[0].into(), out: edit::BANNER_OUTS[0].into(), vol: 1.0, sound: false, blur: false, chroma: None },
            stock_files: vec![],
            stock_dl: 0,
            stock_busy: false,
            stock_stop: Arc::new(AtomicBool::new(false)),
            stock_t0: None,
            stock_what: String::new(),
            stock_pct: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            sub_quality: 0,
            sub_lang: 0,
            sub_per: 2,
            sub_sel: None,
            sub_list_h: 240.0,
            last_seek: std::time::Instant::now(),
            scroll_tools: false,
            sub_note: (String::new(), false),
            sub_busy: false,
            sub_events: None,
            sub_stop: Arc::new(AtomicBool::new(false)),
            sub_request: None,
            auto_blur: Default::default(),
            studio:Default::default(),
            director: Default::default(),
            timeline_tools: TimelineTools::default(),
            pause_scan: None,
            pause_review: None,
            audio_ab: None,
            subtitle_query: String::new(),
            semantic_scan: None,
            semantic_matches: None,
            semantic_probe: Default::default(),
            duplicate_scan: None,
            duplicate_matches: Vec::new(),
            censor_words: None,
            censor_matches: None,
            beep_sound: Sound::default(),
            batch: None,
            export_check: None,
            active_exports: Vec::new(),
            pending_exports: Vec::new(),
            exporting: None,
            export_error: None,
            output_options: false,
            narrow_page: 0,
            narrow_tool_view: None,
            last_saved: None,
            want_editor: false,
            from_desktop:false,
            want_clips: false,
            review_position: None,
            want_review: false,
            saved_ok: false,
            export_stamp: String::new(),
            assets_at: -10.0,
            shape_panel: None,
            sub_style_open: false,
            timeline_zoom: 1.0,
            timeline_start: 0.0,
            lane_hint:None, stock_revision:0, exit_problem:None, sealed_exit:false, draft_exit_once:None,
            track_selection: Default::default(),
            tracks_expanded: false,
            tracks_sidebar: true,
            tracks_sidebar_tab: 0,
            tracks_preview: 0,
            tracks_preview_ratio: None,
            undo: vec![],
            redo: vec![],
            hist_base: Edit::default(),
            hist_stamp: stamp(&Edit::default()),
            fonts_at: -10.0,
            fonts_seen: None,
            dirty: false,
            hist_hold: 0.0,
            bn_hold: None,
            last_hold_end: None,
            bn_prev: 0.0,
            audition_end: None,
            music_audio: None,
            music_vol: Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits())),
            time_sel: None,
            scrub: None,
            export_id: String::new(),
        }
    }

    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }

    /// Только остановить просмотр: перед удалением программы новый процесс запускать нельзя, файл останется занят.
    pub fn stop_player(&mut self) {
        if let Some(board)=&mut self.board {board.suspend();}
        self.audio_ab = None;
        self.stock_play.reset();
        self.music_audio = None;
        self.banner_previews.clear();
        self.player.stop();
    }

    pub(crate) fn preview_cinema_cue(&mut self, pos: f64) {
        self.seek_preview(pos.clamp(self.e.a, self.e.b));
    }

    pub(crate) fn cinema_skip_preview(&mut self, jump: impl FnOnce(f64, f64, f64) -> Option<f64>) {
        if !self.player.playing || self.bn_hold.is_some() || self.audition_end.is_some() {
            return;
        }
        let Some(next) = jump(self.player.now_pos(), self.e.a, self.e.b) else { return; };
        if next >= self.e.b - 0.01 {
            self.seek_preview((self.e.b - 0.01).max(self.e.a));
        } else {
            self.seek_preview(next);
            self.bn_prev = next - self.e.a;
            self.player.sound_edits(self.e.a, &self.e.ranges);
            self.player.play(next, self.e.b);
        }
    }

    pub(crate) fn keep_during_cleanup(&self, id:&str)->bool {
        // Unreadable and temporarily locked drafts also need the original catalog row.
        self.has_draft(id) || draft_path(id).try_exists().unwrap_or(true)
    }

    pub fn has_draft(&self, id: &str) -> bool {
        self.drafts.contains_key(id)
    }

    pub(crate) fn cinema_key(&self) -> Option<crate::cinema::Binding> {
        self.clip.as_ref().and_then(crate::cinema::Binding::from_clip)
    }

    pub(crate) fn remember_episode(&mut self, force: bool) {
        if let (Some(key), Some(c)) = (self.cinema_key(), self.clip.as_ref()) {
            let label = self.e.audio_track.and_then(|i|self.voices.get(i).map(|v|v.label(i))).unwrap_or_default();
            self.shelf.watch(&key,&c.id,self.player.now_pos(),self.e.dur,self.e.audio_track,label);
        }
        self.shelf.checkpoint(force);
    }

    pub(crate) fn pause_for_source(&mut self) {
        if self.player.playing { self.toggle_play(); }
    }

    pub(crate) fn select_voice(&mut self, index: usize) {
        self.audio_ab = None;
        if index>=self.voices.len() || self.e.audio_track==Some(index) {return}
        self.commit_step();
        // Legacy beeps had no tag. Preserve them, but label the ones that
        // existed on the previous voice until a person checks them.
        if let Some(origin)=SpeechOrigin::capture(&self.e) {
            let old=self.e.ranges.iter().filter(|r|!r.cut&&r.beep>0.).cloned().collect::<Vec<_>>();
            self.tag_speech_signals(&origin,&old);
        }
        self.e.audio_track=Some(index);
        self.apply_voice();
        self.commit_step();
    }

    fn apply_voice(&mut self) {
        if self.player.audio_track==self.e.audio_track {return}
        self.cancel_recognition();
        self.trim_job = None;
        self.censor_matches=None;
        self.censor_words=None;
        self.sub_note=(crate::t("Озвучка изменена. Для проверки речи на этой дорожке запусти распознавание.").into(),false);
        let resume=self.player.playing;
        let pos=self.player.now_pos();
        self.player.audio_track=self.e.audio_track;
        if resume {
            self.music_audio=None;
            self.seek_preview(pos);
            self.toggle_play();
        }
        self.remember_episode(true);
    }

    fn say(&self, t: impl Into<String>) {
        self.eng.emit(Event::Say(t.into()));
    }

    /// Проверка очереди: правка первого клипа, переход ко второму и обратно, правка должна вернуться.
    pub fn queue_test(&mut self, step: u8) -> String {
        let t = |s: &Self| s.clip.as_ref().map(|c| c.title.clone()).unwrap_or_default();
        match step {
            0 => {
                self.e.volume = 1.7;
                crate::tf!("очередь {}/{}: «{}», громкость {}", self.queue_pos().map_or(0, |x| x + 1), self.queue.len(), t(self), self.e.volume)
            }
            1 => {
                self.queue_go(1);
                crate::tf!("перешёл: {}/{} «{}», громкость {}", self.queue_pos().map_or(0, |x| x + 1), self.queue.len(), t(self), self.e.volume)
            }
            _ => {
                self.queue_go(0);
                crate::tf!("вернулся: {}/{} «{}», громкость {} (ждём 1.7)", self.queue_pos().map_or(0, |x| x + 1), self.queue.len(), t(self), self.e.volume)
            }
        }
    }

    pub fn refresh_assets(&mut self) {
        self.banner_files = list_files(&folder(&self.store, "баннеры"), &[edit::IMG_EXT, edit::VID_EXT, &["gif", "apng", "tgs"]].concat());
        self.stock_files = list_files(&folder(&self.store, "стоки"), edit::VID_EXT);
        if self.banner_pick >= self.banner_files.len() {
            self.banner_pick = 0;
        }
        if self.e.stock.is_none() && !self.previews.selecting_stock() {
            let selected = self.stock_files.iter().find(|f| extra::STOCK_TOPICS.iter().any(|topic| f.starts_with(topic)))
                .or_else(|| self.stock_files.first()).cloned();
            if let Some(f) = selected {
                let clean = self.draft_baseline == draft_stamp(&self.e, &self.desc);
                self.pick_stock(&f);
                if clean {
                    self.draft_baseline = draft_stamp(&self.e, &self.desc);
                }
                // первое фоновое видео выбралось само: это не шаг человека, в историю правок оно входит тихо
                let (st, sz) = (self.e.stock.clone(), self.e.stock_size);
                for s in self.undo.iter_mut().chain(self.redo.iter_mut()).chain(std::iter::once(&mut self.hist_base)) {
                    if s.stock.is_none() {
                        (s.stock, s.stock_size) = (st.clone(), sz);
                    }
                }
                self.hist_stamp = stamp(&self.hist_base);
            }
        }
    }

    // ---------- отменить и вернуть ----------

    /// Свои шрифты подхватываются сами: если папка шрифтов изменилась, список перечитывается в фоне.
    fn watch_fonts(&mut self, now: f64) {
        if !(self.tool == 1 || self.tool == 2) || now - self.fonts_at < 2.0 {
            return;
        }
        let first = self.fonts_at < 0.0;
        self.fonts_at = now;
        let m = std::fs::metadata(paint::user_fonts_dir()).and_then(|m| m.modified()).ok();
        if m != self.fonts_seen {
            self.fonts_seen = m;
            if !first {
                let ctx = self.ctx.clone();
                std::thread::spawn(move || {
                    paint::rescan();
                    ctx.request_repaint();
                });
            }
        }
    }

    /// Выбирает надпись: её текст и вид встают в поля инструмента «Надписи».
    fn select_text(&mut self, i: usize) {
        let Some(t) = self.e.texts.get(i) else { return };
        if t.chat.is_some() {
            self.chat.new_group = false;
            self.e.layer = Some(Layer::Text(i));
            self.time_sel = None;
            self.tool = CHAT_TOOL;
            self.output_options = false;
            self.tracks_sidebar_tab = 0;
            self.show_tool_monitor(1);
            return;
        }
        self.text_input = t.text.clone();
        self.text_font = t.font.clone();
        self.text_size = t.size;
        self.text_color = paint::COLORS.iter().position(|c| c.0 == t.color).unwrap_or(0);
        self.text_hex = t.color.starts_with('#').then(|| t.color.clone());
        self.text_out = edit::TEXT_OUTS.iter().position(|a| *a == t.out).unwrap_or(0);
        self.text_anim = TEXT_ANIMS.iter().position(|a| *a == t.anim).unwrap_or(0);
        self.e.layer = Some(Layer::Text(i));
        self.time_sel = None;
        self.tool = 1;
        self.tracks_sidebar_tab = 0;
    }

    /// Ставит шаблон на открытый клип и обновляет картинки, которые от него зависят. Возвращает строку для подсказки.
    fn apply_preset_now(&mut self, pr: &edit::Preset) -> String {
        self.collect_asset_results();
        if self.assets_pending() {
            return crate::t("Сначала дождись загрузки медиа.").into();
        }
        // шаблону с фоновым видео нужен файл: если своего нет, берётся первый из папки «стоки»
        if pr.sdvg && self.e.stock.is_none() {
            self.refresh_assets();
        }
        self.previews.reset();
        self.clear_stock_frame();
        self.banner_previews.clear();
        let miss = self.e.apply_preset_in_editor(pr);
        for banner in self.e.banners.iter().filter(|b| b.video) {
            self.previews.banner(&self.ctx, &banner.path);
        }
        if let Some(st) = self.e.stock.clone() {
            self.pick_stock(&st);
        }
        if self.need_blur() {
            self.make_blur();
        }
        self.player.set_volume(self.e.volume);
        self.preset_pick = pr.name.clone();
        if miss.is_empty() { crate::tf!("Шаблон «{}» применён.", pr.name) } else { crate::tf!("Шаблон «{}» применён, но не нашлось: {}.", pr.name, miss.join(", ")) }
    }

    /// Строка пресетов: выбрать, поставить, сохранить текущую настройку, удалить, ставить каждому новому клипу.
    fn presets_row(&mut self, ui: &mut Ui, p: &Pal) {
        let cw = ui.available_width();
        let names: Vec<String> = self.presets.list.iter().map(|x| x.name.clone()).collect();
        let shown = if self.preset_pick.is_empty() { crate::t("Выбрать шаблон").to_string() } else { self.preset_pick.clone() };
        egui::ComboBox::from_id_salt("preset").selected_text(shown.clone()).width(cw).truncate().show_combo(ui, |ui| {
            if names.is_empty() {
                ui.label(crate::t("Шаблонов пока нет"));
            }
            for n in &names {
                let auto = self.presets.auto.as_deref() == Some(n.as_str());
                ui.fc_value(&mut self.preset_pick, n.clone(), if auto { crate::tf!("{n} · для новых") } else { n.clone() });
            }
        }).response.on_hover_text(shown);
        ui.horizontal_wrapped(|ui| {
            let has = self.presets.get(&self.preset_pick).cloned();
            if btn_if(ui, p, crate::t("Применить"), Kind::Soft, has.is_some()).on_hover_text(crate::t("Поставить выбранный шаблон на этот клип")).clicked() {
                match has.clone() {
                    Some(pr) => {
                        let t = self.apply_preset_now(&pr);
                        self.say(t);
                    }
                    None => self.say(crate::t("Выбери шаблон в списке.")),
                }
            }
            let compact = ui.available_width() < w::button_width(ui, "Сохранить как шаблон");
            let more = w::button_compact(ui, p, "Сохранить как шаблон", Kind::Soft, compact);
            egui::Popup::menu(&more).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_min_width(270.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                w::wrap(ui, p, crate::t("Шаблон запоминает вид клипа, рамки, фоновое видео, субтитры, надписи и медиа."), w::T_HINT, true);
                let r = w::input(ui, p, &mut self.preset_name, "название шаблона", 250.0);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if w::button(ui, p, "Сохранить как шаблон", Kind::Accent).clicked() || enter {
                    if !self.asset_snapshot_ready() { return; }
                    let n = self.preset_name.trim().to_string();
                    if n.is_empty() {
                        self.say(crate::t("Впиши название шаблона, например «Вебка сверху»."));
                    } else {
                        let again = self.presets.get(&n).is_some();
                        match self.presets.put(self.e.to_preset(&n)) {
                            Ok(()) => {
                                self.preset_pick = n.clone();
                                self.preset_name.clear();
                                self.say(if again { crate::tf!("Шаблон «{n}» обновлён.") } else { crate::tf!("Шаблон «{n}» сохранён.") });
                                ui.close();
                            }
                            Err(err) => self.say(crate::tf!("Шаблон не сохранён. {}", store::disk_hint(&err))),
                        }
                    }
                }
                if let Some(pr) = &has {
                    w::line(ui, p);
                    w::label(ui, p, crate::tf!("Шаблон «{}»", pr.name), w::T_HINT, true);
                    let mut auto = self.presets.auto.as_deref() == Some(pr.name.as_str());
                    if w::check(ui, p, &mut auto, "Ставить каждому новому клипу").changed()
                        && let Err(err) = self.presets.set_auto(auto.then(|| pr.name.clone())) {
                        self.say(crate::tf!("Автоматический шаблон не изменён. {}", store::disk_hint(&err)));
                        }
                    if w::button(ui, p, "Удалить", Kind::Ghost).clicked() {
                        let n = self.preset_pick.clone();
                        match self.presets.remove(&n) {
                            Ok(()) => {
                                self.preset_pick.clear();
                                self.say(crate::tf!("Шаблон «{n}» удалён."));
                                ui.close();
                            }
                            Err(err) => self.say(crate::tf!("Шаблон не удалён. {}", store::disk_hint(&err))),
                        }
                    }
                }
            });
        });
    }

    fn pick_stock(&mut self, name: &str) {
        self.stock_revision = self.stock_revision.wrapping_add(1);
        let path = if Path::new(name).is_absolute() { PathBuf::from(name) } else { folder(&self.store, "стоки").join(name) };
        self.previews.cancel_stock();
        self.clear_stock_frame();
        self.e.stock = Some(path.to_string_lossy().into_owned());
        self.ctx.request_repaint();
    }

    // ---------- события из фона ----------

    fn rechunk(&mut self) {
        self.rechunk_words(false);
    }

    fn rechunk_preserving_voices(&mut self) {
        self.rechunk_words(true);
    }

    fn grouped_words(&self, keep_voices: bool) -> Option<Vec<Phrase>> {
        let words = self.verified_words();
        if words.is_empty() {
            return None;
        }
        let known = if keep_voices { self.e.subs.as_slice() } else { &[] };
        let mut next = subs::chunk_with_voices(words, self.sub_per + 1, known);
        // фраза не висит дольше самого ролика: последней добавляется полсекунды показа, и она выходила за конец
        let end = self.e.dur;
        if end > 0.5 {
            for ph in &mut next {
                ph.t1 = ph.t1.min(end).max(ph.t0 + 0.1);
            }
        }
        Some(next)
    }

    fn rechunk_words(&mut self, keep_voices: bool) {
        let Some(next) = self.grouped_words(keep_voices) else { return };
        self.speaker_job = None;
        self.speaker_note.clear();
        self.replace_recognized_captions(next);
        self.sub_sel = None;
        self.sub_note = (crate::tf!("Готово: {} фраз.", self.e.subs.len()), false);
    }

    // ---------- экран ----------

    fn time_summary(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32) {
        let (mut r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if self.clip.as_ref().is_some_and(crate::extend::available) {
            let label = if width >= 480.0 { crate::t("Изменить границы") } else { crate::t("Границы") };
            let bw = w::button_width(ui, label);
            let area = Rect::from_min_size(pos2(r.right() - bw, r.center().y - w::CTL_H / 2.0), vec2(bw, w::CTL_H));
            let mut action = ui.new_child(egui::UiBuilder::new().id_salt("extend_recording").max_rect(area));
            let busy = self.eng.is_busy() || self.is_exporting();
            let hint = if busy { crate::t("Дождись завершения текущей задачи.") } else {
                crate::t("Добавить секунды из записи в начало или конец. Копия будет без монтажа.")
            };
            if w::button_dim(&mut action, p, label, Kind::Soft, !busy, false).on_hover_text(hint).clicked() && !busy {
                if self.watching() { self.toggle_play(); }
                censor::stop_audition();
                self.remember_draft(true);
                self.extend_request = self.clip.clone();
            }
            r.max.x = area.left() - 8.0;
        }
        let width = r.width();
        let resp = ui.interact(r, ui.scope_id().with("time_summary"), Sense::hover());
        let painter = ui.painter_at(r);
        let layout = |s: String| painter.layout_no_wrap(s, w::f(w::T_HINT), p.muted);
        let output = w::time_label(self.e.out_dur(), 1);
        let mut hint = crate::tf!("Отрезок {} – {} · На выходе {output}",t_fmt(self.e.a),t_fmt(self.e.b));
        if self.e.cut_total() > 0.0 { hint += &crate::tf!("\nВырезано {}", w::time_label(self.e.cut_total(), 1)); }
        if self.e.stop_total() > 0.0 { hint += &crate::tf!("\nОстановки под медиа {}", w::time_label(self.e.stop_total(), 1)); }
        let result=self.output_length_changed().then(||layout(crate::tf!("Итог {output}")));
        let left_w=result.as_ref().map_or(0.,|g|g.size().x+12.);
        let moment=self.clip.as_ref().and_then(Clip::moment_label);
        let stacked=moment.is_some() && result.is_some() && width<275. && r.height()>=2.*layout(output).size().y;
        if let Some(g)=result {
            let y=if stacked {r.top()} else {r.center().y-g.size().y*0.5};
            painter.galley(pos2(r.left(),y),g,p.muted);
        }
        if let Some(moment)=moment {
            hint += &format!("\n{moment}");
            let avail=if stacked {width} else {width-left_w};
            let base=moment.split(" · ").next().unwrap_or(&moment);
            let short=base.replace("Момент в записи ", "В записи ").replace("Начало в записи ", "В записи ").replace("Момент эфира ", "В эфире ");
            let time=base.split_whitespace().last().unwrap_or_default();
            if let Some(g)=[moment.as_str(),&short,time].into_iter().map(|s| layout(s.to_string())).find(|g|g.size().x<=avail) {
                let x=if stacked || left_w==0. {r.left()} else {r.right()-g.size().x};
                let y=if stacked {r.bottom()-g.size().y} else {r.center().y-g.size().y*0.5};
                painter.galley(pos2(x,y),g,p.muted);
            }
        }
        resp.on_hover_text(hint);
    }
    fn set_tool(&mut self, t: usize, _now: f64) {
        self.output_options=false;
        if t==0 {self.e.layer=None;}
        self.time_sel = None;
        self.blur_drag = None;
        if t == CHAT_TOOL {
            self.show_tool_monitor(1);
            let selected = self.chat_layer().or_else(|| self.nearest_chat_layer());
            self.e.layer = selected.map(Layer::Text);
            self.chat.new_group = false;
        } else if t == 1 && self.chat_layer().is_some() {
            self.e.layer = None;
        }
        if matches!(t, BLUR_TOOL | CHAT_TOOL) && self.tracks_expanded { self.tracks_preview = 1; }
        self.tool=t;
    }

    // ---------- шкала времени ----------

    fn timeline_length(&self) -> f64 {
        (self.e.dur + self.e.pauses().iter().map(|(_, d)| *d).sum::<f64>()).max(0.01)
    }

    fn timeline_position(&self) -> f64 {
        if let Some(pos) = self.scrub { return pos; }
        if let Some(hold) = self.bn_hold
            && let Some(banner) = self.e.banners.get(hold.index) {
            let elapsed = hold.time(self.e.speed).min(banner.d);
            return self.e.a + banner.t + self.e.shift(hold.index) + elapsed;
            }
        let pos = self.player.now_pos();
        let past_hold = self.last_hold_end.is_some_and(|at| (at - pos).abs() < 0.00001);
        let lookup = if past_hold { pos + 0.00001 } else { pos };
        pos + inserted_time(lookup, self.e.a, &self.e.pauses()) - lookup
    }

    fn zoom_timeline(&mut self, factor: f64, anchor: f64, fraction: Option<f64>) {
        let dur = self.timeline_length();
        let visible = dur / self.timeline_zoom;
        let offset = fraction.unwrap_or_else(|| {
            let relative = (anchor - self.timeline_start) / visible;
            if (0.0..=1.0).contains(&relative) { relative } else { 0.5 }
        });
        self.timeline_zoom = (self.timeline_zoom * factor).clamp(1.0, (dur / 0.5).max(1.0));
        let visible = dur / self.timeline_zoom;
        self.timeline_start = (anchor - visible * offset).clamp(0.0, (dur - visible).max(0.0));
    }

    fn timeline_wheel(&mut self,ui:&Ui,resp:&egui::Response,l:f32,pixels:f64,dur:f64) {
        if let Some(mouse) = resp.hover_pos().filter(|_| self.line_drag.is_none()) {
            let (zoom, pan) = ui.input(|i| {
                let zoom = if i.modifiers.ctrl || i.modifiers.command { i.zoom_delta() as f64 } else { 1.0 };
                let scroll = i.smooth_scroll_delta();
                // egui переводит Shift+колесо в X. Вертикальная составляющая
                // принадлежит списку, в том числе при зажатой средней кнопке.
                let pan = if self.timeline_zoom > 1.0 && i.modifiers.shift && zoom == 1.0 { scroll.x } else { 0.0 };
                (zoom, pan)
            });
            let frac = ((mouse.x - l) as f64 / pixels).clamp(0.0, 1.0);
            let visible = dur / self.timeline_zoom;
            if zoom != 1.0 && !ui.ctx().text_edit_focused() {
                self.zoom_timeline(zoom, self.timeline_start + frac * visible, Some(frac));
            } else if pan != 0.0 {
                self.timeline_start -= pan as f64 / pixels * visible;
                ui.input_mut(|i| i.smooth_scroll_delta.x = 0.0);
            }
        }
    }

    fn timeline_ruler_keys(&mut self,ui:&Ui,ruler_resp:&egui::Response,ruler_rect:Rect,dur:f64)->bool {
        let ruler_available = self.timeline_tools.open.is_none() && ruler_resp.enabled() && !ui.ctx().text_edit_focused()
            && ui.memory(|m| m.is_above_modal_layer(ruler_resp.layer_id));
        let focus_shortcut = ruler_available && (
            ui.input_mut(|i| i.focused && i.consume_key(egui::Modifiers::NONE, egui::Key::F6))
        );
        if focus_shortcut { ruler_resp.request_focus(); }
        if focus_shortcut || ruler_resp.gained_focus() {
            if !ui.clip_rect().contains_rect(ruler_rect) { ui.scroll_to_rect(ruler_rect,None); }
            ui.ctx().request_repaint();
        }
        let ruler_focused = ruler_resp.has_focus() && ruler_available;
        self.ruler_focus=if ruler_focused{Some(ruler_resp.id)}else{None};
        if ruler_focused {
            ui.memory_mut(|m| m.set_focus_lock_filter(ruler_resp.id, egui::EventFilter {
                horizontal_arrows: true, ..Default::default()
            }));
            if !self.player.path.is_empty() && self.line_drag.is_none() && self.track_drag.is_none() {
                let mut at = self.timeline_position();
                let mut seek = false;
                let mut mark = None;
                ui.input_mut(|input| input.events.retain(|event| {
                    let egui::Event::Key { key, pressed: true, modifiers, .. } = event else { return true; };
                    use egui::Key;
                    if modifiers.ctrl || modifiers.command || modifiers.mac_cmd || modifiers.alt { return true; }
                    // Как и весь монтажный таймлайн, шаг задан сеткой 30 fps,
                    // независимо от частоты кадров исходника и скорости просмотра.
                    if modifiers.shift && matches!(key, Key::Home | Key::End) {
                        mark = Some(*key == Key::Home);
                        return false;
                    }
                    // On the timeline use the same physical bindings as the main player.
                    let step = match self.keys.resolve(event) {
                        Some(KeyAction::Back|KeyAction::Forward)=>1./crate::player::FPS,
                        Some(KeyAction::Back5|KeyAction::Forward5)=>5.,
                        _ if matches!(key,Key::Home|Key::End)=>0.,
                        _ => return true,
                    };
                    at = match key {
                        Key::ArrowLeft => (at - step).max(0.0),
                        Key::ArrowRight => (at + step).min(dur),
                        Key::Home if modifiers.is_none() => 0.0,
                        Key::End if modifiers.is_none() => dur,
                        _ => return true,
                    };
                    seek = true;
                    false
                }));
                if seek {
                    let source = source_time(at,self.e.a,&self.e.pauses()).clamp(0.0,self.e.dur.max(0.01));
                    self.seek_timeline(at, source, true);
                    self.scrub = None;
                    let visible = dur / self.timeline_zoom;
                    if at < self.timeline_start || at > self.timeline_start + visible {
                        self.timeline_start = (at - visible * 0.5).clamp(0.0, (dur - visible).max(0.0));
                    }
                    ui.ctx().request_repaint();
                }
                if let Some(start) = mark {
                    self.mark_trim_here(start);
                    ui.ctx().request_repaint();
                }
            }
        }
        ruler_focused
    }

    #[cfg(test)]
    fn timeline(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        self.timeline_with_ruler(ui,p,width,None);
    }

    fn seek_soft(&mut self, t: f64, final_frame: bool) {
        if !self.watching() && (self.player.pos - t).abs() < 0.00001 && self.bn_hold.is_none()
            && (!final_frame || self.player.pending_frame()) { return; }
        // Пока мышь движется, даём текущему кадру дорисоваться даже на медленных ПК.
        // Последняя позиция при отпускании кнопки всегда имеет приоритет.
        if final_frame || self.player.playing || (!self.player.pending_frame() && self.last_seek.elapsed().as_millis() >= 65) {
            self.last_seek = std::time::Instant::now();
            let at = t.clamp(0.0, self.e.dur.max(0.0));
            self.seek_preview(at);
        }
    }

    fn subtitle_times(&mut self,ui:&mut Ui,p:&Pal,index:usize)->bool{
        let mut selected=false;
        for side in 1..=2{
            if side==2 {w::label(ui,p,"–",w::T_HINT,true);}
            let ph=&self.e.subs[index];
            let mut value=if side==1{ph.t0}else{ph.t1};
            let tip=if side==1{crate::t("Начало фразы")}else{crate::t("Конец фразы")};
            let response=ui.push_id(("phrase_time",index,side),|ui|{
                ui.spacing_mut().button_padding.x=5.;
                ui.spacing_mut().interact_size.x=52.;
                ui.style_mut().override_font_id=Some(w::f(w::T_TEXT));
                crate::w::number(ui,w::time_field(&mut value,2).speed(0.01)
                    .custom_formatter(|v,_|w::time_label(v,2).trim_end_matches(" с").to_owned()))
            }).inner.on_hover_text(crate::tf!("{tip}. Нажми для ввода или потяни. Длина {}",w::time_label(ph.t1-ph.t0,2)));
            #[cfg(test)]
            subtitle_panel::record(ui,if side==1 {"start"} else {"end"},&response);
            selected|=response.clicked() || response.drag_started() || response.gained_focus();
            if response.changed(){self.drag_sub(index,side,value);}
        }
        selected
    }

}

/// Какой уголок рамки r тянут, если якорь a стоит на месте: противоположный якорю. Номера как в Part::Corner.
fn far_corner(r: Rect4, a: [f64; 2]) -> usize {
    let right = (a[0] - r[0]).abs() < (a[0] - r[2]).abs();
    let bottom = (a[1] - r[1]).abs() < (a[1] - r[3]).abs();
    right as usize + 2 * bottom as usize
}

/// Линия рамки: цвет на тёмной подложке, по пикселю с каждой стороны. Читается и на светлом, и на тёмном кадре.
fn frame_stroke(pnt: &egui::Painter, r: Rect, col: Color32, width: f32) {
    pnt.rect_stroke(r.expand(1.0), 0.0, Stroke::new(width + 2.0, Color32::from_black_alpha(UNDER)), StrokeKind::Inside);
    pnt.rect_stroke(r, 0.0, Stroke::new(width, col), StrokeKind::Inside);
}

/// Ручка рамки: белая с обводкой цвета акцента; под мышью и пока тянут — наоборот и чуть крупнее.
fn handle(pnt: &egui::Painter, c: Pos2, size: Vec2, p: &Pal, hot: bool) {
    let r = Rect::from_center_size(c, size + if hot { vec2(2.0, 2.0) } else { vec2(0.0, 0.0) });
    pnt.rect_filled(r.expand(1.0), CornerRadius::same(3), Color32::from_black_alpha(UNDER + 30));
    pnt.rect_filled(r, CornerRadius::same(2), if hot { p.accent } else { Color32::WHITE });
    pnt.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.5, if hot { Color32::WHITE } else { p.accent }), StrokeKind::Inside);
}

/// Затемняет area вне рамок holes. Сетка по краям рамок, одна заливка на ряд ячеек:
/// пересекающиеся рамки не затемняются дважды, швов между кусками нет.
fn dim_outside(pnt: &egui::Painter, area: Rect, holes: &[Rect], col: Color32) {
    let (mut xs, mut ys) = (vec![area.left(), area.right()], vec![area.top(), area.bottom()]);
    for h in holes {
        xs.extend([h.left().clamp(area.left(), area.right()), h.right().clamp(area.left(), area.right())]);
        ys.extend([h.top().clamp(area.top(), area.bottom()), h.bottom().clamp(area.top(), area.bottom())]);
    }
    for v in [&mut xs, &mut ys] {
        v.sort_by(f32::total_cmp);
        v.dedup();
    }
    let mut mesh = egui::Mesh::default();
    for wy in ys.windows(2) {
        let mut run: Option<f32> = None;
        for wx in xs.windows(2) {
            let c = pos2((wx[0] + wx[1]) / 2.0, (wy[0] + wy[1]) / 2.0);
            if holes.iter().any(|h| h.contains(c)) {
                if let Some(x0) = run.take() {
                    mesh.add_colored_rect(Rect::from_min_max(pos2(x0, wy[0]), pos2(wx[0], wy[1])), col);
                }
            } else if run.is_none() {
                run = Some(wx[0]);
            }
        }
        if let Some(x0) = run {
            mesh.add_colored_rect(Rect::from_min_max(pos2(x0, wy[0]), pos2(area.right(), wy[1])), col);
        }
    }
    pnt.add(egui::Shape::mesh(mesh));
}

const TAG_PAD: Vec2 = vec2(7.0, 3.0);

fn tag_size(pnt: &egui::Painter, text: &str) -> Vec2 {
    pnt.layout_no_wrap(text.to_owned(), w::fb(w::T_HINT), Color32::WHITE).size() + TAG_PAD * 2.0
}

/// Плашка с текстом: левый верхний угол в точке min.
fn tag_at(pnt: &egui::Painter, min: Pos2, text: &str, bg: Color32, fg: Color32) {
    let g = pnt.layout_no_wrap(text.to_owned(), w::fb(w::T_HINT), fg);
    let r = Rect::from_min_size(min, g.size() + TAG_PAD * 2.0);
    pnt.rect_filled(r.expand(1.0), CornerRadius::same(6), Color32::from_black_alpha(90));
    pnt.rect_filled(r, CornerRadius::same(5), bg);
    pnt.galley(min + TAG_PAD, g, fg);
}

/// Подпись рамки: плашка внутри в левом верхнем углу; у маленькой рамки — снаружи над ней или под ней.
/// За край ролика lim не выходит. У выбранной рамки плашка цвета акцента, у остальных тёмная.
fn frame_tag(pnt: &egui::Painter, p: &Pal, r: Rect, lim: Rect, text: &str, on: bool) {
    let sz = tag_size(pnt, text);
    let mut at = if r.width() >= sz.x + 20.0 && r.height() >= sz.y + 30.0 {
        r.left_top() + vec2(9.0, 9.0)
    } else if r.top() - sz.y - 8.0 >= lim.top() {
        pos2(r.left(), r.top() - sz.y - 8.0)
    } else {
        pos2(r.left(), r.bottom() + 8.0)
    };
    at.x = at.x.clamp(lim.left() + 2.0, (lim.right() - sz.x - 2.0).max(lim.left() + 2.0)).round();
    at.y = at.y.clamp(lim.top() + 2.0, (lim.bottom() - sz.y - 2.0).max(lim.top() + 2.0)).round();
    if on {
        tag_at(pnt, at, text, p.accent, p.on_accent);
    } else {
        tag_at(pnt, at, text, Color32::from_black_alpha(170), Color32::from_white_alpha(225));
    }
}

/// Кружок цвета: выбранный обведён кольцом.
/// Кружок «свой цвет» в конце ряда готовых: нажатие раскрывает под рядом палитру. Если свой цвет уже выбран,
/// кружок показывает его и обведён; иначе это радужное кольцо.
fn custom_swatch(ui: &mut Ui, p: &Pal, key: &str, cur: &str) {
    let id = egui::Id::unique(("custom_color", key));
    let is_hex = cur.starts_with('#');
    let custom = is_hex.then(|| {
        let c = paint::color(cur);
        Color32::from_rgb(c[0], c[1], c[2])
    });
    let resp = w::palette_swatch(ui, p, custom);
    if resp.clicked() {
        let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
}

/// Палитра под рядом кружков, если её раскрыли. Возвращает выбранный цвет в виде «#rrggbb».
fn custom_picker(ui: &mut Ui, p: &Pal, key: &str, cur: &str) -> Option<String> {
    let id = egui::Id::unique(("custom_color", key));
    if !ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) {
        return None;
    }
    let c0 = paint::color(cur);
    let mut c = Color32::from_rgb(c0[0], c0[1], c0[2]);
    let w0 = ui.available_width().clamp(120.0, 260.0);
    let mut out = None;
    ui.push_id(key, |ui| {
        ui.add_space(4.0);
        if w::color_picker(ui, p, &mut c, w0, 130.0) {
            out = Some(format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()));
        }
        ui.add_space(4.0);
    });
    out
}

fn swatch(ui: &mut Ui, p: &Pal, rgb: [u8; 3], on: bool, tip: &str) -> egui::Response {
    w::swatch(ui, p, Color32::from_rgb(rgb[0], rgb[1], rgb[2]), on, tip)
}

/// The menu's existing opening animation owns its angle. Hover only bends the arms.
fn editor_chevron(ui: &Ui, resp: &egui::Response, half: f32, height: f32) -> [Vec2; 3] {
    let t = w::symbol_phase(ui, resp.id.with("chevron-bend"), resp.enabled() && (resp.hovered() || resp.has_focus()));
    let bend = t * t * (3. - 2. * t);
    let x = half - 0.8 * bend;
    let y = height * (1. + 0.65 * bend);
    [vec2(-x, -y), vec2(0., y), vec2(x, -y)]
}

/// Expand one monitor without changing the app window or either crop.
fn expand_monitor(ui:&mut Ui,p:&Pal,source:bool)->egui::Response {
    let (r,resp)=ui.allocate_exact_size(Vec2::splat(w::CTL_H),Sense::click());
    let label = if source { crate::t("Увеличить исходник") } else { crate::t("Увеличить результат") };
    let paint=ui.painter();
    let r = if p.glass {
        w::paint_named_button_frame(ui, p, r, &resp, label, Kind::Soft, true);
        w::painted_rect(ui, p, &resp, r)
    } else {
        resp.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,resp.enabled(),label));
        if resp.has_focus() {paint.rect_stroke(r,8,Stroke::new(1.5,p.text),StrokeKind::Inside);}
        if resp.hovered(){paint.rect_filled(r.shrink(2.),7,p.text.gamma_multiply(0.08));}
        r
    };
    let active=resp.hovered()||resp.has_focus();
    let ink=if p.glass || active {p.text}else{p.muted};
    w::icon_hover_for(ui,r.center(),'\u{e0a6}',18.,ink,resp.id,resp.enabled() && active);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(crate::tf!("{label} · Esc для возврата"))
}

/// Кнопка вида клипа: на всю ширину колонки, выбранная подсвечена, подсветка плавная.
fn mode_button(ui: &mut Ui, p: &Pal, text: &str, key: &str, on: bool, width: f32) -> egui::Response {
    let text = crate::t(text);
    let (r, resp) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
    resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),on,text));
    let fg=w::choice_face(ui,p,&resp,r,on);
    // схема: маленький вертикальный клип и что в нём окажется
    let pnt = ui.painter();
    let ph = Rect::from_min_size(pos2(r.left() + 12.0, r.center().y - 18.0), vec2(21.0, 36.0));
    let (strong, weak) = (fg.gamma_multiply(0.9), fg.gamma_multiply(0.3));
    let rad = CornerRadius::same(3);
    let phase = w::symbol_phase(ui, resp.id.with("mode-preview"), resp.enabled() && (resp.hovered() || resp.has_focus()));
    let k = phase * phase * (3. - 2. * phase);
    match key {
        "fill" => {
            let inset = (std::f32::consts::PI * phase).sin().powi(2);
            if inset > 0.001 { pnt.rect_filled(ph, rad, weak); }
            pnt.rect_filled(ph.shrink2(vec2(2.5, 6.) * inset), rad, strong);
        }
        "split" => {
            let cut = ph.top() + 13.0 + 8.0 * k;
            pnt.rect_filled(Rect::from_min_max(ph.min, pos2(ph.right(), cut - 1.0)), rad, strong);
            pnt.rect_filled(Rect::from_min_max(pos2(ph.left(), cut + 1.0), ph.max), rad, fg.gamma_multiply(0.55));
        }
        "fit" => {
            pnt.rect_filled(ph, rad, weak);
            pnt.rect_filled(Rect::from_center_size(ph.center(), vec2(21.0, 12.0 + 8.0 * k)), CornerRadius::ZERO, strong);
        }
        _ => {
            pnt.rect_stroke(ph, rad, Stroke::new(1.0, weak), StrokeKind::Inside);
            let cut = Rect::from_center_size(ph.center(), vec2(15.0 + 2. * k, 14.0 + 12. * k));
            pnt.rect_filled(cut, CornerRadius::same(1), strong);
            for q in [cut.left_top(), cut.right_top(), cut.left_bottom(), cut.right_bottom()] {
                pnt.rect_filled(Rect::from_center_size(q, vec2(4.0, 4.0)), CornerRadius::same(1), fg);
            }
        }
    }
    // Keep the entire name inside its own card, independently of adjacent
    // controls. In narrow inspectors use balanced wrapped labels, not clipped
    // one-line fragments or tooltips instead of readable text.
    let x=ph.right()+9.;
    let room=(r.right()-9.-x).max(25.);
    let label=pnt.layout(text.to_owned(),w::fb(w::T_TEXT),fg,room);
    let label=if label.size().y>36. {pnt.layout(text.to_owned(),w::fb(12.),fg,room)} else {label};
    let text_pos=pos2(x,r.center().y-label.size().y/2.);
    pnt.with_clip_rect(r.shrink(4.)).galley(text_pos,label,fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[test]
fn clip_layout_cards_fit_complete_cyrillic_labels_at_compact_width() {
    let ctx=egui::Context::default();
    w::setup_fonts(&ctx);
    let p=w::palette("dark");
    w::apply_style(&ctx,&p);
    for width in [110.,118.,146.,225.] {
        let mut cards=Vec::new();
        let mut output=ctx.run_ui(egui::RawInput::default(),|ui|{
            cards.clear();
            for &(label,key) in MODES { cards.push((label,mode_button(ui,&p,label,key,false,width).rect)); }
        });
        output.textures_delta.clear();
        for (label,card) in cards {
            let item=output.shapes.iter().find_map(|clipped|if let egui::Shape::Text(text)=&clipped.shape
                && text.galley.text()==label {Some(clipped)} else {None}).expect("full mode label painted");
            let ink=item.shape.visual_bounding_rect();
            assert!(card.shrink(2.).contains_rect(ink),"{label} width {width}: {ink:?} in {card:?}");
            assert!(item.clip_rect.expand(0.5).contains_rect(ink),"{label} is clipped in its mode card");
        }
    }
}

/// Текстура из кэша или новая. Отдельная функция, чтобы не занимать весь редактор на время рисования.
fn tex_in(ctx: &egui::Context, cache: &mut HashMap<String, (TextureHandle, [usize; 2], Arc<RgbaImage>)>, key: &str, make: impl FnOnce() -> Option<RgbaImage>) -> Option<(egui::TextureId, [usize; 2], Arc<RgbaImage>)> {
    if let Some((t, s, image)) = cache.get(key) {
        return Some((t.id(), *s, image.clone()));
    }
    let im = make()?;
    let size = [im.width() as usize, im.height() as usize];
    let t = ctx.load_texture(key, ColorImage::from_rgba_unmultiplied(size, im.as_raw()), TextureOptions::LINEAR);
    let id = t.id();
    if cache.len() > 400 || cache.values().map(|(_,_,im)|im.len()).sum::<usize>() + im.len() > 48*1024*1024 {
        cache.clear();
    }
    let im = Arc::new(im);
    cache.insert(key.into(), (t, size, im.clone()));
    Some((id, size, im))
}

/// Выбор шрифта с поиском: сначала основные, потом свои, потом все шрифты Windows. Возвращает true, если шрифт сменили.
fn font_picker(ui: &mut Ui, p: &Pal, id: &str, cur: &mut String, width: f32) -> bool {
    let mut changed = false;
    let fid = egui::Id::unique(("fontq", id));
    egui::ComboBox::from_id_salt(id).selected_text(cur.clone()).width(width).height(420.0).truncate().show_combo(ui, |ui| {
        let mut q: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
        let r = crate::w::edit_field(ui,p,true,egui::TextEdit::singleline(&mut q).hint_text(crate::t("поиск шрифта")).desired_width(width.max(200.0)));
        if r.changed() {
            ui.data_mut(|d| d.insert_temp(fid, q.clone()));
        }
        r.request_focus();
        let ql = q.trim().to_lowercase();
        let list = paint::list();
        let mut group = 255u8;
        for e in list.iter().filter(|e| ql.is_empty() || e.name.to_lowercase().contains(&ql)) {
            if e.group != group {
                group = e.group;
                let head = match group {
                    0 => crate::t("Основные"),
                    1 => crate::t("Свои шрифты"),
                    _ => crate::t("Системные шрифты"),
                };
                ui.label(egui::RichText::new(head).font(w::fb(w::T_HINT)).color(p.muted));
            }
            let label = if e.cyr { e.name.clone() } else { crate::tf!("{} · без кириллицы", e.name) };
            if ui.fc_choice(*cur == e.name, label).clicked() && *cur != e.name {
                *cur = e.name.clone();
                changed = true;
                ui.close();
            }
        }
    });
    changed
}

/// Кнопки «Добавить шрифт» и «Папка шрифтов». Возвращает подсказку для строки состояния.
fn font_buttons(ui: &mut Ui, p: &Pal) -> Option<String> {
    let mut note = None;
    if w::button_compact(ui, p, "Добавить шрифт…", Kind::Soft, true).on_hover_text(crate::t("Файлы .ttf, .otf, .ttc копируются в папку fonts программы")).clicked()
        && let Some(files) = rfd::FileDialog::new().add_filter(crate::t("Шрифты"), &["ttf", "otf", "ttc"]).pick_files() {
        let n = paint::add_files(&files);
        note = Some(if n > 0 { crate::tf!("Добавлено шрифтов: {n}. Они в начале списка, в разделе «Свои шрифты».") } else { crate::t("Не получилось скопировать шрифт.").into() });
        }
    // список шрифтов перечитывается сам, когда в папке что-то меняется: кнопка «Обновить» больше не нужна
    if w::button_compact(ui, p, "Папка шрифтов", Kind::Soft, true).on_hover_text(crate::t("Положи туда свои шрифты: они появятся в списке сами")).clicked() {
        crate::app::open_path(&paint::user_fonts_dir().to_string_lossy());
    }
    note
}

mod draft_source;
mod batch;
pub(crate) use draft_source::{DraftGate,PreparedMedia};
pub(crate) use draft_source::{SourceId,lock_source_tracked};
mod analysis_scope;
pub(crate) use analysis_scope::{SpeechOrigin, SpeechSignal, VisualCoverage};
pub(crate) mod auto_blur;
#[cfg(any(windows, test))]
mod blur_focus;
mod director;
#[cfg(test)]
mod asr_censor;
