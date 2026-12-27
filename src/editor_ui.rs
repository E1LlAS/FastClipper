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
mod track_selection;
mod camera_motion;
mod speech_trim;
mod subtitle_panel;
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
}

const TOOLS: &[&str] = &["Рамки", "Надписи", "Субтитры", "Медиа", "Фоновое видео", "Картинка", "Размытие"];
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
const LINE_H: f32 = 140.0;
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
    let hit = |i: usize, outside: bool| {
        let &(a,b) = items.get(i)?;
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
        if self.registration_failed { "Видео создано, но не в библиотеке" } else { "Экспорт не завершён" }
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
    layout_status: Option<(&'static str, String)>,
    stock_img: Option<(usize, usize, Vec<u8>)>,
    stock_tex: Option<TextureHandle>,
    /// СДВГ-видео в окне «Что получится» играет вместе с клипом
    stock_play: crate::player::StockLoop,
    previews: asset_preview::Previews,
    banner_previews: HashMap<usize, BannerPreview>,
    textures: HashMap<String, (TextureHandle, [usize; 2], Arc<RgbaImage>)>,
    tool: usize,
    grab: Option<Grab>,
    line_drag: Option<LineDrag>,
    magnet: snap::Magnet,
    track_drag: Option<VideoTrack>,
    out_drag: Option<(Pos2, [f64; 2], bool)>,
    div_drag: Option<usize>,
    scene_drag: Option<usize>,
    /// на сколько точек выше или ниже границы её взяли: линия не прыгает под курсор
    div_off: f32,
    /// измеренная высота всего, что стоит под «Что получится»: по ней считается высота результата
    desc: String,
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
    if let Some(view)=&e.portrait {stamp.push_str(&format!("/portrait/{view:?}"));}
    if e.scenes.is_empty() && let Some(rect)=e.alternate_crop {stamp.push_str(&format!("/other-crop/{rect:?}"));}
    if !e.markers.is_empty() {stamp.push_str(&format!("/markers/{:?}", e.markers));}
    if e.mask_subtitles {stamp.push_str("/mask-subtitles");}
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
        w::label(ui, p, "Скорость", w::T_HINT, true);
    }
    let padding = if width >= 380.0 { 10.0 } else if width >= 285.0 { 7.0 } else { 5.0 };
    let clicked = w::seg_padded(ui, p, "clip_speed", &["1×", "1.25×", "1.5×", "2×"], &mut preset, padding);
    let mut value = if clicked { VALUES[preset] } else { current };
    let response = crate::w::number(ui,egui::DragValue::new(&mut value).range(edit::SPEED_RANGE)
        .min_size(vec2(58.0, w::CTL_H)).speed(0.01).fixed_decimals(2)
        .custom_formatter(|n, _| if VALUES.contains(&n) { "Своя…".to_string() } else { format!("{n:.2}×") })
        .custom_parser(parse_speed).update_while_editing(false))
        .on_hover_text("Своя скорость. Нажми и введи число или потяни мышью.");
    if !p.glass {
        let outline = if response.has_focus() || response.hovered() { p.accent } else { w::lerp(p.border, p.muted, 0.55) };
        ui.painter().rect_stroke(response.rect, CornerRadius::same(8), Stroke::new(1.0, outline), StrokeKind::Inside);
    }
    (response, if clicked { VALUES[preset] } else { (value * 100.0).round() / 100.0 })
}

#[cfg(test)]
mod speed_tests {
    use super::*;
    #[test]
    fn timeline_pointer_moves_and_resizes() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store,crossbeam_channel::unbounded().0), ctx.clone());
        ed.e.dur = 10.0;
        ed.e.b = 10.0;
        ed.e.subs = vec![subs::Phrase { t0: 2.0, t1: 4.0, text: "Фраза".into() }];
        ed.e.texts.push(Text { text:"Тест".into(), font:String::new(), size:50.0, color:"Белый".into(),
            x:0.5, y:0.5, anim:"Без анимации".into(), out: "Без анимации".into(), at:1.0, length:None });
        ed.e.banners.push(ed.bn_next.clone());
        ed.e.music = Some(edit::Music { path:"music.wav".into(), at:1.0, from:0.0, vol:1.0, dur:15.0, repeat:false, length:None });
        ed.e.ranges = vec![edit::Range { t0:4.0, t1:6.0, cut:false, beep: 0.0, sound: Default::default() }];
        ed.player.path = String::new();
        let frame = |ed: &mut EditorUi, events| {
            let input = egui::RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(516.0,220.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| ed.timeline(ui,&p,516.0)).textures_delta.clear();
        };
        let point = |t:f32,y:f32| pos2(8.0+50.0*t,y);
        let button = |pos,pressed| egui::Event::PointerButton { pos, button:egui::PointerButton::Primary, pressed, modifiers:Default::default() };
        let drag = |ed:&mut EditorUi,y:f32,a:f32,b:f32| {
            let (start,end) = (point(a,y),point(b,y));
            frame(ed,vec![egui::Event::PointerMoved(start),button(start,true)]);
            frame(ed,vec![egui::Event::PointerMoved(end)]);
            let during = ed.timeline_position();
            frame(ed,vec![button(end,false)]);
            assert!(ed.line_drag.is_none());
            during
        };
        frame(&mut ed,vec![]);
        assert_eq!(drag(&mut ed,14.0,0.0,7.0),7.0);
        assert_eq!((ed.e.a,ed.e.b),(0.0,10.0));
        drag(&mut ed,116.0,4.0,5.0);
        assert_eq!(ed.e.subs[0].t1,5.0);
        drag(&mut ed,116.0,2.0,2.5);
        drag(&mut ed,116.0,3.0,4.0);
        assert_eq!((ed.e.subs[0].t0,ed.e.subs[0].t1),(3.5,6.0));
        drag(&mut ed,58.0,6.0,4.0);
        assert_eq!(ed.e.banners[0].d,3.0);
        drag(&mut ed,85.0,10.0,8.0);
        assert_eq!(ed.e.texts[0].length,Some(7.0));
        drag(&mut ed,150.0,10.0,7.0);
        assert_eq!(ed.e.music.as_ref().unwrap().length,Some(6.0));
        drag(&mut ed,32.0,4.0,3.5);
        assert_eq!(ed.e.ranges[0].t0,3.5);
        drag(&mut ed,32.0,0.0,1.0);
        drag(&mut ed,32.0,10.0,9.0);
        assert_eq!((ed.e.a,ed.e.b),(1.0,9.0));
        ed.e.banners[0].pause = true;
        let here = drag(&mut ed,14.0,0.0,3.0);
        assert!((here-3.9).abs()<0.001);
        assert!((ed.timeline_position()-here).abs()<0.001);
        ed.e.a = 0.0;
        ed.e.b = 10.0;
        ed.e.banners[0].t = 9.5;
        ed.e.banners[0].d = 4.0;
        frame(&mut ed,vec![]);
        drag(&mut ed,58.0,9.5/1.4,11.0/1.4);
        let bn = &ed.e.banners[0];
        assert!((bn.t-9.9).abs()<0.001 && (bn.t+bn.d-13.5).abs()<0.001);
        // Перенос обычного баннера через вставку в 5 с. Время на шкале 9 с,
        // в исходнике 4 с. При перетягивании за середину учитываем захват.
        ed.e.banners[0].t = 3.0;
        ed.e.banners[0].d = 5.0;
        let mut overlay = ed.bn_next.clone();
        overlay.t = 2.0;
        overlay.d = 1.0;
        overlay.pause = false;
        ed.e.banners.push(overlay);
        frame(&mut ed,vec![]);
        drag(&mut ed,58.0,2.5/1.5,9.5/1.5);
        assert_eq!(ed.e.banners[1].t,4.0);
        assert_eq!(ed.e.banners[1].t+ed.e.shift(1),9.0);
        drag(&mut ed,58.0,10.0/1.5,11.0/1.5);
        assert_eq!(ed.e.banners[1].d,2.0);
        ed.e.banners[1].t = 2.0;
        ed.e.banners[1].d = 4.0;
        frame(&mut ed,vec![]);
        drag(&mut ed,58.0,2.0/1.5,5.8/1.5);
        let overlay = &ed.e.banners[1];
        assert!(overlay.t > 2.9 && overlay.t < 3.0);
        assert!((overlay.t+ed.e.shift(1)+overlay.d-6.0).abs()<0.001);
        // Даже на одной вертикали с головкой должен нажиматься крестик.
        ed.e.banners.clear();
        ed.e.ranges = vec![edit::Range { t0:4.9,t1:5.1,cut:true, beep: 0.0, sound: Default::default() }];
        ed.time_sel = Some(TimeSel::Range(0));
        ed.bn_hold = None;
        ed.player.pos = 5.0;
        frame(&mut ed,vec![]);
        drag(&mut ed,8.0,5.0,5.0);
        assert!(ed.e.ranges.is_empty());
        assert_eq!(ed.player.pos,5.0);
    }

    #[test]
    fn short_blocks_have_separate_handles() {
        let items = [(15.0,45.0),(45.0,53.0),(53.0,100.0)];
        for (x,mode) in [(41.0,1),(49.0,0),(57.0,2)] {
            assert_eq!(lane_hit(&items,Some(1),x,0.0,100.0),Some((1,mode)));
        }
        assert_eq!(lane_hit(&items,Some(1),48.0,47.0,100.0),Some((1,0)));
        assert_eq!(lane_hit(&items,Some(1),70.0,0.0,100.0),Some((2,0)));
    }

    #[test]
    fn speed_selection_and_custom_value() {
        assert_eq!(parse_speed("1,75×"), Some(1.75));
        assert_eq!(parse_speed("2.50"), Some(2.5));
        assert_eq!(parse_speed("NaN"), None);
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        let mut speed = 1.0;
        let mut frame = |width: f32, events| {
            let mut field = Rect::NOTHING;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 70.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                ui.horizontal(|ui| {
                    let (resp, new) = speed_row(ui, &p, speed, width);
                    field = resp.rect;
                    speed = new;
                });
            }).textures_delta.clear();
            assert!(field.right() <= width, "width {width}, field {field:?}");
            (field, speed)
        };
        for width in [240.0, 285.0, 315.0, 380.0, 510.0] { frame(width, vec![]); }
        let (field, _) = frame(510.0, vec![]);
        let pointer = |pos, pressed| vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
        }];
        for (offset, expected) in [(25.0, 2.0), (68.0, 1.5), (118.0, 1.25), (162.0, 1.0)] {
            let pos = pos2(field.left() - offset, field.center().y);
            frame(510.0, pointer(pos, true));
            assert_eq!(frame(510.0, pointer(pos, false)).1, expected, "offset {offset}");
        }
        for (text, expected) in [("3,75", 3.75), ("9", 5.0), ("0.1", 0.5)] {
            let pos = field.center();
            frame(510.0, pointer(pos, true));
            frame(510.0, pointer(pos, false));
            frame(510.0, vec![egui::Event::Text(text.into())]);
            let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None,
                pressed: true, repeat: false, modifiers: Default::default() };
            assert_eq!(frame(510.0, vec![enter]).1, expected, "input {text}");
        }
    }

    #[test]
    fn ruler_tab_focus_seeks_and_leaves_text_and_horizontal_shortcuts_alone() {
        use egui::{Event, Key, Modifiers};
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store,crossbeam_channel::unbounded().0), ctx.clone());
        // A missing local fixture keeps this a UI/transport test, with no network or renderer dependency.
        ed.player.path = std::env::temp_dir().join("fastclipper-keyboard-missing-fixture.mp4").to_string_lossy().into_owned();
        ed.player.pos = 0.9;
        ed.e.dur = 10.0;
        ed.e.b = 10.0;
        ed.e.banners.push(edit::Banner { t: 1.0, d: 2.0, pause: true, ..ed.bn_next.clone() });
        let mut text = String::new();
        let mut field = None;
        let mut frame = |ed: &mut EditorUi, events| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO,vec2(616.0,260.0))), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                ed.timeline(ui, &p, 616.0);
                field = Some(ui.text_edit_singleline(&mut text).id);
            });
            output.textures_delta.clear();
            let has_ring = output.shapes.iter().any(|clip| matches!(&clip.shape,
                egui::Shape::Rect(rect) if rect.stroke.width == 1.5 && rect.stroke.color == p.text && rect.rect.height() == 19.0
            ));
            (ctx.memory(|m| m.focused()), has_ring, field)
        };
        let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let nearly = |a:f64,b:f64| assert!((a-b).abs() < 1e-8, "{a} != {b}");
        frame(&mut ed, vec![]);
        frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        nearly(ed.player.pos, 0.9);
        let (ruler, ring, _) = frame(&mut ed, vec![key(Key::Tab, Modifiers::NONE)]);
        assert!(ruler.is_some() && ring, "Tab should focus and visibly outline the ruler");
        frame(&mut ed, vec![]);
        assert_eq!(frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]).0, ruler);
        nearly(ed.player.pos, 0.9 + 1.0 / crate::player::FPS);
        frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::ALT)]);
        nearly(ed.player.pos, 0.9 + 1.0 / crate::player::FPS);
        frame(&mut ed, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
        nearly(ed.player.pos, 0.9);
        frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        nearly(ed.player.pos, 0.9 + 1.0 / crate::player::FPS);
        frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
        nearly(ed.player.pos, 3.9 + 1.0 / crate::player::FPS);
        nearly(ed.timeline_position(), 5.9 + 1.0 / crate::player::FPS);
        assert!(ed.bn_hold.is_none());
        ed.timeline_zoom = 4.0;
        frame(&mut ed, vec![key(Key::End, Modifiers::NONE)]);
        nearly(ed.player.pos, 10.0);
        nearly(ed.timeline_start, 9.0);
        assert!(ed.bn_hold.is_none());
        frame(&mut ed, vec![key(Key::Home, Modifiers::NONE)]);
        nearly(ed.player.pos, 0.0);
        nearly(ed.timeline_start, 0.0);
        let mut moved_through_row = false;
        let mut reached_field = false;
        for _ in 0..10 {
            let (focus, ring, field) = frame(&mut ed, vec![key(Key::Tab, Modifiers::NONE)]);
            assert!(!ring);
            if focus == field {
                reached_field = true;
                break;
            }
            moved_through_row |= ed.track_selection.owner == focus && focus.is_some();
        }
        assert!(moved_through_row && reached_field);
        frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        nearly(ed.player.pos, 0.0);
    }

    #[test]
    fn long_recording_keeps_tiny_bodies_and_trim_separate() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store,crossbeam_channel::unbounded().0), ctx.clone());
        ed.e.dur = 600.0;
        ed.e.b = 600.0;
        ed.e.subs = vec![subs::Phrase { t0: 120.0, t1: 120.5, text: "Слово".into() }];
        ed.sub_sel = Some(0);
        ed.e.ranges = vec![
            edit::Range { t0:0.0, t1:0.5, cut:false, beep:0.45, sound: Default::default() },
            edit::Range { t0:599.5, t1:600.0, cut:false, beep:0.45, sound: Default::default() },
        ];
        let frame = |ed:&mut EditorUi, events| {
            let input = egui::RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(616.0,220.0))), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                ed.hotkeys(ui);
                ed.timeline(ui, &p, 616.0);
            });
            output.textures_delta.clear();
            output.platform_output.cursor_icon
        };
        let button = |pos,pressed| egui::Event::PointerButton {
            pos, button:egui::PointerButton::Primary, pressed, modifiers:Default::default(),
        };
        let press = |ed:&mut EditorUi, x, y, cursor| {
            let pos = pos2(x,y);
            assert_eq!(frame(ed,vec![egui::Event::PointerMoved(pos)]),cursor, "hover at {pos:?}");
            frame(ed,vec![button(pos,true)]);
            let drag = ed.line_drag;
            frame(ed,vec![button(pos,false)]);
            drag
        };
        use egui::CursorIcon::{Grab, ResizeHorizontal};
        frame(&mut ed,vec![]);
        // 1 секунда на пиксель. Каждые полсекунды занимают 6 видимых пикселей.
        assert!(matches!(press(&mut ed,11.,34.,Grab),Some(LineDrag::Range(0,0,_))));
        assert!(matches!(press(&mut ed,11.,34.,Grab),Some(LineDrag::Range(0,0,_))));
        assert!(matches!(press(&mut ed,8.,25.,ResizeHorizontal),Some(LineDrag::A(_))));
        assert!(matches!(press(&mut ed,605.,34.,Grab),Some(LineDrag::Range(1,0,_))));
        assert!(matches!(press(&mut ed,608.,25.,ResizeHorizontal),Some(LineDrag::B(_))));
        assert!(matches!(press(&mut ed,124.,116.,ResizeHorizontal),Some(LineDrag::Sub(0,1,_))));
        assert!(matches!(press(&mut ed,138.,116.,ResizeHorizontal),Some(LineDrag::Sub(0,2,_))));
        let middle = pos2(131.,116.);
        frame(&mut ed,vec![egui::Event::PointerMoved(middle),button(middle,true)]);
        assert!(matches!(ed.line_drag,Some(LineDrag::Sub(0,0,_))));
        let plus = egui::Event::Key { key:egui::Key::Plus, physical_key:None, pressed:true,
            repeat:false, modifiers:egui::Modifiers::COMMAND };
        frame(&mut ed,vec![plus, egui::Event::PointerMoved(pos2(141.,116.))]);
        frame(&mut ed,vec![button(pos2(141.,116.),false)]);
        assert_eq!(ed.timeline_zoom, 1.0);
        assert_eq!((ed.e.subs[0].t0,ed.e.subs[0].t1),(130.,130.5));
    }
}

#[cfg(test)]
mod censor_ui_tests {
    use super::*;

    pub(super) fn editor() -> EditorUi {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store, crossbeam_channel::unbounded().0), ctx);
        ed.e.dur = 3605.;
        ed.e.b = ed.e.dur;
        ed.e.has_audio = true;
        ed
    }

    #[test]
    fn disabled_or_uncertain_camera_search_keeps_one_view_without_stale_messages() {
        let mut ed = editor();
        let path = "test-no-camera";
        for mode in ["fill", "fit"] {
            {
                let mut store = ed.store.lock().unwrap();
                store.cfg.neural_enabled = false;
                store.cfg.vertical_mode = mode.into();
            }
            ed.e = Edit::from_probe(path, (24., (960,540), vec![])).0;
            ed.prepare_auto_cam(path);
            assert!(ed.cam_job.is_none());
            assert_eq!(ed.e.mode, mode);
            ed.hist_stamp = stamp(&ed.e);
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(CamAnswer::Single(crate::camfind::Layout::Unknown)).unwrap();
            ed.cam_job = Some(CamJob { progress:None, path:path.into(), result:rx, requested:None, active:Arc::new(AtomicBool::new(true)), file:None });
            ed.poll_cam();
            assert!(ed.cam_job.is_none() && ed.layout_status.is_none());
            assert_eq!(ed.e.mode, mode);
            EditorUi::set_cam_layout(&mut ed.e, &crate::camfind::Layout::NoCam, false);
            assert_eq!(ed.e.mode, mode);
            assert!(ed.undo.is_empty());
        }
        ed.e.mode = "split".into();
        ed.e.rects[0].weight = 32.;
        let before = stamp(&ed.e);
        ed.e.apply_layout(&crate::camfind::Layout::Unknown);
        assert_eq!(stamp(&ed.e), before);
        ed.report_layout("Камера");
        assert!(!ed.stale_layout_status("Камера"));
        ed.e.mode = "wide".into();
        assert!(ed.stale_layout_status("Камера"));
        assert!(!ed.stale_layout_status("Экспорт"));
    }

    #[test]
    #[ignore="requires isolated FC_PROFILE_DIR"]
    fn cleanup_requires_persisted_draft() {
        let profile=std::env::var_os("FC_PROFILE_DIR").expect("isolated profile");
        assert_eq!(store::app_dir(),PathBuf::from(profile));
        let mut ed=editor();
        let id=format!("qa-{:016x}",rand::random::<u64>());
        let path=draft_path(&id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(ed.keep_during_cleanup(&id));
        ed.clip=Some(Clip{id:id.clone(),..Default::default()});
        ed.desc="unsaved".into();
        assert!(!ed.prepare_close());
        assert_eq!(ed.drafts[&id].desc,"unsaved");
        assert!(ed.exit_problem.is_some());
        std::fs::remove_dir(&path).unwrap();
        assert!(ed.prepare_close());
        assert_eq!(store::read_json::<Draft>(&path).unwrap().desc,"unsaved");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn autosave_backoff_respects_new_edits_and_explicit_save() {
        let t=std::time::Instant::now();
        let mut backoff=None;
        for seconds in [3,10,30,30] {
            let b=DraftBackoff::failed(backoff.as_ref(),t);
            assert_eq!(b.next.duration_since(t).as_secs(),seconds);
            backoff=Some(b);
        }
    }
    #[test]
    #[ignore="requires isolated FC_PROFILE_DIR"]
    fn latest_draft_replaces_an_older_retry_once_and_forced_save_skips_delay() {
        assert_eq!(store::app_dir(),PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap()));
        let mut ed=editor();
        let id=format!("qa-{:016x}",rand::random::<u64>());
        let path=draft_path(&id);
        std::fs::create_dir_all(&path).unwrap();
        ed.clip=Some(Clip{id:id.clone(),..Default::default()});
        ed.desc="first".into();
        ed.remember_draft(true);
        assert_eq!(ed.draft_backoff[&id].failures,1);
        std::fs::remove_dir(&path).unwrap();
        ed.desc="latest".into();
        ed.remember_draft(false);
        assert_eq!(ed.drafts[&id].desc,"latest");
        assert!(!path.exists());
        ed.remember_draft(true);
        assert!(ed.draft_retry.is_empty() && ed.draft_backoff.is_empty());
        assert_eq!(store::read_json::<Draft>(&path).unwrap().desc,"latest");
    }

    #[test]
    #[ignore="requires isolated FC_PROFILE_DIR"]
    fn unsaved_shelf_prevents_native_close_and_exports_an_independent_copy() {
        let home=PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated test profile"));
        assert!(std::env::var_os("FC_TEST").is_some() && home==store::app_dir());
        let target=home.join("cinema.json");
        let mut ed=editor();
        let dir=crate::export_queue::testkit::temporary();
        std::fs::create_dir(&target).unwrap();
        ed.shelf.update(crate::cinema::Title{id:"test".into(), name:"Серия 3".into(), ..Default::default()});
        assert!(ed.shelf.pending_save() && !ed.prepare_close() && ed.unsafe_to_cleanup());
        assert!(ed.allow_draft_exit(None).is_err());
        ed.allow_draft_exit(Some(&dir.0)).unwrap();
        let folder=std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
        let backup=store::read_json::<Vec<crate::cinema::Title>>(&folder.join("library/cinema.json")).unwrap();
        assert_eq!(backup[0].name,"Серия 3");
        ed.shelf.titles[0].name="Серия 4".into();
        assert!(!draft_close_frame(&mut ed,true),"a changed library cannot inherit permission");
        ed.allow_draft_exit(Some(&dir.0)).unwrap();
        assert!(draft_close_frame(&mut ed,true));
        assert!(target.is_dir());
        ed.seal_exit();
        std::fs::remove_dir(&target).unwrap();
        ed.leave();
        assert!(!target.exists(),"on_exit must not touch the retained path after backup");
        assert!(ed.prepare_close());
        assert_eq!(store::read_json::<Vec<crate::cinema::Title>>(&target).unwrap()[0].name,"Серия 4");
    }

    fn draft_close_frame(ed:&mut EditorUi,prepare:bool)->bool {
        let ctx=ed.ctx.clone();
        let mut input=egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
        let mut answer=None;
        let mut output=ctx.run_ui(input,|_|{
            answer.get_or_insert_with(||if prepare {ed.prepare_close()} else {ed.take_draft_exit()});
        });
        output.textures_delta.clear();
        answer.unwrap()
    }

    #[test]
    fn draft_exit_does_not_make_an_empty_copy_for_failed_removal() {
        let dir=crate::export_queue::testkit::temporary();
        let mut ed=editor();
        ed.draft_retry.insert("old".into());
        ed.drafts.remove("old");
        ed.exit_problem=Some("Занят файл".into());
        assert!(ed.allow_draft_exit(Some(&dir.0)).is_err());
        assert!(std::fs::read_dir(&dir.0).unwrap().next().is_none());
        assert!(ed.draft_exit_once.is_none());
        assert!(ed.exit_problem.is_some());
        ed.allow_draft_exit(None).unwrap();
        assert!(!ed.take_draft_exit(),"other operations must not inherit permission");
        ed.allow_draft_exit(None).unwrap();
        assert!(draft_close_frame(&mut ed,false));
        assert!(!draft_close_frame(&mut ed,false),"permission is single-use");
    }

    #[test]
    fn draft_exit_needs_real_copies_and_the_same_state() {
        let dir=crate::export_queue::testkit::temporary();
        let mut ed=editor();
        ed.draft_retry.extend(["old".to_owned(),"changed".to_owned()]);
        ed.drafts.remove("old");
        ed.drafts.insert("changed".into(),Draft{recording:None,source:None,
            edit:ed.e.clone(),desc:"сохранить".into(),baseline:String::new(),position:0.,sub_per:2});
        assert!(ed.allow_draft_exit(None).is_err(),"cannot discard live edits");
        assert!(ed.allow_draft_exit(Some(&dir.0.join("missing"))).is_err());
        assert!(ed.draft_exit_once.is_none());
        ed.allow_draft_exit(Some(&dir.0)).unwrap();
        let folder=std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(),1);
        assert_eq!(store::read_json::<Draft>(&folder.join("changed.json")).unwrap().desc,"сохранить");
        ed.drafts.get_mut("changed").unwrap().desc.push('!');
        assert!(!draft_close_frame(&mut ed,false));
        ed.allow_draft_exit(Some(&dir.0)).unwrap();
        ed.draft_retry.insert("another".into());
        assert!(!draft_close_frame(&mut ed,false));
        ed.clip=Some(Clip{id:"changed".into(),..Default::default()});
        ed.desc=ed.drafts["changed"].desc.clone();
        ed.draft_last=draft_stamp(&ed.e,&ed.desc);
        ed.allow_draft_exit(Some(&dir.0)).unwrap();
        ed.desc.push('!');
        assert!(!draft_close_frame(&mut ed,false),"the editor changed after copying");
        assert!(ed.allow_draft_exit(Some(&dir.0)).is_err(),"do not copy a stale snapshot");
        ed.desc.pop();
        ed.allow_draft_exit(Some(&dir.0)).unwrap();
        assert!(draft_close_frame(&mut ed,false));
    }

    #[test]
    #[ignore="requires isolated FC_PROFILE_DIR"]
    fn draft_exit_keeps_the_blocked_file_and_checks_later_requests() {
        let profile=std::env::var_os("FC_PROFILE_DIR").expect("isolated profile");
        assert_eq!(store::app_dir(),PathBuf::from(profile));
        let mut ed=editor();
        let id=format!("blocked-{:016x}",rand::random::<u64>());
        let path=draft_path(&id);
        std::fs::create_dir_all(&path).unwrap();
        ed.draft_retry.insert(id.clone());
        assert!(!ed.prepare_close());
        assert!(ed.exit_problem.is_some());
        ed.allow_draft_exit(None).unwrap();
        assert!(draft_close_frame(&mut ed,true));
        assert!(path.is_dir() && ed.draft_retry.contains(&id));
        assert!(!draft_close_frame(&mut ed,true));
        std::fs::remove_dir(path).unwrap();
    }

    fn signal(t: f64, volume: f32, sound: Sound) -> edit::Range {
        edit::Range { t0: t, t1: t + 0.25, cut: false, beep: volume, sound }
    }

    #[test]
    fn new_phrase_is_already_visible_at_an_unrounded_playhead() {
        let mut ed = editor();
        ed.e.a=3.;
        ed.e.b=26.;
        for at in [14.5167, 18.002, 21.335] {
            ed.player.pos=at;
            ed.add_sub_phrase();
            let cue=ed.e.sub_at(at).expect("a new phrase must be visible on its first frame");
            assert_eq!(cue.t0,at);
            assert_eq!(cue.t1,at+1.5);
            assert!(ed.e.sub_at(at-0.00001).is_none());
            ed.add_sub_phrase();
        }
        assert_eq!(ed.e.subs.len(),3);
    }

    #[test]
    fn marker_only_edits_change_draft_and_support_undo_and_redo() {
        let mut ed = editor();
        ed.commit_step();
        let initial = draft_stamp(&ed.e, &ed.desc);
        let before = ed.undo.len();
        ed.toggle_marker();
        ed.commit_step();
        let marked = draft_stamp(&ed.e, &ed.desc);
        assert_ne!(initial, marked);
        assert_eq!(ed.e.markers.len(), 1);
        assert_eq!(ed.undo.len(), before + 1);
        ed.undo_step();
        assert_eq!(draft_stamp(&ed.e, &ed.desc), initial);
        assert!(ed.e.markers.is_empty());
        ed.redo_step();
        assert_eq!(draft_stamp(&ed.e, &ed.desc), marked);
        ed.toggle_marker();
        ed.commit_step();
        assert!(ed.e.markers.is_empty());
        ed.undo_step();
        assert_eq!(ed.e.markers.len(), 1);
        let saved = serde_json::to_string(&ed.e).unwrap();
        let restored: Edit = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.markers, ed.e.markers);
    }

    #[test]
    fn preview_drag_and_reset_are_individually_undoable() {
        for mode in ["fill","fit","wide","frame","split"] {
            let mut ed=editor();
            ed.e.mode=mode.into();
            ed.e.default_rects();
            ed.commit_step();
            let n=ed.undo.len();
            let placed=Some([0.3,0.65,1.4]);
            ed.e.set_placement(0,Some([0.4,0.6,1.2]));
            ed.e.set_placement(0,placed);
            ed.commit_step();
            assert_eq!(ed.undo.len(),n+1,"{mode}");
            ed.undo_step();
            assert_eq!(ed.e.placement(0),None,"{mode}");
            ed.redo_step();
            assert_eq!(ed.e.placement(0),placed,"{mode}");
            ed.e.set_placement(0,None);
            ed.undo_step();
            assert_eq!(ed.e.placement(0),placed,"{mode}");
            ed.redo_step();
            assert_eq!(ed.e.placement(0),None,"{mode}");
        }
    }

    #[test]
    fn apply_to_all_preserves_levels_cuts_silence_and_undo() {
        let mut ed = editor();
        ed.e.ranges = vec![
            signal(3., 0.337, Sound::Double), signal(14., 0.82, Sound::Robot),
            signal(17., 0., Sound::Classic), edit::Range { cut: true, ..signal(39., 0., Sound::Low) },
        ];
        let before = ed.e.ranges.clone();
        ed.commit_step();
        ed.apply_beep_sound_to_all(Sound::Low);
        ed.commit_step();
        let mut expected = before.clone();
        expected[0].sound = Sound::Low;
        expected[1].sound = Sound::Low;
        assert_eq!(ed.e.ranges, expected);
        ed.undo_step();
        assert_eq!(ed.e.ranges, before);
        ed.redo_step();
        assert_eq!(ed.e.ranges, expected);
        let saved: Edit = serde_json::from_slice(&serde_json::to_vec(&ed.e).unwrap()).unwrap();
        assert_eq!(saved.ranges, expected);
    }

    #[test]
    fn recheck_updates_signal_times_without_changing_captions() {
        let mut ed = editor();
        assert_eq!(subs::MODELS[ed.sub_quality].0, "Точнее");
        ed.e.a = 10.;
        ed.e.b = 18.;
        let word = |at| subs::Word { alignment: None, t0: at, t1: at + 0.25, text: "shit".into() };
        let file=std::env::temp_dir().join(format!("fc-censor-source-{:x}",rand::random::<u64>()));
        std::fs::write(&file,b"synthetic source").unwrap();
        ed.e.path=file.to_string_lossy().into_owned();
        ed.e.words = vec![word(11.)];
        ed.e.speech_origin=SpeechOrigin::capture(&ed.e);
        ed.e.subs = vec![Phrase { t0: 11., t1: 12.8, text: "Моя фраза".into() }];
        let original = ed.e.subs.clone();
        assert_eq!(ed.censor_count(), 1);
        let cache = ed.censor_matches.as_ref().unwrap();
        assert!(!cache.current(&ed.e, cache.revision.wrapping_add(1)));
        let job = ed.sub_stop.clone();
        ed.sub_request=Some(SpeechRequest { origin: SpeechOrigin::capture(&ed.e).unwrap(), captions: None });
        ed.event(Event::Subs(Ok(vec![word(14.)]), job.clone(), true));
        assert_eq!(ed.e.subs, original);
        assert_eq!(ed.e.words, [word(11.)]);
        ed.e.b = 12.;
        assert_eq!(ed.censor_count(), 0);
        ed.e.b = 18.;
        assert_eq!(ed.censor_count(), 1);
        ed.beep_sound = Sound::Robot;
        ed.apply_suggested_beeps();
        assert_eq!(ed.e.ranges[0].sound, Sound::Robot);
        assert!((ed.e.ranges[0].t0 - 3.945).abs() < 1e-6);
        assert_eq!(ed.censor_count(), 0);
        ed.e.ranges[0].t0 = 5.;
        ed.e.ranges[0].t1 = 5.5;
        assert_eq!(ed.censor_count(), 1);
        ed.e.ranges.clear();
        ed.player.pos = 14.1;
        ed.add_beep();
        assert_eq!(ed.e.ranges[0].sound, Sound::Robot);
        assert!((ed.e.ranges[0].t1 - 4.325).abs() < 1e-6);
        ed.e.ranges.clear();
        ed.sub_request=Some(SpeechRequest { origin: SpeechOrigin::capture(&ed.e).unwrap(), captions: None });
        ed.event(Event::Subs(Ok(vec![]), job, true));
        assert_eq!(ed.censor_count(), 0);
        assert_eq!(ed.e.subs, original);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn recognition_does_not_cross_voice_trim_source_or_manual_edits() {
        let mut ed=editor();
        let file=std::env::temp_dir().join(format!("fc-audio-scope-{:x}",rand::random::<u64>()));
        std::fs::write(&file,b"synthetic editable audio source").unwrap();
        ed.e.path=file.to_string_lossy().into_owned();
        ed.e.a=10.; ed.e.b=18.;
        ed.e.audio_track=Some(0);
        ed.player.audio_track=Some(0);
        ed.e.words=vec![subs::Word {alignment: None, t0:11., t1:11.4,text:"shit".into()}];
        ed.e.speech_origin=SpeechOrigin::capture(&ed.e);
        ed.e.subs=vec![Phrase {t0:11.,t1:12.,text:"Ручная фраза".into()}];
        ed.e.ranges=vec![signal(6.,0.4,Sound::Double)];
        ed.voices=vec![crate::cinema::Voice::default(),crate::cinema::Voice::default()];
        assert_eq!(ed.censor_count(),1);
        let mut old_job=ed.sub_stop.clone();
        let request=|ed:&EditorUi|Some(SpeechRequest{origin:SpeechOrigin::capture(&ed.e).unwrap(),captions:Some(ed.e.subs.clone())});
        ed.sub_request=request(&ed);
        ed.sub_busy=true;
        ed.select_voice(1);
        assert!(ed.is_stale_signal(&ed.e.ranges[0]));
        assert!(old_job.load(Ordering::Relaxed));
        assert_eq!(ed.censor_count(),0);
        assert!(ed.speech_note().is_some());
        assert_eq!(ed.e.ranges.len(),1);
        ed.event(Event::Subs(Ok(vec![subs::Word{alignment: None, t0:11.,t1:11.5,text:"Старый результат".into()}]),old_job,true));
        assert_eq!(ed.e.subs[0].text,"Ручная фраза");
        old_job=ed.sub_stop.clone();
        ed.sub_request=request(&ed);
        ed.sub_busy=true;
        let signal_source_time = ed.e.a + ed.e.ranges[0].t0;
        ed.move_start(9.);
        assert_eq!(ed.e.a + ed.e.ranges[0].t0, signal_source_time);
        ed.event(Event::Subs(Ok(vec![]),old_job.clone(),false));
        assert_eq!(ed.e.words.len(),1);
        assert!(ed.verified_words().is_empty());
        ed.sub_request=request(&ed);
        ed.sub_busy=true;
        ed.e.subs[0].text="Новая ручная фраза".into();
        ed.event(Event::Subs(Ok(vec![subs::Word {alignment: None, t0:12.,t1:13.,text:"Подмена".into()}]),old_job.clone(),false));
        assert_eq!(ed.e.subs[0].text,"Новая ручная фраза");
        ed.e.speech_origin=SpeechOrigin::capture(&ed.e);
        assert!(ed.is_stale_signal(&ed.e.ranges[0]));
        assert!(ed.speech_note().is_some());
        ed.sub_request=request(&ed);
        ed.sub_busy=true;
        std::fs::write(&file,b"different synthetic revision").unwrap();
        ed.event(Event::Subs(Ok(vec![]),old_job,false));
        assert!(ed.verified_words().is_empty());
        assert_eq!(ed.e.ranges.len(),1);
        let serialized=serde_json::to_vec(&ed.e).unwrap();
        let reopened:Edit=serde_json::from_slice(&serialized).unwrap();
        assert!(reopened.speech_origin.is_some_and(|origin|!origin.covers(&ed.e)));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn long_signal_fields_fit_narrow_sidebar_and_preserve_volume() {
        let mut ed = editor();
        let p = w::palette("dark");
        ed.e.ranges = vec![signal(3601.03, 0.337, Sound::Classic), signal(1.0, 0.2, Sound::Low)];
        ed.select_beep(0);
        let original = ed.e.ranges.clone();
        for width in [286., 306., 326., 418.] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 600.))), ..Default::default() };
            ed.ctx.clone().run_ui(input, |ui| {
                ui.set_width(width);
                ed.tool_time(ui, &p);
                assert!(ui.min_rect().width() <= width + 1., "width {width}, {:?}", ui.min_rect());
            }).textures_delta.clear();
            assert_eq!(ed.e.ranges, original);
        }
    }
}

#[cfg(test)]
mod responsive_editor_tests {
    use super::*;
    use egui::{Event as Input, Modifiers, PointerButton, RawInput, epaint::{ClippedShape, Shape}};

    fn test_editor() -> EditorUi {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store, crossbeam_channel::unbounded().0), ctx);
        ed.e.dur = 10.;
        ed.e.b = 10.;
        ed.e.path = "responsive-editor-fixture.mp4".into();
        ed.e.size = (1920,1080);
        ed.clip = Some(Clip {id:"responsive-editor-fixture".into(), title:"Тестовый клип".into(), ..Default::default()});
        ed.draft_baseline = draft_stamp(&ed.e,&ed.desc);
        ed
    }

    fn frame(ed:&mut EditorUi,width:f32,events:Vec<Input>)->egui::FullOutput{
        let ctx=ed.ctx.clone();
        let p=w::palette("dark");
        let input=RawInput {
            screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(width,620.))),
            events,
            ..Default::default()
        };
        let mut out=ctx.run_ui(input,|ui| ed.show(ui,&p,false));
        // Headless input test: render commands are inspected, no GPU painter owns the textures.
        out.textures_delta.clear();
        out
    }

    fn locate(shapes:&[ClippedShape],candidate:&str)->Option<Pos2>{
        fn find(shape:&Shape,clip:Rect,candidate:&str)->Option<Pos2>{
            match shape {
                Shape::Text(t) if t.galley.job.text.contains(candidate) => {
                    let center=t.pos+t.galley.rect.center().to_vec2();
                    clip.contains(center).then_some(center)
                }
                Shape::Vec(group)=>group.iter().find_map(|s|find(s,clip,candidate)),
                _=>None,
            }
        }
        shapes.iter().find_map(|s|find(&s.shape,s.clip_rect,candidate))
    }

    fn click(ed:&mut EditorUi,width:f32,at:Pos2)->egui::FullOutput{
        let button=|pressed|Input::PointerButton{pos:at,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE};
        frame(ed,width,vec![Input::PointerMoved(at),button(true)]);
        frame(ed,width,vec![Input::PointerMoved(at),button(false)])
    }

    #[test]
    fn inline_board_has_one_view_local_history_and_safe_escape() {
        let mut ed=test_editor();
        ed.e.path.clear(); // Never address an actual decoder or a real file.
        ed.active_source=Some(serde_json::from_value(serde_json::json!({"sha256":vec![0u8;32],"bytes":20})).unwrap());
        ed.player.pos=4.;
        ed.start_board();
        let original=ed.undo.len();
        let key=|key,modifiers|vec![Input::Key{key,physical_key:None,pressed:true,repeat:false,modifiers},
                                    Input::Key{key,physical_key:None,pressed:false,repeat:false,modifiers}];
        for width in [320.,460.,680.,780.,980.,1240.] {
            let view=frame(&mut ed,width,vec![]);
            for name in ["Выйти","Применить","Ещё","0:04.0 / 0:10.0"] {
                assert!(locate(&view.shapes,name).is_some(),"missing {name} at {width}");
            }
            for name in ["Экспорт","Что получится","Результат"] {
                assert!(locate(&view.shapes,name).is_none(),"stale {name} at {width}");
            }
            assert!(ed.ctx.memory(|m|m.top_modal_layer()).is_none());
        }
        frame(&mut ed,680.,key(egui::Key::S,Modifiers::NONE));
        assert!(ed.background_jobs_active());
        assert!(ed.export_request().is_none());
        frame(&mut ed,680.,key(egui::Key::Z,Modifiers::CTRL));
        assert!(!ed.background_jobs_active());
        frame(&mut ed,680.,key(egui::Key::Y,Modifiers::CTRL));
        assert!(ed.background_jobs_active());
        assert!(!ed.can_leave_board());
        let question=frame(&mut ed,680.,vec![]);
        assert!(locate(&question.shapes,"Продолжить монтаж").is_some());
        frame(&mut ed,680.,key(egui::Key::Escape,Modifiers::NONE));
        assert!(ed.on_board());
        let active=frame(&mut ed,680.,vec![]);
        assert!(locate(&active.shapes,"Продолжить монтаж").is_none());
        let at=locate(&active.shapes,"Выйти").unwrap();
        click(&mut ed,680.,at);
        let question=frame(&mut ed,680.,vec![]);
        let close=locate(&question.shapes,"Закрыть без сохранения").unwrap();
        click(&mut ed,680.,close);
        assert!(!ed.on_board());
        assert_eq!(ed.undo.len(),original);
    }

    #[test]
    fn editor_transport_always_has_clock_but_only_changed_output_has_summary() {
        let mut ed=test_editor();
        for width in [460.,680.,960.,1240.] {
            let view=frame(&mut ed,width,vec![]);
            assert!(locate(&view.shapes,"0:00.0 / 0:10.0").is_some(),"no timer at {width}");
            assert!(locate(&view.shapes,"Сейчас ").is_none());
            assert!(locate(&view.shapes,"Итог ").is_none());
        }
        ed.e.speed=2.;
        let view=frame(&mut ed,1240.,vec![]);
        assert!(locate(&view.shapes,"Итог ").is_some());
    }

    #[test]
    fn narrow_editor_tabs_keep_clip_and_controls_accessible(){
        let mut ed=test_editor();
        let width=680.;
        let first=frame(&mut ed,width,vec![]);
        assert!(locate(&first.shapes,"Экспорт MP4").is_some());
        assert_eq!(ed.narrow_page,0);
        assert!(locate(&first.shapes,"Смотреть").is_some());
        let at=locate(&first.shapes,"Инструменты").expect("visible tools tab");
        let tools=click(&mut ed,width,at);
        assert_eq!(ed.narrow_page,1);
        assert!(locate(&tools.shapes,"Рамки").is_some());
        let at=locate(&tools.shapes,"Итоговый кадр").expect("visible contextual result");
        let other=click(&mut ed,width,at);
        assert_eq!(ed.narrow_tool_view,Some((0,1)));
        assert_eq!(ed.narrow_page,1);
        let at=locate(&other.shapes,"Результат").expect("visible result tab");
        let result=click(&mut ed,width,at);
        assert_eq!(ed.narrow_page,2);
        assert!(locate(&result.shapes,"Что получится").is_some());
        assert!(locate(&result.shapes,"Экспорт MP4").is_some());
        let wide=frame(&mut ed,1240.,vec![]);
        assert!(locate(&wide.shapes,"Что получится").is_some());
        assert!(locate(&wide.shapes,"Развернуть дорожки").is_none());
        let view=locate(&wide.shapes,"Вид").expect("visible view menu");
        click(&mut ed,1240.,view);
        let menu=frame(&mut ed,1240.,vec![]);
        assert!(locate(&menu.shapes,"Развернуть дорожки").is_some());
        click(&mut ed,1240.,view);
        let narrow_again=frame(&mut ed,width,vec![]);
        assert!(locate(&narrow_again.shapes,"Монтаж").is_some());
        assert_eq!(ed.narrow_page,2);
        assert_eq!(ed.e.path,"responsive-editor-fixture.mp4");
        assert_eq!(ed.e.b,10.);
    }

    #[test]
    fn escape_dismisses_one_layer_at_a_time_in_the_full_editor() {
        let mut ed = test_editor();
        let width=1360.;
        let key = |pressed| vec![Input::Key { key:egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }];
        ed.toggle_cinema();
        frame(&mut ed,width,vec![]);
        assert!(ed.full_window());
        let id=egui::Id::unique("focused-note");
        let ctx=ed.ctx.clone();
        let mut text_frame=ctx.run_ui(RawInput::default(),|ui|{
            ui.add(egui::TextEdit::singleline(&mut String::new()).id(id)).request_focus();
        });
        text_frame.textures_delta.clear();
        assert!(ctx.text_edit_focused());
        ed.screen.text_focus=Some(id);
        frame(&mut ed,width,key(true));
        assert!(!ctx.text_edit_focused());
        assert!(ed.full_window(),"dismissing text must not also exit editing");
        frame(&mut ed,width,key(false));
        ed.preview_mode(Some(1));
        frame(&mut ed,width,key(true));
        assert!(ed.large_preview.is_none());
        assert!(ed.full_window(),"Esc in the enlarged monitor returns to both panels");
        frame(&mut ed,width,key(false));
        frame(&mut ed,width,key(true));
        assert!(!ed.full_window());
    }

    #[test]
    fn compact_toolbar_keeps_primary_actions_and_keyboard_focus() {
        let mut ed = test_editor();
        ed.e.has_audio = true;
        let width = 680.;
        let key = |key| vec![Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        let base = frame(&mut ed,width,vec![]);
        for label in ["Смотреть", "Вырезать кусок", "Звук", "Ещё"] {
            assert!(locate(&base.shapes,label).is_some(), "missing visible {label}");
        }
        for label in ["Убрать звук", "Громкость клипа", "Найти паузы", "1.5×"] {
            assert!(locate(&base.shapes,label).is_none(), "{label} leaked out of groups");
        }

        let ctx = ed.ctx.clone();
        let audio_key = ed.timeline_tools.keys[1].unwrap();
        ctx.memory_mut(|m| m.request_focus(audio_key));
        frame(&mut ed,width,key(egui::Key::Space));
        assert!(ed.timeline_tools.open == Some(TimelineGroup::Audio), "Space must open the focused group, not playback");
        let audio_ui = frame(&mut ed,width,vec![]);
        let close_focus = ctx.memory(|m| m.focused());
        assert!(close_focus.is_some() && close_focus != Some(audio_key));
        assert!(locate(&audio_ui.shapes,"Громкость клипа").is_some());
        assert!(locate(&audio_ui.shapes,"Найти паузы").is_none());
        frame(&mut ed,width,key(egui::Key::Tab));
        assert_ne!(ctx.memory(|m| m.focused()),close_focus, "Tab must enter Audio controls");
        let more = ed.timeline_tools.keys[2].unwrap();
        frame(&mut ed,width,key(egui::Key::Escape));
        frame(&mut ed,width,vec![]);
        assert!(ed.timeline_tools.open.is_none());
        assert_eq!(ctx.memory(|m| m.focused()), Some(audio_key), "Escape returns to the opener");
        ctx.memory_mut(|m| m.request_focus(more));
        frame(&mut ed,width,key(egui::Key::Enter));
        let more_ui=frame(&mut ed,width,vec![]);
        assert!(ed.timeline_tools.open == Some(TimelineGroup::More));
        assert!(locate(&more_ui.shapes,"Найти паузы").is_some());
        let target=locate(&more_ui.shapes,"1.5×").expect("speed choice is visible in More");
        click(&mut ed,width,target);
        assert_eq!(ed.e.speed,1.5);
        frame(&mut ed,width,key(egui::Key::Escape));
        let idle=frame(&mut ed,width,vec![]);
        let at=locate(&idle.shapes,"Звук").unwrap();
        click(&mut ed,width,at);
        let audio=frame(&mut ed,width,vec![]);
        let at=locate(&audio.shapes,"Убрать звук").unwrap();
        click(&mut ed,width,at);
        assert_eq!(ed.e.ranges.len(),1);
        assert!(!ed.e.ranges[0].cut);
        assert!(ed.timeline_tools.open.is_none());
    }

    #[test]
    fn closed_toolbar_processes_pause_search_and_only_review_can_add_ranges() {
        let mut ed = test_editor();
        ed.e.has_audio = true;
        let (tx,rx)=std::sync::mpsc::channel();
        ed.pause_scan=Some((ed.silence_key(),rx,Arc::new(AtomicBool::new(false))));
        tx.send(Ok(vec![(2.0,3.0)])).unwrap();
        let width=680.;
        let idle=frame(&mut ed,width,vec![]);
        assert!(ed.timeline_tools.open.is_none());
        assert!(ed.pause_scan.is_none() && ed.pause_review.is_some());
        assert!(ed.e.ranges.is_empty());
        click(&mut ed,width,locate(&idle.shapes,"Ещё").unwrap());
        let review=frame(&mut ed,width,vec![]);
        click(&mut ed,width,locate(&review.shapes,"Добавить вырезки: 1").unwrap());
        assert_eq!(ed.e.ranges.len(),1);
        assert!(ed.e.ranges[0].cut);
    }

    #[test]
    fn compact_actions_and_ruler_remain_visible_with_a_tall_track_stack() {
        let mut ed = test_editor();
        ed.timeline_zoom = 2.0;
        ed.e.banners = vec![ed.bn_next.clone(); 16];
        let viewport = Rect::from_min_size(Pos2::ZERO,vec2(735.0,480.0));
        let ctx = ed.ctx.clone();
        let p = w::palette("dark");
        let mut out = ctx.run_ui(RawInput { screen_rect: Some(viewport), ..Default::default() }, |ui| ed.show(ui,&p,false));
        out.textures_delta.clear();
        for label in ["Смотреть", "Вырезать кусок", "Звук", "Ещё", "0:"] {
            assert!(locate(&out.shapes,label).is_some_and(|at| viewport.contains(at)), "{label} needs to stay visible");
        }
        assert!(ed.timeline_tools.keys[..3].iter().all(Option::is_some));
    }

    #[test]
    fn medium_editor_keeps_timeline_and_inspector_side_by_side(){
        let mut ed=test_editor();
        let width=820.;
        let first=frame(&mut ed,width,vec![]);
        let source=locate(&first.shapes,"Исходник").expect("preview toggle");
        let inspector=locate(&first.shapes,"Инструменты").expect("inspector toggle");
        assert!(inspector.x > source.x + 300.);
        assert!(locate(&first.shapes,"Экспорт MP4").is_some());
        // The middle arrangement discloses clip settings while the timeline stays put.
        let at=locate(&first.shapes,"Клип").expect("clip settings toggle");
        let output=click(&mut ed,width,at);
        assert_eq!(ed.tracks_sidebar_tab,1);
        assert_eq!(ed.tracks_preview,1);
        assert!(locate(&output.shapes,"Исходник").is_some());
        assert!(locate(&output.shapes,"Название и хештеги").is_some());
        ed.export_id=ed.clip.as_ref().unwrap().id.clone();
        let _=ed.finish_export(Err("Не хватает места.".into()));
        for w in [1240.,820.,680.] {
            let failure=frame(&mut ed,w,vec![]);
            assert!(locate(&failure.shapes,"Экспорт не завершён").is_some());
            assert!(locate(&failure.shapes,"Скопировать диагностику").is_some());
        }
    }

    #[test]
    fn header_reveals_current_export_in_wide_and_narrow_views() {
        let mut ed = test_editor();
        let temp = crate::live::SessionDir::new("editor-reveal").unwrap();
        let file = temp.0.join("Готовый клип.mkv");
        std::fs::write(&file,b"fixture").unwrap();
        let path = file.to_string_lossy().to_string();
        ed.clip.as_mut().unwrap().files = vec!["source.mp4".into()];
        assert!(ed.exported_file().is_none());
        ed.export_id=ed.clip.as_ref().unwrap().id.clone();
        let result=RenderedClip {
            clip: Clip { files:vec![path.clone()], source:"Редактор".into(), ..Default::default() },
            has_recovery_record:false, description_warning:None,
        };
        ed.finish_export_with(Ok(result), |_,c|Ok(c));
        assert_eq!(ed.exported_file(),Some(path.as_str()));
        for width in [680., 940., 1366.] {
            let view=frame(&mut ed,width,vec![]);
            assert!(locate(&view.shapes,"В папке").is_some());
            assert!(locate(&view.shapes,"Экспорт MP4").is_some());
        }
        ed.finish_export_with(Err("Ошибка".into()),|_,c|Ok(c));
        assert!(ed.exported_file().is_none());
    }

    #[test]
    fn rendered_file_without_catalog_commit_is_warning_not_ready() {
        let temp = crate::live::SessionDir::new("editor-catalog-warning").unwrap();
        let file = temp.0.join("rendered.mp4");
        std::fs::write(&file,b"local synthetic artifact").unwrap();
        let mut ed = test_editor();
        let id = ed.clip.as_ref().unwrap().id.clone();
        ed.export_id = id.clone();
        ed.saved_ok = true; // pre-existing green state must not survive the failure
        let artifact = |has_recovery_record| RenderedClip {
            clip: Clip { files:vec![file.to_string_lossy().into_owned()], ..Default::default() },
            has_recovery_record, description_warning:None,
        };
        let reject = |_: &Shared, _: Clip| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        let pending = ed.finish_export_with(Ok(artifact(true)), reject);
        assert!(matches!(pending, Notice::Warning(ref msg) if msg.contains("Запись восстановления есть")));
        assert!(!ed.just_exported() && !ed.saved_ids.contains(&id));
        let problem = ed.export_error.as_ref().unwrap();
        assert_eq!(problem.title(), "Видео создано, но не в библиотеке");
        assert_eq!(problem.pending_output.as_deref(), file.to_str());
        assert_eq!(ed.exported_file(),file.to_str());
        let view = frame(&mut ed, 820., vec![]);
        assert!(locate(&view.shapes,"Видео создано, но не в библиотеке").is_some());
        assert!(locate(&view.shapes,"Клип сохранён").is_none());
        let unknown = ed.finish_export_with(Ok(artifact(false)), reject);
        assert!(matches!(unknown, Notice::Warning(ref msg) if msg.contains("Автоматическое восстановление не подтверждено")));
        assert!(file.is_file());
    }

    #[test]
    fn header_can_cancel_export_with_sidebar_closed_and_stays_visible_in_large_preview(){
        let mut ed=test_editor();
        ed.tracks_expanded=true;
        ed.tracks_sidebar=false;
        let width=1240.;
        let job=Arc::new(crate::export_progress::Progress::default());
        ed.export_id=ed.clip.as_ref().unwrap().id.clone();
        ed.exporting=Some(job.clone());
        let layout=frame(&mut ed,width,vec![]);
        let at=locate(&layout.shapes,"Остановить экспорт").expect("global stop");
        assert!(!job.cancelled());
        let stopping=click(&mut ed,width,at);
        assert!(job.cancelled());
        assert!(locate(&stopping.shapes,"Останавливаю").is_some());
        ed.exporting=None;
        ed.preview_mode(Some(1));
        for w in [1240.,680.] {
            let view=frame(&mut ed,w,vec![]);
            assert!(locate(&view.shapes,"К дорожкам").is_some());
            assert!(locate(&view.shapes,"Экспорт MP4").is_some());
        }
    }
}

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
        Self {
            keys:Default::default(),
            ruler_focus:None, screen:Default::default(), drop_areas:Default::default(),
            cam_each_frame: false,
            cam_job: None,
            motion_job: None,
            trim_job: None,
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
            grab: None,
            line_drag: None,
            magnet: Default::default(),
            track_drag: None,
            out_drag: None,
            div_drag: None,
            scene_drag: None,
            div_off: 0.0,
            desc: String::new(),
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
            sub_quality: 1,
            sub_lang: 0,
            sub_per: 2,
            sub_sel: None,
            sub_list_h: 240.0,
            last_seek: std::time::Instant::now(),
            scroll_tools: false,
            sub_note: (String::new(), false),
            sub_busy: false,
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
        self.sub_note=("Озвучка изменена. Для проверки речи на этой дорожке запусти распознавание.".into(),false);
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

    /// Sources and assets used by other drafts must survive a library removal.
    pub(crate) fn retained_media_paths(&self, excluding: &std::collections::HashSet<String>) -> Vec<String> {
        fn collect(out: &mut Vec<String>, edit: &Edit) {
            if !edit.path.is_empty() { out.push(edit.path.clone()); }
            sequence::keep_sources(edit,out);
            out.extend(edit.stock.iter().cloned());
            out.extend(edit.music.iter().map(|track| track.path.clone()));
            out.extend(edit.banners.iter().map(|banner| banner.path.clone()));
            out.extend(edit.studio.cutouts.iter().filter_map(|c|c.external().map(str::to_owned)));
            out.extend(edit.studio_assets().into_iter().map(|p|p.to_string_lossy().into_owned()));
        }
        let mut out = Vec::new();
        // An episode can reference local media long before it is opened in the editor.
        out.extend(self.shelf.titles.iter().flat_map(|t|&t.episodes)
            .map(|e|&e.source).filter(|path|!path.is_empty() && !path.contains("://")).cloned());
        for (id, draft) in &self.drafts {
            if excluding.contains(id) { continue; }
            collect(&mut out, &draft.edit);
            if let Some(recording) = &draft.recording {
                out.extend(recording.media_references().map(str::to_owned));
            }
        }
        if self.clip.as_ref().is_some_and(|clip| !excluding.contains(&clip.id)) {
            collect(&mut out, &self.e);
            for edit in self.undo.iter().chain(&self.redo).chain(std::iter::once(&self.hist_base)) {
                collect(&mut out,edit);
            }
        }
        for pr in &self.presets.list {
            out.extend(pr.stock.iter().cloned());
            out.extend(pr.template_music.iter().map(|m|m.path.clone()));
            out.extend(pr.banners.iter().map(|b|b.path.clone()));
            out.extend(pr.studio.cutouts.iter().filter_map(|c|c.external().map(str::to_owned)));
        }
        out
    }

    pub(crate) fn unsafe_to_cleanup(&self)->bool {
        self.unread_draft || self.writes.busy() || (self.shelf.pending_save() && self.shelf.error.is_some()) || !self.draft_retry.is_empty() || self.board.is_some()
    }

    /// The source length is needed for decoding, seeking and restoration.
    /// Only the visible library badge and its sort key use the edited length.
    pub(crate) fn library_duration(&self, clip: &Clip) -> f64 {
        self.drafts.get(&clip.id).map(|d| d.edit.out_dur())
            .filter(|s| s.is_finite() && *s > 0.)
            .unwrap_or(clip.duration)
    }

    pub fn recording_drafts(&self) -> impl Iterator<Item=&Clip> {
        self.drafts.values().filter_map(|d| d.recording.as_ref()).filter(|c|c.is_full_recording() || c.id.starts_with("local-project-"))
    }

    pub fn editor_path<'a>(&'a self, c: &'a Clip) -> Option<&'a str> {
        crate::history::editor_path(c, self.drafts.get(&c.id).map(|d|sequence::original(&d.edit)))
    }

    pub(crate) fn draft_source_name(&self,id:&str)->Option<String> {
        let draft=self.drafts.get(id)?;
        std::path::Path::new(sequence::original(&draft.edit)).file_name().map(|name|name.to_string_lossy().into_owned())
    }

    pub fn draft_media(&self, id: &str) -> Option<crate::history::Media> {
        self.drafts.get(id).map(|d|sequence::media(&d.edit))
    }

    pub fn clip_home(&self) -> &'static str {
        self.clip.as_ref().map(Clip::home).unwrap_or("Клипы")
    }

    /// A rendered video is playable on its own. Its linked editable project
    /// always means the most recent draft, including edits made while encoding.
    pub(crate) fn linked_project(&self, output: &Clip) -> Option<Clip> {
        let id = output.project_id()?;
        let draft = self.drafts.get(id)?;
        if let Some(recording) = &draft.recording {
            return (recording.id == id).then(|| recording.clone());
        }
        self.store.lock().unwrap().clips.iter().find(|c| c.id == id).cloned()
    }

    pub fn current_draft(&self) -> bool {
        self.clip.as_ref().is_some_and(|c| self.has_draft(&c.id))
    }

    pub(crate) fn just_exported(&self) -> bool { self.saved_ok }

    pub fn current_edited(&self) -> bool {
        self.saved_ok || self.clip.as_ref().is_some_and(Clip::edited)
    }

    fn sync_draft(&mut self, id: &str) {
        self.writes.supersede(id);
        if store::NO_SAVE.load(Ordering::Relaxed) { return; }
        let result=autosave::persist(id, self.drafts.get(id));
        self.draft_result(id, result);
    }

    fn draft_result(&mut self, id: &str, result: std::io::Result<()>) {
        if let Err(e) = result {
            let reason=store::disk_hint(&e);
            let mut retry=DraftBackoff::failed(self.draft_backoff.get(id),std::time::Instant::now());
            retry.reason=reason.clone();
            self.draft_backoff.insert(id.into(),retry);
            if self.draft_retry.insert(id.to_owned()) {
                if self.drafts.contains_key(id) {
                    self.say(format!("Черновик не записан. При выходе можно сохранить копию. {reason}"));
                } else {
                    self.say(format!("Старый черновик остался на диске. При выходе можно оставить файл без изменений. {reason}"));
                }
            }
        } else {
            self.draft_retry.remove(id);
            self.draft_backoff.remove(id);
        }
    }

    fn remember_draft(&mut self, leaving: bool) {
        self.remember_episode(leaving);
        self.draft_at = std::time::Instant::now();
        // Update the in-memory copy first. A retry in this same pass must
        // never publish the previous revision or write the current one twice.
        let mut pending = self.draft_retry.clone();
        if leaving {
            // Forced saves are ordered after all previous background writes.
            pending.extend(self.writes.pending().cloned());
        } else {
            for id in self.writes.pending() { pending.remove(id); }
        }
        if let Some(id) = self.clip.as_ref().map(|c| c.id.clone()).filter(|id| !id.is_empty()) {
            let now = draft_stamp(&self.e, &self.desc);
            if now != self.draft_last {
                self.saved_ok = false;
                self.saved_ids.remove(&id);
            }
            if now == self.draft_baseline {
                if self.drafts.remove(&id).is_some() {
                    pending.insert(id);
                }
            } else if now != self.draft_last || leaving {
                self.drafts.insert(id.clone(), Draft {
                    recording:self.clip.as_ref().filter(|c|c.is_full_recording() || c.id.starts_with("local-project-")).cloned(),
                    source:self.active_source.clone(),
                    edit: self.e.clone(), desc: self.desc.clone(), baseline: self.draft_baseline.clone(),
                    position: self.player.now_pos(), sub_per: self.sub_per,
                });
                pending.insert(id);
            }
            self.draft_last = now;
        }
        for id in pending {
            if leaving {
                self.sync_draft(&id);
            } else if !store::NO_SAVE.load(Ordering::Relaxed)
                && self.draft_backoff.get(&id).is_none_or(|retry|self.draft_at>=retry.next) {
                self.writes.schedule(id);
            }
        }
        if !leaving { self.tick_drafts(); }
    }

    pub fn forget_clips(&mut self, gone: &std::collections::HashSet<String>) -> bool {
        if self.clip.as_ref().is_some_and(|c| gone.contains(&c.id)) {
            self.previews.reset();
            self.library.reset_clip();
            self.bn_library = None;
            self.bn_prepare = false;
            self.clip = None;
            self.sub_stop.store(true, Ordering::SeqCst);
            self.cam_job = None;
            self.motion_job = None;
            self.trim_job = None;
            self.leave();
            self.e = Edit::default();
            self.active_source = None;
            self.voices.clear();
            self.censor_words = None;
            self.censor_matches = None;
        }
        self.queue.retain(|c| !gone.contains(&c.id));
        for id in gone {
            self.saved_ids.remove(id);
            if self.drafts.remove(id).is_some() || self.writes.pending().any(|key|key==id) {
                self.sync_draft(id);
            }
        }
        self.draft_retry.is_disjoint(gone)
    }

    pub(crate) fn background_jobs_active(&self)->bool {
        self.board.as_ref().is_some_and(sequence::Board::pending)
            || self.studio_running() || self.batch_running() || self.director.running() || self.auto_blur.is_running()
            || self.cam_job.is_some() || self.motion_job.is_some() || self.trim_job.is_some()
            || self.pause_scan.is_some() || self.semantic_scan.is_some() || self.duplicate_scan.is_some()
            || self.stock_busy || self.assets_pending() || self.previews.writing() || self.sub_busy || self.exporting.is_some()
            || self.export_check.is_some() || !self.pending_exports.is_empty()
    }

    // A close request may be delivered again by the native window. Bind the
    // acknowledgement to both the pending operations and the live editor.
    fn draft_exit_state(&self) -> std::io::Result<Vec<u8>> {
        let pending=self.draft_retry.iter().map(|id|(id,self.drafts.get(id)))
            .collect::<std::collections::BTreeMap<_,_>>();
        let current=self.clip.as_ref().map(|clip|(&clip.id,&self.e,&self.desc,
            &self.active_source,&self.draft_baseline,self.sub_per));
        let shelf=self.shelf.pending_save().then_some(&self.shelf.titles);
        Ok(serde_json::to_vec(&(pending,current,shelf))?)
    }

    fn allow_draft_exit(&mut self, destination:Option<&Path>) -> std::io::Result<()> {
        self.draft_exit_once=None;
        let copies=self.draft_retry.iter().filter_map(|id|self.drafts.get(id).map(|d|(id,d)))
            .collect::<Vec<_>>();
        let shelf=self.shelf.pending_save();
        if self.writes.busy() || (self.draft_retry.is_empty() && !shelf) || self.clip.as_ref().is_some_and(|c|!c.id.is_empty()
            && draft_stamp(&self.e,&self.desc)!=self.draft_last) {
            return Err(std::io::Error::other("Состояние черновиков изменилось. Нажми «Повторить»."));
        }
        let state=self.draft_exit_state()?;
        match (destination,copies.is_empty() && !shelf) {
            (None,true)=>{} // Only failed removals. The user explicitly kept the old files.
            (None,false)=>return Err(std::io::Error::other("Сначала сохрани копии правок.")),
            (Some(_),true)=>return Err(std::io::Error::other("Нет новых черновиков для копирования.")),
            (Some(dir),false)=>{
                let folder=dir.join(format!("FastClipper-drafts-{:016x}",rand::random::<u64>()));
                std::fs::create_dir(&folder)?;
                let saved=copies.into_iter().try_for_each(|(id,draft)| {
                    let path=folder.join(format!("{}.json",store::safe_name(id)));
                    if path.try_exists()? {
                        return Err(std::io::Error::other("Совпали имена файлов черновиков."));
                    }
                    store::write_json(&path,draft)
                }).and_then(|_| {
                    if shelf {
                        // This separate directory cannot collide with a draft named "cinema".
                        let library=folder.join("library");
                        std::fs::create_dir(&library)?;
                        store::write_json(&library.join("cinema.json"), &self.shelf.titles)?;
                    }
                    Ok::<(),std::io::Error>(())
                });
                if let Err(error)=saved {
                    // Remove our new directory only if empty. Keep any successful copies.
                    let _=std::fs::remove_dir(&folder);
                    return Err(error);
                }
            }
        }
        self.draft_exit_once=Some((self.ctx.cumulative_frame_nr()+1,state));
        self.exit_problem=None;
        Ok(())
    }

    fn take_draft_exit(&mut self) -> bool {
        // Cleanup and shutdown also call prepare_close. Only a native close
        // may consume this choice, before any retry can touch a retained file.
        self.draft_exit_once.take().is_some_and(|(deadline,state)| {
            self.ctx.cumulative_frame_nr()<=deadline && self.ctx.input(|i|i.viewport().close_requested())
                && self.draft_exit_state().is_ok_and(|now|now==state)
        })
    }

    pub fn prepare_close(&mut self)->bool {
        if self.board.as_mut().is_some_and(|board| !board.request_close()) {
            self.draft_exit_once=None;
            self.ctx.request_repaint();
            return false;
        }
        // The studio may have completed while another tab was visible.
        self.poll_studio();
        if !self.asset_snapshot_ready() {self.draft_exit_once=None;return false;}
        let accepted=self.take_draft_exit();
        if !accepted {self.remember_draft(true);}
        if self.studio_running() || self.batch_running() || self.previews.writing() || !self.pending_exports.is_empty() {
            self.say("Дождись завершения фоновой задачи редактора или останови её перед выходом.");
            return false;
        }
        if accepted || (self.draft_retry.is_empty() && !self.shelf.pending_save()) {
            self.exit_problem=None;
            return true;
        }
        self.exit_problem=Some(if self.shelf.pending_save() {
            self.shelf.error.clone().unwrap_or_else(||"Не удалось сохранить кинотеку.".into())
        } else {
            "Проверь доступ к папке черновиков, затем нажми «Повторить».".into()
        });
        false
    }
    pub fn close_dialog(&mut self,ctx:&egui::Context) {
        // Another service can cancel the native close before prepare_close runs.
        if self.draft_exit_once.as_ref().is_some_and(|(deadline,_)|ctx.cumulative_frame_nr()>=*deadline) {
            self.draft_exit_once=None;
        }
        let Some(msg)=self.exit_problem.clone() else{return};
        let copies=self.draft_retry.iter().filter(|id|self.drafts.contains_key(*id)).count();
        let stale=self.draft_retry.len()-copies;
        let shelf=self.shelf.pending_save();
        let changes=copies+usize::from(shelf);
        let modal=egui::Modal::new(egui::Id::unique("draft_save_error")).show(ctx,|ui|{
            ui.set_width((ctx.content_rect().width()-60.).clamp(240.,430.));
            ui.heading(if shelf && copies==0 {"Кинотека не сохранена"} else if copies>0 {"Правки не сохранены"} else if stale==1 {"Старый черновик не удалён"} else if stale>1 {"Старые черновики не удалены"} else {"Черновики обновлены"});
            if shelf {ui.label("Изменения списка видео, позиции просмотра и выбора озвучки можно сохранить в отдельный файл library/cinema.json.");}
            if copies==1 {ui.label("Можно сохранить копию черновика в другую папку.");}
            else if copies>1 {ui.label(format!("Можно сохранить копии черновиков в другую папку. Всего их {copies}."));}
            if stale==1 {ui.label("На диске остался старый черновик. При следующем запуске прежние правки могут вернуться.");}
            else if stale>1 {ui.label(format!("На диске остались старые файлы ({stale}). При следующем запуске прежние правки могут вернуться."));}
            if changes+stale>0 {ui.label(msg);}
            if ui.fc_button("Повторить").clicked() {
                if self.prepare_close(){ctx.send_viewport_cmd(egui::ViewportCommand::Close);}
                return;
            }
            let action=if changes>0 && stale>0 {"Сохранить копии, оставить старые файлы и выйти"}
                else if changes==1 {"Сохранить копию и выйти"}
                else if changes>1 {"Сохранить копии и выйти"}
                else if stale==1 {"Оставить старый черновик и выйти"}
                else {"Оставить старые черновики и выйти"};
            if changes+stale>0 && ui.fc_button(action).clicked() {
                let destination=if changes>0 {
                    let Some(dir)=rfd::FileDialog::new().pick_folder() else{return};
                    Some(dir)
                } else {None};
                match self.allow_draft_exit(destination.as_deref()) {
                    Ok(())=>ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e)=>self.exit_problem=Some(format!("Не удалось завершить сохранение. {e}"))
                }
                return;
            }
            if ui.fc_button("Остаться").clicked(){ui.close();}
        });
        if modal.should_close() {self.exit_problem=None;self.draft_exit_once=None;}
    }
    // Called only after *all* native close checks succeeded. on_exit must not
    // retry writes the user explicitly chose to leave on disk unchanged.
    pub(crate) fn seal_exit(&mut self) {
        self.sealed_exit=true;
    }

    pub fn leave(&mut self) {
        if let Some(board)=&mut self.board {board.suspend();}
        self.collect_asset_results();
        self.previews.leave();
        self.clear_stock_frame();
        self.restore_window();
        self.audio_ab=None;
        self.cancel_pause_search();
        self.track_selection = Default::default();
        self.stock_play.reset();
        self.picking_bg = None;
        censor::stop_audition();
        self.scrub = None;
        self.track_drag = None;
        self.line_drag = None;
        if !std::mem::take(&mut self.sealed_exit) {self.remember_draft(true);}
        self.music_audio = None;
        self.banner_previews.clear();
        // остановка под баннер не должна пережить уход с вкладки: иначе по возвращении ролик заиграет сам
        self.bn_hold = None;
        self.last_hold_end = None;
        let pos = self.player.now_pos();
        self.player.stop();
        if !self.e.path.is_empty() {
            self.player.seek(pos);
        }
    }

    fn say(&self, t: impl Into<String>) {
        self.eng.emit(Event::Say(t.into()));
    }

    /// Synchronous entry point for the isolated scripted editor checks.
    pub fn load(&mut self,c:&Clip)->Result<Option<String>,String> {
        let path=self.editor_path(c).ok_or("Файл клипа не найден: его удалили или переместили.")?;
        let media=PreparedMedia::read(path,false,&AtomicBool::new(false))?;
        self.load_prepared(c,media,false)
    }

    pub(crate) fn draft_gate(&mut self,c:&Clip,media:&PreparedMedia)->Result<DraftGate,String> {
        if !media.is_current() || (!media.chosen && self.editor_path(c)!=Some(media.path())) {
            return Err("Исходник изменился во время проверки. Черновик сохранён; открой его снова.".into());
        }
        // If the current editor still has unsaved work, capture its original
        // proof before admitting any other source for the same clip ID.
        self.remember_draft(true);
        if !self.drafts.contains_key(&c.id) && draft_path(&c.id).try_exists().unwrap_or(true) {
            return Ok(DraftGate::Unread);
        }
        let Some(d)=self.drafts.get(&c.id) else {return Ok(DraftGate::Ready);};
        if d.source.as_ref().is_some_and(|source|source!=media.source()) {
            return Ok(DraftGate::Different);
        }
        if !sequence::media(&d.edit).compatible(media.opened.size,media.opened.dur) {
            return Ok(DraftGate::Geometry);
        }
        Ok(if d.source.is_some() { DraftGate::Ready } else { DraftGate::Legacy })
    }

    pub(crate) fn load_prepared(&mut self,c:&Clip,media:PreparedMedia,confirm_legacy:bool)->Result<Option<String>,String> {
        if self.board.as_ref().is_some_and(sequence::Board::pending) {
            return Err("Сначала примени изменения основной дорожки или закрой её.".into());
        }
        self.collect_asset_results();
        if self.assets_pending() {
            return Err("Дождись завершения загрузки медиа перед сменой клипа.".into());
        }
        let gate=self.draft_gate(c,&media)?;
        match gate {
            DraftGate::Ready => (),
            DraftGate::Legacy if confirm_legacy => (),
            DraftGate::Legacy => return Err("Исходник старого черновика не подтверждён. Правки сохранены.".into()),
            DraftGate::Different => return Err("Это другой исходник. Старый черновик не изменён.".into()),
            DraftGate::Unread => return Err("Не удалось прочитать черновик. Файл сохранён.".into()),
            DraftGate::Geometry => return Err("Размеры или длина исходника не подходят черновику. Правки сохранены.".into()),
        }
        let path=media.path().to_owned();
        let source=media.source().clone();
        let binding = crate::cinema::Binding::from_clip(c);
        let horizontal = self.store.lock().unwrap().cfg.format == "horizontal";
        if gate==DraftGate::Ready && self.active_source.as_ref()==Some(&source)
            && (self.opened_horizontal == horizontal || self.has_draft(&c.id))
            && self.e.path == path && self.clip.as_ref().is_some_and(|k|k.id==c.id)
            && self.cinema_key()==binding && !self.saved_ok {
            if let Some(key)=binding.as_ref() {
                self.shelf.mark_open(key,c);
                self.remember_episode(true);
            }
            self.eng.emit(Event::EditorOpened(c.clone()));
            return Ok(None);
        }
        let draft=self.drafts.get(&c.id).cloned();
        let relocate=draft.as_ref().is_some_and(|d|sequence::original(&d.edit)!=path);
        if let Some(d)=&draft && d.edit.reel.is_some() && !Path::new(&d.edit.path).is_file(){
            return Err("Не найден файл собранной дорожки. Черновик сохранён.".into());
        }
        self.board=None;
        self.opened_horizontal = horizontal;
        let clean=media.clean;
        let (opened,voices)=(media.opened,media.voices);
        self.active_source=Some(source);
        censor::stop_audition();
        self.player.stop();
        self.timeline_tools = TimelineTools::default();
        self.cam_job = None;
        self.motion_job = None;
        self.trim_job = None;
        self.music_audio = None;
        self.library.reset_clip();
        self.bn_library = None;
        self.bn_prepare = false;
        self.previews.reset();
        self.clear_stock_frame();
        self.banner_previews.clear();
        self.audition_end = None;
        let keep_sub = self.e.sub.clone();
        let stock = if clean { (None,(16,9)) } else {(self.e.stock.clone(),self.e.stock_size)};
        self.auto_blur = Default::default();
        self.studio=Default::default();
        self.director = Default::default();
        self.cam_each_frame = false;
        self.e = opened;
        self.stock_revision=self.stock_revision.wrapping_add(1);
        self.audio_ab=None;
        self.track_selection = Default::default();
        self.voices = voices;
        self.e.sub = keep_sub;
        (self.e.stock, self.e.stock_size) = stock;
        self.shape_panel = None;
        self.clip = Some(c.clone());
        self.timeline_zoom = 1.0;
        self.timeline_start = 0.0;
        self.narrow_page = 0;
        self.output_options=false;
        self.narrow_tool_view = None;
        self.desc = c.desc.clone();
        self.sub_sel = None;
        self.sub_note = (String::new(), false);
        self.saved_ok = false;
        // у нового клипа нет ни сохранённого файла, ни начатых перетаскиваний прежнего
        self.last_saved = None;
        self.grab = None;
        self.bn_hold = None;
        self.last_hold_end = None;
        self.time_sel = None;
        self.scrub = None;
        self.track_drag = None;
        self.line_drag = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        self.cancel_recognition();
        self.censor_words = None;
        self.censor_matches = None;
        self.frame_img = None;
        self.text_input.clear();
        self.blur_drag = None;
        self.blur_preview = Default::default();
        self.large_preview = None;
        self.frame_blurs.clear();
        self.frame_raw = None;
        self.frame_tex = None;
        let mut note = None;
        let mut resume = None;
        if let Some(d) = draft {
            let (size, dur, has_audio) = (self.e.size, self.e.dur, self.e.has_audio);
            self.e = d.edit;
            if let Some(reel)=&mut self.e.reel{
                reel.original=path.clone();self.voices.clear();
            }else{self.e.path = path.clone();
            if gate==DraftGate::Legacy {
                self.e.words.clear();
                self.e.speech_origin=None;
                self.e.visual_coverage=None;
                for mask in self.e.blurs.iter_mut().filter(|mask|mask.auto) {mask.review=true;}
                if let Some(origin)=SpeechOrigin::capture(&self.e) {
                    let ranges=self.e.ranges.iter().filter(|r|!r.cut&&r.beep>0.).cloned().collect::<Vec<_>>();
                    self.tag_speech_signals(&origin,&ranges);
                }
                for tag in &mut self.e.speech_signals {tag.invalidate();}
                note=Some("Черновик открыт. Проверь субтитры, сигналы и области 18+; автоматические проверки нужно запустить заново.".into());
            }
            self.e.size = size;
            self.e.dur = dur;
            self.e.has_audio = has_audio;
            self.e.b = self.e.b.min(dur);
            }
            self.desc = d.desc;
            self.sub_per = d.sub_per;
            self.draft_baseline = d.baseline;
            resume = Some(d.position.clamp(0.0, self.e.dur.max(0.0)));
            self.stock_tex = None;
            self.stock_img = None;
            self.stock_play.reset();
            if let Some(stock) = self.e.stock.clone() {
                self.pick_stock(&stock);
            }
        } else if !clean && let Some(pr)=self.presets.auto.clone()
            .and_then(|n|self.presets.get(&n).cloned())
            .filter(|pr| !horizontal || pr.mode=="wide") {
            note=Some(self.apply_preset_now(&pr));
        } else if horizontal {
            // The preview and renderer both use Edit::out_size. Choose the
            // canvas before the webcam cache or any background detector runs.
            self.e.mode="wide".into();
        } else if !clean && self.e.mode!="frame" && binding.is_none() {
            // свой шаблон не выбран: рамки ставит поиск вебки (вертикальным клипам он не нужен)
            let shots=crate::studio_link::layouts(c);
            if shots.is_empty(){ self.prepare_auto_cam(&path); }
            else {
                self.e.apply_cam_scenes(&shots);
                note=Some("Рамки вебки взяты из сцен OBS".into());
            }
        }
        self.beep_sound = self.e.ranges.iter().rev().find(|r| !r.cut && r.beep > 0.0)
            .map(|r| r.sound).unwrap_or_default();
        if let Some(key)=&binding {
            let (time,voice)=self.shelf.resume(key,c,&self.voices);
            if self.shelf.get(&key.id).and_then(|t|t.get(key.number)).is_some_and(|ep|ep.clip_id==c.id) {
                resume=Some(time);
            }
            if let Some(voice)=voice && self.voices.len()>1 { self.e.audio_track=Some(voice); }
            self.shelf.mark_open(key,c);
        }
        self.e.audio_track = (self.voices.len()>1).then(||self.e.audio_track.filter(|i|*i<self.voices.len())
            .or_else(||self.voices.iter().position(|v|v.default)).unwrap_or(0));
        self.player.open(&self.e.path, self.e.size);
        self.player.audio_track=self.e.audio_track;
        self.player.set_speed(self.e.speed);
        self.player.set_volume(self.e.volume);
        self.refresh_assets();
        self.draft_last = draft_stamp(&self.e, &self.desc);
        if !self.has_draft(&c.id) {
            self.draft_baseline = self.draft_last.clone();
        }
        if let Some(pos)=resume { self.player.seek(pos.clamp(0.,(self.e.dur-0.04).max(0.))); }
        if gate==DraftGate::Legacy || relocate {
            if let Some(saved)=self.drafts.get_mut(&c.id) {
                saved.source=self.active_source.clone();
                saved.edit=self.e.clone();
            }
            self.sync_draft(&c.id);
        }
        self.remember_episode(true);
        self.dirty = false;
        // у нового клипа своя история правок
        self.undo.clear();
        self.subtitle_query.clear();
        self.semantic_scan = None;
        self.semantic_matches = None;
        self.duplicate_scan = None;
        self.duplicate_matches.clear();
        self.redo.clear();
        self.hist_base = self.e.clone();
        self.hist_stamp = stamp(&self.e);
        self.eng.emit(Event::EditorOpened(c.clone()));
        if let Some(n) = note {
            return Ok(Some(n));
        }
        Ok((self.e.mode == "frame" && self.e.size.1 > self.e.size.0 && self.e.crop.is_none())
            .then(|| "Вертикальный ролик открыт в исходных пропорциях.".into()))
    }

    /// Открывает сразу несколько клипов: первый показывается, остальные ждут под стрелками в заголовке.
    pub fn open_many(&mut self, clips: &[Clip]) -> Result<Option<String>, String> {
        let Some(first) = clips.first() else { return Err("Сначала выбери клип в списке.".into()) };
        // тот же набор открывают снова: правки остальных клипов не теряем
        if self.queue.iter().map(|c| &c.id).ne(clips.iter().map(|c| &c.id)) {
            self.saved_ids.clear();
        }
        self.queue = clips.to_vec();
        let cur = self.clip.as_ref().and_then(|k| clips.iter().find(|c| c.id == k.id)).filter(|_| !self.saved_ok).unwrap_or(first).clone();
        if self.editor_path(&cur).is_none() {
            self.eng.emit(Event::NeedRestore(cur));
            return Ok(None);
        }
        if cfg!(test) || std::env::var_os("FC_TEST").is_some() {
            self.load(&cur)
        } else {
            self.eng.emit(Event::OpenEditor(cur));
            Ok(None)
        }
    }

    /// Состояние вкладки: 0 — исходник, 1 — правки, 2 — экспорт, 3 — черновик,
    /// 4 — запись в процессе, 5 — запись не удалась.
    pub fn queue_view(&self) -> Vec<(Clip, u8, bool)> {
        let cur = self.clip.as_ref().map(|c| c.id.as_str());
        // The baseline is the original source, even after a successful save.
        // draft_last is the in-memory revision, so check the disk writer too.
        let changed = cur.is_some() && draft_stamp(&self.e, &self.desc) != self.draft_last;
        self.queue
            .iter()
            .map(|c| {
                let open = Some(c.id.as_str()) == cur;
                let st = if self.draft_retry.contains(&c.id) { 5 }
                    else if open && changed { 1 }
                    else if self.writes.pending().any(|id| id == &c.id) { 4 }
                    else if self.saved_ids.contains(&c.id) { 2 }
                    else if self.has_draft(&c.id) { 3 }
                    else { 0 };
                (c.clone(), st, open)
            })
            .collect()
    }

    /// Какой по счёту клип очереди открыт.
    fn queue_pos(&self) -> Option<usize> {
        let id = &self.clip.as_ref()?.id;
        self.queue.iter().position(|c| &c.id == id)
    }

    /// Переходит к соседнему клипу очереди. Несохранённые правки текущего запоминаются и вернутся вместе с ним.
    pub fn queue_go(&mut self, to: usize) {
        let Some(next) = self.queue.get(to).cloned() else { return };
        if self.clip.as_ref().is_some_and(|cur| cur.id == next.id) {
            return;
        }
        if self.editor_path(&next).is_none() {
            self.eng.emit(Event::NeedRestore(next));
            return;
        }
        if !cfg!(test) && std::env::var_os("FC_TEST").is_none() {
            self.eng.emit(Event::OpenEditor(next));
            return;
        }
        match self.load(&next) {
            Ok(_) => {
                self.say(format!("Клип {} из {}: {}", to + 1, self.queue.len(), next.title.chars().take(50).collect::<String>()));
            }
            Err(e) => self.eng.emit(Event::Say(e)),
        }
    }

    /// Проверка очереди: правка первого клипа, переход ко второму и обратно, правка должна вернуться.
    pub fn queue_test(&mut self, step: u8) -> String {
        let t = |s: &Self| s.clip.as_ref().map(|c| c.title.clone()).unwrap_or_default();
        match step {
            0 => {
                self.e.volume = 1.7;
                format!("очередь {}/{}: «{}», громкость {}", self.queue_pos().map_or(0, |x| x + 1), self.queue.len(), t(self), self.e.volume)
            }
            1 => {
                self.queue_go(1);
                format!("перешёл: {}/{} «{}», громкость {}", self.queue_pos().map_or(0, |x| x + 1), self.queue.len(), t(self), self.e.volume)
            }
            _ => {
                self.queue_go(0);
                format!("вернулся: {}/{} «{}», громкость {} (ждём 1.7)", self.queue_pos().map_or(0, |x| x + 1), self.queue.len(), t(self), self.e.volume)
            }
        }
    }

    // A clip has a usable single view while detection is pending, disabled
    // or inconclusive. Presets, drafts, OBS scenes and 16:9 bypass this path.
    fn prepare_auto_cam(&mut self, path: &str) {
        let (fit, enabled) = {
            let store = self.store.lock().unwrap();
            (store.cfg.vertical_mode == "fit", store.cfg.neural_enabled)
        };
        self.e.mode = if fit { "fit" } else { "fill" }.into();
        if enabled && crate::store::neural() {
            self.start_cam(path, false);
        }
    }

    fn set_cam_layout(edit: &mut Edit, layout: &crate::camfind::Layout, manual: bool) {
        if !manual && matches!(layout, crate::camfind::Layout::NoCam) && edit.mode == "fit" {
            return;
        }
        edit.apply_layout(layout);
    }

    /// Запускает поиск вебки для файла; найденное ставится, когда придёт, если рамки ещё не трогали.
    fn start_cam(&mut self, path: &str, manual: bool) {
        if !crate::store::neural() {
            if manual {
                self.report_layout("Для поиска вебки включи нейросети в «Настройки → Нейросети».");
            }
            return;
        }
        if manual { self.say("Ищу вебку и игру…"); }
        let file = cam_file(path);
        if let Some((_,l)) = self.cam_cache.get(path).filter(|(stamp,_)| !manual && Some(*stamp)==file) {
            Self::set_cam_layout(&mut self.e, l, false);
            self.cam_job = None;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (p, dur) = (path.to_string(), self.e.dur);
        let ctx = self.ctx.clone();
        let active = Arc::new(AtomicBool::new(true));
        let running = active.clone();
        if manual && self.cam_each_frame { self.commit_step(); }
        let progress = (manual && self.cam_each_frame).then(||Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let meter=progress.clone();
        let (a,b)=(self.e.a,self.e.b);
        std::thread::spawn(move || {
            let answer=if let Some(meter)=meter {
                CamAnswer::Shots(crate::camfind::scan_frames(&p,a,b,&running,&meter))
            } else {
                CamAnswer::Single(crate::camfind::analyze_while(&p, dur, || running.load(Ordering::Relaxed)))
            };
            let _=tx.send(answer);
            ctx.request_repaint();
        });
        self.cam_job = Some(CamJob { progress, path:path.to_string(), result:rx, requested:manual.then(|| (stamp(&self.e), self.e.scene)), active, file });
    }

    /// Пришёл ответ поиска вебки: ставим рамки, только если это тот же клип и его ещё не правили.
    fn poll_cam(&mut self) {
        let Some(job) = &self.cam_job else { return };
        let l = match job.result.try_recv() {
            Ok(l) => l,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.cam_job = None;
                self.say("Поиск рамок прервался.");
                return;
            }
        };
        let path = job.path.clone();
        let manual = job.requested.clone();
        let file = job.file;
        self.cam_job = None;
        if file != cam_file(&path) { return; }
        let l=match l {
            CamAnswer::Single(layout)=>layout,
            CamAnswer::Shots(result)=>{
                self.e.save_scene();
                if self.e.path!=path || manual.as_ref().map(|(key,_)|key)!=Some(&stamp(&self.e)) {
                    self.say("Монтаж изменился. Оставил текущие сцены.");
                    return;
                }
                match result {
                    Err(msg)=>self.say(msg),
                    Ok(shots)=>{
                        self.commit_step();
                        self.e.apply_cam_scenes(&shots);
                        self.time_sel=None;
                        self.sync_scene(self.player.now_pos());
                        self.make_blur();
                        self.commit_step();
                        self.say(format!("Сцен с вебкой: {}. Проверь рамки перед экспортом.",shots.len()));
                    }
                }
                return;
            }
        };
        // Не затираем успешный результат, когда повторный поиск не удался.
        if let Some(file) = file.filter(|_| l != crate::camfind::Layout::Unknown) {
            self.cam_cache.insert(path.clone(), (file, l.clone()));
        }
        let current = stamp(&self.e);
        if self.e.path != path || manual.as_ref().map_or_else(
            || current != self.hist_stamp || !self.undo.is_empty(),
            |(requested,scene)| current != *requested || self.e.scene != *scene,
        ) {
            return;
        }
        if matches!(l, crate::camfind::Layout::Unknown) {
            if manual.is_some() {
                self.report_layout("Не удалось уверенно определить вебку. Оставил текущие рамки.");
            }
            return;
        }
        let clean = self.draft_baseline == draft_stamp(&self.e, &self.desc);
        Self::set_cam_layout(&mut self.e, &l, manual.is_some());
        self.make_blur();
        if manual.is_none() {
            self.hist_base = self.e.clone();
            self.hist_stamp = stamp(&self.e);
            if clean {
                self.draft_baseline = draft_stamp(&self.e, &self.desc);
            }
        }
        let status = match l {
            crate::camfind::Layout::Split { .. } => "Нашёл вебку. Рамки камеры и игры можно передвинуть в превью.",
            crate::camfind::Layout::Full => "Вебка занимает весь кадр. Выбран вид «С размытым фоном».",
            crate::camfind::Layout::NoCam if manual.is_some() => "Вебка не найдена. Выбран вид «На весь экран».",
            _ => return,
        };
        self.report_layout(status);
    }

    fn report_layout(&mut self, status: &'static str) {
        self.layout_status = Some((status, self.e.mode.clone()));
        self.say(status);
    }

    pub fn is_layout_status(&self, status:&str) -> bool {
        self.layout_status.as_ref().is_some_and(|(text,_)| *text == status)
    }

    pub fn stale_layout_status(&self, status:&str) -> bool {
        self.layout_status.as_ref().is_some_and(|(text,mode)| *text == status && *mode != self.e.mode)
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

    /// Запоминает шаг, если клип изменился с прошлого раза.
    fn commit_step(&mut self) {
        self.e.save_scene();
        let s = stamp(&self.e);
        self.commit_stamp(s);
    }

    /// То же с готовым отпечатком клипа s.
    fn commit_stamp(&mut self, s: String) {
        self.dirty = false;
        if s == self.hist_stamp {
            return;
        }
        self.track_selection.clear(); // Indexed objects must never survive changes to edit history.
        let old = std::mem::replace(&mut self.hist_base, self.e.clone());
        self.undo.push(old);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.hist_stamp = s;
        self.saved_ok = false;
    }

    /// Раз в кадр. Пока кнопка мыши зажата или человек печатает в поле, шаг не запоминается:
    /// перетаскивание и набор текста попадают в историю целиком, одним шагом.
    fn track_history(&mut self, ui: &Ui) {
        self.e.save_scene();
        // отпечаток считается один раз за кадр: по нему же кнопка «Отменить» узнаёт, есть ли что отменять
        let s = stamp(&self.e);
        self.dirty = s != self.hist_stamp;
        if !self.dirty || ui.input(|i| i.pointer.any_down()) || ui.ctx().text_edit_focused() {
            return;
        }
        // колесо мыши: пока его крутят, шаг не запоминается, иначе каждый щелчок занял бы место в истории
        let now = ui.input(|i| i.time);
        if now < self.hist_hold {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((self.hist_hold - now).max(0.01)));
            return;
        }
        self.commit_stamp(s);
    }

    fn undo_step(&mut self) {
        if !self.asset_snapshot_ready() { return; }
        self.commit_step();
        let Some(prev) = self.undo.pop() else {
            self.say("Отменять пока нечего.");
            return;
        };
        self.redo.push(self.e.clone());
        self.restore(prev);
        self.say("Действие отменено. Для повтора нажми «Вернуть».");
    }

    fn redo_step(&mut self) {
        if !self.asset_snapshot_ready() { return; }
        self.commit_step();
        let Some(next) = self.redo.pop() else {
            self.say("Возвращать нечего.");
            return;
        };
        self.undo.push(self.e.clone());
        self.restore(next);
        self.say("Вернул отменённое действие.");
    }

    /// Ставит клип из истории и обновляет всё, что от него зависит: размытие, фоновое видео, громкость.
    fn restore(&mut self, mut s: Edit) {
        self.track_selection.clear();
        censor::stop_audition();
        let stock_was = self.e.stock.clone();
        if s.stock.is_none() {
            (s.stock, s.stock_size) = (self.e.stock.clone(), self.e.stock_size);
        }
        s.layer = None;
        self.blur_drag = None;
        self.text_input.clear();
        s.active = s.active.min(s.rects.len().saturating_sub(1));
        self.cancel_recognition();
        self.censor_words = None;
        if self.e.path!=s.path{
            self.stop_player();self.cam_job=None;self.motion_job=None;self.trim_job=None;self.auto_blur=Default::default();self.studio=Default::default();self.cancel_pause_search();
            self.player.open(&s.path,s.size);self.frame_img=None;self.frame_raw=None;self.frame_tex=None;self.frame_blurs.clear();
            self.timeline_zoom=1.;self.timeline_start=0.;
            self.voices=if s.reel.is_some(){vec![]}else{crate::ff::restored_voices(&s.path)};
            self.player.seek(s.a);
        }
        self.e = s;
        self.previews.reset();
        self.clear_stock_frame();
        self.apply_voice();
        self.censor_matches = None;
        // после отмены шага аудио могло смениться или пропасть, а выбранного куска может уже не быть
        self.music_audio = None;
        self.banner_previews.clear();
        self.time_sel = None;
        self.sub_sel = None;
        self.grab = None;
        self.bn_hold = None;
        self.last_hold_end = None;
        self.time_sel = None;
        self.scrub = None;
        self.track_drag = None;
        self.line_drag = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        if self.e.stock != stock_was {
            if let Some(st) = self.e.stock.clone() {
                self.pick_stock(&st);
            }
        }
        if self.need_blur() {
            self.make_blur();
        }
        self.player.set_speed(self.e.speed);
        self.player.set_volume(self.e.volume);
        self.player.sound_edits(self.e.a, &self.e.ranges);
        self.hist_base = self.e.clone();
        self.hist_stamp = stamp(&self.e);
        self.dirty = false;
        self.saved_ok = false;
    }

    /// Убирает то, что сейчас выбрано: надпись, баннер или фразу субтитров.
    fn delete_selected(&mut self) {
        match self.time_sel.take() {
            Some(TimeSel::Range(i)) => {
                self.line_drag = None;
                if i < self.e.ranges.len() {
                    self.e.ranges.remove(i);
                }
                return;
            }
            Some(TimeSel::Music) => {
                self.line_drag = None;
                self.e.music = None;
                self.music_audio = None;
                return;
            }
            None => {}
        }
        // начатое перетаскивание помнит номер слоя: после удаления он указал бы на соседний
        self.blur_drag = None;
        self.line_drag = None;
        self.out_drag = None;
        self.foot_drag = None;
        match self.e.layer {
            Some(Layer::Text(i)) if i < self.e.texts.len() => {
                self.remove_track(VideoTrack::Text(i));
                self.e.texts.remove(i);
                self.text_input.clear();
                self.e.layer = None;
            }
            Some(Layer::Blur(i)) if i < self.e.blurs.len() => {
                self.remove_track(VideoTrack::Blur(i));
                self.e.blurs.remove(i);
                self.e.layer = None;
            }
            Some(Layer::Banner(i)) if i < self.e.banners.len() => {
                self.remove_track(VideoTrack::Banner(i));
                self.e.banners.remove(i);
                self.e.layer = None;
            }
            _ => {
                if let Some(i) = self.sub_sel.filter(|i| *i < self.e.subs.len() && self.tool == 2) {
                    self.e.subs.remove(i);
                    self.sub_sel = None;
                }
            }
        }
    }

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
            return "Сначала дождись загрузки медиа.".into();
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
        if miss.is_empty() { format!("Шаблон «{}» применён.", pr.name) } else { format!("Шаблон «{}» применён, но не нашлось: {}.", pr.name, miss.join(", ")) }
    }

    /// Строка пресетов: выбрать, поставить, сохранить текущую настройку, удалить, ставить каждому новому клипу.
    fn presets_row(&mut self, ui: &mut Ui, p: &Pal) {
        let cw = ui.available_width();
        let names: Vec<String> = self.presets.list.iter().map(|x| x.name.clone()).collect();
        let shown = if self.preset_pick.is_empty() { "Выбрать шаблон".to_string() } else { self.preset_pick.clone() };
        egui::ComboBox::from_id_salt("preset").selected_text(shown.clone()).width(cw).truncate().show_combo(ui, |ui| {
            if names.is_empty() {
                ui.label("Шаблонов пока нет");
            }
            for n in &names {
                let auto = self.presets.auto.as_deref() == Some(n.as_str());
                ui.fc_value(&mut self.preset_pick, n.clone(), if auto { format!("{n} · для новых") } else { n.clone() });
            }
        }).response.on_hover_text(shown);
        ui.horizontal_wrapped(|ui| {
            let has = self.presets.get(&self.preset_pick).cloned();
            if btn_if(ui, p, "Применить", Kind::Soft, has.is_some()).on_hover_text("Поставить выбранный шаблон на этот клип").clicked() {
                match has.clone() {
                    Some(pr) => {
                        let t = self.apply_preset_now(&pr);
                        self.say(t);
                    }
                    None => self.say("Выбери шаблон в списке."),
                }
            }
            let more = w::button_compact(ui, p, "Сохранить как шаблон", Kind::Soft, true);
            egui::Popup::menu(&more).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.set_min_width(270.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                w::wrap(ui, p, "Шаблон запоминает вид клипа, рамки, фоновое видео, субтитры, надписи и медиа.", w::T_HINT, true);
                let r = w::input(ui, p, &mut self.preset_name, "название шаблона", 250.0);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if w::button(ui, p, "Сохранить как шаблон", Kind::Accent).clicked() || enter {
                    if !self.asset_snapshot_ready() { return; }
                    let n = self.preset_name.trim().to_string();
                    if n.is_empty() {
                        self.say("Впиши название шаблона, например «Вебка сверху».");
                    } else {
                        let again = self.presets.get(&n).is_some();
                        match self.presets.put(self.e.to_preset(&n)) {
                            Ok(()) => {
                                self.preset_pick = n.clone();
                                self.preset_name.clear();
                                self.say(if again { format!("Шаблон «{n}» обновлён.") } else { format!("Шаблон «{n}» сохранён.") });
                                ui.close();
                            }
                            Err(err) => self.say(format!("Шаблон не сохранён. {}", store::disk_hint(&err))),
                        }
                    }
                }
                if let Some(pr) = &has {
                    w::line(ui, p);
                    w::label(ui, p, format!("Шаблон «{}»", pr.name), w::T_HINT, true);
                    let mut auto = self.presets.auto.as_deref() == Some(pr.name.as_str());
                    if w::check(ui, p, &mut auto, "Ставить каждому новому клипу").changed() {
                        if let Err(err) = self.presets.set_auto(auto.then(|| pr.name.clone())) {
                            self.say(format!("Автоматический шаблон не изменён. {}", store::disk_hint(&err)));
                        }
                    }
                    if w::button(ui, p, "Удалить", Kind::Ghost).clicked() {
                        let n = self.preset_pick.clone();
                        match self.presets.remove(&n) {
                            Ok(()) => {
                                self.preset_pick.clear();
                                self.say(format!("Шаблон «{n}» удалён."));
                                ui.close();
                            }
                            Err(err) => self.say(format!("Шаблон не удалён. {}", store::disk_hint(&err))),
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

    pub fn event(&mut self, e: Event) -> Option<String> {
        match e {
            Event::Stock(r,rev,old) => {
                self.stock_busy = false;
                self.stock_t0 = None;
                match r {
                    Ok(p) => {
                        self.refresh_assets();
                        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        if rev!=self.stock_revision || old!=self.e.stock || self.stock_stop.load(Ordering::Relaxed) {
                            return Some(format!("Видео добавлено в библиотеку: {name}. Фон оставлен без изменений."));
                        }
                        self.pick_stock(&p.to_string_lossy());
                        Some(format!("Видео готово: {name}. Включи «Фоновое видео»."))
                    }
                    Err(e) => Some(format!("Видео не скачалось: {e}")),
                }
            }
            Event::SubsStep(t, job) => {
                if self.sub_busy && Arc::ptr_eq(&job,&self.sub_stop) && !job.load(Ordering::Relaxed) {
                    self.sub_note = (t, false);
                }
                None
            }
            Event::Subs(r, job, find_only) => {
                if !Arc::ptr_eq(&job,&self.sub_stop) { return None; }
                self.sub_busy = false;
                let request=self.sub_request.take();
                if job.load(Ordering::Relaxed) {
                    self.sub_note=("Распознавание остановлено.".into(),false);
                    return None;
                }
                let Some(request)=request.filter(|r|r.current(&self.e)) else {
                    self.sub_note=("Исходник, дорожка, отрезок или субтитры изменились. Результат не применён.".into(),true);
                    return None;
                };
                let origin=request.origin;
                match r {
                    Err(e) => self.sub_note = (format!("Не получилось: {e}."), true),
                    Ok(words) if find_only => {
                        self.censor_matches = None;
                        let empty = words.is_empty();
                        if !empty && self.e.subs.is_empty() {
                            self.e.words = words;
                            self.e.speech_origin = Some(origin);
                            self.censor_words = None;
                        } else {
                            self.censor_words = Some((origin, words));
                        }
                        self.sub_note = (if empty {
                            "В выбранном отрезке не удалось распознать речь.".into()
                        } else { String::new() }, false);
                    }
                    Ok(words) => {
                        self.censor_matches = None;
                        self.censor_words = None;
                        self.e.words = words;
                        self.e.speech_origin = Some(origin);
                        if self.e.words.is_empty() {
                            self.sub_note = ("Речи в этом отрезке не нашлось. Прежние фразы сохранены.".into(), false);
                        } else {
                            self.rechunk();
                        }
                    }
                }
                self.restore_caption_marks();
                None
            }
            _ => None,
        }
    }

    /// The queue has already performed the single catalog write off the UI
    /// thread. Never retry that write here or duplicate a committed clip.
    pub(crate) fn finish_publication(&mut self, result: Result<RenderedClip, String>, error: Option<std::io::Error>) -> Notice {
        self.finish_export_with(result, |_,clip| match error {
            Some(e)=>Err(e),
            None=>Ok(clip),
        })
    }

    #[cfg(test)]
    pub(crate) fn finish_export(&mut self, result: Result<RenderedClip, String>) -> Notice {
        self.finish_export_with(result, |store, clip| store.lock().unwrap().add_clip_checked(clip))
    }

    fn finish_export_with(
        &mut self,
        result: Result<RenderedClip, String>,
        commit: impl FnOnce(&Shared, Clip) -> std::io::Result<Clip>,
    ) -> Notice {
        self.exporting = None;
        match result {
            Ok(RenderedClip {clip, has_recovery_record, description_warning}) => {
                let tab = crate::app::TABS[crate::app::library_tab(clip.home())];
                let id = self.export_id.clone();
                let mine = self.clip.as_ref().is_some_and(|clip| clip.id == id);
                let file = clip.files.first().cloned();
                let c = match commit(&self.store, clip) {
                    Ok(saved) => saved,
                    Err(err) => {
                        self.eng.exports.publication_issue();
                        if mine { self.saved_ok = false; }
                        let recovery = if has_recovery_record {
                            "Запись восстановления есть; при следующем запуске FastClipper попробует добавить клип."
                        } else {
                            "Автоматическое восстановление не подтверждено. Нажми «В папке» рядом с экспортом."
                        };
                        let detail = format!("Файл создан, но запись в библиотеку не подтверждена. Правки не удалены. {recovery} {}", store::disk_hint(&err));
                        self.export_error = Some(ExportProblem {
                            clip_id: id, detail: detail.clone(), pending_output: file, registration_failed: true,
                        });
                        return Notice::Warning(detail);
                    }
                };
                // Publication changes the output, not the baseline of the source.
                // Keep one editable draft per source. Never erase a project, or
                // put an older queued edit back over a more recent one.
                let current = if mine {
                    self.last_saved = c.files.first().cloned();
                    self.remember_draft(true);
                    self.saved_ok = self.draft_last == self.export_stamp;
                    self.saved_ok
                } else {
                    self.drafts.get(&id).is_none_or(|draft|
                        draft_stamp(&draft.edit, &draft.desc) == self.export_stamp)
                };
                if current { self.saved_ids.insert(id.clone()); }
                else { self.saved_ids.remove(&id); }
                if self.export_error.as_ref().is_some_and(|e| e.clip_id==id) {
                    self.export_error=None;
                }
                self.eng.review_new(&c);
                if self.draft_retry.contains(&id) {
                    return Notice::Warning(format!("Видео в «{tab}» → «Готовые». Не удалось записать проект. {}", self.keys.hint(KeyAction::Save, "Сохрани правки перед выходом")));
                }
                if let Some(warning) = description_warning {
                    self.eng.exports.publication_issue();
                    Notice::Warning(format!("Клип в библиотеке, но отдельный файл описания не записан. {warning}"))
                } else {
                    Notice::Success(format!("Клип сохранён в «{tab}» → «Готовые»."))
                }
            }
            Err(e) if e == "остановлено" => Notice::Warning("Сохранение остановлено. Правки остались в редакторе.".into()),
            Err(e) => {
                self.export_error = Some(ExportProblem {
                    clip_id: self.export_id.clone(), detail: e.clone(), pending_output: None, registration_failed: false,
                });
                Notice::Error(format!("Клип не сохранился: {e}"))
            }
        }
    }

    fn rechunk(&mut self) {
        let words=self.verified_words();
        if words.is_empty() {
            return;
        }
        self.e.subs = subs::chunk(words, self.sub_per + 1);
        // фраза не висит дольше самого ролика: последней добавляется полсекунды показа, и она выходила за конец
        let end = self.e.dur;
        if end > 0.5 {
            for ph in self.e.subs.iter_mut() {
                ph.t1 = ph.t1.min(end).max(ph.t0 + 0.1);
            }
        }
        self.sub_sel = None;
        self.sub_note = (format!("Готово: {} фраз.", self.e.subs.len()), false);
    }

    // ---------- кадр ----------

    fn pull_frame(&mut self) {
        self.banner_hold();
        self.media_tick();
        let mut fresh = self.player.poll().map(|f| {
            self.frame_raw = Some((f.w, f.h, f.rgb.clone()));
            f
        });
        // на паузе передвинули ползунок цвета или кожи: тот же кадр заново
        let now_look = (self.e.look.clone(), self.e.skin_rect());
        if fresh.is_none() && now_look != self.look_seen {
            if let Some((w, h, rgb)) = self.frame_raw.clone() {
                fresh = Some(crate::player::Frame { generation: 0, pos: 0.0, w, h, rgb });
            }
        }
        self.look_seen = now_look;
        if let Some(mut f) = fresh {
            // цвет и кожа видны сразу: кадр правится до того, как попасть на экран
            if self.e.look.color_on() || (self.e.look.skin && self.e.look.skin_k > 0) {
                let r = self.e.skin_rect();
                self.e.look.apply_rgb(f.w, f.h, &mut f.rgb, Some(r));
            }
            let ci = ColorImage::from_rgb([f.w, f.h], &f.rgb);
            match &mut self.frame_tex {
                Some(t) if t.size() == [f.w, f.h] => t.set(ci, TextureOptions::LINEAR),
                _ => self.frame_tex = Some(self.ctx.load_texture("frame", ci, TextureOptions::LINEAR)),
            }
            self.frame_img = Some((f.w, f.h, f.rgb));
            self.studio.preview.invalidate();
            self.blur_preview.invalidate();
            for backdrop in &mut self.frame_blurs { backdrop.invalidate(); }
        }
        if self.player.ended {
            self.player.ended = false;
            self.seek_preview(self.e.a);
        }
        // СДВГ-видео идёт по часам клипа: раньше здесь стоял один неподвижный кадр футажа
        if !self.e.has_sdvg() || self.e.stock.is_none() {
            self.stock_play.reset();
        } else {
            if let Some(path) = self.e.stock.clone()
                && let Some(duration) = self.previews.duration(&path) {
                let t = (self.player.now_pos() - self.e.a).max(0.0);
                if let Some(f) = self.stock_play.update(&path, self.e.stock_size, duration, t, self.e.span() - t, self.player.playing, self.e.speed) {
                    let ci = ColorImage::from_rgb([f.w, f.h], &f.rgb);
                    match &mut self.stock_tex {
                        Some(tx) if tx.size() == [f.w, f.h] => tx.set(ci, TextureOptions::LINEAR),
                        _ => self.stock_tex = Some(self.ctx.load_texture("stock", ci, TextureOptions::LINEAR)),
                    }
                    self.stock_img = Some((f.w, f.h, f.rgb));
                    self.studio.preview.invalidate();
                    self.blur_preview.invalidate();
                }
                if self.stock_play.waiting() {
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(40));
                }
            }
        }
    }

    /// Размытая копия кадра нужна для «С фоном», свободных рамок и баннеров с размытием фона.
    fn need_blur(&self) -> bool {
        matches!(self.e.mode.as_str(),"fit"|"wide") || self.e.frame_shape(0) != FrameShape::Rect
            || (self.e.mode == "split" && self.e.rects.iter().any(|r| r.free || r.shape != FrameShape::Rect))
            || self.e.banners.iter().any(|b| b.pause && b.blur)
    }

    fn make_blur(&mut self) {
        self.blur_preview.invalidate();
        for backdrop in &mut self.frame_blurs { backdrop.invalidate(); }
    }

    // ---------- экран ----------

    pub fn show(&mut self, ui: &mut Ui, p: &Pal, source_dialog: bool) {
        // egui removes text focus at the beginning of the Escape frame.
        // Consume that key once so it cannot also close the surrounding view.
        if self.screen.text_focus.take().is_some_and(|id|ui.memory(|m|m.had_focus_last_frame(id)))
            && !egui::Popup::is_any_open(ui.ctx())
        {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        self.show_inner(ui,p,source_dialog);
        if ui.ctx().text_edit_focused() {self.screen.text_focus=ui.memory(|m|m.focused());}
    }

    fn show_inner(&mut self, ui: &mut Ui, p: &Pal, source_dialog: bool) {
        if let Some(error)=self.player.play_error.take(){self.say(error);}
        if !self.audition_active(){self.audio_ab=None;}
        if self.audio_ab.is_some(){ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));}
        if self.timeline_tools.open.is_none() && self.picking_bg.is_some() && (self.picking_bg != self.sel_banner() || self.tool != 3
            || self.watching() || ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            || ui.input(|input| input.pointer.secondary_clicked())) {
            self.picking_bg = None;
        }
        self.ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        if now - self.assets_at > 3.0 {
            self.assets_at = now;
            self.refresh_assets();
        }
        self.poll_cam();
        self.poll_camera_motion();
        self.poll_speech_trim();
        self.poll_pause_search();
        self.poll_duplicate_review();
        self.poll_auto_blur();
        self.poll_studio();
        self.poll_director();
        self.poll_asset_previews();
        if self.board.is_some() {
            if source_dialog && let Some(board)=&mut self.board { board.suspend(); }
            ui.add_enabled_ui(!source_dialog,|ui|self.show_board(ui,p));
            return;
        }
        self.pull_frame();
        self.sync_scene(self.player.now_pos());
        if self.player.pending_frame() { self.ctx.request_repaint_after(std::time::Duration::from_millis(16)); }
        if self.player.playing {
            ui.ctx().request_repaint();
        }
        if self.e.path.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                w::title(ui, p, "Открой клип двойным нажатием в «Клипах» или «Видео»", w::T_TITLE);
                ui.add_space(6.0);
                w::label(ui, p, "Или дважды кликни по клипу в списке.", w::T_TEXT, true);
            });
            return;
        }
        self.watch_fonts(now);
        self.track_selection.suspended = self.library.open || source_dialog || self.batch.is_some() || self.export_check.is_some();
        if self.full_window() && self.large_preview.is_none() && !self.track_selection.suspended && !ui.ctx().text_edit_focused()
            && !egui::Popup::is_any_open(ui.ctx()) && self.timeline_tools.open.is_none() && !self.director.choosing && !self.director.reporting
            && ui.memory(|m|m.is_above_modal_layer(ui.layer_id()))
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.restore_window();
        }
        if !self.track_selection.suspended {
            if self.timeline_tools.open.is_none() && !ui.ctx().text_edit_focused()
                && self.track_selection.owns_focus(ui)
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.track_selection.clear();
                self.time_sel = None;
                self.e.layer = None;
                self.sub_sel = None;
                ui.ctx().request_repaint();
            }
            if self.timeline_tools.open.is_none() && ((self.tracks_expanded) || self.large_preview.is_some()) && !ui.ctx().egui_wants_keyboard_input()
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                if self.large_preview.is_some() { self.preview_mode(None); }
                else { self.set_tracks_expanded(false); }
            }
            if !self.director.choosing && !self.director.reporting {self.hotkeys(ui);}
        }
        if self.board.is_some() {self.show_board(ui,p);return;}
        if self.preview_only() {
            self.playback_view(ui,p);
            self.track_history(ui);
            if self.draft_at.elapsed().as_millis()>=900 {self.remember_draft(false);}
            return
        }
        let narrow = ui.available_width() < EDITOR_REFLOW_WIDTH;
        if !self.editor_header(ui, p, narrow) { return; }
        if self.director.running() {
            ui.horizontal(|ui|{
                self.director_controls(ui,p,true);
                self.director_status(ui,p);
            });
        } else if !self.director.report.is_empty() {
            ui.horizontal(|ui|{
                if w::button(ui,p,"Отчёт",Kind::Soft).clicked(){self.director.reporting=true;}
                self.director_status(ui,p);
            });
        } else {self.director_status(ui,p);}
        let full = ui.available_rect_before_wrap();
        self.compact_lanes=full.height()<650.;

        if let Some(view) = self.large_preview {
            self.large_editor(ui,p,full,view);
        } else if full.width() < EDITOR_TABBED_WIDTH {
            self.narrow_layout(ui, p, now, full);
        } else if narrow || self.tracks_expanded {
            self.expanded_tracks(ui, p, now, full, narrow);
        } else {
            self.compact_layout(ui, p, now, full);
        }
        if let Some(text)=self.lane_hint.take(){egui::Tooltip::always_open(ui.ctx().clone(),ui.layer_id(),ui.scope_id().with("lane_help"),egui::PopupAnchor::Pointer).show(|ui|{ui.label(text);});}
        ui.allocate_rect(full, Sense::hover());
        self.director_dialog(ui,p);
        let selecting = self.library.open && !self.library.busy();
        self.library.show(ui.ctx(), p);
        if selecting && self.library.busy() {
            self.bn_library = Some(self.banner_settings());
        }
        self.track_history(ui);
        if self.draft_at.elapsed().as_millis() >= 900 {
            self.remember_draft(false);
        }
    }

    fn compact_layout(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect) {
        let mut frame=ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("classic_editor"))
            .max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        let vertical=full.width()>=1010. && full.height()>=395.;
        let show_director=!vertical && frame.available_width()>=w::seg_width(&frame,TOOLS)+160. && self.exporting.is_none() && !self.director.running();
        let mut body=full;
        if vertical {
            let width=if full.width()>1260. {92.} else {82.};
            let bounds=Rect::from_min_size(full.min,vec2(width,full.height()));
            let mut rail=frame.new_child(egui::UiBuilder::new().max_rect(bounds).layout(egui::Layout::top_down(egui::Align::Min)));
            rail.spacing_mut().item_spacing.y=3.;
            let h=((full.height()-21.)/7.).min(70.).floor();
            if !p.glass {
            let key=rail.scope_id().with("tool_indicator");
            let index=self.tool.min(TOOLS.len()-1) as f32;
            let head=w::glide(&rail,key.with("head"),index,0.135);
            let tail=w::glide(&rail,key.with("tail"),index,0.205);
            let visible=w::glide(&rail,key.with("visible"),f32::from(!self.output_options),0.12);
            let mid=(head+tail)*0.5;
            let y=bounds.top()+h*0.5+mid*(h+3.);
            let stretch=((head-tail).abs()*(h+3.)).min(24.);
            let panel=Rect::from_center_size(pos2(bounds.center().x-3.,y),vec2(width-6.,h));
                rail.painter().rect_filled(panel,10,p.sel.gamma_multiply(visible));
                rail.painter().rect_filled(Rect::from_center_size(pos2(bounds.left()+1.5,y),vec2(3.,22.+stretch)),2,p.accent.gamma_multiply(visible));
            }
            for (i,&label) in TOOLS.iter().enumerate(){
                let (r,resp)=rail.allocate_exact_size(vec2(width-6.,h),egui::Sense::click());
                let active=self.tool==i && !self.output_options;
                resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),active,label));
                if p.glass {
                    let (at,color)=w::glass_nav(&rail,p,r,&resp,active);
                    let glyph=w::icon_for(label).unwrap_or('\u{e3b4}');
                    w::icon_hover_for(&rail,at-vec2(0.,8.5),glyph,21.,color,resp.id,resp.enabled() && (resp.hovered() || resp.has_focus()));
                    w::icon_label(rail.painter(),at+vec2(0.,12.5),egui::Align2::CENTER_CENTER,if i==4{"Фон"}else{label},w::fb(12.),color);
                }else{
                let k=w::glide(&rail,resp.id.with("tool"),f32::from(resp.hovered()||resp.has_focus()),0.12);
                let paint=rail.painter();
                let down=w::press_depth(&rail,&resp);
                if !active && k>0. {paint.rect_filled(r.shrink(down),10,p.soft_hover.gamma_multiply(k*0.67));}
                let color=if active||k>0. {p.text} else {p.muted};
                let glyph=w::icon_for(label).unwrap_or('\u{e3b4}');
                w::icon_hover_for(&rail,r.center()-vec2(0.,9.),glyph,21.+1.8*k-2.5*down,color,resp.id,resp.enabled() && (resp.hovered() || resp.has_focus()));
                w::icon_label(paint,r.center()+vec2(0.,13.),egui::Align2::CENTER_CENTER,if i==4{"Фон"}else{label},w::fb(12.),color);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label).clicked(){self.set_tool(i,now);}
            }
            if !p.glass {rail.painter().line_segment([bounds.right_top(),bounds.right_bottom()],egui::Stroke::new(1.,p.border));}
            body.min.x+=width+12.;
        } else {
            if show_director {
                frame.horizontal(|ui|{
                    self.classic_tool_strip(ui,p,now);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|self.director_controls(ui,p,false));
                });
            } else {
                self.classic_tool_strip(&mut frame,p,now);
            }
            frame.add_space(5.);
            body=frame.available_rect_before_wrap().intersect(full);
        }
        let (ow,oh)=self.e.out_size();
        let [source,result,tools]=self.columns(&frame,p,body,ow>=oh);
        let draw_child=|frame:&mut Ui,name:&str,area:Rect|{
            let mut child=frame.new_child(egui::UiBuilder::new().scope_id(frame.scope_id().with(name))
                .max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(area.intersect(frame.clip_rect()));
            child
        };
        let stage=source.union(result);
        let width=stage.width();
        let summary=self.time_summary_height(&frame,p);
        let gap=if stage.height()<480. {4.} else {6.};
        let track_h=tracks::visible_lane_height(stage.height(), self.line_h(), !self.e.subs.is_empty());
        let combined=width>=720. && self.timeline_zoom<=1.001 && !self.audition_active();
        let rows=if combined {1.} else {2.};
        let budget=track_h+rows*w::CTL_H+summary+gap*7.+if self.timeline_zoom>1.001 {w::CTL_H}else{0.};
        let monitor=(stage.height()-budget-w::CTL_H).max(78.);
        let mut input=draw_child(&mut frame,"source",source);
        let mut output=draw_child(&mut frame,"result",result);
        for (ui,title,index) in [(&mut input,"Исходник",0usize),(&mut output,"Что получится",1usize)] {
            if self.hidden(index){continue}
            ui.spacing_mut().item_spacing.y=gap;
            ui.horizontal(|ui|{
                w::title(ui,p,title,w::T_HEAD);
                if index==0 && !show_director && !self.output_options && self.exporting.is_none() && !self.director.running() {self.director_controls(ui,p,false);}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if expand_monitor(ui,p,index==0).clicked(){self.preview_mode(Some(index));}
                });
            });
        }
        let y=input.next_widget_position().y.max(output.next_widget_position().y);
        input.add_space((y-input.next_widget_position().y).max(0.));
        output.add_space((y-output.next_widget_position().y).max(0.));
        let monitor=self.monitor_height(&frame,p,stage,y,monitor);
        if !self.hidden(0){ self.source_cell(&mut input,p,source.width(),monitor); }
        if !self.hidden(1){ self.result_cell(&mut output,p,result.width(),monitor,true); }
        let top=y+monitor+gap;
        let lanes=Rect::from_min_max(pos2(stage.left(),top),stage.max);
        let mut timeline=draw_child(&mut frame,"timeline",lanes);
        let old_sel=self.time_sel;
        egui::ScrollArea::vertical().id_salt("edvid").auto_shrink([false,false]).show(&mut timeline,|ui|{
            ui.set_width(width-10.);
            ui.spacing_mut().item_spacing.y=gap;
            self.studio_tracks(ui,p,track_h,gap,summary,combined);
        });
        if old_sel!=self.time_sel && self.time_sel.is_some(){self.output_options=false;}
        let mut tool=draw_child(&mut frame,"tool",tools);
        let mut page=usize::from(self.output_options);
        if w::seg_fit(&mut tool,p,"inspector_section",&["Параметры","Описание и экспорт"],&mut page) {
            self.output_options=page==1;
        }
        tool.add_space(4.);
        let section=if self.output_options {TOOLS.len()}else{self.tool};
        let phase=w::glide(&tool,tool.scope_id().with("inspector_motion"),section as f32,0.175);
        let fade=(phase-section as f32).abs().min(1.);
        tool.multiply_opacity(1.-0.16*fade);
        frame_ui::scroll_hint(&mut tool);
        egui::ScrollArea::vertical().id_salt(("edtool",self.tool,self.time_sel.is_some(),self.output_options))
            .auto_shrink([false,false]).show(&mut tool,|ui|w::glass_group(ui,p,w::panel(p),|ui|{
                ui.set_width((tools.width()-34.).max(200.));
                if self.output_options {self.output_controls_inner(ui,p,!show_director);}
                else {self.editor_tool(ui,p);}
            }));
    }

    fn studio_tracks(&mut self,ui:&mut Ui,p:&Pal,track_h:f32,gap:f32,summary:f32,combined:bool) {
        let width=ui.available_width();
        if self.line_h()<=track_h {
            self.timeline_panel(ui,p,width);
        } else {
            // Reserve the header outside the scroll area so both ruler and
            // trim handles stay in the same place with a large track stack.
            let lane_width=(width-12.).max(40.);
            let area=Rect::from_min_size(ui.cursor().min,vec2(lane_width,tracks::RULER_HEIGHT));
            let x=(area.left()+self.timeline_layout_gutter()).min(area.right()-24.);
            let header=Rect::from_min_max(pos2(x,area.top()),area.max);
            let mut ruler=ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("classic_pinned_ruler")).max_rect(header));
            ruler.set_clip_rect(header.intersect(ui.clip_rect()));
            let (_,response)=ruler.allocate_exact_size(header.size(),Sense::click_and_drag());
            ui.painter_at(area).text(pos2(area.left()+4.,area.top()+4.),Align2::LEFT_TOP,"Дорожки",w::f(11.),p.text);
            ui.advance_cursor_after_rect(area);
            egui::ScrollArea::vertical().id_salt("classic_lanes").max_height((track_h-tracks::RULER_HEIGHT-gap).max(25.))
                .auto_shrink([false,false]).show(ui,|ui|{
                    self.timeline_panel_with_ruler(ui,p,lane_width,Some(tracks::PinnedRuler{ui:&mut ruler,response}));
                });
        }
        self.timeline_pan(ui,p,width,false);
        self.video_transport_row(ui,p,width,combined);
        if !combined {self.video_actions(ui,p,width,summary);}
        else if summary>0. {self.time_summary(ui,p,width,summary);}
    }

    fn editor_header(&mut self, ui: &mut Ui, p: &Pal, narrow: bool) -> bool {
        let title = self.clip.as_ref().map(|clip| {
            if clip.login.trim().is_empty() {
                clip.title.clone()
            } else {
                format!("{} · {}", clip.login, clip.title)
            }
        }).unwrap_or_default();
        if self.queue.len() > 1 && !self.library.open && !ui.ctx().egui_wants_keyboard_input()
            && let Some(pos) = self.queue_pos()
        {
            let n = self.queue.len();
            let to = ui.input(|i| {
                if i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft) { Some((pos+n-1)%n) }
                else if i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight) { Some((pos+1)%n) }
                else { None }
            });
            if let Some(to) = to {
                self.queue_go(to);
                return false;
            }
        }
        let title_row = |ui: &mut Ui| {
            ui.add(egui::Label::new(egui::RichText::new(title.as_str()).font(w::fb(w::T_HEAD)).color(p.text)).truncate())
                .on_hover_text(&title);
        };
        if narrow {
            title_row(ui);
            ui.horizontal_wrapped(|ui| self.editor_header_actions(ui, p, true));
        } else {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.editor_header_actions(ui, p, narrow);
                ui.add_space(w::GAP_S);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), title_row);
            });
        }
        if let Some(job) = self.exporting.clone().or_else(||self.clip.as_ref().and_then(|c|self.eng.exports.progress_for(&c.id))) {
            let other = self.exporting.is_some() && self.clip.as_ref().is_none_or(|clip| clip.id != self.export_id);
            if other { w::wrap(ui,p,"Идёт экспорт другого клипа",w::T_HINT,true); }
            Self::export_status(ui,p,job.snapshot());
        } else if let Some(problem)=&self.export_error
            && self.clip.as_ref().is_some_and(|c| c.id == problem.clip_id)
        {
            let color = if problem.registration_failed { p.text } else { p.danger };
            ui.add(egui::Label::new(egui::RichText::new(format!("{}: {}", problem.title(), problem.detail))
                .font(w::f(w::T_HINT)).color(color)).wrap());
            ui.horizontal_wrapped(|ui| {
                let (copy, queued) = w::clipboard_button(ui,p,"Скопировать диагностику",true,false,
                    || crate::diagnostics::recent().ok());
                if queued { self.say("Диагностика скопирована."); }
                else if copy.clicked() { self.say("Не удалось прочитать файл диагностики."); }
                if w::button(ui,p,"Скрыть ошибку",Kind::Soft).clicked() {
                    self.export_error=None;
                }
            });
        }
        if self.exporting.is_none() && let Some(notice)=crate::ff::editor_gpu_notice() {
            ui.horizontal_wrapped(|ui|{
                w::label(ui,p,notice,w::T_HINT,true);
                if ui.link("Настройки ускорения").on_hover_text("Показать настройки видеокарты и совместимого FFmpeg").clicked() {
                    crate::app::request_gpu_settings(ui.ctx());
                }
            });
        }
        ui.add_space(w::GAP_XS);
        true
    }

    fn exported_file(&self) -> Option<&str> {
        let clip = self.clip.as_ref()?;
        if let Some(problem) = self.export_error.as_ref().filter(|e| e.clip_id == clip.id) {
            return problem.pending_output.as_deref();
        }
        self.last_saved.as_deref().or_else(|| {
            clip.edited().then(|| clip.files.first().map(String::as_str)).flatten()
        })
    }

    fn editor_header_actions(&mut self, ui: &mut Ui, p: &Pal, narrow: bool) {
        self.screen_selector(ui,p);
        if let Some(job) = &self.exporting {
            let state = job.snapshot();
            if state.stopping || state.stage == crate::export_progress::Stage::Publish {
                w::label(ui,p,if state.stopping {"Останавливаю…"} else {"Завершаю…"},w::T_HINT,true);
            } else if w::button(ui,p,"Остановить экспорт",Kind::Danger)
                .on_hover_text("Исходное видео и правки останутся.").clicked()
            {
                job.cancel();
            }
        } else {
            let folder = self.store.lock().unwrap().cfg.edited_root();
            let label = format!("Экспорт {}", self.e.output.format.extension().to_ascii_uppercase());
            let picker = |ui: &mut Ui, current: &mut store::ExportFormat| {
                let (slot, arrow) = ui.allocate_exact_size(vec2(w::CTL_H, w::CTL_H), egui::Sense::click());
                w::paint_named_button_frame(ui, p, slot, &arrow, "Формат файла", Kind::Soft, true);
                let arrow = arrow.on_hover_text("Формат файла");
                crate::selftest::track_format_picker(ui.ctx(),arrow.rect.center());
                let popup=egui::Popup::menu(&arrow).id(egui::Id::unique("export_container_picker"))
                    .align(egui::RectAlign::BOTTOM_END).gap(5.).width(156.)
                    .frame(egui::Frame::popup(ui.style()).fill(p.card).inner_margin(6).corner_radius(12));
                let c = w::painted_rect(ui, p, &arrow, slot).center();
                let points = if p.glass {
                    let t = w::glass_progress(ui, arrow.id.with("format-chevron"), popup.is_open());
                    let turn = egui::emath::Rot2::from_angle(std::f32::consts::PI * t);
                    editor_chevron(ui, &arrow, 4.6, 2.3).map(|v| c + turn * v)
                } else {
                    let y=2.5-5.*w::glide(ui,arrow.id.with("menu"),f32::from(popup.is_open()),0.13);
                    editor_chevron(ui, &arrow, 5., y).map(|v| c + v)
                };
                ui.painter().add(egui::Shape::line(points.to_vec(),egui::Stroke::new(1.7,p.text)));
                popup.show(|ui| {
                    ui.set_width(144.);
                    ui.spacing_mut().item_spacing.y=2.;
                    for format in store::ExportFormat::ALL {
                        let label=format.extension().to_ascii_uppercase();
                        let selected=*current==format;
                        let (r,response)=ui.allocate_exact_size(vec2(144.,34.),egui::Sense::click());
                        response.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,response.enabled(),selected,&label));
                        let hover=response.hovered()||response.has_focus();
                        let (center, ink) = if p.glass {
                            w::glass_nav(ui,p,r,&response,selected)
                        } else {
                            if selected || hover {ui.painter().rect_filled(r,7,if hover {p.soft_hover}else{p.sel});}
                            (r.center(),p.text)
                        };
                        let row = r.translate(center - r.center());
                        w::icon_label(ui.painter(),row.left_center()+vec2(12.,0.),egui::Align2::LEFT_CENTER,&label,w::fb(w::T_TEXT),ink);
                        if selected {
                            // This check reports the current format. It never previews a click.
                            w::icon_hover_for(ui,row.right_center()-vec2(18.,0.),'\u{e182}',17.,p.text,response.id,false);
                        }
                        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked(){
                            *current=format;
                            ui.close();
                        }
                    }
                });
            };
            if !narrow { picker(ui, &mut self.e.output.format); }
            if w::button(ui,p,&label,Kind::Accent)
                .on_hover_text(format!("{}\n{}\nПапка экспорта · {}",self.keys.hint(KeyAction::Export,"Настроить экспорт"),self.keys.hint(KeyAction::Queue,"В очередь"),folder.display())).clicked()
            {
                self.export();
            }
            if narrow { picker(ui, &mut self.e.output.format); }
            if self.exporting.is_none() && let Some(file) = self.exported_file()
                && w::button(ui,p,"В папке",Kind::Soft)
                    .on_hover_text(format!("Показать готовый клип в Проводнике\n{file}")).clicked()
            {
                if Path::new(file).is_file() {
                    crate::app::reveal(file);
                } else {
                    self.say("Файл не найден. Возможно, его переместили или удалили.");
                }
            }
        }
        match Self::history_buttons(ui,p,&self.keys,!self.undo.is_empty() || self.dirty,!self.redo.is_empty()) {
            Some(KeyAction::Undo) => self.undo_step(),
            Some(KeyAction::Redo) => self.redo_step(),
            _ => {}
        }
    }

    fn history_buttons(ui:&mut Ui,p:&Pal,keys:&crate::bindings::Bindings,undo:bool,redo:bool)->Option<KeyAction> {
        let width=2.*(w::CTL_H+4.)+ui.spacing().item_spacing.x;
        ui.allocate_ui_with_layout(vec2(width,w::CTL_H),egui::Layout::left_to_right(egui::Align::Center),|ui| {
            let back=w::button_dim(ui,p,"Отменить",Kind::Soft,undo,true)
                .on_hover_text(keys.hint(KeyAction::Undo,"Отменить последнее действие"));
            let forward=w::button_dim(ui,p,"Вернуть",Kind::Soft,redo,true)
                .on_hover_text(keys.hint(KeyAction::Redo,"Вернуть отменённое действие"));
            if back.clicked() && undo {Some(KeyAction::Undo)}
            else if forward.clicked() && redo {Some(KeyAction::Redo)}
            else {None}
        }).inner
    }

    fn narrow_layout(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect) {
        let mut frame = ui.new_child(egui::UiBuilder::new().id_salt("narrow_editor")
            .max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        w::seg_padded(&mut frame,p,"narrow_pages",&["Монтаж","Инструменты","Результат"],&mut self.narrow_page,7.);
        frame.add_space(w::GAP_XS);
        let page=self.narrow_page;
        if page==0 {
            // At high zoom the timeline fills the scroll area. Playback and trim
            // buttons must remain reachable without scrolling past its tracks.
            let width=frame.available_width();
            self.video_transport(&mut frame,p,width);
            frame.add_space(w::GAP_XS);
        }
        let selection = self.time_sel;
        let width = frame.available_width();
        let pan_h = if self.timeline_zoom > 1.001 { w::CTL_H } else { 0.0 };
        let action_h = if width < 270.0 && self.audition_active() { w::CTL_H * 2.0 } else { w::CTL_H };
        // At very high zoom or with many lanes, keep both action rows above
        // the scroll area instead of making them follow the entire track stack.
        let pinned = page == 0 && frame.available_height() < self.line_h() + pan_h + action_h + 18.0;
        if pinned {
            self.video_actions(&mut frame,p,width,0.0);
            frame.add_space(w::GAP_XS);
        }
        let height = frame.available_height();
        frame_ui::scroll_hint(&mut frame);
        egui::ScrollArea::vertical().id_salt(("narrow_editor_page",page)).auto_shrink([false,false]).show(&mut frame,|ui|{
            let width=ui.available_width();
            match page {
                0 => {
                    if pinned || height < self.line_h()+150.0 {
                        // The fixed transport and early ruler keep editing reachable
                        // before the source preview in a short viewport.
                        self.timeline_panel(ui,p,width);
                        self.timeline_pan(ui,p,width,false);
                        let summary_h=self.time_summary_height(ui,p);
                        if pinned { if summary_h>0. {self.time_summary(ui,p,width,summary_h);} }
                        else { self.video_actions(ui,p,width,summary_h); }
                        let preview_h=(height*0.45).clamp(72.,150.);
                        self.source_cell(ui,p,width,preview_h);
                    } else {
                        self.video_col(ui,p,width,height,false);
                    }
                    if self.time_sel.is_some() && self.time_sel != selection {
                        self.narrow_page=1;
                    }
                }
                1 => {
                    // Frame editing may need both input handles and the final composition.
                    let mut view=self.narrow_tool_view.filter(|(tool,_)| *tool==self.tool)
                        .map_or(usize::from(self.tool!=0),|(_,view)| view);
                    if w::seg_padded(ui,p,"narrow_tool_preview",&["Исходный кадр","Итоговый кадр"],&mut view,7.) {
                        self.narrow_tool_view=Some((self.tool,view));
                        self.preview_mode(None);
                    }
                    let fit=(height*0.37).clamp(105.,230.);
                    if view == 0 { self.source_cell(ui,p,width,fit); }
                    else { self.result_cell(ui,p,width,fit,true); }
                    self.tool_panel(ui,p,(width-24.).max(0.),now);
                }
                _ => {
                    w::title(ui,p,"Что получится",w::T_HEAD);
                    self.result_cell(ui,p,width,(height*0.56).clamp(140.,370.),true);
                    self.output_controls(ui,p);
                }
            }
        });
    }

    fn classic_tool_strip(&mut self,ui:&mut Ui,p:&Pal,now:f64) {
        let mut selected=if self.output_options {TOOLS.len()} else {self.tool};
        w::editor_tools_hover(ui,|ui|{
            let padding=(12.+(ui.available_width()-w::seg_width(ui,TOOLS))/(2*TOOLS.len()) as f32).clamp(4.,12.);
            let short=["Рамки","Надписи","Субтитры","Медиа","Фон","Картинка","Размытие"];
            let labels=if ui.available_width()<w::seg_width(ui,TOOLS)-16.*TOOLS.len() as f32 {&short[..]} else {TOOLS};
            let changed=w::seg_stationary(ui,p,"tools",labels,&mut selected,padding);
            if changed && selected<TOOLS.len() {self.set_tool(selected,now);}
        });
    }

    fn set_tracks_expanded(&mut self, expanded: bool) {
        self.tracks_expanded = expanded;
        self.blur_drag = None;
        if expanded && self.tool == BLUR_TOOL { self.tracks_preview = 1; }
        self.grab = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        self.line_drag = None;
        self.scrub = None;
        if expanded && self.tracks_preview == 0 {
            self.banner_previews.clear();
        }
    }

    fn editor_tool(&mut self, ui: &mut Ui, p: &Pal) {
        self.register_tool(ui);
        if self.time_sel.is_some() {
            self.tool_time(ui, p);
            return;
        }
        match self.tool {
            0 => self.tool_rects(ui, p),
            1 => self.tool_texts(ui, p),
            2 => self.tool_subs(ui, p),
            3 => self.tool_banner(ui, p),
            4 => self.tool_sdvg(ui, p),
            BLUR_TOOL => self.tool_blurs(ui, p),
            _ => self.tool_look(ui, p),
        }
    }

    fn preview_mode(&mut self, view: Option<usize>) {
        self.large_preview = view;
        self.grab = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        self.blur_drag = None;
        self.scrub = None;
        self.line_drag = None;
        self.ctx.request_repaint();
    }

    fn enlarge_button(&mut self, ui: &mut Ui, p: &Pal, view: usize) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::button(ui, p, "Увеличить превью", Kind::Soft)
                .on_hover_text("Открыть большой кадр с инструментами справа. Esc вернёт к дорожкам.")
                .clicked() {
                self.preview_mode(Some(view));
            }
        });
    }

    fn tool_panel(&mut self, ui: &mut Ui, p: &Pal, inner: f32, now: f64) {
        w::glass_group(ui,p,w::panel(p),|ui| {
            ui.set_width(inner);
            if self.time_sel.is_none() {
                ui.horizontal(|ui| {
                    w::form_label(ui, p, "Инструмент", TOOL_LABEL, true);
                    egui::ComboBox::from_id_salt("expanded_tool").selected_text(TOOLS[self.tool]).width(165.0).show_combo(ui, |ui| {
                        for (index, label) in TOOLS.iter().enumerate() {
                            if ui.fc_choice(self.tool == index, *label).clicked() {
                                self.set_tool(index, now);
                                if index==BLUR_TOOL { self.tracks_preview=1; }
                                if self.large_preview.is_some() {
                                    self.preview_mode(Some(usize::from(index != 0)));
                                }
                            }
                        }
                    });
                });
                ui.add_space(w::GAP_XS);
            }
            self.editor_tool(ui, p);
        });
    }

    /// Превью меняет размер без смены клипа, масштаба дорожек и позиции просмотра.
    fn large_editor(&mut self, ui: &mut Ui, p: &Pal, full: Rect, mut view: usize) {
        let spacious=full.width()>=EDITOR_REFLOW_WIDTH;
        let w = if spacious { (full.width() * 0.34).clamp(320., 390.) } else {0.};
        let side = Rect::from_min_max(pos2(full.right() - w, full.top()), full.max);
        let main = if spacious { Rect::from_min_max(full.min, pos2(side.left() - 12., full.bottom())) } else {full};
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut screen = ui.new_child(egui::UiBuilder::new().id_salt("big_preview").max_rect(main).layout(layout));
        screen.set_clip_rect(main.intersect(ui.clip_rect()));
        screen.horizontal(|ui| {
            if w::seg(ui, p, "big_view", &["Исходник", "Результат"], &mut view) {
                self.preview_mode(Some(view));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, "К дорожкам", Kind::Soft).on_hover_text("Вернуться в редактор · Esc").clicked() {
                    self.preview_mode(None);
                }
            });
        });
        let height = (screen.available_height() - w::CTL_H - screen.spacing().item_spacing.y).max(80.);
        if view == 0 {
            self.source_cell(&mut screen, p, main.width(), height);
        } else {
            self.result_cell(&mut screen, p, main.width(), height, true);
        }
        screen.horizontal(|ui| {
            let play = if self.watching() { "Пауза" } else { "Смотреть" };
            if w::button_sized(ui,p,play,Kind::Accent,110.).on_hover_text(self.keys.hint(KeyAction::Play,"Смотреть или приостановить")).clicked() {
                self.toggle_play();
            }
            let length = self.timeline_length();
            let mut pos = self.timeline_position();
            let clock = format!("{}  /  {}", t_fmt(pos), t_fmt(length));
            let clock_width = ui.painter().layout_no_wrap(clock.clone(), w::fb(w::T_HINT), p.text).size().x;
            ui.spacing_mut().slider_width = (ui.available_width() - clock_width - 16.).max(60.);
            let seek = crate::w::number(ui,egui::Slider::new(&mut pos, 0.0..=length).show_value(false).smart_aim(false));
            if seek.changed() || seek.drag_stopped() {
                let t = source_time(pos, self.e.a, &self.e.pauses()).clamp(0., self.e.dur);
                self.seek_timeline(pos, t, !seek.dragged());
            }
            if !seek.dragged() { self.scrub = None; }
            ui.label(egui::RichText::new(clock).font(w::fb(w::T_HINT)).color(p.text));
        });
        if !spacious { return; }
        let mut tools = ui.new_child(egui::UiBuilder::new().id_salt("big_tools").max_rect(side).layout(layout));
        tools.set_clip_rect(side.intersect(ui.clip_rect()));
        frame_ui::scroll_hint(&mut tools);
        egui::ScrollArea::vertical().id_salt(("big_tool", self.tool, self.time_sel.is_some())).auto_shrink([false,false]).show(&mut tools, |ui| {
            self.tool_panel(ui, p, w - 34., ui.input(|i| i.time));
        });
    }

    fn seek_timeline(&mut self, at: f64, source: f64, released: bool) {
        self.scrub = Some(at);
        self.seek_soft(source, released);
        if !released { return; }
        // При отпускании внутри паузы оставляем на экране выбранный кадр баннера.
        for (i,bn) in self.e.banners.iter().enumerate() {
            if !bn.pause || bn.t >= self.e.span() || self.e.cut_inside(bn.t) { continue; }
            let elapsed = at - self.e.a - bn.t - self.e.shift(i);
            if (0.0..bn.d).contains(&elapsed) {
                self.bn_hold = Some(BannerHold { index:i, elapsed, running_since:None });
                break;
            }
            if (elapsed - bn.d).abs() < 1e-6 { self.last_hold_end = Some(source); }
        }
    }

    fn expanded_tracks(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect, reflow: bool) {
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut frame = ui.new_child(egui::UiBuilder::new().id_salt("expanded_tracks").max_rect(full).layout(layout));
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        let body = frame.available_rect_before_wrap();
        let side_w = (body.width() * 0.33).clamp(340.0, 390.0);
        let show_tools=reflow || self.tracks_sidebar;
        let main_right = if show_tools { body.right() - side_w - w::GAP_M } else { body.right() };
        let main = Rect::from_min_max(body.min, pos2(main_right, body.bottom()));
        let mut editor = frame.new_child(egui::UiBuilder::new().id_salt("expanded_tracks_body").max_rect(main).layout(layout));
        editor.set_clip_rect(main.intersect(frame.clip_rect()));
        egui::ScrollArea::vertical().id_salt("expanded_tracks_scroll").auto_shrink([false, false]).show(&mut editor, |ui| {
            let width = ui.available_width();
            if main.height() < 560.0 { ui.spacing_mut().item_spacing.y=4.0; }
            let summary_h = self.time_summary_height(ui, p);
            let room = main.height() - self.line_h() - summary_h;
            let max_preview = (main.height() * 0.72).max(130.0);
            let preview_h = if let Some(ratio) = self.tracks_preview_ratio {
                (main.height() * ratio).clamp(90.0, max_preview)
            } else {
                let rows = 2.;
                let zoom_row = if self.timeline_zoom > 1.001 { w::CTL_H } else { 0. };
                (main.height() * 0.46).min(room - rows*w::CTL_H - 64. - zoom_row).max(130.0)
            };
            ui.horizontal(|ui| {
                if w::seg(ui, p, "expanded_tracks_preview", &["Исходник", "Результат"], &mut self.tracks_preview) {
                    self.preview_mode(None);
                    self.banner_previews.clear();
                }
                self.enlarge_button(ui, p, self.tracks_preview);
            });
            if self.tracks_preview == 0 {
                self.source_cell(ui, p, width, preview_h);
            } else {
                self.result_cell(ui, p, width, preview_h, true);
            }
            let (grip, resize) = ui.allocate_exact_size(vec2(width, 10.0), Sense::drag());
            ui.painter().rect_filled(Rect::from_center_size(grip.center(), vec2(38.0, 3.0)), 1.5,
                if resize.hovered() || resize.dragged() { p.accent } else { p.border });
            if resize.dragged() {
                let height = (preview_h + resize.drag_delta().y).clamp(90.0, max_preview);
                self.tracks_preview_ratio = Some(height / main.height().max(1.0));
            }
            resize.on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical).on_hover_text("Изменить высоту просмотра");
            let selection = self.time_sel;
            self.timeline_panel(ui, p, width);
            self.timeline_pan(ui, p, width, self.timeline_zoom > 1.001);
            self.video_transport(ui, p, width);
            self.video_actions(ui, p, width, summary_h);
            if self.time_sel.is_some() && self.time_sel != selection {
                self.tracks_sidebar_tab = 0;
            }
        });
        if show_tools {
            let side = Rect::from_min_max(pos2(main_right + w::GAP_M, body.top()), body.max);
            let mut tools = frame.new_child(egui::UiBuilder::new().id_salt("expanded_tracks_sidebar").max_rect(side).layout(layout));
            tools.set_clip_rect(side.intersect(frame.clip_rect()));
            let switched=w::seg(&mut tools,p,"expanded_sidebar_tabs",&["Инструменты","Клип"],&mut self.tracks_sidebar_tab);
            if switched && self.tracks_sidebar_tab==1 {
                self.tracks_preview=1;
            }
            frame_ui::scroll_hint(&mut tools);
            egui::ScrollArea::vertical().id_salt(("expanded_sidebar_scroll",self.tracks_sidebar_tab,self.tool,self.time_sel.is_some())).auto_shrink([false, false]).show(&mut tools, |ui| {
                if self.tracks_sidebar_tab == 0 {
                    let inner = ui.available_width() - 24.0;
                    self.tool_panel(ui, p, inner, now);
                } else {
                    self.output_controls(ui, p);
                }
            });
        }
    }

    /// Колонка ролика: исходник с рамками, шкала времени, просмотр и громкость.
    fn video_col(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32, with_transport: bool) {
        // Сначала резервируем шкалу, транспорт, компактные действия и время.
        // Если высоты мало, уменьшаем отступы, а затем оставляем доступную прокрутку.
        let summary_h = self.time_summary_height(ui, p);
        let zoom = self.timeline_zoom > 1.001;
        let rows = (1 + usize::from(zoom) + usize::from(with_transport)
            + usize::from(width < 270.0 && self.audition_active())) as f32;
        let available = height - self.line_h() - rows * w::CTL_H - summary_h - 2.0;
        let gap = ((available - 100.0) / (rows + 2.0)).clamp(3.0, 8.0).floor();
        ui.spacing_mut().item_spacing.y = gap;
        let vh = (width * 9.0 / 16.0).min(available - (rows + 2.0) * gap).max(104.0);
        self.source_cell(ui, p, width, vh);
        self.timeline_panel(ui, p, width);
        self.timeline_pan(ui, p, width, false);
        if with_transport {self.video_transport(ui,p,width);}
        self.video_actions(ui, p, width, summary_h);
    }

    fn output_length_changed(&self) -> bool {
        let total=self.e.out_dur();
        (self.e.span()-total).abs()>=0.05 || (self.e.dur-total).abs()>=0.05
    }

    fn time_summary_height(&self, ui: &Ui, p: &Pal) -> f32 {
        let extend=self.clip.as_ref().is_some_and(crate::extend::available);
        let moment=self.clip.as_ref().and_then(Clip::moment_label).is_some();
        let changed=self.output_length_changed();
        if !extend && !moment && !changed {return 0.;}
        let line = ui.painter().layout_no_wrap("0:00".into(), w::f(w::T_HINT), p.muted).size().y.ceil();
        let h=if moment && changed && ui.available_width()<460. {line*2.+3.} else {line+2.};
        if extend {h.max(w::CTL_H)} else {h}
    }

    fn source_cell(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32) {
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
        self.source_view(ui, p, rect, &response);
    }

    fn timeline_pan(&mut self, ui: &mut Ui, p: &Pal, width: f32, overview: bool) {
        let zoomed = self.timeline_zoom > 1.001;
        if zoomed || overview {
            let duration = self.timeline_length();
            let limit = duration * (1.0 - 1.0 / self.timeline_zoom);
            ui.horizontal(|ui| {
                let bar_w = (width - w::button_width(ui, "Вся шкала") - ui.spacing().item_spacing.x - 4.0).max(60.0);
                let (bar, pan) = ui.allocate_exact_size(vec2(bar_w, w::CTL_H), Sense::click_and_drag());
                let handle = (bar_w as f64 / self.timeline_zoom).max(24.0).min(bar_w as f64) as f32;
                let travel = (bar_w - handle).max(1.0);
                let center = |t: f64| bar.left() + handle/2.0 + travel * (t / limit.max(0.001)) as f32;
                if zoomed && (pan.is_pointer_button_down_on() || pan.clicked()) {
                    if let Some(pos) = pan.interact_pointer_pos() {
                        let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                        let id = pan.id.with("pan_grab");
                        let offset = ui.ctx().data_mut(|data| {
                            if data.get_temp::<f32>(id).is_none() {
                                let distance = start.x - center(self.timeline_start);
                                data.insert_temp(id, if distance.abs() < handle/2.0 { distance } else { 0.0 });
                            }
                            data.get_temp::<f32>(id).unwrap_or_default()
                        });
                        self.timeline_start = ((pos.x - offset - bar.left() - handle/2.0) / travel).clamp(0.0, 1.0) as f64 * limit;
                    }
                } else {
                    ui.ctx().data_mut(|d| d.remove::<f32>(pan.id.with("pan_grab")));
                }
                if !zoomed && pan.clicked() {
                    if let Some(point) = pan.interact_pointer_pos() {
                        let time = ((point.x - bar.left()) / bar_w).clamp(0.0, 1.0) as f64 * duration;
                        let mut source = time;
                        for (at, hold) in self.e.pauses() {
                            let start = self.e.a + at;
                            if source <= start + hold {
                                source = source.min(start);
                                break;
                            }
                            source -= hold;
                        }
                        self.seek_preview(source.clamp(0.0, self.e.dur));
                    }
                }
                let rail = Rect::from_center_size(bar.center(), vec2(bar_w, 10.0));
                let thumb = zoomed.then(|| Rect::from_center_size(pos2(center(self.timeline_start), bar.center().y), vec2(handle, 14.0)));
                if p.glass {
                    w::glass_pan(ui, p, &pan, rail, thumb);
                } else {
                    ui.painter().rect_filled(rail, CornerRadius::same(5), p.soft);
                    if let Some(thumb) = thumb {
                        let fill = if pan.hovered() || pan.dragged() { p.accent } else { p.muted };
                        ui.painter().rect_filled(thumb, 6.0, fill);
                    }
                }
                if overview {
                    let playhead = (self.timeline_position() / duration).clamp(0.0, 1.0) as f32;
                    let x = bar.left() + bar_w * playhead;
                    ui.painter().line_segment([pos2(x, bar.center().y - 7.0), pos2(x, bar.center().y + 7.0)], Stroke::new(2.0, p.live));
                }
                let cursor = if !zoomed { egui::CursorIcon::PointingHand } else if pan.dragged() {
                    egui::CursorIcon::Grabbing
                } else { egui::CursorIcon::Grab };
                let hint = if zoomed {
                    "Тяни, чтобы прокрутить шкалу. Ctrl+колесо меняет масштаб."
                } else { "Вся запись. Кликни, чтобы перейти к этому месту." };
                pan.on_hover_cursor(cursor).on_hover_text(hint);
                if w::button_dim(ui, p, "Вся шкала", Kind::Soft, zoomed, false).clicked() && zoomed {
                    self.timeline_zoom = 1.0;
                    self.timeline_start = 0.0;
                }
            });
        }
    }

    fn mark_trim_here(&mut self, start: bool) {
        let at = self.player.now_pos();
        if start {
            self.move_start(at.min(self.e.b - 1.0).max(0.0));
        } else {
            self.e.b = at.max(self.e.a + 1.0).min(self.e.dur.max(self.e.a));
        }
    }

    fn video_transport(&mut self,ui:&mut Ui,p:&Pal,width:f32) {
        self.video_transport_row(ui,p,width,false);
    }

    fn video_transport_row(&mut self, ui: &mut Ui, p: &Pal, width: f32, combined_actions: bool) {
        let active=self.timeline_tools.open;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x=5.;
            let play = if self.watching() { "Пауза" } else { "Смотреть" };
            let button=if width<430. { w::button_compact(ui,p,play,Kind::Accent,true) }
                else { w::button_sized(ui,p,play,Kind::Accent,110.) };
            if button.on_hover_text(self.keys.hint(KeyAction::Play,"Смотреть или приостановить")).clicked() {
                self.toggle_play();
            }
            Self::transport_clock(ui,p,self.timeline_position(),self.timeline_length())
                .on_hover_text(format!("Текущее положение и вся шкала\nОтрезок {} – {} · На выходе {}",
                    t_fmt(self.e.a), t_fmt(self.e.b),t_fmt(self.e.out_dur())));
            let icon_trim = ui.available_width() < if combined_actions { 875. } else { 418. };
            if w::button_compact(ui, p, "Начало здесь", Kind::Soft, icon_trim).on_hover_text("Клип начнётся здесь. Со шкалы: F6 → Shift + Home").clicked() {
                self.mark_trim_here(true);
            }
            if w::button_compact(ui, p, "Конец здесь", Kind::Soft, icon_trim).on_hover_text("Клип закончится здесь. Со шкалы: F6 → Shift + End").clicked() {
                self.mark_trim_here(false);
            }
            if combined_actions {
                let budget=ui.available_width()-2.*w::CTL_H-10.;
                ui.scope(|ui|self.video_action_buttons_compact(ui,p,active,budget));
            }
            if ui.available_width() >= 72.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if w::button(ui, p, "+", Kind::Soft).on_hover_text("Приблизить шкалу у красной линии · Ctrl +").clicked() {
                        self.zoom_timeline(1.5, self.timeline_position(), None);
                    }
                    let can_zoom_out = self.timeline_zoom > 1.001;
                    if w::button_dim(ui, p, "−", Kind::Soft, can_zoom_out, false).on_hover_text("Отдалить шкалу · Ctrl −").clicked() && can_zoom_out {
                        self.zoom_timeline(1.0/1.5, self.timeline_position(), None);
                    }
                    if self.timeline_zoom > 1.001 {
                        let time=self.timeline_position();
                        let room=self.timeline_length()/self.timeline_zoom;
                        if ui.available_width()>=w::button_width(ui,"К курсору") && (time < self.timeline_start || time > self.timeline_start + room)
                            && w::button(ui,p,"К курсору",Kind::Soft).on_hover_text(
                                if time < self.timeline_start { "Курсор левее видимой шкалы" } else { "Курсор правее видимой шкалы" }).clicked() {
                            self.timeline_start=(time-room/2.0).clamp(0.0,(self.timeline_length()-room).max(0.0));
                        }
                    }
                });
            }
        });
        if combined_actions { self.video_action_modal(ui,p,active); }
    }

    fn transport_clock(ui:&mut Ui,p:&Pal,position:f64,total:f64)->egui::Response {
        let end=t_fmt(total);
        let label=format!("{} / {end}",t_fmt(position));
        // Reserve a stable slot so crossing 1:00 or 10:00 never shifts the controls.
        let sample=format!("{end} / {end}").replace(|c:char| c.is_ascii_digit(),"8");
        let width=ui.painter().layout_no_wrap(sample,w::fb(w::T_HINT),p.text).size().x.ceil()+8.;
        let (r,response)=ui.allocate_exact_size(vec2(width,w::CTL_H),Sense::hover());
        ui.painter().text(r.center(),Align2::CENTER_CENTER,&label,w::fb(w::T_HINT),p.text);
        response.widget_info(||egui::WidgetInfo::labeled(egui::Role::Label,response.enabled(),&label));
        response
    }

    fn range_here(&self, cut: bool) -> Option<usize> {
        let rel = self.player.now_pos() - self.e.a;
        match self.time_sel {
            Some(TimeSel::Range(i)) if self.e.ranges.get(i).is_some_and(|r| r.cut == cut) => Some(i),
            _ => self.e.ranges.iter().position(|r| r.cut == cut && rel >= r.t0 && rel < r.t1),
        }
    }

    fn audition_active(&self) -> bool {
        self.audio_ab.as_ref().is_some_and(|audio| matches!(audio.pos(), crate::audio::Pos::Waiting | crate::audio::Pos::At(_)))
    }

    fn video_actions(&mut self,ui:&mut Ui,p:&Pal,width:f32,summary_h:f32) {
        let active=self.timeline_tools.open;
        ui.horizontal_wrapped(|ui|self.video_action_buttons(ui,p,active));
        self.video_action_modal(ui,p,active);
        if summary_h>0.0 { self.time_summary(ui,p,width,summary_h); }
    }

    fn video_action_buttons(&mut self,ui:&mut Ui,p:&Pal,active:Option<TimelineGroup>) {
        self.video_action_buttons_compact(ui,p,active,ui.available_width());
    }

    fn video_action_buttons_compact(
        &mut self,ui:&mut Ui,p:&Pal,active:Option<TimelineGroup>,budget:f32,
    ) {
        use TimelineGroup::{Audio,More};
        let focus_actions = active.is_none() && !ui.ctx().text_edit_focused()
            && ui.memory(|m|m.is_above_modal_layer(ui.layer_id()))
            && ui.input_mut(|input|input.focused && input.consume_key(egui::Modifiers::SHIFT,egui::Key::F6));
        let mut open = None;
        ui.spacing_mut().item_spacing.x = 5.0;
        let budget=budget-if self.audition_active(){w::button_width(ui,"Стоп звука")+5.}else{0.};
        let at=self.player.now_pos();
        let enabled=self.can_split_at(at);
        let split=w::button_dim(ui,p,"Разделить",Kind::Soft,enabled,budget<330.)
            .on_hover_text(self.keys.hint(KeyAction::Split,"Разделить в точке курсора"))
            .on_disabled_hover_text("Поставь курсор внутри фрагмента.");
        self.timeline_tools.keys[4]=Some(split.id);
        if split.clicked() && enabled {self.split_at(at);}
        let add=w::button_compact(ui,p,"Вставить видео",Kind::Soft,budget<600.)
            .on_hover_text("Вставить одно или несколько видео в точке курсора");
        self.timeline_tools.keys[5]=Some(add.id);
        if add.clicked(){self.insert_at(at);}
        let small=budget<392.;
        let compact_cut=budget<485.;
        let cut = self.range_here(true);
        let cut_label=if cut.is_some() {"Вернуть кусок"} else {"Вырезать кусок"};
        let cut_button=if compact_cut {w::button_compact(ui,p,cut_label,Kind::Soft,true)}
            else {w::button_exact(ui,p,cut_label,Kind::Soft,
                w::button_width(ui,"Вернуть кусок").max(w::button_width(ui,"Вырезать кусок")))}
            .on_hover_text(if cut.is_some() { "Вернуть вырезанный кусок в клип" }
                else { "Убрать картинку и звук на две секунды от курсора. Границы можно изменить на шкале.
Фокус на панели действий: Shift+F6" });
        if focus_actions { cut_button.request_focus(); }
        self.timeline_tools.keys[0] = Some(cut_button.id);
        if cut_button.clicked() {
            if let Some(i) = cut { self.e.ranges.remove(i); self.time_sel = None; }
            else { self.add_range(true); }
        }

        let result = self.pause_review.is_some() || !self.duplicate_matches.is_empty();
        let running = self.pause_scan.is_some() || self.duplicate_scan.is_some() || self.trim_job.is_some();
        for (i, group, label, tip) in [
            (1, Audio, "Звук", "Громкость клипа, музыка, заглушение, сигналы и улучшение звука"),
            (2, More, "Ещё", if result { "Есть результаты поиска. Открой, чтобы проверить." }
                else if running { "Идёт анализ. Открой, чтобы посмотреть или остановить." }
                else { "Скорость, целые фразы, поиск пауз, источники и похожие клипы" }),
        ] {
            let response = w::button_compact(ui,p,label,Kind::Soft,small).on_hover_text(tip);
            if group==Audio { self.register_sound(response.rect.intersect(ui.clip_rect())); }
            self.timeline_tools.keys[i] = Some(response.id);
            if self.timeline_tools.restore == Some(group) {
                self.timeline_tools.restore = None;
                response.request_focus();
            }
            if group == More && (result || running) {
                let face = w::painted_rect(ui, p, &response, response.rect);
                let inset = if p.glass { 8.5 } else { 7. };
                let at = face.right_top() + vec2(-inset, inset);
                if p.glass && !result {
                    ui.painter().circle_stroke(at, 2.15, Stroke::new(1.35, p.text));
                } else {
                    ui.painter().circle_filled(at, 2.5, if result { p.ok } else { p.accent });
                }
                let status = if result { "Ещё: есть результаты поиска" } else { "Ещё: идёт анализ" };
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), status));
            }
            if response.clicked() { open = Some(group); }
        }
        self.timeline_tools.keys[3] = None;
        let can_stop=self.audition_active() && active!=Some(Audio);
        if can_stop {
            let stop=ui.add_enabled_ui(can_stop,|ui|w::button_dim(ui,p,"Стоп звука",Kind::Soft,can_stop,false)).inner;
            let stop=stop.on_hover_text("Стоп звука · остановить сравнение исходного и улучшенного звука");
            self.timeline_tools.keys[3]=can_stop.then_some(stop.id);
            if can_stop && stop.clicked() { self.audio_ab=None; }
        }
        if let Some(group) = open {
            self.timeline_tools.open = Some(group);
        }
    }

    fn video_action_modal(&mut self,ui:&mut Ui,p:&Pal,active:Option<TimelineGroup>) {
        use TimelineGroup::{Audio,More};
        if let Some(group) = self.timeline_tools.open {
            let first = active != Some(group);
            let old_sel = self.time_sel;
            let old_page = self.narrow_page;
            let old_sidebar = self.tracks_sidebar_tab;
            let bounds = ui.ctx().content_rect();
            let panel_width = (bounds.width() - 42.0).clamp(160.0, 440.0);
            let title = match group { Audio => "Звук", More => "Ещё: монтаж и поиск" };
            let response = egui::Modal::new(egui::Id::unique(("timeline_tools", group as u8)))
                .frame(w::card(p).inner_margin(10))
                .show(ui.ctx(), |ui| {
                    ui.set_width(panel_width);
                    ui.horizontal(|ui| {
                        w::title(ui, p, title, w::T_HEAD);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let close = w::button(ui, p, "Закрыть", Kind::Soft).on_hover_text("Закрыть · Esc");
                            if first { close.request_focus(); }
                            // The activation key belongs to the opener on the first frame.
                            if !first && close.clicked() { ui.close(); }
                        });
                    });
                    ui.separator();
                    w::modal_scroll((bounds.height() - 110.0).max(64.0)).show(ui, |ui| match group {
                        Audio => self.timeline_audio_controls(ui, p, panel_width),
                        More => self.timeline_more_controls(ui, p, panel_width),
                    });
                });
            let navigation = self.narrow_page != old_page || self.tracks_sidebar_tab != old_sidebar
                || (self.time_sel != old_sel && self.time_sel.is_some());
            if response.should_close() || navigation || self.timeline_tools.open != Some(group) {
                self.timeline_tools.open = None;
                self.timeline_tools.restore = (!navigation).then_some(group);
                ui.ctx().request_repaint();
            }
        }
    }

    fn timeline_audio_controls(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        self.register_sound_modal(ui);
        let tight = width < 275.0;
        ui.horizontal_wrapped(|ui| {
            let cur_mute = self.range_here(false);
            if let Some(i) = cur_mute {
                if w::button_compact(ui, p, "Вернуть звук", Kind::Soft, tight).on_hover_text("Вернуть звук клипа на этом куске").clicked() {
                    self.e.ranges.remove(i);
                    self.time_sel = None;
                }
            } else {
                if w::button_compact(ui, p, "Убрать звук", Kind::Soft, tight).on_hover_text("Оставить картинку и заглушить звук на выбранном участке").clicked() {
                    self.add_range(false);
                }
                if self.e.has_audio {
                    let add = w::button_compact(ui, p, "Запикать", Kind::Soft, tight)
                        .on_hover_text(format!("Заменить слово сигналом «{}». Правой кнопкой можно выбрать другой звук. Для поиска по всему клипу открой «Субтитры».", self.beep_sound.label()));
                    if add.clicked() { self.add_beep(); }
                    add.context_menu(|ui| {
                        w::label(ui, p, "Запикать слово", w::T_HINT, true);
                        for &sound in censor::SOUNDS {
                            if ui.fc_choice(sound == self.beep_sound, sound.label()).clicked() {
                                self.beep_sound = sound;
                                self.add_beep();
                                ui.close();
                            }
                        }
                    });
                }
            }
            if self.e.music.is_none() {
                let resp = if tight {
                    w::button_exact(ui,p,"Аудио",Kind::Soft,58.)
                } else { w::button(ui,p,"Добавить аудио",Kind::Soft) };
                if resp.on_hover_text("Добавить аудио с компьютера").clicked() {
                    self.pick_music();
                }
            } else if w::button(ui, p, if width < 400.0 { "Аудио" } else { "Настроить аудио" }, Kind::Soft).on_hover_text("Настройки аудио под клипом").clicked() {
                self.time_sel=Some(TimeSel::Music);
                self.narrow_page=1;
                self.tracks_sidebar_tab=0;
                self.timeline_tools.open=None;
                ui.close();
            }
        });
        w::label(ui, p, "Громкость клипа", w::T_TEXT, true);
        ui.horizontal(|ui| {
            let reset = (self.e.volume - 1.0).abs() > 0.01;
            let reset_w = if !reset { 0.0 } else { w::button_width(ui, "Сбросить") };
            let gap = ui.spacing().item_spacing.x;
            ui.spacing_mut().slider_width = (ui.available_width() - reset_w - 2.0 * gap).clamp(42.0, 245.0);
            let mut v = (self.e.volume * 100.0).round();
            let changed = ui.scope(|ui| {
                ui.visuals_mut().widgets.inactive.bg_fill=w::audio_slider_rail(p);
                crate::w::number(ui,egui::Slider::new(&mut v, 0.0..=200.0).suffix("%").step_by(5.0).max_decimals(0)).changed()
            }).inner;
            if changed {
                self.e.volume = v / 100.0;
                self.player.set_volume(self.e.volume);
            }
            if reset && w::button_compact(ui, p, "Сбросить", Kind::Soft, false).on_hover_text("Вернуть громкость 100%").clicked() {
                self.e.volume = 1.0;
                self.player.set_volume(1.0);
            }
        });
        self.enhance_audio_controls(ui,p);
        self.studio_voice(ui,p);
    }

    fn timeline_more_controls(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        if w::button(ui,p,"Монтаж",Kind::Soft).on_hover_text("Вставка видео, обрезка и порядок фрагментов").clicked(){self.start_board();}
        ui.horizontal(|ui| {
            let (_, speed) = speed_row(ui, p, self.e.speed, width);
            if (self.e.speed - speed).abs() > 0.001 { self.set_preview_speed(speed); }
        });
        self.speech_trim_control(ui, p, false);
        self.pause_controls(ui,p);
        self.duplicate_review_ui(ui,p);
        if w::button(ui,p,"Открыть источники видео",Kind::Soft).clicked() {
            crate::app::request_video_sources(ui.ctx());
            ui.close();
        }
    }

    fn poll_duplicate_review(&mut self) {
        let Some(current) = self.clip.as_ref().map(|c| c.id.clone()) else { return; };
        if let Some(scan) = &self.duplicate_scan {
            let got = match scan.rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("Не удалось завершить сравнение.".into())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result)=got {
                let current_scan=scan.id==current;
                self.duplicate_scan=None;
                if current_scan {
                    match result {
                        Ok(result) => {
                            let n=result.matches.len();
                            self.duplicate_matches=result.matches;
                            self.say(if result.unreadable>0 {
                                format!("Похожих: {n}. Не удалось прочитать: {}.",result.unreadable)
                            } else if n>0 {format!("Похожих клипов: {n}. Проверь их в «Ещё».")}
                            else {"Среди проверенных клипов похожих не найдено.".into()});
                        }
                        Err(e)=>self.say(e),
                    }
                }
            }
        }
    }

    fn duplicate_review_ui(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(current) = self.clip.as_ref().map(|c| c.id.clone()) else { return; };
        if self.queue.len() < 2 || !(1.0..=180.).contains(&self.e.dur) {
            let reason=if self.queue.len()<2 {
                "Сравнение работает по очереди редактора. Выдели несколько клипов и открой их вместе."
            } else {
                "Для сравнения нужен клип длиной от 1 секунды до 3 минут."
            };
            w::feature_button(ui,p,"Найти похожие клипы",Kind::Soft,Some(reason));
            w::wrap(ui,p,reason,w::T_HINT,true);
            return;
        }
        if let Some(scan)=&self.duplicate_scan {
            let mut cancel=false;
            ui.horizontal_wrapped(|ui| {
                w::label(ui,p,format!("Проверено: {} из {}",scan.checked.load(Ordering::Relaxed),scan.total),w::T_HINT,true);
                cancel=w::button(ui,p,"Остановить сравнение",Kind::Soft).clicked();
            });
            if cancel {
                self.duplicate_scan=None;
                self.say("Сравнение остановлено. Клипы не изменились.");
            } else {ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));}
        } else if self.is_exporting() {
            let (_,help)=w::feature_button_help(ui,p,"Найти похожие клипы",Kind::Soft,
                Some(("Идёт экспорт. Сравнение будет доступно после завершения.","К результату")));
            if help {
                self.narrow_page=2;
                self.tracks_sidebar_tab=1;
                ui.close();
            }
        } else if w::button(ui,p,"Найти похожие клипы",Kind::Soft)
            .on_hover_text("Сравнивает все локальные клипы близкой длительности в открытой очереди. Ничего не удаляет.")
            .clicked()
        {
            let source=(self.e.path.clone(),self.e.dur);
            let candidates: Vec<_> = self.queue.iter().filter(|c| c.id!=current
                && edit::clip_review::comparable_length(source.1,c.duration)).filter_map(|c| {
                self.editor_path(c).filter(|path|std::path::Path::new(path).is_file())
                    .map(|path|(c.id.clone(),path.to_owned(),c.duration))
            }).collect();
            if candidates.is_empty() {
                self.say("В очереди нет локальных клипов близкой длительности (от 1 секунды до 3 минут).");
            } else {
                let total=candidates.len();
                let (tx,rx)=std::sync::mpsc::channel();
                let ctx=ui.ctx().clone();
                let stop=Arc::new(AtomicBool::new(false));
                let checked=Arc::new(std::sync::atomic::AtomicUsize::new(0));
                self.duplicate_scan=Some(DuplicateScan {id:current,stop:stop.clone(),checked:checked.clone(),total,rx});
                self.duplicate_matches.clear();
                std::thread::spawn(move || {
                    let result=edit::clip_review::find_visual_duplicates(&source,&candidates,&stop,&checked);
                    let _=tx.send(result);
                    ctx.request_repaint();
                });
            }
        }
        let mut open = None;
        if !self.duplicate_matches.is_empty() {
            w::label(ui,p,"Возможные дубли по кадрам",w::T_HINT,true);
            ui.horizontal_wrapped(|ui| {
                for (i,c) in self.queue.iter().enumerate().filter(|(_,c)|self.duplicate_matches.contains(&c.id)) {
                    if w::button(ui,p,&format!("Клип {}",i+1),Kind::Soft).on_hover_text(&c.title).clicked() {
                        open = Some(i);
                    }
                }
            });
        }
        if let Some(i) = open { self.queue_go(i); }
    }

    fn audition_dialogue(&mut self, enhanced: bool) {
        if self.watching() { self.toggle_play(); }
        crate::censor::stop_audition();
        self.audio_ab = None;
        let from = self.player.now_pos().clamp(self.e.a, self.e.b);
        let duration = (self.e.b - from).min(5.0);
        if duration < 0.1 { self.say("Передвинь курсор на нужный фрагмент."); return; }
        // Both versions use the same source, selected track, position and output gain.
        let audio = crate::audio::Audio::edited(
            &self.e.path, from, duration, Arc::new(std::sync::atomic::AtomicU32::new(1f32.to_bits())),
            1.0, enhanced.then(|| edit::audio_tools::ENHANCE.to_owned()), self.e.audio_track,
        );
        audio.open_gate();
        self.audio_ab = Some(audio);
    }

    fn silence_key(&self) -> SilenceKey {
        (self.e.path.clone(), self.e.a, self.e.b, self.e.audio_track.unwrap_or(0))
    }

    fn cancel_pause_search(&mut self) {
        if let Some((_, _, stop)) = self.pause_scan.take() { stop.store(true, Ordering::Release); }
    }

    fn poll_pause_search(&mut self) {
        let key = self.silence_key();
        if self.pause_scan.as_ref().is_some_and(|(active, _, _)| *active != key) {
            self.cancel_pause_search();
        }
        if let Some((scan_key, rx, _)) = &self.pause_scan {
            let got = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("Не удалось завершить поиск пауз.".into())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                let same = *scan_key == key;
                self.pause_scan = None;
                if same {
                    match result {
                        Ok(r) if r.is_empty() => self.say("Подходящих пауз не найдено."),
                        Ok(r) => {
                            self.pause_review = Some((key.clone(), r));
                            self.say("Найдены паузы. Проверь результаты в «Ещё».");
                        }
                        Err(e) => self.say(e),
                    }
                }
            }
        }
        if self.pause_review.as_ref().is_some_and(|(review_key, _)| *review_key != key) {
            self.pause_review = None;
        }
    }

    fn audio_unavailable(&self) -> Option<&'static str> {
        if self.is_exporting() { Some("Дождись завершения экспорта.") }
        else if self.e.path.is_empty() { Some("Сначала открой видео.") }
        else if !self.e.has_audio { Some("В исходном файле нет звуковой дорожки.") }
        else { None }
    }

    fn pause_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let key = self.silence_key();
        let audio_unavailable = self.audio_unavailable();
        let enabled = audio_unavailable.is_none();
        ui.horizontal_wrapped(|ui| {
            if self.pause_scan.is_some() {
                if w::button(ui,p,"Остановить поиск пауз",Kind::Soft).clicked() {
                    self.cancel_pause_search();
                    self.say("Поиск пауз остановлен.");
                }
                return;
            }
            let label = "Найти паузы";
            let scan_reason = audio_unavailable.or_else(|| if !(0.8..=3600.).contains(&self.e.span()) { Some("Выбери отрезок от 0,8 секунды до часа.") }
                else { None });
            if ui.fc_add(scan_reason.is_none(), egui::Button::new(label), false)
                .on_hover_text("Найти тихие участки от 0,8 секунды. Вырезки появятся только после подтверждения.")
                .on_disabled_hover_text(scan_reason.unwrap_or_default())
                .clicked() && scan_reason.is_none()
            {
                let (tx, rx) = std::sync::mpsc::channel();
                let req = key.clone();
                let ctx = ui.ctx().clone();
                let stop = Arc::new(AtomicBool::new(false));
                self.pause_scan = Some((key.clone(), rx, stop.clone()));
                self.pause_review = None;
                std::thread::spawn(move || {
                    let result = edit::audio_tools::silence_candidates(&req.0, req.1, req.2 - req.1, req.3, &stop);
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
        });
        if let Some((_, ranges)) = &self.pause_review {
            let label = format!("Добавить вырезки: {}", ranges.len());
            let mut add = false;
            let mut dismiss = false;
            ui.horizontal_wrapped(|ui| {
                add = ui.fc_add(enabled, egui::Button::new(&label), false).on_disabled_hover_text(audio_unavailable.unwrap_or_default())
                    .on_hover_text("Добавить на таймлайн. Границы можно изменить, а вырезки удалить или отменить Ctrl+Z.")
                    .clicked() && enabled;
                dismiss = w::button(ui,p,"Не добавлять",Kind::Soft).clicked();
            });
            if add {
                let count = edit::audio_tools::add_silence_ranges(&mut self.e, ranges);
                self.pause_review = None;
                self.say(format!("Добавлено вырезок: {count}. Проверь границы на таймлайне."));
            } else if dismiss {
                self.pause_review = None;
            }
        }
    }

    fn enhance_audio_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let audio_unavailable = self.audio_unavailable();
        let enabled = audio_unavailable.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(enabled,|ui|w::check(ui,p,&mut self.e.improve_audio, "Улучшить звук при экспорте")).inner
                .on_hover_text("Шумоподавление, выравнивание громкости и ограничение пиков исходной дорожки.")
                .on_disabled_hover_text(audio_unavailable.unwrap_or_default());
            let preview_reason = audio_unavailable.or_else(|| (self.e.b - self.player.now_pos().max(self.e.a) < 0.1)
                .then_some("Передвинь курсор ближе к началу фрагмента."));
            for (label, enhanced, tip) in [("До",false,"Пять секунд исходного звука от курсора"),
                ("После",true,"Тот же фрагмент с обработкой, без изменения проекта")] {
                if ui.fc_add(preview_reason.is_none(), egui::Button::new(label), false)
                    .on_hover_text(tip).on_disabled_hover_text(preview_reason.unwrap_or_default())
                    .clicked() && preview_reason.is_none()
                {
                    self.audition_dialogue(enhanced);
                }
            }
            if self.audition_active() && w::button(ui,p,"Стоп звука",Kind::Soft).clicked() { self.audio_ab = None; }
        });
    }

    fn time_summary(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32) {
        let (mut r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if self.clip.as_ref().is_some_and(crate::extend::available) {
            let label = if width >= 480.0 { "Изменить границы" } else { "Границы" };
            let bw = w::button_width(ui, label);
            let area = Rect::from_min_size(pos2(r.right() - bw, r.center().y - w::CTL_H / 2.0), vec2(bw, w::CTL_H));
            let mut action = ui.new_child(egui::UiBuilder::new().id_salt("extend_recording").max_rect(area));
            let busy = self.eng.is_busy() || self.is_exporting();
            let hint = if busy { "Дождись завершения текущей задачи." } else {
                "Добавить секунды из записи в начало или конец. Копия будет без монтажа."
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
        let mut hint = format!("Отрезок {} – {} · На выходе {output}",t_fmt(self.e.a),t_fmt(self.e.b));
        if self.e.cut_total() > 0.0 { hint += &format!("\nВырезано {}", w::time_label(self.e.cut_total(), 1)); }
        if self.e.stop_total() > 0.0 { hint += &format!("\nОстановки под медиа {}", w::time_label(self.e.stop_total(), 1)); }
        let result=self.output_length_changed().then(||layout(format!("Итог {output}")));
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
        if t == BLUR_TOOL && self.tracks_expanded { self.tracks_preview = 1; }
        self.tool=t;
    }

    /// Идёт ли просмотр: сам ролик или остановка под баннер посреди просмотра.
    fn watching(&self) -> bool {
        self.player.playing || self.bn_hold.is_some_and(|hold| hold.running_since.is_some())
    }

    fn set_preview_speed(&mut self, speed: f64) {
        let speed = edit::bounded_speed(speed);
        if let Some(hold) = &mut self.bn_hold {
            hold.elapsed = hold.time(self.e.speed);
            if hold.running_since.is_some() {
                hold.running_since = Some(std::time::Instant::now());
            }
        }
        self.e.speed = speed;
        self.player.set_speed(speed);
        self.music_audio = None;
    }

    /// Остановки под баннеры в просмотре, как в сохранённом клипе: дошли до баннера — ролик замер,
    /// баннер отыграл своё время, ролик пошёл дальше.
    fn banner_hold(&mut self) {
        let rel = self.player.now_pos() - self.e.a;
        if let Some(hold) = self.bn_hold {
            let i = hold.index;
            let bn = self.e.banners.get(i).filter(|b| b.pause).cloned();
            // баннер убрали, остановку сняли или человек сам перемотал или запустил ролик: остановки больше нет
            let Some(bn) = bn.filter(|b| !self.player.playing && (rel - b.t).abs() < 0.05) else {
                self.bn_hold = None;
                self.bn_prev = rel;
                return;
            };
            if hold.running_since.is_none() {
                return;
            }
            if hold.time(self.e.speed) >= bn.d {
                // следующий баннер с остановкой в том же месте идёт сразу за этим
                let next = (i + 1..self.e.banners.len()).find(|&j| self.e.banners[j].pause && (self.e.banners[j].t - bn.t).abs() < 1e-6);
                self.bn_hold = next.map(BannerHold::new);
                if next.is_none() {
                    let at = self.e.a + bn.t;
                    self.bn_prev = bn.t + 0.00001;
                    self.last_hold_end = Some(at);
                    self.player.play(at, self.e.b);
                }
            }
            self.ctx.request_repaint();
            return;
        }
        if !self.player.playing {
            // чуть раньше места: просмотр, начатый прямо с баннера, тоже на нём встанет
            self.bn_prev = rel - 0.001;
            return;
        }
        let span = self.e.b - self.e.a;
        let hit = (0..self.e.banners.len()).filter(|&i| {
            let b = &self.e.banners[i];
            b.pause && b.t < span && !self.e.cut_inside(b.t) && self.bn_prev < b.t && b.t <= rel
        }).min_by(|&a, &b| self.e.banners[a].t.total_cmp(&self.e.banners[b].t));
        // только вперёд: после остановки ролик стартует с места баннера, и из-за округления оно бывает на
        // волосок раньше — без этого остановка срабатывала снова и снова. Перемотка назад идёт через паузу.
        self.bn_prev = self.bn_prev.max(rel);
        if let Some(i) = hit {
            let at = self.e.a + self.e.banners[i].t;
            self.player.stop();
            self.player.seek(at);
            self.bn_hold = Some(BannerHold::new(i));
            self.bn_prev = self.e.banners[i].t;
            self.ctx.request_repaint();
        }
    }

    fn sync_studio_sound(&mut self) {
        let mix=self.e.studio.mix.as_ref().filter(|m|m.applies(&self.e));
        if self.player.studio_mix.as_ref()!=mix{
            self.player.studio_mix=mix.cloned();
            if self.player.playing{self.player.play(self.player.now_pos(),self.e.b);}
        }
        self.player.set_volume(self.e.preview_gain(self.player.now_pos()));
    }

    fn toggle_play(&mut self) {
        self.audio_ab = None;
        censor::stop_audition();
        self.audition_end=None;
        if let Some(hold) = &mut self.bn_hold {
            if hold.running_since.is_some() {
                hold.elapsed = hold.time(self.e.speed);
                hold.running_since = None;
            } else {
                hold.running_since = Some(std::time::Instant::now());
            }
            return;
        }
        if self.player.playing {
            let pos = self.player.now_pos();
            self.player.stop();
            self.player.seek(pos);
            return;
        }
        let mut from = self.player.now_pos();
        if from < self.e.a || from >= self.e.b - 0.2 {
            from = self.e.a;
            self.last_hold_end = None;
        }
        // отсчёт для остановок под баннер — от места, с которого реально пошёл просмотр: он может начаться
        // раньше места паузы (стояли в конце клипа, нажали «Смотреть» или «Показать»)
        let just_finished_hold = self.last_hold_end.is_some_and(|at| (at - from).abs() < 0.00001);
        self.bn_prev = from - self.e.a + if just_finished_hold { 0.00001 } else { -0.001 };
        self.sync_studio_sound();
        self.player.sound_edits(self.e.a, &self.e.ranges);
        self.player.play(from, self.e.b);
    }

    fn seek_preview(&mut self, pos: f64) {
        self.audio_ab = None;
        self.audition_end=None;
        self.bn_hold = None;
        self.last_hold_end = None;
        self.player.seek(pos);
        self.sync_scene(pos);
    }

    // ---------- ролик и рамки ----------

    fn first_frame_status(&self, painter: &egui::Painter, rect: Rect) {
        let text = if self.player.pending_frame() || self.player.playing {
            "Читаю кадр…"
        } else if rect.width() > 300.0 {
            "Нет кадра. Выбери момент на шкале."
        } else {
            "Нет кадра"
        };
        painter.text(rect.center(), Align2::CENTER_CENTER, text, w::f(w::T_HINT), Color32::LIGHT_GRAY);
    }

    fn source_view(&mut self, ui: &mut Ui, p: &Pal, vr: Rect, resp: &egui::Response) {
        let pnt = ui.painter_at(vr);
        pnt.rect_filled(vr, CornerRadius::same(10), Color32::BLACK);
        let (w0, h0) = (self.e.size.0 as f32, self.e.size.1 as f32);
        let k = (vr.width() / w0).min(vr.height() / h0);
        let img = Rect::from_center_size(vr.center(), vec2(w0 * k, h0 * k));
        if let Some(t) = &self.frame_tex {
            pnt.image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            self.first_frame_status(&pnt, vr);
        }
        // всё рисуется по целым пикселям экрана: линии в один пиксель остаются чёткими
        let ppp = ui.pixels_per_point();
        let px = |v: f32| (v * ppp).round() / ppp;
        let to = |r: edit::Rect4| Rect::from_min_max(pos2(px(img.left() + r[0] as f32 * img.width()), px(img.top() + r[1] as f32 * img.height())), pos2(px(img.left() + r[2] as f32 * img.width()), px(img.top() + r[3] as f32 * img.height())));
        let pt = |pos: Pos2| [((pos.x - img.left()) / img.width()).clamp(0.0, 1.0) as f64, ((pos.y - img.top()) / img.height()).clamp(0.0, 1.0) as f64];
        let (tx, ty) = (10.0 / img.width() as f64, 10.0 / img.height() as f64);
        // что под мышью или что сейчас тянем: это подсвечивается и задаёт курсор
        let hot: Option<(usize, Part)> = match self.grab {
            Some(Grab::Move(i, ..)) => Some((i, Part::Body)),
            Some(Grab::Size(i, a)) => self.e.editable().into_iter().find(|q| q.0 == i).map(|(_, r)| (i, Part::Corner(far_corner(r, a)))),
            Some(Grab::Edge(i, s)) => Some((i, Part::Edge(s))),
            Some(Grab::New(_)) => None,
            None => resp.hover_pos().filter(|_| resp.hovered()).and_then(|hp| {
                let [x, y] = pt(hp);
                self.frame_hit(x, y, tx, ty).map(|(i, _, part)| (i, part))
            }),
        };
        // рамки на экране: (номер, место, подпись, выбрана, тянется ли за уголки, тянется ли за стороны)
        let mut frames: Vec<(usize, Rect, Option<String>, bool, bool, bool)> = vec![];
        match self.e.mode.as_str() {
            "fill" => frames.push((0, to(self.e.fill_rect()), None, true, false, false)),
            "crop" => frames.push((0, to(self.e.fill_rect()), None, true, true, false)),
            "split" => {
                let sh = self.e.shares();
                for (i, fr) in self.e.rects.iter().enumerate() {
                    let tag = format!("{} · {:.0}%{}", fr.name, sh[i], if fr.free { " · свободно" } else { "" });
                    frames.push((i, to(fr.rect), Some(tag), i == self.e.active, true, fr.free));
                }
                // выбранная рисуется последней, поверх остальных
                frames.sort_by_key(|f| f.3);
            }
            _ => {
                if let Some(c) = self.e.crop {
                    frames.push((0, to(c), None, true, true, true));
                } else if self.e.shape != FrameShape::Rect {
                    frames.push((0,img,None,true,false,false));
                }
            }
        }
        if !frames.is_empty() {
            let holes: Vec<Rect> = frames.iter().filter(|f|self.e.frame_shape(f.0)==FrameShape::Rect).map(|f| f.1).collect();
            dim_outside(&pnt, to([0.0, 0.0, 1.0, 1.0]), &holes, Color32::from_black_alpha(DIM));
            // Сначала возвращаем яркость внутри всех масок, потом рисуем ручки.
            // Пересекающиеся рамки не затеняют друг друга.
            if let Some(texture)=&self.frame_tex {
                for (i,dst,..) in &frames {
                    let shape=self.e.frame_shape(*i);
                    if shape==FrameShape::Rect {continue;}
                    let uv=|pos:Pos2| {let [u,v]=pt(pos);pos2(u as f32,v as f32)};
                    let src=Rect::from_min_max(uv(dst.min),uv(dst.max));
                    frame_ui::paint(&pnt,texture.id(),*dst,src,shape);
                }
            }
        }
        let busy = self.grab.is_some();
        for (i, r, tag, on, by_corner, by_edge) in &frames {
            let (i, r) = (*i, *r);
            let mine = hot.filter(|h| h.0 == i).map(|h| h.1);
            let shape = self.e.frame_shape(i);
            if shape != FrameShape::Rect {
                frame_ui::outline(&pnt, r, shape, if *on { p.accent } else { Color32::from_white_alpha(205) });
                if *on && (*by_corner||*by_edge) && (busy||mine.is_some()) {
                    let corners=[r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom(),r.left_top()];
                    pnt.extend(egui::Shape::dashed_line(&corners,Stroke::new(1.,Color32::from_white_alpha(148)),4.,4.));
                }
            } else if *on {
                frame_stroke(&pnt, r, p.accent, 2.0);
            } else {
                // невыбранные рамки тихие: тонкая светлая линия, под мышью ярче
                frame_stroke(&pnt, r, Color32::from_white_alpha(if mine.is_some() { 255 } else { 190 }), 1.0);
            }
            if *on && busy {
                // пока рамку тянут, внутри видны трети: проще выровнять лицо или прицел
                for k in [1.0f32, 2.0] {
                    let (x, y) = (px(r.left() + r.width() * k / 3.0), px(r.top() + r.height() * k / 3.0));
                    for l in [Rect::from_min_max(pos2(x, r.top()), pos2(x + 1.0, r.bottom())), Rect::from_min_max(pos2(r.left(), y), pos2(r.right(), y + 1.0))] {
                        pnt.rect_filled(l.expand(0.5), 0.0, Color32::from_black_alpha(40));
                        pnt.rect_filled(l, 0.0, Color32::from_white_alpha(90));
                    }
                }
            }
            if let Some(t) = tag {
                frame_tag(&pnt, p, r, img.intersect(vr), t, *on);
            }
            if *on {
                // ручки у края ролика сдвигаются внутрь, чтобы их не обрезало; хватать можно по-прежнему за сам угол
                let lim = vr.shrink(7.0);
                let keep = |q: Pos2| pos2(q.x.clamp(lim.left(), lim.right().max(lim.left())), q.y.clamp(lim.top(), lim.bottom().max(lim.top())));
                if *by_edge {
                    let c = r.center();
                    for (s, q) in [pos2(r.left(), c.y), pos2(r.right(), c.y), pos2(c.x, r.top()), pos2(c.x, r.bottom())].into_iter().enumerate() {
                        // на короткой стороне ручка слилась бы с уголками; тянуть сторону можно и без неё
                        if (if s < 2 { r.height() } else { r.width() }) >= 48.0 {
                            handle(&pnt, keep(q), if s < 2 { vec2(6.0, 18.0) } else { vec2(18.0, 6.0) }, p, mine == Some(Part::Edge(s)));
                        }
                    }
                }
                if *by_corner {
                    for (k, q) in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()].into_iter().enumerate() {
                        handle(&pnt, keep(q), vec2(10.0, 10.0), p, mine == Some(Part::Corner(k)));
                    }
                }
            }
        }
        // мышь
        if resp.drag_started() || (resp.clicked() && self.grab.is_none()) {
            // перетаскивание начинается там, где нажали: к моменту drag_started мышь уже ушла на порог и могла выйти из зоны ручки
            let from = if resp.drag_started() { ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) } else { resp.interact_pointer_pos() };
            if let Some(pos) = from {
                let [x, y] = pt(pos);
                self.grab = Some(match self.frame_hit(x, y, tx, ty) {
                    Some((i, r, Part::Corner(k))) => Grab::Size(i, [[r[2], r[3]], [r[0], r[3]], [r[2], r[1]], [r[0], r[1]]][k]),
                    Some((i, _, Part::Edge(s))) => Grab::Edge(i, s),
                    Some((i, r, Part::Body)) => Grab::Move(i, [x, y], r),
                    None => Grab::New([x, y]),
                });
                if let (Some(Grab::Size(i, _) | Grab::Edge(i, _) | Grab::Move(i, ..)), true) = (self.grab, self.e.mode == "split") {
                    self.e.active = i;
                    self.e.layer=None;self.time_sel=None;self.tool=0;
                }
                if resp.clicked() {
                    // клик без движения рамки не меняет и обрезку не убирает; только в «Заполнить» рамка встаёт под курсор
                    if matches!(self.grab, Some(Grab::New(_))) && self.e.mode == "fill" {
                        self.apply_grab(x, y);
                    }
                    self.grab = None;
                }
            }
        }
        if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let [x, y] = pt(pos);
                self.apply_grab(x, y);
            }
        }
        if resp.drag_stopped() {
            self.end_grab();
        }
        if resp.hovered() {
            use egui::CursorIcon as C;
            ui.ctx().set_cursor_icon(match (self.grab, hot) {
                (Some(Grab::Move(..)), _) => C::Grabbing,
                (Some(Grab::New(_)), _) => C::Crosshair,
                (_, Some((_, Part::Corner(k)))) => if k == 0 || k == 3 { C::ResizeNwSe } else { C::ResizeNeSw },
                (_, Some((_, Part::Edge(s)))) => if s < 2 { C::ResizeHorizontal } else { C::ResizeVertical },
                (_, Some((_, Part::Body))) => C::Grab,
                _ => C::Crosshair,
            });
        }
    }

    /// Что под точкой (x, y) ролика: номер рамки, сама рамка и за что её берут. tx, ty — зона захвата в 10 точек в долях ролика.
    /// Сначала уголки и стороны всех рамок (выбранная первой), потом середины от меньшей рамки к большей:
    /// иначе середина выбранной рамки закрывала бы уголки и середины рамок внутри неё.
    fn frame_hit(&self, x: f64, y: f64, tx: f64, ty: f64) -> Option<(usize, Rect4, Part)> {
        let split = self.e.mode == "split";
        let mut list = self.e.editable();
        for &(i, r) in &list {
            let [x0, y0, x1, y1] = r;
            if self.e.mode != "fill" {
                let mut hit = None;
                for (k, (cx, cy)) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].into_iter().enumerate() {
                    if (x - cx).abs() <= tx && (y - cy).abs() <= ty {
                        hit = Some(k);
                    }
                }
                if let Some(k) = hit {
                    return Some((i, r, Part::Corner(k)));
                }
                // за стороны тянется только то, что режется свободно: рамка со свободной обрезкой и вырезанная область.
                // Зона — вся сторона, по 7 точек в обе стороны от линии.
                if self.e.mode != "crop" && (!split || self.e.rects[i].free) {
                    let (ex, ey) = (tx * 0.7, ty * 0.7);
                    let (in_x, in_y) = (x0 <= x && x <= x1, y0 <= y && y <= y1);
                    for (s, on) in [(x - x0).abs() <= ex && in_y, (x - x1).abs() <= ex && in_y, (y - y0).abs() <= ey && in_x, (y - y1).abs() <= ey && in_x].into_iter().enumerate() {
                        if on {
                            return Some((i, r, Part::Edge(s)));
                        }
                    }
                }
            }
        }
        // сортировка устойчивая: при равной площади выбранная рамка остаётся первой
        list.sort_by(|a, b| ((a.1[2] - a.1[0]) * (a.1[3] - a.1[1])).total_cmp(&((b.1[2] - b.1[0]) * (b.1[3] - b.1[1]))));
        for (i, r) in list {
            let [x0, y0, x1, y1] = r;
            if x0 - tx <= x && x <= x1 + tx && y0 - ty <= y && y <= y1 + ty {
                return Some((i, r, Part::Body));
            }
        }
        None
    }

    fn apply_grab(&mut self, x: f64, y: f64) {
        let Some(g) = self.grab else { return };
        match g {
            Grab::Move(i, p0, r) => {
                let (dx, dy) = (x - p0[0], y - p0[1]);
                let (w, h) = (r[2] - r[0], r[3] - r[1]);
                let nx = (r[0] + dx).clamp(0.0, (1.0 - w).max(0.0));
                let ny = (r[1] + dy).clamp(0.0, (1.0 - h).max(0.0));
                self.e.set_rect(i, [nx, ny, nx + w, ny + h]);
            }
            Grab::Size(i, a) => {
                if self.e.mode == "split" && self.e.rects[i].free {
                    let r = [a[0].min(x), a[1].min(y), a[0].max(x), a[1].max(y)];
                    if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                        self.e.set_rect(i, r);
                    }
                } else if matches!(self.e.mode.as_str(),"split"|"crop") {
                    let hh = if self.e.mode=="crop" {self.e.main_h()}else{self.e.heights(self.e.main_h())[i]} as f64;
                    let r = self.e.anchored(a[0], a[1], x, y, 1080.0 / hh);
                    // якорь у края ролика, а тянут наружу: места нет, рамка схлопнулась бы в ноль
                    if r[2] - r[0] >= 0.04 && r[3] - r[1] > 0.0 {
                        self.e.set_rect(i, r);
                    }
                } else {
                    let r = [a[0].min(x), a[1].min(y), a[0].max(x), a[1].max(y)];
                    if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                        self.e.crop = Some(r);
                    }
                }
            }
            Grab::Edge(i, side) => {
                // едет одна сторона: меняется только ширина или только высота; x и y уже зажаты в границы ролика
                if let Some((_, mut r)) = self.e.editable().into_iter().find(|q| q.0 == i) {
                    match side {
                        // сторона не заходит за противоположную и не выходит за ролик
                        0 => r[0] = x.min(r[2] - 0.04).max(0.0),
                        1 => r[2] = x.max(r[0] + 0.04).min(1.0),
                        2 => r[1] = y.min(r[3] - 0.04).max(0.0),
                        _ => r[3] = y.max(r[1] + 0.04).min(1.0),
                    }
                    self.e.set_rect(i, r);
                }
            }
            Grab::New(p0) => {
                let r = [p0[0].min(x), p0[1].min(y), p0[0].max(x), p0[1].max(y)];
                match self.e.mode.as_str() {
                    "fill" => self.e.fill_x = x,
                    "crop" => {
                        if r[2]-r[0] > 0.02 && r[3]-r[1] > 0.02 {
                            self.e.crop=Some(self.e.portrait_crop(r));
                        }
                    }
                    "split" => {
                        if self.e.rects[self.e.active].free {
                            if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                                self.e.rects[self.e.active].rect = r;
                            }
                        } else if r[2] - r[0] > 0.04 {
                            let hh = self.e.heights(self.e.main_h())[self.e.active] as f64;
                            self.e.rects[self.e.active].rect = self.e.aspect(r, 1080.0 / hh);
                        }
                    }
                    _ => self.e.crop = Some(r),
                }
            }
        }
        if self.need_blur() {
            self.make_blur();
        }
    }

    fn end_grab(&mut self) {
        if let Some(Grab::New(_)) = self.grab {
            if let Some(c) = self.e.crop {
                if !matches!(self.e.mode.as_str(),"fill"|"split"|"crop") && (c[2] - c[0] < 0.08 || c[3] - c[1] < 0.08) {
                    self.e.crop = None;
                }
            }
        }
        self.grab = None;
    }

    // ---------- шкала времени ----------

    /// Сдвиг начала клипа. Вырезанные куски и куски без звука привязаны к содержимому ролика,
    /// а хранятся в секундах от начала клипа: пересчитываем, чтобы они остались на тех же кадрах.
    fn move_start(&mut self, na: f64) {
        let d = na - self.e.a;
        self.e.a = na;
        if d.abs() > 1e-9 {
            for r in self.e.ranges.iter_mut() {
                r.t0 -= d;
                r.t1 -= d;
            }
            // Сохраняем привязку к исходному кадру и при обратной обрезке.
            for t in &mut self.e.texts { t.at -= d; }
            for b in &mut self.e.blurs { b.at -= d; }
        }
    }

    fn cached_transcript(&self)->Option<&[subs::Word]> {
        self.e.speech_origin.as_ref().filter(|origin|origin.covers(&self.e)).map(|_|self.e.words.as_slice())
    }

    fn verified_words(&self)->&[subs::Word] {
        self.cached_transcript().unwrap_or_default()
    }

    fn censor_evidence(&self)->Option<(&SpeechOrigin,&[subs::Word])> {
        if let Some((origin,words))=self.censor_words.as_ref().filter(|(origin,_)|origin.covers(&self.e)) {
            Some((origin,words))
        } else {
            self.e.speech_origin.as_ref().zip(self.cached_transcript())
        }
    }

    fn censor_transcript(&self)->Option<&[subs::Word]> {
        self.censor_evidence().map(|(_,words)|words)
    }

    fn restore_caption_marks(&mut self) {
        if self.e.mask_subtitles && self.e.caption_marks.is_empty() && self.censor_transcript().is_some() {
            let transcript = self.censor_words.as_ref().filter(|(o,_)|o.covers(&self.e)).map(|(_,words)|words.as_slice());
            self.e.match_existing_beeps(transcript);
        }
    }

    fn tag_speech_signals(&mut self,origin:&SpeechOrigin,ranges:&[edit::Range]) {
        let mut tags=std::mem::take(&mut self.e.speech_signals);
        tags.retain(|tag| self.e.ranges.iter().any(|r|tag.identifies(&self.e,r)));
        for r in ranges.iter().filter(|r|!r.cut&&r.beep>0.) {
            if !tags.iter().any(|tag|tag.identifies(&self.e,r)) {
                tags.push(SpeechSignal::new(origin,&self.e,r));
            }
        }
        self.e.speech_signals=tags;
    }

    fn is_stale_signal(&self,r:&edit::Range)->bool {
        let tags=&self.e.speech_signals;
        if !tags.iter().any(|tag|tag.identifies(&self.e,r)) { return false; }
        let source=SpeechOrigin::capture(&self.e);
        tags.iter().any(|tag|tag.identifies(&self.e,r) && !tag.belongs_to(source.as_ref()))
    }

    fn words_for_censor(&self) -> &[subs::Word] {
        self.censor_transcript().unwrap_or_default()
    }

    fn visual_review_note(&self,mode:analysis_scope::VisualMode)->Option<&'static str> {
        match &self.e.visual_coverage {
            Some(coverage) if !coverage.is_current(&self.e,mode) =>
                Some("Исходник, отрезок, раскладка или режим изменились. Прежние области сохранены, но актуальная 18+ проверка ещё не пройдена."),
            None if self.e.blurs.iter().any(|b|b.auto) =>
                Some("Прежние области сохранены. Нет подтверждения, что 18+ проверка покрыла текущий отрезок."),
            _ => None,
        }
    }

    fn speech_note(&self)->Option<&'static str> {
        let current=(!self.e.speech_signals.is_empty()).then(||SpeechOrigin::capture(&self.e)).flatten();
        if self.e.speech_signals.iter().any(|tag|!tag.belongs_to(current.as_ref()) &&
            self.e.ranges.iter().any(|r|tag.identifies(&self.e,r))) {
            Some("Некоторые сигналы относятся к прежней озвучке. Они не удалены: проверь эти участки на текущей дорожке.")
        } else if self.e.speech_origin.as_ref().is_some_and(|o|!o.matches_track(&self.e)) {
            Some("Субтитры и уже добавленные сигналы сохранены. Они могли относиться к прежней озвучке, проверь их. Для автоматических подсказок распознай текущую дорожку.")
        } else if (!self.e.words.is_empty() || self.e.speech_origin.is_some())
            && self.cached_transcript().is_none()
        {
            Some("Нет подтверждённого распознавания для всего отрезка. Субтитры и сигналы не менялись.")
        } else {None}
    }

    fn censor_count(&mut self) -> usize {
        if self.censor_transcript().is_none() {
            self.censor_matches=None;
            return 0;
        }
        let revision = crate::user_words::revision();
        if let Some(matches) = &self.censor_matches {
            if matches.current(&self.e, revision) { return matches.proposed.len(); }
        }
        let proposed = censor::suggested(self.words_for_censor(), self.e.a, self.e.b, &self.e.ranges);
        let count = proposed.len();
        self.censor_matches = Some(CensorMatches {
            revision, trim: (self.e.a, self.e.b),
            occupied: self.e.ranges.iter().map(|r| (r.t0, r.t1)).collect(),
            proposed,
        });
        count
    }

    fn select_beep(&mut self, index: usize) {
        self.time_sel = Some(TimeSel::Range(index));
        if self.tracks_expanded {
            self.tracks_sidebar_tab = 0;
            self.tracks_sidebar = true;
        }
    }

    fn apply_suggested_beeps(&mut self) {
        if self.censor_count() == 0 { return; }
        let Some(mut found) = self.censor_matches.take() else { return };
        let count = found.proposed.len();
        let first = self.e.ranges.len();
        let at = self.e.a + found.proposed[0].t0;
        for r in &mut found.proposed { r.sound = self.beep_sound; }
        if let Some(origin)=self.censor_evidence().map(|(origin,_)|origin.clone()) {
            self.tag_speech_signals(&origin,&found.proposed);
        }
        let transcript = self.censor_words.as_ref().filter(|(o,_)|o.covers(&self.e)).map(|(_,words)|words.as_slice());
        self.e.add_speech_beeps(found.proposed, transcript);
        self.select_beep(first);
        self.seek_preview(at);
        self.zoom_timeline((self.timeline_length() / 12.0 / self.timeline_zoom).max(1.0), self.timeline_position(), Some(0.45));
        self.say(format!("Сигналов добавлено: {count}. Проверь границы на слух."));
    }

    fn add_beep(&mut self) {
        let abs = self.player.now_pos().clamp(self.e.a, self.e.b);
        let span = self.e.span();
        let here = (abs - self.e.a).min((span - 0.1).max(0.0));
        let word = self.words_for_censor().iter().find(|w| w.t0 <= abs && abs < w.t1).cloned();
        let (t0,t1) = word.as_ref()
            .map(|w| ((w.t0 - 0.055 - self.e.a).max(0.),(w.t1 + 0.075 - self.e.a).min(span)))
            .unwrap_or((here,(here+0.5).min(span)));
        self.e.ranges.push(edit::Range { t0, t1, cut:false, beep:censor::DEFAULT, sound:self.beep_sound });
        if let Some(word) = word { self.e.remember_caption_word(word); }
        self.select_beep(self.e.ranges.len()-1);
    }

    /// Новый кусок на месте просмотра: 2 секунды, сразу выбран.
    fn add_range(&mut self, cut: bool) {
        let span = self.e.span();
        let here = ((self.player.now_pos() - self.e.a).clamp(0.0, span) * 10.0).round() / 10.0;
        let t0 = here.min((span - 0.5).max(0.0));
        self.e.ranges.push(edit::Range { t0, t1: (t0 + 2.0).min(span), cut, beep: 0.0, sound: Default::default() });
        self.time_sel = Some(TimeSel::Range(self.e.ranges.len() - 1));
    }

    /// «Добавить аудио»: файл с компьютера идёт под клипом. Настройки прежнего файла сохраняются.
    fn pick_music(&mut self) {
        let exts: Vec<&str> = [edit::AUD_EXT, edit::VID_EXT].concat();
        let Some(f) = rfd::FileDialog::new().add_filter("Аудио и видео", &exts).pick_file() else { return };
        let path = f.to_string_lossy().to_string();
        let (dur, _, has_sound) = crate::ff::probe(&path);
        if !has_sound {
            self.say("В этом файле нет звука. Выбери другой.");
            return;
        }
        self.add_sound(path,dur);
    }

    fn add_sound(&mut self,path:String,dur:f64){
        let old = self.e.music.take();
        self.e.music = Some(edit::Music { path, vol: old.as_ref().map(|m| m.vol).unwrap_or(0.5), at: old.as_ref().map(|m| m.at).unwrap_or(0.0), from: 0.0, dur, repeat: old.as_ref().is_some_and(|m| m.repeat), length: old.and_then(|m| m.length) });
        self.music_audio = None;
        self.time_sel = Some(TimeSel::Music);
    }

    fn timeline_length(&self) -> f64 {
        (self.e.dur + self.e.pauses().iter().map(|(_, d)| *d).sum::<f64>()).max(0.01)
    }

    fn timeline_position(&self) -> f64 {
        if let Some(pos) = self.scrub { return pos; }
        if let Some(hold) = self.bn_hold {
            if let Some(banner) = self.e.banners.get(hold.index) {
                let elapsed = hold.time(self.e.speed).min(banner.d);
                return self.e.a + banner.t + self.e.shift(hold.index) + elapsed;
            }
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

    fn timeline_with_ruler(&mut self, ui: &mut Ui, p: &Pal, width: f32, mut pinned: Option<tracks::PinnedRuler<'_>>) {
        // Classic remains a single surface. The timeline-first layout paints the ruler
        // and trim lane outside the vertical scroller but uses the same horizontal transform.
        let skipped = if pinned.is_some() { tracks::RULER_HEIGHT } else { 0.0 };
        let (body, body_resp) = ui.allocate_exact_size(vec2(width, self.line_h()-skipped), Sense::click_and_drag());
        let r = Rect::from_min_max(body.min - vec2(0.,skipped),body.max);
        let header = pinned.as_ref().map_or(r, |head| head.response.rect);
        let ruler_resp = pinned.as_ref().map_or_else(||body_resp.clone(), |head|head.response.clone());
        let resp = if pinned.is_some() { ruler_resp.union(body_resp.clone()) } else { body_resp.clone() };
        let lane_pnt = ui.painter_at(body);
        let pnt = pinned.as_ref().map_or_else(||lane_pnt.clone(),|head|head.ui.painter_at(header));
        let pinned = pinned.as_mut().map(|head| &mut *head.ui);
        let sticky = pinned.is_some();
        let body_clip = body.intersect(ui.clip_rect());
        self.register_timeline(body_clip);
        if sticky {self.register_timeline(header.intersect(pnt.clip_rect()));}
        let over_body = |at: Pos2| !sticky || body_clip.contains(at);
        let pointer_within = |at: Pos2| if sticky {
            header.intersect(pnt.clip_rect()).contains(at) || body_clip.contains(at)
        } else { r.contains(at) };
        self.lane_hint=None;
        let dur = self.timeline_length();
        let source_length = self.e.dur.max(0.01);
        let trim_start = self.e.a;
        let pauses = self.e.pauses();
        let (l, rr) = (r.left() + 8.0, r.right() - 8.0);
        let pixels = (rr - l).max(1.0) as f64;
        self.timeline_wheel(ui,&resp,l,pixels,dur);
        let ruler_rect = Rect::from_min_max(header.min,pos2(r.right(),header.top()+21.0));
        let ruler_focused=self.timeline_ruler_keys(pinned.as_deref().unwrap_or(&*ui),&ruler_resp,ruler_rect,dur);
        // Пока тянут паузу, не меняем под мышью масштаб и видимый участок.
        let visible = if let Some(LineDrag::Banner(_,_,_,_,scale)) = self.line_drag {
            pixels * scale
        } else {
            let visible = dur / self.timeline_zoom;
            self.timeline_start = self.timeline_start.clamp(0.0, (dur - visible).max(0.0));
            visible
        };
        let from = self.timeline_start;
        let output_x = |t: f64| l + (pixels * (t - from) / visible) as f32;
        let x = |t: f64| output_x(inserted_time(t, trim_start, &pauses));
        // Одна геометрия для отрисовки, наведения и захвата. На правом конце
        // шкалы расширяем короткую полоску влево, оставляя место для ручки.
        let bar = |a:f32, b:f32| {
            if a >= l && b <= rr && a <= rr && b >= l && b - a < 6.0 {
                let left = a.min(rr-6.0).max(l);
                (left, (left+6.0).min(rr))
            } else { (a,b) }
        };
        let output_time = |px: f32| (from + (px - l) as f64 / pixels * visible).clamp(0.0, dur);
        let tt = |px: f32| source_time(output_time(px), trim_start, &pauses).clamp(0., source_length);
        let ruler = header.top() + 12.0;
        let track = Rect::from_min_max(pos2(l, header.top() + 20.0), pos2(rr, header.top() + 40.0));
        let rows = self.video_rows(r);
        let row_rect = |kind:Lane,index:Option<usize>| rows.iter().find(|row|row.kind==kind && row.index==index)
            .map(|row|row.rect).unwrap_or(Rect::NOTHING);
        let lane_s = row_rect(Lane::Sub,None);
        let lane_m = row_rect(Lane::Music,Some(0));
        // метки времени
        let label_space = if from + visible >= 3600.0 { 72.0 } else { 56.0 };
        let step = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0]
            .into_iter().find(|s| pixels / (visible / s) >= label_space).unwrap_or(7200.0);
        let mut t = (from / step - 1e-8).ceil() * step;
        while t <= (from + visible).min(dur) + 1e-6 {
            let xx = output_x(t);
            pnt.line_segment([pos2(xx, ruler + 2.0), pos2(xx, ruler + 6.0)], Stroke::new(1.0, p.muted));
            let label = pnt.layout_no_wrap(t_fmt(t).trim_end_matches(".0").to_string(), w::f(10.5), p.muted);
            let tx = (xx + 3.0).min(r.right() - label.size().x - 2.0);
            pnt.galley(pos2(tx, ruler - 1.0 - label.size().y), label, p.muted);
            t += step;
        }
        let kept = Rect::from_min_max(pos2(x(self.e.a), track.top()), pos2(x(self.e.b), track.bottom()));
        if p.glass {
            w::glass_interval(&pnt,p,track,kept);
        } else {
            pnt.rect_filled(track, CornerRadius::same(6), p.soft);
            pnt.rect_filled(kept, CornerRadius::same(6), p.accent.gamma_multiply(0.85));
        }
        let mut marker_jump=None;
        for (i,&time) in self.e.markers.iter().enumerate() {
            if !time.is_finite() || !(0.0..=source_length).contains(&time) {continue}
            let px=x(time);
            if px<l || px>rr {continue}
            let center=pos2(px,track.top()+2.);
            let near = ui.input(|inp|inp.pointer.hover_pos().is_some_and(|pt|center.distance(pt)<7.));
            let marker_ui = pinned.as_deref().unwrap_or(&*ui);
            let phase = w::symbol_phase(marker_ui, ruler_resp.id.with(("marker", time.to_bits(), i)),
                near && ruler_resp.enabled() && marker_ui.rect_contains_pointer(header));
            // The point indicates an exact frame. Only extend it vertically.
            let tip = 3. + 3.4 * (std::f32::consts::PI * phase).sin().powi(2);
            pnt.add(egui::Shape::convex_polygon(vec![center-vec2(4.,4.),center+vec2(4.,-4.),center+vec2(0.,tip)],p.text,Stroke::new(0.9,p.bg)));
            if near {
                self.lane_hint=Some(format!("Маркер {} · {}   {}",i+1,t_fmt(time),self.keys.hint(KeyAction::Marker,"Снять")));
                if ui.input(|inp| inp.pointer.primary_clicked()){marker_jump=Some(time)}
            }
        }
        for t in sequence::boundaries(&self.e) {
            let at=x(t);
            if at>track.left() && at<track.right(){pnt.line_segment([pos2(at,track.top()),pos2(at,track.bottom())],Stroke::new(2.,p.bg));}
        }
        // вырезанное — тёмная «дыра» со штриховкой вместо полосы клипа; без звука — приглушённая нижняя треть.
        // У каждого куска видны края, за которые его тянут, а над ним при наведении — кнопка, которая его убирает
        let hover0 = resp.hover_pos();
        let (a0, b0) = (self.e.a, self.e.b);
        // Если граница клипа и кусок совпадают, верх ручки оставляем для
        // обрезки клипа, нижняя часть дорожки отвечает за сам кусок.
        let near_trim = |px:f32| (px-x(a0)).abs().min((px-x(b0)).abs()) <= 10.0;
        let head_x = output_x(self.timeline_position());
        let on_head = |p:Pos2| (p.x-head_x).abs() <= 7.0 && (header.top()+11.0..=header.top()+22.0).contains(&p.y);
        let geom = |rg: &edit::Range| -> Option<(f32, f32)> {
            let (g0, g1) = ((a0 + rg.t0).clamp(a0, b0), (a0 + rg.t1).clamp(a0, b0));
            (g1 - g0 > 0.01).then(|| bar(x(g0), x(g1)))
        };
        let range_bounds: Vec<_> = self.e.ranges.iter().map(|rg| geom(rg)
            .unwrap_or((f32::INFINITY, f32::INFINITY))).collect();
        let selected_range = match self.time_sel { Some(TimeSel::Range(i)) if !self.track_selection.many => Some(i), _ => None };
        let range_hit = |px: f32, py: f32| -> Option<(usize, u8)> {
            if (sticky && py > header.bottom()) || py < track.top() || py > track.bottom() + 2.0 || on_head(pos2(px,py))
                || (near_trim(px) && py < track.top()+8.0) {
                return None;
            }
            lane_hit(&range_bounds, selected_range, px, l, rr)
        };
        // кнопка «убрать кусок»: кружок над серединой куска
        let kill_at = |x0: f32, x1: f32| pos2((x0 + x1) / 2.0, track.top() - 12.0);
        let hot_range = hover0.and_then(|h| {
            if sticky && !header.contains(h) { return None; }
            if h.y >= track.top() { return range_hit(h.x, h.y).map(|(i,_)| i); }
            (0..self.e.ranges.len()).rev().find(|&i| geom(&self.e.ranges[i]).is_some_and(|(x0, x1)| {
                let zone = Rect::from_min_max(pos2(x0 - 4.0, track.top() - 22.0), pos2(x1 + 4.0, track.bottom() + 2.0));
                zone.contains(h) && (h.y >= track.top() - 2.0 || (h.x - (x0 + x1) / 2.0).abs() <= 12.0)
            }))
        });
        for (i, rg) in self.e.ranges.iter().enumerate() {
            let Some((x0, x1)) = geom(rg) else { continue };
            let gr = Rect::from_min_max(pos2(x0, track.top()), pos2(x1, track.bottom()));
            let on = selected_range == Some(i);
            let hot = hot_range == Some(i);
            if rg.cut {
                pnt.rect_filled(gr, CornerRadius::same(2), w::lerp(p.field, Color32::BLACK, 0.35));
                let viewport = gr.intersect(header);
                let gp = pnt.with_clip_rect(viewport);
                let mut sx = gr.left() - gr.height() + ((viewport.left() - gr.left()) / 7.0).floor().max(0.0) * 7.0;
                while sx < viewport.right() {
                    gp.line_segment([pos2(sx, gr.bottom()), pos2(sx + gr.height(), gr.top())], Stroke::new(1.0, Color32::from_white_alpha(60)));
                    sx += 7.0;
                }
            } else if rg.beep > 0.0 {
                let area=Rect::from_min_max(pos2(gr.left(),gr.center().y-2.0),gr.max);
                pnt.rect_filled(area,CornerRadius::same(2),Color32::from_rgb(255,184,80));
                if area.width()>22.0 && !(on||hot) {
                    let label=if area.width()>58.0 {"Сигнал"} else {"Пик"};
                    pnt.with_clip_rect(area.intersect(header)).text(area.center(),Align2::CENTER_CENTER,label,w::fb(10.0),Color32::BLACK);
                }
            } else {
                let low = Rect::from_min_max(pos2(gr.left(), gr.bottom() - gr.height() * 0.4), gr.max);
                pnt.rect_filled(low, CornerRadius::same(2), w::lerp(p.accent, Color32::BLACK, 0.6));
                // перечёркнутая линия звука: видно, что здесь тишина
                let c = low.center();
                if low.width() > 14.0 {
                    pnt.line_segment([pos2(c.x - 5.0, c.y), pos2(c.x + 5.0, c.y)], Stroke::new(1.5, Color32::from_white_alpha(170)));
                    pnt.line_segment([pos2(c.x - 4.0, c.y + 3.0), pos2(c.x + 4.0, c.y - 3.0)], Stroke::new(1.5, Color32::from_white_alpha(170)));
                }
            }
            // края: тонкая черта у всех, заметная ручка у выбранного и под мышью
            if on || hot {
                let mut handles = gr;
                if near_trim(x0) || near_trim(x1) { handles.min.y = track.top()+8.0; }
                grips(&pnt, handles, (x0,x1), l, rr, p.text);
            } else {
                for ex in [gr.left(), gr.right()] {
                    pnt.line_segment([pos2(ex, gr.top() + 3.0), pos2(ex, gr.bottom() - 3.0)], Stroke::new(2.0, Color32::from_white_alpha(150)));
                }
            }
            if on {
                pnt.rect_stroke(gr, CornerRadius::same(2), Stroke::new(1.5, p.text), StrokeKind::Outside);
            }
            self.track_selection.outline(&pnt, gr, p, track_selection::Object::Range(i));
            // пока тянут край, над куском видно, откуда докуда он и сколько длится; иначе длина внутри куска
            let dragging_edge = matches!(self.line_drag, Some(LineDrag::Range(j, m, _)) if j == i && m != 0);
            if dragging_edge {
                let txt = format!("{:.1}–{:.1} · {:.1} с", rg.t0, rg.t1, rg.t1 - rg.t0);
                let g = pnt.layout_no_wrap(txt, w::fb(10.5), p.text);
                let pr = Rect::from_center_size(pos2(gr.center().x.clamp(l + g.size().x / 2.0 + 6.0, rr - g.size().x / 2.0 - 6.0), track.top() - 11.0), g.size() + vec2(10.0, 4.0));
                pnt.rect_filled(pr, CornerRadius::same(4), p.field);
                pnt.galley(pr.center() - g.size() / 2.0, g, p.text);
            } else {
                if (on || hot) && gr.width() >= 44.0 {
                    pnt.text(gr.center(), Align2::CENTER_CENTER, format!("{:.1} с", rg.t1 - rg.t0), w::fb(10.5), p.text);
                }
                if (on || hot) && (hot || hover0.is_some_and(|h|h.distance(kill_at(x0,x1))<14.0)) {
                    let kc = kill_at(x0, x1);
                    let over = hover0.is_some_and(|h| h.distance(kc) <= 10.0);
                    pnt.circle_filled(kc, 9.0, if over { Color32::from_rgb(0xe5, 0x48, 0x4d) } else { Color32::from_rgb(0x2a, 0x2a, 0x2e) });
                    // тонкий светлый ободок: на тёмной шкале тёмный кружок без него теряется
                    pnt.circle_stroke(kc, 9.0, Stroke::new(1.0, Color32::from_white_alpha(if over { 0 } else { 110 })));
                    w::icon_hover_for(pinned.as_deref().unwrap_or(ui), kc, '\u{e4f6}', 12., Color32::WHITE, resp.id.with(("remove-range", i)), resp.enabled() && over);
                    if over {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
            }
        }
        let (ca, cb) = (self.e.a, self.e.b);
        let audio: Vec<_> = self.e.music.iter().map(|m| bar(x((ca+m.at).min(cb)), x((ca+m.at+m.plays()).min(cb)))).collect();
        let overlay_bar = |at,length| {
            let (a,b) = Timing { at, length }.bounds((cb-ca).max(0.));
            if b <= a { (l-40.,l-40.) } else { bar(x(ca+a),x(ca+b)) }
        };
        let texts: Vec<_> = self.e.texts.iter().map(|t| overlay_bar(t.at,t.length)).collect();
        let blurs: Vec<_> = self.e.blurs.iter().map(|b| overlay_bar(b.at,b.length)).collect();
        let subtitles: Vec<_> = self.e.subs.iter().map(|ph| bar(x(ph.t0.min(source_length)),x(ph.t1.min(source_length)))).collect();
        let banners: Vec<_> = self.e.banners.iter().enumerate().map(|(i,b)| {
            let at = (ca+b.t).min(cb) + self.e.shift(i);
            bar(output_x(at), output_x((at+b.d).min(dur)))
        }).collect();
        let solo = !self.track_selection.many;
        let selected_text = if let Some(Layer::Text(i)) = self.e.layer.filter(|_|solo) { Some(i) } else { None };
        let selected_banner = if let Some(Layer::Banner(i)) = self.e.layer.filter(|_|solo) { Some(i) } else { None };
        let selected_audio = (solo && self.time_sel == Some(TimeSel::Music)).then_some(0);
        let selected_blur = if let Some(Layer::Blur(i)) = self.e.layer.filter(|_|solo) { Some(i) } else { None };
        // Не выбираем дорожку второй раз по Y. Между соседними полосами
        // зоны захвата касаются друг друга ровно на одном пикселе.
        let selected_sub=self.sub_sel.filter(|_|solo);
        let lane = |pos: Pos2| {
            if !over_body(pos) { return None; }
            for row in rows.iter().filter(|r|r.kind==Lane::Blur && r.index==selected_blur)
                .chain(rows.iter().filter(|r|r.kind!=Lane::Blur || r.index!=selected_blur)) {
                if !row.rect.expand2(vec2(8.,2.)).contains(pos) { continue; }
                let (items,sel) = match row.kind {
                    Lane::Banner => (&banners,selected_banner),
                    Lane::Text => (&texts,selected_text),
                    Lane::Blur => (&blurs,selected_blur),
                    Lane::Music => (&audio,selected_audio),
                    Lane::Sub => {
                        if let Some((i,mode))=lane_hit(&subtitles,selected_sub,pos.x,l,rr) {
                            return Some((row.kind,i,mode));
                        }
                        continue;
                    }
                };
                if let Some(i) = row.index {
                    let one = &items[i..=i];
                    if let Some((_,mode)) = lane_hit(one,(sel==Some(i)).then_some(0),pos.x,l,rr) {
                        return Some((row.kind,i,mode));
                    }
                }
            }
            None
        };
        let hot = hover0.and_then(lane);
        let hovered = |row:Lane,i:usize| hot.is_some_and(|(kind,j,_)| kind == row && i == j);
        if let Some(h) = hover0.filter(|h| !self.has_scene_lane() || h.y < r.bottom()-28.) {
            let mode = hot.map(|(_,_,m)| m).or_else(|| range_hit(h.x,h.y).map(|(_,m)| m));
            let trim = (!sticky || header.contains(h)) && !on_head(h) && h.y >= track.top() && h.y <= track.bottom()+3.0 && near_trim(h.x);
            let (cursor, help) = if mode == Some(0) {
                (egui::CursorIcon::Grab, "Тяни за середину, чтобы сдвинуть фрагмент")
            } else if mode.is_some() {
                (egui::CursorIcon::ResizeHorizontal, "Тяни край, чтобы изменить длину")
            } else if trim {
                (egui::CursorIcon::ResizeHorizontal, "Тяни за ручку обрезки клипа")
            } else { (egui::CursorIcon::ResizeHorizontal, "Нажми или тяни для перемотки. Ctrl+колесо меняет масштаб.") };
            if self.line_drag.is_none() {
                let over_x = hot_range.is_some_and(|i| geom(&self.e.ranges[i]).is_some_and(|(x0,x1)| h.distance(kill_at(x0,x1)) <= 9.0))
                    && (h.y < header.top()+11.0 || (h.x-output_x(self.timeline_position())).abs() > 7.0);
                let label = hot.and_then(|(kind,i,_)| {
                    let path = match kind {
                        Lane::Text => return Some(self.e.texts.get(i)?.text.clone()),
                        Lane::Sub => return Some(self.e.caption_text(self.e.subs.get(i)?).into_owned()),
                        Lane::Blur => return Some(format!("Размытие · область {}", i+1)),
                        Lane::Banner => &self.e.banners.get(i)?.path,
                        Lane::Music => &self.e.music.as_ref()?.path,
                    };
                    Some(media_label(Path::new(path),true))
                });
                if over_x {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if sticky {
                        self.lane_hint=Some("Убрать отметку и вернуть фрагмент".into());
                    } else { body_resp.clone().on_hover_text("Убрать отметку и вернуть фрагмент"); }
                } else {
                    ui.ctx().set_cursor_icon(cursor);
                    if sticky {
                        let action=if mode==Some(0) {"Перетащи · Alt: без привязки"}
                            else if mode.is_some() || trim {"Потяни край · Alt: без привязки"}
                            else {"Щелчок: перемотка · Ctrl+колесо: масштаб"};
                        self.lane_hint=Some(label.map_or_else(||action.into(),|name|format!("{action}  ·  {}",name.replace(['\r','\n']," "))));
                    } else {
                        let mut hint = label.map_or_else(|| help.to_owned(), |name| format!("{name}\n{help}"));
                        if mode.is_some() || trim { hint.push_str("\nКрая притягиваются к другим дорожкам. Для движения без привязки держи Alt до отпускания мыши."); }
                        body_resp.clone().on_hover_text(hint);
                    }
                }
            }
        }
        // дорожка аудио
        if let Some(m) = &self.e.music {
            if p.glass {w::paint_control_surface(&lane_pnt,lane_m,p,6);}
            else {lane_pnt.rect_filled(lane_m, CornerRadius::same(6), p.soft.gamma_multiply(0.55));}
            let (x0, x1) = audio[0];
            let mr = Rect::from_min_max(pos2(x0, lane_m.top() + 3.0), pos2(x1, lane_m.bottom() - 3.0));
            let col = Color32::from_rgb(0x2e, 0xc4, 0xb6);
            let on = selected_audio.is_some();
            if p.glass {
                w::glass_piece(&lane_pnt, p, mr, 5., if on {1.} else {0.22}, Some(col));
            } else {
                lane_pnt.rect_filled(mr, CornerRadius::same(4), col.gamma_multiply(if on { 0.75 } else { 0.45 }));
                lane_pnt.rect_filled(Rect::from_min_max(mr.min, pos2(mr.left() + 4.0, mr.bottom())), CornerRadius::same(2), col);
            }
            let name = Path::new(&m.path).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            lane_label(&lane_pnt,mr,&name,p.text);
            if on {
                lane_pnt.rect_stroke(mr, CornerRadius::same(4), Stroke::new(1.5, p.text), StrokeKind::Outside);
            }
            if on || hovered(Lane::Music,0) { grips(&lane_pnt,mr,audio[0],l,rr,p.text); }
            self.track_selection.outline(&lane_pnt,mr,p,track_selection::Object::Music);
        }
        let mut drew_auto=false;
        for row in rows.iter().filter(|r|r.kind!=Lane::Blur || r.index!=selected_blur)
            .chain(rows.iter().filter(|r|r.kind==Lane::Blur && r.index==selected_blur)) {
            let lane = row.rect;
            if row.kind == Lane::Music { continue; }
            let auto=row.kind==Lane::Blur && row.index.is_some_and(|i|self.e.blurs[i].auto);
            if !auto || !drew_auto {
                if p.glass {w::paint_control_surface(&lane_pnt,lane,p,6);}
                else {lane_pnt.rect_filled(lane,6.,p.soft.gamma_multiply(0.55));}
            }
            drew_auto |= auto;
            let Some(i) = row.index else {
                let name = match row.kind { Lane::Text=>"надписи", Lane::Banner=>"медиа", _=>continue };
                lane_pnt.text(lane.left_center()+vec2(8.,0.),Align2::LEFT_CENTER,name,w::f(11.),p.muted);
                continue;
            };
            let (ends,sel,col,name) = match row.kind {
                Lane::Text => (texts[i],selected_text,Color32::from_rgb(0x5a,0xa9,0xff),self.e.texts[i].text.clone()),
                Lane::Blur if auto => (blurs[i],selected_blur,if self.e.blurs[i].review{Color32::from_rgb(255,176,65)}else{w::mark(p)},"18+".into()),
                Lane::Blur => (blurs[i],selected_blur,Color32::from_rgb(0xba,0x88,0xff),format!("Размытие {}",i+1)),
                _ => continue,
            };
            let (x0,x1) = ends;
            if x1 < l || x0 > rr { continue; }
            let rect = Rect::from_min_max(pos2(x0,lane.top()+3.),pos2(x1,lane.bottom()-3.));
            let on = sel == Some(i);
            if p.glass {
                w::glass_piece(&lane_pnt, p, rect, 5., if on {1.} else {0.22}, Some(col));
            } else {
                lane_pnt.rect_filled(rect,4.,if on {w::lerp(p.soft,col,0.64)} else {col.gamma_multiply(0.32)});
                lane_pnt.rect_filled(Rect::from_min_max(rect.min,pos2(rect.left()+4.,rect.bottom())),2.,col);
            }
            lane_label(&lane_pnt,rect,&name,p.text);
            if on { lane_pnt.rect_stroke(rect,4.,Stroke::new(1.5,p.text),StrokeKind::Outside); }
            if on || hovered(row.kind,i) { grips(&lane_pnt,rect,ends,l,rr,p.text); }
            self.track_selection.outline(&lane_pnt,rect,p,track_selection::Track::row(row,&self.e).object(i));
        }
        // баннеры
        for (i, bn) in self.e.banners.iter().enumerate() {
            let lane_b = row_rect(Lane::Banner,Some(i));
            let (x0,x1) = banners[i];
            let br = Rect::from_min_max(pos2(x0, lane_b.top() + 3.0), pos2(x1, lane_b.bottom() - 3.0));
            let media = if bn.pause { Color32::from_rgb(0xff, 0x7a, 0x59) } else { Color32::from_rgb(0xf5, 0xc5, 0x42) };
            let ink = if p.glass {
                w::glass_piece(&lane_pnt, p, br, 5., if selected_banner == Some(i) {1.} else {0.22}, Some(media));
                p.text
            } else {
                lane_pnt.rect_filled(br, CornerRadius::same(4), media);
                Color32::from_rgb(40, 24, 10)
            };
            let name = media_label(Path::new(&bn.path),false);
            lane_label(&lane_pnt,br,&name,ink);
            if selected_banner == Some(i) {
                lane_pnt.rect_stroke(br, CornerRadius::same(4), Stroke::new(1.5, p.text), StrokeKind::Outside);
            }
            if selected_banner == Some(i) || hovered(Lane::Banner,i) { grips(&lane_pnt,br,banners[i],l,rr,p.text); }
            self.track_selection.outline(&lane_pnt,br,p,track_selection::Object::Banner(i));
        }
        // фразы субтитров: середину тянут, чтобы сдвинуть, края — чтобы растянуть
        let hover = body_resp.hover_pos();
        for (i, ph) in self.e.subs.iter().enumerate() {
            let (x0, x1) = subtitles[i];
            let sr = Rect::from_min_max(pos2(x0, lane_s.top() + 3.0), pos2(x1, lane_s.bottom() - 3.0));
            let on = selected_sub == Some(i);
            let hot = hover.is_some_and(|h| sr.expand(2.0).contains(h));
            let ink = if p.glass {
                w::glass_piece(&lane_pnt, p, sr, 5., if on {1.} else if hot {0.54} else {0.16}, Some(p.ok));
                p.text
            } else {
                lane_pnt.rect_filled(sr, CornerRadius::same(5), if on { p.ok } else { w::lerp(p.ok.gamma_multiply(0.55), p.ok, if hot { 0.4 } else { 0.0 }) });
                if !on && p.dark { Color32::from_gray(241) } else { Color32::from_rgb(10, 30, 20) }
            };
            if lane_pnt.clip_rect().intersects(sr) { lane_label(&lane_pnt,sr,&self.e.caption_text(ph),ink); }
            if on {
                lane_pnt.rect_stroke(sr, CornerRadius::same(5), Stroke::new(1.5, p.text), StrokeKind::Outside);
            }
            if on || hovered(Lane::Sub,i) { grips(&lane_pnt,sr,subtitles[i],l,rr,p.text); }
            self.track_selection.outline(&lane_pnt,sr,p,track_selection::Object::Sub(i));
        }
        for t in [ca, cb] {
            let edge = x(t);
            let overlap = self.e.ranges.iter().filter_map(geom).any(|(a,b)| edge >= a-10.0 && edge <= b+10.0);
            let bottom = if overlap { track.top()+8.0 } else { track.bottom()+3.0 };
            let grip = Rect::from_min_max(pos2(edge-4.5, track.top()-3.0), pos2(edge+4.5, bottom));
            pnt.rect_filled(grip, CornerRadius::same(3), p.text);
            let delta = vec2(0.0, if overlap { 2.5 } else { 5.0 });
            let stroke = Stroke::new(1.3, w::legible_ink(p.card,p.text));
            // The seek line often coincides with the left trim point.
            // Keep both handles readable even when its centre is covered.
            for x in [-2.1,2.1] {
                let centre = grip.center() + vec2(x,0.);
                pnt.line_segment([centre-delta,centre+delta],stroke);
            }
        }
        let primary = egui::PointerButton::Primary;
        let (down, pressed, pointer, origin) = ui.input(|i| (i.pointer.primary_down(), i.pointer.button_pressed(primary),
            i.pointer.interact_pos(), i.pointer.press_origin()));
        let begin = (pressed && resp.is_pointer_button_down_on()) || resp.drag_started_by(primary) || resp.clicked_by(primary);
        let scene_row=Rect::from_min_max(pos2(l,r.bottom()-28.),pos2(rr,r.bottom()-4.));
        let scene_hit=self.has_scene_lane() && origin.or(pointer).is_some_and(|pp|over_body(pp) && scene_row.contains(pp));
        use track_selection::{Object,Track};
        let actual_scenes = self.has_scene_lane();
        let selectable = resp.enabled() && self.timeline_tools.open.is_none()
            && ui.memory(|m|m.is_above_modal_layer(resp.layer_id))
            && !self.track_selection.suspended && !self.library.open
            && self.picking_bg.is_none() && ui.input(|i|i.focused);
        let row_shortcut = selectable && !ui.ctx().text_edit_focused();
        let studio_hit=self.studio_lanes(ui,p,r,x,tt,output_x,output_time,begin&&selectable&&origin.or(pointer).is_some_and(over_body),down,pointer,origin);
        let mut focus_rows = vec![(Track::Source,track)];
        for row in &rows {
            let key=Track::row(row,&self.e);
            if !focus_rows.iter().any(|(t,_)|*t==key) { focus_rows.push((key,row.rect)); }
        }
        if actual_scenes { focus_rows.push((Track::Scenes,scene_row)); }
        let primary_press = || ui.input(|i| i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, modifiers, .. } => Some(*modifiers),
            _=>None,
        }));
        if selectable && pressed && (resp.is_pointer_button_down_on() || resp.clicked_by(primary)) {
            self.track_selection.gesture=primary_press().and_then(track_selection::selection_modifier);
        }
        let gesture=self.track_selection.gesture;
        let mut focus_target = None;
        if selectable && begin && !studio_hit {
            if let Some(pp)=origin.or(pointer).filter(|pos|pointer_within(*pos)) {
                let lane_object = lane(pp).and_then(|(kind,index,_)|rows.iter()
                    .find(|row| row.kind==kind && (kind==Lane::Sub || row.index==Some(index)))
                    .map(|row|{let key=Track::row(row,&self.e);(key,key.object(index))}));
                let range_object=range_hit(pp.x,pp.y).map(|(i,_)|(Track::Source,Object::Range(i)));
                let scene_object=(actual_scenes && (over_body(pp) && scene_row.contains(pp))).then(||{
                    let at=tt(pp.x); self.e.scenes.iter().rposition(|s|s.at<=at).map(|i|(Track::Scenes,Object::Scene(i)))
                }).flatten();
                let hit=range_object.or(lane_object).or(scene_object);
                let target=hit.map(|(key,_)|key).or_else(||focus_rows.iter().find(|(key,rect)|rect.contains(pp) && (!sticky || if *key==Track::Source { header.contains(pp) } else { over_body(pp) })).map(|(key,_)|*key));
                if target.is_some() { focus_target=target; } else {resp.request_focus();}
                match gesture {
                    None=>self.track_selection.single(hit),
                    Some(mode) if resp.clicked_by(primary)=>if let Some((track,obj))=hit {
                        self.track_selection.modify(mode,track,obj,&track.objects(&self.e));
                    },
                    Some(_)=>{}
                }
                ui.ctx().request_repaint();
            }
        }
        if actual_scenes {
            if sticky && body_resp.hover_pos().is_some_and(|at|scene_row.contains(at)) {
                self.lane_hint=Some("Сцены · щелчок: перейти · перетащи границу: изменить время".into());
            }
            self.scene_lane(ui,p,&body_resp,scene_row,x,tt,begin && scene_hit && gesture.is_none(),down,pointer,origin);
            for (i,s) in self.e.scenes.iter().enumerate() {
                let right=self.e.scenes.get(i+1).map_or(self.e.dur,|s|s.at);
                let area=Rect::from_min_max(pos2(x(s.at),scene_row.top()),pos2(x(right),scene_row.bottom())).intersect(scene_row);
                self.track_selection.outline(&lane_pnt,area,p,Object::Scene(i));
            }
        } else {self.scene_drag=None;}
        if selectable {
            self.track_selection.body=Some(resp.id);
            self.track_selection.owner=None;
            for (key,area) in focus_rows {
                let row_ui: &Ui = if key == Track::Source { pinned.as_deref().unwrap_or(&*ui) } else { &*ui };
                let row=key.access(row_ui,resp.id,area);
                if focus_target == Some(key) {row.request_focus();}
                if !row.has_focus() {continue}
                self.track_selection.owner=Some(row.id);
                ui.memory_mut(|m|m.set_focus_lock_filter(row.id,egui::EventFilter{escape:true,..Default::default()}));
                if row.gained_focus() && !row_ui.clip_rect().contains_rect(area) {row_ui.scroll_to_rect(area,None);}
                (if !sticky || key==Track::Source { &pnt } else { &lane_pnt }).rect_stroke(area.shrink(1.),5.,Stroke::new(1.25,p.text),StrokeKind::Inside);
                if row_shortcut && gesture.is_none() && self.line_drag.is_none() && self.track_drag.is_none() && self.scene_drag.is_none()
                    && ui.input(|i|i.events.iter().any(|e|track_selection::shortcut(egui::Key::A,e))) {
                    let ordered=key.objects(&self.e);
                    if !ordered.is_empty() {
                        let key_down=ui.input_mut(|i|{
                            let mut hit=false;
                            i.events.retain(|e|if track_selection::shortcut(egui::Key::A,e) {hit=true;false} else{true});
                            hit
                        });
                        if key_down {self.track_selection.all(key,ordered);ui.ctx().request_repaint();}
                    }
                }
            }
        }
        if !down {self.track_selection.gesture=None;}
        if begin && gesture.is_none() && !scene_hit && !studio_hit && self.line_drag.is_none() {
            if let Some(pp) = origin.or(pointer).filter(|pos| pointer_within(*pos)) {
                let t = tt(pp.x);
                let on_head = on_head(pp);
                let killed = (0..self.e.ranges.len()).rev().find(|&i| (!sticky || header.contains(pp)) && !on_head && geom(&self.e.ranges[i]).is_some_and(|(x0, x1)|
                    pp.distance(kill_at(x0,x1)) <= 9.0 && (self.time_sel == Some(TimeSel::Range(i)) || hot_range == Some(i))));
                if let Some(i) = killed {
                    if resp.clicked() {
                        self.e.ranges.remove(i);
                        self.time_sel = None;
                    }
                    return;
                }
                let sel_was = self.time_sel.take();
                let pick = lane(pp);
                self.line_drag = Some(if (!sticky || header.contains(pp)) && (pp.y < track.top() || (on_head && pp.y < track.top()+3.0)) {
                    // На линейке даже у нулевой отметки двигается позиция, а не обрезка.
                    LineDrag::Pos
                } else if (!sticky || header.contains(pp)) && pp.y <= track.bottom()+3.0 {
                    let hit = range_hit(pp.x,pp.y);
                    let left = (pp.x - x(ca)).abs();
                    let right = (pp.x - x(cb)).abs();
                    let prefer_trim = hit.is_none() && near_trim(pp.x);
                    if prefer_trim && left <= right {
                        LineDrag::A(t-ca)
                    } else if prefer_trim {
                        LineDrag::B(t-cb)
                    } else if let Some((i, mode)) = hit {
                        self.time_sel = Some(TimeSel::Range(i));
                        let rg = &self.e.ranges[i];
                        LineDrag::Range(i,mode,t-ca-if mode == 2 { rg.t1 } else { rg.t0 })
                    } else { LineDrag::Pos }
                } else if let Some((kind,i,mode)) = pick {
                    self.tracks_sidebar_tab = 0;
                    match kind {
                        Lane::Music => {
                            self.time_sel = Some(TimeSel::Music);
                            let Some(m) = self.e.music.as_ref() else { return };
                            let grab = if mode == 2 { (m.at + m.plays()).min(cb-ca) } else { m.at };
                            LineDrag::Music(mode,t-ca-grab)
                        }
                        Lane::Sub => {
                            let ph = &self.e.subs[i];
                            self.e.layer = Some(Layer::Subs);
                            self.sub_sel = Some(i);
                            self.scroll_tools = true;
                            self.tool = 2;
                            LineDrag::Sub(i,mode,t - if mode == 2 { ph.t1 } else { ph.t0 })
                        }
                        Lane::Text | Lane::Blur => {
                            let layer = if kind == Lane::Text { Layer::Text(i) } else { Layer::Blur(i) };
                            self.select_overlay(layer);
                            let Some(time) = self.timing(layer) else { return };
                            let (a,b) = time.bounds((cb-ca).max(0.));
                            let grab = if mode == 2 { b } else { a };
                            LineDrag::Overlay(layer,mode,t-ca-grab,time)
                        }
                        Lane::Banner => {
                            let bn = &self.e.banners[i];
                            self.e.layer = Some(Layer::Banner(i));
                            self.tool = 3;
                            let grab = bn.t + self.e.shift(i) + if mode == 2 { bn.d } else { 0.0 };
                            LineDrag::Banner(i,mode,grab,pp.x as f64,visible/pixels)
                        }
                    }
                } else { LineDrag::Pos });
                if let Some(d) = self.line_drag { self.magnet = self.drag_marks(d); }
                if matches!(self.line_drag, Some(LineDrag::Pos | LineDrag::A(_) | LineDrag::B(_))) {
                    self.time_sel = sel_was;
                } else {
                }
                ui.ctx().request_repaint();
            }
        }
        let released = resp.drag_stopped() || !down;
        if let (Some(d), Some(pp)) = (self.line_drag,pointer) {
            let moving = matches!(d, LineDrag::Sub(_,0,_) | LineDrag::Range(_,0,_) | LineDrag::Banner(_,0,..) | LineDrag::Overlay(_,0,..) | LineDrag::Music(0,_));
            ui.ctx().set_cursor_icon(if moving { egui::CursorIcon::Grabbing } else { egui::CursorIcon::ResizeHorizontal });
            let drag = resp.dragged() || resp.drag_stopped() || origin.is_some_and(|o| (o.x - pp.x).abs() >= 1.0);
            if drag || matches!(d,LineDrag::Pos) {
                let (now,alt) = ui.input(|i| (i.time,i.modifiers.alt));
                let shift = self.snap_delta(d,tt(pp.x),pp.x as f64,visible/pixels,&pauses,now,alt);
                let exact = self.magnet.engaged();
                let t = tt(pp.x)+shift;
                // На стыке сохраняем точное время второго слоя, даже для границ между сотыми.
                let value = |v:f64| if exact { v } else { (v*100.).round()/100. };
                match d {
                    LineDrag::A(off) => {
                        let na = (t-off).min(self.e.b - 1.0).max(0.0);
                        self.move_start(na);
                        self.scrub = Some(inserted_time(na,trim_start,&pauses));
                        self.seek_soft(na, released);
                    }
                    LineDrag::B(off) => {
                        self.e.b = (t-off).max(self.e.a + 1.0).min(self.e.dur.max(self.e.a));
                        self.scrub = Some(inserted_time(self.e.b,trim_start,&pauses));
                        self.seek_soft((self.e.b - 1.0/30.0).max(self.e.a), released);
                    }
                    LineDrag::Pos => {
                        let at = output_time(pp.x);
                        self.seek_timeline(at, t, released);
                    }
                    LineDrag::Range(i, mode, off) => {
                        let span = self.e.span();
                        if let Some(rg) = self.e.ranges.get_mut(i) {
                            let (at,len) = drag_interval(rg.t0,rg.t1,mode,value(t-off-ca),span,span);
                            rg.t0 = at;
                            rg.t1 = at+len;
                        }
                    }
                    LineDrag::Music(mode,off) => {
                        let span = self.e.span();
                        if let Some(m) = self.e.music.as_mut() {
                            let cap = if m.repeat || m.dur <= 0.0 { span } else { (m.dur - m.from).max(0.0) };
                            let end = (m.at + m.plays()).min(span);
                            let (at,len) = drag_interval(m.at,end,mode,value(t-off-ca),span,cap);
                            m.at = if mode == 0 && m.length.is_none() {
                                (t-off-ca).clamp(0.0,(span-0.1).max(0.0))
                            } else { at };
                            if mode != 0 { m.length = Some(len); }
                            self.music_audio = None;
                        }
                    }
                    LineDrag::Banner(i,mode,grab,start_px,scale) => {
                        drag_banner(&mut self.e,i,mode,grab + (pp.x as f64 - start_px) * scale + shift,exact);
                    }
                    LineDrag::Sub(i,mode,off) => self.drag_sub(i,mode,0.,value(t-off)),
                    LineDrag::Overlay(layer,mode,off,initial) => {
                        let time = initial.drag(mode,value(t-off-ca),self.e.span().max(0.));
                        self.set_timing(layer,time);
                        if released { self.jump_overlay(layer,mode==2); }
                    }
                }
                ui.ctx().request_repaint();
            } else if resp.clicked() {
                if let LineDrag::Overlay(layer,_,_,_) = d { self.jump_overlay(layer,false); }
                if let LineDrag::Banner(i,..) = d {
                    if let Some(bn) = self.e.banners.get(i) {
                        let (at,pause) = (bn.t,bn.pause);
                        self.seek_preview(self.e.a+at);
                        if pause { self.bn_hold=Some(BannerHold {index:i,elapsed:0.,running_since:None}); }
                    }
                }
                if let LineDrag::Sub(i,_,_) = d {
                    if let Some(ph) = self.e.subs.get(i) { self.seek_preview(ph.t0 + 0.02); }
                }
            }
        }
        // Рисуем указатель уже с новой координатой, пока декодер готовит кадр.
        let pos = self.timeline_position();
        let line_end = if self.has_scene_lane()||self.studio_lane_count()>0{r.bottom()-4.}else{rows.last().map_or(track.bottom(),|row|row.rect.bottom())};
        let px = output_x(pos);
        if sticky {
            let paint_line = |painter: &egui::Painter, points| {
                painter.line_segment(points, Stroke::new(4.0, Color32::from_gray(15)));
                painter.line_segment(points, Stroke::new(2.0, Color32::from_rgb(255,230,223)));
            };
            paint_line(&pnt,[pos2(px,ruler-2.0),pos2(px,header.bottom())]);
            paint_line(&lane_pnt,[pos2(px,body.top()),pos2(px,line_end)]);
        } else {
            pnt.line_segment([pos2(px, ruler - 2.0), pos2(px, line_end)], Stroke::new(2.0, p.live));
        }
        // Головка ниже меток, зона захвата включает всю линейку.
        let head = Rect::from_min_max(pos2(px - 7.0, header.top() + 11.0), pos2(px + 7.0, header.top() + 17.0));
        pnt.rect_filled(head, CornerRadius::same(4), p.live);
        pnt.add(egui::Shape::convex_polygon(vec![pos2(px - 7.0, header.top() + 15.0), pos2(px + 7.0, header.top() + 15.0), pos2(px, header.top() + 22.0)], p.live,
            if sticky { Stroke::new(1.0, Color32::from_rgb(255,230,223)) } else { Stroke::NONE }));
        ruler_resp.widget_info(|| egui::WidgetInfo::slider(ruler_resp.enabled(), pos, RULER_KEYS));
        if ruler_focused {
            pnt.rect_stroke(ruler_rect.shrink(1.0), CornerRadius::same(4), Stroke::new(1.5, p.text), egui::StrokeKind::Inside);
        }
        if self.scrub.is_some() || ruler_focused {
            if self.scrub.is_some() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
            // Точное время рядом с головкой, в том числе при покадровом перемещении.
            let stamp = if ruler_focused { w::time_label(pos, 3) } else { t_fmt(pos) };
            let g = pnt.layout_no_wrap(stamp, w::fb(11.0), p.text);
            let side = if px + 12.0 + g.size().x + 10.0 < rr { 1.0 } else { -1.0 };
            let pr = Rect::from_center_size(pos2(px + side * (12.0 + g.size().x / 2.0 + 5.0), header.top() + 9.0), g.size() + vec2(10.0, 4.0));
            if (l - 0.5..=rr + 0.5).contains(&px) {
                pnt.rect_filled(pr, CornerRadius::same(4), p.field);
                pnt.galley(pr.center() - g.size() / 2.0, g, p.text);
            }
        }
        if ruler_resp.hover_pos().is_some_and(|hover| ruler_rect.contains(hover)) {
            ruler_resp.clone().on_hover_text(RULER_KEYS);
        }
        if let Some(at) = self.line_drag.and_then(|d| self.snap_guide(d)) {
            let at = output_x(at);
            let ink = Color32::from_rgb(90, 233, 227);
            if sticky {
                pnt.line_segment([pos2(at,ruler+5.),pos2(at,header.bottom())],Stroke::new(1.5,ink));
                lane_pnt.line_segment([pos2(at,body.top()),pos2(at,line_end)],Stroke::new(1.5,ink));
                pnt.circle_filled(pos2(at,ruler+5.),3.,ink);
                lane_pnt.circle_filled(pos2(at,line_end-2.),3.,ink);
            } else {
                pnt.line_segment([pos2(at, ruler+5.),pos2(at,line_end)],Stroke::new(1.5,ink));
                for y in [ruler+5.,line_end-2.] { pnt.circle_filled(pos2(at,y),3.,ink); }
            }
        }
        if released && self.line_drag.is_some() {
            self.magnet = Default::default();
            if let Some(LineDrag::Sub(index,..)) = self.line_drag {
                let new_index=self.e.subs.get(index).map(|active| {
                    self.e.subs.iter().enumerate().filter(|(i,other)| {
                        other.t0.total_cmp(&active.t0).then(i.cmp(&index)).is_lt()
                    }).count()
                });
                self.e.subs.sort_by(|a, b| a.t0.total_cmp(&b.t0));
                if let Some(i)=new_index {
                    self.sub_sel=Some(i);
                    self.track_selection.single(Some((track_selection::Track::Subs,track_selection::Object::Sub(i))));
                }
            }
            self.scrub = None;
            self.line_drag = None;
            ui.ctx().request_repaint();
        }
        if let Some(time)=marker_jump{
            self.scrub=None;
            self.seek_preview(time);
        }
        self.source_context(ui,p,&ruler_resp,ruler_rect.union(track),tt);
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
            let tip=if side==1{"Начало фразы"}else{"Конец фразы"};
            let response=ui.push_id(("phrase_time",index,side),|ui|{
                ui.spacing_mut().button_padding.x=5.;
                ui.spacing_mut().interact_size.x=52.;
                ui.style_mut().override_font_id=Some(w::f(w::T_TEXT));
                crate::w::number(ui,w::time_field(&mut value,2).speed(0.01)
                    .custom_formatter(|v,_|w::time_label(v,2).trim_end_matches(" с").to_owned()))
            }).inner.on_hover_text(format!("{tip}. Нажми для ввода или потяни. Длина {}",w::time_label(ph.t1-ph.t0,2)));
            #[cfg(test)]
            subtitle_panel::record(ui,if side==1 {"start"} else {"end"},&response);
            selected|=response.clicked() || response.drag_started() || response.gained_focus();
            if response.changed(){self.drag_sub(index,side,0.,value);}
        }
        selected
    }

    /// Сдвиг или растяжка фразы на шкале времени. Соседние фразы не перекрываются.
    fn drag_sub(&mut self, i: usize, mode: u8, off: f64, t: f64) {
        let n = self.e.subs.len();
        if i >= n {
            return;
        }
        let lo = if i > 0 { self.e.subs[i - 1].t1 } else { 0.0 };
        let hi = if i + 1 < n { self.e.subs[i + 1].t0 } else { self.e.dur };
        let ph = &mut self.e.subs[i];
        let len = ph.t1 - ph.t0;
        let min_len = if len > 0.0 { len.min(0.2) } else { 0.01 };
        let t = t - off;
        match mode {
            1 if ph.t1 - min_len >= lo => ph.t0 = t.clamp(lo, ph.t1 - min_len),
            2 if ph.t0 + min_len <= hi => ph.t1 = t.clamp(ph.t0 + min_len, hi),
            0 if len > 0.0 && hi - len >= lo => {
                ph.t0 = t.clamp(lo, hi - len);
                ph.t1 = ph.t0 + len;
            }
            _ => {}
        }
    }

    // ---------- инструменты ----------

    fn tool_rects(&mut self, ui: &mut Ui, p: &Pal) {
        if ui.ctx().data_mut(|d|d.remove_temp::<bool>(egui::Id::unique("camera_mode_help"))).unwrap_or(false) {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        let panel_h=ui.clip_rect().height();
        ui.spacing_mut().item_spacing.y=if panel_h<475. {3.}else if panel_h<565. {4.}else{6.};
        self.framing_controls(ui,p);
        let tex=self.frame_tex.as_ref().map(|t|t.id());
        if self.e.mode != "split" {
            ui.add_space(4.0);
            let region=if matches!(self.e.mode.as_str(),"fill"|"crop") {self.e.fill_rect()} else {self.e.crop.unwrap_or([0.,0.,1.,1.])};
            if frame_ui::picker(ui,p,&mut self.e.shape,"Форма рамки",&mut self.shape_panel,tex,region,self.e.size) && self.need_blur() { self.make_blur(); }
            return;
        }
        ui.add_space(4.0);
        w::line(ui, p);
        ui.add_space(4.0);
        let active=self.e.active;
        let heading=match self.e.rects[active].name.as_str(){
            "Игра"=>"Форма игры".to_owned(),
            "Камера"=>"Форма камеры".to_owned(),
            _=>format!("Форма камеры {}",active+1),
        };
        let region=self.e.rects[active].rect;
        if frame_ui::picker(ui,p,&mut self.e.rects[active].shape,&heading,&mut self.shape_panel,tex,region,self.e.size) && self.need_blur() { self.make_blur(); }
        let share_help="Доля — сколько высоты клипа занимает выбранная рамка. Границу между рамками можно тянуть мышью на окне «Что получится». Там же можно тянуть саму картинку в рамке, а колесом мыши приблизить или отдалить её.";
        let share_text=|edit:&crate::edit::Edit|{
        let hs = edit.heights(edit.main_h());
        let parts: Vec<String> = edit.rects.iter().zip(hs).zip(edit.shares()).map(|((r, h), s)| format!("{} {s:.0}% ({h} px)", r.name.to_lowercase())).collect();
        let sd = if edit.has_sdvg() { format!(" {} ещё фоновое видео {} px.", if edit.sdvg_top { "Сверху" } else { "Снизу" }, edit.sdvg_h) } else { String::new() };
            format!("Сверху вниз: {}.{sd}",parts.join(", "))
        };
        if self.e.rects.len()>1 {
        ui.horizontal(|ui| {
            let top=ui.next_widget_position();
            w::form_label(ui, p, "Доля в клипе", TOOL_LABEL, true);
            ui.interact(Rect::from_min_size(top,vec2(TOOL_LABEL,w::CTL_H)),ui.scope_id().with("share_help"),egui::Sense::hover())
                .on_hover_text(format!("{}\n{share_help}",share_text(&self.e)));
            let mut v = self.e.shares()[self.e.active.min(self.e.rects.len() - 1)];
            if w::stepper(ui, p, &mut v, 5.0, 10.0, 90.0, 0, " %") {
                self.e.set_share(self.e.active, v);
            }
            let mut s = v as f32;
            ui.spacing_mut().slider_width = (ui.available_width() - 8.0).clamp(50.0, 160.0);
            if crate::w::number(ui,egui::Slider::new(&mut s, 10.0..=90.0).show_value(false)).changed() {
                self.e.set_share(self.e.active, s as f64);
            }
        });
        }
        ui.horizontal(|ui| {
            let a = self.e.active.min(self.e.rects.len() - 1);
            let mut free = self.e.rects[a].free;
            if w::check(ui, p, &mut free, "Менять ширину и высоту отдельно").on_hover_text("Потяни за сторону рамки на исходнике. Уголки меняют оба размера. Пустые края заполнит размытое отражение этой рамки.").changed() {
                self.e.rects[a].free = free;
                if !free {
                    self.e.refit();
                }
                if self.need_blur() {
                    self.make_blur();
                }
            }
        });
    }

    fn tool_texts(&mut self, ui: &mut Ui, p: &Pal) {
        let mut sel_text = match self.e.layer {
            Some(Layer::Text(i)) if i < self.e.texts.len() => Some(i),
            _ => None,
        };
        if self.e.texts.len() > 1 || (sel_text.is_none() && !self.e.texts.is_empty()) {
            let mut selected = sel_text;
            let name = |i:usize| format!("{} из {} · {}",i+1,self.e.texts.len(),self.e.texts[i].text);
            egui::ComboBox::from_id_salt("text_items")
                .selected_text(sel_text.map_or_else(||"Выбрать надпись".into(), name))
                .width(ui.available_width()).truncate().show_combo(ui,|ui| {
                    for i in 0..self.e.texts.len() {
                        ui.fc_value(&mut selected,Some(i),name(i));
                    }
                });
            if let Some(i) = selected.filter(|_| sel_text != selected) {
                self.select_text(i);
                self.jump_overlay(Layer::Text(i),false);
                sel_text = selected;
            }
        }
        let mut clicked = false;
        let editing = sel_text.is_some();
        let r = w::input_row(ui,p,&mut self.text_input,"Текст надписи",|ui| {
            let label = if editing { "Новая" } else { "Добавить" };
            clicked = w::button(ui,p,label,Kind::Accent).on_hover_text(
                if editing { "Начать другую надпись. Текущая уже в клипе." } else { "Добавить на текущем кадре · Enter" }).clicked();
        });
        let enter = r.lost_focus() && ui.input(|i|i.key_pressed(egui::Key::Enter));
        if let Some(i) = sel_text {
            if r.changed() && !self.text_input.trim().is_empty() {
                self.e.texts[i].text = self.text_input.clone();
            }
            if r.lost_focus() && self.text_input.trim().is_empty() {
                self.text_input = self.e.texts[i].text.clone();
            }
            if clicked {
                self.text_input.clear();
                self.e.layer = None;
                sel_text = None;
                r.request_focus();
            } else {
                self.overlay_times(ui,p,Layer::Text(i));
                self.animate_controls(ui,p,edit::studio::keys::Target::Label(i));
                if self.e.layer != Some(Layer::Text(i)) { sel_text = None; }
            }
        } else if clicked || enter {
            self.add_text_at_cursor();
        }
        if sel_text.is_some() { w::line(ui,p); }
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Шрифт", 72., true);
            let width = (ui.available_width()-2.*(w::CTL_H+4.+ui.spacing().item_spacing.x)).max(88.);
            if font_picker(ui, p, "tfont", &mut self.text_font, width) {
                if let Some(i) = sel_text {
                    self.e.texts[i].font = self.text_font.clone();
                }
            }
            if let Some(n) = font_buttons(ui, p) {
                self.say(n);
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Цвет", 72., true);
            // кружки, как у субтитров: двенадцать названий в ряд не помещались и уходили за край.
            // В узкой колонке кружки переносятся на вторую строку под первой, а не под подписью
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                    for (k, c) in paint::COLORS.iter().enumerate() {
                        if swatch(ui, p, c.1, self.text_hex.is_none() && self.text_color == k, c.0).clicked() {
                            self.text_color = k;
                            self.text_hex = None;
                            if let Some(i) = sel_text {
                                self.e.texts[i].color = c.0.into();
                            }
                        }
                    }
                    custom_swatch(ui, p, "text", self.text_hex.as_deref().unwrap_or(""));
                });
                // палитра: любой цвет, а не только двенадцать готовых
                let cur = self.text_hex.clone().unwrap_or_else(|| paint::COLORS[self.text_color].0.to_string());
                if let Some(hex) = custom_picker(ui, p, "text", &cur) {
                    if let Some(i) = sel_text {
                        if let Some(t) = self.e.texts.get_mut(i) {
                            t.color = hex.clone();
                        }
                    }
                    self.text_hex = Some(hex);
                }
            });
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Размер", 72., true);
            ui.spacing_mut().slider_width = (ui.available_width()-65.).clamp(50.,210.);
            if crate::w::number(ui,egui::Slider::new(&mut self.text_size, 30.0..=180.0).max_decimals(0))
                .on_hover_text("Длинные надписи переносятся по словам. Если места мало, шрифт временно уменьшается. Сократи текст, чтобы вернуть выбранный размер.")
                .changed() {
                if let Some(i) = sel_text {
                    self.e.texts[i].size = self.text_size;
                }
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Начало", 72., true);
            egui::ComboBox::from_id_salt("tanim").selected_text(TEXT_ANIMS[self.text_anim]).width(170.0).show_combo(ui, |ui| {
                for (k, a) in TEXT_ANIMS.iter().enumerate() {
                    if ui.fc_value(&mut self.text_anim, k, *a).changed() {
                        if let Some(i) = sel_text {
                            self.e.texts[i].anim = a.to_string();
                        }
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Уход", 72., true);
            egui::ComboBox::from_id_salt("text_out").selected_text(edit::TEXT_OUTS[self.text_out])
                .width(170.0).show_combo(ui, |ui| {
                    for (k, a) in edit::TEXT_OUTS.iter().enumerate() {
                        if ui.fc_value(&mut self.text_out, k, *a).changed() {
                            if let Some(i) = sel_text { self.e.texts[i].out = a.to_string(); }
                        }
                    }
                }).response.on_hover_text("Анимация заканчивается на правом краю надписи на дорожке.");
        });
        hint_help(ui,p,"За середину полоски можно двигать надпись, за края — менять длину.",
            "Нажми на время и введи секунды или минуты и секунды. Кнопка «Здесь» берёт позицию текущего кадра. Чтобы добавить ещё одну надпись, нажми «Новая».");
    }

    /// Короткая проба звучит отдельно от ролика. Сам ролик на паузе не перематываем.
    fn sound_picker(&mut self, ui: &mut Ui, p: &Pal, mut sound: Sound, volume: f32) -> Sound {
        let prior = sound;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let play_w = w::button_width(ui, "Прослушать").max(w::button_width(ui, "Стоп"));
            if ui.available_width() >= 52. + 126. + play_w + 16. {
                w::form_label(ui, p, "Сигнал", 52., true);
            }
            // В horizontal_wrapped available_width() отдаёт всю строку даже после подписи.
            let combo_w = (ui.available_rect_before_wrap().width() - play_w - 10.).clamp(126., 180.);
            egui::ComboBox::from_id_salt("beep_sound").selected_text(sound.label()).width(combo_w)
                .show_combo(ui, |ui| {
                    for &candidate in censor::SOUNDS {
                        ui.fc_value(&mut sound, candidate, candidate.label());
                    }
                }).response.on_hover_text("Выбрать звук сигнала");
            if sound != prior { censor::stop_audition(); }
            let playing = censor::auditioning();
            if playing { ui.ctx().request_repaint_after(std::time::Duration::from_millis(60)); }
            if w::button_exact(ui, p, if playing { "Стоп" } else { "Прослушать" }, Kind::Soft, play_w)
                .on_hover_text(if playing { "Остановить образец" } else { "Послушать только сигнал" }).clicked() {
                if playing {
                    censor::stop_audition();
                } else {
                    if self.watching() { self.toggle_play(); }
                    self.music_audio = None;
                    for preview in self.banner_previews.values_mut() { preview.audio = None; }
                    censor::audition(sound, volume);
                }
                ui.ctx().request_repaint();
            }
        });
        sound
    }

    fn censor_controls(&mut self, ui: &mut Ui, p: &Pal) {
        if !self.e.has_audio { return; }
        if !self.sub_busy {
            let model = subs::MODELS[self.sub_quality].0;
            let language = subs::LANGS[self.sub_lang].0;
            if let Some(note)=self.speech_note() { w::wrap(ui,p,note,w::T_HINT,true); }
            let previous = self.e.mask_subtitles;
            w::check(ui,p,&mut self.e.mask_subtitles,"Скрывать слова в субтитрах")
                .on_hover_text("Заменить запиканные слова звёздочками в кадре, на шкале и в готовом видео. Исходный текст доступен при редактировании фразы.");
            if !previous && self.e.mask_subtitles {
                self.restore_caption_marks();
            }
            if self.censor_transcript().is_none() {
                if w::button(ui, p, "Найти мат", Kind::Soft)
                    .on_hover_text("Распознать речь и найти слова по словарю. Субтитры и их время останутся как есть.").clicked() {
                    self.start_recognition(true);
                }
            } else if matches!(self.line_drag, Some(LineDrag::A(_) | LineDrag::B(_))) {
                // На длинной записи пересчёт каждого сдвига ручки тормозил бы перемотку.
                w::label(ui, p, "Проверю слова, когда отпустишь край отрезка.", w::T_HINT, true);
            } else {
                let count = self.censor_count();
                if count > 0 {
                    self.beep_sound = self.sound_picker(ui, p, self.beep_sound, censor::DEFAULT);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    let hint = if count > 0 {
                        "Использует уже распознанные слова. Заменит звук на свободных участках. Исходный текст и время фраз сохранятся."
                    } else {
                        "Среди уже распознанных слов нет новых совпадений. Добавь свои слова или проверь речь заново."
                    };
                    if w::button_dim(ui, p, &format!("Запикать мат ({count})"), Kind::Soft, count > 0, false)
                        .on_hover_text(hint).clicked() && count > 0 {
                        self.apply_suggested_beeps();
                    }
                    if w::button(ui, p, "Проверить заново", Kind::Soft)
                        .on_hover_text(format!("Ещё раз распознать речь для поиска мата. Модель «{model}», язык «{language}». Субтитры, их время и добавленные сигналы останутся как есть.")).clicked() {
                        self.start_recognition(true);
                    }
                });
            }
        }
        let revision = crate::user_words::revision();
        crate::user_words::controls(ui,p);
        if revision != crate::user_words::revision() { ui.ctx().request_repaint(); }
    }

    fn tool_subs(&mut self, ui: &mut Ui, p: &Pal) {
        let requested = std::mem::take(&mut self.scroll_tools);
        let reveal = ui.scope(|ui| {
            let short = ui.clip_rect().height() < 440.;
            ui.spacing_mut().item_spacing.y = if short { 4. } else { 6. };
            self.phrase_editor(ui, p, requested)
        }).inner;
        if !self.e.subs.is_empty() {
            let width = ui.available_width();
            w::input(ui, p, &mut self.subtitle_query, "Найти по словам или смыслу", width)
                .on_hover_text("Поиск по тексту субтитров. Для поиска по смыслу введи запрос и нажми «По смыслу».");
        }
        let stamp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.e.path.hash(&mut h);
            self.subtitle_query.trim().hash(&mut h);
            for p in &self.e.subs { p.text.hash(&mut h); }
            h.finish()
        };
        if let Some((key, rx)) = &self.semantic_scan {
            let got = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("Локальный поиск не завершился.".into())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = got {
                let current = *key == stamp;
                self.semantic_scan = None;
                if current { match result {
                    Ok(found) => self.semantic_matches = Some((stamp, found)),
                    Err(err) => self.say(err),
                } }
            }
        }
        if self.semantic_matches.as_ref().is_some_and(|(key,_)| *key != stamp) { self.semantic_matches = None; }
        let prerequisite = if self.is_exporting() { Some("Дождись завершения экспорта.") }
            else if self.semantic_scan.is_some() { Some("Поиск уже выполняется.") }
            else if self.e.subs.is_empty() { Some("Сначала распознай речь или добавь субтитры.") }
            else if self.e.subs.len() > edit::clip_review::MAX_SEMANTIC_PHRASES { Some("Локальная модель проверяет до 240 фраз. Поиск по словам доступен.") }
            else if self.subtitle_query.trim().is_empty() { Some("Введи запрос.") }
            else { None };
        let status = self.semantic_probe.poll(ui.ctx(), prerequisite.is_none());
        let troubleshoot = prerequisite.is_none() && status.is_some_and(|s| s.reason().is_some());
        let install = status.is_some_and(|s| s.offers_install());
        let reason = prerequisite.or_else(|| status.map_or(Some("Проверяю локальный Ollama и наличие bge-m3."), |s| s.reason()));
        if !self.subtitle_query.trim().is_empty() || self.semantic_scan.is_some() {
            ui.horizontal_wrapped(|ui| {
                let label = if self.semantic_scan.is_some() { "Ищу похожие фразы…" } else if ui.available_width() < 282. { "По смыслу · локально" } else { "По смыслу в субтитрах · локально" };
                let button = if troubleshoot {
                    let hint = if install { "Как установить" } else { "Открыть настройки" };
                    let (button,help)=w::feature_button_help(ui,p,label,Kind::Soft,reason.map(|why| (why,hint)));
                    if help { crate::app::request_dependency_settings(ui.ctx(),crate::app::SettingsAnchor::SubtitleSearch); }
                    button
                } else {
                    let button=ui.add_enabled_ui(reason.is_none(), |ui|w::button(ui,p,label,Kind::Soft)).inner;
                    match reason {
                        Some(why)=>button.on_disabled_hover_text(why),
                        None=>button.on_hover_text("Сравнивает запрос с 240 фразами через локальный Ollama (127.0.0.1). Сходство текста не подтверждает, кто говорил и как реагировал."),
                    }
                };
                if button.clicked() && reason.is_none() {
                    let query = self.subtitle_query.trim().to_owned();
                    let phrases: Vec<_> = self.e.subs.iter().map(|p|p.text.clone()).collect();
                    let (tx,rx) = std::sync::mpsc::channel();
                    let ctx = ui.ctx().clone();
                    self.semantic_matches = None;
                    self.semantic_scan = Some((stamp,rx));
                    std::thread::spawn(move || {
                        let _ = tx.send(edit::clip_review::semantic_subtitles(&query,&phrases));
                        ctx.request_repaint();
                    });
                }
                if troubleshoot {
                    if w::button(ui,p,"Проверить снова",Kind::Soft).clicked() {
                        self.semantic_probe.retry();
                        ui.ctx().request_repaint();
                    }
                }
                if self.semantic_matches.is_some() && w::button(ui,p,"По словам",Kind::Soft).clicked() {
                    self.semantic_matches = None;
                }
            });
        }
        let query = self.subtitle_query.trim();
        let indices: Vec<_> = self.semantic_matches.as_ref().map(|(_,i)|i.clone()).unwrap_or_else(||
            self.e.subs.iter().enumerate().filter(|(_, phrase)| edit::clip_review::subtitle_matches(query, &phrase.text))
            .map(|(i, _)| i).collect()
        );
        if !self.e.subs.is_empty() && indices.is_empty() {
            w::wrap(ui,p,"Подходящих фраз не найдено.",w::T_HINT,true);
        }
        if !self.e.subs.is_empty() {
            self.phrase_list(ui, p, &indices, reveal);
            w::line(ui, p);
        }
        if !self.sub_note.0.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&self.sub_note.0).font(w::f(w::T_HINT)).color(if self.sub_note.1 { p.danger } else { p.muted })).wrap());
            // модель не скачалась: даём прямой путь к архиву с ней и к инструкции, куда его положить
            let quality = subs::MODELS[self.sub_quality.min(subs::MODELS.len() - 1)].0;
            if self.sub_note.1 && self.sub_note.0.contains("модель не скачалась") && !subs::have_model(quality) {
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, "Скачать модель вручную", Kind::Soft).on_hover_text("Откроет в браузере страницу с архивом модели и инструкцией, куда его положить").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(subs::models_page()));
                    }
                    if w::button(ui, p, "Открыть папку моделей", Kind::Soft).on_hover_text("Сюда кладётся файл .bin из архива").clicked() {
                        let dir = store::models_dir().join("whisper");
                        let _ = std::fs::create_dir_all(&dir);
                        crate::app::open_path(&dir.to_string_lossy());
                    }
                });
            }
        }
        if let Some(note) = self.speech_note() { w::wrap(ui, p, note, w::T_HINT, true); }
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, if self.sub_busy { "Остановить" } else { "Распознать речь" }, Kind::Accent).on_hover_text("Приложение послушает выбранный отрезок клипа и расставит фразы по времени").clicked() {
                self.recognize();
            }
            egui::ComboBox::from_id_salt("sublang").selected_text(subs::LANGS[self.sub_lang].0).width(104.0).show_combo(ui, |ui| {
                for (i, l) in subs::LANGS.iter().enumerate() {
                    ui.fc_value(&mut self.sub_lang, i, l.0);
                }
            });
        });
        {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, "Модель", TOOL_LABEL, true);
                let q: Vec<&str> = subs::MODELS.iter().map(|m| m.0).collect();
                w::seg(ui, p, "subq", &q, &mut self.sub_quality);
            });
            {
                let (name, _, mb, model) = subs::MODELS[self.sub_quality.min(subs::MODELS.len() - 1)];
                let what = if self.e.span()>180.0 {"Длинную запись распознаём по частям. Время зависит от длины и модели."} else if self.sub_quality == 0 { "Для обычной речи. Язык определяется автоматически." } else { "Лучше распознаёт имена и тихую речь. Занимает больше времени." };
                let title = match model {
                    "large.v3.turbo" => "Whisper large-v3-turbo",
                    "parakeet" => "Parakeet TDT 0.6B v3",
                    _ => name,
                };
                let load = if subs::have_model(name) { String::new() } else { format!(" Установи {title} ({mb} МБ) в «Настройки → Нейросети».") };
                w::wrap(ui, p, format!("{what}{load}"), w::T_HINT, true);
            }

        }
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "Слов во фразе", w::T_HINT, true);
            let before = self.sub_per;
            egui::ComboBox::from_id_salt("subper").selected_text((self.sub_per + 1).to_string()).width(50.0).show_combo(ui, |ui| {
                for i in 0..5 {
                    ui.fc_value(&mut self.sub_per, i, (i + 1).to_string());
                }
            }).response.on_hover_text("Для следующего распознавания. Готовые фразы меняются только по кнопке «Пересобрать».");
            if self.verified_words().is_empty() && before != self.sub_per {
                self.sub_note.0.clear();
            }
            if !self.verified_words().is_empty() && w::button(ui, p, "Пересобрать", Kind::Soft)
                .on_hover_text("Заменяет текущие фразы текстом распознавания и сбрасывает ручные правки. Можно отменить.").clicked()
            {
                self.rechunk();
            }
        });
        self.censor_controls(ui, p);
        w::line(ui, p);
        self.sub_style(ui, p);
        if !self.e.subs.is_empty() {
            w::line(ui, p);
            if w::button(ui, p, "Убрать все", Kind::Ghost).on_hover_text("Убрать все субтитры. Одну выбранную фразу убирает клавиша Delete").clicked() {
                self.e.subs.clear();
                self.e.words.clear();
                self.e.speech_origin = None;
                self.censor_matches = None;
                self.sub_sel = None;
                self.scroll_tools = true;
                self.sub_note = ("Субтитры убраны. Вернуть их можно кнопкой «Отменить».".into(), false);
            }
        }
    }

    fn add_sub_phrase(&mut self) {
        // The timeline can land between hundredths. Keep the actual time:
        // rounding up would make the new caption invisible at the playhead.
        let pos = self.player.now_pos().clamp(0.0, self.e.dur);
        if let Some(i) = self.e.subs.iter().position(|x| (x.t0 - pos).abs() < 0.005) {
            self.sub_sel = Some(i);
            self.scroll_tools = true;
            return;
        }
        let next = self.e.subs.iter().map(|x| x.t0).filter(|t| *t > pos).fold(self.e.dur, f64::min);
        let end = (pos + 1.5).min(next);
        if end - pos < 0.02 {
            self.say("Перед концом клипа или следующей фразой нет места. Переставь курсор немного назад.");
            return;
        }
        for x in self.e.subs.iter_mut().filter(|x| x.t0 < pos && x.t1 > pos) {
            x.t1 = pos;
        }
        let at = self.e.subs.partition_point(|x| x.t0 < pos);
        self.e.subs.insert(at, Phrase { t0: pos, t1: end, text: "текст".into() });
        self.sub_sel = Some(at);
        self.scroll_tools = true;
    }

    /// Вид субтитров: шрифт, цвет, размер, анимация. Стоит в панели «Субтитры» между распознаванием и списком фраз,
    /// сворачивается кликом по заголовку, чтобы список фраз был ближе.
    fn sub_style(&mut self, ui: &mut Ui, p: &Pal) {
        let total = ui.available_width();
        // Reserve the original glyph's advance so the caption and its hit target stay put.
        let arrow = if self.sub_style_open { '\u{e136}' } else { '\u{e13a}' };
        let format = egui::TextFormat { font_id: w::fb(w::T_TEXT), color: p.muted, ..Default::default() };
        let width = ui.painter().layout_no_wrap(arrow.to_string(), format.font_id.clone(), p.muted).size().x;
        let mut head = egui::text::LayoutJob::default();
        head.append(&arrow.to_string(), 0., egui::TextFormat { color: Color32::TRANSPARENT, ..format.clone() });
        head.append("  Вид субтитров", 0., format);
        let hr = ui.add(egui::Label::new(head).sense(Sense::click())).on_hover_text("Шрифт, цвет, размер и анимация субтитров. Клик сворачивает блок");
        w::icon_hover_for(ui, hr.rect.left_center() + vec2(width * 0.5, 0.), arrow, w::T_TEXT, p.muted,
            hr.id, hr.enabled() && (hr.hovered() || hr.has_focus()));
        if hr.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if hr.clicked() {
            self.sub_style_open = !self.sub_style_open;
        }
        if !self.sub_style_open {
            return;
        }
        w::glass_group(ui,p,egui::Frame::new().fill(p.card).corner_radius(CornerRadius::same(10)).inner_margin(10),|ui| {
            let inner = total - 20.0;
            ui.set_width(inner);
            ui.spacing_mut().item_spacing.y = 6.0;
            let lw = 82.0;
            let cw = (inner - lw - 8.0).max(90.0);
            let lab = |ui: &mut Ui, t: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(lw, 28.0), Sense::hover());
                ui.painter().text(r.left_center(), Align2::LEFT_CENTER, t, w::f(w::T_TEXT), p.muted);
            };
            ui.horizontal(|ui| {
                lab(ui, "Шрифт");
                font_picker(ui, p, "subfont", &mut self.e.sub.font, cw);
            });
            // кружки переносятся на вторую строку под первой, а не под подписью
            ui.horizontal(|ui| {
                lab(ui, "Цвет");
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                        for c in paint::COLORS {
                            if swatch(ui, p, c.1, self.e.sub.color == c.0, c.0).clicked() {
                                self.e.sub.color = c.0.into();
                            }
                        }
                        custom_swatch(ui, p, "sub", &self.e.sub.color);
                    });
                    if let Some(hex) = custom_picker(ui, p, "sub", &self.e.sub.color) {
                        self.e.sub.color = hex;
                    }
                });
            });
            ui.horizontal(|ui| {
                lab(ui, "Размер");
                ui.spacing_mut().slider_width = (cw - 52.0).max(60.0);
                crate::w::number(ui,egui::Slider::new(&mut self.e.sub.size, 14.0..=220.0).max_decimals(0));
            });
            ui.horizontal(|ui| {
                lab(ui, "Анимация");
                egui::ComboBox::from_id_salt("subanim").selected_text(self.e.sub.anim.clone()).width(cw).show_combo(ui, |ui| {
                    for a in SUB_ANIMS {
                        ui.fc_value(&mut self.e.sub.anim, a.to_string(), *a);
                    }
                });
            });
            ui.horizontal(|ui| {
                lab(ui, "Подсветка");
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                        for c in paint::COLORS.iter().filter(|c| c.0 != "Чёрный") {
                            if swatch(ui, p, c.1, self.e.sub.hi == c.0, c.0).clicked() {
                                self.e.sub.hi = c.0.into();
                            }
                        }
                        custom_swatch(ui, p, "subhi", &self.e.sub.hi);
                    });
                    if let Some(hex) = custom_picker(ui, p, "subhi", &self.e.sub.hi) {
                        self.e.sub.hi = hex;
                    }
                });
            });
            w::check(ui, p, &mut self.e.sub.upper, "ЗАГЛАВНЫМИ");
            if let Some(ph)=self.e.sub_at(self.player.now_pos()) {
                let px=self.e.sub_px(&self.e.sub_text(ph),1080);
                if px+1.<self.e.sub.size { w::wrap(ui,p,&format!("По ширине кадра помещается {:.0} пкс. Раздели фразу, чтобы увеличить текст.",px),w::T_HINT,true); }
            }
            w::check(ui,p,&mut self.e.sub.plate,"Плашка под текстом");
            if self.e.sub.plate {
                let s=&mut self.e.sub;
                ui.horizontal(|ui|{
                    lab(ui,"Фон");
                    ui.vertical(|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.spacing_mut().item_spacing=vec2(2.,2.);
                            for &(name,color) in paint::COLORS{
                                if swatch(ui,p,color,s.plate_color==name,name).clicked(){s.plate_color=name.into();}
                            }
                            custom_swatch(ui,p,"subplate",&s.plate_color);
                        });
                        if let Some(hex)=custom_picker(ui,p,"subplate",&s.plate_color){s.plate_color=hex;}
                    });
                });
                for (title,v,max) in [("Плотность",&mut s.plate_alpha,100),("По ширине",&mut s.pad_x,120),("По высоте",&mut s.pad_y,90),("Углы",&mut s.radius,100)]{
                    ui.horizontal(|ui|{
                        lab(ui,title);
                        ui.spacing_mut().slider_width=(cw-58.).max(60.);
                        crate::w::number(ui,egui::Slider::new(v,0..=max).suffix(if title=="Плотность"{"%"}else{""}));
                    });
                }
            }
        });
    }

    fn recognize(&mut self) {
        self.start_recognition(false);
    }

    fn cancel_recognition(&mut self) {
        self.sub_stop.store(true, Ordering::SeqCst);
        self.sub_stop=Arc::new(AtomicBool::new(false));
        self.sub_busy=false;
        self.sub_request=None;
    }

    fn start_recognition(&mut self,find_only:bool) {
        if self.sub_busy {
            self.sub_stop.store(true, Ordering::SeqCst);
            self.sub_note = ("Останавливаю…".into(), false);
            return;
        }
        let Some(origin)=SpeechOrigin::capture(&self.e) else {
            self.sub_note=("Сначала открой доступный исходный файл и выбери отрезок.".into(),true);
            return;
        };
        self.sub_busy = true;
        self.sub_request=Some(SpeechRequest { origin, captions: (!find_only).then(||self.e.subs.clone()) });
        let stop = Arc::new(AtomicBool::new(false));
        self.sub_stop = stop.clone();
        let (path, a, b) = (self.e.path.clone(), self.e.a, self.e.b);
        let track = self.e.audio_track;
        let q = subs::MODELS[self.sub_quality].0.to_string();
        let l = subs::LANGS[self.sub_lang].0.to_string();
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let step = |t:String,_progress:f64| {
                let _ = tx2.send(Event::SubsStep(t,stop.clone()));
            };
            let r = subs::transcribe_track(&path, a, b, &q, &l, &stop, &step, track);
            let _ = tx.send(Event::Subs(r,stop,find_only));
        });
        self.sub_note = ("Готовлю распознавание…".into(), false);
    }

    fn sel_banner(&self) -> Option<usize> {
        match self.e.layer {
            Some(Layer::Banner(i)) if i < self.e.banners.len() => Some(i),
            _ => None,
        }
    }

    fn tool_banner(&mut self, ui: &mut Ui, p: &Pal) {
        self.asset_progress(ui, p);
        ui.horizontal_wrapped(|ui| {
            if !self.banner_files.is_empty() {
                let cw = (ui.available_width() - w::button_width(ui, "Добавить в клип") - ui.spacing().item_spacing.x - 16.0).clamp(120.0, 240.0);
                egui::ComboBox::from_id_salt("bfile").selected_text(self.banner_files.get(self.banner_pick).map(|name| media_label(Path::new(name),true)).unwrap_or_default())
                    .width(cw).truncate().show_combo(ui, |ui| {
                        for (i, n) in self.banner_files.iter().enumerate() {
                            ui.fc_value(&mut self.banner_pick, i, media_label(Path::new(n),true)).on_hover_text(n);
                        }
                    }).response.on_hover_text("Файлы из папки «баннеры»");
                if w::button(ui, p, "Добавить в клип", Kind::Accent).on_hover_text("Поставить выбранный файл в клип").clicked() {
                    self.add_banner();
                }
            }
            if w::button_dim(ui, p, if self.library.busy() { "Добавляю…" } else { "Файл…" },
                Kind::Accent, !self.library.busy(), false)
                .on_hover_text("Выбрать картинку, GIF или видео на компьютере").clicked() && !self.library.busy()
            {
                self.pick_picture();
            }
            if w::button(ui, p, "Библиотека…", Kind::Soft).on_hover_text("GIF, эмодзи Twitch и стикеры Telegram").clicked() {
                self.library.open = true;
            }
            let folder_hint = if self.banner_files.is_empty() {
                "Открыть папку «баннеры». В ней пока нет файлов. Медиа из библиотеки и с компьютера можно добавлять напрямую."
            } else { "Открыть папку «баннеры»" };
            if w::button_compact(ui, p, "Открыть папку", Kind::Soft, true).on_hover_text(folder_hint).clicked() {
                crate::app::open_path(&folder(&self.store, "баннеры").to_string_lossy());
            }
        });
        let span = (self.e.span() - 0.1).max(0.0);
        // Если в клипе уже есть баннеры, а ни один не выделен, настройки относятся к последнему добавленному,
        // и он сам выделяется. Раньше они молча уходили в заготовку «для следующего баннера»: человек ставил
        // галочку «останавливать видео», а на уже добавленный баннер она не действовала.
        if self.sel_banner().is_none() && !self.e.banners.is_empty() {
            self.e.layer = Some(Layer::Banner(self.e.banners.len() - 1));
        }
        let idx = self.sel_banner();
        if let Some(i)=idx{self.animate_controls(ui,p,edit::studio::keys::Target::Banner(i));}
        let whose = match idx {
            Some(i) if self.e.banners.len() > 1 => format!("Настройки медиа «{}». Другое выбирается кликом по нему на клипе или на шкале.", media_label(Path::new(&self.e.banners[i].path),true)),
            Some(i) => format!("В клипе · {}", media_label(Path::new(&self.e.banners[i].path),true)),
            None => "Добавь фото, GIF или видео. Слой появится на шкале у красной линии. Выбери его, чтобы изменить размер, время или убрать фон.".to_string(),
        };
        w::wrap(ui, p, whose, w::T_HINT, true);
        if idx.is_none() {
            w::check(ui,p,&mut self.bn_prepare,"Настроить до добавления");
            if !self.bn_prepare { return; }
        }
        let mut bn = idx.map(|i| self.e.banners[i].clone()).unwrap_or(self.bn_next.clone());
        let mut changed = false;
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Размер", 61., true);
            let mut v = bn.w * 100.0;
            if w::stepper(ui, p, &mut v, 5.0, 5.0, 100.0, 0, " %") {
                bn.w = v / 100.0;
                changed = true;
            }
            let mut s = (bn.w * 100.0) as f32;
            ui.spacing_mut().slider_width = (ui.available_width() - 8.0).clamp(50.0, 160.0);
            if crate::w::number(ui,egui::Slider::new(&mut s, 5.0..=100.0).show_value(false)).changed() {
                bn.w = s as f64 / 100.0;
                changed = true;
            }
        });
        let before = bn.chroma;
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Фон", TOOL_LABEL, true);
            let kind = if bn.chroma.is_some() { Kind::Accent } else { Kind::Soft };
            if w::button(ui, p, "Хромакей", kind)
                .on_hover_text("Убрать однотонный фон. Нажми ещё раз, чтобы вернуть фон.")
                .clicked()
            {
                self.picking_bg = None;
                bn.chroma = if bn.chroma.is_some() { None } else { Some(Default::default()) };
            }
            if let Some(key) = &mut bn.chroma {
                ui.color_edit_button_srgb(&mut key.color).on_hover_text("Цвет фона, который нужно убрать");
            }
        });
        if let Some(key) = &mut bn.chroma {
            for (label, value, min) in [("Допуск", &mut key.tolerance, 1), ("Мягкость", &mut key.softness, 0)] {
                ui.horizontal(|ui| {
                    w::form_label(ui, p, label, TOOL_LABEL, true);
                    ui.spacing_mut().slider_width = (ui.available_width() - 64.).clamp(50., 160.);
                    crate::w::number(ui,egui::Slider::new(value, min..=100).suffix(" %"));
                });
            }
        }
        changed |= bn.chroma != before;
        if let Some(i) = idx {
            let picking = self.picking_bg == Some(i);
            ui.horizontal(|ui| {
                ui.add_space(TOOL_LABEL);
                let label = if picking { "Отмена · Esc" } else { "Пипетка" };
                if w::button(ui, p, label, Kind::Soft).on_hover_text("Выбрать цвет на самом баннере и убрать его").clicked() {
                    if picking {
                        self.picking_bg = None;
                    } else if bn.t >= self.e.span() || self.e.cut_inside(bn.t) {
                        self.say("Перемести медиа на видимую часть клипа.");
                    } else {
                        if self.watching() { self.toggle_play(); }
                        let start = self.e.a + bn.t + self.e.shift(i);
                        if !(start..start + bn.d).contains(&self.timeline_position()) {
                            self.seek_timeline(start, self.e.a + bn.t, true);
                            self.scrub = None;
                        }
                        self.tracks_preview = 1;
                        if self.large_preview == Some(0) { self.preview_mode(Some(1)); }
                        self.picking_bg = Some(i);
                    }
                }
            });
            if self.picking_bg == Some(i) {
                w::wrap(ui, p, "Нажми на цвет фона баннера в окне «Что получится».", w::T_HINT, true);
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ui.available_width() < 318.0 && span >= 3600.0 {
                w::form_label(ui, p, "С", 30.0, true);
            } else {
                w::form_label(ui, p, "Начало", 61., true);
            }
            if w::stepper(ui, p, &mut bn.t, 0.1, 0.0, span, 2, " с") {
                changed = true;
            }
            let compact = ui.available_width() < w::button_width(ui, "Здесь");
            if w::button_compact(ui, p, "Здесь", Kind::Soft, compact).on_hover_text("Медиа появится там, где сейчас стоит просмотр").clicked() {
                bn.t = Timing::new(self.player.now_pos()-self.e.a,self.e.span()).at;
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Длина", 61., true);
            if w::stepper(ui, p, &mut bn.d, 0.1, 0.1, bn.max.max(0.1), 2, " с") {
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(61.);
            let duration = if idx.is_none() {
                "Видео добавится целиком.".into()
            } else if bn.video {
                format!("Длина видео {}", w::time_label(bn.max, 1))
            } else {
                "Картинку можно показать до 60 с.".into()
            };
            w::wrap(ui, p, duration, w::T_HINT, true);
        });
        ui.horizontal_wrapped(|ui| {
            w::form_label(ui, p, "Анимация", TOOL_LABEL, true);
            egui::ComboBox::from_id_salt("banim").selected_text(bn.anim.clone()).width(170.0).show_combo(ui, |ui| {
                for a in edit::BANNER_ANIMS {
                    if ui.fc_choice(bn.anim == *a, *a).clicked() && bn.anim != *a {
                        bn.anim = a.to_string();
                        changed = true;
                    }
                }
            });
            if let Some(i) = idx {
                if w::button(ui, p, "Показать", Kind::Soft).on_hover_text("Проиграть клип с момента появления медиа").clicked() {
                    let t = self.e.a + (self.e.banners[i].t - 0.3).max(0.0);
                    self.seek_preview(t);
                    if !self.player.playing {
                        self.toggle_play();
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Уход", TOOL_LABEL, true);
            egui::ComboBox::from_id_salt("bout").selected_text(bn.out.clone()).width(170.0).show_combo(ui, |ui| {
                for a in edit::BANNER_OUTS {
                    if ui.fc_choice(bn.out == *a, *a).clicked() && bn.out != *a {
                        bn.out = a.to_string();
                        changed = true;
                    }
                }
            })
            .response
            .on_hover_text("Как медиа уходит в конце");
        });
        if idx.is_none() || bn.video {
            ui.horizontal(|ui| {
                w::form_label(ui, p, "Звук", 61., true);
                if idx.is_some() && !bn.sound {
                    w::label(ui, p, "в этом ролике нет звука", w::T_HINT, true);
                } else {
                    let mut v = (bn.vol * 100.0).round() as f64;
                    if w::stepper(ui, p, &mut v, 10.0, 0.0, 200.0, 0, " %") {
                        bn.vol = (v / 100.0) as f32;
                        changed = true;
                    }
                    let mut sl = bn.vol * 100.0;
                    ui.spacing_mut().slider_width = (ui.available_width() - 8.0).clamp(50.0, 160.0);
                    if crate::w::number(ui,egui::Slider::new(&mut sl, 0.0..=200.0).show_value(false)).changed() {
                        bn.vol = (sl / 5.0).round() * 5.0 / 100.0;
                        changed = true;
                    }
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if w::check(ui, p, &mut bn.pause, "Останавливать видео, пока идёт медиа").on_hover_text("Клип замирает на этом кадре, пока идёт медиа, и становится длиннее на его время").changed() {
                changed = true;
            }
        });
        if bn.pause {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                if w::check(ui,p,&mut bn.blur,"Размывать фон").changed() { changed = true; }
                tracks::blur_hint(ui,p);
            });
        }
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "По центру", Kind::Soft).on_hover_text("Поставить медиа посередине по ширине").clicked() {
                bn.x = 0.5;
                changed = true;
            }
            if btn_if(ui, p, "Удалить", Kind::Ghost, idx.is_some()).on_hover_text("Убрать выбранное медиа из клипа: клавиша Delete").clicked() {
                match idx {
                    Some(i) => {
                        self.remove_track(VideoTrack::Banner(i));
                        self.e.banners.remove(i);
                        self.e.layer = None;
                        changed = false;
                    }
                    None => self.say("Сначала кликни по медиа на клипе."),
                }
            }
        });
        if changed {
            let blur_now = bn.pause && bn.blur;
            match idx {
                Some(i) if i < self.e.banners.len() => {
                    // следующий баннер унаследует эти же настройки
                    self.bn_next = bn.clone();
                    self.bn_next.chroma = None;
                    self.e.banners[i] = bn;
                }
                None => self.bn_next = bn,
                _ => {}
            }
            if blur_now {
                self.make_blur();
            }
        }
        hint_help(
            ui,
            p,
            "Медиа двигается мышью на окне «Что получится», за уголок меняется размер.",
            "«Добавить файл…» ставит картинку или видео в клип. Полоску медиа на шкале можно тянуть, чтобы выбрать момент появления. У видео со звуком есть своя громкость.",
        );
    }

    /// «Добавить файл…»: обычные медиа копируются в «баннеры», анимации подготавливаются для монтажа.
    fn pick_picture(&mut self) {
        let extensions = [edit::IMG_EXT, edit::VID_EXT, &["gif", "apng", "tgs"]].concat();
        let Some(f) = rfd::FileDialog::new().add_filter("Картинки, GIF и видео", &extensions).pick_file() else {
            return;
        };
        if f.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ["gif", "webp", "apng", "tgs"].iter().any(|kind| ext.eq_ignore_ascii_case(kind))) {
            self.import_banner_animation(f);
            return;
        }
        self.request_banner(f, true);
    }

    fn add_banner(&mut self) {
        let Some(name) = self.banner_files.get(self.banner_pick).cloned() else {
            self.say("Файлов пока нет. Нажми «Добавить файл…» или положи картинки и видео в папку «баннеры» (кнопка с папкой).");
            return;
        };
        let file = folder(&self.store, "баннеры").join(&name);
        let lower_name = name.to_ascii_lowercase();
        if [".gif", ".webp", ".apng", ".tgs"].iter().any(|ext| lower_name.ends_with(ext)) {
            self.import_banner_animation(file);
            return;
        }
        self.request_banner(file, false);
    }

    fn banner_settings(&self) -> BannerPlacement {
        let mut settings = self.bn_next.clone();
        let manual = self.bn_prepare && self.e.banners.is_empty();
        if !manual {
            settings.t = Timing::new(self.player.now_pos() - self.e.a, self.e.span()).at;
        }
        BannerPlacement { settings, manual }
    }

    fn import_banner_animation(&mut self, file: PathBuf) {
        if !self.library.busy() {
            self.bn_library = Some(self.banner_settings());
            self.library.import_file(&self.ctx, file);
        }
    }

    fn place_banner(&mut self, path: String, aspect: f64, duration: Option<f64>, sound: bool, placement: &BannerPlacement) {
        let n = &placement.settings;
        let video = duration.is_some();
        let mx = duration.unwrap_or(60.0).min(60.0);
        let span = (self.e.span() - 0.1).max(0.0);
        // Fit only a new overlay. The preview uses fractional pixels and the
        // exporter rounds both dimensions to even pixels. Keep both in bounds.
        let (ow, oh) = self.e.out_size();
        let (ow, oh) = (f64::from(ow), f64::from(oh));
        let ratio = aspect.max(0.01);
        let fit = (oh * ratio / 2.0).floor() * 2.0 / ow;
        let width = if placement.manual { n.w } else { n.w.min(fit.max(0.05)) };
        let preview_h = width * ow / ratio;
        let export_h = f64::from(edit::even(f64::from(edit::even(width * ow)) / ratio));
        let y = (1.0 - preview_h.max(export_h) / (2.0 * oh)).clamp(0.5, 0.78);
        self.e.banners.push(Banner {
            path,
            x: 0.5,
            y,
            w: width,
            t: n.t.min(span),
            max: mx,
            d: if video { mx } else { n.d.min(mx) },
            video,
            pause: n.pause,
            aspect,
            anim: n.anim.clone(),
            out: n.out.clone(),
            vol: n.vol,
            sound,
            blur: n.blur,
            chroma: n.chroma,
        });
        self.e.layer = Some(Layer::Banner(self.e.banners.len() - 1));
    }

    /// Вырезанные участки, участки без звука и своё аудио в окне просмотра — так же, как в сохранённом клипе.
    fn media_tick(&mut self) {
        self.sync_studio_sound();
        let playing = self.player.playing;
        if let Some(end)=self.audition_end.filter(|&end|playing && self.player.now_pos()>=end) {
            self.player.stop();
            self.seek_preview(end);
            return;
        }
        let rel = self.player.now_pos() - self.e.a;
        if playing {
            if let Some(end) = self.e.cut_at(rel) {
                // дошли до вырезанного: перескакиваем на его конец
                let to = self.e.a + end;
                if to >= self.e.b - 0.05 {
                    self.player.stop();
                    self.seek_preview(self.e.a);
                } else {
                    self.bn_prev = end - 0.001;
                    self.player.play(to, self.e.b);
                }
                return;
            }
        }
        // громкость ставится каждый кадр: её же меняет ползунок, и запоминать прошлое значение ненадёжно
        self.player.sound_edits(self.e.a,&self.e.ranges);
        self.player.set_volume(self.e.preview_gain(self.player.now_pos()));
        let elapsed = self.timeline_position() - self.e.a - (rel - self.e.cm(rel));
        let pauses = self.e.pauses();
        let music_at = |at: f64| self.e.cm(at) + pauses.iter().filter(|(t, _)| *t < at).map(|(_, d)| *d).sum::<f64>();
        let want = self.e.music.clone().filter(|m| {
            let offset = elapsed - music_at(m.at);
            let end = m.length.map(|d| music_at((m.at+d).min(self.e.span()))).unwrap_or(f64::INFINITY);
            self.watching() && offset >= -0.02 && elapsed < end && (m.repeat || m.dur <= 0.0 || offset < m.dur - m.from) && Path::new(&m.path).is_file()
        });
        match want {
            Some(m) => {
                self.music_vol.store(m.vol.clamp(0.0, 3.0).to_bits(), Ordering::Relaxed);
                if self.music_audio.is_none() {
                    // место в треке считается по времени готового клипа: вырезанное в него не входит
                    let offset = (elapsed - music_at(m.at)).max(0.0);
                    let off = if m.repeat && m.dur > 0.0 { (m.from + offset) % m.dur } else { m.from + offset };
                    let remaining = (self.e.cm(self.e.span()) + self.e.stop_total() - elapsed).max(0.1);
                    self.music_audio = Some(crate::audio::Audio::start_under(&m.path, off, remaining, self.music_vol.clone(), m.repeat, self.e.speed));
                }
            }
            None => self.music_audio = None,
        }
    }

    fn apply_beep_sound_to_all(&mut self, sound: Sound) {
        for r in &mut self.e.ranges {
            if !r.cut && r.beep > 0.0 { r.sound = sound; }
        }
        self.beep_sound = sound;
        self.player.sound_edits(self.e.a, &self.e.ranges);
    }

    fn signal_settings(&mut self, ui: &mut Ui, p: &Pal, i: usize, r: &mut edit::Range) {
        let sound = self.sound_picker(ui, p, r.sound, r.beep);
        if sound != r.sound {
            r.sound = sound;
            self.beep_sound = sound;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            w::form_label(ui, p, "Громкость", 74., true);
            ui.spacing_mut().slider_width = (ui.available_rect_before_wrap().width() - 68.).max(60.);
            let mut percent = (r.beep * 100.).round() as u32;
            if w::slider_u32(ui, &mut percent, 1, 100, "%") {
                r.beep = percent as f32 / 100.;
            }
        });
        let mut signals: Vec<_> = self.e.ranges.iter().enumerate()
            .filter(|(idx, other)| *idx == i || (!other.cut && other.beep > 0.))
            .map(|(idx, other)| (idx, other.t0)).collect();
        let len = signals.len();
        if len <= 1 { return; }
        signals.sort_by(|a, b| a.1.total_cmp(&b.1));
        let Some(at) = signals.iter().position(|(idx, _)| *idx == i) else { return };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let step = |ui: &mut Ui, base, tip: &str| {
                let btn = w::button_sized(ui, p, "", Kind::Soft, w::CTL_H).on_hover_text(tip);
                btn.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, btn.enabled(), tip));
                w::icon_hover_for(ui, btn.rect.center(), base, 14., p.text, btn.id, btn.enabled() && (btn.hovered() || btn.has_focus()));
                btn.clicked()
            };
            let prev = step(ui, '\u{e138}', "Предыдущий сигнал");
            w::label(ui, p, format!("{} из {len}", at + 1), w::T_HINT, true).on_hover_text("Номер сигнала в клипе");
            let next = step(ui, '\u{e13a}', "Следующий сигнал");
            if prev || next {
                let (id, t) = signals[if prev { (at + len - 1) % len } else { (at + 1) % len }];
                censor::stop_audition();
                self.select_beep(id);
                self.seek_preview(self.e.a + t);
                self.zoom_timeline(1.0, self.timeline_position(), Some(0.5));
            }
            let changed = signals.iter().any(|&(idx, _)| idx != i && self.e.ranges[idx].sound != r.sound);
            let hint = if changed { "Заменить только звук всех сигналов клипа. Громкость и границы каждого сохранятся." }
                else { "У всех сигналов клипа уже выбран этот звук." };
            if w::button_dim(ui, p, "Применить ко всем", Kind::Soft, changed, false)
                .on_hover_text(hint).clicked() && changed {
                self.apply_beep_sound_to_all(r.sound);
                self.say(format!("Сигнал «{}» применён ко всем участкам. Громкость и время сохранены.", r.sound.label()));
            }
        });
    }

    /// Настройки того, что выбрано на шкале: вырезанный кусок, кусок без звука или аудио под клипом.
    fn tool_time(&mut self, ui: &mut Ui, p: &Pal) {
        let span = self.e.span();
        let here = ((self.player.now_pos() - self.e.a).clamp(0.0, span) * 10.0).round() / 10.0;
        if w::button(ui, p, "Назад к инструментам", Kind::Soft).on_hover_text("Закрыть эти настройки и вернуться к выбранной вкладке").clicked() {
            censor::stop_audition();
            self.time_sel = None;
            return;
        }
        ui.add_space(4.0);
        match self.time_sel {
            Some(TimeSel::Range(i)) if i < self.e.ranges.len() => {
                let mut r = self.e.ranges[i].clone();
                if r.cut {
                    w::label(ui,p,"Вырезано",w::T_TEXT,false);
                    w::wrap(ui,p,"Этот участок исчезнет вместе со звуком.",w::T_HINT,true);
                } else {
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, "Звук на участке", w::T_TEXT, false);
                        let mut mode = usize::from(r.beep > 0.);
                        if w::seg(ui, p, "range_audio", &["Тишина", "Сигнал"], &mut mode) {
                            censor::stop_audition();
                            r.beep = if mode == 0 { 0. } else { censor::DEFAULT };
                        }
                        w::help(ui, p, "Меняется только звук исходника. Музыка и добавленные медиа продолжают играть.");
                    });
                    if r.beep > 0. {
                        if self.is_stale_signal(&r) {
                            w::wrap(ui,p,"Сигнал остался от прежней озвучки. Прослушай участок перед экспортом.",w::T_HINT,true);
                            if w::button(ui,p,"Сигнал проверен",Kind::Soft).clicked() {
                                if let Some(origin)=SpeechOrigin::capture(&self.e) {
                                    let mut tags=std::mem::take(&mut self.e.speech_signals);
                                    tags.retain(|tag|!tag.identifies(&self.e,&r));
                                    tags.push(SpeechSignal::new(&origin,&self.e,&r));
                                    self.e.speech_signals=tags;
                                }
                            }
                        }
                        self.signal_settings(ui,p,i,&mut r);
                    }
                }
                // Автоматический сигнал между ручными участками тишины бывает короче
                // 0,1 с. При открытии его нельзя расширять за счёт соседнего участка.
                let gap = (r.t1 - r.t0).clamp(0.0, 0.1);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x=5.;
                    w::form_label(ui, p, "С", 30., true);
                    let lo = r.t0.min(0.0);
                    let hi = (r.t1 - gap).max(r.t0);
                    w::stepper(ui, p, &mut r.t0, 0.1, lo, hi, 2, " с");
                    let compact = ui.available_rect_before_wrap().width() < w::button_width(ui, "Здесь");
                    if w::button_compact(ui, p, "Здесь", Kind::Soft, compact).on_hover_text("Кусок начнётся там, где сейчас стоит просмотр").clicked() && here <= hi {
                        r.t0 = here;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x=5.;
                    w::form_label(ui, p, "По", 30., true);
                    let lo = (r.t0 + gap).min(r.t1);
                    let hi = (self.e.dur - self.e.a).max(span).max(r.t1);
                    w::stepper(ui, p, &mut r.t1, 0.1, lo, hi, 2, " с");
                    let compact = ui.available_rect_before_wrap().width() < w::button_width(ui, "Здесь");
                    if w::button_compact(ui, p, "Здесь", Kind::Soft, compact).on_hover_text("Кусок закончится там, где сейчас стоит просмотр").clicked() && here >= lo {
                        r.t1 = here;
                    }
                });
                let mut gone = false;
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, if r.cut {"Показать"} else {"Проверить в клипе"}, Kind::Soft).on_hover_text("Проиграть участок с полутора секундами до и после него").clicked() {
                        self.seek_preview(self.e.a + (r.t0 - 1.5).max(0.0));
                        if !self.player.playing {
                            self.toggle_play();
                        }
                        self.audition_end=Some((self.e.a+r.t1+1.5).min(self.e.b));
                    }
                    if w::button(ui, p, "Удалить", Kind::Danger).on_hover_text("Вернуть этот кусок как в исходнике: клавиша Delete").clicked() {
                        gone = true;
                    }
                });
                if gone {
                    censor::stop_audition();
                    self.delete_selected();
                } else if r != self.e.ranges[i] {
                    self.e.ranges[i] = r;
                    self.player.sound_edits(self.e.a, &self.e.ranges);
                }
                hint_help(ui, p, "Тяни участок или его края на шкале.", "Тяни сам участок, чтобы сдвинуть его, и края, чтобы изменить длину. Вырезанные участки заштрихованы, тишина отмечена тёмной полосой внизу.");
            }
            Some(TimeSel::Music) if self.e.music.is_some() => {
                let old = self.e.music.clone().unwrap();
                let mut m = old.clone();
                w::label(ui, p, "Аудио под клип", w::T_TEXT, false);
                let name = Path::new(&m.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let missing = !Path::new(&m.path).is_file();
                w::label(ui, p, if missing { format!("Файл «{name}» не найден: его удалили или переместили. В клип он не попадёт.") } else { name }, w::T_HINT, !missing);
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Громкость", TOOL_LABEL, true);
                    let mut v = (m.vol * 100.0).round();
                    ui.spacing_mut().slider_width = (ui.available_width() - 8.0).clamp(50.0, 160.0);
                    if crate::w::number(ui,egui::Slider::new(&mut v, 0.0..=200.0).suffix("%").step_by(5.0).max_decimals(0)).changed() {
                        m.vol = v / 100.0;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if ui.available_width() < 318.0 && span >= 3600.0 {
                        w::form_label(ui, p, "С", 30.0, true);
                    } else {
                        w::form_label(ui, p, "Включить с", TOOL_LABEL, true);
                    }
                    let hi = (span - 0.5).max(m.at).max(0.0);
                    w::stepper(ui, p, &mut m.at, 0.1, 0.0, hi, 2, " с");
                    let compact = ui.available_width() < w::button_width(ui, "Здесь");
                    if w::button_compact(ui, p, "Здесь", Kind::Soft, compact).on_hover_text("Аудио включится там, где сейчас стоит просмотр").clicked() {
                        m.at = here.min((span - 0.5).max(0.0));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Начать трек с", TOOL_LABEL, true);
                    let hi = if m.dur > 1.0 { (m.dur - 1.0).max(m.from) } else { 3600.0 };
                    w::stepper(ui, p, &mut m.from, 1.0, 0.0, hi, 0, " с");
                });
                w::check(ui, p, &mut m.repeat, "Повторять, если короче клипа").on_hover_text("Музыка пойдёт по кругу до конца клипа. Без галочки аудио сыграет один раз: так нужно голосовому или отдельному звуку");
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Длина", 61., true);
                    let mut max = (span - m.at).max(0.1);
                    if !m.repeat && m.dur > 0.0 { max = max.min((m.dur - m.from).max(0.1)); }
                    let mut value = m.plays().min(max);
                    if w::stepper(ui, p, &mut value, 0.1, 0.1, max, 2, " с") { m.length = Some(value); }
                    if w::button(ui, p, "До конца", Kind::Soft).clicked() { m.length = None; }
                });
                let (mut gone, mut other) = (false, false);
                ui.horizontal_wrapped(|ui| {
                    if w::button(ui, p, "Показать", Kind::Soft).on_hover_text("Проиграть клип с места, где включается аудио").clicked() {
                        self.seek_preview(self.e.a + (m.at - 0.5).max(0.0));
                        if !self.player.playing {
                            self.toggle_play();
                        }
                    }
                    other = w::button(ui, p, "Другой файл…", Kind::Soft).on_hover_text("Заменить аудио другим файлом, настройки останутся").clicked();
                    gone = w::button(ui, p, "Удалить", Kind::Danger).on_hover_text("Убрать аудио из клипа: клавиша Delete").clicked();
                });
                if gone {
                    self.delete_selected();
                } else if other {
                    self.pick_music();
                } else if m != old {
                    // место включения или начало трека поменялись: в просмотре он запустится заново с нового места
                    if m.at != old.at || m.from != old.from || m.repeat != old.repeat || m.length != old.length {
                        self.music_audio = None;
                    }
                    self.e.music = Some(m);
                }
                hint_help(ui, p, "Тяни за середину аудио, чтобы сдвинуть его. За края меняется длина.", "Чтобы добавить музыку до конца клипа, включи повтор и растяни правый край до конца. Громкость оригинала меняется под роликом, громкость музыки здесь.");
            }
            // выбранного больше нет (его убрала отмена шага)
            _ => self.time_sel = None,
        }
    }

    /// «Картинка»: цвет всего клипа и сглаживание кожи на вебке. Видно сразу в «Что получится».
    fn tool_look(&mut self, ui: &mut Ui, p: &Pal) {
        let lw=(ui.available_width()*0.39).clamp(102.,118.);
        ui.spacing_mut().slider_width=(ui.available_width()-lw-74.).clamp(48.,260.);
        ui.horizontal(|ui| {
            w::title(ui, p, "Цвет", w::T_HEAD);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn_if(ui, p, "Сбросить", Kind::Soft, self.e.look.color_on()).on_hover_text("Вернуть цвет как в исходнике").clicked() {
                    self.e.look.reset_color();
                }
            });
        });
        ui.add_space(4.0);
        let look = &mut self.e.look;
        for (name, v, tip) in [
            ("Яркость", &mut look.bright, "Темнее или светлее"),
            ("Контраст", &mut look.contrast, "Мягче или резче переход от тёмного к светлому"),
            ("Насыщенность", &mut look.sat, "Бледнее или ярче цвета"),
            ("Теплее", &mut look.warm, "Вправо: теплее и желтее, влево: холоднее и синее"),
        ] {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, name, lw, false);
                crate::w::number(ui,egui::Slider::new(v, -100..=100).custom_formatter(|x, _| if x > 0.0 { format!("+{x:.0}") } else { format!("{x:.0}") })).on_hover_text(tip);
            });
        }
        ui.add_space(w::GAP_S);
        ui.separator();
        ui.add_space(w::GAP_S);
        let where_ = if self.e.mode == "split" { "только в рамке «Камера»" } else { "во всём кадре клипа" };
        w::check(ui, p, &mut self.e.look.skin, "Сгладить кожу на вебке").on_hover_text("Мягко размывает ровные места кожи, края лица и глаза остаются чёткими");
        ui.label(egui::RichText::new(where_).font(w::f(w::T_HINT)).color(p.muted));
        if self.e.look.skin && self.e.look.skin_k == 0 {
            self.e.look.skin_k = 40;
        }
        let on = self.e.look.skin;
        ui.add_enabled_ui(on, |ui| {
            ui.horizontal(|ui| {
                w::form_label(ui, p, "Сила", lw, !on);
                crate::w::number(ui,egui::Slider::new(&mut self.e.look.skin_k, 0..=100));
            });
        });
    }

    fn tool_sdvg(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "Фоновое видео", w::T_TEXT, false);
            let mut on = self.e.sdvg;
            if w::toggle(ui, p, &mut on).changed() {
                if on && self.e.stock.is_none() {
                    self.refresh_assets();
                }
                if on && self.e.stock.is_none() {
                    self.say("Сначала скачай видео или добавь свой файл.");
                } else {
                    if on && matches!(self.e.mode.as_str(),"wide"|"frame") {
                        self.say("Для фонового видео выбери формат 9:16.");
                    }
                    self.e.sdvg = on;
                    self.e.refit();
                }
            }
            let cur = self.e.stock.as_ref().map(|s| media_label(Path::new(s),true)).unwrap_or("видео пока нет".into());
            let mut pick = None;
            let cw = (ui.available_width() - 16.0).clamp(140.0, 220.0);
            egui::ComboBox::from_id_salt("stock").selected_text(cur).width(cw).show_combo(ui, |ui| {
                for f in &self.stock_files {
                    if ui.fc_choice(self.e.stock.as_deref().is_some_and(|s| Path::new(s).file_name()==Some(std::ffi::OsStr::new(f))), media_label(Path::new(f),true)).on_hover_text(f).clicked() {
                        pick = Some(f.clone());
                    }
                }
            });
            if let Some(f) = pick {
                self.request_stock_file(folder(&self.store, "стоки").join(f), false);
            }
        });
        self.asset_progress(ui, p);
        // скачивание идёт минуту-две, а иногда дольше: полоса и время, чтобы было видно, что программа не зависла
        if let (true, Some(t0)) = (self.stock_busy, self.stock_t0) {
            let sec = t0.elapsed().as_secs();
            let f = self.stock_pct.load(Ordering::Relaxed) as f32 / 1000.0;
            let state = if f > 0.0 { format!("{:.0}%", f * 100.0) } else { "ищу ролик и подключаюсь".to_string() };
            w::label(ui, p, format!("Скачиваю {}: {state} · прошло {}:{:02}.", self.stock_what, sec / 60, sec % 60), w::T_HINT, true);
            let bar = egui::ProgressBar::new(f).desired_width(ui.available_width().min(360.0)).desired_height(6.0).fill(w::mark(p));
            ui.add(if f > 0.0 { bar } else { bar.animate(true) });
            ui.add_space(4.0);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("stockdl").selected_text(extra::STOCK_TOPICS[self.stock_dl]).width(190.0).show_combo(ui, |ui| {
                for (i, &topic) in extra::STOCK_TOPICS.iter().enumerate() {
                    ui.fc_value(&mut self.stock_dl, i, topic);
                }
            });
            if w::button(ui, p, if self.stock_busy { "Скачиваю…" } else { "Скачать видео" }, Kind::Accent).on_hover_text("Скачивает следующий ролик из подборки. Автор и лицензия сохраняются в текстовом файле рядом.").clicked() && !self.stock_busy {
                self.stock_busy = true;
                let name = extra::STOCK_TOPICS[self.stock_dl].to_string();
                self.say(format!("Скачиваю видео «{name}»…"));
                let (dir, eng) = (folder(&self.store, "стоки"), self.eng.clone());
                self.stock_stop.store(false, Ordering::Relaxed);
                let stop = self.stock_stop.clone();
                self.stock_t0 = Some(std::time::Instant::now());
                self.stock_what = format!("видео «{name}»");
                self.stock_pct.store(0, Ordering::Relaxed);
                let pct = self.stock_pct.clone();
                let (rev,old)=(self.stock_revision,self.e.stock.clone());
                std::thread::spawn(move || {
                    let r = extra::stock_download(&name, &dir, &stop, |f| pct.store((f * 1000.0) as usize, Ordering::Relaxed));
                    eng.emit(Event::Stock(r,rev,old));
                });
            }
            if self.stock_busy && w::button(ui, p, "Отменить", Kind::Soft).on_hover_text("Остановить скачивание").clicked() {
                self.stock_stop.store(true, Ordering::Relaxed);
                self.say("Останавливаю скачивание…");
            }
            if w::button(ui, p, if self.stock_busy { "Качаю…" } else { "Набор" }, Kind::Soft).on_hover_text("Скачать набор по одному ролику каждой темы, по три сразу").clicked() && !self.stock_busy {
                self.stock_busy = true;
                self.say("Качаю набор видео: по ролику каждой темы, по три сразу…");
                let (dir, eng) = (folder(&self.store, "стоки"), self.eng.clone());
                self.stock_stop.store(false, Ordering::Relaxed);
                let stop = self.stock_stop.clone();
                self.stock_t0 = Some(std::time::Instant::now());
                self.stock_what = "набор видео".into();
                self.stock_pct.store(0, Ordering::Relaxed);
                let pct = self.stock_pct.clone();
                let (rev,old)=(self.stock_revision,self.e.stock.clone());
                std::thread::spawn(move || {
                    let names = extra::STOCK_TOPICS;
                    let done = std::sync::atomic::AtomicUsize::new(0);
                    let total = names.len();
                    let res = extra::par_map(&names, 3, |name| {
                        let r = extra::stock_download(name, &dir, &stop, |_| {});
                        let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        pct.store(k * 1000 / total.max(1), Ordering::Relaxed);
                        eng.emit(Event::Say(format!("Набор видео: готово {k} из {total}")));
                        r
                    });
                    let ok = res.iter().filter(|r| r.is_ok()).count();
                    let last = res.into_iter().rev().find(|r| r.is_ok()).unwrap_or(Err(format!("ни одно видео не скачалось")));
                    eng.emit(Event::Say(format!("Набор видео скачан: {ok} из {total}")));
                    eng.emit(Event::Stock(last,rev,old));
                });
            }
            if w::button(ui, p, "Файл…", Kind::Soft).on_hover_text("Добавить фоновое видео с компьютера").clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Видео", edit::VID_EXT).pick_file() {
                    self.request_stock_file(f, true);
                }
            }
            if w::button_compact(ui, p, "Открыть папку", Kind::Soft, true).clicked() {
                crate::app::open_path(&folder(&self.store, "стоки").to_string_lossy());
            }
        });
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "Где", w::T_TEXT, true);
            let mut i = self.e.sdvg_top as usize;
            if w::seg(ui, p, "sdvgpos", &["Снизу", "Сверху"], &mut i) {
                self.e.sdvg_top = i == 1;
                self.e.refit();
            }
            if w::button(ui, p, "По центру", Kind::Soft).on_hover_text("Показать середину фонового видео").clicked() {
                self.e.sdvg_pan = [0.5, 0.5];
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Высота", w::T_TEXT, true);
            let mut h = self.e.sdvg_h as f32 * 100.0 / 1920.0;
            ui.spacing_mut().slider_width = (ui.available_width() - 76.0).clamp(60.0, 180.0);
            if crate::w::number(ui,egui::Slider::new(&mut h, 25.0..=50.0).suffix("%").max_decimals(0)).changed() {
                self.e.sdvg_h = edit::even(1920.0 * h as f64 / 100.0);
                self.e.refit();
            }
        });
        hint_help(
            ui,
            p,
            "Снизу или сверху клипа идёт залипательное видео: паркур, чистка ковров и т. п.",
            "Видео можно двигать мышью в окне «Что получится»: тяни, чтобы выбрать, какая его часть видна. Если перетащить на другую половину клипа, оно переедет наверх или вниз. Видео крутится по кругу, звук остаётся от стрима. «Скачать видео» берёт ролик без авторских прав с YouTube (первые 4 минуты, за 15–45 секунд), каждый раз новый. «Набор» скачивает по ролику каждой темы, три сразу.",
        );
    }

    // ---------- «Что получится» ----------

    fn result_cell(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32, keep_height: bool) {
        let (ow, oh) = self.e.out_size();
        let scale = (width / ow as f32).min(height / oh as f32);
        let size = vec2(ow as f32 * scale, oh as f32 * scale);
        let cell_height = if keep_height { height } else { size.y };
        let (cell, response) = ui.allocate_exact_size(vec2(width, cell_height), Sense::click_and_drag());
        if keep_height {
            ui.painter().rect_filled(cell, 10.0, p.field);
        }
        self.result_view(ui, p, Rect::from_center_size(cell.center(), size), &response);
    }

    fn output_controls(&mut self, ui: &mut Ui, p: &Pal) {
        self.output_controls_inner(ui,p,true);
    }
    fn output_controls_inner(&mut self, ui:&mut Ui,p:&Pal,include_director:bool){
        ui.add_space(4.0);
        if self.exporting.is_none() {
            if include_director && !self.director.running(){self.director_row(ui, p);}
            self.sharp_row(ui, p);
        }
        w::title(ui, p, "Название и хештеги", w::T_HEAD);
        // поле постоянной высоты: длинное описание прокручивается внутри
        let desc_frame = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(8, 5));
        let dr = w::input_group(ui,p,desc_frame,|ui| {
                egui::ScrollArea::vertical()
                    .id_salt("eddesc")
                    .max_height(DESC_H)
                    .min_scrolled_height(DESC_H)
                    .auto_shrink([false, false])
                    .show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.desc).frame(egui::Frame::NONE).desired_rows(2).desired_width(f32::INFINITY).margin(vec2(0.0, 0.0)).font(w::f(w::T_TEXT))))
                    .inner
            });
        if dr.lost_focus() {
            self.remember_draft(false);
        }
        ui.horizontal(|ui| {
            let desc=self.desc.trim();
            let clip_id=self.clip.as_ref().map(|c|c.id.as_str()).unwrap_or_default();
            let (copy, queued)=ui.push_id(( "editor_copy_clip",clip_id),|ui|
                w::clipboard_button(ui,p,"Скопировать",!desc.is_empty(),false, || Some(desc.to_owned()))).inner;
            copy.on_hover_text("Скопировать описание");
            if queued {
                self.remember_draft(false);
                self.say("Описание скопировано.");
            }
        });
        self.presets_row(ui, p);
        if self.exporting.is_none() {
            let path=self.store.lock().unwrap().cfg.edited_root();
            let text=format!("Папка экспорта: {}",path.display());
            ui.add(egui::Label::new(egui::RichText::new(&text).font(w::f(w::T_HINT)).color(p.muted)).truncate())
                .on_hover_text(text);
            self.saved_block(ui, p);
        }
    }

    fn export_status(ui:&mut Ui,p:&Pal,state:crate::export_progress::Snapshot) {
        use crate::export_progress::Stage;
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        let clock = |sec:u64| if sec>=3600 {
            format!("{}:{:02}:{:02}",sec/3600,sec/60%60,sec%60)
        } else { format!("{}:{:02}",sec/60,sec%60) };
        let title = match state.frames {
            Some((done,total)) => format!("{} · кадр {done} из {total}",state.stage.title()),
            None => state.stage.title().to_string(),
        };
        let title = match state.encoder {
            Some(encoder) => format!("{title} · {encoder}"),
            None => title,
        };
        let measured = state.frames.is_some() || state.fraction > 0.;
        let label = if state.fraction>=0.99 {format!("{title} · завершаю этап")} else if measured {format!("{title} · {}%",(state.fraction*100.).floor() as u32)} else {title};
        w::wrap(ui,p,label,w::T_TEXT,false);
        if measured {
            ui.add(egui::ProgressBar::new(state.fraction as f32).desired_width(ui.available_width())
                .desired_height(6.).fill(w::mark(p)));
        }
        let hint = if state.stopping {
            "Останавливаю сохранение…".to_string()
        } else if let Some(idle) = state.stalled {
            if state.frames.is_some() {format!("Нет новых кадров уже {}",clock(idle))}
            else {format!("Нет данных о прогрессе уже {}",clock(idle))}
        } else if let Some(left) = state.remaining {
            format!("До конца этапа ≈ {}",clock(left))
        } else {
            match state.stage {
                Stage::Verify => "Проверяю длительность видео",
                Stage::Publish => "Завершаю сохранение…",
                Stage::Download if !measured => "Жду данные для загрузки",
                _ if state.fraction >= 1. => "Завершаю этап…",
                _ => "Уточняю время по скорости обработки…",
            }.to_string()
        };
        let color = if state.stalled.is_some() {w::grade_color(p,"Средний")} else {p.muted};
        ui.add(egui::Label::new(egui::RichText::new(hint).font(w::f(w::T_HINT)).color(color)).wrap());
    }

    /// Сколько минут займёт чёткость нейросетью для этого клипа (оценка).
    fn sharp_minutes(&self) -> u32 {
        // Вырезки применяются после улучшения всей области между ручками.
        let frames = self.e.span().max(0.0) * 30.0;
        (crate::upscale::estimate(frames, self.e.size.1) / 60.0).ceil().max(1.0) as u32
    }

    /// Переключатель «Чётче нейросетью» под сохранением: о долгой обработке человек узнаёт до нажатия.
    fn sharp_row(&mut self, ui: &mut Ui, p: &Pal) {
        use crate::upscale::{self, Availability};
        let capability = upscale::availability(ui.ctx());
        let h = self.e.size.1;
        if capability==Availability::Missing && !self.e.look.sharp {
            let mut off=false;
            let click=w::check(ui,p,&mut off,"Чётче нейросетью")
                .on_hover_text("Установи модель Real-ESRGAN в настройках").clicked();
            let open=w::setup_link(ui,p,"Установить модель в настройках").clicked();
            if click || open { crate::app::request_dependency_settings(ui.ctx(),crate::app::SettingsAnchor::Upscale); }
            return;
        }
        let help_label = match capability {
            Availability::Missing | Availability::NoDevice | Availability::Unsupported | Availability::Checking => "Открыть настройки",
            Availability::Unknown => "Проверить ещё раз",
            Availability::Ready => "",
        };
        let (response, help_clicked) = w::feature_control_help(
            ui, p, capability.reason().map(|reason| (reason, help_label)),
            |ui| w::check(ui, p, &mut self.e.look.sharp, "Чётче нейросетью"),
        );
        if capability == Availability::Ready {
            response.on_hover_text("Увеличивает каждый кадр вдвое при экспорте. Использует Vulkan, независимо от кодировщика FFmpeg.");
            let details = if self.e.look.sharp {
                format!("{h}p → {}p · около {} мин", h * 2, self.sharp_minutes())
            } else { format!("{h}p → {}p · Vulkan", h * 2) };
            ui.label(egui::RichText::new(details).font(w::f(w::T_HINT)).color(p.muted));
        }
        if help_clicked {
            match capability {
                Availability::Unknown => upscale::refresh_capability(),
                _ => crate::app::request_dependency_settings(ui.ctx(),crate::app::SettingsAnchor::Upscale),
            }
        }
        if capability == Availability::NoDevice && ui.link("Проверить Vulkan снова").clicked() {
            upscale::refresh_capability();
        }
        if capability.reason().is_some() && self.e.look.sharp
            && ui.link("Отключить чёткость для этого клипа").clicked()
        {
            self.e.look.sharp = false;
        }
    }

    /// Блок под кнопкой сохранения: до сохранения он серый, после — «Клип сохранён» и куда идти дальше.
    fn saved_block(&mut self, ui: &mut Ui, p: &Pal) {
        let problem = self.export_error.as_ref()
            .filter(|problem| self.clip.as_ref().is_some_and(|c| c.id == problem.clip_id));
        let committed = self.last_saved.clone().filter(|f| Path::new(f).is_file());
        let file = problem.and_then(|problem| problem.pending_output.clone())
            .filter(|f| Path::new(f).is_file()).or_else(|| committed.clone());
        let ok = problem.is_none() && self.saved_ok && committed.is_some();
        let problem_title = problem.map(|problem| (problem.title(), if problem.registration_failed { p.text } else { p.danger }));
        let k = ui.ctx().animate_bool_with_time(egui::Id::unique("fc_saved_ok"), ok, 0.25);
        let result_color=if p.glass {
            w::lerp(p.text.gamma_multiply(0.065),p.ok.gamma_multiply(0.16),k)
        } else { w::lerp(p.field,w::lerp(p.field,p.ok,0.22),k) };
        egui::Frame::new().fill(result_color).corner_radius(CornerRadius::same(10)).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (text, col) = if ok {
                ("\u{e182}  Клип сохранён", p.ok)
            } else if let Some(state) = problem_title {
                state
            } else if file.is_some() {
                ("Есть несохранённые правки", p.muted)
            } else {
                ("Клип ещё не сохранён", p.muted)
            };
            ui.label(egui::RichText::new(text).font(w::fb(w::T_TEXT)).color(col));
            ui.horizontal_wrapped(|ui| {
                if btn_if(ui, p, "В папке", Kind::Soft, file.is_some()).on_hover_text("Открыть папку с сохранённым клипом").clicked() {
                    match &file {
                        Some(f) => crate::app::reveal(f),
                        None => self.say("Сначала экспортируй клип."),
                    }
                }
                if w::button(ui, p, if self.from_desktop{"К проекту"}else{"К списку клипов"}, Kind::Soft).on_hover_text("Вернуться к клипам и сохранить незавершённые правки").clicked() {
                    self.want_clips = true;
                }
            });
        });
    }


    fn result_view(&mut self, ui: &mut Ui, p: &Pal, r: Rect, resp: &egui::Response) {
        let pnt = ui.painter_at(r);
        pnt.rect_filled(r, CornerRadius::same(8), Color32::BLACK);
        if self.frame_tex.is_none() && !self.e.studio.needs_frames() {
            self.first_frame_status(&pnt, r);
        }
        let (w, h) = (r.width(), r.height());
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let at = |q: [f32; 4]| Rect::from_min_max(pos2(r.left() + q[0], r.top() + q[1]), pos2(r.left() + q[2], r.top() + q[3]));
        let mut frame_index = 0;
        let Some(pos)=self.studio_preview(ui,p,r,self.player.now_pos())else{return};
        if !self.e.studio.needs_frames(){
        for (dst, src) in self.e.regions_at(w, h, pos) {
            let d = at(dst);
            match src {
                Src::Frame(uv) => {
                    if let Some(t) = &self.frame_tex {
                        let source = Rect::from_min_max(pos2(uv[0], uv[1]), pos2(uv[2], uv[3]));
                        frame_ui::paint(&pnt.with_clip_rect(self.placement_area(r)), t.id(), d, source, self.e.shape_at(frame_index,pos));
                    }
                    frame_index += 1;
                }
                Src::Mirror(_) | Src::Backdrop(..) | Src::Blur => {
                    let frame_index=if let Src::Backdrop(i,_)=src {i} else {frame_index};
                    if let Some(frame) = &self.frame_img {
                        let (uv,mirror) = match src {
                            Src::Mirror(uv) | Src::Backdrop(_,uv) => (uv,true),
                            _ => (self.e.crop_at(pos).unwrap_or([0.,0.,1.,1.]).map(|v| v as f32),false),
                        };
                        if self.frame_blurs.len() <= frame_index {
                            self.frame_blurs.resize_with(frame_index+1,Default::default);
                        }
                        self.frame_blurs[frame_index].paint(&pnt,frame,d,uv,mirror);
                        if self.e.shape_at(frame_index,pos).dim_backdrop() {
                            pnt.rect_filled(d,0.,Color32::from_black_alpha(36));
                        }
                    }
                }
                Src::Stock(uv) => {
                    if let Some(t) = &self.stock_tex {
                        pnt.image(t.id(), d, Rect::from_min_max(pos2(uv[0], uv[1]), pos2(uv[2], uv[3])), Color32::WHITE);
                    }
                }
                Src::Black => {}
            }
        }
        }
        if !self.preview_only() && self.e.has_sdvg() && self.e.layer == Some(Layer::Sdvg) {
            let (y0, y1) = self.e.sdvg_box(h);
            frame_stroke(&pnt, Rect::from_min_max(pos2(r.left(), r.top() + y0), pos2(r.right(), r.top() + y1)), p.accent, 2.0);
        }
        let rel = pos - self.e.a;
        let playing = self.watching();
        let hold = self.bn_hold.map(|hold| (hold.index, hold.time(self.e.speed)));
        let (ow, oh) = self.e.out_size();
        // когда и сколько уже идёт баннер i; None — сейчас его в клипе нет. Баннер с остановкой идёт,
        // только пока клип ради него стоит: клип после остановки едет дальше уже без него
        // вырезанные куски — копией: замыкание ниже не должно держать сам редактор
        let output_time = if self.e.studio.needs_frames() && hold.is_none() && self.scrub.is_none() {
            self.e.mapped_time(rel)
        }else{self.timeline_position() - self.e.a - (rel - self.e.cm(rel))};
        let times: Vec<_> = self.e.banners.iter().enumerate().map(|(i, b)| {
            if b.t >= self.e.span() || self.e.cut_inside(b.t) {
                return None;
            }
            if b.pause {
                match hold {
                    Some((j, k)) if j == i => Some(k),
                    Some(_) => None,
                    None => {
                        let time = output_time - (self.e.cm(b.t) + self.e.shift(i));
                        (!playing && time >= -1e-8 && time < b.d - 1e-8).then_some(time.max(0.))
                    }
                }
            } else {
                let time = output_time - (self.e.cm(b.t) + self.e.shift(i));
                (0.0..b.d).contains(&time).then_some(time)
            }
        }).collect();
        self.banner_previews.retain(|&i, _| times.get(i).is_some_and(Option::is_some) && self.e.banners[i].video);
        use crate::blur_preview::Op;
        let mut sample = None;
        let mut boxes: Vec<(Layer, Rect)> = vec![];
        let mut ops = Vec::new();
        let mut images = HashMap::new();
        let mut active_blurs = vec![];
        // Рисуем от нижней строки к верхней. Позиция эффекта в этом же списке
        // определяет, какие именно пиксели надо размыть до наложения следующего слоя.
        for track in self.e.video_tracks().into_iter().rev() {
            match track {
                VideoTrack::Blur(i) => {
                    let b = &self.e.blurs[i];
                    let time = Timing { at:b.at, length:b.length };
                    if time.active(&self.e,output_time) {
                        active_blurs.push(i);
                        ops.push(Op::RegionAt(i,output_time));
                    }
                }
                VideoTrack::Banner(i) => {
                    let mut bn = self.e.banners[i].clone();
                    if self.picking_bg == Some(i) { bn.chroma = None; }
                    // Выделение за пределами интервала не меняет порядок и видимость.
                    let at = times[i];
                    if at.is_none() { continue; }
                    use edit::studio::keys::{Target,Param};
                    let target=Target::Banner(i);
                    bn.x+=self.e.studio.value(target,Param::X,at.unwrap_or(0.),0.)/100.;
                    bn.y+=self.e.studio.value(target,Param::Y,at.unwrap_or(0.),0.)/100.;
                    let bw = bn.w as f32 * w;
                    let bh = bw / bn.aspect.max(0.01) as f32;
                    let c = pos2(r.left() + bn.x as f32 * w, r.top() + bn.y as f32 * h);
                    let br = Rect::from_center_size(c, vec2(bw, bh));
                    boxes.push((Layer::Banner(i), br));
                    if bn.blur && bn.pause { ops.push(Op::Full); }
                    let Some(media) = self.previews.banner(&self.ctx, &bn.path) else {
                        self.banner_previews.remove(&i);
                        continue;
                    };
                    let frame = at.filter(|_| bn.video).and_then(|time| {
                        self.banner_previews.entry(i).or_default().update(&self.ctx, &bn, &media, time, playing, self.e.speed)
                    });
                    let id = frame.or_else(|| {
                        let key = if let Some(ck) = bn.chroma {
                            let prefix = format!("keyed:{i}:");
                            let key = format!("{prefix}{ck:?}:{}", media.token);
                            self.textures.retain(|name, _| name == &key || !name.starts_with(&prefix));
                            key
                        } else {
                            format!("banner:{}", media.token)
                        };
                        tex_in(&self.ctx, &mut self.textures, &key, || {
                            let mut pixels = (*media.frame.pixels).clone();
                            if let Some(ck) = bn.chroma { ck.apply(pixels.as_mut()); }
                            Some(pixels)
                        }).map(|(id, _, rgba)| (id, rgba))
                    });
                    if let Some((id,rgba)) = id {
                        // появление во время игры выбранной анимацией, как в сохранённом клипе
                        let mut br2 = br;
                        let mut alpha = 1.0f32;
                        if let Some(k) = at.filter(|_| playing || hold.is_some() || self.e.studio.tracks.iter().any(|t|t.target==target)) {
                            let (dx, dy, a, s) = edit::banner_at(&bn.anim, &bn.out, k, bn.d - k);
                            let ex = if dx > 0.0 { (r.right() - br.left()) * dx as f32 } else { 0.0 };
                            let ey = if dy > 0.0 { (r.bottom() - br.top()) * dy as f32 } else { (br.bottom() - r.top()) * dy as f32 };
                            br2 = Rect::from_center_size(br.center() + vec2(ex, ey), br.size() * s as f32);
                            alpha = a as f32;
                        }
                        images.insert(ops.len(),id);
                        if self.picking_bg == Some(i) { sample = Some((id, br2, rgba.clone())); }
                        ops.push(Op::Image { rect:br2,rgba,alpha });
                    }
                }
                VideoTrack::Text(i) => {
                    let t = self.e.texts[i].clone();
                    let time = Timing { at:t.at, length:t.length };
                    if !time.active(&self.e,output_time) { continue; }
                    let (a, b) = time.bounds(self.e.span());
                    let start = self.e.mapped_time(a);
                    let elapsed = output_time - start + (-t.at).max(0.);
                    let duration = self.e.mapped_time(b) - start + (-t.at).max(0.);
                    let st = if playing || self.e.studio.tracks.iter().any(|track|track.target==edit::studio::keys::Target::Label(i)) || (t.out != edit::TEXT_OUTS[0] && duration - elapsed < edit::TEXT_IN.min(duration * 0.4)) {
                        t.state(elapsed, duration)
                    } else { Some(edit::TextSt::REST) };
                    let Some(st) = st else { continue };
                    let st=self.e.studio.label(i,elapsed,st);
                    let key = format!("text:{:?}:{:?}:{}:{}:{ow}:{oh}:{}", t.text, t.font, t.size, t.color, st.chars);
                    if let Some((id, _, rgba)) = tex_in(&self.ctx, &mut self.textures, &key, || t.image(ow, oh, st.chars)) {
                        let (x, y, tw, th) = t.placement((ow, oh), rgba.dimensions(), st);
                        let (kx, ky) = (w / ow as f32, h / oh as f32);
                        let tr = Rect::from_min_size(
                            r.min + vec2(x as f32 * kx, y as f32 * ky),
                            vec2(tw as f32 * kx, th as f32 * ky),
                        );
                        images.insert(ops.len(),id);
                        ops.push(Op::Image { rect:tr,rgba,alpha:st.alpha });
                        boxes.push((Layer::Text(i), tr.shrink((6. * kx).min(tr.height().min(tr.width()) * 0.2))));
                    }
                }
                VideoTrack::Subs => {
                    let Some(ph) = self.e.sub_at(pos).cloned() else {continue};
                    let moving = playing || edit::sub_words_anim(&self.e.sub.anim);
                    let st = self.e.sub_state(&ph, if moving { Some(pos - ph.t0) } else { None });
                    let sw = (w * 2.0).min(1080.0).max(200.0) as u32;
                    let s = &self.e.sub;
                    let key = format!("sub:{}:{s:?}:{:?}:{sw}",self.e.caption_text(&ph),st.key());
                    if let Some((id, sz, rgba)) = tex_in(&self.ctx, &mut self.textures, &key, || Some(self.e.sub_image(&ph, sw, st))) {
                        let k = w / sw as f32;
                        let shh = sz[1] as f32 * k;
                        let y = (self.e.sub.y as f32 * h - shh / 2.0).clamp(0.0, (h - shh).max(0.0));
                        let sr = Rect::from_min_size(pos2(r.left(), r.top() + y), vec2(w, shh));
                        images.insert(ops.len(),id);
                        ops.push(Op::Image { rect:sr,rgba,alpha:1. });
                        boxes.push((Layer::Subs, sr.shrink2(vec2(w * 0.1, shh * 0.25))));
                    }
                }
            }
        }
        let shield=&self.e.studio.privacy;
        for mask in &shield.areas{
            if let Some(rect)=mask.active(pos){ops.push(Op::Privacy(rect,shield.style,shield.strength));}
        }
        let base=if self.e.studio.needs_frames(){self.studio.preview.image.as_ref()}else{self.frame_img.as_ref()};
        let patches = match (base,ops.iter().rposition(|op| !matches!(op,Op::Image {..}))) {
            (Some(frame),Some(last)) => self.blur_preview.paint_ordered_at(&pnt,r,&self.e,frame,self.stock_img.as_ref(),&ops[..=last],Some(pos)),
            _ => vec![],
        };
        let mut patches = patches.into_iter().peekable();
        for (index,op) in ops.iter().enumerate() {
            if let Op::Image {rect,alpha,..} = op {
                if let Some(id) = images.get(&index) {
                    pnt.image(*id,*rect,full,Color32::from_white_alpha((alpha.clamp(0.,1.)*255.) as u8));
                }
            } else if patches.peek().is_some_and(|patch|patch.0 == index) {
                if let Some((_,id,dst)) = patches.next() { pnt.image(id,dst,full,Color32::WHITE); }
            }
        }
        self.screen.guides.paint(&pnt, p, r);
        if self.preview_only(){return}
        if let Some(i) = self.picking_bg.filter(|i| self.sel_banner() == Some(*i)) {
            if let Some((id, rect, pixels)) = sample {
                // Pick the selected layer even if another overlay covers it.
                pnt.image(id, rect, full, Color32::WHITE);
                if let Some(pos) = resp.hover_pos().filter(|pos| r.contains(*pos)) {
                    if let Some(rgb) = sample_banner(&pixels, rect, pos) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                        let swatch = pos + vec2(if pos.x > r.center().x { -20. } else { 20. }, 0.);
                        pnt.circle_filled(swatch, 9., Color32::BLACK);
                        pnt.circle_filled(swatch, 8., Color32::WHITE);
                        pnt.circle_filled(swatch, 6., Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                        if resp.clicked() {
                            self.commit_step();
                            self.e.banners[i].chroma.get_or_insert_with(Default::default).color = rgb;
                            self.picking_bg = None;
                            self.commit_step();
                            ui.ctx().request_repaint();
                        }
                    } else {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                    }
                }
            }
            return;
        }
        if self.tool == BLUR_TOOL && self.time_sel.is_none() {
            if self.studio.private_edit{self.private_canvas(ui,p,r,resp,pos);}else{self.blur_canvas(ui,p,r,resp,&active_blurs);}
            return;
        }
        // рамка выбранного слоя и уголки баннера
        if !playing {
            if let Some(l) = self.e.layer {
                if let Some((_, b)) = boxes.iter().find(|x| x.0 == l) {
                    // тот же вид, что у рамок на ролике: цвет акцента на тёмной подложке
                    pnt.rect_stroke(b.expand(2.0), CornerRadius::same(4), Stroke::new(3.5, Color32::from_black_alpha(UNDER)), StrokeKind::Outside);
                    pnt.rect_stroke(b.expand(3.0), CornerRadius::same(3), Stroke::new(1.5, p.accent), StrokeKind::Outside);
                    if matches!(l, Layer::Banner(_)) {
                        for q in [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()] {
                            let over = resp.hover_pos().is_some_and(|hp| (q.x - hp.x).abs() <= 9.0 && (q.y - hp.y).abs() <= 9.0);
                            handle(&pnt, q, vec2(10.0, 10.0), p, over);
                        }
                    }
                }
            }
        }
        // За пределами «Рамок» разделитель не должен перекрывать слои и забирать жест.
        let show_dividers = self.e.mode == "split" && self.tool == 0 && self.time_sel.is_none()
            && !self.e.manual_layout() && self.foot_drag.is_none();
        let corner_hit=|pp:Pos2| self.e.footage_at(w,h,pp.x-r.left(),pp.y-r.top())
            .is_some_and(|(_,b,_)|placement::corner_at(at(b),pp).is_some());
        let skip_divider=resp.hover_pos().is_some_and(corner_hit);
        if !show_dividers { self.div_drag = None; }
        let edges = if show_dividers { self.split_edges(h) } else { vec![] };
        let near = |y: f32| edges.iter().enumerate().map(|(j, e)| (j, (y - r.top() - e.0).abs())).filter(|q| q.1 <= 10.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|q| q.0);
        // уголок выбранного баннера на виду, поэтому он важнее границы
        let sel_banner = match self.e.layer {
            Some(Layer::Banner(i)) if !playing => boxes.iter().find(|x| x.0 == Layer::Banner(i)).map(|x| x.1),
            _ => None,
        };
        let on_corner = |pp: Pos2| sel_banner.is_some_and(|b| [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].iter().any(|q| (q.x - pp.x).abs() <= 9.0 && (q.y - pp.y).abs() <= 9.0));
        let (pressed, down, ppos, origin) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.pointer.press_origin()));
        let div_was = self.div_drag.is_some();
        if pressed && resp.contains_pointer() && !skip_divider {
            if let Some(pp) = ppos.filter(|pp| !on_corner(*pp)) {
                if let Some(j) = near(pp.y) {
                    self.div_drag = Some(j);
                    self.div_off = pp.y - r.top() - edges[j].0;
                    self.out_drag = None;
                    self.foot_drag = None;
                    self.e.layer = None;
                    self.tool = 0;
                }
            }
        }
        if let Some(j) = self.div_drag {
            if !down {
                self.div_drag = None;
        self.scene_drag = None;
            } else if let (Some(pp), Some(&(_, ytop, pair))) = (ppos, edges.get(j)) {
                // простой клик границу не двигает: доли меняются, только когда мышь сдвинулась
                if origin.is_some_and(|o| (o.y - pp.y).abs() >= 1.0) {
                    let sh = self.e.shares();
                    let both = sh[j] + sh[j + 1];
                    let top = (((pp.y - self.div_off - r.top() - ytop) / pair.max(1.0)) as f64 * both).round().max(10.0).min((both - 10.0).max(10.0));
                    self.e.rects[j].weight = top;
                    self.e.rects[j + 1].weight = both - top;
                    for (kk, rr) in self.e.rects.iter_mut().enumerate() {
                        if kk != j && kk != j + 1 {
                            rr.weight = sh[kk];
                        }
                    }
                    self.e.refit();
                }
            }
        }
        let div_hot = self.div_drag.or_else(|| if skip_divider || self.out_drag.is_some() { None } else { resp.hover_pos().filter(|hp| resp.hovered() && !on_corner(*hp)).and_then(|hp| near(hp.y)) });
        if show_dividers {
            let ppp = ui.pixels_per_point();
            let sh = self.e.shares();
            // границы считаются заново: линия уже стоит там, куда её только что сдвинули
            for (j, (yb, _, _)) in self.split_edges(h).into_iter().enumerate() {
                let hot = div_hot == Some(j);
                let y = ((r.top() + yb) * ppp).round() / ppp;
                // На паузе не закрываем края маски ручкой. Зона захвата по всей ширине сохранена.
                if !hot {
                    if !playing && resp.hovered() {
                        for x in [r.left()+4.,r.right()-4.] {
                            let mark=Rect::from_center_size(pos2(x,y),vec2(8.,3.));
                            pnt.rect_filled(mark.expand(1.),2.,Color32::from_black_alpha(UNDER));
                            pnt.rect_filled(mark,2.,Color32::WHITE);
                        }
                    }
                    continue;
                }
                pnt.hline(r.x_range(),y,Stroke::new(3.,Color32::from_black_alpha(UNDER)));
                pnt.hline(r.x_range(),y,Stroke::new(1.5,p.accent));
                let grip = Rect::from_center_size(pos2(r.center().x.round(), y), vec2(34.0, 7.0));
                pnt.rect_filled(grip.expand(1.0), CornerRadius::same(5), Color32::from_black_alpha(UNDER + 30));
                pnt.rect_filled(grip, CornerRadius::same(4), p.accent);
                pnt.rect_stroke(grip, CornerRadius::same(4), Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
                if self.div_drag == Some(j) {
                    // пока тянут, рядом с ручкой видны доли верхней и нижней рамки
                    let text = format!("{:.0}% / {:.0}%", sh[j], sh[j + 1]);
                    let sz = tag_size(&pnt, &text);
                    let mut at = pos2(grip.right() + 8.0, y - sz.y / 2.0);
                    if at.x + sz.x > r.right() - 2.0 {
                        at = pos2(r.center().x - sz.x / 2.0, y - 10.0 - sz.y);
                    }
                    tag_at(&pnt, pos2(at.x.round(), at.y.clamp(r.top() + 2.0, (r.bottom() - sz.y - 2.0).max(r.top() + 2.0)).round()), &text, p.accent, p.on_accent);
                }
            }
            if div_hot.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
        }
        // мышь
        let fx = |pp: Pos2| [((pp.x - r.left()) / w) as f64, ((pp.y - r.top()) / h) as f64];
        if (resp.drag_started() || resp.clicked()) && !div_was && self.div_drag.is_none() {
            let from = if resp.drag_started() { origin.or(resp.interact_pointer_pos()) } else { resp.interact_pointer_pos() };
            if let Some(pp) = from {
                self.out_drag = None;
                let mut resize = false;
                if let Some(Layer::Banner(i)) = self.e.layer {
                    if let Some((_, b)) = boxes.iter().find(|x| x.0 == Layer::Banner(i)) {
                        resize = [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].iter().any(|q| (q.x - pp.x).abs() <= 9.0 && (q.y - pp.y).abs() <= 9.0);
                    }
                }
                if !resize {
                    let hit = boxes.iter().rev().find(|(_, b)| b.expand(6.0).contains(pp)).map(|x| x.0);
                    {
                        let mut hit = hit;
                        if hit.is_none() && self.e.has_sdvg() {
                            let (y0, y1) = self.e.sdvg_box(h);
                            if pp.y >= r.top() + y0 && pp.y <= r.top() + y1 {
                                hit = Some(Layer::Sdvg);
                            }
                        }
                        self.e.layer = hit;
                        if hit.is_some() {
                            self.time_sel = None;
                        }
                        self.foot_drag = None;
                        if hit.is_none() {
                            // мимо надписей и баннеров: тянем саму картинку в рамке
                            if let Some((i, dst, src)) = self.e.footage_at(w, h, pp.x - r.left(), pp.y - r.top()) {
                                let grab=self.placement_grab(i,at(dst),self.placement_area(r),pp,ui.input(|s|s.modifiers.ctrl));
                                if resp.double_clicked() && grab.is_some() {
                                    self.e.set_placement(i,None);
                                }
                                self.foot_drag = Some((i, src, dst,grab));
                                if self.e.mode == "split" {
                                    self.e.active = i;
                                    self.time_sel=None;self.tool=0;
                                }
                            }
                        }
                        match hit {
                            Some(Layer::Text(i)) => self.select_text(i),
                            Some(Layer::Blur(_)) => self.tool = BLUR_TOOL,
                            Some(Layer::Banner(_)) => self.tool = 3,
                            Some(Layer::Subs) => self.tool = 2,
                            Some(Layer::Sdvg) => self.tool = 4,
                            None => {}
                        }
                    }
                }
                // Для текста сохраняем точку захвата относительно видимого блока.
                let anchor = match self.e.layer {
                    Some(layer @ Layer::Text(_)) => boxes.iter().find(|(l,_)| *l == layer)
                        .map_or([0.; 2], |(_,b)| fx(b.center())),
                    _ => self.e.sdvg_pan,
                };
                self.out_drag = Some((pp, anchor, resize));
            }
        }
        if resp.dragged() || (resp.drag_stopped() && self.foot_drag.is_some()) {
            if let (Some(pp), Some((start, pan0, resize))) = (resp.interact_pointer_pos(), self.out_drag) {
                let [x, y] = fx(pp);
                if let (Some((i, src, dst,grab)), None) = (self.foot_drag, self.e.layer) {
                    if let Some(grab)=grab {
                        self.place_frame(ui,p,r,i,at(dst),pp-start,grab);
                    } else {
                        self.e.move_footage(i, src, dst, pp.x - start.x, pp.y - start.y);
                    }
                } else {
                    match self.e.layer {
                        Some(Layer::Text(i)) => {
                            let delta = pp - start;
                            self.e.texts[i].x = (pan0[0] + (delta.x / w) as f64).clamp(0., 1.);
                            self.e.texts[i].y = (pan0[1] + (delta.y / h) as f64).clamp(0., 1.);
                        }
                        Some(Layer::Banner(i)) if resize => {
                            let bx = self.e.banners[i].x;
                            self.e.banners[i].w = ((2.0 * (x - bx).abs()) * 100.0).round().clamp(5.0, 100.0) / 100.0;
                        }
                        Some(Layer::Banner(i)) => {
                            self.e.banners[i].x = x.clamp(0.0, 1.0);
                            self.e.banners[i].y = y.clamp(0.0, 1.0);
                        }
                        Some(Layer::Subs) => self.e.sub.y = y.clamp(0.04, 0.96),
                        Some(Layer::Sdvg) => {
                            let top_now = pp.y - r.top() < h / 2.0;
                            if top_now != self.e.sdvg_top && ((pp.y - r.top()) - h / 2.0).abs() > h * 0.1 {
                                self.e.sdvg_top = top_now;
                                self.e.refit();
                                self.out_drag = Some((pp, self.e.sdvg_pan, false));
                            } else {
                                let (y0, y1) = self.e.sdvg_box(h);
                                let sh = (y1 - y0).max(1.0);
                                self.e.sdvg_pan = [(pan0[0] - ((pp.x - start.x) / w) as f64).clamp(0.0, 1.0), (pan0[1] - ((pp.y - start.y) / sh) as f64).clamp(0.0, 1.0)];
                            }
                        }
                        Some(Layer::Blur(_)) | None => {}
                    }
                }
            }
        }
        // после простого клика перетаскивания нет: иначе граница рамок перестала бы подсвечиваться
        if resp.drag_stopped() || resp.clicked() {
            self.out_drag = None;
            self.foot_drag = None;
        }
        if resp.hovered() && div_hot.is_none() {
            if let Some(hp) = resp.hover_pos() {
                let on_layer = boxes.iter().any(|(_, b)| b.contains(hp));
                let foot = if on_layer { None } else { self.e.footage_at(w, h, hp.x - r.left(), hp.y - r.top()) };
                if on_layer || foot.is_some() || self.foot_drag.is_some() {
                    ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                }
                if !on_layer { self.placement_handles(ui,p,r,resp); }
                // колесо над картинкой в рамке: ближе или дальше
                let wheel: f32 = ui.input(|i| i.raw.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, unit: egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page, .. } = e { Some(delta.y) } else { None }).sum());
                if let (Some((i, dst, _)), true) = (foot, wheel.abs() > 0.5) {
                    if self.tool==0 && !ui.input(|s|s.modifiers.ctrl) {
                        let d=at(dst);
                        let a=self.placement_area(r);
                        if d.is_positive() && a.is_positive(){
                            let scale=self.e.placement(i).map_or(1.,|v|v[2]);
                            let k=if wheel>0. {1./0.92}else{0.92_f32};
                            let k=k.min(3.*a.width()/d.width()).min(3.*a.height()/d.height()).min(16./scale).max(0.05/scale);
                            let c=hp+(d.center()-hp)*k-a.min;
                            self.e.set_placement(i,Some([c.x/a.width(),c.y/a.height(),scale*k]));
                        }
                    } else if self.e.zoom_footage(i, if wheel > 0.0 { 0.92 } else { 1.0 / 0.92 }) && self.e.mode == "split" {
                        self.e.active = i;
                    }
                    self.hist_hold = ui.input(|i| i.time) + 0.4;
                }
            }
        }
    }

    /// Границы между рамками на результате высотой h: (y границы, y верха верхней рамки, высота пары).
    fn split_edges(&self, h: f32) -> Vec<(f32, f32, f32)> {
        let (mut top, mut mh) = (0.0, h);
        if self.e.has_sdvg() {
            let (y0, y1) = self.e.sdvg_box(h);
            mh = h - (y1 - y0);
            top = if self.e.sdvg_top { y1 } else { 0.0 };
        }
        let hs = self.e.panel_slots();
        let total: u32 = hs.iter().sum();
        let px: Vec<f32> = hs.iter().map(|x| mh * *x as f32 / total as f32).collect();
        let mut out = vec![];
        let mut y = top;
        for j in 0..px.len().saturating_sub(1) {
            out.push((y + px[j], y, px[j] + px[j + 1]));
            y += px[j];
        }
        out
    }

    // ---------- сохранение ----------

    pub(crate) fn export_origin(&mut self,source_id:String,stamp:String) {
        self.export_id=source_id;
        self.export_stamp=stamp;
    }

    fn export_request(&mut self) -> Option<crate::export_queue::Request> {
        if self.board.is_some() {self.say("Сначала примени монтаж основной дорожки или выйди из него.");return None;}
        if !self.asset_snapshot_ready() { return None; }
        let clip=self.clip.clone()?;
        if self.e.look.sharp && let Some(reason)=crate::upscale::availability(&self.ctx).reason() {
            self.say(reason);
            return None;
        }
        let Some(source)=self.e.reel.as_ref().map(|r|r.proof.clone()).or_else(||self.active_source.clone()) else {
            self.say("Не удалось проверить исходник. Открой клип заново.");
            return None;
        };
        self.e.save_scene();
        let cfg=self.store.lock().unwrap();
        Some(crate::export_queue::Request {
            clip,source, edit:self.e.clone(),description:self.desc.trim().into(),
            directory:cfg.cfg.edited_root(),stamp:draft_stamp(&self.e,&self.desc),gpu:cfg.cfg.gpu_encode,paired:false,
        })
    }

    pub(crate) fn export(&mut self) {
        if self.export_check.is_none() && let Some(req)=self.export_request() {
            self.export_check=Some(crate::export_queue::Preflight::new(req,&self.eng.exports));
        }
    }

    pub(crate) fn enqueue_export(&mut self) {
        if self.export_check.is_none() && let Some(req)=self.export_request() {
            if req.edit.privacy_needs_review() {
                self.export_check=Some(crate::export_queue::Preflight::new(req,&self.eng.exports));
            } else {
                self.queue_request(req);
            }
        }
    }

    fn queue_request(&mut self,req:crate::export_queue::Request) {
        if self.pending_exports.iter().any(|(id,stamp,_)|id==&req.clip.id && stamp==&req.stamp) {
            self.say("Передаю этот клип в очередь…");
            return;
        }
        self.remember_draft(true);
        self.eng.exports.start(self.eng.tx.clone(), &self.eng.store);
        let (id,stamp)=(req.clip.id.clone(),req.stamp.clone());
        let paired=req.paired;
        match self.eng.exports.submit(req.jobs()) {
            Ok(tickets)=>{
                for ticket in tickets {self.pending_exports.push((id.clone(),stamp.clone(),ticket));}
                self.say(if paired {"Передаю версии 9:16 и 16:9 в очередь…"}else{"Передаю клип в очередь…"});
            }
            Err(error)=>self.say(error),
        }
    }

    pub(crate) fn export_dialog(&mut self,ctx:&egui::Context,p:&Pal) {
        self.tick_drafts();
        // Runs on all tabs. Finish an explicit import even after leaving the editor.
        if self.previews.adding() || self.library.busy() {
            self.collect_asset_results();
            if !self.previews.adding() && !self.library.busy() { self.remember_draft(true); }
        }
        let mut receipts=Vec::new();
        self.pending_exports.retain(|(id,_,ticket)| {
            let Some(status)=ticket.poll() else {return true;};
            receipts.push((id.clone(),ticket.id,status));
            false
        });
        for (id,job,result) in receipts {
            match result {
                Ok(()) if self.eng.exports.accepted_job_active(job)=>{
                    if self.clip.as_ref().is_some_and(|c|c.id==id) {
                        self.export_error=None;
                        self.saved_ok=false;
                    }
                    self.say("Клип добавлен в очередь экспорта. Можно продолжать монтаж.");
                }
                Ok(())=>{} // A faster completion/error event takes precedence.
                Err(error)=>self.eng.emit(Event::Notice(Notice::Error(error))),
            }
        }
        if !self.pending_exports.is_empty(){ctx.request_repaint_after(std::time::Duration::from_millis(100));}
        let Some(mut dialog)=self.export_check.take() else {return;};
        match dialog.show(ctx,p,&self.eng.exports) {
            Some(true)=>{
                let mut req=dialog.request;
                if self.clip.as_ref().is_some_and(|c|c.id==req.clip.id) && draft_stamp(&self.e,&self.desc)==req.stamp {
                    self.e.output=req.edit.output;
                }
                req.stamp=draft_stamp(&req.edit,&req.description);
                self.queue_request(req);
            }
            Some(false)=>{}
            None=>self.export_check=Some(dialog),
        }
    }

    // ---------- для проверки ----------

    pub fn speed_test(&mut self, speed: f64, volume: f32) {
        self.set_preview_speed(speed);
        self.e.volume = volume;
        self.player.set_volume(volume);
    }

    pub fn speed_track_test(&mut self, show: bool) {
        self.e.music = show.then(|| edit::Music { path: self.e.path.clone(), vol: 0.0, at: 0.0, from: 0.0, dur: self.e.dur, repeat: false, length: None });
        self.timeline_zoom = if show { 2.0 } else { 1.0 };
    }

    pub fn timeline_test_scene(&mut self) {
        self.speed_track_test(true);
        self.timeline_zoom = 1.0;
        self.e.banners = vec![Banner { path:self.e.path.clone(), video:true, d:3.0, t:2.0, max:self.e.dur, sound:self.e.has_audio,
            aspect:self.e.size.0 as f64 / self.e.size.1.max(1) as f64, ..self.bn_next.clone() }];
        self.e.texts = vec![Text { text: "Надпись".into(), font:self.text_font.clone(), size:56.0, color:"Белый".into(),
            x:0.5, y:0.4, anim:"Без анимации".into(), out: "Без анимации".into(), at:1.0, length:Some(6.0) }];
        self.e.subs = vec![subs::Phrase { t0:0.5,t1:2.5,text:"Первая фраза".into() },
            subs::Phrase { t0:3.0,t1:3.5,text:"Да".into() },
            subs::Phrase { t0:4.0,t1:self.e.dur.min(8.),text:"Вторая фраза".into() }];
        self.sub_sel = Some(1);
        self.tool = 2;
        self.e.layer = Some(Layer::Banner(0));
    }

    pub fn preview_test_scene(&mut self, step: usize) {
        match step {
            0 => self.preview_mode(Some(1)),
            1 => self.preview_mode(Some(0)),
            2 => {
                self.preview_mode(None);
                self.e.subs = (0..32).map(|i| subs::Phrase {
                    t0: i as f64 / 4., t1: (i+1) as f64 / 4., text: format!("Фраза {}", i+1)
                }).collect();
                self.sub_sel = Some(29);
                self.scroll_tools = true;
            }
            3 => {
                self.sub_sel = Some(0);
                self.scroll_tools = true;
            }
            _ => self.timeline_test_scene(),
        }
    }

    pub fn overlay_test_scene(&mut self, step: usize) {
        match step {
            0 => {
                self.e.texts.clear();
                self.e.blurs.clear();
                self.seek_preview(1.);
                self.text_input = "Важный момент".into();
                self.add_text_at_cursor();
            }
            1 => {
                self.add_blur([0.13,0.35,0.85,0.56]);
                self.e.blurs[0].strength = 90.;
            }
            2 => {
                self.set_tracks_expanded(true);
                self.tracks_sidebar = true;
                self.tracks_preview = 1;
            }
            3 => {
                self.text_input = "Вторая надпись с длинным названием".into();
                self.add_text_at_cursor();
                self.select_text(0);
            }
            4 => self.seek_preview(5.),
            6 => self.preview_mode(Some(1)),
            7 => self.preview_mode(None),
            8 => {
                self.large_preview = None;
                self.e.blurs.clear();
                self.e.texts.truncate(1);
                self.e.texts[0].text = "Важный момент".into();
                self.e.texts[0].y = 0.26;
                self.e.texts[0].size = 105.;
                self.e.banners = vec![Banner { path:self.e.path.clone(), video:true,
                    d:1., t:2., pause:true,blur:true, x:0.5,y:0.55,w:0.65,aspect:16./9.,
                    max:self.e.dur, sound:self.e.has_audio,
                    anim:"Без анимации".into(),out:"Без анимации".into(), ..self.bn_next.clone() }];
                self.e.subs=vec![subs::Phrase{t0:1.,t1:4.,text:"Проверка".into()}];
                self.e.track_order.clear();
                self.e.layer=Some(Layer::Banner(0));
                self.tool_top_test(3);
                self.seek_preview(2.);
            }
            9 => self.e.track_order = vec![VideoTrack::Text(0),VideoTrack::Banner(0),VideoTrack::Subs],
            10 => self.select_text(1),
            11 | 12 | 13 => {
                self.set_tracks_expanded(false);
                self.e.texts.truncate(1);
                self.e.blurs.clear();
                let t = &mut self.e.texts[0];
                t.text = if step == 12 {
                    "СверхдлиннаяНадписьБезПробелов1234567890".into()
                } else {
                    "Вторая надпись с длинным названием".into()
                };
                t.size = 180.;
                (t.x, t.y) = if step == 12 { (1., 0.) } else { (0.5, 0.5) };
                if step == 13 {
                    self.e.mode = "frame".into();
                    self.e.crop = None;
                }
                self.select_text(0);
            }
            _ => self.set_tracks_expanded(false),
        }
    }

    pub fn preset_test(&mut self) -> String {
        if let Err(err) = self.presets.put(self.e.to_preset("Вебка сверху")) {
            return format!("Шаблон не сохранён. {}", store::disk_hint(&err));
        }
        self.preset_pick = "Вебка сверху".into();
        let pr = self.presets.get("Вебка сверху").cloned().unwrap();
        self.e.mode = "fill".into();
        self.apply_preset_now(&pr)
    }

    pub fn is_exporting(&self) -> bool {
        self.exporting.is_some()
    }

    pub fn seek_test(&mut self, t: f64) {
        self.seek_preview(t);
    }

    pub fn stop_export_test(&self) {
        self.eng.exports.cancel_all();
        if let Some(job)=&self.exporting { job.cancel(); }
    }

    pub(crate) fn survey_test(&mut self, step:usize) {
        if step==12{
            self.player.seek(self.e.dur*0.45);
            self.start_board();if let Some(b)=&mut self.board{b.split_here();}return
        }
        self.board=None;
        self.director.choosing=step==9;
        self.timeline_tools.open=match step {7=>Some(TimelineGroup::Audio),8=>Some(TimelineGroup::More),_=>None};
        self.set_tool(if step<TOOLS.len(){step}else{0},0.);
        self.output_options=step==10;
        if step==11 {self.expand_tracks_test();}
    }

    pub(crate) fn test_output_options(&mut self) { self.output_options=true; }

    pub fn export_test(&mut self) {
        self.enqueue_export();
    }

    pub(crate) fn preview_test_state(&self) -> (bool, bool) {
        let frame = self.frame_tex.is_some() && self.frame_img.is_some();
        let pending = self.assets_pending() || self.player.pending_frame()
            || (self.player.playing && !frame);
        (frame && !pending, pending)
    }

    pub fn add_banner_test(&mut self) -> Option<String> {
        self.refresh_assets();
        if self.banner_files.is_empty() {
            return Some("баннеров в папке нет".into());
        }
        self.banner_pick = 0;
        self.bn_next.t = 1.0;
        self.bn_next.d = 1.5;
        self.bn_next.pause = true;
        let prev = std::mem::replace(&mut self.bn_prepare, true);
        self.add_banner();
        self.bn_prepare = prev;
        if self.previews.adding() { return Some("Загрузка баннера с остановкой начата.".into()); }
        Some(format!("баннеров: {}, остановки {:?}", self.e.banners.len(), self.e.pauses()))
    }

    pub fn sub_drag_test(&mut self) -> String {
        let before = format!("{:?}", self.e.subs.iter().map(|x| (x.t0, x.t1)).collect::<Vec<_>>());
        self.drag_sub(1, 0, 0.0, 2.6); // сдвиг второй фразы
        self.drag_sub(0, 2, 0.0, 3.5); // растяжка первой упирается во вторую
        self.drag_sub(1, 1, 0.0, 2.0); // начало второй не заходит на первую
        self.sub_sel = Some(1);
        format!("фразы до {before} после {:?}", self.e.subs.iter().map(|x| (x.t0, x.t1)).collect::<Vec<_>>())
    }

    /// Запускает просмотр с заданной громкостью (в проверке — 0, чтобы не шуметь).
    pub fn play_test(&mut self, volume: f32) {
        self.e.volume = volume;
        self.player.set_volume(volume);
        self.toggle_play();
    }

    pub fn clock_test(&self) -> String {
        format!("{} источник {:.2} кадр {:.2} шкала {:.2} остановка под медиа {}", self.player.clock_name(), self.player.now_pos(), self.player.pos, self.timeline_position(), self.bn_hold.is_some())
    }

    pub fn stop_test(&mut self) {
        if self.player.playing {
            self.toggle_play();
        }
        self.e.volume = 1.0;
        self.player.set_volume(1.0);
    }

    pub fn test_library(&mut self, open: bool) {
        self.tool = 3;
        self.library.open = open;
    }

    pub fn test_catalog(&mut self, tab:usize, query:&str) {
        self.test_library(true);
        self.library.test_search(&self.ctx,tab,query);
    }

    pub fn expand_tracks_test(&mut self) {
        self.set_tracks_expanded(true);
    }

    pub fn test_frame_option(&mut self, shape:FrameShape) {
        self.tool_top_test(0);
        if self.e.mode=="split" && !self.e.rects.is_empty(){
            self.e.active=0;
            self.e.rects[0].shape=shape;
        } else {self.e.shape=shape;}
        self.make_blur();
    }

    pub fn test_shapes(&mut self, enable: bool) {
        if enable {
            self.tool_top_test(0);
            self.e.mode = "split".to_owned();
            self.e.default_rects();
            self.e.set_share(0, 35.0);
            self.e.rects[0].shape = FrameShape::Circle;
            self.e.rects[1].shape = FrameShape::Rounded;
            self.make_blur();
            self.commit_step();
        } else {
            self.undo_step();
        }
    }

    pub fn test_bleep(&mut self) {
        self.library.open=false;
        self.e.ranges.clear();
        let offset=if self.e.dur>=600. {570.} else {0.};
        self.beep_sound = Sound::Low;
        self.test_set_beep_at(offset+2.);
        self.beep_sound = Sound::Classic;
        self.test_set_beep_at(offset+4.);
        if offset>0. {
            self.timeline_zoom=1.;
            self.zoom_timeline(self.e.dur/11.,offset+4.,Some(0.45));
        }
        self.expand_tracks_test();
    }

    fn test_set_beep_at(&mut self, time:f64) {
        self.seek_preview(time);
        self.add_beep();
    }

    /// Открывает инструмент: панель видна с самого верха.
    /// Открыть клип как в первый раз: без шаблона и без найденного раньше, чтобы сработал поиск вебки.
    pub fn cam_open_test(&mut self, c: &Clip) -> String {
        self.cam_cache.clear();
        self.presets.auto = None;
        self.e = Edit::default();
        self.clip = None;
        self.queue = vec![c.clone()];
        match self.load(c) {
            Ok(_) => format!("автопоиск: открыт «{}», вид {}", c.title, self.e.mode),
            Err(e) => e,
        }
    }

    pub fn cam_pending_test(&self) -> bool {
        self.cam_job.is_some()
    }

    pub fn cam_state_test(&self) -> String {
        format!("автопоиск: вид {}, рамки {:?}", self.e.mode, self.e.rects.iter().map(|r| (r.name.clone(), r.rect.map(|v| (v * 100.0).round() / 100.0), r.weight.round())).collect::<Vec<_>>())
    }

    pub fn look_test(&mut self) {
        self.e.look = edit::Look { bright: 12, contrast: 20, sat: 35, warm: 25, skin: true, skin_k: 60, sharp: true };
    }

    pub fn tool_top_test(&mut self, tool: usize) {
        self.tool = tool;
        self.scroll_tools = false;
    }

    /// Открывает инструмент. У субтитров панель прокручена к списку фраз.
    /// Масштаба рабочей области больше нет: колонки сами делят окно, число оставлено ради прежнего вызова.
    /// Для проверки: вырезанный кусок, кусок без звука и аудио под клипом; what — что выбрать (0 — кусок, 1 — аудио).
    pub fn montage_test(&mut self, what: u8) {
        if self.e.ranges.is_empty() {
            self.e.ranges.push(edit::Range { t0: 3.0, t1: 4.5, cut: true, beep: 0.0, sound: Default::default() });
            self.e.ranges.push(edit::Range { t0: 7.0, t1: 9.0, cut: false, beep: 0.0, sound: Default::default() });
            let wav = std::env::temp_dir().join("fc_montage_test.wav");
            let _ = crate::ff::run(&["-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=3", &wav.to_string_lossy()]);
            self.e.music = Some(edit::Music { path: wav.to_string_lossy().into(), vol: 0.5, at: 1.0, from: 0.0, dur: 3.0, repeat: false, length: None });
        }
        self.time_sel = Some(if what == 0 { TimeSel::Range(0) } else { TimeSel::Music });
    }

    pub fn tool_test(&mut self, tool: usize, _scale: f32) {
        self.tool = tool;
        self.scroll_tools = tool == 2;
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
    let label = if source { "Увеличить исходник" } else { "Увеличить результат" };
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
        .on_hover_text(format!("{label} · Esc для возврата"))
}

/// Кнопка вида клипа: на всю ширину колонки, выбранная подсвечена, подсветка плавная.
fn mode_button(ui: &mut Ui, p: &Pal, text: &str, key: &str, on: bool, width: f32) -> egui::Response {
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
        let r = crate::w::edit_field(ui,p,true,egui::TextEdit::singleline(&mut q).hint_text("поиск шрифта").desired_width(width.max(200.0)));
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
                    0 => "Основные",
                    1 => "Свои шрифты",
                    _ => "Системные шрифты",
                };
                ui.label(egui::RichText::new(head).font(w::fb(w::T_HINT)).color(p.muted));
            }
            let label = if e.cyr { e.name.clone() } else { format!("{} · без кириллицы", e.name) };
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
    if w::button_compact(ui, p, "Добавить шрифт…", Kind::Soft, true).on_hover_text("Файлы .ttf, .otf, .ttc копируются в папку fonts программы").clicked() {
        if let Some(files) = rfd::FileDialog::new().add_filter("Шрифты", &["ttf", "otf", "ttc"]).pick_files() {
            let n = paint::add_files(&files);
            note = Some(if n > 0 { format!("Добавлено шрифтов: {n}. Они в начале списка, в разделе «Свои шрифты».") } else { "Не получилось скопировать шрифт.".into() });
        }
    }
    // список шрифтов перечитывается сам, когда в папке что-то меняется: кнопка «Обновить» больше не нужна
    if w::button_compact(ui, p, "Папка шрифтов", Kind::Soft, true).on_hover_text("Положи туда свои шрифты: они появятся в списке сами").clicked() {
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
