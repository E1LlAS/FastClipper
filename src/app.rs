//! Главное окно: стримеры слева, вкладки с плавными переходами, список клипов, записи, YouTube, настройки.
use crate::w::{GlassCombo as _, GlassUi as _};
use crate::editor_ui::EditorUi;
use crate::engine::{Engine, Event, Notice, RecordingSource};
use crate::extra;
use crate::yt_preview::{self, Preview};
use crate::history::{self, History};
use crate::store::{self, Clip, Shared, Store, Streamer};
use crate::twitch::{self, Vod};
use crate::w::{self, Kind, Pal};
use crossbeam_channel::Receiver;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

// «Фильмы» и «YouTube» остаются категориями на диске и в старых черновиках.
pub(crate) const VIDEO_TAB: usize = 3;
pub(crate) const DESKTOP_TAB: usize = 4;
const SETTINGS_TAB: usize = 5;
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SettingsAnchor { #[default] Gpu, SubtitleSearch, Upscale, Review }

impl SettingsAnchor {
    fn page(self) -> usize {
        match self { Self::Gpu => 0, Self::SubtitleSearch | Self::Upscale | Self::Review => 4 }
    }
}

pub(crate) fn request_dependency_settings(ctx: &egui::Context, anchor: SettingsAnchor) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("dependency_settings_link"),anchor));
    ctx.request_repaint();
}

pub(crate) fn request_gpu_settings(ctx: &egui::Context) {
    request_dependency_settings(ctx, SettingsAnchor::Gpu);
}
pub(crate) fn request_video_sources(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("video_sources_link"),true));
    ctx.request_repaint();
}

const HISTORY_TAB: usize = 6;
pub(crate) const VIDEO_LIST: usize = 2;
pub const TABS: &[&str] = &["Клипы", "Редактор", "Записи", "Видео", "Рабочий стол", "Настройки", "История"];
const TAB_ORDER: &[usize] = &[0, 2, DESKTOP_TAB, VIDEO_TAB, 1, HISTORY_TAB];

pub(crate) fn library_tab(home: &str) -> usize {
    if matches!(home, "YouTube" | "Фильмы") { VIDEO_TAB } else { 0 }
}

/// Страницы настроек в переключателе. Журнал (страница 2) открывается кнопкой внизу настроек.
const PAGES: &[&str] = &["Сохранение", "Эфир", "Внешний вид", "Нейросети", "Программа"];

#[test]
fn settings_tabs_have_distinct_bundled_icons() {
    use ab_glyph::{Font, FontRef};

    let font = FontRef::try_from_slice(include_bytes!("../assets/Phosphor.ttf")).unwrap();
    let mut matched = HashSet::new();
    for &title in PAGES {
        let icon = w::icon_for(title).expect(title);
        assert!(matched.insert(icon) && font.glyph_id(icon).0 != 0, "{title}: {icon}");
    }
}
const PAGE_LOG: usize = 2;
const KINDS: [&str; 4] = ["Исходные", "В работе", "Готовые", "Все"];
const ORIGINAL: usize = 0;
const DRAFT: usize = 1;
const EDITED: usize = 2;
const ALL: usize = 3;
/// Сколько секунд висит всплывающая плашка и сколько ждёт подтверждения красный крестик у стримера.
const TOAST_SEC: f64 = 4.2;
/// Высота полосы просмотра выбранного клипа под списком.
const PREVIEW_H: f32 = 92.0;
const REMOVE_ASK_SEC: f64 = 3.0;

/// Всплывающая плашка с итогом действия.
struct Toast {
    text: String,
    /// 0 — обычное, 1 — получилось, 2 — не получилось.
    kind: u8,
    t0: f64,
    /// Кнопка на плашке: подпись и вкладка, куда она ведёт.
    action: Option<(&'static str, usize)>,
}

/// Кадр клипа для просмотра прямо в списке.
/// Окно сбора клипов зрителей. Настройки правятся в копии и записываются только по «Собрать».
struct ReadyDlg {
    list: Vec<(String, String, bool)>, // логин, имя, отмечен
    period: String,
    top: u32,
    keep: u32,
    quality: u32,
    min: u32,
    remember: bool,
}

struct RecordingDlg {
    source: RecordingSource,
    title: String,
    duration: Option<f64>,
    probe: Option<u64>,
    cfg: store::Config,
    mode: usize,
    seconds: u32,
    advanced: bool,
    transfer: Option<TransferEstimate>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Transfer {
    Cached,
    Video { bytes: u64, duration: Option<f64> },
    Unknown,
}

// Для нарезки движок загружает отдельные файлы во временный каталог.
// Кэш полной записи используется только при открытии всей записи в редакторе.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TransferKey {
    quality: u32,
    editor: bool,
}

struct TransferEstimate {
    key: TransferKey,
    stop: Arc<std::sync::atomic::AtomicBool>,
    rx: Receiver<Transfer>,
    result: Option<Transfer>,
    since: std::time::Instant,
}

impl Drop for TransferEstimate {
    fn drop(&mut self) { self.stop.store(true, std::sync::atomic::Ordering::Relaxed); }
}

impl TransferEstimate {
    fn channel(key: TransferKey) -> (Self, crossbeam_channel::Sender<Transfer>) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        (Self { key, stop, rx, result: None, since: std::time::Instant::now() }, tx)
    }

    fn poll(&mut self) -> Option<Transfer> {
        if self.result.is_none() {
            self.result = match self.rx.try_recv() {
                Ok(data) => Some(data),
                Err(crossbeam_channel::TryRecvError::Empty) if self.since.elapsed().as_secs() < 12 => None,
                _ => {
                    self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    Some(Transfer::Unknown)
                }
            };
        }
        self.result
    }

    fn load(key: TransferKey, source: &RecordingSource, cfg: &store::Config, duration: Option<f64>,
            stop: &std::sync::atomic::AtomicBool) -> Transfer {
        if key.editor && crate::full_recording::cached(source, cfg) {
            return Transfer::Cached;
        }
        let mut seconds = duration;
        // Если длительность ещё неизвестна, используем одни и те же метаданные
        // для оценки размера, длительности клипов и числа последовательных частей.
        let bytes = if key.editor || seconds.is_some() {
            crate::full_recording::estimate(source, key.quality, stop)
        } else {
            match source {
                RecordingSource::Twitch(id) => {
                    seconds = twitch::vod_info(id).ok().flatten().map(|v| v.length as f64).filter(|s| *s > 0.);
                    seconds.and_then(|s| {
                        if stop.load(std::sync::atomic::Ordering::Relaxed) { return None; }
                        twitch::vod_bandwidth(id, key.quality).map(|bps| (bps as f64 * s / 8.).ceil() as u64)
                    })
                }
                RecordingSource::YouTube(url) | RecordingSource::FileOrUrl(url) => {
                    if !extra::ytdlp_path().is_file() { return Transfer::Unknown; }
                    seconds = extra::yt_info_with_stop(url, stop).ok().map(|v| v.length as f64).filter(|s| *s > 0.);
                    seconds.and_then(|s| {
                        if stop.load(std::sync::atomic::Ordering::Relaxed) { return None; }
                        extra::section_bytes(url, s, key.quality, stop)
                    })
                }
            }
        };
        match bytes {
            Some(bytes) if bytes > 0 => Transfer::Video { bytes, duration: seconds },
            _ => Transfer::Unknown,
        }
    }
}

/// Размер по метаданным и среднему битрейту. Не обещаем точность до килобайта.
pub(crate) fn download_size(bytes: u64) -> String {
    match bytes {
        0..=999_999 => history::bytes(bytes),
        1_000_000..=999_999_999 => format!("{:.0} МБ", bytes as f64 / 1e6),
        _ => format!("{:.1} ГБ", bytes as f64 / 1e9).replace('.', ","),
    }
}

/// Условный расчёт при 80 кбит/с (первый выбор в extra::yt_audio).
/// Это не измеренный битрейт конкретной записи.
pub(crate) fn audio_size_example(seconds: f64) -> String {
    let bytes = (seconds * 80_000. / 8.).ceil() as u64;
    format!("≈ {} при 80 кбит/с", download_size(bytes))
}

impl RecordingDlg {
    fn online(&self) -> bool {
        !matches!(&self.source, RecordingSource::FileOrUrl(s) if !s.starts_with("https://") && !s.starts_with("http://"))
    }

    fn transfer_key(&self) -> Option<TransferKey> {
        (self.online() && self.mode != 2).then_some(TransferKey { quality: self.cfg.quality, editor: self.mode == 3 })
    }

    fn request_transfer(&mut self, ctx: &egui::Context) {
        let Some(key) = self.transfer_key() else { return };
        if self.transfer.as_ref().is_some_and(|t| t.key == key) { return; }
        let (estimate, tx) = TransferEstimate::channel(key);
        let stop = estimate.stop.clone();
        self.transfer = Some(estimate);
        let (source, cfg, duration) = (self.source.clone(), self.cfg.clone(), self.duration);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // При быстром переключении качества устаревшие запросы не уйдут в сеть.
            std::thread::sleep(std::time::Duration::from_millis(180));
            if stop.load(std::sync::atomic::Ordering::Relaxed) { return; }
            let result = TransferEstimate::load(key, &source, &cfg, duration, &stop);
            if tx.send(result).is_ok() { ctx.request_repaint(); }
        });
    }

    fn transfer_message(&self, result: Transfer) -> String {
        if result == Transfer::Cached {
            return "Запись уже на компьютере. Скачивать заново не нужно.".into();
        }
        if self.mode != 0 {
            return match result {
                Transfer::Video { bytes, .. } => format!("Скачается вся запись ≈ {}", download_size(bytes)),
                _ => "Скачается вся запись. Узнать размер не удалось.".into(),
            };
        }
        let analysis = match &self.source {
            RecordingSource::Twitch(_) if !self.cfg.use_audio => "чат",
            RecordingSource::Twitch(_) if self.cfg.use_chat => "звук и чат",
            RecordingSource::YouTube(_) if self.cfg.yt_chat && self.cfg.yt_chat_rect.is_some() => "видео для чтения чата",
            RecordingSource::FileOrUrl(_) => "видео в низком качестве",
            _ => "звук",
        };
        let Transfer::Video { bytes, duration } = result else {
            return format!("Размер клипов пока неизвестен. Для анализа понадобится {analysis}.");
        };
        let Some(length) = self.duration.or(duration).filter(|s| *s > 0. && s.is_finite()) else {
            return format!("Размер зависит от найденных моментов. Для анализа понадобится {analysis}.");
        };
        let count = self.cfg.vod_top;
        let per_clip = self.cfg.pre.saturating_add(self.cfg.post).max(1);
        let requested = f64::from(count) * f64::from(per_clip);
        let selected = requested.min(length);
        let size = download_size((bytes as f64 * selected / length).ceil() as u64);
        let clips = if requested > length {
            format!("До {} видео", fmt_len(length))
        } else {
            let noun = if count % 10 == 1 && count % 100 != 11 { "клипе" } else { "клипах" };
            format!("При {count} {noun} по {per_clip} с")
        };
        if matches!(self.source, RecordingSource::YouTube(_)) && !(self.cfg.yt_chat && self.cfg.yt_chat_rect.is_some()) {
            format!("{clips} ≈ {size} + звук {}.", audio_size_example(length))
        } else {
            format!("{clips} ≈ {size} + {analysis} для анализа.")
        }
    }

    fn transfer_hint(&mut self, ui: &mut Ui, p: &Pal) -> bool {
        self.request_transfer(ui.ctx());
        let Some(estimate) = self.transfer.as_mut() else { return true; };
        let result = estimate.poll();
        if let Some(result) = result {
            if let Transfer::Video { duration: Some(seconds), .. } = result {
                self.duration.get_or_insert(seconds);
            }
            w::wrap(ui, p, self.transfer_message(result), w::T_TEXT, false);
        } else {
            let hint = if self.mode == 3 { "Уточняю объём загрузки…" } else { "Уточняю объём загрузки… Можно начать сразу." };
            w::wrap(ui, p, hint, w::T_HINT, true);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        if self.mode == 0 {
            w::wrap(ui, p, "Объём зависит от числа и длины клипов и доступных дорожек.", w::T_HINT, true);
        }
        self.mode != 3 || result.is_some()
    }
}

// Preserve the title and timestamp at compact widths without increasing row height.
fn clip_table_thumb_rect(cell: Rect) -> Rect {
    let width = (cell.width() * 0.35).clamp(44.0, 64.0);
    let height = (width * 9.0 / 16.0).min((cell.height() - 6.0).max(1.0));
    Rect::from_min_size(pos2(cell.left() + 4.0, cell.center().y - height / 2.0), vec2(width, height))
}

#[test]
fn clip_table_thumb_keeps_title_space() {
    for width in [132.0, 180.0, 250.0, 450.0] {
        let cell = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 42.0));
        let preview = clip_table_thumb_rect(cell);
        assert!(cell.contains_rect(preview));
        assert!(preview.width() >= 44.0 && preview.height() <= 36.0);
        assert!(cell.right() - preview.right() - 5.0 >= 75.0);
        assert!((preview.width() / preview.height() - 16.0 / 9.0).abs() < 0.001);
    }
}

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Failed(std::time::Instant),
}

/// Сообщения из фоновой работы показываем без названий служебных программ: человеку они ничего не говорят.
fn friendly(t: String) -> String {
    if !t.contains("yt-dlp") && !t.contains("ffmpeg") {
        return t;
    }
    let pct = t.rsplit_once("… ").map(|x| x.1).filter(|s| s.ends_with('%')).map(|s| format!(" {s}")).unwrap_or_default();
    if t.starts_with("Скачиваю yt-dlp") {
        return format!("Готовлю работу с YouTube, один раз…{pct}");
    }
    if t.starts_with("yt-dlp скачан") {
        return "YouTube готов к работе.".into();
    }
    if t.starts_with("Скачиваю ffmpeg") || t.starts_with("Распаковываю ffmpeg") {
        return format!("Готовлю работу с видео, один раз…{pct}");
    }
    if t.starts_with("ffmpeg установлен") {
        return "Всё для работы с видео готово.".into();
    }
    t.replace("yt-dlp", "помощник для YouTube").replace("ffmpeg", "помощник для видео")
}

fn startup_video_notice(result: Result<std::path::PathBuf, String>) -> Option<Notice> {
    result.err().map(Notice::Warning)
}

#[test]
fn unavailable_ffmpeg_never_uses_success_dialog() {
    // Includes words that the generic notice heuristic treats as successes.
    let diagnostic = "FFmpeg не установлен: нужна доверенная копия ffmpeg.exe. Старые автоматически скачанные копии не запускаются.";
    assert_eq!(startup_video_notice(Err(diagnostic.into())), Some(Notice::Warning(diagnostic.into())));
    assert_eq!(startup_video_notice(Ok("ffmpeg.exe".into())), None);
}

/// Тон сообщения, пришедшего из фоновой работы: по словам видно, получилось или нет.
fn tone(t: &str) -> Option<u8> {
    let l = t.to_lowercase();
    if l.ends_with('…') || l.contains('%') {
        return None;
    }
    const BAD: &[&str] = &["не получил", "не найден", "не ответил", "не скачал", "не сохранил", "не загрузил", "не открыл", "не поставил", "не принял", "не удалось", "ошибк", "нет места"];
    const GOOD: &[&str] = &["сохранён", "сохранен", "скачан", "установлен", "поставлена", "скопирован"];
    if BAD.iter().any(|w| l.contains(w)) {
        Some(2)
    } else if GOOD.iter().any(|w| l.contains(w)) {
        Some(1)
    } else {
        None
    }
}
const TRANS: f64 = 0.155;

pub const SCALE_TEXT: &str = "75 и выше — Огонь. 55–74 — Хороший. 35–54 — Средний. Ниже 35 — Слабый.

Эфиры и записи
  • ускорение чата — до 55 баллов
  • доля реакций во время всплеска — до 30
  • совпадение чата и громкого звука — до 15
Сильный звук сам по себе даёт до 65 баллов. Из двух оценок берётся большая. На YouTube активность чата оценивается по движению в выбранной области.

Клипы зрителей
  • просмотры — до 25 баллов
  • темп набора с поправкой на возраст — до 10
  • длина 8–60 секунд — до 10
  • устойчивый перепад громкости — до 30
  • слышимый подъём от 3 до 6 секунд подряд — до 20
  • отдельное название — до 5

При включённой оценке ИИ это первичные баллы. После разбора учитываются событие, развязка, контекст, завершённость и темп. Сохранённые клипы можно оценить в «Настройки → Нейросети».";

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Score,
    Login,
    Source,
    Title,
    Dur,
    Created,
}

#[derive(Default)]
struct ClipList {
    rows: bool,
    kind: usize,
    search: String,
    sort: Option<(Col, bool)>,
    sel: HashSet<String>,
    anchor: Option<String>,
}

mod components;
mod review_ui;
mod clip_thumb;
mod cards;
mod recordings;
mod live_options;
pub(crate) mod desktop;
mod update_ui;
use update_ui::UpdateState;
mod video;
mod cinema_ui;

struct DraftOpenChoice {
    clip:Clip,
    media:Option<crate::editor_ui::PreparedMedia>,
    gate:Option<crate::editor_ui::DraftGate>,
}

pub struct App {
    live_dialogs: std::collections::VecDeque<live_options::Dialog>,
    pub store: Shared,
    pub eng: Engine,
    rx: Receiver<Event>,
    pub pal: Pal,
    theme: String,
    tab: usize,
    components: components::Panel,
    model_check: crate::review::Installer,
    desk:desktop::State,
    tab_t0: f64,
    page: usize,
    page_t0: f64,
    status: String,
    progress: f32,
    busy: bool,
    last_clip_at: Option<f64>,
    logs: Vec<String>,
    add_text: String,
    picker: live_options::Picker,
    setup_site: usize,
    lists: [ClipList; 3],
    video: video::State,
    cinema: cinema_ui::State,
    confirm_delete: Option<(Vec<String>, bool)>,
    /// окно «Собрать клипы зрителей»: выбор стримеров и настройки до запуска
    ready_dlg: Option<ReadyDlg>,
    recording_dlg: Option<RecordingDlg>,
    compilation_dlg: Option<crate::compilation::Dialog>,
    transcript_dlg: Option<crate::transcript::Dialog>,
    extend_dlg: Option<crate::extend::Dialog>,
    slice_result: Option<Result<(usize, usize), String>>,
    /// Открыто окно удаления программы; внутри галочки: настройки, инструменты, клипы.
    confirm_uninstall: Option<[bool; 3]>,
    vod_login: String,
    vods: Vec<Vod>,
    vod_covers: recordings::Covers,
    vod_rows: bool,
    vod_sel: Option<String>,
    vod_url: String,
    /// Проверяем формат ссылки только при изменении поля, а не в каждом кадре.
    clip_link: String,
    clip_slug: Option<String>,
    /// Новая версия из GitHub, если она вышла.
    update: Option<crate::update::Release>,
    update_state: UpdateState,
    opening_editor: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    draft_open_choice: Option<DraftOpenChoice>,
    /// Открыто окно палитры: что красим, 0 — акцент, 1 — лого.
    palette_open: Option<usize>,
    /// Папка, которую пользователь выбирает при первом запуске; None — уже выбрана.
    setup_dir: Option<String>,
    /// Верх и низ карточки вкладки с прошлого кадра: по ним выравнивается левая панель.
    card_y: (f32, f32),
    compact_streamers_open: bool,
    compact_streamers_refocus: bool,
    youtube: Preview,
    history: History,
    restore: Option<history::Confirm>,
    chat_pick: Option<(egui::TextureHandle, [f32; 4], Option<egui::Pos2>)>,
    token_input: String,
    token_state: (String, bool),
    token_checking: bool,
    pub editor: EditorUi,
    t_start: std::time::Instant,
    /// Плашка с итогом последнего действия.
    toast: Option<Toast>,
    /// Левый и правый край карточки вкладки: по ним плашка встаёт по центру.
    card_x: (f32, f32),
    /// Ник из приветственного окна и стример, у которого надо собрать клипы зрителей сразу после добавления.
    setup_models: bool,
    setup_nick: String,
    collect_after: Option<String>,
    /// Стример, у которого нажали крестик, и когда: второй клик за три секунды убирает его из списка.
    remove_group: Option<(String, Vec<String>)>,
    remove_ask: Option<(String, f64)>,
    /// Поставить курсор в поле ссылки на клип.
    focus_clip_link: bool,
    /// Чьи записи сейчас в списке и идёт ли загрузка: список грузится сам при выборе стримера.
    vods_for: String,
    vods_loading: bool,
    vods_failed: bool,
    /// Идёт фоновая работа: вкладка, где появятся клипы, и сколько клипов было до неё.
    job: Option<(usize, usize)>,
    /// Кадры клипов для полосы просмотра: по номеру клипа.
    thumbs: std::collections::HashMap<String, Thumb>,
    thumb_lru: std::collections::VecDeque<String>,
    thumb_pending: std::collections::HashSet<String>,
    thumb_tx: crossbeam_channel::Sender<(String, Option<egui::ColorImage>)>,
    thumb_rx: Receiver<(String, Option<egui::ColorImage>)>,
    /// Раскрыт блок «Чат на видео» на вкладке YouTube.
    yt_more: bool,
    /// Для самопроверки: прокрутить настройки на столько точек.
    test_scroll: Option<f32>,
    settings_anchor: Option<SettingsAnchor>,

    /// Для самопроверки: нажать «Начать» в приветственном окне.
    test_setup_go: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        store::layout::prepare(&store::app_dir());
        let st = Store::load();
        // новогодняя тема временная: после сезона программа сама возвращается к тёмной
        let mut st = st;
        if st.cfg.theme.starts_with("ny") && !w::ny_season() {
            st.cfg.theme = "dark".into();
        }
        let theme = st.cfg.theme.clone();
        let store: Shared = Arc::new(Mutex::new(st));
        let (tx, rx) = crossbeam_channel::unbounded();
        let eng = Engine::new(store.clone(), tx);
        if std::env::var_os("FC_TEST").is_none() {
            eng.sync_watchers();
            eng.status_poller();
        }
        // Help first launch find intentionally installed tools; do not make
        // downloads or launch vendor code from mutable release feeds.
        if crate::ff::ffmpeg().is_none() {
            if let Some(notice) = startup_video_notice(crate::ff::ensure_ffmpeg(&|_| {})) {
                eng.emit(Event::Notice(notice));
            }
        }
        w::ui_fonts::setup_config(&cc.egui_ctx,&store.lock().unwrap().cfg);
        let pal = { let c = &store.lock().unwrap().cfg; w::configured(&theme, c) };
        crate::logo::NUDGE_ON.store(store.lock().unwrap().cfg.logo_nudge, std::sync::atomic::Ordering::Relaxed);
        {let data=store.lock().unwrap(); store::set_neural(data.cfg.neural_enabled,data.cfg.neural_cpu);}
        crate::ff::GPU_ON.store(store.lock().unwrap().cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
        crate::ff::set_export_ffmpeg_path(&store.lock().unwrap().cfg.export_ffmpeg);
        crate::diagnostics::start();
        // видеокарту проверяем заранее в фоне, чтобы первое сохранение и настройки не ждали
        std::thread::spawn(|| {
            for _ in 0..120 {
                if crate::ff::gpu_encoder().is_some() || crate::ff::gpu_known().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        });
        crate::logo::CALM.store(store.lock().unwrap().cfg.logo_calm, std::sync::atomic::Ordering::Relaxed);
        {
            // давно не открывали – лого встретит спящим; самый первый запуск не считается
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let mut st = store.lock().unwrap();
            if st.cfg.last_seen > 0 {
                crate::logo::set_absence((now - st.cfg.last_seen) as f32 / 86400.0);
            }
            st.cfg.last_seen = now;
            st.save();
        }
        w::apply_style(&cc.egui_ctx, &pal);
        let first = store.lock().unwrap().cfg.streamers.iter().find(|s| !crate::youtube_live::is(&s.login)).map(|s| s.login.clone()).unwrap_or_default();
        let has_token = !store.lock().unwrap().cfg.token.is_empty();
        let editor = EditorUi::new(store.clone(), eng.clone(), cc.egui_ctx.clone());
        // при первом запуске спрашиваем, где завести папку FastClipper; при самопроверке окно не мешает (FC_SETUP его включает)
        let setup_dir = {
            let c = &store.lock().unwrap().cfg;
            let ask = !c.setup_done && (std::env::var("FC_TEST").is_err() || std::env::var("FC_SETUP").is_ok());
            ask.then(|| {
                let out = std::path::PathBuf::from(&c.out_dir);
                let named = out.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("FastClipper")).unwrap_or(false);
                if named { out.parent().map(|x| x.to_path_buf()).unwrap_or(out) } else { store::home().join("Videos") }.to_string_lossy().to_string()
            })
        };
        let (thumb_tx, thumb_rx) = crossbeam_channel::unbounded();
        let mut app = Self {
            store,
            eng,
            rx,
            pal,
            theme,
            tab: 0,
            components: Default::default(),
            model_check: Default::default(),
            desk:Default::default(),
            tab_t0: -10.0,
            page: 0,
            page_t0: -10.0,
            // пока ничего не случилось, строка состояния сама пишет, что сейчас делает программа (см. statusbar)
            status: String::new(),
            progress: 0.0,
            busy: false,
            last_clip_at: None,
            logs: vec![],
            live_dialogs: Default::default(),
            add_text: String::new(),
            picker: Default::default(),
            setup_site: 3,
            lists: Default::default(),
            confirm_delete: None,
            ready_dlg: None,
            recording_dlg: None,
            compilation_dlg: None,
            transcript_dlg: None,
            extend_dlg: None,
            slice_result: None,
            confirm_uninstall: std::env::var("FC_UNINSTALL").ok().filter(|_| std::env::var("FC_TEST").is_ok()).map(|_| [true, true, false]),
            vod_login: first,
            vods: vec![],
            vod_covers: Default::default(),
            vod_rows: false,
            vod_sel: None,
            vod_url: String::new(),
            video: video::State::default(),
            cinema: cinema_ui::State::default(),
            clip_link: String::new(),
            clip_slug: None,
            update: None,
            update_state: UpdateState::Idle,
            opening_editor: None,
            draft_open_choice:None,
            palette_open: std::env::var("FC_PALETTE").ok().filter(|_| std::env::var("FC_TEST").is_ok()).map(|_| 0),
            setup_dir,
            card_y: (0.0, 0.0),
            compact_streamers_open: false,
            compact_streamers_refocus: false,
            youtube: Preview::default(),
            history: History::load(),
            restore: None,
            chat_pick: None,
            token_input: String::new(),
            token_state: (String::new(), has_token),
            token_checking: false,
            editor,
            t_start: std::time::Instant::now(),
            toast: None,
            card_x: (0.0, 0.0),
            setup_models:false,
            setup_nick: String::new(),
            collect_after: None,
            remove_group: None,
            remove_ask: None,
            focus_clip_link: false,
            vods_for: String::new(),
            vods_loading: false,
            vods_failed: false,
            job: None,
            thumbs: Default::default(),
            thumb_lru: Default::default(),
            thumb_pending: Default::default(),
            thumb_tx,
            thumb_rx,
            yt_more: false,
            test_scroll: None,
            settings_anchor: None,

            test_setup_go: false,
        };
        app.token_state.0 = app.token_text();
        // обновления проверяются один раз при запуске, в фоне; в режиме самопроверки сеть не трогаем
        if std::env::var("FC_TEST").is_err() {
            if let Some(message)=crate::update::previous_attempt(){app.say_hint(message);}
            app.check_for_update(false);
        }
        app
    }

    /// Пересобирает цвета из темы и своих цветов акцента и лого.
    fn repal(&mut self, ctx: &egui::Context) {
        self.pal = self.cfg(|c| w::configured(&self.theme, c));
        w::apply_style(ctx, &self.pal);
    }

    /// Строка состояния внизу. Если по словам видно, что это итог или ошибка, рядом всплывает плашка.
    fn say(&mut self, t: impl Into<String>) {
        let t = friendly(t.into());
        if let Some(k) = tone(&t) {
            self.pop(t.clone(), k, None);
        }
        self.status = t;
    }

    /// Получилось: строка состояния и зелёная плашка.
    fn say_ok(&mut self, t: impl Into<String>) {
        let t = t.into();
        self.pop(t.clone(), 1, None);
        self.status = t;
    }

    /// Не получилось: строка состояния и красная плашка.
    fn say_err(&mut self, t: impl Into<String>) {
        let t = friendly(t.into());
        self.pop(t.clone(), 2, None);
        self.status = t;
    }

    /// Подсказка, чего не хватает (ничего не выбрано, пустое поле): строка состояния и обычная плашка.
    fn say_hint(&mut self, t: impl Into<String>) {
        let t = t.into();
        self.pop(t.clone(), 0, None);
        self.status = t;
    }

    fn show_notice(&mut self, notice: Notice) {
        match notice {
            Notice::Success(text) => self.say_ok(text),
            Notice::Warning(text) => self.say_hint(text),
            Notice::Error(text) => self.say_err(text),
        }
    }

    fn pop(&mut self, text: String, kind: u8, action: Option<(&'static str, usize)>) {
        self.toast = Some(Toast { text, kind, t0: self.now(), action });
    }

    /// Запоминает, что началась фоновая работа с клипами: когда она кончится, плашка скажет, сколько клипов прибавилось.
    fn job_started(&mut self, tab: usize) {
        if self.job.is_none() {
            let n = self.store.lock().unwrap().clips.len();
            self.job = Some((tab, n));
        }
    }

    fn shows_new_clips(&self, tab: usize) -> bool {
        let list = &self.lists[if tab == VIDEO_TAB { VIDEO_LIST } else { 0 }];
        self.tab == tab && (tab != VIDEO_TAB || (!self.cinema.visible && self.video.showing_all()))
            && matches!(list.kind, ORIGINAL | ALL) && list.search.trim().is_empty()
    }

    /// Открывает окно сбора клипов зрителей. `only` – из карточки стримера: отмечен только он.
    fn ask_ready(&mut self, only: Option<String>) {
        let mut c = self.cfg(|c| c.clone());
        c.streamers.retain(|s| !crate::youtube_live::is(&s.login));
        if c.streamers.is_empty() {
            self.say_hint("Для клипов зрителей добавь стримера с Twitch или Kick.");
            return;
        }
        let remembered: Vec<&String> = if c.ready_remember { c.ready_pick.iter().filter(|l| c.streamers.iter().any(|s| &s.login == *l)).collect() } else { vec![] };
        let list = c
            .streamers
            .iter()
            .map(|s| {
                let on = match &only {
                    Some(o) => &s.login == o,
                    None => remembered.is_empty() || remembered.contains(&&s.login),
                };
                (s.login.clone(), if s.name.is_empty() { s.login.clone() } else { s.name.clone() }, on)
            })
            .collect();
        self.ready_dlg = Some(ReadyDlg { list, period: c.ready_period, top: c.ready_top.max(c.ready_keep), keep: c.ready_keep, quality: c.ready_quality, min: c.ready_min, remember: c.ready_remember });
    }

    fn ready_window(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.ready_dlg.take() else { return };
        let (mut go, mut close) = (false, false);
        egui::Modal::new(Id::unique("ready")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
            const W: f32 = 760.0;
            const LW: f32 = 230.0;
            ui.set_width(W);
            w::title(ui, p, "Клипы зрителей", w::T_TITLE);
            ui.add_space(w::GAP_S);
            let rw = W - LW - w::GAP_L;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = w::GAP_L;
                // слева стримеры: колонка строго в LW, список столбиком
                ui.allocate_ui_with_layout(vec2(LW, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::Frame::new().fill(p.field).corner_radius(CornerRadius::same(12)).inner_margin(12).show(ui, |ui| {
                    ui.set_width(LW - 24.0);
                    ui.set_min_height(360.0);
                    ui.horizontal(|ui| {
                        w::title(ui, p, "Каналы", w::T_TEXT);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let all = d.list.iter().all(|x| x.2);
                            if w::button(ui, p, if all { "Снять выбор" } else { "Выбрать все" }, Kind::Soft).clicked() {
                                for x in d.list.iter_mut() {
                                    x.2 = !all;
                                }
                            }
                        });
                    });
                    ui.add_space(4.0);
                    crate::frame_ui::scroll_hint(ui);
                    egui::ScrollArea::vertical().id_salt("ready_list").max_height(300.0).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(LW - 30.0);
                            for x in d.list.iter_mut() {
                                ui.horizontal(|ui|{
                                    w::platform_icon(ui,&x.0);
                                    let name=fit_text(ui.painter(),crate::kick::slug(&x.1),w::f(w::T_TEXT),ui.available_width()-34.,false);
                                    w::check(ui,p,&mut x.2,&name).on_hover_text(crate::kick::slug(&x.0));
                                });
                            }
                        });
                    });
                });
                });
                // справа настройки: подпись над полем, чтобы ничего не вылезало за окно
                ui.vertical(|ui| {
                    ui.set_width(rw);
                    ui.spacing_mut().slider_width = rw - 70.0;
                    let head = |ui: &mut Ui, t: &str, hint: &str| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(t).font(w::f(w::T_TEXT)).color(p.text));
                            if !hint.is_empty() {
                                ui.label(egui::RichText::new(hint).font(w::f(w::T_HINT)).color(p.muted));
                            }
                        });
                    };
                    head(ui, "За какой период", "");
                    const PERIODS: [&str; 4] = ["LAST_DAY", "LAST_WEEK", "LAST_MONTH", "ALL_TIME"];
                    let mut i = PERIODS.iter().position(|x| *x == d.period).unwrap_or(0);
                    if w::seg(ui, p, "rd_period", &["За сутки", "За неделю", "За месяц", "За всё время"], &mut i) {
                        d.period = PERIODS[i].into();
                    }
                    ui.add_space(w::GAP_S);
                    head(ui, "Проверить на каждом канале", "по числу просмотров");
                    w::slider_u32(ui, &mut d.top, 5, 50, "");
                    ui.add_space(w::GAP_S);
                    head(ui, "Сохранить с каждого канала", "по оценке клипа");
                    w::slider_u32(ui, &mut d.keep, 1, 20, "");
                    if d.keep > d.top {
                        d.top = d.keep;
                    }
                    ui.add_space(w::GAP_S);
                    head(ui, "Качество видео", "");
                    let q = [480, 720, 1080, 1440, 0];
                    let mut i = q.iter().position(|x| *x == d.quality).unwrap_or(4);
                    if w::seg(ui, p, "rd_qual", &["480", "720", "1080", "2K", "Лучшее"], &mut i) {
                        d.quality = q[i];
                    }
                    ui.add_space(w::GAP_S);
                    head(ui, "Минимальная оценка", "");
                    w::slider_u32(ui, &mut d.min, 0, 90, "");
                    let g = crate::score::grade(d.min as i32);
                    let gt = if d.min == 0 { "Любая оценка".to_string() } else { format!("От {} из 100 · {g} и выше", d.min) };
                    ui.label(egui::RichText::new(gt).font(w::f(w::T_HINT)).color(w::grade_color(p, g)));
                    if d.min >= 70 && d.period == "LAST_DAY" {
                        ui.label(egui::RichText::new("Если клипов мало, увеличь период или снизь оценку.").font(w::f(w::T_HINT)).color(w::grade_color(p, "Средний")));
                    }
                    ui.add_space(w::GAP_S);
                    ui.separator();
                    let n = d.list.iter().filter(|x| x.2).count() as u32;
                    if n == 0 {
                        ui.label(egui::RichText::new("Выбери хотя бы один канал").font(w::fb(w::T_TEXT)).color(p.muted));
                    } else {
                        ui.label(egui::RichText::new(format!("Каналов — {n}  ·  Проверю до {}  ·  Сохраню до {}", n * d.top, n * d.keep)).font(w::fb(w::T_TEXT)).color(p.text));
                        let mb = match d.quality { 480 => 5, 720 => 10, 1080 => 20, _ => 25 } * n * d.top;
                        let min = ((n * d.top * 5) as f32 / 60.0).ceil().max(1.0) as u32;
                        ui.label(egui::RichText::new(format!("На время проверки понадобится около {mb} МБ · ≈ {min} мин")).font(w::f(w::T_HINT)).color(p.muted));
                    }
                });
            });
            ui.add_space(w::GAP_L);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let any = d.list.iter().any(|x| x.2);
                if w::button_dim(ui, p, "Собрать", Kind::Accent, any, false).clicked() && any {
                    go = true;
                }
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    w::check(ui, p, &mut d.remember, "Запомнить каналы");
                });
            });
        });
        if go {
            let logins: Vec<String> = d.list.iter().filter(|x| x.2).map(|x| x.0.clone()).collect();
            self.set_cfg(|c| {
                c.ready_period = d.period.clone();
                c.ready_top = d.top;
                c.ready_keep = d.keep;
                c.ready_quality = d.quality;
                c.ready_min = d.min;
                c.ready_remember = d.remember;
                c.ready_pick = if d.remember { logins.clone() } else { vec![] };
            });
            self.collect_ready(logins);
        } else if !close {
            self.ready_dlg = Some(d);
        }
    }

    /// Собрать клипы зрителей у этих стримеров.
    fn collect_ready(&mut self, logins: Vec<String>) {
        if logins.is_empty() {
            self.say_hint("Сначала добавь канал в панели «Стримеры».");
            return;
        }
        self.say(if logins.len() == 1 { format!("Собираю клипы зрителей · {}", crate::kick::show(&logins[0])) } else { "Собираю клипы зрителей на выбранных каналах…".to_string() });
        self.job_started(0);
        self.eng.fetch_ready(logins);
    }

    fn ask_recording(&mut self, source: RecordingSource, title: String, duration: Option<f64>) {
        let probe = if let RecordingSource::FileOrUrl(path) = &source {
            if !path.starts_with("http") {
                let id = rand::random::<u64>();
                let path = path.clone();
                let tx = self.eng.tx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Event::RecordingDuration(id, crate::ff::video_duration_hint(&path).unwrap_or(0.0)));
                });
                Some(id)
            } else {
                None
            }
        } else {
            None
        };
        let mode = if matches!(&source, RecordingSource::FileOrUrl(path) if !path.starts_with("http")) { 3 } else { 0 };
        self.recording_dlg = Some(RecordingDlg {
            source, title, duration: duration.filter(|n| *n > 0.0), probe,
            cfg: self.eng.cfg(), mode, seconds: 60, advanced: false, transfer: None,
        });
    }

    fn recording_window(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.recording_dlg.take() else { return };
        let online = d.online();
        let busy = self.eng.is_busy();
        let mut transcript = false;
        let mut ready = !busy;
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(Id::unique("recording"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
            let area = ui.ctx().content_rect().size();
            ui.set_width((area.x - 64.0).clamp(240.0, 520.0));
            w::title(ui, p, "Разобрать видео", w::T_TITLE);
            let source_label = match &d.source {
                RecordingSource::Twitch(id) if crate::kick::is_vod(id) => "Запись Kick",
                RecordingSource::Twitch(_) => "Запись Twitch",
                RecordingSource::YouTube(_) => "YouTube",
                RecordingSource::FileOrUrl(_) if online => "Ролик по ссылке",
                RecordingSource::FileOrUrl(_) => "Файл",
            };
            ui.horizontal(|ui| {
                w::label(ui, p, source_label, w::T_HINT, true);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(duration) = d.duration {
                        w::label(ui, p, fmt_len(duration), w::T_HINT, true);
                    }
                    ui.add(egui::Label::new(egui::RichText::new(&d.title).font(w::f(w::T_HINT)).color(p.muted)).truncate())
                        .on_hover_text(&d.title);
                });
            });
            ui.add_space(w::GAP_S);
            ui.vertical_centered(|ui| {
                w::seg_padded(ui, p, "recording_mode", &["Лучшие моменты", "Клипы подряд", "Поиск по тексту", "Вся запись"], &mut d.mode, 8.0);
            });
            if d.mode == 2 { transcript=true; return; }
            ui.add_space(w::GAP_S);
            crate::frame_ui::scroll_hint(ui);
            // Объём виден рядом с кнопкой запуска и не уезжает за край
            // даже в развёрнутых параметрах на небольшом экране.
            let footer = if !online { 0. } else if d.mode == 0 { 48. } else { 24. };
            let reserve = 235. + footer + if busy { 24. } else { 0. };
            egui::ScrollArea::vertical().id_salt("recording_controls").max_height((area.y - reserve).max(85.0)).show(ui, |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(90.0);
                let cfg = &mut d.cfg;
                if d.mode == 0 {
                    w::label(ui, p, "Максимум клипов", w::T_TEXT, false);
                    w::slider_u32(ui, &mut cfg.vod_top, 1, 100, "");
                    if w::button(ui, p, if d.advanced { "Скрыть параметры поиска" } else { "Параметры поиска" }, Kind::Soft).clicked() {
                        d.advanced = !d.advanced;
                    }
                    if d.advanced {
                    let threshold = if cfg.min_score == 0 { "любая оценка" } else { crate::score::grade(cfg.min_score as i32) };
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, "Минимальная оценка", w::T_TEXT, false);
                        let hint = if cfg.min_score == 0 { threshold.to_string() } else { format!("{threshold} и выше") };
                        w::label(ui, p, hint, w::T_HINT, true);
                    });
                    ui.horizontal(|ui| { w::slider_u32(ui, &mut cfg.min_score, 0, 90, ""); w::help(ui,p,"С оценкой 45 останутся моменты от 45 баллов из 100. Укажи 0, чтобы снять ограничение."); });
                        w::label(ui, p, "Чувствительность", w::T_TEXT, false);
                        w::slider_u32(ui, &mut cfg.sensitivity, 1, 5, "");
                        ui.horizontal_wrapped(|ui| {
                            w::label(ui, p, "До момента", w::T_TEXT, false);
                            crate::w::number(ui,egui::DragValue::new(&mut cfg.pre).range(3..=60).suffix(" с"));
                            w::label(ui, p, "После", w::T_TEXT, false);
                            crate::w::number(ui,egui::DragValue::new(&mut cfg.post).range(3..=30).suffix(" с"));
                        });
                        w::check(ui, p, &mut cfg.context, "Захватить фразу и реакцию целиком");
                    }
                } else if d.mode == 1 {
                    w::label(ui, p, "Длительность части", w::T_TEXT, false);
                    ui.horizontal_wrapped(|ui| {
                        crate::w::number(ui,egui::DragValue::new(&mut d.seconds).range(1..=3600).suffix(" с"));
                        let presets = [30, 60, 120, 300];
                        let mut preset = presets.iter().position(|&s| s == d.seconds).unwrap_or(presets.len());
                        if w::seg(ui, p, "recording_seconds", &["30 с", "1 мин", "2 мин", "5 мин"], &mut preset) {
                            d.seconds = presets[preset];
                        }
                    });
                    let details = slice_summary(d.duration, d.seconds);
                    w::wrap(ui, p, details, w::T_HINT, true);
                } else {
                    w::wrap(ui,p,if online {
                        "Видео скачается в папку «Записи» и откроется в редакторе."
                    } else {
                        "Оригинал останется на месте. Монтаж сохранится отдельным файлом."
                    },w::T_TEXT,false);
                    if !online { return; }
                }
                ui.add_space(w::GAP_S);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = w::GAP_L;
                    if d.mode!=3 { ui.vertical(|ui| {
                        w::label(ui, p, "Формат", w::T_TEXT, false);
                        let formats = ["vertical", "horizontal", "both"];
                        let mut format = formats.iter().position(|f| *f == cfg.format).unwrap_or(1);
                        if w::seg(ui, p, "recording_format", &["9:16", "16:9", "Оба"], &mut format) {
                            cfg.format = formats[format].into();
                        }
                    }); }
                    if online {
                        ui.vertical(|ui| {
                            w::label(ui, p, "Качество загрузки", w::T_TEXT, false);
                            let qualities = [480, 720, 1080, 1440];
                            let mut quality = qualities.iter().position(|q| *q == cfg.quality).unwrap_or(2);
                            if w::seg(ui, p, "recording_quality", &["480p", "720p", "1080p", "2K"], &mut quality) {
                                cfg.quality = qualities[quality];
                            }
                        });
                    }
                });
            });
            ui.add_space(w::GAP_S);
            if online { ready &= d.transfer_hint(ui,p); }
            if busy {
                w::wrap(ui, p, "Дождись завершения текущей задачи.", w::T_HINT, true);
            }
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let action = match d.mode {
                    0=>"Найти моменты", 1=>"Нарезать",
                    _ if online && !d.transfer.as_ref().is_some_and(|t|t.result==Some(Transfer::Cached))=>"Скачать и открыть",
                    _=>"Открыть в редакторе",
                };
                go = w::button_dim(ui, p, action, Kind::Accent, ready, false).clicked() && ready;
                cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
            });
        });
        if transcript {
            use crate::transcript::Source;
            let source = match d.source {
                RecordingSource::Twitch(id) => Source::Twitch(id),
                RecordingSource::YouTube(url) => Source::YouTube(url),
                RecordingSource::FileOrUrl(src) => Source::FileOrUrl(src),
            };
            let bytes = match d.transfer.as_mut().and_then(TransferEstimate::poll) {
                Some(Transfer::Video { bytes, .. }) => Some(bytes),
                _ => None,
            };
            self.transcript_dlg = Some(crate::transcript::Dialog::new(source, d.title, &d.cfg)
                .with_download_info(d.duration, bytes));
        } else if go && d.mode==3 {
            self.say("Открываю полную запись…");
            crate::full_recording::open(&self.eng,d.source,d.cfg);
        } else if go {
            let tab = match d.source {
                RecordingSource::Twitch(_) => 0,
                RecordingSource::YouTube(_) | RecordingSource::FileOrUrl(_) => {
                    self.show_video_clips(ORIGINAL);
                    VIDEO_TAB
                }
            };
            self.say(if d.mode == 0 { "Ищу лучшие моменты…" } else { "Готовлю видео к нарезке…" });
            self.job_started(tab);
            self.eng.cut_recording(d.source, d.cfg, (d.mode == 1).then_some(d.seconds));
        } else if !cancel && !modal.should_close() {
            self.recording_dlg = Some(d);
        }
    }

    /// Ставит кадр клипа в очередь, если его ещё нет: кадр берётся один раз и хранится на диске.
    fn want_thumb(&mut self, c: &Clip) {
        // неудачу не запоминаем навсегда: кадр мог не получиться, пока программа для видео ещё скачивалась
        // A visible row is a cache access even when a thumbnail is already ready.
        if self.thumbs.contains_key(&c.id) {
            self.thumb_lru.retain(|id| id != &c.id);
            self.thumb_lru.push_back(c.id.clone());
        }
        match self.thumbs.get(&c.id) {
            Some(Thumb::Loading | Thumb::Ready(_)) => return,
            Some(Thumb::Failed(at)) if at.elapsed() < std::time::Duration::from_secs(15) => return,
            _ => {}
        }
        // Decode only a few rows at once; visible rows are retried after each
        // worker requests a repaint. Never evict a running worker.
        if self.thumb_pending.contains(&c.id) || self.thumb_pending.len() >= 4 {
            return;
        }
        while self.thumbs.len() >= 96 {
            let Some(i) = self.thumb_lru.iter().position(|id| {
                id != &c.id && self.thumbs.get(id).is_some_and(|t| !matches!(t, Thumb::Loading))
            }) else { break };
            if let Some(id) = self.thumb_lru.remove(i) {
                self.thumbs.remove(&id);
            }
        }
        self.thumb_lru.retain(|id| id != &c.id && self.thumbs.contains_key(id));
        self.thumb_lru.push_back(c.id.clone());
        self.thumb_pending.insert(c.id.clone());
        self.thumbs.insert(c.id.clone(), Thumb::Loading);
        let paths=clip_thumb::candidates(c);
        let (id, dur, tx, ctx) = (c.id.clone(), c.duration, self.thumb_tx.clone(), self.editor.ctx().clone());
        std::thread::spawn(move || {
            let img=clip_thumb::load(&id,dur,&paths);
            let _ = tx.send((id, img));
            ctx.request_repaint();
        });
    }

    fn cfg<R>(&self, f: impl FnOnce(&store::Config) -> R) -> R {
        f(&self.store.lock().unwrap().cfg)
    }

    fn set_cfg(&self, f: impl FnOnce(&mut store::Config)) {
        let mut s = self.store.lock().unwrap();
        f(&mut s.cfg);
        s.save();
    }

    pub fn go_tab(&mut self, i: usize, now: f64) {
        if i != self.tab {
            self.cancel_editor_open();
            if TABS[self.tab] == "Редактор" {
                self.editor.leave();
                self.cinema.leaving_editor(&self.editor);
                if self.editor.is_layout_status(&self.status) { self.status.clear(); }
            }

            self.tab = i;
            self.tab_t0 = now;
        }
    }

    fn token_text(&self) -> String {
        self.cfg(|cfg| {
            if let Some(notice) = cfg.twitch_storage_notice() {
                notice.into()
            } else if !cfg.token.is_empty() {
                format!("Подключён аккаунт {}. Токен защищён для этого пользователя Windows и этого профиля FastClipper.", cfg.token_login)
            } else if cfg.twitch_connect_available() {
                "Аккаунт не подключён. Windows защитит токен в этом профиле. Он нужен только для создания клипов на Twitch.".into()
            } else {
                "Для сохранения токена Twitch нужен защищённый профиль Windows. Локальные клипы работают без аккаунта.".into()
            }
        })
    }

    // ---------- события ----------

    pub fn flush_history(&mut self) {
        // Редактор мог открыться в последнем кадре перед закрытием окна.
        while let Ok(event) = self.rx.try_recv() {
            if let Event::EditorOpened(c) = event {
                self.want_thumb(&c);
                let _ = self.history.opened(c);
            }
        }
    }

    fn events(&mut self, now: f64) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Say(t) => self.say(friendly(t)),
                Event::Notice(notice) => self.show_notice(notice),
                Event::Log(t) => {
                    self.logs.push(friendly(t));
                    if self.logs.len() > 500 {
                        self.logs.drain(..self.logs.len() - 500);
                    }
                }
                Event::Progress(t, v) => {
                    self.status = friendly(t);
                    self.progress = v;
                }
                Event::Busy(b) => {
                    self.busy = b;
                    if !b && self.progress >= 0.999 {
                        self.progress = 0.0;
                    }
                    // работа кончилась: плашка говорит, сколько клипов прибавилось, и ведёт к ним
                    if !b {
                        if let Some((tab, before)) = self.job.take() {
                            if let Some(result) = self.slice_result.take() {
                                let (text, kind, saved) = match result {
                                    Ok((saved, total)) if self.eng.stopped() => (format!("Нарезка остановлена. Сохранено {saved} из {total}."), 0, saved),
                                    Ok((saved, total)) if saved == total => (format!("Нарезка готова · {saved} частей."), 1, saved),
                                    Ok((saved, total)) => (format!("Сохранено {saved} из {total} частей. Ошибки в журнале."), 2, saved),
                                    Err(_) if self.eng.stopped() => ("Нарезка остановлена.".into(), 0, 0),
                                    Err(err) => (friendly(format!("Нарезка: {err}")), 2, 0),
                                };
                                let here = self.shows_new_clips(tab);
                                self.pop(text.clone(), kind, (saved > 0 && !here).then_some(("Показать клипы", tab)));
                                self.status = text;
                                self.progress = 0.0;
                                continue;
                            }
                            let n = self.store.lock().unwrap().clips.len().saturating_sub(before);
                            let name = TABS[tab];
                            if self.eng.stopped() {
                                self.status = if n > 0 { format!("Остановлено. Новых клипов: {n}.") } else { "Остановлено.".into() };
                            } else if n > 0 {
                                let t = format!("Готово. Новых клипов: {n}. Они на вкладке «{name}».");
                                let here = self.shows_new_clips(tab);
                                self.pop(t.clone(), 1, (!here).then_some(("Показать клипы", tab)));
                                self.status = t;
                            } else {
                                let t = "Новых клипов не нашлось. Что именно произошло, написано в журнале работы (в настройках).".to_string();
                                self.pop(t.clone(), 0, None);
                                self.status = t;
                            }
                        }
                    }
                }
                Event::ClipAdded => self.last_clip_at = Some(now),
                Event::Clips | Event::Status => {}
                Event::OpenEditor(c) => self.open_editor(Some(c),now),
                Event::EditorPrepared { clip, scope, media } => {
                    if self.opening_editor.as_ref().is_some_and(|job| std::sync::Arc::ptr_eq(&scope, job)) {
                        self.opening_editor.take();
                        match media {
                            Ok(media)=>self.finish_editor_open(clip,now,*media),
                            Err(err)=>self.say_err(err),
                        }
                    }
                }
                Event::CinemaParts(result) => {
                    self.job_started(VIDEO_TAB);
                    if let Ok((c,t,n,source)) = result {
                        self.remember_source(&c, *t, n, source);
                    }
                }
                Event::CinemaReady(result) => match result {
                    Ok((c,t,n,source))=>{
                        self.editor.remember_episode(true);
                        self.remember_source(&c, *t, n, source);
                        self.open_editor(Some(c),now);
                    }
                    Err(msg)=>self.say_err(msg),
                },
                Event::EditorOpened(c) => {
                    self.want_thumb(&c);
                    if let Err(e) = self.history.opened(c) {
                        self.say_err(format!("История не сохранилась на диске. {e}"));
                    }
                }
                Event::NeedRestore(c) => self.open_editor(Some(c),now),
                Event::Restored(result) => match result {
                    Ok(c) => {
                        if !c.is_full_recording() {
                            let mut store = self.store.lock().unwrap();
                            if let Some(old) = store.clips.iter_mut().find(|k| k.id == c.id) {
                                old.src.clone_from(&c.src);
                                old.files.clone_from(&c.files);
                                old.duration = c.duration;
                                old.source.clone_from(&c.source);
                                old.title.clone_from(&c.title);
                                if let Some(size) = c.rest.get("download_bytes") {
                                    old.rest.insert("download_bytes".into(), size.clone());
                                }
                                store.save();
                            } else {
                                store.add_clip(c.clone());
                            }
                        }
                        self.thumbs.remove(&c.id);
                        let _ = std::fs::remove_file(store::cache_dir().join("thumbs").join(format!("{}.jpg", store::safe_name(&c.id))));
                        self.open_editor(Some(c), now);
                    }
                    Err(_) if self.eng.stopped() => self.say_hint("Восстановление остановлено."),
                    Err(e) => self.say_err(friendly(format!("Клип не удалось восстановить. {e}"))),
                },
                Event::SliceFinished(result) => self.slice_result = Some(result),
                Event::RecordingDuration(id, duration) => {
                    if let Some(dialog) = &mut self.recording_dlg {
                        if dialog.probe == Some(id) && duration > 0.0 {
                            dialog.duration = Some(duration);
                        }
                    }
                }
                Event::Vods(login, r) => {
                    // ответ по стримеру, которого уже сменили в списке, не нужен
                    if login != self.vod_login {
                        continue;
                    }
                    self.vod_covers = Default::default();
                    self.vods_loading = false;
                    self.vods_failed = r.is_err();
                    self.vods_for = login.clone();
                    self.vod_sel = None;
                    match r {
                        Ok(v) => {
                            // список виден и так; в строку состояния идёт только то, что записей нет
                            if v.is_empty() {
                                self.status = format!("{login}: сохранённых записей нет. Поищи ролик в разделе «Видео».");
                            } else if self.status.ends_with("загружаю список записей…") {
                                self.status.clear();
                            }
                            self.vods = v;
                        }
                        Err(e) => {
                            self.vods.clear();
                            self.say_err(format!("Записи не загрузились: {e}"));
                        }
                    }
                }
                Event::Added(r, _) => match r {
                    Err(e) => {
                        self.collect_after = None;
                        self.say_err(e);
                    }
                    Ok(u) => {
                        self.queue_streamers(vec![Streamer {
                            login: u.login, id: u.id, name: u.name, watch: true, live: None, linked_to: None,
                        }], false);
                    }
                },
                Event::YtFrame(r) => match r {
                    Ok((p, _)) => match image::open(&p) {
                        Ok(img) => {
                            let img = img.to_rgb8();
                            let ci = egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw());
                            let tex = self.editor.ctx().load_texture("chatpick", ci, egui::TextureOptions::LINEAR);
                            let r = self.cfg(|c| c.yt_chat_rect).unwrap_or([0.72, 0.1, 1.0, 0.9]);
                            self.chat_pick = Some((tex, r, None));
                            self.say("Выдели чат на кадре.");
                        }
                        Err(e) => self.say(format!("Кадр не открылся: {e}")),
                    },
                    Err(e) => self.say(format!("Кадр не получился: {e}")),
                },
                Event::Update(r) => {
                    let asked = self.update_state == UpdateState::ManualCheck;
                    self.update_state = UpdateState::Idle;
                    match r {
                        Ok(Some(rel)) => {
                            self.say_ok(format!("Доступна версия {}. Обновить можно в настройках на вкладке «Программа».", rel.version));
                            self.update = Some(rel);
                        }
                        Ok(None) if asked => self.say_ok(format!("Обновлений нет: стоит последняя версия {}.", crate::update::VERSION)),
                        Err(e) if asked => self.say_err(format!("Не получилось проверить обновления: {e}")),
                        _ => {}
                    }
                }
                Event::Updated(r) => match r {
                    Ok(()) => {
                        self.update_state = UpdateState::Prepared;
                        self.say_ok("Обновление готово. Нажми «Перезапустить» для установки. Закрытие окна отменит обновление.");
                    }
                    Err(e) => {
                        self.update_state = UpdateState::Failed;
                        self.say_err(format!("Обновление не поставилось: {e}. Скачай новую версию с GitHub."));
                    }
                },
                Event::Token(r) => {
                    self.token_checking = false;
                    self.token_state = match r {
                        Err(e) => (e, false),
                        Ok(None) => ("Twitch не принял этот токен. Проверь, что он скопирован целиком и не истёк.".into(), false),
                        Ok(Some(i)) if !i.scopes.iter().any(|s| s == "clips:edit") => {
                            ("У токена нет права clips:edit. Создай токен с этим правом и вставь его снова.".into(), false)
                        }
                        Ok(Some(i)) => {
                            let saved = self.store.lock().unwrap().connect_twitch(i);
                            self.token_input.clear();
                            match saved {
                                Ok(()) => (self.token_text(), true),
                                Err(err) if err.kind() == std::io::ErrorKind::Unsupported =>
                                    ("Windows не смогла защитить токен. Аккаунт не подключён. Проверь доступ к профилю Windows и попробуй снова.".into(), false),
                                Err(err) => (format!("Подключение не сохранено. {}", store::disk_hint(&err)), false),
                            }
                        }
                    }
                }
                ev @ (Event::Stock(..) | Event::Subs(..) | Event::SubsStep(..)) => {
                    if let Some(msg) = self.editor.event(ev) {
                        self.say(msg);
                    }
                }
                Event::Edited(result) => {
                    let notice = self.editor.finish_export(result);
                    self.show_notice(notice);
                    if self.editor.saved_now {
                        self.editor.saved_now = false;
                        if library_tab(self.editor.clip_home()) == VIDEO_TAB {
                            self.show_video_clips(EDITED);
                        } else {
                            self.lists[0].kind = EDITED;
                        }
                    }
                }
            }
        }
        // готовые кадры клипов из фоновых потоков
        while let Ok((id, img)) = self.thumb_rx.try_recv() {
            self.thumb_pending.remove(&id);
            if !matches!(self.thumbs.get(&id), Some(Thumb::Loading)) {
                let _ = std::fs::remove_file(store::cache_dir().join("thumbs").join(format!("{}.jpg", store::safe_name(&id))));
                continue;
            }
            let t = match img {
                Some(ci) => Thumb::Ready(self.editor.ctx().load_texture(format!("thumb_{id}"), ci, egui::TextureOptions::LINEAR)),
                None => Thumb::Failed(std::time::Instant::now()),
            };
            self.thumbs.insert(id, t);
        }
        // стример из приветственного окна добавлен: как только всё готово к работе, собираем у него клипы зрителей
        if let Some(l) = self.collect_after.clone() {
            if self.cfg(|c| c.streamers.iter().any(|s| s.login == l)) && crate::ff::ffmpeg().is_some() && !self.eng.is_busy() {
                self.collect_after = None;
                self.collect_ready(vec![l]);
            }
        }
        if self.remove_ask.as_ref().is_some_and(|(_, t)| now - t > REMOVE_ASK_SEC) {
            self.remove_ask = None;
        }
    }

    // ---------- окно ----------

    pub fn frame(&mut self, ui: &mut Ui) {
        self.model_tick(ui);
        self.cfg(|cfg| w::sync_icon_skin(ui.ctx(), cfg));
        ui.ctx().options_mut(|opts| opts.zoom_with_keyboard = self.tab != 1);
        let now = self.t_start.elapsed().as_secs_f64();
        self.events(now);
        if let Some(anchor)=ui.ctx().data_mut(|d| d.remove_temp::<SettingsAnchor>(egui::Id::unique("dependency_settings_link"))) {
            self.page=0;
            self.desk.settings=anchor.page();
            self.page_t0=now-TRANS;
            self.settings_anchor=Some(anchor);
            self.go_tab(SETTINGS_TAB,now);
        } else if ui.ctx().data_mut(|d|d.remove_temp::<bool>(egui::Id::unique("video_sources_link"))).unwrap_or(false) {
            self.go_tab(VIDEO_TAB,now);
        }
        if let Some(error) = store::take_save_error() { self.say_err(error); }
        let p = self.pal;
        let minimal=self.first_home()||matches!(self.tab,DESKTOP_TAB|VIDEO_TAB|SETTINGS_TAB|HISTORY_TAB);
        let viewport=ui.available_size();
        let streamer_overlay=!minimal && matches!(self.tab,0|2) && streamers_use_overlay(viewport.x);
        if !streamer_overlay {
            self.compact_streamers_open=false;
            self.compact_streamers_refocus=false;
        }
        let hide = minimal || streamer_overlay || TABS[self.tab] == "Редактор";
        let compactness=w::glide(ui,Id::unique("side_hide"),f32::from(hide),0.17);
        // Reserve the header before laying out the streamer drawer.
        self.main_navigation(ui,&p,now,streamer_overlay);
        self.sidebar(ui,&p,now,compactness);
        self.statusbar(ui, &p, minimal || self.tab==1);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 6 })).show(ui, |ui| {
            if p.glass {
                w::paint_glass_backdrop(ui.painter(), ui.max_rect().expand2(vec2(16.,12.)), &p);
            }
            ui.add_space(8.0);
            let rect = ui.available_rect_before_wrap();
            self.card_y = (rect.top(), rect.bottom());
            self.card_x = (rect.left(), rect.right());
            w::paint_main_surface(ui.painter(), rect, &p, 16);
            let k = ((now - self.tab_t0) / TRANS).clamp(0.0, 1.0) as f32;
            let e = w::ease_out(k);
            let inner = rect.shrink(w::GAP_L);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(("tab", self.tab)).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(rect.shrink(1.0));
            if w::motion(ui) {
                child.multiply_opacity(0.84+0.16*e);
            }
            let tab = TABS[self.tab];
            let mut draw = |child: &mut Ui| match tab {
                "Рабочий стол" => self.tab_desktop(child,&p,now),
                "Клипы" => self.tab_clips(child, &p, now, 0),
                "Редактор" => {
                    self.cinema.toolbar(child, &p, &mut self.editor, &self.eng);
                    if self.editor.queue.len() > 1 && !self.editor.e.path.is_empty() {
                        self.queue_strip(child, &p);
                    }
                    if self.editor.e.path.is_empty() {
                        child.add_space(44.);
                        child.vertical_centered(|ui| {
                            w::title(ui, &p, "Открой видео для монтажа", w::T_TITLE);
                            ui.add_space(w::GAP_S);
                            if w::button(ui, &p, "Выбрать видео…", Kind::Accent).clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter("Видео", crate::edit::VID_EXT).pick_file()
                                {
                                    self.say("Открываю видео в редакторе…");
                                    crate::full_recording::open(&self.eng,
                                        RecordingSource::FileOrUrl(path.to_string_lossy().into_owned()), self.eng.cfg());
                                }
                            }
                            if w::button(ui, &p, "К списку клипов", Kind::Soft).clicked() {
                                if let Some(clips) = TABS.iter().position(|tab| *tab == "Клипы") { self.go_tab(clips, now); }
                            }
                        });
                    } else {
                        self.editor.show(child, &p, self.cinema.modal);
                    }
                    if let Some(clip) = self.editor.extend_request.take() {
                        self.extend_dlg = crate::extend::Dialog::new(clip, self.eng.cfg());
                    }
                }
                "Записи" => self.tab_vods(child, &p),
                "Видео" => self.tab_video(child, &p, now),
                "История" => self.tab_history(child, &p, now),
                _ => self.tab_settings(child, &p, now),
            };
            // При Ctrl++ логическое окно может оказаться меньше даже минимальных
            // размеров таблицы. Сохраняем доступ к последним колонкам и действиям.
            if tab != "Редактор" {
                crate::frame_ui::scroll_hint(&mut child);
            }
            let min_body = if matches!(tab, "Клипы" | "Записи" | "Видео") { 590.0 } else { 620.0 };
            let narrow = inner.width() < min_body;
            let short = inner.height() < 386.0;
            if tab != "Редактор" && (narrow || short) {
                egui::ScrollArea::new([narrow, short]).id_salt(("narrow_page",tab))
                    .auto_shrink([false,false]).show(&mut child, |ui| {
                        ui.set_width(inner.width().max(min_body));
                        ui.set_height(inner.height().max(386.0));
                        draw(ui);
                    });
            } else {
                draw(&mut child);
            }
            ui.allocate_rect(rect, Sense::hover());
            if k < 1.0 {
                ui.ctx().request_repaint();
            }
        });
        if self.compact_streamers_open { self.compact_streamers(ui,&p,now); }
        self.modals(ui, &p);
        self.desktop_dialog(ui,&p);
        if self.tab == 1 { self.cinema.dialog(ui,&p,&mut self.editor,&self.eng); }
        self.cinema.finish_sample_frame();
        self.show_toast(ui.ctx(), &p, now);
        if self.theme.starts_with("ny") && !crate::logo::CALM.load(std::sync::atomic::Ordering::Relaxed) {
            w::snow(ui.ctx(), now);
        }
        // Сначала сохраняем черновик при уходе из редактора, потом выбираем нужный список.
        if self.editor.want_clips {
            self.editor.want_clips = false;
            let tab = if self.editor.from_desktop { DESKTOP_TAB } else { library_tab(self.editor.clip_home()) };
            self.go_tab(tab, now);
            let kind = if self.editor.current_draft() { DRAFT } else if self.editor.current_edited() { EDITED } else { ORIGINAL };
            if tab == VIDEO_TAB {
                self.show_video_clips(kind);
            } else if tab == 0 {
                self.lists[0].search.clear();
                self.lists[0].kind = kind;
            }
        }
        if self.editor.want_editor {
            self.editor.want_editor = false;
            self.go_tab(1, now);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if self.busy { 100 } else { 400 }));
    }

    /// One global navigation row; its rectangle, slot order and presentation
    /// are functions of viewport and font only, never of the chosen route.
    fn main_navigation(&mut self, root:&mut Ui,p:&Pal,now:f64,streams:bool) {
        egui::Panel::top("global_main_navigation").exact_size(54.).show_separator_line(false)
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin {left:16,right:16,top:11,bottom:9}))
            .show(root,|ui|{
                if p.glass {
                    let chrome=ui.max_rect().expand2(vec2(16.,12.));
                    w::paint_glass_backdrop(ui.painter(),chrome,p);

                }
                w::fixed_route_icons(ui,|ui|ui.horizontal(|ui|{
                    let width=ui.available_width();
                    let origin=ui.next_widget_position();
                    let (logo_box,_)=ui.allocate_exact_size(Vec2::splat(32.),Sense::hover());
                    let mut mascot=ui.new_child(egui::UiBuilder::new().id(Id::unique("main_mascot_fixed"))
                        .max_rect(logo_box).layout(egui::Layout::top_down(egui::Align::Min)));
                    // Leave room for his hands/props just as on the body overlay.
                    mascot.set_clip_rect(ui.ctx().content_rect());
                    crate::logo::active_logo(&mut mascot,p,32.,now,self.busy,self.last_clip_at);
                    ui.add_space(10.);
                    if w::tg_button(ui,p,32.).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(TG_CHANNEL));
                    }

                    // Reserve the optional streamer button in-place. The
                    // inactive slot is not a disabled/focusable control.
                    let stream_width=w::button_width(ui,"Стримеры").max(87.);
                    let (stream_slot,_)=ui.allocate_exact_size(vec2(stream_width,w::CTL_H),Sense::hover());
                    if streams {
                        let mut stream=ui.new_child(egui::UiBuilder::new().id(Id::unique("header_streamers_button"))
                            .max_rect(stream_slot).layout(egui::Layout::top_down(egui::Align::Min)));
                        let r=w::button_exact(&mut stream,p,"Стримеры",Kind::Soft,stream_width)
                            .on_hover_text("Открыть список стримеров, не сжимая рабочую область");
                        if std::mem::take(&mut self.compact_streamers_refocus) {r.request_focus();}
                        if r.clicked(){self.compact_streamers_open=true;}
                    }
                    let row:Vec<&str>=TAB_ORDER.iter().map(|&i|TABS[i]).collect();
                    let native=w::seg_width(ui,&row);
                    let begin=ui.next_widget_position().x;
                    let space=(origin.x+width-begin).max(0.);
                    let settings_width=w::button_width(ui,"Настройки");
                    let settings_compact=space<native+settings_width+12.;
                    let settings_width=if settings_compact {w::CTL_H+4.} else {settings_width};
                    let room=(space-settings_width-12.).max(0.);
                    let pad=(12.-(native-room).max(0.)/(2*row.len()) as f32).floor();
                    let mut next=TAB_ORDER.iter().position(|&i|i==self.tab).unwrap_or(TAB_ORDER.len());
                    if pad>=5. {
                        let row_width=native-(12.-pad)*(2*row.len()) as f32;
                        let start=(origin.x+width/2.-row_width/2.).min(begin+room-row_width);
                        ui.add_space((start-begin).max(0.));
                        if w::seg_stationary(ui,p,"tabs",&row,&mut next,pad) { self.go_tab(TAB_ORDER[next],now); }
                    } else {
                        let before=self.tab;
                        let combo=egui::ComboBox::from_id_salt("narrow_tabs").selected_text(TABS[before])
                            .width((room-7.).clamp(74.,230.))
                            .show_combo(ui,|ui|{
                                for &tab in TAB_ORDER {
                                    if w::menu_icon_label(ui,p,before==tab,TABS[tab]).clicked() { self.go_tab(tab,now); }
                                }
                            }).response;
                        combo.widget_info(||egui::WidgetInfo::labeled(egui::Role::ComboBox,true,format!("Раздел: {}",TABS[before])));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                        let on=self.tab==SETTINGS_TAB;
                        if w::button_compact(ui,p,"Настройки",if on {Kind::Accent} else {Kind::Soft},settings_compact).clicked() && !on {
                            self.go_tab(SETTINGS_TAB,now);
                        }
                    });
                }));
            });
    }

    /// Плашка с итогом действия: по центру под карточкой вкладки, сама гаснет через несколько секунд.
    fn show_toast(&mut self, ctx: &egui::Context, p: &Pal, now: f64) {
        let Some(t) = &self.toast else { return };
        let age = now - t.t0;
        // с кнопкой плашка висит дольше: до неё надо успеть дотянуться
        let life = if t.action.is_some() { TOAST_SEC * 2.0 } else if t.kind == 2 { TOAST_SEC * 1.4 } else { TOAST_SEC };
        if age > life {
            self.toast = None;
            return;
        }
        let k = w::ease_out((age / 0.18) as f32).min(((life - age) / 0.35).clamp(0.0, 1.0) as f32);
        let (l, r) = if self.card_x.1 > 0.0 { self.card_x } else { (300.0, ctx.content_rect().right()) };
        let bottom = if self.card_y.1 > 0.0 { self.card_y.1 } else { ctx.content_rect().bottom() - 40.0 };
        // плашка лежит на нижнем крае карточки, поверх строки состояния: кнопки и список она не закрывает
        // пока идёт работа, справа внизу стоят проценты и «Стоп»: плашка сдвигается левее и их не закрывает
        let r = if self.busy { (r - 370.0).max(l + 320.0) } else { r };
        let anchor = pos2((l + r) / 2.0, (bottom + 42.0).min(ctx.content_rect().bottom() - 6.0));
        let (act, close) = w::toast(ctx, p, anchor, (r - l - 40.0).clamp(240.0, 620.0), &t.text, t.kind, t.action.map(|a| a.0), k);
        if act {
            if let Some((_, tab)) = t.action {
                self.toast = None;
                if tab == VIDEO_TAB {
                    self.show_video_clips(ORIGINAL);
                } else if tab == 0 {
                    if self.lists[0].kind != ALL { self.lists[0].kind = ORIGINAL; }
                    self.lists[0].search.clear();
                }
                self.go_tab(tab, now);
            }
        } else if close {
            self.toast = None;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(if k < 1.0 { 16 } else { 200 }));
    }

    fn statusbar(&mut self, ui: &mut Ui, p: &Pal, quiet:bool) {
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 18, right: 18, top: 4, bottom: 10 })).show_separator_line(false).show(ui, |ui| {
            w::paint_glass_backdrop(ui.painter(), ui.max_rect().expand2(vec2(18.,10.)), p);
            ui.horizontal(|ui| {
                let busy = self.busy || (self.progress > 0.001 && self.progress < 0.999);
                let t = ui.ctx().animate_bool_with_time(Id::unique("busy"), busy, 0.25);
                let right = if t > 0.01 { 360.0 * t } else { 0.0 };
                let (ir, _) = ui.allocate_exact_size(vec2(16.0, 22.0), Sense::hover());
                // в редакторе строка молчит, пока нечего сказать: тогда и значка нет
                if self.toast.is_none() && !(self.status.is_empty() && quiet) {
                    w::icon(ui, ir.center(), '\u{e2ce}', 15.0, p.muted);
                }
                let wv = (ui.available_width() - right).max(100.0);
                ui.allocate_ui_with_layout(vec2(wv, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_size(vec2(wv, 22.0));
                    // пока ничего не случилось, строка говорит, что программа делает сейчас; в редакторе она молчит
                    let idle = if !self.status.is_empty() || quiet {
                        String::new()
                    } else {
                        let (all, on) = self.cfg(|c| (c.streamers.len(), c.streamers.iter().filter(|s| s.watch).count()));
                        match (all, on) {
                            (0, _) => "Чтобы следить за эфиром, добавь канал в панели «Стримеры».".to_string(),
                            (_, 0) => "Слежение отключено.".to_string(),
                            _ => format!("Слежу за каналами · {on}"),
                        }
                    };
                    ui.add(egui::Label::new(egui::RichText::new(if self.toast.is_some() { "" } else if self.status.is_empty() { idle.as_str() } else { self.status.as_str() }).font(w::f(w::T_HINT)).color(p.muted)).truncate());
                });
                if t > 0.01 {
                    ui.multiply_opacity(t);
                    ui.label(egui::RichText::new(format!("Этап · {:.0}%", self.progress * 100.0)).font(w::f(w::T_HINT)).color(p.muted));
                    let (r, _) = ui.allocate_exact_size(vec2(140.0, 22.0), Sense::hover());
                    let bar = Rect::from_center_size(r.center(), vec2(140.0, 6.0));
                    ui.painter().rect_filled(bar, CornerRadius::same(3), p.soft);
                    let shown = ui.ctx().animate_value_with_time(Id::unique("prog"), self.progress, 0.3);
                    ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * shown.clamp(0.0, 1.0), 6.0)), CornerRadius::same(3), p.accent);
                    // нажали «Стоп»: текущий шаг доделывается, кнопка показывает, что нажатие принято
                    if self.busy && self.eng.stopped() {
                        ui.add_enabled_ui(false, |ui| w::button(ui, p, "Останавливаю…", Kind::Soft));
                    } else if self.busy && w::button(ui, p, "Стоп", Kind::Danger).clicked() {
                        self.eng.cancel();
                    }
                }
            });
        });
    }

    // ---------- левая панель ----------

    fn sidebar(&mut self, ui: &mut Ui, p: &Pal, now: f64, k: f32) {
        let width = 300.0 * (1.0 - k);
        if width < 1.0 {
            return;
        }
        egui::Panel::left("side").exact_size(width).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(p.side)).show(ui, |ui| {
            w::paint_glass_backdrop(ui.painter(), ui.max_rect(), p);
            // содержимое не сжимается, а уезжает влево вместе с краем панели
            let full = ui.max_rect();
            // низ панели стоит на одной линии с низом карточки вкладки, верх кнопки канала — с её верхом
            let (card_top, card_bottom) = self.card_y;
            let bottom = if card_bottom > 0.0 { card_bottom } else { full.bottom() - 16.0 };
            let inner = Rect::from_min_max(pos2(full.right() - 300.0 + 16.0, full.top() + if p.festive { 18.0 } else { 12.0 }), pos2(full.right() - 16.0, bottom)); // в новогодней теме шапка ниже: над лого колпак, и ему нужно место
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            ui.set_clip_rect(full);
            let ui = &mut ui;
            // первый блок под шапкой встаёт вровень с верхом карточки вкладки
            let gap = card_top - ui.cursor().top();
            ui.add_space(if card_top > 0.0 { gap.max(8.0) } else { 8.0 });
            // обновление из GitHub: кнопка появляется, только когда вышла версия новее
            if self.update.is_some() {
                self.update_action(ui, p, 268.0);
                ui.add_space(6.0);
            }
            let count=self.cfg(|c|c.streamers.len());
            if count>1 {self.streamer_header(ui,p);}else{w::label(ui,p,"Стримеры",w::T_TEXT,true);}
            self.streamer_controls(ui,p,now,count);
        });
    }

    fn compact_streamers(&mut self, ui:&mut Ui, p:&Pal, now:f64) {
        let viewport=ui.ctx().content_rect().size();
        let response=egui::Modal::new(Id::unique("compact_streamers"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(16))
            .show(ui.ctx(),|ui| {
                let count=self.cfg(|c|c.streamers.len());
                ui.set_width((viewport.x-42.0).clamp(200.0,398.0));
                ui.set_height((viewport.y-54.0).clamp(210.0,if count==0 {236.0}else{386.0}));
                let close=ui.horizontal(|ui|{
                    w::title(ui,p,"Стримеры",w::T_TITLE);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|
                        w::button(ui,p,"Закрыть",Kind::Soft).clicked()).inner
                }).inner;
                if count>1 { self.streamer_header(ui,p); }
                self.streamer_controls(ui,p,now,count);
                close
            });
        if response.inner || response.should_close() {
            self.compact_streamers_open=false;
            self.compact_streamers_refocus=true;
            ui.ctx().request_repaint();
        }
    }

    fn streamer_controls(&mut self, ui:&mut Ui, p:&Pal, _now:f64, count:usize) {
            if std::mem::take(&mut self.desk.focus){ui.ctx().data_mut(|d|d.insert_temp(Id::unique("focus_first_login"),true));}
            self.pick_channels(ui, p, false);
            ui.add_space(w::GAP_XS);
            let bottom_h = if count>1 {45.0}else{4.0};
            let h = (ui.available_height() - bottom_h).max(1.0);
            crate::frame_ui::scroll_hint(ui);
            egui::ScrollArea::vertical().id_salt("streamers").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                self.streamer_cards(ui, p);
            });
            ui.add_space(4.0);
            if count>1 {ui.horizontal(|ui| {
                // место делится по длине подписей: длинная кнопка шире, поля у обеих одинаковые
                let (a, b) = ("Следить за всеми", "Не следить");
                let (wa, wb) = (w::button_width(ui, a), w::button_width(ui, b));
                let extra = (ui.available_width() - 8.0 - wa - wb) / 2.0;
                if w::button_exact(ui, p, a, Kind::Soft, wa + extra).on_hover_text("Включить слежение за эфиром у всех стримеров из списка").clicked() {
                    self.watch_all(true);
                }
                if w::button_exact(ui, p, b, Kind::Soft, wb + extra).on_hover_text("Выключить слежение у всех. Стримеры остаются в списке").clicked() {
                    self.watch_all(false);
                }
            });}
    }

    fn streamer_cards(&mut self, ui: &mut Ui, p: &Pal) {
        let streamers = self.cfg(|c| c.streamers.clone());
        if streamers.is_empty() {
            w::wrap(ui, p, "Введи ник или ссылку на канал и нажми «Добавить».", w::T_HINT, true);
            return;
        }
        let now = self.now();
        let mut collect = None;
        let mut yt_page = None;
        let mut ask = None;
        let status = self.eng.status.lock().unwrap().clone();
        let mut remove = None;
        let mut toggle = None;
        let shared_live = self.cfg(|c| c.shared_live);
        let mut streamers = streamers;
        let mut linked = std::collections::HashMap::<String, Vec<Streamer>>::new();
        let roots: HashSet<_> = streamers.iter().filter(|s| s.linked_to.is_none()).map(|s| s.login.clone()).collect();
        streamers.retain(|s| {
            if let Some(key) = s.linked_to.as_ref().filter(|k| roots.contains(*k)) {
                linked.entry(key.clone()).or_default().push(s.clone());
                return false;
            }
            true
        });
        let online = |s:&Streamer| status.get(&s.login).is_some_and(|x| x.live);
        let any_live = |s:&Streamer| online(s) || linked.get(&s.login).is_some_and(|rows| rows.iter().any(online));
        self.sort_cards(&mut streamers, &linked, &status);
        let folded=self.cfg(|c|c.folded_cards.clone());
        for s in &streamers {
            let fill = if p.side == p.card { p.field } else { p.card };
            let frame=egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, p.border)).corner_radius(12).inner_margin(egui::Margin { left: 12, right: 10, top: 10, bottom: 10 });
            w::glass_group(ui,p,frame,|ui| {
                ui.set_width(ui.available_width());
                let others = linked.get(&s.login);
                let closed=folded.contains(&s.login);
                if others.is_some() {
                    ui.spacing_mut().item_spacing.y = 5.0;
                }
                ui.horizontal(|ui| {
                    let live = any_live(s);
                    let name = if s.name.is_empty() { crate::kick::slug(&s.login) } else { &s.name };
                    let gap=ui.spacing().item_spacing.x;
                    let reserved = if self.remove_ask.as_ref().is_some_and(|(l,_)| l==&s.login) { 106. }
                        else { w::CTL_H + 4. + gap + (if closed {0.} else {28.+gap}) + if others.is_none(){40.+gap}else{0.} };
                    let width=(ui.available_width()-reserved).max(60.);
                    let (r,_)=ui.allocate_exact_size(vec2(width,w::CTL_H),Sense::hover());
                    let hit=ui.interact(r,ui.make_persistent_id(("fold_streamer",&s.login)),Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("{name} · {}",if closed{"Развернуть"}else{"Свернуть"}));
                    hit.context_menu(|ui|{
                        if ui.fc_button("На рабочий стол…").clicked(){self.pin_channel(&s.login);ui.close();}
                    });
                    if hit.clicked() {
                        self.remove_ask=None;
                        self.set_cfg(|c| {
                            if !c.folded_cards.remove(&s.login) {c.folded_cards.insert(s.login.clone());}
                        });
                    }
                    let arrow=r.left_center()+vec2(5.,0.);
                    let (a,b)=if closed{(vec2(-2.,-4.),vec2(-2.,4.))}else{(vec2(-4.,-2.),vec2(4.,-2.))};
                    let tip=if closed{vec2(2.,0.)}else{vec2(0.,2.)};
                    ui.painter().line_segment([arrow+a,arrow+tip],Stroke::new(1.6,if hit.hovered(){p.text}else{p.muted}));
                    ui.painter().line_segment([arrow+b,arrow+tip],Stroke::new(1.6,if hit.hovered(){p.text}else{p.muted}));
                    let dot=r.left_center()+vec2(21.,1.);
                    if live {
                        let t = (ui.input(|i| i.time) * 2.2).sin() as f32 * 0.5 + 0.5;
                        ui.painter().circle_filled(dot, 4.0 + 3.0 * t, p.live.gamma_multiply(0.25 * (1.0 - t)));
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                    }
                    w::dot(ui,dot,4.5,if live {p.live}else{p.idle});
                    let mut right=r.right();
                    if closed {
                        for row in std::iter::once(s).chain(others.into_iter().flatten()).rev() {
                            right-=20.;
                            w::paint_platform(ui,egui::Rect::from_min_size(egui::pos2(right,r.center().y-10.),vec2(20.,20.)),crate::kick::site(&row.login));
                            right-=4.;
                        }
                    }
                    let mut job=egui::text::LayoutJob::simple_singleline(name.to_string(),w::fb(w::T_HEAD),p.text);
                    job.wrap=egui::text::TextWrapping::truncate_at_width((right-r.left()-32.).max(1.));
                    let galley=ui.painter().layout_job(job);
                    ui.painter().galley(r.left_center()+vec2(32.,-galley.size().y/2.),galley,p.text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // ✕ живёт в шапке карточки рядом с переключателем: в нижнем ряду он наезжал на «Записи»
                        // крестик сразу не удаляет: первый клик превращает его в «Удалить?», второй убирает стримера
                        if self.remove_ask.as_ref().is_some_and(|(l, _)| *l == s.login) {
                            let tip = "Убрать канал из списка. Клипы сохранятся.";
                            if w::button(ui, p, "Удалить?", Kind::Danger).on_hover_text(tip).clicked() {
                                remove = Some(s.login.clone());
                            }
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                        } else {
                            if !closed && w::button_sized(ui, p, "✕", Kind::Ghost, 28.0).on_hover_text(if others.is_some() { "Выбрать площадки для удаления" } else { "Убрать канал из списка" }).clicked() {
                                if others.is_some() {
                                    self.remove_group = Some((s.login.clone(), Vec::new()));
                                } else {
                                    ask = Some(s.login.clone());
                                }
                            }
                            let own = !shared_live && s.live.is_some();
                            let tip = if own { "Площадки и личные настройки эфира" } else { "Площадки и общие настройки эфира" };
                            if w::button_compact(ui, p, "Настройки", if own { Kind::Accent } else { Kind::Soft }, true)
                                .on_hover_text(tip).clicked() {
                                self.edit_live(s.clone());
                            }
                            if others.is_none() {
                                let mut on = s.watch;
                                if w::toggle(ui, p, &mut on).on_hover_text(if s.watch { "Следить за эфиром: включено. Клипы с эфира этого стримера появляются сами" } else { "Следить за эфиром: выключено. Включи, чтобы клипы с эфира появлялись сами" }).changed() {
                                    toggle = Some((s.login.clone(), on));
                                }
                            }
                        }
                    });
                });
                if closed {return;}
                for s in std::iter::once(s).chain(others.into_iter().flatten()) {
                    let st = status.get(&s.login);
                    let sub = if !s.watch {
                        match st {
                            Some(x) if x.live => format!("в эфире · {} зрителей · не слежу", human(x.viewers)),
                            Some(_) => "не в эфире · не слежу".to_string(),
                            None => "не слежу".to_string(),
                        }
                    } else if let Some(x) = st.filter(|x| x.live) {
                        if let Some(chat)=x.chat.filter(|_| x.rec) {
                            format!("{chat} · {} зрителей",human(x.viewers))
                        } else {
                            format!("{} · {} зрителей", if x.rec { "в эфире" } else { "подключаюсь" }, human(x.viewers))
                        }
                    } else if st.is_some() {
                        "не в эфире, жду начала".into()
                    } else {
                        "проверяю…".into()
                    };
                    if others.is_some() {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        w::platform_icon(ui, &s.login);
                        let status = |ui: &mut Ui| {
                            let color = if others.is_some() && online(s) { p.live } else { p.muted };
                            let short = if !s.watch && online(s) { "в эфире · не слежу" } else { sub.as_str() };
                            ui.add(egui::Label::new(egui::RichText::new(short).font(w::f(w::T_HINT)).color(color)).truncate())
                                .on_hover_text(&sub);
                        };
                        if others.is_some() {
                            let nick = crate::kick::slug(&s.login);
                            let width = (ui.available_width() - 40.0 - ui.spacing().item_spacing.x).max(1.0);
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let label = egui::RichText::new(nick).font(w::fb(w::T_TEXT)).color(p.text);
                                ui.add(egui::Label::new(label).truncate())
                                    .on_hover_text(format!("{} · {nick}", crate::kick::site(&s.login)));
                                status(ui);
                            });
                            let mut on = s.watch;
                            if w::toggle(ui, p, &mut on).on_hover_text("Следить на этой площадке").changed() {
                                toggle = Some((s.login.clone(), on));
                            }
                        } else {
                            status(ui);
                        }
                    });
                    ui.horizontal(|ui| {
                        if crate::youtube_live::is(&s.login) {
                            let width=(ui.available_width()-ui.spacing().item_spacing.x)/2.0;
                            if w::button_exact(ui,p,"Открыть",Kind::Soft,width).on_hover_text("Открыть на YouTube").clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(crate::youtube_live::channel_url(&s.login)));
                            }
                            if w::button_exact(ui,p,"Мои клипы",Kind::Soft,width).clicked() { yt_page=Some(s.login.clone()); }
                            return;
                        }
                        // две кнопки делят ширину карточки поровну и не вылезают за край при узкой панели
                        // место делится по длине подписей: «Клипы зрителей» длиннее, ей и ширины больше
                        let (a, b) = ("Клипы зрителей", "Записи");
                        let (wa, wb) = (w::button_width(ui, a), w::button_width(ui, b));
                        let extra = (ui.available_width() - ui.spacing().item_spacing.x - wa - wb) / 2.0;
                        if w::button_exact(ui, p, a, Kind::Soft, wa + extra).on_hover_text("Скачать самые просматриваемые клипы зрителей и оставить лучшие").clicked() {
                            collect = Some(s.login.clone());
                        }
                        let tip = "Показать записи прошедших стримов и найти в них моменты";
                        if w::button_exact(ui, p, b, Kind::Soft, wb + extra).on_hover_text(tip).clicked() {
                            self.vod_login = s.login.clone();
                            self.go_tab(2, now);
                        }
                    });
                }
            });
            ui.add_space(6.0);
        }
        if let Some((l, on)) = toggle {
            self.set_cfg(|c| {
                if let Some(s) = c.streamers.iter_mut().find(|s| s.login == l) {
                    s.watch = on;
                }
            });
            self.eng.sync_watchers();
        }
        if let Some(l) = ask {
            self.remove_ask = Some((l, now));
        }
        if let Some(l) = remove {
            self.remove_ask = None;
            self.remove_channels(&l, &[l.clone()]);

        }
        if let Some(l) = collect {
            self.ask_ready(Some(l));
        }
        if let Some(login)=yt_page {
            self.lists[0].search=login;
            self.lists[0].kind=ALL;
            self.go_tab(0,now);
        }
    }

    fn add_streamer(&mut self, login: String) {
        if self.cfg(|c| c.streamers.iter().any(|s| live_options::same_login(&s.login, &login))) {
            self.say_hint(format!("{login} уже в списке."));
            return;
        }
        let site = crate::kick::site(&login);
        self.say(format!("Ищу {} на {site}…", crate::kick::slug(&login)));
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let r = match twitch::user_info(&login) {
                Ok(Some(u)) => Ok(u),
                Ok(None) => Err(format!("Канал {} на {site} не найден.", crate::kick::slug(&login))),
                Err(e) => Err(format!("{site} не ответил: {e}")),
            };
            let _ = tx.send(Event::Added(r, true));
        });
    }

    fn watch_all(&mut self, on: bool) {
        self.set_cfg(|c| c.streamers.iter_mut().for_each(|s| s.watch = on));
        self.eng.sync_watchers();
        if self.cfg(|c| c.streamers.is_empty()) {
            self.say_hint("В списке пока нет стримеров.");
            return;
        }
        self.say_ok(if on { "Слежу за эфиром у всех стримеров." } else { "Слежение выключено у всех. Стримеры остались в списке." });
    }

    // ---------- клипы ----------

    /// Один и тот же импорт на старте и над библиотекой.
    fn clip_link_field(&mut self, ui: &mut Ui, p: &Pal, library: bool) {
        let can_collect = library && self.cfg(|c| c.streamers.iter().any(|s| !crate::youtube_live::is(&s.login)));
        let (mut add, mut all) = (false, false);
        let ready = self.clip_slug.is_some();
        let r = w::input_row(ui, p, &mut self.clip_link, "Вставь ссылку на клип Twitch или Kick", |ui| {
            if can_collect {
                all = w::button(ui, p, "Собрать клипы зрителей", Kind::Soft)
                    .on_hover_text("Выбрать каналы и скачать лучшие клипы за период").clicked();
            }
            add = w::button_dim(ui, p, "Скачать клип", Kind::Accent, ready, false)
                .on_hover_text("Скачать видео и добавить в «Исходные»").clicked() && ready;
        });
        if r.changed() {
            self.clip_slug = crate::twitch::parse_clip_slug(self.clip_link.trim());
            ui.ctx().request_repaint();
        }
        let invalid = !self.clip_link.trim().is_empty() && self.clip_slug.is_none();
        if invalid {
            ui.label(egui::RichText::new("Нужна ссылка на сам клип Twitch или Kick. Ссылка на канал или запись не подойдёт.")
                .font(w::f(w::T_HINT)).color(p.danger));
        }
        if std::mem::take(&mut self.focus_clip_link) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if all { self.ask_ready(None); }
        if add || enter {
            let text = self.clip_link.trim();
            match self.clip_slug.clone() {
                _ if text.is_empty() => {
                    self.focus_clip_link = true;
                    self.say_hint("Вставь ссылку на клип Twitch или Kick.");
                }
                Some(slug) if !self.eng.is_busy() => {
                    self.job_started(0);
                    self.eng.add_twitch_clip(slug);
                    self.clip_link.clear();
                    self.clip_slug = None;
                    if !library { self.lists[0].kind = ORIGINAL; }
                    self.say("Скачиваю клип в «Исходные»…");
                }
                Some(_) => self.say_hint("Дождись завершения текущей задачи или останови её."),
                None => self.focus_clip_link = true,
            }
        }
    }

    fn in_library(&self, c: &Clip, mode: usize) -> bool {
        if mode == VIDEO_LIST { self.video.source.includes(c) } else { c.home() == "Клипы" }
    }

    fn tab_clips(&mut self, ui: &mut Ui, p: &Pal, now: f64, mode: usize) {
        if mode==0 && self.first_home(){self.simple_home(ui,p,now);return;}
        let live = mode == 1;
        let li = mode;
        let gallery=!live && ui.available_width()>=490. && ui.available_height()>=360.;
        if gallery {
            ui.horizontal(|ui|{
                w::title(ui,p,if mode==0 {"Мои клипы"} else {"Видеотека"},22.);
                let labels=["Карточки","Список"];
                let free=ui.available_width()-w::seg_width(ui,&labels);
                if free>=222. {self.score_order(ui,p,li);}
                if free>=132. {self.review_menu(ui,p,li);}
                ui.add_space((ui.available_width()-w::seg_width(ui,&labels)-14.).max(0.));
                let mut v=usize::from(self.lists[li].rows);
                if w::seg(ui,p,("display",li),&labels,&mut v){self.lists[li].rows=v==1;}
            });
            ui.add_space(4.);
        }
        if live {
            let status = self.eng.status.lock().unwrap().clone();
            let names: Vec<String> = self.cfg(|c| c.streamers.iter().filter(|s| s.watch && status.get(&s.login).is_some_and(|x| x.live)).map(|s| if s.name.is_empty() { s.login.clone() } else { s.name.clone() }).collect());
            ui.horizontal(|ui| {
                w::title(ui, p, if names.is_empty() { "Сейчас никто из списка не в эфире".to_string() } else { format!("Сейчас в эфире: {}", names.join(", ")) }, w::T_HEAD);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    w::label(ui, p, "Здесь только клипы, пойманные во время эфира.", w::T_HINT, true);
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if mode == VIDEO_LIST {
                    self.video.source.picker(ui);
                }
                // счётчики стоят прямо в подписях переключателя
                let mut counts = [0usize; 4];
                {
                    let s = self.store.lock().unwrap();
                    for c in s.clips.iter().chain(self.editor.recording_drafts()).filter(|c| self.in_library(c, mode)) {
                        counts[self.clip_kind(c)] += 1;
                        counts[ALL] += 1;
                    }
                }
                let names: [String; 4] = std::array::from_fn(|i| format!("{} ({})", KINDS[i], counts[i]));
                let mut k = self.lists[li].kind;
                let labels = names.each_ref().map(String::as_str);
                let pad = (12.0 - (w::seg_width(ui, &labels) - ui.available_width()).max(0.0) / 8.0).floor().max(4.0);
                if w::seg_padded(ui, p, "kind", &labels, &mut k, pad) {
                    self.lists[li].kind = k;
                }
                let clear = !self.lists[li].search.is_empty();
                let sw = (ui.available_width() - 26. - if clear { w::CTL_H + 8.0 } else { 0.0 }).clamp(120.0, 280.0);
                w::input(ui, p, &mut self.lists[li].search, if sw < 215.0 { "\u{e30c}  Поиск" } else if mode == 2 { "\u{e30c}  Название клипа" } else { "\u{e30c}  Стример или название" }, sw);
                if clear && w::button(ui, p, "✕", Kind::Soft).on_hover_text("Очистить поиск").clicked() {
                    self.lists[li].search.clear();
                }
            });
        }
        if mode == 0 {
            self.clip_link_field(ui, p, true);
        }
        let clips = self.visible(mode);
        // под списком: строка подсказки 18 и ряд кнопок 32 с отступами по 8
        // и полоса просмотра выбранного клипа: она плавно выезжает, когда в списке что-то выбрано
        let has_sel = clips.iter().any(|c| self.lists[li].sel.contains(&c.id));
        let pk = w::ease_out(ui.ctx().animate_bool_with_time(Id::unique(("preview", li)), has_sel, 0.2));
        let strip_h = if ui.available_height() >= PREVIEW_H + 3.0 * w::GAP_S + 18.0 + w::CTL_H + 120.0 {
            ((PREVIEW_H + w::GAP_S) * pk).round()
        } else { 0.0 };
        let list_h=ui.available_height()-if has_sel{w::GAP_S*2.+18.+w::CTL_H+strip_h}else{0.};
        if gallery && !self.lists[li].rows && !clips.is_empty() {
            self.clip_grid(ui,p,&clips,li,list_h);
        } else {
            self.table(ui, p, &clips, li, list_h);
        }
        if !has_sel{
            if ui.ui_contains_pointer() && !ui.ctx().egui_wants_keyboard_input() && ui.input(|i|i.modifiers.command && i.key_pressed(Key::A)){
                self.lists[li].sel=clips.iter().map(|c|c.id.clone()).collect();
            }
            return;
        }
        let sel: Vec<Clip> = clips.iter().filter(|c| self.lists[li].sel.contains(&c.id)).cloned().collect();
        if strip_h >= 1.0 {
            let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), (strip_h - w::GAP_S).max(0.0)), Sense::hover());
            if let Some(c) = sel.first() {
                self.preview_strip(ui, p, sr, c, sel.len(), pk);
            }
        }
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        let drafts = !live && self.lists[li].kind == DRAFT;
        let (hint, hcol) = if drafts {
            ("Двойной клик — продолжить монтаж. Сброс правок сохранит исходник.".to_string(), p.muted)
        } else if sel.len() > 1 { (format!("Выбрано {}. «Подборка» объединит клипы, «Редактор» откроет их по очереди.", sel.len()), p.text) } else { ("Двойной клик — монтаж. Ctrl или Shift — выбрать несколько клипов.".to_string(), p.muted) };
        let short_hint = fit_text(ui.painter(), &hint, w::f(w::T_HINT), hr.width()-4.0, false);
        if short_hint != hint {
            ui.interact(hr, ui.scope_id().with("clip_hint"), Sense::hover()).on_hover_text(hint);
        }
        ui.painter().text(hr.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, short_hint, w::f(w::T_HINT), hcol);
        // в узком окне кнопки второго плана сжимаются до иконок, подпись уходит в подсказку
        let extend = sel.len() == 1 && crate::extend::available(&sel[0]);
        let compact = ui.available_width() < if sel.len() > 1 || extend { 1250.0 } else { 1060.0 };
        // кнопкам ниже нужен выбранный клип: без него они тусклые, а нажатие подсказывает, что сделать
        let has = !sel.is_empty();
        w::static_editor_icons(ui,|ui|ui.horizontal(|ui| {
            let one = sel.first().cloned();
            if w::button_dim(ui, p, if drafts { "Продолжить" } else { "Редактор" }, Kind::Accent, has, false).on_hover_text("Открыть клип в редакторе").clicked() {
                match &one {
                    // выбрано несколько: открываются все, в редакторе между ними листают стрелками
                    Some(_) if sel.len() > 1 => match self.editor.open_many(&sel) {
                        Ok(_) => {
                            self.say(format!("Открыто клипов: {}. Листай их стрелками ‹ › над роликом.", sel.len()));
                            self.go_tab(1, now);
                        }
                        Err(e) => self.say_err(e),
                    },
                    Some(_) => self.open_editor(one.clone(), now),
                    None => self.say_hint("Сначала выбери клип в списке, потом жми «Редактор»."),
                }
            }
            if extend && w::button(ui, p, if ui.available_width() < 660.0 { "Границы" } else { "Изменить границы" }, Kind::Soft)
                .on_hover_text("Добавить секунды в начало и конец клипа из исходной записи. Сохранится отдельная копия.").clicked() {
                if self.eng.is_busy() {
                    self.say_hint("Дождись завершения текущей задачи или останови её.");
                } else {
                    self.extend_dlg = crate::extend::Dialog::new(sel[0].clone(), self.eng.cfg());
                }
            }
            if sel.len()>1 && w::button(ui,p,"Подборка",Kind::Soft).on_hover_text("Выбрать порядок и собрать выделенные клипы в одно видео").clicked() {
                match crate::compilation::Dialog::new(sel.clone(),&self.eng.cfg()) {
                    Ok(d)=>self.compilation_dlg=Some(d),
                    Err(msg)=>self.say_err(msg),
                }
            }
            if w::button_dim(ui, p, "Смотреть", Kind::Soft, has, compact).on_hover_text("Посмотреть клип в плеере").clicked() {
                if let Some(f) = one.as_ref().and_then(|c| c.file().cloned()) {
                    open_path(&f);
                } else if one.is_some() {
                    self.say_err("Файл клипа не найден: его удалили или переместили.");
                } else {
                    self.say_hint("Сначала выбери клип в списке, потом жми «Смотреть».");
                }
            }
            if has && w::button_compact(ui,p,"На стол",Kind::Soft,ui.available_width()<500.).on_hover_text("Добавить выбранные клипы на рабочий стол или в папку").clicked(){self.pin_videos(&sel);}
            if w::button_dim(ui, p, "В проводнике", Kind::Soft, has, compact).on_hover_text("Показать файл клипа в проводнике").clicked() {
                match one.as_ref().and_then(|c| c.file().cloned()) {
                    Some(f) => reveal(&f),
                    None if one.is_some() => self.say_err("Файл клипа не найден: его удалили или переместили."),
                    None => self.say_hint("Сначала выбери клип в списке: кнопка покажет его файл в папке."),
                }
            }
            let source = match one.as_ref() {
                Some(c) if c.home() == "YouTube" || crate::youtube_live::is(&c.login) || yt_preview::video_id(&c.url).is_some() => "На YouTube",
                _ if mode == VIDEO_LIST => "Источник",
                Some(c) if c.slug.starts_with(crate::kick::CLIP_PREFIX) || crate::kick::is(&c.login) => "На Kick",
                _ => "На Twitch",
            };
            if !(mode == VIDEO_LIST && one.as_ref().is_some_and(|c|c.url.is_empty())) &&
               w::button_dim(ui, p, source, Kind::Soft, has, compact).on_hover_text("Открыть исходное видео").clicked() {
                match one.as_ref().filter(|c| !c.url.is_empty()) {
                    Some(c) => ui.ctx().open_url(egui::OpenUrl::new_tab(&c.url)),
                    None if one.is_some() => self.say_hint("У клипа нет ссылки на источник."),
                    None => self.say_hint("Выбери клип, чтобы открыть источник."),
                }
            }
            let clip_id=one.as_ref().map(|c|c.id.as_str()).unwrap_or_default();
            let (copy,queued)=ui.push_id(("catalog_copy_clip",clip_id),|ui|
                w::clipboard_button(ui,p,"Скопировать описание",has,compact,||one.as_ref().map(|c|c.desc.clone()))).inner;
            let copy=copy.on_hover_text("Скопировать название и хештеги клипа, чтобы вставить при публикации");
            if queued {self.say_ok("Описание скопировано: название и хештеги.");}
            else if copy.clicked() && one.is_some() {self.say_hint("У этого клипа нет описания.");}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button_dim(ui, p, if drafts { "Сбросить правки" } else { "Удалить" }, Kind::Danger, has, false).clicked() {
                    self.ask_delete(&sel, drafts);
                }
                if w::button_dim(ui, p, "Выбрать все", Kind::Soft, !clips.is_empty(), compact).on_hover_text("Выбрать все клипы в списке (Ctrl+A)").clicked() {
                    self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
                }
            });
        }));
        if ui.ui_contains_pointer() && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
                self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
            }
            if ui.input(|i| i.key_pressed(Key::Delete)) {
                self.ask_delete(&sel, drafts);
            }
        }
    }

    /// Полоса просмотра выбранного клипа: кадр, название, кто, длина, оценка и за что она.
    /// Кадр берётся из файла один раз и хранится на диске; клик по нему открывает клип в плеере.
    /// Лента открытых в редакторе клипов: кадр, название и состояние. Клик переключает клип, правки каждого держатся.
    fn queue_strip(&mut self, ui: &mut Ui, p: &Pal) {
        const H: f32 = 44.0;
        const TW: f32 = 64.0;
        let items = self.editor.queue_view();
        let mut go = None;
        egui::ScrollArea::horizontal().id_salt("queue_strip").max_height(H + 2.0).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (i, (c, st, open)) in items.iter().enumerate() {
                    let name: String = {
                        let t: String = c.title.chars().take(22).collect();
                        if c.title.chars().count() > 22 { format!("{}…", t.trim_end()) } else { t }
                    };
                    let font = if *open { w::fb(w::T_TEXT) } else { w::f(w::T_TEXT) };
                    let galley = ui.painter().layout_no_wrap(name, font, if *open { p.text } else { p.text.gamma_multiply(0.8) });
                    let mark = if *st > 0 { 18.0 } else { 6.0 };
                    let wdt = 6.0 + TW + 10.0 + galley.size().x + mark + 8.0;
                    let (r, resp) = ui.allocate_exact_size(vec2(wdt, H), Sense::click());
                    if ui.is_rect_visible(r) { self.want_thumb(c); }
                    let hov = resp.hovered() && !open;
                    let pnt = ui.painter();
                    pnt.rect_filled(r, CornerRadius::same(10), if hov { p.soft_hover } else { p.card });
                    pnt.rect_stroke(r, CornerRadius::same(10), if *open { Stroke::new(2.0, p.accent) } else { Stroke::new(1.0, p.border) }, StrokeKind::Inside);
                    let tr = Rect::from_min_size(r.min + vec2(6.0, (H - 36.0) / 2.0), vec2(TW, 36.0));
                    match self.thumbs.get(&c.id) {
                        Some(Thumb::Ready(t)) => {
                            // кадр заполняет окошко 16:9, лишнее срезается поровну
                            let a = t.size_vec2().x / t.size_vec2().y.max(1.0);
                            let k = (16.0 / 9.0) / a;
                            let uv = if k < 1.0 { Rect::from_min_max(pos2((1.0 - k) / 2.0, 0.0), pos2((1.0 + k) / 2.0, 1.0)) } else { Rect::from_min_max(pos2(0.0, (1.0 - 1.0 / k) / 2.0), pos2(1.0, (1.0 + 1.0 / k) / 2.0)) };
                            egui::Image::new((t.id(), tr.size())).uv(uv).corner_radius(6).paint_at(ui, tr);
                        }
                        _ => {
                            pnt.rect_filled(tr, CornerRadius::same(6), p.soft);
                        }
                    }
                    let ty = r.center().y - galley.size().y / 2.0;
                    let tx = tr.right() + 10.0;
                    let gw = galley.size().x;
                    pnt.galley(pos2(tx, ty), galley, p.text);
                    let mx = tx + gw + 10.0;
                    match st {
                        1 => {
                            pnt.circle_filled(pos2(mx + 3.0, r.center().y), 4.0, Color32::from_rgb(0xff, 0xcb, 0x47));
                        }
                        2 => {
                            let (a, b, c2) = (pos2(mx - 1.0, r.center().y), pos2(mx + 2.5, r.center().y + 3.5), pos2(mx + 8.0, r.center().y - 4.0));
                            pnt.line_segment([a, b], Stroke::new(2.0, Color32::from_rgb(0x3d, 0xdc, 0x84)));
                            pnt.line_segment([b, c2], Stroke::new(2.0, Color32::from_rgb(0x3d, 0xdc, 0x84)));
                        }
                        _ => {}
                    }
                    let tip = match st {
                        1 => format!("{}\nЕсть несохранённые правки", c.title),
                        2 => format!("{}\nСохранён", c.title),
                        _ => c.title.clone(),
                    };
                    let resp = resp.on_hover_text(tip);
                    if !open {
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            go = Some(i);
                        }
                    }
                }
                let n = items.len();
                let word = if n % 10 == 1 && n % 100 != 11 { "клип" } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) { "клипа" } else { "клипов" };
                ui.label(egui::RichText::new(format!("{n} {word} · Alt+← →")).font(w::f(w::T_HINT)).color(p.muted));
            });
        });
        ui.add_space(w::GAP_S);
        if let Some(i) = go {
            self.editor.queue_go(i);
        }
    }

    fn preview_strip(&mut self, ui: &mut Ui, p: &Pal, r: Rect, c: &Clip, n_sel: usize, k: f32) {
        self.want_thumb(c);
        let pnt = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        // всё содержимое обрезается по полосе: пока она выезжает, кадр и значки не торчат за её край
        let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(r));
        cu.set_clip_rect(r.intersect(ui.clip_rect()));
        let fade = |col: Color32| col.gamma_multiply(k);
        pnt.rect_filled(r, CornerRadius::same(12), fade(p.field));
        // кадр: по высоте полосы, ширина по пропорциям видео (вертикальный клип узкий, горизонтальный широкий)
        let th = PREVIEW_H - 16.0;
        let (tex, aspect) = match self.thumbs.get(&c.id) {
            Some(Thumb::Ready(t)) => (Some(t.id()), (t.size_vec2().x / t.size_vec2().y.max(1.0)).clamp(0.4, 1.9)),
            _ => (None, 16.0 / 9.0),
        };
        let tr = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2((th * aspect).round(), th));
        let resp = ui.interact(tr, Id::unique(("thumb", &c.id)), Sense::click());
        match tex {
            Some(id) => {
                egui::Image::new((id, tr.size())).corner_radius(CornerRadius::same(8)).tint(Color32::WHITE.gamma_multiply(k)).paint_at(&cu, tr);
            }
            None => {
                pnt.rect_filled(tr, CornerRadius::same(8), fade(p.soft));
                let failed = matches!(self.thumbs.get(&c.id), Some(Thumb::Failed(_)));
                w::icon(&cu, tr.center(), if failed { '\u{eae0}' } else { '\u{e3d0}' }, 18.0, fade(p.idle));
            }
        }
        // кружок со значком «смотреть» поверх кадра
        let hv = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
        if tex.is_some() {
            pnt.circle_filled(tr.center(), 13.0, Color32::from_black_alpha((120.0 + 80.0 * hv) as u8).gamma_multiply(k));
            w::icon(&cu, tr.center() + vec2(1.0, 0.0), '\u{e3d0}', 14.0, Color32::WHITE.gamma_multiply(k));
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.on_hover_text("Смотреть клип в плеере").clicked() {
            match c.file().cloned() {
                Some(f) => open_path(&f),
                None => self.say_err("Файл клипа не найден: его удалили или переместили."),
            }
        }
        // подписи справа от кадра: три строки
        let x = tr.right() + 14.0;
        let tw = (r.right() - 12.0 - x).max(60.0);
        let text_clip = pnt.with_clip_rect(Rect::from_min_max(pos2(x, r.top()), pos2(r.right() - 12.0, r.bottom())).intersect(ui.clip_rect()));
        let cy = r.center().y;
        let title = if c.title.trim().is_empty() { "Без названия".to_string() } else { c.title.clone() };
        let suffix = if n_sel > 1 { format!("  ·  и ещё {} выбрано", n_sel - 1) } else { String::new() };
        let suffix_width = text_clip.layout_no_wrap(suffix.clone(), w::fb(w::T_HEAD), p.text).size().x;
        let short_title = fit_text(&text_clip, &title, w::fb(w::T_HEAD), tw - suffix_width, false);
        text_clip.text(pos2(x, cy - 24.0), Align2::LEFT_CENTER, format!("{short_title}{suffix}"), w::fb(w::T_HEAD), fade(p.text));
        let when = match (c.created.get(8..10), c.created.get(5..7), c.created.get(11..16)) { (Some(d), Some(m), Some(t)) => format!("{d}.{m} {t}"), _ => c.created.clone() };
        let mark = c.moment_label().unwrap_or_default();
        let meta = [crate::kick::show(&c.login), c.source.clone(), fmt_len(c.duration), mark.clone(), when]
            .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
        let mut short_meta = fit_text(&text_clip, &meta, w::f(w::T_TEXT), tw, false);
        if short_meta != meta && !mark.is_empty() {
            short_meta = fit_text(&text_clip, &format!("{mark}  ·  {}  ·  {}", fmt_len(c.duration), crate::kick::show(&c.login)), w::f(w::T_TEXT), tw, false);
        }
        if short_title != title || short_meta != meta {
            let info = Rect::from_min_max(pos2(x, r.top()), pos2(r.right(), cy + 10.0)).intersect(r);
            ui.interact(info, ui.scope_id().with("preview_text"), Sense::hover()).on_hover_text(format!("{title}{suffix}\n{meta}"));
        }
        text_clip.text(pos2(x, cy), Align2::LEFT_CENTER, short_meta, w::f(w::T_TEXT), fade(p.muted));
        if c.is_slice() || c.is_full_recording() {
            return;
        }
        let grade = c.rating_grade().to_string();
        let gc = fade(w::grade_color(p, &grade));
        text_clip.text(pos2(x + 8.0, cy + 24.0), Align2::CENTER_CENTER, w::grade_icon(&grade), w::f(16.0), gc);
        let g = text_clip.layout_no_wrap(format!("{} {grade}", c.rating()), w::fb(w::T_TEXT), gc);
        let gw = g.size().x;
        text_clip.galley(pos2(x + 22.0, cy + 24.0 - g.size().y / 2.0), g, gc);
        if let Some(review)=&c.neural_review {
            let tx=x+22.0+gw+12.0;
            let info=Rect::from_min_max(pos2(x,cy+10.),r.right_bottom());
            ui.interact(info,ui.scope_id().with("preview_score"),Sense::hover()).on_hover_text(c.rating_hint());
            let text=fit_text(&text_clip,&format!("ИИ · {}",review.evidence()),w::f(w::T_HINT),(r.right()-tx-14.).max(0.),false);
            text_clip.text(pos2(tx,cy+24.),Align2::LEFT_CENTER,text,w::f(w::T_HINT),fade(p.muted));
        } else if !c.why.trim().is_empty() {
            // у слабого и среднего клипа сначала говорим, чего ему не хватило, потом разбор баллов
            let weak = crate::score::weak_points(&c.why);
            // «не хватило» тёплым цветом, разбор приглушённым; что не влезло до правого края, сворачивается в многоточие
            let (lead, rest) = if let Some(details) = (c.score > 0).then(|| crate::score::sound_only_details(&c.why)).flatten() {
                let score_info = Rect::from_min_max(pos2(x, cy + 10.0), r.right_bottom());
                ui.interact(score_info, ui.scope_id().with("preview_score"), Sense::hover())
                    .on_hover_text(format!("{}\n{details}", crate::score::AUDIO_ONLY_EXPLANATION));
                (String::new(), format!("{} {}", crate::score::AUDIO_ONLY_EXPLANATION, details))
            } else if c.score < 55 && !weak.is_empty() {
                (format!("не хватило: {}", weak.join(", ")), format!("  ·  разбор: {}", c.why.trim()))
            } else {
                (String::new(), format!("за что: {}", c.why.trim()))
            };
            let mut tx = x + 22.0 + gw + 12.0;
            let right = r.right() - 14.0;
            let font = w::f(w::T_HINT);
            if !lead.is_empty() {
                let warm = fade(w::grade_color(p, "Средний"));
                let lead = fit_text(&text_clip, &lead, font.clone(), (right - tx).max(0.0), false);
                let g = text_clip.layout_no_wrap(lead, font.clone(), warm);
                let gw2 = g.size().x;
                text_clip.galley(pos2(tx, cy + 24.0 - g.size().y / 2.0), g, warm);
                tx += gw2;
            }
            if right - tx > 40.0 {
                let rest = fit_text(&text_clip, &rest, font.clone(), right - tx, false);
                let why = text_clip.layout_no_wrap(rest, font, fade(p.muted));
                text_clip.galley(pos2(tx, cy + 24.0 - why.size().y / 2.0), why, fade(p.muted));
            }
        }
        let _ = tw;
    }

    fn clip_kind(&self, c: &Clip) -> usize {
        if self.editor.has_draft(&c.id) { DRAFT } else if c.edited() { EDITED } else { ORIGINAL }
    }

    pub fn visible(&self, mode: usize) -> Vec<Clip> {
        let live = mode == 1;
        let s = self.store.lock().unwrap();
        let q = self.lists[mode].search.trim().trim_start_matches('@').to_lowercase();
        let mut v: Vec<Clip> = s
            .clips
            .iter()
            .chain(self.editor.recording_drafts())
            .filter(|c| {
                if live {
                    return c.source == "Эфир";
                }
                let ok_kind = self.lists[mode].kind == ALL || self.lists[mode].kind == self.clip_kind(c);
                let q_ok = q.is_empty() || c.login.to_lowercase().contains(&q) || c.title.to_lowercase().contains(&q);
                ok_kind && self.in_library(c, mode) && q_ok
            })
            .cloned()
            .collect();
        if let Some((col, desc)) = self.lists[mode].sort {
            v.sort_by(|a, b| {
                let o = match col {
                    Col::Score => a.rating().cmp(&b.rating()),
                    Col::Login => a.login.to_lowercase().cmp(&b.login.to_lowercase()),
                    Col::Source if mode == VIDEO_LIST => video::Filter::display(a).cmp(video::Filter::display(b)).then(b.rating().cmp(&a.rating())),
                    Col::Source => a.source.cmp(&b.source).then(b.rating().cmp(&a.rating())),
                    Col::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    Col::Dur => a.duration.total_cmp(&b.duration),
                    Col::Created => a.created.cmp(&b.created),
                };
                if desc { o.reverse() } else { o }
            });
        }
        v
    }

    fn table(&mut self, ui: &mut Ui, p: &Pal, clips: &[Clip], li: usize, h: f32) {
        let live = li == 1;
        let full = ui.available_width();
        let cols: Vec<(Col, &str, f32)> = {
            let mut c = vec![(Col::Score, "Оценка", if full<900.0 {95.0} else {132.0}), (Col::Login, if li == VIDEO_LIST { "Автор" } else { "Стример" }, if full<660.0 {105.0} else {136.0})];
            if !live {
                c.push((Col::Source, "Источник", if full<900.0 {90.0} else {120.0}));
            }
            c.push((Col::Title, "Название", 0.0));
            c.push((Col::Dur, "Длина", 64.0));
            c.push((Col::Created, "Когда", 100.0));
            c
        };
        let fixed: f32 = cols.iter().map(|c| c.2).sum();
        let tw = (full - fixed - 24.0).max(140.0);
        let width = |c: &(Col, &str, f32)| if c.2 == 0.0 { tw } else { c.2 };
        let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(120.0)), Sense::hover());
        if !p.glass || p.glass_opaque { ui.painter().rect_filled(outer, CornerRadius::same(12), p.field); }
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(outer.shrink(6.0)).layout(egui::Layout::top_down(egui::Align::Min)));
        if !clips.is_empty(){
        // заголовки
        let (hr, _) = inner.allocate_exact_size(vec2(outer.width() - 12.0, 32.0), Sense::hover());
        if p.glass && !p.glass_opaque {w::paint_control_surface(inner.painter(),hr,p,10);}else{inner.painter().rect_filled(hr, CornerRadius::same(8), p.soft);}
        let mut x = hr.left() + 10.0;
        for c in &cols {
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(width(c), hr.height()));
            let resp = inner.interact(r, Id::unique(("head", li, c.1)), Sense::click());
            let arrow = match self.lists[li].sort {
                Some((k, d)) if k == c.0 => if d { "  \u{e136}" } else { "  \u{e13c}" },
                _ => "",
            };
            let tr = inner.painter().text(pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, format!("{}{arrow}", c.1), w::fb(w::T_HINT), if resp.hovered() { p.text } else { p.muted });
            // у оценки рядом знак вопроса: наведи на заголовок, и подсказка покажет шкалу и за что даются баллы
            let resp = if c.0 == Col::Score {
                w::help_at(&inner, p, pos2(tr.right() + 13.0, r.center().y), resp.id, resp.hovered());
                resp.on_hover_text(format!("Оценка клипа от 0 до 100.\n{SCALE_TEXT}\n\nНажми на заголовок для сортировки."))
            } else {
                resp
            };
            if resp.clicked() {
                let num = matches!(c.0, Col::Score | Col::Dur | Col::Created);
                self.lists[li].sort = match self.lists[li].sort {
                    Some((k, d)) if k == c.0 && d == num => Some((k, !d)),
                    Some((k, _)) if k == c.0 => None,
                    _ => Some((c.0, num)),
                };
            }
            if resp.hovered() {
                inner.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            x += width(c);
        }
        }
        if clips.is_empty() && li == 0 && self.lists[li].search.trim().is_empty() && matches!(self.lists[li].kind, ORIGINAL | ALL) {
            // Сбор клипов зрителей уже доступен над списком.
            let area = inner.available_rect_before_wrap();
            let bw = 250.0;
            let top = area.top() + ((area.height() - 250.0) * 0.4).max(8.0);
            let mut col = inner.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(area.center().x - 230.0, top), pos2(area.center().x + 230.0, area.bottom()))).layout(egui::Layout::top_down(egui::Align::Center)));
            if area.height() >= 250.0 {
                let (ir, _) = col.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                w::icon(&col, ir.center(), '\u{eae0}', 36.0, p.idle);
            }
            if area.height() >= 146.0 {
                w::title(&mut col, p, if self.lists[li].kind==ORIGINAL { "Исходных клипов пока нет" } else { "Клипов пока нет" }, w::T_HEAD);
            }
            if area.height() >= 202.0 {
                col.add(egui::Label::new(egui::RichText::new("Здесь появятся моменты с эфиров твоих стримеров.").font(w::f(w::T_TEXT)).color(p.muted)).wrap().halign(egui::Align::Center));
                col.add_space(w::GAP_XS);
            }
            if w::button_sized(&mut col, p, "Разобрать запись стрима", Kind::Soft, bw).on_hover_text("Открыть вкладку «Записи»: выбрать прошедший стрим и найти в нём моменты").clicked() {
                let now = self.now();
                self.go_tab(2, now);
            }
            if w::button_sized(&mut col, p, "Вставить ссылку на клип", Kind::Soft, bw).on_hover_text("Поставить курсор в поле над списком: вставь туда ссылку на клип Twitch").clicked() {
                self.focus_clip_link = true;
            }
            return;
        }
        if clips.is_empty() {
            let (title, hint) = if live {
                ("Клипов из эфира пока нет", "")
            } else if !self.lists[li].search.trim().is_empty() {
                ("Нет совпадений", "Измени запрос или очисти поиск над списком.")
            } else if self.lists[li].kind == DRAFT {
                ("Нет клипов в работе", "Начни монтаж в редакторе. Черновик появится здесь автоматически.")
            } else if self.lists[li].kind == EDITED {
                ("Готовых клипов пока нет", "Закончи монтаж и нажми «Сохранить клип» в редакторе.")
            } else {
                ("Клипов пока нет", match li {
                    VIDEO_LIST => "Выбери другой источник или открой новое видео.",
                    _ => "Новые моменты с эфиров появятся здесь.",
                })
            };
            w::empty(&mut inner, p, '\u{eae0}', title, hint);
            return;
        }
        let row_h = 42.0;
        let mods = inner.input(|i| i.modifiers);
        let mut clicked: Option<(usize, bool)> = None;
        egui::ScrollArea::vertical().id_salt(("clips", li)).auto_shrink([false, false]).show_rows(&mut inner, row_h, clips.len(), |ui, range| {
            for i in range {
                let c = &clips[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let selected = self.lists[li].sel.contains(&c.id);
                let hov = ui.ctx().animate_bool_with_time(resp.id.with("hv"), resp.hovered(), 0.12);
                let sel_t = ui.ctx().animate_bool_with_time(resp.id.with("sl"), selected, 0.15);
                let base = if i % 2 == 1 { p.stripe } else { p.field };
                let mut bg = w::lerp(base, p.soft_hover, hov * 0.8);
                bg = w::lerp(bg, p.sel, sel_t);
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), bg);
                if sel_t > 0.01 {
                    let bar = Rect::from_min_size(pos2(r.left() + 1.0, r.top() + 9.0), vec2(3.0, (r.height() - 18.0) * sel_t));
                    ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
                }
                let grade = c.rating_grade().to_string();
                let gc = w::grade_color(p, &grade);
                let mut x = r.left() + 10.0;
                for col in &cols {
                    let cw = width(col);
                    let mut cell = Rect::from_min_size(pos2(x, r.top()), vec2(cw - 8.0, r.height()));
                    if col.0 == Col::Title {
                        self.want_thumb(c);
                        let media = clip_table_thumb_rect(cell);
                        let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
                        painter.rect_filled(media, CornerRadius::same(5), Color32::BLACK);
                        if let Some(Thumb::Ready(t)) = self.thumbs.get(&c.id) {
                            let sz = t.size_vec2();
                            let fitted = Rect::from_center_size(media.center(), sz * (media.width() / sz.x.max(1.0)).min(media.height() / sz.y.max(1.0)));
                            egui::Image::new((t.id(), fitted.size())).corner_radius(5).paint_at(ui, fitted);
                        } else {
                            let failed = matches!(self.thumbs.get(&c.id), Some(Thumb::Failed(_)));
                            w::icon(ui, media.center(), if failed { '\u{eae0}' } else { '\u{e3d0}' }, 14.0, p.muted);
                            if failed { ui.ctx().request_repaint_after(std::time::Duration::from_secs(15)); }
                        }
                        cell.min.x = media.right() + 5.0;
                    }
                    if col.0 == Col::Score {
                        // иконка, число и слово стоят в своих местах: числа в столбце не прыгают
                        let pnt = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
                        let cy = cell.center().y;
                        if c.is_slice() || c.is_full_recording() {
                            pnt.text(pos2(cell.left() + 13.0, cy), Align2::CENTER_CENTER, "—", w::f(w::T_HINT), p.muted);
                        } else {
                            let label=if self.eng.reviews.pending(&c.id) {"В очереди ИИ"}
                            else if c.neural_review.is_some() {"Оценка ИИ"}
                            else if c.score>0 && crate::score::sound_only_details(&c.why).is_some() {"Только звук"}else{""};
                            let score_y = if !label.is_empty() { cy - 7.0 } else { cy };
                            pnt.text(pos2(cell.left() + 13.0, score_y), Align2::CENTER_CENTER, w::grade_icon(&grade), w::f(17.0), gc);
                            pnt.text(pos2(cell.left() + 30.0, score_y), Align2::LEFT_CENTER, c.rating().to_string(), w::fb(w::T_TEXT), gc);
                            if cw >= 130.0 { pnt.text(pos2(cell.left() + 60.0, score_y), Align2::LEFT_CENTER, &grade, w::f(w::T_HINT), gc); }
                            if !label.is_empty() {
                                pnt.text(pos2(cell.left() + 6.0, cy + 10.0), Align2::LEFT_CENTER, label, w::f(w::T_HINT), p.muted);
                            }
                            if ui.rect_contains_pointer(cell) {
                                resp.clone().on_hover_text(c.rating_hint());
                            }
                        }
                        x += cw;
                        continue;
                    }
                    let (text, color, font) = match col.0 {
                        Col::Score => (String::new(), gc, w::fb(w::T_TEXT)),
                        Col::Login => (if c.login.is_empty() {"—".into()} else {fit_text(ui.painter(),&crate::kick::show(&c.login),w::f(w::T_TEXT),cell.width()-6.,false)}, p.text, w::f(w::T_TEXT)),
                        Col::Source => {
                            let name=match c.source.as_str() {
                                _ if li == VIDEO_LIST => video::Filter::display(c),
                                "Полная запись" if c.url.is_empty()=>"Файл",
                                "Полная запись" | "Запись стрима"=>"Запись",
                                "Клип зрителей" if cw<110.0=>"Зрители",
                                _=>c.source.as_str(),
                            };
                            (fit_text(ui.painter(),name,w::f(w::T_TEXT),cell.width()-6.,false),p.muted,w::f(w::T_TEXT))
                        },
                        Col::Title => {
                            let title = fit_text(ui.painter(), &c.title, w::f(w::T_TEXT), cell.width() - 10.0, true);
                            if title != c.title && ui.rect_contains_pointer(cell) {
                                resp.clone().on_hover_text(&c.title);
                            }
                            (title, p.text, w::f(w::T_TEXT))
                        },
                        Col::Dur => (fmt_len(c.duration.round()), p.muted, w::f(w::T_TEXT)),
                        Col::Created => (match (c.created.get(8..10), c.created.get(5..7), c.created.get(11..16)) { (Some(d), Some(m), Some(t)) => format!("{d}.{m} {t}"), _ => c.created.clone() }, p.muted, w::f(w::T_HINT)),
                    };
                    let galley = ui.painter().layout(text, font, color, f32::INFINITY);
                    let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
                    let label=if col.0==Col::Title { c.moment_label() } else { None };
                    painter.galley(pos2(cell.left() + 4.0, cell.center().y - galley.size().y / 2.0 - if label.is_some(){8.0}else{0.0}), galley, color);
                    if let Some(mark)=label {
                        let text=mark.replace("Момент эфира ","").replace("Момент в записи ","").replace("Начало в записи ","С ");
                        let short=fit_text(&painter,&text,w::f(w::T_HINT),cell.width()-8.0,false);
                        if ui.rect_contains_pointer(cell) {resp.clone().on_hover_text(mark);}
                        painter.text(pos2(cell.left()+4.0,cell.center().y+9.0),Align2::LEFT_CENTER,short,w::f(w::T_HINT),p.muted);
                    }
                    x += cw;
                }
                if resp.clicked() {
                    clicked = Some((i, false));
                }
                resp.context_menu(|ui|{
                    if ui.fc_button("На рабочий стол…").clicked(){self.pin_videos(std::slice::from_ref(&clips[i]));ui.close();}
                });
                if resp.double_clicked() {
                    clicked = Some((i, true));
                }
            }
        });
        self.select_clips(clips,li,mods,clicked);
    }

    fn clip_grid(&mut self,ui:&mut Ui,p:&Pal,clips:&[Clip],li:usize,h:f32){
        let mut clicked=None;
        cards::grid(ui,Id::unique(("grid",li)),clips.len(),h,|ui,i,rect|{
            let c=&clips[i];
            self.want_thumb(c);
            let title=if c.title.is_empty() {&c.source} else {&c.title};
            let meta=if c.login.is_empty(){c.source.clone()}else{format!("{}  ·  {}",crate::kick::show(&c.login),c.source)};
            let grade=c.rating_grade().to_owned();
            let score=if self.eng.reviews.pending(&c.id){format!("ИИ… {}",c.rating())}
                else if c.neural_review.is_some(){format!("ИИ · {}",c.rating())}
                else if c.score>0 && crate::score::sound_only_details(&c.why).is_some(){format!("♪ {}",c.score)}
                else{format!("{} {}",w::grade_icon(&grade),c.score)};
            let resp=cards::Card{
                id:ui.scope_id().with(("clip",li,&c.id)),title,meta:&meta,duration:c.duration,
                selected:self.lists[li].sel.contains(&c.id),score:Some((score,w::grade_color(p,&grade))),
                cover:match self.thumbs.get(&c.id){Some(Thumb::Ready(t))=>Some(t),_=>None}
            }.draw(ui,p,rect);
            if resp.clicked() || resp.double_clicked(){clicked=Some((i,resp.double_clicked()));}
            resp.context_menu(|ui|{
                if ui.fc_button("Открыть в редакторе").clicked(){clicked=Some((i,true));ui.close();}
                if ui.fc_button("На рабочий стол…").clicked(){self.pin_videos(std::slice::from_ref(c));ui.close();}
            });
            if resp.hovered(){resp.on_hover_text(format!("{title}\n{} · {grade}\n{}\n\nДвойной клик открывает редактор",c.created,c.rating_hint()));}

        });
        self.select_clips(clips,li,ui.input(|i|i.modifiers),clicked);
    }

    fn select_clips(&mut self,clips:&[Clip],li:usize,mods:egui::Modifiers,clicked:Option<(usize,bool)>){
        if let Some((i, dbl)) = clicked {
            let id = clips[i].id.clone();
            let l = &mut self.lists[li];
            if dbl {
                l.sel = [id.clone()].into();
                let now = self.t_start.elapsed().as_secs_f64();
                self.open_editor(Some(clips[i].clone()), now);
                return;
            }
            if mods.shift {
                let a = l.anchor.as_ref().and_then(|a| clips.iter().position(|c| &c.id == a)).unwrap_or(i);
                let (lo, hi) = (a.min(i), a.max(i));
                if !mods.command {
                    l.sel.clear();
                }
                for c in &clips[lo..=hi] {
                    l.sel.insert(c.id.clone());
                }
            } else if mods.command {
                if !l.sel.remove(&id) {
                    l.sel.insert(id.clone());
                }
                l.anchor = Some(id);
            } else {
                l.sel = [id.clone()].into();
                l.anchor = Some(id);
            }
        }
    }

    fn tab_history(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        ui.horizontal(|ui| {
            w::seg(ui, p, "history_kind", &["Все", "Клипы", "Из записей"], &mut self.history.filter);
            let width = ui.available_width().clamp(140.0, 300.0);
            w::input(ui, p, &mut self.history.query, "\u{e30c}  Поиск по истории", width);
        });
        if !self.history.entries.is_empty(){w::label(ui, p, "Недавние проекты. Видео здесь не хранится.", w::T_HINT, true);}
        let q = self.history.query.trim().to_lowercase();
        let indices: Vec<_> = self.history.entries.iter().enumerate().filter(|(_, row)| {
            let c = &row.clip;
            let recording = c.is_full_recording() || c.is_slice() || c.is_movie() || c.source == "Запись стрима"
                || (c.source!="Эфир" && c.source!="Клип зрителей" && (c.home()=="YouTube" || c.rest.contains_key("source_offset")));
            let category = match self.history.filter { 1 => !recording, 2 => recording, _ => true };
            category && (q.is_empty() || c.title.to_lowercase().contains(&q) || c.login.to_lowercase().contains(&q))
        }).map(|(i, _)| i).collect();
        if indices.is_empty() {
            if self.history.entries.is_empty() {
                w::empty(ui, p, '\u{e19a}', "История пока пуста", "Здесь появятся клипы, которые ты открывал в редакторе.");
                let area=ui.available_rect_before_wrap();
                if area.height()>190. {
                    let width=w::button_width(ui,"К списку клипов");
                    let at=pos2(area.center().x,area.top()+(area.height()*0.42).clamp(60.,400.)+76.);
                    let mut action=ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(at,vec2(width,w::CTL_H))));
                    if w::button(&mut action,p,"К списку клипов",Kind::Accent).clicked(){self.go_tab(0,now);}
                }
            } else {
                w::empty(ui, p, '\u{e30c}', "Ничего не нашлось", "Проверь поиск или выбери «Все».");
            }
            return;
        }
        let mut open = None;
        let mut forget = None;
        egui::ScrollArea::vertical().id_salt(("history", self.history.filter)).auto_shrink([false, false])
            .show_rows(ui, 90.0, indices.len(), |ui, range| {
            for i in range {
                let entry = self.history.entries[indices[i]].clone();
                let c = &entry.clip;
                if !self.thumbs.contains_key(&c.id) { self.want_thumb(c); }
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
                let painter = ui.painter_at(r);
                painter.rect_filled(r, CornerRadius::same(10), p.field);
                let media = Rect::from_min_size(r.min + vec2(9.0, 9.0), vec2(128.0, 72.0));
                painter.rect_filled(media, CornerRadius::same(6), Color32::BLACK);
                if let Some(Thumb::Ready(t)) = self.thumbs.get(&c.id) {
                    let sz = t.size_vec2();
                    let thumb = Rect::from_center_size(media.center(), sz * (media.width() / sz.x).min(media.height() / sz.y));
                    egui::Image::new((t.id(), thumb.size())).corner_radius(CornerRadius::same(5)).paint_at(ui, thumb);
                } else {
                    w::icon(ui, media.center(), '\u{e3d0}', 20.0, p.muted);
                }
                let x = media.right() + 14.0;
                let online = self.editor.editor_path(c).is_some();
                let draft = self.editor.has_draft(&c.id);
                let action = if !online { "Восстановить…" } else if draft { "Продолжить" } else { "Редактор" };
                let right = r.right() - (w::button_width(ui, action) + 108.0).max(208.0);
                let info = Rect::from_min_max(r.min, pos2(right, r.bottom()));
                let click = ui.interact(info, Id::unique(("history_open", &c.id)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&c.title);
                let title = fit_text(&painter, &c.title, w::fb(w::T_HEAD), right - x - 6.0, false);
                painter.text(pos2(x, r.top()+20.0), Align2::LEFT_CENTER, title, w::fb(w::T_HEAD), p.text);
                let meta = [crate::kick::show(&c.login), c.source.clone(), fmt_len(c.duration.round())].into_iter()
                    .filter(|s|!s.trim().is_empty()).collect::<Vec<_>>().join("  ·  ");
                painter.text(pos2(x, r.top()+45.0), Align2::LEFT_CENTER, fit_text(&painter, &meta, w::f(w::T_TEXT), right-x, false), w::f(w::T_TEXT), p.muted);
                let when = match c.moment_label() {
                    Some(moment) => format!("{}  ·  {moment}", entry.opened),
                    None => entry.opened,
                };
                painter.text(pos2(x, r.top()+68.0), Align2::LEFT_CENTER, fit_text(&painter, &when, w::f(w::T_HINT), right-x, false), w::f(w::T_HINT), p.muted);
                let buttons = Rect::from_min_max(pos2(right, r.top()+9.0), r.max-vec2(9.0, 9.0));
                let mut row = ui.new_child(egui::UiBuilder::new().max_rect(buttons).id_salt(("history_buttons", &c.id))
                    .layout(egui::Layout::top_down(egui::Align::Max)));
                let state = match (draft, online) {
                    (true, false) => "В работе · Нет файла клипа",
                    (true, true) => "В работе",
                    (false, true) => "На диске",
                    (false, false) => "Файла нет",
                };
                row.label(egui::RichText::new(state).font(w::f(w::T_HINT)).color(if online { p.muted } else { p.danger }));
                row.add_space(2.0);
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::button(ui, p, "✕", Kind::Soft).on_hover_text("Убрать из истории. Файлы и черновики останутся.").clicked() {
                        forget = Some(c.id.clone());
                    }
                    if !c.url.is_empty() && w::button_dim(ui, p, "Скопировать", Kind::Soft, true, true)
                        .on_hover_text("Скопировать ссылку на клип или исходную запись").clicked() {
                        ui.ctx().copy_text(c.url.clone());
                        self.say_ok("Ссылка скопирована.");
                    }
                    if w::button(ui, p, action, Kind::Soft).clicked() || click.clicked() {
                        open = Some(c.clone());
                    }
                });
            }
        });
        if let Some(id) = forget {
            match self.history.remove(&id) {
                Ok(()) => self.say_ok("Карточка убрана из истории."),
                Err(e) => self.say_err(format!("История не сохранилась. {e}")),
            }
        } else if let Some(clip) = open {
            let current = self.store.lock().unwrap().clips.iter().find(|c| c.id == clip.id).cloned();
            self.open_editor(Some(current.filter(|c| self.editor.editor_path(c).is_some()).unwrap_or(clip)), now);
        }
    }

    fn ask_restore(&mut self, clip: Clip) {
        if self.eng.is_busy() {
            self.say_hint("Файла нет на диске. Дождись конца текущей задачи, чтобы восстановить его.");
            return;
        }
        let Some(source) = history::Source::from_clip(&clip) else {
            self.say_hint("Файла нет на диске. У клипа нет ссылки или данных для восстановления из записи.");
            return;
        };
        if let history::Source::Local(path, ..) = &source {
            if !Path::new(path).is_file() {
                self.say_hint("Нет файла клипа и исходной записи. Верни запись в прежнюю папку.");
                return;
            }
        }
        let size = self.history.entries.iter().find(|e| e.clip.id == clip.id).and_then(|e| e.size);
        let draft = self.editor.draft_media(&clip.id);
        self.restore = Some(history::Confirm::new(clip, source, &self.eng.cfg(), size, draft));
    }

    fn restore_window(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut d) = self.restore.take() else { return };
        d.poll();
        let local = matches!(d.source, history::Source::Local(..));
        let direct = matches!(d.source, history::Source::Direct(_));
        let (mut go, mut cancel) = (false, false);
        let modal = egui::Modal::new(Id::unique("restore_clip")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            let title = if d.clip.is_full_recording() { "Скачать всю запись ещё раз?" } else if local { "Восстановить клип?" } else if direct { "Скачать клип ещё раз?" } else { "Скачать фрагмент записи?" };
            w::title(ui, p, title, w::T_TITLE);
            w::wrap(ui, p, d.clip.title.clone(), w::T_TEXT, false);
            if let Some((start, len)) = match &d.source {
                history::Source::Local(_, t, l) | history::Source::Section(_, t, l) | history::Source::TwitchVod(_, t, l) => Some((*t,*l)),
                _ => None,
            } {
                w::label(ui, p, format!("Отрезок {} — {}", fmt_offset(start), fmt_offset(start+len)), w::T_HINT, true);
            }
            w::wrap(ui, p, d.estimate.clone(), w::T_TEXT, false);
            let note = if d.clip.edited() {
                "Сохранилась ссылка на исходник. Экспортированные правки по ней восстановить нельзя."
            } else if self.editor.has_draft(&d.clip.id) {
                "Черновик сохранён. После восстановления FastClipper проверит, тот ли это исходник."
            } else { "После восстановления клип откроется в редакторе." };
            w::wrap(ui, p, note, w::T_HINT, true);
            if d.waiting { ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
            ui.add_space(w::GAP_S);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enabled = !d.waiting && !self.eng.is_busy();
                go = w::button_dim(ui, p, if local { "Восстановить" } else { "Скачать" }, Kind::Accent, enabled, false).clicked() && enabled;
                cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
            });
        });
        if go {
            d.start(&self.eng);
        } else if !cancel && !modal.should_close() {
            self.restore = Some(d);
        }
    }

    fn remember_source(&mut self, c: &Clip, mut title: crate::cinema::Title, n: crate::cinema::Number, source: String) {
        if let Some(saved)=self.editor.shelf.get(&title.id){
            let mut latest=saved.clone();
            latest.merge_details(title);
            title=latest;
        }
        title.ensure(n).connect(source);
        if let Some(remote)=crate::cinema::Online::from_clip(c){
            title.voice.clone_from(&remote.voice);
            title.ensure(n).online=Some(remote);
        }
        self.editor.shelf.update(title);
    }

    fn cancel_editor_open(&mut self) {
        self.draft_open_choice=None;
        if let Some(job) = self.opening_editor.take() {
            job.store(true, std::sync::atomic::Ordering::Release);
            if self.status=="Проверяю исходник…" {self.status.clear();}
        }
    }

    pub fn open_editor(&mut self,c:Option<Clip>,now:f64) {
        self.cancel_editor_open();
        let Some(c)=c else {self.say_hint("Сначала выбери клип в списке.");return;};
        let Some(path)=self.editor.editor_path(&c).map(str::to_owned) else {
            if self.editor.has_draft(&c.id) {
                self.draft_open_choice=Some(DraftOpenChoice {clip:c,media:None,gate:None});
            } else {
                self.ask_restore(c);
            }
            return;
        };
        self.open_editor_at(c,path,false,now);
    }

    fn open_editor_at(&mut self,c:Clip,path:String,chosen:bool,now:f64) {
        self.cancel_editor_open();
        // Scripted fixtures intentionally step in a deterministic order.
        let scope=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if std::env::var_os("FC_TEST").is_some() {
            match crate::editor_ui::PreparedMedia::read(&path,chosen,&scope) {
                Ok(media)=>self.finish_editor_open(c,now,media),
                Err(error)=>self.say_err(error),
            }
            return;
        }
        self.opening_editor=Some(scope.clone());
        self.say("Проверяю исходник…");
        let tx=self.eng.tx.clone();
        let ctx=self.editor.ctx().clone();
        std::thread::spawn(move || {
            let media=crate::editor_ui::PreparedMedia::read(&path,chosen,&scope).map(Box::new);
            if !scope.load(std::sync::atomic::Ordering::Acquire) {
                let _=tx.send(Event::EditorPrepared {clip:c,scope,media});
                ctx.request_repaint();
            }
        });
    }

    fn finish_editor_open(&mut self,c:Clip,now:f64,media:crate::editor_ui::PreparedMedia) {
        use crate::editor_ui::DraftGate;
        match self.editor.draft_gate(&c,&media) {
            Ok(DraftGate::Ready)=>self.accept_editor_open(c,now,media,false),
            Ok(gate)=>{
                self.status.clear();
                self.draft_open_choice=Some(DraftOpenChoice {clip:c,media:Some(media),gate:Some(gate)});
            }
            Err(error)=>self.say_err(error),
        }
    }

    fn accept_editor_open(&mut self,mut c:Clip,now:f64,media:crate::editor_ui::PreparedMedia,confirm_legacy:bool) {
        let previous_queue=self.editor.queue.clone();
        if media.was_chosen() && c.src!=media.path() {
            c.src=media.path().to_owned();
            c.rest.insert("source_path".into(),c.src.clone().into());
        }
        if let Some(slot)=self.editor.queue.iter_mut().find(|k|k.id==c.id) {
            *slot=c.clone();
        } else {
            self.editor.queue=vec![c.clone()];
        }
        match self.editor.load_prepared(&c,media,confirm_legacy) {
            Ok(msg)=>{
                self.editor.from_desktop=self.tab==DESKTOP_TAB;
                self.cinema.editor_opened(&self.editor);
                if let Some(msg)=msg {self.say(msg);}
                else if self.status=="Проверяю исходник…" {self.status.clear();}
                self.go_tab(1,now);
            }
            Err(error)=>{self.editor.queue=previous_queue;self.say_err(error);}
        }
    }

    fn draft_source_window(&mut self,ui:&mut Ui,p:&Pal) {
        use crate::editor_ui::DraftGate;
        let Some(mut choice)=self.draft_open_choice.take() else {return;};
        let (mut cancel,mut accept,mut choose,mut clean,mut recover)=(false,false,false,false,false);
        let modal=egui::Modal::new(Id::unique("draft_source_confirmation")).backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22)).show(ui.ctx(),|ui| {
                ui.set_width(444.);
                let (title,body)=match choice.gate {
                    Some(DraftGate::Unread)=>("Не удалось прочитать черновик",
                        "Старый файл останется на диске. Можно закрыть это окно и повторить попытку или начать отдельный проект."),
                    Some(DraftGate::Legacy)=>("Подтвердить исходник старого черновика?",
                        "Этот черновик создан до проверки исходников. Длина и пропорции совпадают, но этого недостаточно. Если это точно тот же ролик, можно продолжить. Субтитры и области останутся; автоматические проверки нужно выполнить заново."),
                    Some(DraftGate::Geometry)=>("Этот файл не подходит черновику",
                        "Длина или пропорции изменились. Черновик остался без изменений. Найди оригинал или открой этот файл как отдельный проект без старых правок."),
                    None=>("Исходник черновика не найден",
                        "Черновик остался без изменений. Если файл перенесли или переименовали, укажи, где он находится."),
                    _=>("Это не исходник черновика",
                        "Содержимое файла отличается. Старые правки и маски не будут применены к этому видео. Найди оригинал или открой отдельный проект без старых правок."),
                };
                w::title(ui,p,title,w::T_TITLE);
                w::wrap(ui,p,body,w::T_TEXT,false);
                if let Some(old)=self.editor.draft_source_name(&choice.clip.id) {
                    w::wrap(ui,p,&format!("В черновике: {old}"),w::T_HINT,true);
                }
                if let Some(new)=choice.media.as_ref().and_then(|media|Path::new(media.path()).file_name()) {
                    w::wrap(ui,p,&format!("Выбран: {}",new.to_string_lossy()),w::T_HINT,true);
                }
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui| {
                    accept=choice.gate==Some(DraftGate::Legacy)
                        && w::button(ui,p,"Это тот же ролик",Kind::Accent).clicked();
                    choose=w::button(ui,p,"Выбрать исходник…",Kind::Soft).clicked();
                    clean=choice.media.is_some() && w::button(ui,p,"Новый проект без правок",Kind::Soft).clicked();
                    recover=choice.media.is_none() && history::Source::from_clip(&choice.clip).is_some()
                        && w::button(ui,p,"Восстановить…",Kind::Soft).clicked();
                    cancel=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                });
            });
        if accept {
            if let Some(media)=choice.media.take() {self.accept_editor_open(choice.clip,self.now(),media,true);}
        } else if choose {
            if let Some(path)=rfd::FileDialog::new().add_filter("Видео",crate::edit::VID_EXT).pick_file() {
                if let Some(path)=path.to_str() {
                    self.open_editor_at(choice.clip,path.to_owned(),true,self.now());
                } else {
                    self.say_err("Имя выбранного файла не удалось прочитать. Черновик сохранён.");
                    self.draft_open_choice=Some(choice);
                }
            } else {self.draft_open_choice=Some(choice);}
        } else if recover {
            self.ask_restore(choice.clip);
        } else if clean {
            let Some(mut media)=choice.media.take() else {return;};
            let file=media.path().to_owned();
            let mut new=Clip {
                id:format!("local-project-{:032x}",rand::random::<u128>()),
                source:"Файл".into(),src:file.clone(),files:vec![file.clone()],
                duration:media.duration(),
                title:format!("{} · новый проект",choice.clip.title),
                created:chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                ..Default::default()
            };
            new.rest.insert("source_path".into(),file.into());
            media.use_as_clean_project();
            self.accept_editor_open(new,self.now(),media,false);
        } else if !cancel && !modal.should_close() {
            self.draft_open_choice=Some(choice);
        }
    }

    fn ask_delete(&mut self, sel: &[Clip], drafts: bool) {
        if sel.is_empty() {
            self.say_hint("Сначала выбери клипы в списке. Несколько сразу: Ctrl или Shift и клик, либо «Выбрать все».");
            return;
        }
        self.confirm_delete = Some((sel.iter().map(|c| c.id.clone()).collect(), drafts));
    }

    fn do_delete(&mut self, ids: Vec<String>) {
        let requested: HashSet<String> = ids.into_iter().collect();
        let mut keep = self.history.entries.iter().flat_map(|entry| entry.clip.media_references())
            .chain(self.editor.queue.iter().flat_map(Clip::media_references))
            .map(|path| store::path_key(Path::new(path))).collect::<HashSet<_>>();
        // A selected draft can survive if a different file cannot be deleted.
        // Leave its active assets alone as well as assets of unselected drafts.
        keep.extend(self.editor.retained_media_paths(&HashSet::new()).iter()
            .map(|path| store::path_key(Path::new(path))));
        let attempted = {
            let mut s = self.store.lock().unwrap();
            s.ensure_catalog_removal().map(|()| {
                let (ready, files) = remove_requested_media(&s.clips, &requested, &keep, |p| std::fs::remove_file(p));
                let removed = s.remove_catalog_clips(&ready).map(|removed| {
                    s.cfg.desktop.remove_videos(&ready);
                    (removed.len(), s.save_preferences())
                });
                (ready, removed, files)
            })
        };
        let (ready, removed, files) = match attempted {
            Ok(outcome) => outcome,
            Err(error) => {
                self.say_err(format!("Удаление не начато. Записи и файлы сохранены. {}", store::disk_hint(&error)));
                return;
            }
        };
        let (removed, saved_prefs) = match removed {
            Ok(saved) => saved,
            Err(error) => {
                self.say_err(format!("Не удалось обновить библиотеку. Записи и черновики оставлены для повтора. Уже удалено файлов: {}. {}", files.deleted, store::disk_hint(&error)));
                return;
            }
        };
        let n = removed + self.editor.recording_drafts().filter(|c| ready.contains(&c.id)).count();
        for l in self.lists.iter_mut() {
            l.sel.retain(|x| !ready.contains(x));
        }
        let drafts_removed = self.editor.forget_clips(&ready);
        for id in &ready {
            if self.history.entries.iter().any(|entry| &entry.clip.id == id) { continue; }
            self.thumbs.remove(id);
            let _ = std::fs::remove_file(store::cache_dir().join("thumbs").join(format!("{}.jpg", store::safe_name(id))));
        }
        let summary = format!("Удалено записей: {n}. Файлов с диска: {}.", files.deleted);
        let mut notes = Vec::new();
        if files.kept > 0 {
            notes.push(format!("Связанные файлы, исходники или файлы без подтверждённого происхождения оставлены на диске: {}.", files.kept));
        }
        if let Some(error) = files.first_error {
            notes.push(format!("Не удалось удалить файлов: {}. Их записи и черновики оставлены для повтора. {}", files.failed, store::disk_hint(&error)));
        }
        if !drafts_removed {
            notes.push("Часть завершённых черновиков пока осталась на диске.".into());
        }
        if let Err(error) = saved_prefs {
            notes.push(format!("Ярлыки рабочего стола не обновились на диске. {}", store::disk_hint(&error)));
        }
        if notes.is_empty() { self.say_ok(summary); }
        else { self.say_hint(format!("{summary} {}", notes.join(" "))); }
    }

    /// Удаляет отмеченное (настройки, инструменты, клипы) и закрывает программу. Вызывается только после подтверждения.
    fn uninstall(&mut self, pick: [bool; 3]) {

        if self.editor.is_exporting() || self.eng.is_busy() {
            self.say_hint("Дождись завершения экспорта или другой задачи либо останови её перед удалением.");
            return;
        }
        if self.update_blocks_shutdown() { return; }
        if !self.editor.prepare_close() { return; }
        if self.update_state == UpdateState::Prepared {
            self.say_hint("Сначала перезапусти программу для обновления.");
            return;
        }
        self.cancel_editor_open();
        self.eng.stop_all();
        self.cleanup_after_save(pick);
        // Successful uninstall exits. Every early return must resume monitoring.
        self.eng.resume_after_cleanup();
    }

    fn cleanup_after_save(&mut self, [settings, tools, clips_too]: [bool;3]) {
        self.editor.stop_player();
        let (out, edited, clips) = {
            let st = self.store.lock().unwrap();
            (st.cfg.out_dir.clone(), st.cfg.edited_root(), st.clips.clone())
        };
        let app = store::app_dir();
        let referenced_elsewhere = self.history.entries.iter().map(|entry| &entry.clip)
            .chain(self.editor.recording_drafts()).chain(self.editor.queue.iter()).collect::<Vec<_>>();
        let mut originals = UninstallOriginals::from_clips(clips.iter().chain(referenced_elsewhere.iter().copied()));
        for clip in referenced_elsewhere { originals.protect_clip_media(clip); }
        for path in self.editor.retained_media_paths(&HashSet::new()) { originals.protect_file(Path::new(&path)); }
        for path in shared_catalog_media(&clips) { originals.protect_file(&path); }
        if clips_too {
            let checked = self.store.lock().unwrap().ensure_catalog_removal();
            if let Err(error) = checked {
                self.say_err(format!("Файлы клипов оставлены на диске. {}", store::disk_hint(&error)));
                return;
            }
            // Keep the entire batch in the catalog if any media could not be
            // removed. On retry, already-missing files are a no-op.
            let removable = cleanup_candidates(&clips, |id| self.editor.keep_during_cleanup(id));
            let result = uninstall_clip_outputs(&out, &removable, &originals);
            if let Some(error) = result.first_error {
                self.say_err(format!("Не удалось удалить файлов: {}. Записи, черновики, настройки и инструменты оставлены для повтора. Уже удалено файлов: {}. {}", result.failed, result.deleted, store::disk_hint(&error)));
                return;
            }
            let ids = removable.iter().map(|c| c.id.clone()).collect::<HashSet<_>>();
            let result = {
                let mut st = self.store.lock().unwrap();
                st.remove_catalog_clips(&ids).and_then(|_| {
                    st.cfg.desktop.remove_videos(&ids);
                    if settings { Ok(()) } else { st.save_preferences() }
                })
            };
            if let Err(error) = result {
                self.say_err(format!("Файлы клипов обработаны, но не удалось обновить библиотеку или ярлыки. Остальные настройки и инструменты оставлены. {}", store::disk_hint(&error)));
                return;
            }
        }
        // These protections apply to settings/tools cleanup even when the
        // user selected clip removal; that option removed only proven outputs.
        for clip in &clips { originals.protect_clip_media(clip); }
        if !out.trim().is_empty() { originals.protect_tree(Path::new(&out)); }
        if !edited.as_os_str().is_empty() { originals.protect_tree(&edited); }
        let cleanup = uninstall_profile_entries(&app, settings, tools, &originals, crate::subs::verified_cached_model);
        if let Some(error) = cleanup.first_error {
            self.say_err(format!("Часть выбранных файлов не удалена: {}. Проверь доступ и повтори. {}", cleanup.failed, store::disk_hint(&error)));
            return;
        }
        if settings {
            // Do not write the removed settings back on shutdown.
            store::NO_SAVE.store(true, std::sync::atomic::Ordering::Relaxed);
            store::mark_legacy_migrated();
        }
        if let Ok(me) = std::env::current_exe() {
            reveal(&me.to_string_lossy());
        }
        std::process::exit(0);
    }

    fn modals(&mut self, ui: &mut Ui, p: &Pal) {
        if self.remove_group.is_some() {
            self.remove_dialog(ui, p);
            return;
        }
        if !self.live_dialogs.is_empty() {
            self.live_dialog(ui,p);
            return;
        }
        if self.restore.is_some() {
            self.restore_window(ui, p);
            return;
        }
        if self.draft_open_choice.is_some() {
            self.draft_source_window(ui,p);
            return;
        }
        if let Some(mut target) = self.palette_open {
            let fixed = w::accent_ui::locked(&self.theme);
            if fixed && target == 0 {
                self.palette_open = None;
                return;
            }
            let mut close = false;
            let resp = egui::Modal::new(Id::unique("palette")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
                ui.set_width(760.0);
                w::title(ui, p, "Свои цвета", w::T_TITLE);
                ui.add_space(w::GAP_S);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(380.0);
                        if fixed {
                            let mut mascot = usize::from(target == 2);
                            w::seg(ui, p, "palette_mascot", &["Фастик", "Помощник"], &mut mascot);
                            target = mascot + 1;
                        } else {
                            w::seg(ui, p, "palette_target", &["Акцент", "Фастик", "Помощник"], &mut target);
                        }
                        ui.add_space(8.0);
                        let cur = self.cfg(|c| c.color(target).clone());
                        let mut c = w::parse_hex(&cur).unwrap_or(match target {
                            1 => p.logo, 2 => p.helper.body, _ => p.accent,
                        });
                        let mut pick: Option<String> = None;
                        if w::color_picker(ui, p, &mut c, 380.0, 250.0) {
                            pick = Some(w::to_hex(c));
                        }
                        ui.add_space(w::GAP_XS);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let now_hex = w::to_hex(c);
                            for (name, v) in w::ACCENTS.iter() {
                                let hx = format!("{v:06x}");
                                if w::swatch(ui, p, w::parse_hex(&hx).unwrap(), now_hex == hx, name).clicked() {
                                    pick = Some(hx);
                                }
                            }
                        });
                        // пока тянут ползунок, цвет меняется каждый кадр: на диск пишем один раз, при закрытии окна
                        if let Some(v) = pick.filter(|v| *v != cur) {
                            {
                                let mut st = self.store.lock().unwrap();
                                st.cfg.set_color(target, v);
                            }
                            self.repal(ui.ctx());
                        }
                    });
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.add_space(w::CTL_H + w::GAP_S + ui.spacing().item_spacing.y - 22.0);
                        w::label(ui, p, "Как это будет выглядеть", w::T_HINT, true);
                        if target == 2 { crate::logo::helper_preview(ui, self.pal.helper, 64.); } else { w::theme_preview(ui, &self.pal); }
                        ui.add_space(10.0);
                        w::wrap(ui, p, "Цвет меняется сразу. Для Фастика и помощника можно выбрать разные цвета.".to_string(), w::T_HINT, true);
                    });
                });
                ui.add_space(w::GAP_L);
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Вернуть родные цвета", Kind::Soft).clicked() {
                        self.set_cfg(|c| {
                            if !fixed { c.set_color(0, String::new()); }
                            c.logo_color = String::new();
                            c.helper_color.clear();
                            c.helper_eyes = 0;
                        });
                        self.repal(ui.ctx());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::button_sized(ui, p, "Готово", Kind::Accent, 120.0).clicked() {
                            close = true;
                        }
                    });
                });
            });
            self.palette_open = if close || resp.should_close() { None } else { Some(target) };
            if self.palette_open.is_none() {
                self.store.lock().unwrap().save();
            }
            return;
        }
        if let Some(mut dir) = self.setup_dir.clone() {
            let mut done = false;
            egui::Modal::new(Id::unique("setup")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
                ui.set_width(580.0);
                ui.horizontal(|ui| {
                    logo(ui, p, 44.0, self.now());
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        w::title(ui, p, "Добро пожаловать в FastClipper", w::T_TITLE);
                        w::label(ui, p, "Здесь можно делать клипы из эфиров, записей и своих видео.", w::T_TEXT, true);
                    });
                });
                ui.add_space(w::GAP_L);
                w::title(ui, p, "Папка для клипов и записей", w::T_TEXT);

                {
                    let shown = store::root_in(std::path::Path::new(&dir)).to_string_lossy().to_string();
                    let mut pick = false;
                    w::path_row(ui, p, &shown, |ui| {
                        pick = w::button(ui, p, "Выбрать", Kind::Soft).clicked();
                    });
                    if pick {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&dir).pick_folder() {
                            dir = d.to_string_lossy().to_string();
                        }
                    }
                }
                ui.add_space(w::GAP_M);
                ui.separator();
                ui.horizontal_wrapped(|ui|{
                    w::title(ui,p,"Нейросети",w::T_HEAD);
                    if w::button(ui,p,if self.setup_models {"Свернуть"}else{"Управление моделями"},Kind::Soft).clicked(){
                        self.setup_models=!self.setup_models;
                        if self.setup_models { self.desk.advanced=false; }
                    }
                });
                if !self.setup_models && self.components.model_progress(ui,p){
                    w::wrap(ui,p,"Установка в фоне · полный комплект 4,74 ГБ на диске. Монтаж уже доступен.",w::T_HINT,true);
                }else {
                    w::wrap(ui,p,"На этом ПК · оценка клипов, субтитры, поиск вебки и размытие. Удалённые модели сами не вернутся.",w::T_HINT,true);
                }
                if self.setup_models {
                    egui::ScrollArea::vertical().id_salt("setup_models").max_height((ui.ctx().content_rect().height()-420.).clamp(112.,400.)).auto_shrink([false,true]).show(ui,|ui|{
                        ui.set_width((ui.available_width()-12.).max(260.));
                        let mut enabled=self.cfg(|c|c.neural_enabled);
                        ui.horizontal(|ui|{
                            if w::toggle(ui,p,&mut enabled).changed(){
                                self.set_cfg(|c|c.neural_enabled=enabled);
                                store::set_neural(enabled,self.cfg(|c|c.neural_cpu));
                            }
                            w::label(ui,p,"Использовать нейросети",w::T_TEXT,false);
                        });
                        self.components.model_summary(ui,p);
                        self.components.models_ui(ui,p);
                    });
                }
                ui.separator();
                if w::button(ui,p,if self.desk.advanced {"Скрыть параметры"}else{"Тема, качество и стример"},Kind::Soft).clicked(){
                    self.setup_models=false;
                    self.desk.advanced = !self.desk.advanced;
                }
                let mut enter=false;
                let mut bad_nick=false;
                if self.desk.advanced || self.test_setup_go {
                egui::ScrollArea::vertical().id_salt("setup_more")
                    .max_height((ui.ctx().content_rect().height()-420.).max(110.))
                    .auto_shrink([false,true]).show(ui, |ui| {
                ui.set_width((ui.available_width()-12.).max(260.));
                w::title(ui, p, "Тема", w::T_TEXT);
                let th = w::themes();
                let (keys, names): (Vec<&str>, Vec<&str>) = th.iter().cloned().unzip();
                let mut i = keys.iter().position(|k| *k == w::theme_picker_key(&self.theme)).unwrap_or(1);
                if w::theme_picker(ui, p, "setup_theme", &names, &mut i) {
                    self.theme = w::pick_theme(keys[i],&self.theme).into();
                    let t = self.theme.clone();
                    self.set_cfg(|c| c.theme = t);
                    self.repal(ui.ctx());
                }
                ui.add_space(w::GAP_M);
                w::title(ui, p, "Цвет", w::T_TEXT);
                if w::accent_ui::locked(&self.theme) {
                    w::accent_ui::fixed_controls(ui, &self.pal);
                } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let cur = self.cfg(|c| c.accent.clone());
                    let theme_col = w::palette(&self.theme).accent;
                    let theme_hex = w::to_hex(theme_col);
                    if w::swatch(ui, p, theme_col, cur.is_empty() || cur == theme_hex, "Цвет темы").clicked() {
                        self.set_cfg(|c| c.set_color(0, String::new()));
                        self.repal(ui.ctx());
                    }
                    for (name, v) in w::ACCENTS.iter() {
                        let hx = format!("{v:06x}");
                        if hx == theme_hex {
                            continue;
                        }
                        if w::swatch(ui, p, w::parse_hex(&hx).unwrap(), cur == hx, name).clicked() {
                            self.set_cfg(|c| c.set_color(0, hx));
                            self.repal(ui.ctx());
                        }
                    }
                    // любой свой цвет: то же окно палитры, что в настройках. Пока оно открыто, это окно ждёт
                    // (self.setup_dir не трогается), после «Готово» оно возвращается с выбранным цветом
                    ui.add_space(10.0);
                    if w::button(ui, p, "Палитра", Kind::Soft).on_hover_text("Любой цвет: большая палитра и окно, где сразу видно результат").clicked() {
                        self.palette_open = Some(0);
                    }
                });
                }
                ui.add_space(w::GAP_M);
                w::title(ui, p, "Качество видео", w::T_TEXT);
                w::label(ui, p, "Чем выше разрешение, тем больше файл. Качество зависит от исходного видео.", w::T_HINT, true);
                let q = [480u32, 720, 1080, 1440];
                let mut qi = q.iter().position(|x| *x == self.cfg(|c| c.quality)).unwrap_or(2);
                if w::seg(ui, p, "setup_qual", &["480", "720", "1080", "2K"], &mut qi) {
                    self.set_cfg(|c| c.quality = q[qi]);
                }
                ui.add_space(w::GAP_M);
                w::title(ui, p, "Первый канал · необязательно", w::T_TEXT);
                let nick = w::input(ui, p, &mut self.setup_nick, "Ник или ссылка на канал", ui.available_width());
                live_options::choose_site(ui, p, "setup_site", &self.setup_nick, &mut self.setup_site);
                let error = live_options::channel(&self.setup_nick, self.setup_site).err().filter(|_| !self.setup_nick.trim().is_empty());
                bad_nick = error.is_some();
                enter=nick.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if let Some(hint) = error {
                    w::label(ui, p, hint, w::T_HINT, false);
                } else if let Ok(login) = live_options::channel(&self.setup_nick,self.setup_site) {
                    w::wrap(ui,p,if crate::youtube_live::is(&login) {
                        "После добавления FastClipper начнёт следить за эфиром."
                    } else {
                        "После добавления FastClipper начнёт следить за эфиром и скачает лучшие клипы зрителей."
                    },w::T_HINT,true);
                }
                });
                } else if !self.setup_nick.trim().is_empty() {
                    // Скрытие блока не сбрасывает ник и не прячет ошибку или фоновую загрузку.
                    bad_nick=live_options::channel(&self.setup_nick,self.setup_site).is_err();
                    let hint=if bad_nick {"Открой параметры и проверь канал."}else{"Канал выбран. Уточнить или убрать его можно в параметрах."};
                    w::wrap(ui,p,hint,w::T_HINT,true);
                }
                ui.add_space(w::GAP_L);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // самопроверка с FC_SETUP_NICK вписывает ник и нажимает «Начать» сама
                    let auto = std::mem::take(&mut self.test_setup_go);
                    let start = ui.add_enabled_ui(!bad_nick, |ui| w::button_sized(ui, p, "Начать", Kind::Accent, 140.0)).inner;
                    if (start.clicked() || enter || auto) && !bad_nick { done = true; }
                    if self.setup_nick.trim().is_empty() {
                        w::label(ui, p, "Всё можно изменить в настройках.", w::T_HINT, true);
                    }
                });
            });
            if done {
                let root = store::root_in(std::path::Path::new(&dir));
                if std::fs::create_dir_all(&root).is_err() {
                    self.say_err("Не удалось создать папку. Выбери другое место для сохранения.");
                    self.setup_dir = Some(dir);
                } else {
                    store::mark_own(&root);
                    let r = root.to_string_lossy().to_string();
                    self.set_cfg(|c| {
                        c.out_dir = r;
                        c.edited_dir = String::new();
                        c.setup_done = true;
                    });
                    // остальные папки заводятся в фоне, окно не ждёт
                    std::thread::spawn(move || {
                        for c in store::MEDIA_DIRS.iter().chain(store::CATEGORIES) {
                            let _ = std::fs::create_dir_all(root.join(c));
                        }
                    });
                    self.setup_dir = None;
                    self.say(format!("Папка для видео — {}", self.cfg(|c| c.out_dir.clone())));
                    // ник из приветственного окна: добавляем стримера тем же путём, что и поле слева,
                    // а когда он появится в списке, сразу собираем клипы его зрителей (см. collect_after в events)
                    if let Ok(login) = live_options::channel(&self.setup_nick, self.setup_site) {
                        self.setup_nick.clear();
                        self.collect_after = (!crate::youtube_live::is(&login)).then(|| login.clone());
                        self.add_streamer(login);
                    }
                }
            } else {
                self.setup_dir = Some(dir);
            }
            return;
        }
        if let Some(mut pick) = self.confirm_uninstall {
            let (out, n_clips) = { let st = self.store.lock().unwrap(); (st.cfg.out_dir.clone(), st.clips.len()) };
            let mut close = false;
            let mut go = false;
            egui::Modal::new(Id::unique("uninstall")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
                ui.set_width(600.0);
                // заголовок с предупреждающим значком: действие необратимое
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    w::icon(ui, ir.center(), '\u{e4e0}', 24.0, p.danger);
                    w::title(ui, p, "Удалить FastClipper?", w::T_TITLE);
                });
                w::wrap(ui, p, "Отметь, что удалить. Вернуть удалённое будет нельзя.".to_string(), w::T_TEXT, true);
                ui.add_space(w::GAP_S);
                let app = store::app_dir().to_string_lossy().to_string();
                let clips_hint = format!("Записи из списка ({n_clips} шт.) и их собственные файлы. Исходники, общие и неопознанные файлы останутся.");
                // (название, пояснение, путь)
                let rows = [
                    ("Настройки и шаблоны", "Библиотека (если не отмечена ниже), черновики, шрифты и личные файлы останутся.".to_string(), app.clone()),
                    ("Проверенные модели распознавания", "Удалятся только совпавшие с контрольной суммой модели. Ручные инструменты, кэш и другие файлы останутся.".to_string(), format!("{app}\\models\\whisper")),
                    ("Клипы из списка", clips_hint, out.clone()),
                ];
                for (i, (title, hint, path)) in rows.iter().enumerate() {
                    // каждая часть — своя карточка: галочка слева, название жирным, путь одной строкой
                    let on = pick[i];
                    egui::Frame::new().fill(p.field).stroke(Stroke::new(1.0, if on { p.danger.gamma_multiply(0.45) } else { p.border })).corner_radius(10).inner_margin(egui::Margin { left: 12, right: 12, top: 6, bottom: 10 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            w::check(ui, p, &mut pick[i], "");
                            let (tr, tresp) = ui.allocate_exact_size(vec2(ui.available_width(), w::CTL_H), Sense::click());
                            ui.painter().text(tr.left_center(), Align2::LEFT_CENTER, *title, w::fb(w::T_TEXT), p.text);
                            if tresp.clicked() {
                                pick[i] = !pick[i];
                            }
                            if tresp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.add_space(26.0);
                            ui.vertical(|ui| {
                                if !hint.is_empty() {
                                    w::wrap(ui, p, hint.clone(), w::T_HINT, true);
                                }
                                // путь не переносится: середина сворачивается в многоточие, целиком он в подсказке
                                let font = egui::FontId::monospace(12.0);
                                let shown = fit_text(ui.painter(), path, font.clone(), ui.available_width() - 4.0, true);
                                ui.add(egui::Label::new(egui::RichText::new(shown).font(font).color(p.muted)).truncate()).on_hover_text(path.as_str());
                            });
                        });
                    });
                    ui.add_space(w::GAP_XS);
                }
                ui.add_space(w::GAP_XS);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    w::icon(ui, ir.center(), '\u{e2ce}', 15.0, p.muted);
                    ui.vertical(|ui| w::wrap(ui, p, "Сам файл FastClipper.exe программа удалить не может. После удаления откроется папка с ним: удали его сам.".to_string(), w::T_HINT, true));
                });
                ui.add_space(w::GAP_L);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let any = pick.iter().any(|x| *x);
                    if w::button_dim(ui, p, "Удалить выбранное", Kind::Danger, any, false).clicked() && any {
                        go = true;
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
            if go {
                self.uninstall(pick);
            }
            self.confirm_uninstall = if close { None } else { Some(pick) };
            return;
        }
        self.ready_window(ui, p);
        if let Some(mut dlg)=self.compilation_dlg.take() {
            if dlg.show(ui.ctx(),p,&self.eng) { self.compilation_dlg=Some(dlg); }
            return;
        }
        if let Some(mut dlg) = self.extend_dlg.take() {
            if dlg.show(ui.ctx(), p, &self.eng) { self.extend_dlg = Some(dlg); }
            return;
        }
        if let Some(mut dlg)=self.transcript_dlg.take() {
            if dlg.show(ui.ctx(),p,&self.eng) { self.transcript_dlg=Some(dlg); }
            return;
        }
        self.recording_window(ui, p);
        if let Some((ids, drafts)) = self.confirm_delete.clone() {
            let n = ids.len();
            let mut close = false;
            let mut go = false;
            egui::Modal::new(Id::unique("del")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(20)).show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                w::title(ui, p, if drafts { "Сбросить правки?" } else if n == 1 { "Удалить клип?" } else { "Удалить клипы?" }, w::T_TITLE);
                ui.add_space(4.0);
                w::wrap(ui, p, if drafts {
                    if n == 1 { "Клип вернётся в прежний список. Исходный файл останется на диске.".to_string() }
                    else { format!("Клипы ({n}) вернутся в прежние списки. Исходные файлы останутся на диске.") }
                 } else {
                    format!("Записи ({n} шт.) исчезнут из библиотеки. С диска удалятся только файлы, созданные FastClipper и не используемые другими проектами. Исходники и файлы без подтверждённого происхождения останутся.")
                }, w::T_TEXT, false);
                ui.add_space(w::GAP_L);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::button(ui, p, if drafts { "Сбросить правки" } else { "Удалить" }, Kind::Danger).clicked() {
                        go = true;
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
            if go {
                self.confirm_delete = None;
                if drafts {
                    if self.editor.forget_clips(&ids.into_iter().collect()) {
                        self.say_ok("Правки сброшены. Файлы клипов сохранены.");
                    } else {
                        self.say_err("Часть черновиков не удалось удалить с диска.");
                    }
                } else {
                    self.do_delete(ids);
                }
            } else if close {
                self.confirm_delete = None;
            }
        }
        if self.chat_pick.is_some() {
            let mut done = None;
            egui::Modal::new(Id::unique("chat")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(18)).show(ui.ctx(), |ui| {
                let (tex, rect, drag) = self.chat_pick.as_mut().unwrap();
                w::title(ui, p, "Выдели мышью область, где идёт чат, и нажми «Сохранить».", w::T_HEAD);
                let sz = tex.size_vec2();
                let k = (860.0 / sz.x).min(480.0 / sz.y);
                let (r, resp) = ui.allocate_exact_size(sz * k, Sense::drag());
                ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                if let Some(pp) = resp.interact_pointer_pos() {
                    let fx = ((pp.x - r.left()) / r.width()).clamp(0.0, 1.0);
                    let fy = ((pp.y - r.top()) / r.height()).clamp(0.0, 1.0);
                    if resp.drag_started() {
                        *drag = Some(pos2(fx, fy));
                    }
                    if let Some(a) = *drag {
                        *rect = [a.x.min(fx), a.y.min(fy), a.x.max(fx), a.y.max(fy)];
                    }
                }
                if resp.drag_stopped() {
                    *drag = None;
                }
                let sel = Rect::from_min_max(pos2(r.left() + rect[0] * r.width(), r.top() + rect[1] * r.height()), pos2(r.left() + rect[2] * r.width(), r.top() + rect[3] * r.height()));
                ui.painter().rect_stroke(sel, CornerRadius::same(2), Stroke::new(2.5, p.accent), StrokeKind::Outside);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Сохранить", Kind::Accent).clicked() {
                        done = Some(Some(*rect));
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        done = Some(None);
                    }
                });
            });
            if let Some(r) = done {
                self.chat_pick = None;
                if let Some(r) = r {
                    if r[2] - r[0] > 0.03 && r[3] - r[1] > 0.05 {
                        self.set_cfg(|c| {
                            c.yt_chat_rect = Some(r);
                            c.yt_chat = true;
                        });
                        self.say_ok("Область чата сохранена. Переключатель «На записи виден чат» включён.");
                    } else {
                        self.say_err("Область слишком маленькая, выдели чат целиком.");
                    }
                }
            }
        }
    }

    // ---------- записи ----------

    fn load_vods(&mut self) {
        let login = self.vod_login.clone();
        if login.is_empty() {
            self.say_hint("Сначала добавь канал в панели «Стримеры».");
            return;
        }
        self.vods_for = login.clone();
        self.vods_loading = true;
        self.vod_covers=Default::default();
        self.vods_failed = false;
        self.vods.clear();
        self.vod_sel = None;
        self.say(format!("{login}: загружаю список записей…"));
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let r = twitch::list_vods(&login, 15);
            let _ = tx.send(Event::Vods(login, r));
        });
    }

    fn tab_vods(&mut self, ui: &mut Ui, p: &Pal) {
        let logins: Vec<String> = self.cfg(|c| c.streamers.iter().filter(|s| !crate::youtube_live::is(&s.login)).map(|s| s.login.clone()).collect());
        let gallery=ui.available_width()>=490. && ui.available_height()>=360.;
        if gallery {
            ui.horizontal(|ui|{
                w::title(ui,p,"Записи эфиров",22.);
                let labels=["Карточки","Список"];
                ui.add_space((ui.available_width()-w::seg_width(ui,&labels)-14.).max(0.));
                let mut v=usize::from(self.vod_rows);
                if w::seg(ui,p,"vod_display",&labels,&mut v){self.vod_rows=v==1;}
            });
            ui.add_space(4.);
        }
        {
            let mut go = false;
            let r = w::input_row(ui, p, &mut self.vod_url, "Ссылка на запись Twitch или Kick", |ui| {
                go = w::button(ui, p, "Разобрать по ссылке…", Kind::Soft).clicked();
            });
            if go || (r.lost_focus() && ui.input(|i|i.key_pressed(egui::Key::Enter))) {
                match video::vod_id(&self.vod_url) {
                    Some(id) => self.start_vod(id),
                    None => self.say_err("Вставь ссылку на запись с twitch.tv/videos/… или kick.com/канал/videos/…"),
                }
            }
        }
        if !logins.is_empty(){
        ui.horizontal(|ui| {
            w::label(ui, p, "Стример", w::T_TEXT, false);
            egui::ComboBox::from_id_salt("vodwho").selected_text(if self.vod_login.is_empty() { "нет стримеров".to_string() } else { crate::kick::show(&self.vod_login) }).width(200.0).show_combo(ui, |ui| {
                for l in &logins {
                    ui.fc_value(&mut self.vod_login, l.clone(), crate::kick::show(l));
                }
            });
            let refresh = if self.vods_failed { "Повторить" } else { "Обновить" };
            if w::button(ui, p, refresh, Kind::Soft).on_hover_text("Загрузить список записей заново").clicked() {
                self.load_vods();
            }

        });
        }
        // список грузится сам, как только выбран стример: отдельной кнопки для этого не нужно
        if !self.vod_login.is_empty() && self.vods_for != self.vod_login {
            self.load_vods();
        }
        let h=ui.available_height()-w::GAP_S- w::CTL_H-4.;
        let activated=if gallery && !self.vod_rows && !self.vods.is_empty(){
            self.recordings_grid(ui,p,h)
        }else{
        let rows: Vec<Vec<String>> = self.vods.iter().map(|v| vec![v.date.chars().take(10).collect(), v.title.clone(), v.game.clone(), fmt_len(v.length as f64)]).collect();
        let ids: Vec<String> = self.vods.iter().map(|v| v.id.clone()).collect();
        let empty = if self.vod_login.is_empty() {
            "Вставь ссылку на запись или выбери стримера"
        } else if self.vods_loading {
            "Загружаю список записей…"
        } else if self.vods_failed {
            "Не удалось загрузить записи. Нажми «Повторить»."
        } else {
            "У этого стримера нет сохранённых записей"
        };
        simple_table(ui, p, "vods", &[("Дата", 100.0), ("Название", 0.0), ("Игра", 170.0), ("Длина", 80.0)], &rows, &ids, &mut self.vod_sel, h, empty)
        };
        let chosen=self.vod_sel.clone().filter(|id|self.vods.iter().any(|v|v.id==*id));
        if let Some(id)=chosen {
            if w::button(ui,p,"Разобрать выбранную запись…",Kind::Accent).clicked() || activated {
                self.start_vod(id);
            }
        }else{
            w::label(ui, p, "Готовые фрагменты появятся на вкладке «Клипы».", w::T_HINT, true);
        }
        if self.vods.is_empty() && !self.busy && ui.link("Найти запись на YouTube").on_hover_text("Открыть поиск по названию во вкладке «Видео»").clicked(){self.go_tab(VIDEO_TAB,self.now());}
    }

    fn start_vod(&mut self, id: String) {
        let (title, duration) = self.vods.iter().find(|v| v.id == id)
            .map(|v| (v.title.clone(), Some(v.length as f64)))
            .unwrap_or_else(|| (if crate::kick::is_vod(&id) { "Запись Kick".into() } else { format!("Запись Twitch · {id}") }, None));
        self.ask_recording(RecordingSource::Twitch(id), title, duration);
    }

    // ---------- YouTube ----------

    fn refresh_video_preview(&mut self, ctx: &egui::Context) {
        if let Some(url) = self.yt_target().filter(|_| self.youtube.direct) {
            self.youtube.lookup(&url, ctx);
        } else {
            self.youtube.lookup(&self.video.input, ctx);
        }
    }

    fn yt_target(&self) -> Option<String> {
        self.youtube.selected().map(|v| v.url.clone())
    }

    fn start_youtube(&mut self, url: String) {
        if self.youtube.selected().is_some_and(|v| v.url == url && v.live) {
            if let Some(login)=crate::youtube_live::parse_login(&url) { self.add_streamer(login); }
            else { self.say_hint("Вставь ссылку на эфир в поле «Стримеры»."); }
            return;
        }
        let (title, duration) = self.youtube.selected().filter(|v| v.url == url && self.youtube.ready())
            .map(|v| (v.title.clone(), Some(v.length as f64)))
            .unwrap_or_else(|| (url.clone(), None));
        self.ask_recording(RecordingSource::YouTube(url), title, duration);
    }

    fn youtube_results(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        // под списком: ряд кнопок, строка пояснения и, если раскрыто «Чат на видео», ряд про чат на видео
        let h = ui.available_height() - (w::GAP_S + w::CTL_H + if self.yt_more { w::GAP_S + w::CTL_H } else { 0.0 });
        match self.youtube.show(ui, p, &self.store, h) {
            yt_preview::Action::Choose(url) => self.start_youtube(url),
            yt_preview::Action::Edit(c) => self.open_editor(Some(c), now),
            yt_preview::Action::None => {}
        }
        ui.horizontal(|ui| {
            if !self.youtube.direct && self.youtube.selected().is_some() {
                let target = self.yt_target();
                let label=if self.youtube.selected().is_some_and(|v|v.live) {"Следить за эфиром"} else {"Разобрать выбранный ролик…"};
                if w::button_dim(ui, p, label, Kind::Accent, target.is_some(), false).clicked() {
                    match target {
                        Some(url) => self.start_youtube(url),
                        None => self.say_hint("Сначала выбери ролик в списке."),
                    }
                }
            } else if self.youtube.direct && w::button(ui, p, "На YouTube", Kind::Soft).on_hover_text("Открыть ролик в браузере").clicked() {
                if let Some(url) = self.yt_target() { ui.ctx().open_url(egui::OpenUrl::new_tab(url)); }
            }
            if self.youtube.direct && (self.youtube.error.is_some() || self.youtube.selected().is_some_and(|v| v.live)) {
                if w::button(ui, p, "Обновить данные", Kind::Soft).clicked() {
                    self.refresh_video_preview(ui.ctx());
                }
            }
            w::help(ui, p, "Моменты ищутся по громкости: крики, смех, резкие звуки.\n\nЕсли на видео виден чат с Twitch, раскрой «Чат на видео», включи переключатель и покажи, где чат. Тогда моменты ищутся ещё и по скорости чата.\n\nПри первом обращении к YouTube программа один раз готовит всё нужное, это занимает до минуты.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, if self.yt_more { "Свернуть" } else { "Чат на видео" }, Kind::Soft).on_hover_text("Настройка для роликов, где на видео виден чат с Twitch").clicked() {
                    self.yt_more = !self.yt_more;
                }
            });
        });
        if !self.yt_more {
            return;
        }
        ui.horizontal(|ui| {
            w::label(ui, p, "На записи виден чат с Twitch", w::T_TEXT, false);
            let mut on = self.cfg(|c| c.yt_chat);
            if w::toggle(ui, p, &mut on).changed() {
                self.set_cfg(|c| c.yt_chat = on);
            }
            if w::button(ui, p, "Выделить чат", Kind::Soft).clicked() {
                match self.yt_target() {
                    None => self.say_hint("Сначала выбери ролик YouTube."),
                    Some(url) => {
                        self.say("Беру кадр из ролика…");
                        let tx = self.eng.tx.clone();
                        std::thread::spawn(move || {
                            let out = store::tmp_dir().join("yt_frame.jpg");
                            let _ = std::fs::create_dir_all(store::tmp_dir());
                            let r = extra::yt_info(&url).and_then(|i| extra::yt_frame(&url, (i.length / 3).clamp(5, 1800), &out));
                            let _ = tx.send(Event::YtFrame(r));
                        });
                    }
                }
            }
            let set = self.cfg(|c| c.yt_chat_rect.is_some());
            w::label(ui, p, if set { "область чата задана" } else { "область чата не задана" }, w::T_HINT, true);
        });
    }

    // ---------- настройки ----------

    fn tab_settings(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let bounds=ui.available_rect_before_wrap();
        let sidebar=bounds.width()>=1000. && bounds.height()>=410.;
        let mut pg=if self.page!=0 {PAGES.len()}else{match self.desk.settings {3=>4,4=>3,i=>i}};
        let mut changed=false;
        if sidebar {
            let rail=Rect::from_min_max(bounds.min,pos2(bounds.left()+196.,bounds.bottom()));
            let mut nav=ui.new_child(egui::UiBuilder::new().max_rect(rail).id_salt("settings-nav").layout(egui::Layout::top_down(egui::Align::Min)));
            nav.add_space(6.);
            w::title(&mut nav,p,"Настройки",w::T_TITLE);
            nav.add_space(12.);
            for (i,&label) in PAGES.iter().enumerate() {
                let (r,resp)=nav.allocate_exact_size(vec2(rail.width()-14.,40.),Sense::click());
                let selected=pg==i;
                let paint=nav.painter();
                let ink=if selected || resp.hovered(){p.text}else{p.muted};
                if (selected || resp.hovered()) && !w::light_action(&nav,p,&resp,12.){
                    let fill=if p.glass {p.text.gamma_multiply(if selected {0.09}else{0.04})}
                        else if selected {w::lerp(p.card,p.accent,0.13)}else{p.soft};
                    paint.rect_filled(r,10,fill);
                }
                if selected {
                    paint.rect_filled(Rect::from_center_size(r.left_center()+vec2(if p.glass {6.} else {2.},0.),vec2(3.,18.)),2,if p.glass{ink}else{p.accent});
                }
                if let Some(icon)=w::icon_for(label){
                    w::icon_hover_for(&nav,r.left_center()+vec2(23.,0.),icon,17.,ink,resp.id,resp.hovered());
                }
                paint.text(r.left_center()+vec2(42.,0.),Align2::LEFT_CENTER,label,w::fb(w::T_TEXT),ink);
                if resp.has_focus() && !resp.hovered(){paint.rect_stroke(r,10,Stroke::new(1.5,p.text),StrokeKind::Inside);}
                resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,resp.enabled(),selected,label));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !selected {pg=i;changed=true;}
            }
            nav.painter().line_segment([rail.right_top(),rail.right_bottom()],Stroke::new(1.,p.text.gamma_multiply(0.10)));
        } else {
            changed=w::seg_fit(ui,p,"pages",PAGES,&mut pg);
        }
        if changed {
            self.desk.settings=match pg {3=>4,4=>3,i=>i};
            self.page=0;
            self.page_t0=now;
        }
        let mut body=ui.available_rect_before_wrap();
        if sidebar {body.min.x+=216.;}
        let mut pane=ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("settings-body").layout(egui::Layout::top_down(egui::Align::Min)));
        let ui=&mut pane;
        if self.page == PAGE_LOG {
            // У журнала отдельная строка действий. В минимальном окне вместе
            // с навигацией эти кнопки занимали больше ширины всей карточки.
            ui.horizontal(|ui| {
                w::title(ui, p, "Журнал работы", w::T_HEAD);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::button(ui, p, "Скопировать журнал", Kind::Soft).on_hover_text("Весь журнал в буфер обмена, чтобы отправить его, когда что-то не работает").clicked() {
                        ui.ctx().copy_text(self.logs.join("\n"));
                        self.say_ok("Журнал скопирован".to_string());
                    }
                    if w::button(ui, p, "Проверить сеть", Kind::Soft).on_hover_text("Проверяет связь с серверами, с которых программа качает клипы, эфир, модель речи и фоновые видео. Результат появится в журнале примерно через полминуты").clicked() {
                        self.eng.log("Проверяю сеть, это займёт до минуты…");
                        self.eng.start(|e| {
                            for line in crate::nettest().lines() {
                                e.emit(Event::Log(line.to_string()));
                            }
                        });
                    }
                });
            });
        }
        ui.add_space(w::GAP_XS);
        let k = ((now - self.page_t0) / TRANS).clamp(0.0, 1.0) as f32;
        let e = w::ease_out(k);

        let rect = ui.available_rect_before_wrap();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("page", self.page)).layout(egui::Layout::top_down(egui::Align::Min)));
        if !crate::logo::CALM.load(std::sync::atomic::Ordering::Relaxed) {
            child.multiply_opacity(0.84 + 0.16*e);
        }
        match self.page {
            0 => self.page_settings(&mut child, p),
            _ => self.page_log(&mut child, p),
        }
        ui.allocate_rect(rect, Sense::hover());
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
    }

    fn page_settings(&mut self, ui: &mut Ui, p: &Pal) {

        let mut area = egui::ScrollArea::vertical().id_salt(("settings",self.desk.settings)).auto_shrink([false, false]);
        if let Some(y) = self.test_scroll.take() {
            area = area.vertical_scroll_offset(y);
        }
        area.show(ui, |ui| {
            ui.set_width((ui.available_width() - 8.0).clamp(280.,1060.));
            let mut cfg = self.cfg(|c| c.clone());
            let before = serde_json::to_string(&cfg).unwrap_or_default();
            let mut disconnect_twitch = false;
            let mut open_log = false;
            let color_row = |ui: &mut Ui, app: &mut App, cfg: &mut store::Config, title: &str, target: usize| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        w::form_label(ui, p, title, 141.0, false);
                        let cur = cfg.color(target).clone();
                        let mut pick: Option<String> = None;
                        // первый кружок – «как задумано темой»: у лого в праздничной теме это его родной цвет, иначе цвет акцента
                        // тема берётся та, что сейчас на экране: кружки должны совпадать с тем, что видит человек
                        let base = w::palette_with(&app.theme, &w::accent_ui::effective_hex(&app.theme, cfg), "");
                        // первый кружок ряда – цвет по умолчанию: у акцента это цвет темы, у лого – его родной цвет
                        // (в праздничной теме) или цвет акцента. Дальше все готовые цвета, кроме совпавшего с первым:
                        // два одинаковых кружка путали.
                        let (base_col, base_tip) = if target == 2 { (crate::logo::HELPER_YELLOW, "Родной жёлтый") } else if target == 1 { (base.logo, if base.festive { "Как в теме" } else { "Как акцент" }) } else { (w::palette(&app.theme).accent, "Цвет темы") };
                        let base_hex = w::to_hex(base_col);
                        let mut preset = cur.is_empty() || cur == base_hex;
                        if w::swatch(ui, p, base_col, preset, base_tip).clicked() {
                            pick = Some(String::new());
                        }
                        for (name, v) in w::ACCENTS.iter() {
                            let hx = format!("{v:06x}");
                            if hx == base_hex {
                                continue;
                            }
                            preset |= cur == hx;
                            if w::swatch(ui, p, w::parse_hex(&hx).unwrap(), cur == hx, name).clicked() {
                                pick = Some(hx);
                            }
                        }
                        let custom = if preset { None } else { w::parse_hex(&cur) };
                        if w::palette_swatch(ui, p, custom).clicked() {
                            app.palette_open = Some(target);
                        }
                        if let Some(v) = pick {
                            cfg.set_color(target, v);
                            app.pal = w::configured(&app.theme, cfg);
                            w::apply_style(ui.ctx(), &app.pal);
                        }
                    });
            };
            // блоки идут на экран в этом порядке: сначала то, что меняют чаще, оформление и обновления ниже
            let groups=[["clips","gpu","folder","find"],["live","twitch","",""],["look","font","fastik",""],["dependencies","update","",""],["neural","review","summary","extras"]];
            for sec in groups[self.desk.settings] {
            match sec {
            "look" => section(ui, p, "Оформление", |ui| {
                ui.vertical(|ui| {
                    let th = w::themes();
                    let (keys, names): (Vec<&str>, Vec<&str>) = th.iter().cloned().unzip();
                    let mut i = keys.iter().position(|k| *k == w::theme_picker_key(&self.theme)).unwrap_or(1);
                    if w::theme_picker(ui, p, "theme", &names, &mut i) {
                        self.theme = w::pick_theme(keys[i],&self.theme).into();
                        cfg.theme = self.theme.clone();
                        self.pal = w::configured(&self.theme, &cfg);
                        w::apply_style(ui.ctx(), &self.pal);
                    }
                });
                if matches!(self.theme.as_str(),"glass_light"|"glass_dark") {
                    ui.horizontal_wrapped(|ui| {
                        w::form_label(ui,p,"Вид стекла",140.,false);
                        let mut dark=usize::from(self.theme=="glass_dark");
                        if w::seg(ui,p,"glass_tone",&["Светлый","Тёмный"],&mut dark) {
                            self.theme=(if dark==0 {"glass_light"} else {"glass_dark"}).into();
                            cfg.theme=self.theme.clone();
                            self.pal=w::configured(&self.theme,&cfg);
                            w::apply_style(ui.ctx(),&self.pal);
                        }
                    });
                    if w::check(ui,p,&mut cfg.glass_opaque,"Уменьшить прозрачность").on_hover_text(
                        "Оставляет цвета темы, но отключает прозрачность, преломление и блики на кнопках. Видео не меняется."
                    ).changed() {
                        self.pal=w::configured(&self.theme,&cfg);
                        w::apply_style(ui.ctx(),&self.pal);
                    }
                }
                if w::accent_ui::settings(ui, p, &self.theme, &mut cfg) {
                    self.pal = w::configured(&self.theme, &cfg);
                    w::apply_style(ui.ctx(), &self.pal);
                }
            }),
            "font" => section(ui,p,"Шрифт",|ui| {
                w::ui_fonts::settings(ui,p,&mut cfg);
            }),
            "fastik" => section(ui, p, "Фастик", |ui| {
                crate::logo::preview(ui, p);
                color_row(ui, self, &mut cfg, "Цвет Фастика", 1);
                let row = |ui: &mut Ui, title: &str| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    w::form_label(ui, p, title, 141., false);
                    ui.spacing_mut().item_spacing.x = 16.;
                };
                ui.horizontal_wrapped(|ui| {
                    row(ui, "Поведение");
                    w::check(ui, p, &mut cfg.logo_calm, "Спокойный режим")
                        .on_hover_text("Отключить автоматические сценки, полёты, снег и реакции значков на наведение");
                    ui.add_enabled_ui(!cfg.logo_calm, |ui| {
                        w::check(ui,p,&mut cfg.logo_nudge,"Самолётик двигает курсор")
                            .on_hover_text("Если курсор долго стоит на месте, самолётик может сдвинуть его на несколько пикселей.");
                    });
                });
                if cfg.logo_calm {
                    w::label(ui, p, "Автоматические сценки на паузе. Предпросмотр доступен.", w::T_HINT, true);
                }
                ui.horizontal_wrapped(|ui| {
                    row(ui, "В свободное время");
                    let s = &mut cfg.scenes;
                    w::check(ui,p,&mut s.phone,"Телефон");
                    w::check(ui,p,&mut s.movie,"Кино");
                    w::check(ui,p,&mut s.book,"Книга");
                    w::check(ui,p,&mut s.tea,"Чай");
                    w::check(ui,p,&mut s.ball,"Мяч");
                });
                ui.horizontal_wrapped(|ui| {
                    row(ui, "Во время работы");
                    w::check(ui,p,&mut cfg.scenes.code,"Кодить при обработке");
                    w::check(ui,p,&mut cfg.scenes.clap,"Хлопушка при новом клипе");
                });
                if cfg.scenes.phone || cfg.scenes.movie {
                    ui.horizontal_wrapped(|ui| {
                        row(ui, "Телефон и кино");
                        let mut duration = usize::from(cfg.scenes.short);
                        if w::seg(ui,p,"scene_duration",&["Надолго","Коротко"], &mut duration) {
                            cfg.scenes.short = duration == 1;
                        }
                        w::label(ui,p,if cfg.scenes.short { "18–21 с" } else { "Телефон до 5 мин, кино до 10 мин" }, w::T_HINT,true);
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    row(ui, "Помощник");
                    w::toggle(ui,p,&mut cfg.scenes.helper).on_hover_text("Показывать помощника в сценках");
                });
                if cfg.scenes.helper {
                    color_row(ui, self, &mut cfg, "Цвет помощника", 2);
                    ui.horizontal(|ui| {
                        row(ui, "Глаза помощника");
                        if w::seg(ui, p, "helper_eyes", &["Авто", "Чёрные", "Белые"], &mut cfg.helper_eyes) {
                            self.pal = w::configured(&self.theme, &cfg);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        row(ui, "Занятия");
                        let s = &mut cfg.scenes;
                        if s.phone { w::check(ui,p,&mut s.share,"Смотреть вместе"); }
                        w::check(ui,p,&mut s.tuck,"Укрывать одеялом");
                        w::check(ui,p,&mut s.peek,"Выглядывать");
                        w::check(ui,p,&mut s.sweep,"Подметать");
                    });
                }
                w::label(ui,p,"Вместе с помощником",w::T_HEAD,false);
                if !cfg.scenes.helper {
                    w::label(ui,p,"Включи помощника, чтобы показать совместные сценки.",w::T_HINT,true);
                }
                crate::logo::job_scenes::settings(ui,p,&mut cfg.scenes,&crate::logo::job_scenes::TOGETHER);
                self.pal.scenes = cfg.scenes;
                crate::logo::NUDGE_ON.store(cfg.logo_nudge, std::sync::atomic::Ordering::Relaxed);
                crate::logo::CALM.store(cfg.logo_calm, std::sync::atomic::Ordering::Relaxed);
            }),
            "dependencies" => section(ui, p, "Инструменты и модели", |ui| {
                if self.components.show(ui,p) {
                    self.editor.semantic_probe.retry();
                    crate::upscale::refresh_capability();
                }
            }),
            "neural" => section(ui,p,"Нейросети",|ui| {
                ui.horizontal_wrapped(|ui|{
                    w::toggle(ui,p,&mut cfg.neural_enabled);
                    w::title(ui,p,"Использовать нейросети",w::T_TEXT);
                });
                if cfg.neural_enabled {
                    ui.horizontal_wrapped(|ui|{
                        w::label(ui,p,"Вебка, размытие и оценка",w::T_TEXT,false);
                        let mut device=usize::from(cfg.neural_cpu);
                        let selector=ui.scope(|ui|w::seg_fit(ui,p,"neural_device",&["GPU","CPU"],&mut device));
                        if selector.inner {cfg.neural_cpu=device==1;}
                        selector.response.on_hover_text("GPU — видеокарта. CPU — центральный процессор. Если видеокарта недоступна, анализ продолжится на CPU.");
                        if !cfg.neural_cpu {
                            let note=if !cfg.gpu_encode {"Сейчас CPU · ускорение отключено в разделе «Сохранение»"}
                            else if !store::models_dir().join("ultraface-rfb640-8f4c6592.onnx").is_file() {"Вебка на CPU · для GPU установи UltraFace"}
                            else if crate::camfind::gpu_fallback() {"Последний поиск вебки перешёл на CPU"}
                            else {"При сбое GPU анализ продолжится на CPU"};
                            w::label(ui,p,note,w::T_HINT,true);
                        }
                    });
                }
                store::set_neural(cfg.neural_enabled,cfg.neural_cpu);
                w::wrap(ui,p,"При первом включении модели устанавливаются в фоне. Удалённые модели сами не вернутся.",w::T_HINT,true);
            }),
            "review" => section(ui,p,"Оценка клипов",|ui|self.review_settings(ui,p,&mut cfg)),
            "summary" => {
                section(ui,p,"Место на диске",|ui| self.components.model_summary(ui,p));
                section(ui,p,"Модели FastClipper",|ui|self.components.models_ui(ui,p));
            },
            "extras" => section(ui,p,"Отдельные компоненты",|ui| {
                w::wrap(ui,p,"SeetaFace v1.0 · 1,2 МБ · поиск вебки на CPU. Встроена в программу. Общие модели Ollama и сторонние инструменты не входят в расчёт и удаление.",w::T_HINT,true);
                if !cfg.neural_enabled {
                    w::wrap(ui,p,"BGE-M3 · ≈ 1,2 ГБ · поиск по смыслу через Ollama. Real-ESRGAN AnimeVideo v3 ×2 · улучшение видео через Vulkan. Проверка отключена.",w::T_HINT,true);
                    return;
                }
                if self.settings_anchor == Some(SettingsAnchor::SubtitleSearch) {
                    self.settings_anchor=None;
                    ui.scroll_to_cursor(Some(egui::Align::Center));
                }
                w::title(ui,p,"Поиск по смыслу · BGE-M3 · ≈ 1,2 ГБ · Ollama",w::T_TEXT);
                let semantic=self.editor.semantic_probe.poll(ui.ctx(),true);
                if matches!(semantic,Some(crate::edit::clip_review::SemanticAvailability::Offline)) {
                    w::setup_hyperlink(ui,p,"Установить Ollama","https://ollama.com/download/windows");
                }
                let message=match semantic {
                    Some(crate::edit::clip_review::SemanticAvailability::Ready) => "Ollama и модель bge-m3 готовы. Поиск работает на этом компьютере.",
                    Some(status) => status.reason().unwrap_or("Проверяю Ollama и модель bge-m3."),
                    None => "Проверяю Ollama и модель bge-m3.",
                };
                w::wrap(ui,p,message,w::T_HINT,true);
                w::label(ui,p,"Поиск по словам доступен без модели.",w::T_HINT,true);
                ui.horizontal_wrapped(|ui| {
                    if semantic.is_some_and(|s|s.offers_install()) {
                        w::setup_hyperlink(ui,p,"Страница bge-m3",crate::edit::clip_review::BGE_SETUP);
                        if w::setup_link(ui,p,"Скопировать команду установки модели").clicked() {
                            ui.ctx().copy_text("ollama pull bge-m3".into());
                        }
                    }
                    if semantic.is_some_and(|s|s.reason().is_some())
                        && w::setup_link(ui,p,"Проверить снова").clicked() {
                        self.editor.semantic_probe.retry();
                        ui.ctx().request_repaint();
                    }
                });
                ui.add_space(w::GAP_S);
                if self.settings_anchor == Some(SettingsAnchor::Upscale) {
                    self.settings_anchor=None;
                    ui.scroll_to_cursor(Some(egui::Align::Center));
                }
                w::title(ui,p,"Чётче нейросетью · Real-ESRGAN AnimeVideo v3 ×2 · Vulkan",w::T_TEXT);
                let upscale=crate::upscale::capability_status(ui.ctx());
                if upscale.state==crate::upscale::Availability::Ready {
                    let bytes=crate::upscale::exe().and_then(|path|{
                        let dir=path.parent()?.join("models");
                        Some(dir.join("realesr-animevideov3-x2.bin").metadata().ok()?.len()
                            +dir.join("realesr-animevideov3-x2.param").metadata().ok()?.len())
                    });
                    if let Some(size)=bytes {w::label(ui,p,format!("Веса модели · {:.2} МБ",size as f64/1e6),w::T_HINT,true);}
                }
                let message=if upscale.offers_install() {
                    "Скачай архив для Windows и распакуй его по пути установки. Файл .exe и папка models должны лежать рядом. Затем нажми «Проверить снова»."
                } else if let Some(reason)=upscale.state.reason() { reason }
                else { "Real-ESRGAN и Vulkan готовы." };
                w::wrap(ui,p,message,w::T_HINT,true);
                w::label(ui,p,"Обычный экспорт работает без модели.",w::T_HINT,true);
                ui.horizontal_wrapped(|ui| {
                    use crate::upscale::Availability;
                    if upscale.offers_install() {
                        w::setup_hyperlink(ui,p,"Скачать Real-ESRGAN для Windows",crate::upscale::SETUP_URL);
                        if w::setup_link(ui,p,"Скопировать путь установки").clicked() {
                            ui.ctx().copy_text(crate::upscale::dir().to_string_lossy().into_owned());
                        }
                    } else if upscale.state==Availability::NoDevice {
                        w::setup_hyperlink(ui,p,"О Vulkan",crate::upscale::DRIVER_URL);
                    }
                    if matches!(upscale.state, Availability::Missing | Availability::NoDevice | Availability::Unknown | Availability::Ready)
                        && w::setup_link(ui,p,"Проверить снова").clicked() {
                        crate::upscale::refresh_capability();
                        ui.ctx().request_repaint();
                    }
                });
            }),
            "update" => section(ui, p, "Обновления", |ui| {
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, &format!("Версия {}", crate::update::VERSION), 140.0, false);
                    if self.update.is_none() && ui.available_width() >= 540.0 {
                        w::label(ui, p, "Проверяем обновления при запуске.", w::T_HINT, true);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.update_action(ui, p, 0.0);
                    });
                });
                ui.add_space(w::GAP_S);
                w::check(ui, p, &mut cfg.direct_update, "Обновляться прямо из программы, без браузера").on_hover_text("Программа сама скачает новую версию с GitHub, сверит контрольную сумму и поставит на место старой. Антивирус может принять такую замену за подозрительную и удалить программу, поэтому по умолчанию выключено");
            }),
            "folder" => section(ui, p, "Папки на диске", |ui| {

                {
                    let v = cfg.out_dir.clone();
                    let (mut pick, mut open) = (false, false);
                    w::path_row(ui, p, &v, |ui| {
                        open = w::button(ui, p, "Открыть папку", Kind::Soft).clicked();
                        pick = w::button(ui, p, "Выбрать", Kind::Soft).on_hover_text("В выбранном месте появится папка «FastClipper». Уже сохранённые клипы останутся на старом месте.").clicked();
                    });
                    if pick {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&v).pick_folder() {
                            let root = store::root_in(&d);
                            cfg.out_dir = root.to_string_lossy().to_string();
                            cfg.edited_dir = String::new();
                            std::thread::spawn(move || {
                                if std::fs::create_dir_all(&root).is_ok() {
                                    store::mark_own(&root);
                                }
                                for c in store::MEDIA_DIRS.iter().chain(store::CATEGORIES) {
                                    let _ = std::fs::create_dir_all(root.join(c));
                                }
                            });
                        }
                    }
                    if open {
                        let _ = std::fs::create_dir_all(&v);
                        open_path(&v);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    w::label(ui, p, "Открыть сразу:", w::T_HINT, true);
                    for c in store::MEDIA_DIRS {
                        let d = if *c == "Отредактированные" { cfg.edited_root() } else { std::path::Path::new(&cfg.out_dir).join(c) };
                        if w::button(ui, p, if *c=="Отредактированные"{"Готовые"}else{*c}, Kind::Soft).clicked() {
                            let _ = std::fs::create_dir_all(&d);
                            open_path(&d.to_string_lossy());
                        }
                    }
                });
            }),
            "clips" => section(ui, p, "Формат и сохранение", |ui| {
                egui::Grid::new("clipopts").num_columns(2).spacing([w::GAP_L, w::GAP_S]).show(ui, |ui| {
                    w::form_label(ui, p, "Формат", w::FORM_LABEL, false);
                    let mut i = ["vertical", "horizontal", "both"].iter().position(|k| *k == cfg.format).unwrap_or(0);
                    if w::seg(ui, p, "fmt", &["9:16", "16:9", "Оба"], &mut i) {
                        cfg.format = ["vertical", "horizontal", "both"][i].into();
                    }
                    ui.end_row();
                    w::form_label(ui, p, "Вертикаль", w::FORM_LABEL, false);
                    let mut i = if cfg.vertical_mode == "fill" { 0 } else { 1 };
                    if w::seg(ui, p, "vmode", &["На весь экран", "С размытым фоном"], &mut i) {
                        cfg.vertical_mode = if i == 0 { "fill".into() } else { "fit".into() };
                    }
                    ui.end_row();
                    w::form_label(ui, p, "Качество видео", w::FORM_LABEL, false);
                    // 1440 берётся, только если стример сам ведёт эфир в 2K; иначе программа возьмёт лучшее, что есть
                    let q = [480, 720, 1080, 1440];
                    let mut i = q.iter().position(|x| *x == cfg.quality).unwrap_or(2);
                    if w::seg(ui, p, "qual", &["480", "720", "1080", "2K"], &mut i) {
                        cfg.quality = q[i];
                    }
                    ui.end_row();
                    w::form_label(ui, p, "Называть клипы по речи", w::FORM_LABEL, false);
                    ui.horizontal(|ui| {
                        w::toggle(ui, p, &mut cfg.speech_title);
                        let (fast, acc) = (crate::subs::have_model("Быстро"), crate::subs::have_model("Точнее"));
                        let note = if fast && acc {
                            "Сначала появится черновое название, затем точная модель уточнит его."
                        } else if acc {
                            "Название подберёт точная модель."
                        } else if fast {
                            "из того, что сказано в клипе · быстрая модель"
                        } else {
                            "Установи модель речи в «Настройки → Нейросети»."
                        };
                        w::wrap(ui, p, note, w::T_HINT, true);
                    });
                    ui.end_row();
                });
            }),
            "gpu" => section(ui,p,"Ускорение и совместимость",|ui| {
                    let focus_gpu=self.settings_anchor==Some(SettingsAnchor::Gpu);
                    if focus_gpu {
                        self.settings_anchor=None;
                        ui.scroll_to_cursor(Some(egui::Align::Center));
                    }
                    ui.horizontal_wrapped(|ui| {
                        let gpu=w::toggle(ui, p, &mut cfg.gpu_encode);
                        if focus_gpu { gpu.request_focus(); }
                        gpu.on_hover_text("Ускорение нужно для аппаратного кодировщика. Для авторазмытия программа отдельно сравнивает CPU и GPU.");
                        w::title(ui,p,"Ускорять обработку на видеокарте",w::T_TEXT);
                    });
                        crate::ff::GPU_ON.store(cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
                        let note = if !cfg.gpu_encode { "Обработка на процессоре".to_string() } else { match crate::ff::gpu_known() {
                            Some(Some(e)) => format!("Доступен кодировщик · {}", crate::ff::gpu_name(e)),
                            Some(None) => {
                                crate::ff::editor_gpu_notice().unwrap_or_else(||"Экспорт на процессоре.".into())
                            }
                            None => "Проверяю кодировщик…".to_string(),
                        }};
                    w::wrap(ui,p,note,w::T_HINT,true);
                    ui.add_space(w::GAP_S);
                    w::title(ui,p,"Совместимый FFmpeg",w::T_TEXT);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            let disabled=(!cfg.gpu_encode).then_some(("Сначала включи ускорение на видеокарте. При отключённом ускорении выбирается CPU.","К переключателю"));
                            let (pick,help)=w::feature_button_help(ui,p,"Выбрать FFmpeg…",Kind::Soft,disabled);
                            if help { self.settings_anchor=Some(SettingsAnchor::Gpu); ui.ctx().request_repaint(); }
                            let pick=if cfg.gpu_encode {
                                pick.on_hover_text("Выбирай только доверенную копию ffmpeg.exe. Она будет проверена перед NVENC-экспортом; основной FFmpeg не заменится.").clicked()
                            } else { false };
                            if pick && cfg.gpu_encode
                                && let Some(file)=rfd::FileDialog::new().set_title("Совместимый FFmpeg для экспорта")
                                    .add_filter("FFmpeg", &["exe"]).pick_file()
                            {
                                if crate::ff::valid_export_ffmpeg_path(&file) {
                                    cfg.export_ffmpeg=file.to_string_lossy().into_owned();
                                    crate::ff::set_export_ffmpeg_path(&cfg.export_ffmpeg);
                                } else {
                                    self.say_err("Нужен исполняемый файл FFmpeg на локальном диске.");
                                }
                            }
                            if !cfg.export_ffmpeg.is_empty() && w::button(ui,p,"Сбросить",Kind::Soft).clicked() {
                                cfg.export_ffmpeg.clear();
                                crate::ff::set_export_ffmpeg_path("");
                            }
                        });
                        w::setup_hyperlink(ui,p,"Где скачать FFmpeg","https://ffmpeg.org/download.html#build-windows")
                            .on_hover_text("Список поставщиков сборок Windows. Ссылка не устанавливает программу.");
                        if !crate::ff::gpu_why().is_empty() {
                            w::setup_hyperlink(ui,p,"Драйверы NVIDIA","https://www.nvidia.com/en-us/drivers/")
                                .on_hover_text("Открыть официальный выбор драйвера. Обновлять его для экспорта на CPU не нужно.");
                        }
                        if cfg.export_ffmpeg.is_empty() {
                            w::wrap(ui,p,"Обычно не нужно. Если текущий FFmpeg требует более новый драйвер, можно выбрать совместимую сборку только для экспорта.",w::T_HINT,true);
                        } else {
                            let name=std::path::Path::new(&cfg.export_ffmpeg).file_name().and_then(|v|v.to_str()).unwrap_or("FFmpeg");
                            w::wrap(ui,p,&format!("Выбран {name}. NVENC проверится при экспорте."),w::T_HINT,true);
                        }
                    });
            }),
            "live" => section(ui, p, "Клипы во время эфира", |ui| {
                w::check(ui,p,&mut cfg.shared_live,"Общие настройки эфира для всех стримеров");
                w::wrap(ui,p,if cfg.shared_live {
                    "У всех стримеров одни настройки. Сними галочку, чтобы вернуть личные настройки."
                } else {
                    "Эти параметры действуют по умолчанию. Изменить их для одного стримера можно при добавлении или через шестерёнку на его карточке."
                },w::T_HINT,true);
                ui.add_space(w::GAP_S);
                live_options::controls(ui,p,&mut cfg.live);
            }),
            "find" => section(ui, p, "Записи и ролики", |ui| {
                egui::Grid::new("findopts").num_columns(2).spacing([w::GAP_L, w::GAP_S]).show(ui, |ui| {
                    w::form_label(ui, p, "Секунд до момента", w::FORM_LABEL, false);
                    w::slider_u32(ui, &mut cfg.pre, 3, 60, " с");
                    ui.end_row();
                    w::form_label(ui, p, "Секунд после момента", w::FORM_LABEL, false);
                    w::slider_u32(ui, &mut cfg.post, 3, 30, " с");
                    ui.end_row();
                    w::form_label(ui, p, "Учитывать контекст", w::FORM_LABEL, false);
                    w::check(ui, p, &mut cfg.context, "От начала фразы до конца реакции").on_hover_text("Работает в записях стримов, YouTube и фильмах. Начало сдвигается назад до паузы в речи, конец — вперёд до тишины, каждое не больше чем на 8 секунд.");
                    ui.end_row();
                    w::form_label(ui, p, "Чувствительность поиска", w::FORM_LABEL, false);
                    ui.horizontal(|ui| {
                        w::label(ui, p, "меньше", w::T_HINT, true);
                        crate::w::number(ui,egui::Slider::new(&mut cfg.sensitivity, 1..=5).show_value(false)).on_hover_text("Меньше: только самые явные моменты. Больше: ловить и слабые, клипов будет больше");
                        w::label(ui, p, "больше", w::T_HINT, true);
                    });
                    ui.end_row();
                    w::form_label(ui, p, "Минимальная оценка", w::FORM_LABEL, false);
                    ui.horizontal(|ui| { w::slider_u32(ui, &mut cfg.min_score, 0, 90, ""); w::help(ui,p,"С оценкой 45 останутся моменты от 45 баллов из 100. Укажи 0, чтобы снять ограничение."); });
                    ui.end_row();
                    w::form_label(ui, p, "Максимум клипов из записи", w::FORM_LABEL, false);
                    w::slider_u32(ui, &mut cfg.vod_top, 3, 100, "");
                    ui.end_row();
                    w::form_label(ui, p, "Учитывать чат и эмоции 7TV", w::FORM_LABEL, false);
                    w::toggle(ui, p, &mut cfg.use_chat);
                    ui.end_row();
                    w::form_label(ui, p, "Учитывать громкость", w::FORM_LABEL, false);
                    w::toggle(ui, p, &mut cfg.use_audio);
                    ui.end_row();
                });
            }),
            "twitch" => section(ui, p, "Аккаунт Twitch", |ui| {
                if cfg.token.is_empty() && cfg.twitch_connect_available() {
                    w::label(ui, p, "Для сохранения клипов на компьютере подключать Twitch не нужно.", w::T_HINT, true);
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for line in [
                            "Если подключить аккаунт, момент из эфира сразу становится клипом и на Twitch. Для этого нужен токен:",
                            "1.  Нажми «Где взять токен»: откроется сайт, где его выдают.",
                            "2.  Выбери там Custom Scope Token, включи только clips:edit и нажми Generate Token.",
                            "3.  Войди в свой Twitch и скопируй строку Access Token.",
                            "4.  Вернись сюда, нажми «Вставить», потом «Подключить».",
                        ] {
                            w::wrap(ui, p, line, w::T_TEXT, false);
                        }
                    });
                    ui.horizontal(|ui| {
                        if w::button(ui, p, "Где взять токен", Kind::Soft).on_hover_text(TOKEN_SITE).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(TOKEN_SITE));
                        }
                        w::wrap(ui, p, "Токен даёт право только создавать клипы. Пароль от аккаунта программе не нужен.", w::T_HINT, true);
                    });
                    {
                        let (mut paste, mut on) = (false, false);
                        w::secret_row(ui, p, &mut self.token_input, "вставь токен с правом clips:edit", |ui| {
                            on = ui.add_enabled_ui(!self.token_checking, |ui| w::button(ui, p, "Подключить", Kind::Accent)).inner.clicked();
                            paste = w::button(ui, p, "Вставить", Kind::Soft).on_hover_text("Вставить токен из буфера обмена").clicked();
                        });
                        if paste {
                            match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                                Ok(t) => self.token_input = t.trim().to_string(),
                                Err(_) => self.token_state = ("В буфере обмена нет текста.".into(), false),
                            }
                        }
                        if on {
                            let raw = self.token_input.trim().to_string();
                            if raw.is_empty() {
                                self.token_state = ("Вставь токен в поле выше.".into(), false);
                            } else {
                                self.token_checking = true;
                                self.token_state = ("Проверяю токен…".into(), false);
                                let tx = self.eng.tx.clone();
                                std::thread::spawn(move || {
                                    let _ = tx.send(Event::Token(twitch::validate_token(&raw)));
                                });
                            }
                        }
                    }
                } else if !cfg.token.is_empty() && w::button(ui, p, "Отключить Twitch", Kind::Soft).clicked() {
                    disconnect_twitch = true;
                }
                ui.label(egui::RichText::new(&self.token_state.0).font(w::f(w::T_HINT)).color(if self.token_state.1 { p.ok } else { p.muted }));
                if !cfg.token.is_empty() {
                    ui.horizontal(|ui| {
                        w::form_label(ui, p, "Создавать клип на Twitch с моего аккаунта", 300.0, false);
                        w::toggle(ui, p, &mut cfg.twitch_clips);
                    });
                }
            }),
            _ => {}
            }
            }
            if self.desk.settings==3 {
            // журнал работы открывается отсюда: в нём видно, что найдено, что сохранено и что не получилось
            ui.add_space(w::GAP_S);
            ui.horizontal(|ui| {
                if w::button(ui, p, "Журнал работы", Kind::Soft).clicked() {
                    open_log = true;
                }
                w::label(ui, p, "Что программа нашла, сохранила и что у неё не получилось.", w::T_HINT, true);
            });
            ui.add_space(w::GAP_S);
            // удаление программы: в самом низу, чтобы не нажать случайно
            section(ui, p, "Удаление программы", |ui| {
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Удалить FastClipper", Kind::Danger).clicked() {
                        self.confirm_uninstall = Some([true, true, false]);
                    }
                    w::wrap(ui, p, "Можно удалить настройки, проверенные модели и записи клипов по отдельности. Личные и общие файлы сохранятся.", w::T_HINT, true);
                });
            });
            ui.add_space(w::GAP_S);
            }
            if open_log {
                self.page = PAGE_LOG;
                self.page_t0 = self.now();
            }
            if serde_json::to_string(&cfg).unwrap_or_default() != before {
                let mut s = self.store.lock().unwrap();
                let streamers = s.cfg.streamers.clone();
                if crate::review::enabled(&s.cfg) && !crate::review::enabled(&cfg) {self.eng.reviews.cancel();}
                if s.cfg.neural_enabled && !cfg.neural_enabled { self.model_check.cancel(); }
                s.cfg = cfg;
                s.cfg.streamers = streamers;
                s.save();
            }
            if disconnect_twitch {
                let saved = self.store.lock().unwrap().disconnect_twitch();
                self.token_state = match saved {
                    Ok(()) => {
                        self.token_input.clear();
                        ("Аккаунт отключён.".into(), false)
                    }
                    Err(err) => (format!("Аккаунт не отключён. {}", store::disk_hint(&err)), false),
                };
            }
        });
    }

    fn page_log(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Скопировать диагностику", Kind::Soft)
                .on_hover_text("Последние 180 записей, включая прошлые запуски. Без названий клипов, путей и ссылок.").clicked() {
                match crate::diagnostics::recent() {
                    Ok(text) if !text.is_empty() => {
                        ui.ctx().copy_text(text);
                        self.say_ok("Диагностика скопирована".to_string());
                    }
                    _ => self.say_err("Не удалось прочитать файл диагностики"),
                }
            }
            let hint = if crate::diagnostics::failed() { "Часть диагностики не записалась. Проверь свободное место и доступ к папке." }
                else { "Этапы сохранения клипа остаются в журнале после перезапуска." };
            w::label(ui, p, hint, w::T_TEXT, true);
        });
        egui::Frame::new().fill(p.field).corner_radius(12).inner_margin(10).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if self.logs.is_empty() {
                    w::label(ui, p, "Здесь появятся сообщения о работе: что найдено, что сохранено, что не получилось.", w::T_TEXT, true);
                }
                for l in &self.logs {
                    ui.add(egui::Label::new(egui::RichText::new(l).monospace().color(p.text)).wrap());
                }
            });
        });
    }
}

/// Строка, которая помещается в ширину: лишнее сворачивается в многоточие в конце или в середине (для путей).
pub(crate) fn fit_text(pnt: &egui::Painter, text: &str, font: egui::FontId, max_w: f32, middle: bool) -> String {
    let wd = |s: &str| pnt.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if wd(text) <= max_w {
        return text.to_string();
    }
    let ch: Vec<char> = text.chars().collect();
    let mut keep = ch.len();
    while keep > 4 {
        keep -= (keep / 12).max(1);
        let s: String = if middle {
            let a = keep / 2;
            ch[..a].iter().chain(['…'].iter()).chain(ch[ch.len() - (keep - a)..].iter()).collect()
        } else {
            ch[..keep].iter().chain(['…'].iter()).collect()
        };
        if wd(&s) <= max_w {
            return s;
        }
    }
    "…".into()
}

// Preserve the width of the table rather than permanently spending 300 logical
// pixels on channels when the viewport is narrow or highly zoomed.
fn streamers_use_overlay(width: f32) -> bool {
    width < 300.0 + 620.0 + 32.0 + 2.0 * w::GAP_L
}

#[test]
fn channels_move_to_overlay_before_squeezing_the_tables() {
    assert!(streamers_use_overlay(675.0));
    assert!(streamers_use_overlay(900.0));
    assert!(!streamers_use_overlay(1100.0));
}

fn section(ui: &mut Ui, p: &Pal, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(w::GAP_S);
    ui.label(egui::RichText::new(title).font(w::fb(w::T_HEAD)).color(p.text));
    w::glass_group(ui,p,w::section_frame(p),|ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
    ui.add_space(w::GAP_XS);
}

/// Выбирает строку и возвращает true при двойном щелчке по ней.
fn simple_table(ui: &mut Ui, p: &Pal, id: &str, cols: &[(&str, f32)], rows: &[Vec<String>], ids: &[String], sel: &mut Option<String>, h: f32, empty: &str) -> bool {
    let mut activated = false;
    let full = ui.available_width();
    let fixed: f32 = cols.iter().map(|c| c.1).sum();
    let flex = (full - fixed - 24.0).max(120.0);
    let cw = |c: &(&str, f32)| if c.1 == 0.0 { flex } else { c.1 };
    let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(100.0)), Sense::hover());
    if !p.glass || p.glass_opaque { ui.painter().rect_filled(outer, CornerRadius::same(12), p.field); }
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(outer.shrink(6.0)).layout(egui::Layout::top_down(egui::Align::Min)));
    if rows.is_empty() {
        w::empty(&mut inner,p,if id=="vods" {'\u{e792}'}else{'\u{e2f2}'},empty,"");
        return false;
    }
    let (hr, _) = inner.allocate_exact_size(vec2(outer.width() - 12.0, 32.0), Sense::hover());
    if p.glass && !p.glass_opaque {w::paint_control_surface(inner.painter(),hr,p,10);}else{inner.painter().rect_filled(hr, CornerRadius::same(8), p.soft);}
    let mut x = hr.left() + 10.0;
    for c in cols {
        inner.painter().text(pos2(x + 4.0, hr.center().y), Align2::LEFT_CENTER, c.0, w::fb(w::T_HINT), p.muted);
        x += cw(c);
    }
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show_rows(&mut inner, 38.0, rows.len(), |ui, range| {
        for i in range {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            let on = sel.as_deref() == Some(ids[i].as_str());
            let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
            let st = ui.ctx().animate_bool_with_time(resp.id.with("s"), on, 0.15);
            let base = if i % 2 == 1 { p.stripe } else { p.field };
            ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), w::lerp(w::lerp(base, p.soft_hover, hov * 0.8), p.sel, st));
            let mut x = r.left() + 10.0;
            for (k, c) in cols.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(x, r.top()), vec2(cw(c) - 8.0, r.height()));
                let raw = &rows[i][k];
                let text = fit_text(ui.painter(), raw, w::f(w::T_TEXT), cell.width()-4.0, false);
                if text != *raw && ui.rect_contains_pointer(cell) {
                    resp.clone().on_hover_text(raw);
                }
                let g = ui.painter().layout_no_wrap(text, w::f(w::T_TEXT), p.text);
                ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).galley(pos2(cell.left() + 4.0, cell.center().y - g.size().y / 2.0), g, p.text);
                x += cw(c);
            }
            if resp.clicked() {
                activated = on && resp.double_clicked();
                *sel = Some(ids[i].clone());
            }
        }
    });
    activated
}

pub use crate::logo::logo;

fn slice_summary(duration: Option<f64>, seconds: u32) -> String {
    let part = fmt_len(f64::from(seconds));
    let Some(duration) = duration else {
        return format!("Части по {part} с начала до конца. Последняя может быть короче.");
    };
    let count = crate::engine::slice_count(duration, seconds);
    let tail = duration - count.saturating_sub(1) as f64 * f64::from(seconds);
    let length = |n: f64| if n < 0.1 {
        "меньше 0,1 с".to_string()
    } else if n < 1.0 {
        format!("{:.2} с", n).replace('.', ",")
    } else {
        fmt_len(n)
    };
    if count <= 1 {
        format!("Одна часть · {}", length(tail))
    } else if (tail - f64::from(seconds)).abs() <= 1.0 / 30.0 {
        format!("{count} × {part}")
    } else {
        format!("{} × {part} и последняя часть {}", count - 1, length(tail))
    }
}

#[derive(Default)]
pub(crate) struct RemovedFiles {
    deleted: usize,
    kept: usize,
    failed: usize,
    first_error: Option<std::io::Error>,
}
impl RemovedFiles {
    fn error(&mut self, err: std::io::Error) {
        self.failed += 1;
        if self.first_error.is_none() { self.first_error = Some(err); }
    }
    fn merge(&mut self, other: Self) {
        self.deleted += other.deleted;
        self.kept += other.kept;
        self.failed += other.failed;
        if self.first_error.is_none() { self.first_error = other.first_error; }
    }
}

/// Shared paths are kept even when both rows are selected: another row
/// can remain live after a partial failure of its own.
fn shared_catalog_media(clips: &[Clip]) -> HashSet<std::path::PathBuf> {
    let mut owners = std::collections::HashMap::<std::path::PathBuf, Option<&str>>::new();
    for clip in clips {
        let mut reference = |path: &str| {
            let key = store::path_key(Path::new(path));
            let owner = owners.entry(key).or_insert(Some(clip.id.as_str()));
            if *owner != Some(clip.id.as_str()) { *owner = None; }
        };
        for path in clip.media_references() { reference(path); }
        for asset in clip.owned_media() { reference(&asset.path); }
    }
    owners.into_iter().filter_map(|(path, owner)| owner.is_none().then_some(path)).collect()
}

fn remove_requested_media(
    clips: &[Clip],
    requested: &HashSet<String>,
    keep: &HashSet<std::path::PathBuf>,
    mut remove: impl FnMut(&Path) -> std::io::Result<()>,
) -> (HashSet<String>, RemovedFiles) {
    let shared = shared_catalog_media(clips);
    let mut ready = requested.clone();
    let mut total = RemovedFiles::default();
    for clip in clips.iter().filter(|c| requested.contains(&c.id)) {
        let result = remove_clip_files_with(clip, |path| {
            let key = store::path_key(Path::new(path));
            keep.contains(&key) || shared.contains(&key)
        }, &mut remove);
        if result.failed != 0 { ready.remove(&clip.id); }
        total.merge(result);
    }
    (ready, total)
}

pub(crate) fn remove_clip_files(c: &Clip, keep: impl Fn(&str) -> bool) -> RemovedFiles {
    remove_clip_files_with(c, keep, |path| std::fs::remove_file(path))
}

fn remove_clip_files_with(
    c: &Clip,
    keep: impl Fn(&str) -> bool,
    mut remove: impl FnMut(&Path) -> std::io::Result<()>,
) -> RemovedFiles {
    let owned = c.owned_media();
    let paths = owned.iter().map(|asset| store::path_key(Path::new(&asset.path))).collect::<HashSet<_>>();
    let mut result = RemovedFiles::default();
    let original = c.rest.get("source_path").and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty()).map(|s| store::path_key(Path::new(s)));
    for path in c.files.iter().map(Path::new).filter(|path| path.is_file()) {
        if !paths.contains(&store::path_key(path)) { result.kept += 1; }
    }
    for asset in owned {
        let path = Path::new(&asset.path);
        let key = store::path_key(path);
        if c.is_full_recording() || keep(&asset.path) || original.as_ref() == Some(&key) {
            result.kept += usize::from(path.is_file());
            continue;
        }
        match asset.still_owned() {
            Ok(true) => match remove(path) {
                Ok(()) => result.deleted += 1,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
                Err(err) => result.error(err),
            },
            Ok(false) => result.kept += usize::from(path.is_file()),
            Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => result.kept += 1,
            Err(err) => result.error(err),
        }
    }
    result
}

#[test]
fn clip_removal_keeps_failed_rows_for_retry_without_losing_shared_files() {
    let tmp = crate::live::SessionDir::new("clip-partial-delete").unwrap();
    let mk = |name| {
        let p = tmp.0.join(name);
        std::fs::write(&p, name).unwrap();
        p
    };
    let blocked = mk("busy.mp4");
    let partial = mk("own-description.txt");
    let shared = mk("used-by-two-clips.mp4");
    let unrelated = mk("unrelated.txt");
    let mut a = Clip { id:"failed".into(), files:vec![blocked.display().to_string(),shared.display().to_string()], ..Default::default() };
    let b = Clip { id:"shared-catalog-entry".into(), files:vec![shared.display().to_string(),unrelated.display().to_string()], ..Default::default() };
    for p in [&blocked,&shared,&partial] { a.claim_created_file(p).unwrap(); }
    let mut catalog = Store { cfg: Default::default(), clips:vec![a,b] };
    store::write_json(&tmp.0.join("clips.json"),&catalog.clips).unwrap();
    let requests = ["failed".to_owned(),"shared-catalog-entry".to_owned()].into_iter().collect::<HashSet<_>>();
    let (ready, out) = remove_requested_media(&catalog.clips,&requests,&HashSet::new(),|p| {
        if store::path_key(p) == store::path_key(&blocked) { return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)); }
        std::fs::remove_file(p)
    });
    assert_eq!(ready, ["shared-catalog-entry".to_owned()].into_iter().collect());
    assert_eq!((out.deleted,out.failed), (1,1));
    catalog.remove_catalog_clips_at(&ready,&tmp.0).unwrap();
    let saved:Vec<Clip> = store::read_json(&tmp.0.join("clips.json")).unwrap();
    assert_eq!(saved.iter().map(|clip| clip.id.as_str()).collect::<Vec<_>>(),["failed"]);
    assert!(blocked.is_file() && shared.is_file() && unrelated.is_file() && !partial.exists());

    // The failed row is still actionable; an already missing sidecar is a
    // no-op. A draft can still deliberately protect a shared file on retry.
    let protected = [store::path_key(&shared)].into_iter().collect();
    let (ready, out) = remove_requested_media(&catalog.clips,&requests,&protected,|p| std::fs::remove_file(p));
    assert!(ready.contains("failed"));
    assert_eq!((out.deleted,out.failed), (1,0));
    catalog.remove_catalog_clips_at(&ready,&tmp.0).unwrap();
    assert!(catalog.clips.is_empty() && !blocked.exists());
    assert!(shared.is_file() && unrelated.is_file());
}

#[test]
fn clip_removal_deletes_only_explicitly_owned_unchanged_files_not_sources_or_neighbor_notes() {
    let work = crate::live::SessionDir::new("owned-clip-fixture").unwrap();
    let source = work.0.join("camera.mp4");
    let output = work.0.join("edit.mp4");
    let other_notes = output.with_extension("txt");
    let own_note = work.0.join("generated-note.txt");
    let relinked = work.0.join("moved-to-new-source.mp4");
    for path in [&source, &output, &other_notes, &own_note, &relinked] {
        std::fs::write(path, b"synthetic fixture").unwrap();
    }
    let mut clip = Clip {
        src: source.to_string_lossy().into_owned(),
        files: vec![output.to_string_lossy().into_owned(), relinked.to_string_lossy().into_owned()],
        ..Default::default()
    };
    for owned in [&output, &own_note, &relinked] {
        clip.claim_created_file(owned).unwrap();
    }
    std::fs::write(&relinked, b"user edited and replaced this file").unwrap();
    let guarded = remove_clip_files(&clip, |path| store::path_key(Path::new(path)) == store::path_key(&own_note));
    assert_eq!((guarded.deleted, guarded.failed), (1, 0));
    assert!(!output.exists());
    assert!(source.exists() && other_notes.exists() && own_note.exists() && relinked.exists());
    let free = remove_clip_files(&clip, |_| false);
    assert_eq!((free.deleted, free.failed), (1, 0));
    assert!(!own_note.exists());
    assert_eq!(std::fs::read(&relinked).unwrap(), b"user edited and replaced this file");
}

pub fn fmt_len(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn fmt_offset(sec: f64) -> String {
    let millis = (sec.max(0.0) * 1000.0).round() as u64;
    let base = fmt_len((millis / 1000) as f64);
    if millis % 1000 == 0 { return base; }
    format!("{base}.{:03}", millis % 1000).trim_end_matches('0').to_string()
}

pub fn human(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1} млн", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.0} тыс", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// Сайт, где выпускают токен Twitch с нужным правом (автор — swiftyspiffy, он же автор TwitchLib).
pub const TOKEN_SITE: &str = "https://twitchtokengenerator.com/";

/// Telegram-канал приложения: кнопка под названием и в настройках.
pub const TG_CHANNEL: &str = "https://t.me/FastClipperApp";

struct UninstallOriginals {
    paths: HashSet<String>,
    roots: HashSet<String>,
}

impl UninstallOriginals {
    fn from_clips<'a>(clips: impl IntoIterator<Item = &'a Clip>) -> Self {
        let paths = clips.into_iter().filter_map(|clip| {
            clip.rest.get("source_path").and_then(serde_json::Value::as_str).filter(|s| !s.is_empty())
                .or_else(|| (clip.is_full_recording() && clip.url.is_empty() && !clip.src.is_empty()).then_some(clip.src.as_str()))
        }).flat_map(|source| {
            let path = Path::new(source);
            [Self::key(path), Self::key(&path.with_extension("txt"))]
        }).collect();
        Self { paths, roots: HashSet::new() }
    }

    fn protect_file(&mut self, path: &Path) {
        self.paths.insert(Self::key(path));
    }

    fn protect_tree(&mut self, path: &Path) {
        self.roots.insert(Self::key(path).trim_end_matches('\\').to_owned());
    }

    fn protect_clip_media(&mut self, clip: &Clip) {
        for name in clip.media_references() { self.protect_file(Path::new(name)); }
        for asset in clip.owned_media() { self.protect_file(Path::new(&asset.path)); }
    }

    fn key(path: &Path) -> String {
        path.canonicalize().or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_owned())
            .to_string_lossy().to_lowercase().replace('/', "\\")
    }

    fn protects(&self, path: &Path) -> bool {
        let key = Self::key(path);
        self.paths.contains(&key) || self.roots.iter().any(|root| {
            key == *root || key.strip_prefix(root.as_str()).is_some_and(|rest| rest.starts_with('\\'))
        })
    }
}

/// Do not walk the profile, cache, tools or output trees. Names that are
/// not defined by the app never become eligible just because of location.
fn uninstall_profile_entries(
    app: &Path, settings: bool, tools: bool, protected: &UninstallOriginals,
    verified_model: impl Fn(&Path) -> bool,
) -> RemovedFiles {
    let mut result = RemovedFiles::default();
    if !uninstall_plain_dir(app) { return result; }
    let mut remove_entry = |path: &Path, verify: &dyn Fn(&Path) -> bool| {
        if protected.protects(path) {
            result.kept += usize::from(path.is_file());
            return;
        }
        match std::fs::symlink_metadata(path) {
            Ok(meta) if !uninstall_regular_file(&meta) => { result.kept += 1; return; }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => { result.error(error); return; }
        }
        if !verify(path) { result.kept += 1; return; }
        match std::fs::remove_file(path) {
            Ok(()) => result.deleted += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => result.error(error),
        }
    };
    if settings {
        // Explicit settings formats only. Damaged/unknown data is left on
        // disk rather than trusted based on a matching filename.
        for name in ["config.json","presets.json","censor-words.json"] {
            remove_entry(&app.join(name), &|p| {
                use serde_json::Value;
                if !p.metadata().is_ok_and(|meta| meta.len() <= 16 * 1024 * 1024) { return false; }
                store::read_json::<Value>(p).is_some_and(|value| match name {
                    "config.json" => value["theme"].is_string() && value["out_dir"].is_string()
                        && value["streamers"].is_array(),
                    "presets.json" => value["list"].is_array(),
                    "censor-words.json" => value.as_array().is_some_and(|words| words.iter().all(Value::is_string)),
                    _ => false,
                })
            });
        }
    }
    if tools {
        for root in [app.join("models"), app.join("tools")] {
            let models = root.join("whisper");
            if !uninstall_plain_dir(&root) || !uninstall_plain_dir(&models) { continue; }
            for (_,name,_,_) in crate::subs::MODELS {
                remove_entry(&models.join(name), &verified_model);
            }
        }
    }
    result
}

fn uninstall_regular_file(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Do not follow symlinks, junctions or other reparse entries.
        if metadata.file_attributes() & 0x400 != 0 { return false; }
    }
    metadata.file_type().is_file()
}

fn cleanup_candidates(clips:&[Clip], protected: impl Fn(&str)->bool) -> Vec<Clip> {
    clips.iter().filter(|c| !protected(&c.id)).cloned().collect()
}

#[test]
fn cleanup_excludes_drafts_from_media_and_catalog() {
    let rows = ["draft","normal"].map(|id| Clip{id:id.into(),..Default::default()});
    let remove = cleanup_candidates(&rows, |id| id=="draft");
    assert_eq!(remove.len(),1);
    assert_eq!(remove[0].id,"normal");
}

fn uninstall_clip_outputs(out: &str, clips: &[Clip], originals: &UninstallOriginals) -> RemovedFiles {
    uninstall_clip_outputs_with(out, clips, originals, |path| std::fs::remove_file(path))
}

fn uninstall_clip_outputs_with(
    out: &str, clips: &[Clip], originals: &UninstallOriginals,
    mut remove: impl FnMut(&Path) -> std::io::Result<()>,
) -> RemovedFiles {
    let mut result = RemovedFiles::default();
    let shared = shared_catalog_media(clips);
    for clip in clips {
        result.merge(remove_clip_files_with(clip, |path| {
            let path = Path::new(path);
            originals.protects(path) || shared.contains(&store::path_key(path))
        }, &mut remove));
    }
    if result.failed != 0 { return result; }
    let root = Path::new(out);
    if !root.is_absolute() || root.components().any(|c| matches!(c, std::path::Component::ParentDir)) || !uninstall_plain_dir(root) {
        return result;
    }
    for category in store::MEDIA_DIRS {
        let dir = root.join(category);
        if !originals.protects(&dir) && uninstall_plain_dir(&dir) { let _ = std::fs::remove_dir(dir); }
    }
    for clip in clips.iter().filter(|clip| !clip.login.is_empty()) {
        let dir = root.join(store::safe_name(&clip.login));
        if !originals.protects(&dir) && uninstall_plain_dir(&dir) { let _ = std::fs::remove_dir(dir); }
    }
    // Метка подтверждает происхождение папки. Удаляем её только после того, как в папке не осталось других файлов.
    if uninstall_may_remove_root(out) && std::fs::read_dir(root).is_ok_and(|children| {
        children.into_iter().all(|entry| entry.is_ok_and(|entry| entry.file_name() == store::OWN_MARK))
    }) {
        let marker = root.join(store::OWN_MARK);
        if !originals.protects(&marker) && marker.symlink_metadata().is_ok_and(|meta| uninstall_regular_file(&meta) && meta.len() == 11)
            && std::fs::read(&marker).is_ok_and(|bytes| bytes == b"FastClipper")
        {
            let _ = std::fs::remove_file(marker);
            let _ = std::fs::remove_dir(root);
        }
    }
    result
}

/// Проверки корневой папки клипов перед удалением пустого каталога.
fn uninstall_may_remove_root(out: &str) -> bool {
    use std::path::Component;
    let root = std::path::Path::new(out);
    if !root.is_absolute() || root.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    if root.components().filter(|c| matches!(c, Component::Normal(_))).count() < 2 || !root.join(store::OWN_MARK).is_file() {
        return false;
    }
    let home = store::home();
    let low = |p: &std::path::Path| p.to_string_lossy().to_lowercase().replace('/', "\\").trim_end_matches('\\').to_string();
    let me = low(root);
    if [home.clone(), home.join("Videos"), home.join("Desktop"), home.join("Documents"), home.join("Downloads")].iter().any(|d| low(d) == me) {
        return false;
    }
    let inside = |p: &std::path::Path| low(p) == me || low(p).starts_with(&format!("{me}\\"));
    if inside(&store::app_dir()) || std::env::current_exe().map(|e| inside(&e)).unwrap_or(true) {
        return false;
    }
    true
}

fn uninstall_plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // Сторонний каталог за junction не входит в папку, которую может чистить приложение.
            if metadata.file_attributes() & 0x400 != 0 { return false; }
        }
        metadata.is_dir()
    })
}

#[cfg(test)]
mod recording_transfer_tests {
    use super::*;

    fn dialog(mode: usize) -> RecordingDlg {
        RecordingDlg {
            source: RecordingSource::YouTube("https://example.invalid/video".into()),
            title: "Тест".into(), duration: Some(574.), probe: None, cfg: store::Config::default(),
            mode, seconds: 60, advanced: false, transfer: None,
        }
    }

    #[test]
    fn recording_estimate_distinguishes_analysis_full_download_and_editor_cache() {
        let mut d = dialog(0);
        let remote = Transfer::Video { bytes: 287_000_000, duration: Some(574.) };
        let clips = d.transfer_message(remote);
        assert!(clips.contains("10 клипах по 20 с") && clips.contains("100 МБ"));
        assert!(clips.contains("звук ≈ 6 МБ при 80 кбит/с"));
        d.cfg.vod_top = 1;
        assert!(d.transfer_message(remote).contains("1 клипе по 20 с"));
        d.cfg.vod_top = 5;
        assert!(d.transfer_message(remote).contains("50 МБ"));
        d.cfg.pre = 20;
        assert!(d.transfer_message(remote).contains("75 МБ"));
        d.cfg.vod_top = 100;
        assert!(d.transfer_message(remote).contains("287 МБ"));
        assert!(!d.transfer_message(Transfer::Unknown).contains("вся запись"));
        let key = d.transfer_key().unwrap();
        d.mode = 1;
        assert_eq!(d.transfer_key(), Some(key));
        assert!(d.transfer_message(remote).contains("287 МБ"));
        assert!(d.transfer_message(Transfer::Unknown).contains("вся запись"));
        d.mode = 3;
        assert_ne!(d.transfer_key(), Some(key));
        assert!(d.transfer_message(Transfer::Cached).contains("заново не нужно"));
    }

    #[test]
    fn recording_estimate_replaces_stale_quality_and_finishes_on_timeout() {
        use std::sync::atomic::Ordering;
        let mut d = dialog(1);
        let (old, old_tx) = TransferEstimate::channel(d.transfer_key().unwrap());
        let cancel = old.stop.clone();
        d.transfer = Some(old);
        d.cfg.quality = 480;
        let new_key = d.transfer_key().unwrap();
        assert_ne!(d.transfer.as_ref().unwrap().key, new_key);
        let (new, tx) = TransferEstimate::channel(new_key);
        d.transfer = Some(new);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(old_tx.send(Transfer::Cached).is_err());
        let new = d.transfer.as_mut().unwrap();
        assert_eq!(new.poll(), None);
        let small = Transfer::Video { bytes: 68_000_000, duration: Some(574.) };
        tx.send(small).unwrap();
        assert_eq!(new.poll(), Some(small));
        assert!(d.transfer_message(small).contains("68 МБ"));
        let (mut delayed, _tx) = TransferEstimate::channel(new_key);
        delayed.since -= std::time::Duration::from_secs(13);
        assert_eq!(delayed.poll(), Some(Transfer::Unknown));
        assert!(delayed.stop.load(Ordering::Relaxed));
    }

    #[test]
    fn recording_estimate_does_not_block_cutting_while_waiting() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let palette = w::palette("dark");
        let show = |d: &mut RecordingDlg| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(520., 80.))),
                ..Default::default()
            };
            let mut ready = false;
            ctx.run_ui(input, |ui| {
                ready = d.transfer_hint(ui, &palette);
                assert!(ui.min_rect().right() <= 521.);
            }).textures_delta.clear();
            ready
        };
        for mode in [0, 1, 3] {
            let mut d = dialog(mode);
            let (estimate, tx) = TransferEstimate::channel(d.transfer_key().unwrap());
            d.transfer = Some(estimate);
            assert_eq!(show(&mut d), mode != 3);
            tx.send(Transfer::Video { bytes: 287_000_000, duration: Some(574.) }).unwrap();
            assert!(show(&mut d));
        }
    }

    #[test]
    fn recording_estimate_never_probes_local_files_or_confuses_analysis_sources() {
        let mut d = dialog(0);
        d.source = RecordingSource::FileOrUrl("C:/Видео/Запись.mp4".into());
        for mode in 0..=3 {
            d.mode = mode;
            d.request_transfer(&egui::Context::default());
            assert!(d.transfer.is_none());
        }
        d.mode = 0;
        d.source = RecordingSource::FileOrUrl("https://example.invalid/video".into());
        assert!(d.transfer_key().is_some());
        assert!(d.transfer_message(Transfer::Unknown).contains("низком качестве"));
        d.source = RecordingSource::Twitch("42".into());
        d.cfg.use_audio = false;
        assert!(d.transfer_message(Transfer::Unknown).contains("чат"));
        d.duration = None;
        let remote = Transfer::Video { bytes: 2_500_000_000, duration: Some(500.) };
        assert!(d.transfer_message(remote).contains("1,0 ГБ"));
        d.mode = 2;
        assert_eq!(d.transfer_key(), None);
    }
}

#[cfg(test)]
mod uninstall_tests {
    use super::*;
    use std::fs;

    #[test]
    fn uninstall_keeps_unlisted_files_in_owned_output() {
        let tmp = crate::live::SessionDir::new("uninstall-unlisted").unwrap();
        let root = tmp.0.join("FastClipper");
        fs::create_dir(&root).unwrap();
        store::mark_own(&root);
        let folder = root.join("Клипы");
        fs::create_dir(&folder).unwrap();
        let clip_path = folder.join("clip.mp4");
        let source = folder.join("original.mkv");
        fs::write(&clip_path, "clip").unwrap();
        fs::write(clip_path.with_extension("txt"), "description").unwrap();
        fs::write(&source, "original").unwrap();
        fs::write(source.with_extension("txt"), "notes").unwrap();
        let mut clip = Clip { files: vec![clip_path.to_string_lossy().into_owned()], ..Default::default() };
        clip.claim_created_file(&clip_path).unwrap();
        clip.claim_created_file(&clip_path.with_extension("txt")).unwrap();
        let clips = [clip];
        let originals = UninstallOriginals::from_clips(&clips);

        uninstall_clip_outputs(root.to_str().unwrap(), &clips, &originals);

        assert!(!clip_path.exists());
        assert!(!clip_path.with_extension("txt").exists());
        assert_eq!(fs::read_to_string(&source).unwrap(), "original");
        assert_eq!(fs::read_to_string(source.with_extension("txt")).unwrap(), "notes");
        assert!(root.join(store::OWN_MARK).is_file());
    }

    #[test]
    fn uninstall_media_failure_preserves_root_and_leaves_retryable_files() {
        let tmp = crate::live::SessionDir::new("uninstall-retry").unwrap();
        let root = tmp.0.join("FastClipper");
        fs::create_dir(&root).unwrap();
        store::mark_own(&root);
        let folder = root.join("Клипы");
        fs::create_dir(&folder).unwrap();
        let keep = folder.join("busy.mp4");
        let gone = folder.join("ready.mp4");
        fs::write(&keep,b"busy synthetic").unwrap();
        fs::write(&gone,b"ready synthetic").unwrap();
        let mut clip = Clip { files:vec![keep.display().to_string(),gone.display().to_string()], ..Default::default() };
        for path in [&keep,&gone] { clip.claim_created_file(path).unwrap(); }
        let clips = [clip];
        let originals = UninstallOriginals::from_clips(&clips);
        let attempt = uninstall_clip_outputs_with(root.to_str().unwrap(), &clips, &originals, |p| {
            if store::path_key(p) == store::path_key(&keep) { return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)); }
            fs::remove_file(p)
        });
        assert_eq!((attempt.deleted,attempt.failed),(1,1));
        assert!(root.join(store::OWN_MARK).is_file() && keep.is_file() && !gone.exists());
        let retry = uninstall_clip_outputs(root.to_str().unwrap(), &clips, &originals);
        assert_eq!((retry.deleted,retry.failed),(1,0));
        assert!(!keep.exists());
    }

    #[test]
    fn uninstall_partial_failure_and_retry_keep_shared_catalog_media() {
        let tmp = crate::live::SessionDir::new("uninstall-shared-and-busy").unwrap();
        let root = tmp.0.join("FastClipper");
        fs::create_dir(&root).unwrap();
        store::mark_own(&root);
        let write = |name| {
            let path = root.join(name);
            fs::write(&path, name).unwrap();
            path
        };
        let shared = write("shared.mp4");
        let removed = write("private.mp4");
        let busy = write("busy.mp4");
        let other = write("unregistered.txt");
        let mut a = Clip { id:"creator".into(), files:vec![shared.display().to_string(),removed.display().to_string()], ..Default::default() };
        let mut b = Clip { id:"dependent".into(), src: shared.display().to_string(), files:vec![busy.display().to_string()], ..Default::default() };
        for path in [&shared,&removed] { a.claim_created_file(path).unwrap(); }
        b.claim_created_file(&busy).unwrap();
        let clips = [a,b];
        let keep = UninstallOriginals::from_clips(&clips);
        let first = uninstall_clip_outputs_with(root.to_str().unwrap(), &clips, &keep, |path| {
            if store::path_key(path) == store::path_key(&busy) {
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            fs::remove_file(path)
        });
        assert_eq!((first.deleted,first.failed),(1,1));
        assert!(shared.is_file() && busy.is_file() && other.is_file() && !removed.exists());
        let retry = uninstall_clip_outputs(root.to_str().unwrap(), &clips, &keep);
        assert_eq!((retry.deleted,retry.failed),(1,0));
        assert!(shared.is_file() && other.is_file() && !busy.exists());
    }

    #[test]
    fn uninstall_settings_and_models_keep_portable_outputs_and_unknown_files() {
        let tmp = crate::live::SessionDir::new("uninstall-portable").unwrap();
        let profile = tmp.0.join("profile");
        let portable = profile.join("home/Videos/FastClipper");
        let models = profile.join("tools/whisper");
        fs::create_dir_all(&portable).unwrap();
        fs::create_dir_all(&models).unwrap();
        let config = profile.join("config.json");
        let templates = profile.join("presets.json");
        let catalog = profile.join("clips.json");
        let keep_movie = portable.join("created.mp4");
        let keep_note = portable.join("created.txt");
        let unregistered = profile.join("personal.txt");
        let manual_tool = profile.join("tools/ffmpeg.exe");
        let known_model = models.join(crate::subs::MODELS[0].1);
        let locked_model = models.join(crate::subs::MODELS[1].1);
        for (file,bytes) in [(&config,r#"{"theme":"dark","out_dir":"fixture","streamers":[]}"#),(&templates,r#"{"list":[]}"#),
            (&catalog,"[]"),(&keep_movie,"movie"),(&keep_note,"note"),
            (&unregistered,"personal"),(&manual_tool,"manual"),(&known_model,"verified"),(&locked_model,"clip asset")] {
            fs::write(file,bytes).unwrap();
        }
        let mut clip = Clip { id:"portable".into(), files:vec![keep_movie.display().to_string(),locked_model.display().to_string()], ..Default::default() };
        clip.claim_created_file(&keep_movie).unwrap();
        clip.claim_created_file(&keep_note).unwrap();
        let mut keep = UninstallOriginals::from_clips([&clip]);
        keep.protect_clip_media(&clip);
        keep.protect_tree(&portable);
        // Settings + models, no clips selected. The verifier is injected so
        // this only uses tiny local files, not downloaded model weights.
        let result = uninstall_profile_entries(&profile,true,true,&keep,|_| true);
        assert_eq!((result.deleted, result.failed),(3,0));
        assert!(!config.exists() && !templates.exists() && !known_model.exists());
        for path in [&catalog,&keep_movie,&keep_note,&unregistered,&manual_tool,&locked_model] {
            assert!(path.is_file(), "{path:?}");
        }

        // A custom output directory inside the tools area and unknown
        // content at a reserved name are both deliberately left untouched.
        fs::write(&known_model,b"custom output").unwrap();
        fs::write(&config,br#"{"personal":"not a FastClipper config"}"#).unwrap();
        keep.protect_tree(&models);
        let result = uninstall_profile_entries(&profile,true,true,&keep,|_| true);
        assert_eq!((result.deleted, result.failed),(0,0));
        assert_eq!(fs::read(&known_model).unwrap(), b"custom output");
        assert!(config.is_file());
    }

    #[test]
    fn uninstall_keeps_referenced_original_and_notes() {
        let tmp = crate::live::SessionDir::new("uninstall-original").unwrap();
        let root = tmp.0.join("FastClipper");
        fs::create_dir(&root).unwrap();
        store::mark_own(&root);
        let source = tmp.0.join("original.mov");
        fs::write(&source, "original").unwrap();
        fs::write(source.with_extension("txt"), "notes").unwrap();
        let original = source.to_string_lossy().into_owned();
        let clip = Clip { files: vec![original.clone()], ..Default::default() };
        let history_clip = Clip { rest: serde_json::Map::from_iter([("source_path".into(), original.into())]), ..Default::default() };
        let originals = UninstallOriginals::from_clips([&clip, &history_clip]);

        uninstall_clip_outputs(root.to_str().unwrap(), &[clip], &originals);
        assert!(!root.exists());
        assert_eq!(fs::read_to_string(&source).unwrap(), "original");
        assert_eq!(fs::read_to_string(source.with_extension("txt")).unwrap(), "notes");
    }
}

pub fn open_path(p: &str) {
    let mut c = std::process::Command::new("explorer");
    c.arg(p.replace('/', "\\"));
    let _ = c.spawn();
}

pub fn reveal(p: &str) {
    let mut c = std::process::Command::new("explorer");
    c.arg(format!("/select,{}", p.replace('/', "\\")));
    let _ = c.spawn();
}

// ---------- для проверки ----------

impl App {
    pub fn now(&self) -> f64 {
        self.t_start.elapsed().as_secs_f64()
    }

    pub fn test_preferences(&mut self, page: usize) {
        self.go_tab(SETTINGS_TAB, self.now());
        self.page = 0;
        self.desk.settings = page;
    }
    pub fn test_onboarding(&mut self, advanced: bool) {
        self.desk.advanced = advanced;
    }
    pub fn test_live_profile(&mut self) {
        if let Some(streamer) = self.cfg(|c| c.streamers.first().cloned()) {
            self.edit_live(streamer);
        }
    }
    pub fn test_page(&mut self, i: usize, now: f64) {
        self.page = i;
        self.page_t0 = now;
    }

    pub fn test_yt_clips(&mut self) {
        self.show_video_clips(ORIGINAL);
    }

    pub fn test_yt_preview(&mut self, ctx: &egui::Context, input: &str) {
        if input == "offline" {
            self.video.set_input(self.youtube.offline_test(ctx));
        } else {
            self.video.set_input(input.to_owned());
            self.youtube.lookup(input, ctx);
        }
        self.video.results = true;
    }

    pub fn test_yt_status(&self) -> String {
        self.youtube.test_status()
    }

    pub fn test_history(&mut self, step: u8) -> String {
        let open = |app: &mut Self, id: &str| {
            let clip = app.store.lock().unwrap().clips.iter().find(|c| c.id == id).cloned();
            app.open_editor(clip, app.now());
        };
        match step {
            0 => self.go_tab(HISTORY_TAB, self.now()),
            1 => {
                open(self, "qa-first");
                self.editor.e.speed = 1.25;
            }
            2 => open(self, "qa-second"),
            3 => {
                if let Some(dialog) = self.restore.take() {
                    if matches!(dialog.source, history::Source::Local(..)) && dialog.clip.id == "qa-first" && !dialog.waiting {
                        dialog.start(&self.eng);
                    }
                }
            }
            _ => {}
        }
        format!("История {} · в работе {} · вкладка {} · скорость {} · подтверждение {}",
            self.history.entries.len(), self.editor.has_draft("qa-first"), TABS[self.tab], self.editor.e.speed, self.restore.is_some())
    }

    pub fn test_clip_thumbs(&self) -> String {
        let clips = self.visible(0);
        let mut ready = 0;
        let mut failed = 0;
        let mut loading = 0;
        for clip in &clips {
            match self.thumbs.get(&clip.id) {
                Some(Thumb::Ready(_)) => ready += 1,
                Some(Thumb::Failed(_)) => failed += 1,
                Some(Thumb::Loading) => loading += 1,
                None => {}
            }
        }
        format!("clips={} ready={} failed={} loading={}", clips.len(), ready, failed, loading)
    }

    pub fn test_visible(&self) -> usize {
        self.visible(0).len()
    }

    pub fn test_open_first(&mut self, now: f64) {
        let first = self.visible(0).first().cloned();
        self.open_editor(first, now);
    }

    /// Открывает два первых клипа списка разом, как «Редактор» при выделенных двух.
    pub fn test_open_two(&mut self, now: f64) -> String {
        let two: Vec<Clip> = self.visible(0).into_iter().take(2).collect();
        match self.editor.open_many(&two) {
            Ok(_) => {
                self.go_tab(1, now);
                format!("очередь: открыто {}", two.len())
            }
            Err(e) => e,
        }
    }

    /// Окно сбора клипов зрителей: открыть (все стримеры) или закрыть.
    pub fn test_ready(&mut self, open: bool) {
        if open {
            self.go_tab(0, self.now());
            self.ask_ready(None);
        } else {
            self.ready_dlg = None;
        }
    }

    pub fn test_features(&mut self, step:u8) {
        let clips=self.visible(0);
        match step {
            0=>{
                self.lists[0].sel=clips.iter().map(|c|c.id.clone()).collect();
                self.go_tab(0,self.now());
                self.test_live_second();
            }
            1=>self.compilation_dlg=crate::compilation::Dialog::new(clips,&self.eng.cfg()).ok(),
            2=>{self.compilation_dlg=None; self.go_tab(5,self.now()); self.test_scroll(155.0);}
            3=>{ self.test_scroll(520.0); }
            4=>self.test_recording(0,false,true),
            5=>{
                self.recording_dlg=None;
                let file=std::env::var("FC_TRANSCRIPT_FIXTURE").unwrap_or_default();
                let source=crate::transcript::Source::FileOrUrl(file);
                self.transcript_dlg=Some(crate::transcript::Dialog::new(source,"Тестовая запись".into(),&self.eng.cfg()));
            }
            6=>{
                if let Some(dlg)=self.transcript_dlg.as_mut(){
                    dlg.test_search("автомобиль");
                    if crate::subs::ready("Быстро"){dlg.test_run(&self.eng);}
                }
            }
            7=>{self.transcript_dlg=None;self.open_editor(clips.first().cloned(),self.now());self.editor.test_library(false);}
            8=>self.editor.test_library(true),
            9=>{self.editor.test_library(false);self.test_recording(3,false,false);}
            10=>{
                self.recording_dlg=None;
                let file=std::env::var("FC_FULL_RECORDING_FIXTURE").or_else(|_|std::env::var("FC_TRANSCRIPT_FIXTURE")).unwrap_or_default();
                crate::full_recording::open(&self.eng,RecordingSource::FileOrUrl(file),self.eng.cfg());
            }
            11=>self.editor.test_bleep(),
            14=>self.editor.test_shapes(true),
            15=>self.editor.test_shapes(false),
            12=>{ self.go_tab(VIDEO_TAB,self.now()); self.show_video_clips(DRAFT); }
            13=>{ self.go_tab(6,self.now()); }
            _=>{}
        }
    }

    pub fn test_recording(&mut self, mode: usize, online: bool, advanced: bool) {
        let (source, tab) = if online {
            (RecordingSource::YouTube("https://www.youtube.com/watch?v=example".into()), 3)
        } else {
            (RecordingSource::FileOrUrl("Пример.mp4".into()), 4)
        };
        self.go_tab(tab, self.now());
        self.ask_recording(source, "Длинное название записи стрима для проверки отображения в окне нарезки".into(), Some(574.0));
        if let Some(dialog) = &mut self.recording_dlg {
            dialog.mode = mode;
            dialog.advanced = advanced;
            // У автопроверки нет настоящей ссылки. 574 с при 4 Мбит/с,
            // тот же канал результатов, что и у фонового запроса.
            if let Some(key) = dialog.transfer_key() {
                let (estimate, tx) = TransferEstimate::channel(key);
                let _ = tx.send(Transfer::Video { bytes: 287_000_000, duration: Some(574.) });
                dialog.transfer = Some(estimate);
            }
        }
    }

    pub fn test_close_recording(&mut self) {
        self.recording_dlg = None;
    }

    /// Автопоиск вебки на первом клипе списка, как при первом открытии.
    pub fn test_cam_open(&mut self) -> String {
        let Some(c) = self.visible(0).into_iter().next() else { return "нет клипов".into() };
        let r = self.editor.cam_open_test(&c);
        self.go_tab(1, self.now());
        r
    }

    /// Второй стример в списке «в эфире»: он должен встать первым.
    pub fn test_live_second(&mut self) -> String {
        let logins: Vec<String> = self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
        let Some(l) = logins.get(1).cloned() else { return "мало стримеров".into() };
        self.eng.status.lock().unwrap().insert(l.clone(), crate::engine::LiveStatus { live: true, viewers: 1234, title: "тест".into(), rec: false, chat: None });
        self.go_tab(0, self.now());
        format!("в эфире: {l}")
    }

    pub fn test_status(&self) -> String {
        self.status.clone()
    }

    pub fn test_edited_file(&self) -> Option<String> {
        self.store.lock().unwrap().clips.iter().find(|c| c.edited()).and_then(|c| c.files.first().cloned())
    }

    pub fn test_kind(&mut self, k: usize) {
        self.lists[if self.tab == VIDEO_TAB { VIDEO_LIST } else { 0 }].kind = k;
    }

    /// Выбирает первый клип в списке: показывается полоса просмотра.
    pub fn test_select_first(&mut self) {
        if let Some(c) = self.visible(0).first() {
            self.lists[0].sel = [c.id.clone()].into();
        }
    }

    /// Показывает плашку: 0 — подсказка, 1 — получилось (с кнопкой), 2 — ошибка.
    pub fn test_toast(&mut self, kind: u8) {
        match kind {
            1 => self.pop("Готово. Новых клипов: 3. Они на вкладке «Клипы».".into(), 1, Some(("Показать клипы", 0))),
            2 => self.say_err("Канал qwerty123 на Twitch не найден."),
            _ => self.say_hint("Сначала выбери клип в списке, потом жми «Смотреть»."),
        }
    }

    /// Прокручивает настройки на столько точек вниз.
    pub fn test_scroll(&mut self, y: f32) {
        self.test_scroll = Some(y);
    }

    /// Нажимает крестик у первого стримера: появляется «Удалить?».
    pub fn test_remove_ask(&mut self) {
        if let Some(l) = self.cfg(|c| c.streamers.first().map(|s| s.login.clone())) {
            self.remove_ask = Some((l, self.now()));
        }
    }

    /// Приветственное окно: вписывает ник и нажимает «Начать».
    pub fn test_setup(&mut self, nick: &str) {
        if self.setup_dir.is_some() {
            self.setup_nick = nick.into();
            self.setup_site = 0;
            self.test_setup_go = true;
        }
    }

    pub fn test_yt_more(&mut self) {
        self.video.results = true;
        self.yt_more = true;
    }

    pub fn test_theme(&mut self, ctx: &egui::Context, name: &str) {
        self.theme = name.into();
        self.pal = w::palette(name);
        w::apply_style(ctx, &self.pal);
    }
}

#[test]
fn table_double_click_activates_only_same_row() {
    let ctx=egui::Context::default();
    w::setup_fonts(&ctx);
    let p=w::palette("dark");
    let mut selected=None;
    let mut tick=0;
    let mut frame=|point:Option<egui::Pos2>, pressed:bool| {
        tick+=1;
        let mut input=egui::RawInput {
            screen_rect:Some(Rect::from_min_size(egui::Pos2::ZERO,vec2(640.,300.))),
            time:Some(tick as f64/60.),
            ..Default::default()
        };
        if let Some(pos)=point {
            input.events.push(egui::Event::PointerMoved(pos));
            input.events.push(egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()});
        }
        let mut activated=false;
        let _=ctx.run_ui(input,|ui|{
            activated=simple_table(ui,&p,"vods",&[("Имя",0.),("Длина",100.)],
                &[vec!["A".into(),"60".into()],vec!["B".into(),"55".into()]],
                &["a".into(),"b".into()],&mut selected,240.,"");
        }).textures_delta.clear();
        (activated, selected.clone())
    };
    frame(None,false);
    let mut click=|y| {
        let pos=Some(pos2(555.,y));
        frame(pos,true);
        frame(pos,false)
    };
    assert_eq!(click(65.),(false,Some("a".into())));
    assert_eq!(click(65.),(true,Some("a".into())));
    assert_eq!(click(110.),(false,Some("b".into())));
}
