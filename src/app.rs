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
pub(crate) enum SettingsAnchor { #[default] Gpu, VideoTools, Speech, Speaker, SubtitleSearch, Upscale, Review }

impl SettingsAnchor {
    fn page(self) -> usize {
        match self { Self::Gpu => 0, Self::VideoTools => 3, Self::Speech | Self::Speaker | Self::SubtitleSearch | Self::Upscale | Self::Review => 4 }
    }
}

pub(crate) fn request_dependency_settings(ctx: &egui::Context, anchor: SettingsAnchor) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("dependency_settings_link"),anchor));
    ctx.request_repaint();
}

pub(crate) fn request_speech_install(ctx: &egui::Context, index: usize) {
    if index < crate::subs::MODELS.len() {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("speech_install_request"), index));
        ctx.request_repaint();
    }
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
const WORKSPACE_TOP_GAP: f32 = 8.;

pub(crate) fn library_tab(home: &str) -> usize {
    if matches!(home, "YouTube" | "Фильмы") { VIDEO_TAB } else { 0 }
}

/// Labels indexed by stable page ID. The visible order lives in settings::NAV.
const PAGES: [&str; 9] = ["Сохранение", "Эфир", "Внешний вид", "Программа", "Нейросети", "Нагрузка", "Хранилище", "OBS Studio", "Горячие клавиши"];

#[test]
fn settings_tabs_have_distinct_bundled_icons() {
    use ab_glyph::{Font, FontRef};

    let font = FontRef::try_from_slice(include_bytes!("../assets/Phosphor.ttf")).unwrap();
    let mut matched = HashSet::new();
    for &title in &PAGES {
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
    action: Option<ToastAction>,
}
enum ToastAction {
    Tab(&'static str, usize),
    VideoTools,
    Replay(String),
    RestoreObsButton,
    ShowExport(String),
    ExportQueue,
}
impl ToastAction {
    fn label(&self) -> &'static str {
        match self {
            Self::Tab(label, _) => label,
            Self::VideoTools => crate::t("Настроить FFmpeg"),
            Self::Replay(_) => crate::t("Открыть клип"),
            Self::ShowExport(_) => crate::t("В папке"),
            Self::ExportQueue => crate::t("Очередь"),
            Self::RestoreObsButton => crate::t("Вернуть"),
        }
    }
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
    smart: bool,
}

struct RecordingDlg {
    from_queue: bool,
    pending: Option<crate::engine::Resume>,
    continuing: bool,
    source: RecordingSource,
    title: String,
    duration: Option<f64>,
    probe: Option<u64>,
    voices: Vec<crate::cinema::Voice>,
    voice: usize,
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
        1_000_000..=99_999_999 => crate::tf!("{:.0} МБ", bytes as f64 / 1e6),
        _ => crate::transfer::size(bytes),
    }
}

/// Условный расчёт при 80 кбит/с (первый выбор в extra::yt_audio).
/// Это не измеренный битрейт конкретной записи.
pub(crate) fn audio_size_example(seconds: f64) -> String {
    let bytes = (seconds * 80_000. / 8.).ceil() as u64;
    crate::tf!("≈ {} при 80 кбит/с", download_size(bytes))
}

impl RecordingDlg {
    fn online(&self) -> bool {
        !matches!(&self.source, RecordingSource::FileOrUrl(s) if !s.starts_with("https://") && !s.starts_with("http://"))
    }

    fn recording_metadata(&mut self, id: u64, duration: f64, voices: Vec<crate::cinema::Voice>) {
        if self.probe != Some(id) || self.online() { return; }
        self.probe = None;
        if duration > 0. { self.duration = Some(duration); }
        self.voice = voices.iter().position(|v| v.default).unwrap_or(0);
        self.voices = voices;
    }

    fn analysis_track(&self) -> Option<usize> {
        (!self.online() && self.voices.len() > 1 && self.voice < self.voices.len()).then_some(self.voice)
    }

    fn voice_picker(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(current) = self.analysis_track() else { return; };
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Дорожка анализа"), w::T_TEXT, false);
            let label = |i: usize| {
                let name = self.voices[i].label(i);
                let number = i + 1;
                if name == crate::tf!("Дорожка {number}") { name } else { format!("{number} · {name}") }
            };
            let caption = label(current);
            let combo = egui::ComboBox::from_id_salt("recording_analysis_voice")
                .width(ui.available_width().clamp(110., 300.))
                .truncate()
                .selected_text(&caption);
            w::GlassCombo::show_combo(combo, ui, |ui| {
                for i in 0..self.voices.len() {
                    let name = label(i);
                    let text = fit_text(ui.painter(), &name, w::f(w::T_TEXT), 280., false);
                    ui.fc_value(&mut self.voice, i, text).on_hover_text(name);
                }
            })
            .response
            .on_hover_text(crate::tf!("{caption}\nЗвук для карты, поиска моментов и клипов из них"));
        });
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
            return crate::t("Запись уже на компьютере. Скачивать заново не нужно.").into();
        }
        if self.mode != 0 {
            return match result {
                Transfer::Video { bytes, .. } => crate::tf!("Скачается вся запись ≈ {}", download_size(bytes)),
                _ => crate::t("Скачается вся запись. Узнать размер не удалось.").into(),
            };
        }
        let analysis = match &self.source {
            RecordingSource::Twitch(_) if !self.cfg.use_audio => crate::t("чат"),
            RecordingSource::Twitch(_) if self.cfg.use_chat => crate::t("звук и чат"),
            RecordingSource::YouTube(_) if self.cfg.yt_chat && self.cfg.yt_chat_rect.is_some() => crate::t("видео для чтения чата"),
            RecordingSource::FileOrUrl(_) => crate::t("видео в низком качестве"),
            _ => crate::t("звук"),
        };
        let Transfer::Video { bytes, duration } = result else {
            return crate::tf!("Размер клипов пока неизвестен. Для анализа понадобится {analysis}.");
        };
        let Some(length) = self.duration.or(duration).filter(|s| *s > 0. && s.is_finite()) else {
            return crate::tf!("Размер зависит от найденных моментов. Для анализа понадобится {analysis}.");
        };
        let count = self.cfg.vod_top;
        let per_clip = self.cfg.pre.saturating_add(self.cfg.post).max(1);
        if self.cfg.smart_selection {
            let probes=count.saturating_mul(5);
            let downloaded=f64::from(probes)*f64::from(per_clip);
            let probe_size=download_size((bytes as f64 * downloaded / length).ceil() as u64);
            return crate::tf!("{probes} проб по {per_clip} с ≈ {probe_size} + {analysis}. Возможна повторная загрузка победителей.");
        }
        let requested = f64::from(count) * f64::from(per_clip);
        let selected = requested.min(length);
        let size = download_size((bytes as f64 * selected / length).ceil() as u64);
        let clips = if requested > length {
            crate::tf!("До {} видео", fmt_len(length))
        } else {
            let noun = if count % 10 == 1 && count % 100 != 11 { crate::t("клипе") } else { crate::t("клипах") };
            crate::tf!("При {count} {noun} по {per_clip} с")
        };
        if matches!(self.source, RecordingSource::YouTube(_)) && !(self.cfg.yt_chat && self.cfg.yt_chat_rect.is_some()) {
            crate::tf!("{clips} ≈ {size} + звук {}.", audio_size_example(length))
        } else {
            crate::tf!("{clips} ≈ {size} + {analysis} для анализа.")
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
            let hint = if self.mode == 3 { crate::t("Уточняю объём загрузки…") } else { crate::t("Уточняю объём загрузки… Можно начать сразу.") };
            w::wrap(ui, p, hint, w::T_HINT, true);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        if self.mode == 0 {
            w::wrap(ui, p, crate::t("Объём зависит от числа и длины клипов и доступных дорожек."), w::T_HINT, true);
        }
        self.mode != 3 || result.is_some()
    }
}

// Preserve the title and timestamp at compact widths without increasing row height.
fn clip_table_thumb_rect(cell: Rect) -> Rect {
    let width = (cell.width() * 0.35).clamp(44.0, 64.0);
    let height = (width * 9.0 / 16.0).min((cell.height() - 6.0).max(1.0));
    Rect::from_min_size(pos2(cell.left(), cell.center().y - height / 2.0), vec2(width, height))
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
    Ready(egui::TextureHandle, Option<String>),
    Failed(std::time::Instant),
}

/// Сообщения из фоновой работы показываем без названий служебных программ: человеку они ничего не говорят.
fn friendly(t: String) -> String {
    if !t.contains("yt-dlp") && !t.contains("ffmpeg") {
        return t;
    }
    let pct = t.rsplit_once("… ").map(|x| x.1).filter(|s| s.ends_with('%')).map(|s| format!(" {s}")).unwrap_or_default();
    if cfg!(fc_creator) && t.contains("yt-dlp") {
        return t;
    }
    if t.starts_with("Скачиваю yt-dlp") {
        return crate::tf!("Готовлю работу с YouTube, один раз…{pct}");
    }
    if t.starts_with("yt-dlp скачан") {
        return crate::t("YouTube готов к работе.").into();
    }
    if t.starts_with("Скачиваю ffmpeg") || t.starts_with("Распаковываю ffmpeg") {
        return crate::tf!("Готовлю работу с видео, один раз…{pct}");
    }
    if t.starts_with("ffmpeg установлен") {
        return crate::t("Всё для работы с видео готово.").into();
    }
    t.replace("yt-dlp", "помощник для YouTube").replace("ffmpeg", "помощник для видео")
}

/// Падеж существительного после целого числа, включая 11–14 и 111–114.
fn count_noun(n: usize, [one, few, many]: [&str; 3]) -> &str {
    if crate::i18n::english() && [one, few, many].iter().all(|word| word.is_ascii()) {
        return if n == 1 {one} else {many};
    }
    match (n % 100, n % 10) {
        (11..=14, _) => many,
        (_, 1) => one,
        (_, 2..=4) => few,
        _ => many,
    }
}

fn startup_video_notice(result: Result<std::path::PathBuf, String>, in_tray: bool) -> Option<Notice> {
    // This one-time availability hint is unrelated to a running job. The
    // probe still records availability and actual job failures stay visible.
    if in_tray { return None; }
    result.err().map(Notice::Warning)
}

#[test]
fn unavailable_ffmpeg_never_uses_success_dialog() {
    // Includes words that the generic notice heuristic treats as successes.
    let diagnostic = "FFmpeg не установлен: нужна доверенная копия ffmpeg.exe. Старые автоматически скачанные копии не запускаются.";
    assert_eq!(startup_video_notice(Err(diagnostic.into()), false), Some(Notice::Warning(diagnostic.into())));
    assert_eq!(startup_video_notice(Ok("ffmpeg.exe".into()), false), None);
    assert_eq!(startup_video_notice(Err(diagnostic.into()), true), None);
}

/// Тон сообщения, пришедшего из фоновой работы: по словам видно, получилось или нет.
fn tone(t: &str) -> Option<u8> {
    let l = t.to_lowercase();
    if l.ends_with('…') || l.contains('%') {
        return None;
    }
    const BAD: &[&str] = &[
        "не получил", "не найден", "не ответил", "не скачал", "не сохранил", "не загрузил",
        "не открыл", "не поставил", "не принял", "не удалось", "ошибк", "нет места",
        "not found", "failed", "error", "couldn't", "couldn’t", "no space", "not enough space",
        "not saved", "not installed", "not downloaded", "timed out",
    ];
    const GOOD: &[&str] = &[
        "сохранён", "сохранен", "скачан", "установлен", "поставлена", "скопирован",
        "saved", "downloaded", "installed", "copied",
    ];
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

Первичная оценка зависит от источника клипа. На эфирах и в записях учитываются доступные сигналы чата, звука и зрителей, в видео — ещё и монтаж. В клипах зрителей учитываются просмотры и их рост, длина, звук и название.

ИИ оценивает клип отдельно по кадрам или речи. Его оценка появится в списке, а первичная сохранится в разборе.

Нажми на балл, чтобы увидеть разбор конкретного клипа.";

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
    can_review: bool,
    paused_review: Option<Box<quick_review::Review>>,
    rows: bool,
    moments: moments::View,
    kind: usize,
    search: String,
    sort: Option<(Col, bool)>,
    sel: HashSet<String>,
    anchor: Option<String>,
    reveal: Option<catalog::Reveal>,
}

mod window;
mod catalog;
mod quick_review;
use catalog::library_clips;
mod open;
mod recording_dialogs;
mod recording_queue;
pub(crate) use recording_queue::RecordingQueue;
mod jobs;
mod twitch_account;
mod speech_install;
pub(crate) mod task;
mod qa;
mod components;
mod settings;
mod dialogs;
mod uninstall;
mod review_ui;
mod clip_thumb;

/// Decode on the import worker before announcing a newly saved replay.
pub(crate) fn prepare_clip_preview(c:&Clip)->bool {
    clip_thumb::load(&c.id,c.duration,&clip_thumb::candidates(c)).is_some()
}
mod drops;
mod video_tools;
mod storage_gate;
mod tray_jobs;
mod preference_exit;
mod cards;
mod moments;
mod project_strip;
mod catalog_ui;
mod channels;
mod live_player;
mod recordings;
mod live_options;
pub(crate) mod desktop;
mod legal;
mod update_ui;
use update_ui::UpdateState;
mod video;
mod link_input;
mod recent;
mod cinema_ui;

struct DraftOpenChoice {
    clip:Clip,
    media:Option<crate::editor_ui::PreparedMedia>,
    gate:Option<crate::editor_ui::DraftGate>,
}

pub struct App {
    key_picker: crate::bindings::Picker,
    export_panel: crate::export_queue::Panel,
    live_dialogs: std::collections::VecDeque<live_options::Dialog>,
    pub store: Shared,
    pub eng: Engine,
    live_player: Option<live_player::LivePlayer>,
    rx: Receiver<Event>,
    pub pal: Pal,
    theme: String,
    tab: usize,
    components: components::Panel,
    video_tools: video_tools::VideoTools,
    preferences: store::Preferences,
    preference_exit: preference_exit::PreferenceExit,
    storage_panel: crate::storage::Panel,
    storage_hold: Option<crate::maintenance::Guard>,
    draining_auxiliary: bool,
    tray_state: tray_jobs::Background,
    drops:drops::Drops,
    studio_link: crate::studio_link::Panel,
    obs_quick: crate::studio_link::Quick,
    model_check: crate::review::Installer,
    desk:desktop::State,
    tab_t0: f64,
    page: usize,
    page_t0: f64,
    status: String,
    progress: f32,
    transfer: Option<(String, crate::transfer::Download)>,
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
    activity: crate::transcript::Studio,
    extend_dlg: Option<crate::extend::Dialog>,
    /// Cleanup choices and any pending cover backup belong to one dialog only.
    confirm_uninstall: Option<uninstall::Dialog>,
    vod_login: String,
    vods: Vec<Vod>,
    vod_covers: recordings::Covers,
    vod_rows: bool,
    vod_sel: Option<String>,
    vod_url: String,
    vod_target: Option<link_input::Target>,
    /// Проверяем формат ссылки только при изменении поля, а не в каждом кадре.
    clip_link: String,
    clip_target: Option<link_input::Target>,
    pending_clip_link: Option<link_input::PendingClip>,
    /// Новая версия из GitHub, если она вышла.
    update: Option<crate::update::Release>,
    update_state: UpdateState,
    opening_editor: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    draft_open_choice: Option<DraftOpenChoice>,
    pending_editor_group: Option<open::PendingGroup>,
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
    account: twitch_account::Connection,
    token_state: (String, bool),
    pub editor: EditorUi,
    t_start: std::time::Instant,
    /// Плашка с итогом последнего действия.
    toast: Option<Toast>,
    /// Левый и правый край карточки вкладки: по ним плашка встаёт по центру.
    card_x: (f32, f32),
    /// Ник из приветственного окна и стример, у которого надо собрать клипы зрителей сразу после добавления.
    setup_models: bool,
    speech_setup: bool,
    speech_install: Option<speech_install::Dialog>,
    setup_nick: String,
    collect_after: Option<String>,
    /// Стример, у которого нажали крестик, и когда: второй клик за три секунды убирает его из списка.
    remove_group: Option<(String, Vec<String>)>,
    remove_ask: Option<(String, f64)>,
    /// Поставить курсор в поле ссылки на клип.
    focus_clip_link: bool,
    /// Чьи записи сейчас в списке и идёт ли загрузка: список грузится сам при выборе стримера.
    vods_for: String,
    vod_job: Option<task::Job<Vec<Vod>>>,
    vods_failed: bool,
    clip_hover: Option<catalog::HoverPreview>,
    quick_review: Option<quick_review::Review>,
    /// Кадры клипов для полосы просмотра: по номеру клипа.
    thumbs: std::collections::HashMap<String, Thumb>,
    thumb_lru: std::collections::VecDeque<String>,
    thumb_pending: std::collections::HashSet<String>,
    video_watch: clip_thumb::Watch,
    thumb_tx: crossbeam_channel::Sender<clip_thumb::Preview>,
    thumb_rx: Receiver<clip_thumb::Preview>,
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
        crate::storage::init();
        crate::storage::RenderWork::recover();
        let st = Store::load();
        crate::i18n::set(st.cfg.ui_language);
        let storage_panel = crate::storage::Panel::new(st.cfg.storage_limits.clone());
        // новогодняя тема временная: после сезона программа сама возвращается к тёмной
        let mut st = st;
        if st.cfg.theme.starts_with("ny") && !w::ny_season() {
            st.cfg.theme = "dark".into();
        }
        store::set_neural(st.cfg.neural_enabled, st.cfg.neural_cpu);
        let components = components::Panel::startup(&store::tools_dir(), &mut st.cfg);
        let theme = st.cfg.theme.clone();
        let store: Shared = Arc::new(Mutex::new(st));
        let (tx, rx) = crossbeam_channel::unbounded();
        let eng = Engine::new(store.clone(), tx);
        let studio_link=crate::studio_link::Panel::new(&eng);
        if std::env::var_os("FC_TEST").is_none() {
            eng.sync_watchers();
            eng.status_poller();
        }
        let video_tools = video_tools::VideoTools::startup(&cc.egui_ctx);
        w::ui_fonts::setup_config(&cc.egui_ctx,&store.lock().unwrap().cfg);
        let pal = { let c = &store.lock().unwrap().cfg; w::configured(&theme, c) };
        {
            let st = store.lock().unwrap();
            crate::logo::NUDGE_ON.store(st.cfg.logo_nudge && !st.cfg.logo_calm, std::sync::atomic::Ordering::Relaxed);
        }
        crate::ff::GPU_ON.store(store.lock().unwrap().cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
        crate::ff::set_export_ffmpeg_path(&store.lock().unwrap().cfg.export_ffmpeg);
        crate::performance::start(&store.lock().unwrap().cfg.performance);
        crate::diagnostics::start();
        eng.exports.start(eng.tx.clone(),&eng.store);
        // performance::start probes encoders when hardware encoding is enabled.
        crate::logo::CALM.store(store.lock().unwrap().cfg.logo_calm, std::sync::atomic::Ordering::Relaxed);
        {
            // давно не открывали – лого встретит спящим; самый первый запуск не считается
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let mut st = store.lock().unwrap();
            if st.cfg.last_seen > 0 {
                crate::logo::set_absence((now - st.cfg.last_seen) as f32 / 86400.0);
            }
            st.cfg.last_seen = now;
        }
        w::apply_style(&cc.egui_ctx, &pal);
        let first = store.lock().unwrap().cfg.streamers.iter().find(|s| crate::twitch::has_catalog(&s.login)).map(|s| s.login.clone()).unwrap_or_default();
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
            preferences: store::Preferences::start(&store),
            preference_exit: Default::default(),
            studio_link,
            obs_quick: Default::default(),
            export_panel: crate::export_queue::Panel::with_recordings(RecordingQueue::load(
                store::app_dir().join("recording-queue.bin"),
            )),
            store,
            eng,
            live_player: None,
            rx,
            pal,
            theme,
            tab: 0,
            components,
            video_tools,
            storage_panel, storage_hold: None, draining_auxiliary: false, tray_state: Default::default(),
            drops:Default::default(),
            key_picker: Default::default(),
            model_check: Default::default(),
            desk:Default::default(),
            tab_t0: -10.0,
            page: 0,
            page_t0: -10.0,
            // пока ничего не случилось, строка состояния сама пишет, что сейчас делает программа (см. statusbar)
            status: String::new(),
            progress: 0.0,
            transfer: None,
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
            activity: Default::default(),
            extend_dlg: None,
            confirm_uninstall: std::env::var("FC_UNINSTALL").ok().filter(|_| std::env::var("FC_TEST").is_ok()).map(|_| uninstall::Dialog::default()),
            vod_login: first,
            vods: vec![],
            vod_covers: Default::default(),
            vod_rows: false,
            vod_sel: None,
            vod_url: String::new(),
            vod_target: None,
            video: video::State::default(),
            cinema: cinema_ui::State::default(),
            clip_link: String::new(),
            clip_target: None,
            pending_clip_link: None,
            update: None,
            update_state: UpdateState::Idle,
            opening_editor: None,
            draft_open_choice:None,
            pending_editor_group: None,
            palette_open: std::env::var("FC_PALETTE").ok().filter(|_| std::env::var("FC_TEST").is_ok()).map(|_| 0),
            setup_dir,
            card_y: (0.0, 0.0),
            compact_streamers_open: false,
            compact_streamers_refocus: false,
            youtube: Preview::default(),
            history: History::load(),
            restore: None,
            chat_pick: None,
            account: Default::default(),
            token_state: Default::default(),
            editor,
            t_start: std::time::Instant::now(),
            toast: None,
            card_x: (0.0, 0.0),
            setup_models:false,
            speech_setup:false,
            speech_install: None,
            setup_nick: String::new(),
            collect_after: None,
            remove_group: None,
            remove_ask: None,
            focus_clip_link: false,
            vods_for: String::new(),
            vod_job: None,
            vods_failed: false,
            clip_hover: None,
            quick_review: None,
            thumbs: Default::default(),
            thumb_lru: Default::default(),
            thumb_pending: Default::default(),
            video_watch: Default::default(),
            thumb_tx,
            thumb_rx,
            yt_more: false,
            test_scroll: None,
            settings_anchor: None,

            test_setup_go: false,
        };
        app.preferences.request();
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

    fn video_tools_hint(&mut self, message: &str) {
        self.say_hint(message);
        if let Some(toast) = &mut self.toast {
            toast.action = Some(ToastAction::VideoTools);
        }
    }

    fn show_notice(&mut self, notice: Notice) {
        match notice {
            Notice::Success(text) => self.say_ok(text),
            Notice::Warning(text) => {
                if self.tray_state.active { self.tray_state.issue.get_or_insert_with(|| text.clone()); }
                self.say_hint(text);
            }
            Notice::Error(text) => self.say_err(text),
        }
    }

    // A background job must not change the user's library, query or selection.
    // The shortcut belongs to this notification, not the current editor tab.
    fn show_export_notice(&mut self, notice: Notice, file: Option<String>) {
        self.show_notice(notice);
        if let (Some(t),Some(path))=(&mut self.toast,file) {
            t.action=Some(ToastAction::ShowExport(path));
        }
    }

    fn pop(&mut self, text: String, kind: u8, action: Option<(&'static str, usize)>) {
        if kind == 2 && self.tray_state.active {
            self.tray_state.issue.get_or_insert_with(|| text.clone());
        }
        self.toast = Some(Toast { text, kind, t0: self.now(),
            action: action.map(|(label, tab)| ToastAction::Tab(label, tab)) });
    }

    fn shows_new_clips(&self, tab: usize) -> bool {
        let list = &self.lists[if tab == VIDEO_TAB { VIDEO_LIST } else { 0 }];
        self.tab == tab && (tab != VIDEO_TAB || (!self.cinema.visible && self.video.showing_all()))
            && matches!(list.kind, ORIGINAL | ALL) && list.search.trim().is_empty()
    }

    fn cfg<R>(&self, f: impl FnOnce(&store::Config) -> R) -> R {
        f(&self.store.lock().unwrap().cfg)
    }

    fn set_cfg(&self, f: impl FnOnce(&mut store::Config)) {
        let mut s = self.store.lock().unwrap();
        f(&mut s.cfg);
        drop(s);
        self.preferences.request();
    }

    pub(crate) fn begin_exit(&mut self) {
        self.live_player=None;
        // Signal preview workers before waiting for the engine or persisting
        // settings. Dropping the window afterwards is too late for the workers.
        self.clip_hover = None;
        self.quick_review = None;
        self.youtube.clear();
        self.vod_job = None;
        self.cancel_editor_open();
        self.preferences.stop();
    }

    fn opened_tabs_hint(&self) -> String {
        crate::tf!("Открыто во вкладках · {}. Переключайся клавишами Alt+← и Alt+→.", self.editor.queue.len())
    }

    pub fn go_tab(&mut self, i: usize, now: f64) {
        if i != self.tab {
            if self.tab==1 && !self.editor.can_leave_board() {return;}
            if self.live_player.as_ref().is_some_and(|viewer| !viewer.pinned) {
                self.close_live_player();
            }
            self.cancel_editor_open();
            if TABS[self.tab] == "Редактор" {
                if self.editor.queue.len() > 1 && self.status == self.opened_tabs_hint() {
                    self.status.clear();
                }
                self.editor.leave();
                self.cinema.leaving_editor(&self.editor);
                if self.editor.is_layout_status(&self.status) { self.status.clear(); }
            }

            if self.tab == VIDEO_TAB {
                self.youtube.cancel_chat_frame();
            }
            self.clip_hover = None;
            self.tab = i;
            self.tab_t0 = now;
        }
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

    // ---------- окно ----------

    pub fn frame(&mut self, ui: &mut Ui) {
        if self.tab!=SETTINGS_TAB || self.desk.settings!=8 { self.key_picker.cancel(); }
        if self.tab==1 {self.editor.keys=self.cfg(|c|c.shortcuts.clone());}
        self.editor.begin_drop_frame();
        if self.studio_link.tick(&self.eng) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        if self.storage_step(ui) {
            self.clip_hover = None;
            self.last_clip_at = None;
            crate::logo::suspend_main(ui.ctx());
            return;
        }
        self.model_tick(ui);
        self.cfg(|cfg| w::sync_icon_skin(ui.ctx(), cfg));
        ui.ctx().options_mut(|opts| opts.zoom_with_keyboard = self.tab != 1);
        let now = self.t_start.elapsed().as_secs_f64();
        self.events(now);
        self.video_tools_tick(ui, now);
        self.take_speech_request(ui.ctx());
        if let Some(anchor)=ui.ctx().data_mut(|d| d.remove_temp::<SettingsAnchor>(egui::Id::unique("dependency_settings_link"))) {
            if anchor == SettingsAnchor::Speech && ui.ctx().memory(|m| m.top_modal_layer().is_some()) {
                // Keep the stream or recording dialog intact while setting up speech.
                self.speech_setup = true;
            } else {
                self.page=0;
                self.desk.settings=anchor.page();
                self.page_t0=now-TRANS;
                self.settings_anchor=Some(anchor);
                self.go_tab(SETTINGS_TAB,now);
            }
        } else if ui.ctx().data_mut(|d|d.remove_temp::<bool>(egui::Id::unique("video_sources_link"))).unwrap_or(false) {
            self.go_tab(VIDEO_TAB,now);
        }
        if let Some(error) = store::take_save_error() { self.say_err(error); }
        let p = self.pal;
        let editing_full=self.tab==1 && !self.editor.e.path.is_empty() && self.editor.full_window();
        let watching=editing_full&&self.editor.preview_only();
        let minimal=self.first_home()||matches!(self.tab,DESKTOP_TAB|VIDEO_TAB|SETTINGS_TAB|HISTORY_TAB);
        let viewport=ui.available_size();
        let narrow_streamers = self.streamers_in_drawer(viewport.x);
        self.reveal_requested_channel_field(minimal, narrow_streamers);
        let streamer_overlay=!minimal && matches!(self.tab,0|2)
            && (narrow_streamers || self.cfg(|c| c.streamers_collapsed));
        if !streamer_overlay || !narrow_streamers {
            self.compact_streamers_open=false;
            self.compact_streamers_refocus=false;
        }
        let hide = minimal || streamer_overlay || TABS[self.tab] == "Редактор";
        let compactness=w::glide(ui,Id::unique("side_hide"),f32::from(hide),0.17);
        // The weather starts at the root of the native window. Reserve the
        // workspace fill here, then set its geometry after the panels lay out.
        // The drifts sit on the panel edges. Falling flakes are composited last.
        let weather = p.festive && self.cfg(|c| c.winter_snow && !c.logo_calm);
        let snow = weather && !editing_full;
        let winter_background = if snow {
            let painter = ui.ctx().layer_painter(ui.layer_id());
            let window = ui.ctx().content_rect();
            painter.rect_filled(window, 0, p.bg);
            let slot = painter.add(egui::Shape::Noop);
            w::winter::page(ui, now, p.dark);
            Some((painter, slot))
        } else if weather {
            w::winter::sky_only(ui, now, p.dark);
            None
        } else {
            w::winter::suspend(ui.ctx());
            None
        };
        let chrome = if snow { egui::Color32::TRANSPARENT } else { p.bg };
        // Both workspace cards use the space left by this frame's header and footer.
        if !editing_full {
            self.main_navigation(ui,&p,now,streamer_overlay,chrome);
            if !self.status.is_empty()
                && (self.editor.stale_layout_status(&self.status)
                    || self.tab != 1 && self.editor.is_layout_status(&self.status))
            {
                self.status.clear();
            }
            self.statusbar(ui, &p, minimal || self.tab==1, snow);
        } else {
            // The hidden header must not hold an old clip, decoder or cursor gesture.
            self.last_clip_at = None;
            crate::logo::suspend_main(ui.ctx());
        }
        let margin=if editing_full {egui::Margin::ZERO}else{egui::Margin { left: 16, right: 16, top: 0, bottom: 6 }};
        egui::CentralPanel::default().frame(egui::Frame::new().fill(chrome).inner_margin(margin)).show(ui, |ui| {
            if p.glass {
                w::paint_glass_backdrop(ui.painter(), ui.max_rect().expand2(vec2(16.,12.)), &p);
            }
            if !editing_full { ui.add_space(WORKSPACE_TOP_GAP); }
            let surface = ui.available_rect_before_wrap();
            let columns = if editing_full { None } else { workspace_columns(surface, compactness, p.festive) };
            let rect = columns.map_or(surface, |(_, content)| content);
            if let Some((painter, slot)) = winter_background {
                w::winter::ledge(ui, Id::unique("winter_workspace"), surface, 16., 11.);
                painter.set(slot, egui::epaint::RectShape::new(
                    surface, 16, p.card, egui::Stroke::new(1., p.border), egui::StrokeKind::Inside,
                ));
            } else {
                // Winter keeps a single ledge across the whole window, even with snow off.
                w::paint_main_surface(ui.painter(), if p.festive { surface } else { rect }, &p, 16);
            }
            if let Some((pane, _)) = columns {
                let clip = ui.clip_rect().intersect(surface).intersect(pane);
                if clip.width() > 2. && clip.height() > 6. {
                    if !p.festive {
                        w::paint_main_surface(&ui.painter().with_clip_rect(clip), pane, &p, 16);
                    }
                    let mut side = ui.new_child(egui::UiBuilder::new().id_salt("workspace-streamers")
                        .max_rect(pane.shrink(w::GAP_L)).layout(egui::Layout::top_down(egui::Align::Min)));
                    side.set_clip_rect(clip.shrink2(vec2(1., 3.)));
                    self.streamer_pane(&mut side,&p,now);
                }
            }
            self.card_y = (rect.top(), rect.bottom());
            self.card_x = (rect.left(), rect.right());
            let k = ((now - self.tab_t0) / TRANS).clamp(0.0, 1.0) as f32;
            let e = w::ease_out(k);
            let inner = rect.shrink(if watching{0.}else if editing_full{8.}else{w::GAP_L});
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
                    if !editing_full {self.cinema.toolbar(child, &p, &mut self.editor, &self.eng);}
                    if !editing_full && self.editor.queue.len() > 1 && !self.editor.e.path.is_empty() {
                        self.queue_strip(child, &p);
                    }
                    if self.editor.e.path.is_empty() {
                        let button_width = w::button_width(child, "Выбрать видео…")
                            .max(w::button_width(child, "К списку клипов"))
                            .max(178.)
                            .min(child.available_width());
                        catalog_ui::blank(
                            child, &p, catalog_ui::Empty::Draft,
                            crate::t("Открой видео для монтажа"), "", 2. * w::CTL_H + 6., |ui| {
                            if w::button_exact(ui, &p, "Выбрать видео…", Kind::Accent, button_width).clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                .add_filter(crate::t("Видео"), crate::edit::VID_EXT).pick_file()
                                {
                                if let Some(file)=path.to_str() { self.open_local_video(file.to_owned()); }
                                else { self.say_err(crate::t("Имя выбранного файла не удалось прочитать.")); }
                                }
                            if w::button_exact(ui, &p, "К списку клипов", Kind::Soft, button_width).clicked()
                                && let Some(clips) = TABS.iter().position(|tab| *tab == "Клипы") { self.go_tab(clips, now); }
                        });
                    } else {
                        self.editor.review_position = self.review_for_editor().map(|(_, at, total)| (at, total));
                        self.editor.show(child, &p, self.cinema.modal || self.export_panel.open || self.opening_editor.is_some() || self.draft_open_choice.is_some() || self.drops.prompting() || self.video_tools.waiting());
                        if self.editor.take_preferences_changed() { self.preferences.request(); }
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
            // The library scrolls its cards independently. Avoid a second,
            // overlapping scrollbar at 165% zoom on a 1360×820 window.
            let min_height = if matches!(tab, "Клипы" | "Записи") { 334. } else { 386. };
            let short = inner.height() < min_height;
            if tab != "Редактор" && (narrow || short) {
                egui::ScrollArea::new([narrow, short]).id_salt(("narrow_page",tab))
                    .auto_shrink([false,false]).show(&mut child, |ui| {
                        ui.set_width(inner.width().max(min_body));
                        ui.set_height(inner.height().max(min_height));
                        draw(ui);
                    });
            } else {
                draw(&mut child);
            }
            ui.allocate_rect(rect, Sense::hover());
            self.file_drops(ui,&p,rect,now);
            if k < 1.0 {
                ui.ctx().request_repaint();
            }
        });
        if self.compact_streamers_open { self.compact_streamers(ui,&p,now); }
        self.live_player_frame(ui, &p);
        self.modals(ui, &p);
        self.editor.export_dialog(ui.ctx(),&p);
        self.editor.batch_dialog(ui.ctx(),&p);
        self.quick_review_dialog(ui.ctx(), &p, now);
        self.desktop_dialog(ui,&p);
        if self.tab == 1 { self.cinema.dialog(ui,&p,&mut self.editor,&self.eng); }
        self.cinema.finish_sample_frame();
        let blocked=self.export_panel.pending_shutdown() &&
            (self.export_shutdown_blocked() || (self.export_panel.starting_shutdown() && !self.editor.prepare_close()));
        if self.export_panel.guard_shutdown(&self.eng.exports,blocked) {
            self.say_hint(crate::t("Выключение отменено. Проверь активные задачи, записи и черновики."));
        }
        if self.export_panel.show(ui.ctx(), &p, &self.eng.exports) {
            if self.export_shutdown_blocked() || !self.editor.prepare_close() || self.export_shutdown_blocked() {
                self.say_hint(crate::t("Выключение отменено. Проверь активные задачи, записи и черновики."));
            } else if let Err(message)=crate::export_queue::request_shutdown() {
                self.say_err(message);
            }
        }
        self.handle_recording_picker();
        self.preference_error_dialog(ui.ctx(),&p);
        self.finish_clip_hover(ui);
        self.show_toast(ui.ctx(), &p, now);
        // Сначала сохраняем черновик при уходе из редактора, потом выбираем нужный список.
        if std::mem::take(&mut self.editor.want_review) {
            self.editor.want_clips = false;
            self.return_to_review(ui.ctx(), now);
        } else if self.editor.want_clips {
            self.editor.want_clips = false;
            let tab = if self.editor.from_desktop { DESKTOP_TAB } else { library_tab(self.editor.clip_home()) };
            self.go_tab(tab, now);
            let kind = if self.editor.current_draft() && !self.editor.just_exported() { DRAFT } else if self.editor.current_edited() { EDITED } else { ORIGINAL };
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

    fn export_shutdown_blocked(&self)->bool {
        let recording=self.live_player.is_some() || self.eng.live_work() || self.eng.titles_running();
        self.busy || self.eng.is_busy() || self.eng.exports.blocks_shutdown()
            || self.preferences.state()!=store::PreferenceState::Clean
            || recording || self.export_panel.recordings.active()>0 || self.quick_review_active() || self.editor.background_jobs_active()
            || self.update_state==UpdateState::Installing || self.external_jobs_active()
    }

    // ---------- левая панель ----------

    fn streamers_in_drawer(&self, width: f32) -> bool {
        streamers_use_overlay(width)
            || (width < STREAMER_WIDTH + 4. * w::GAP_L + 3. * 275.
                && self.cfg(|c| !c.streamers.iter().any(|s| crate::youtube_live::can_watch(&s.login))))
    }

    // Consume the same focus request as the field itself, after switching
    // tabs and before laying out the sidebar. A click inside another modal
    // must not dismiss a new drawer in the very frame that opened it.
    fn reveal_requested_channel_field(&mut self, minimal: bool, drawer: bool) {
        if minimal || !matches!(self.tab, 0 | 2) || !self.desk.focus {
            return;
        }
        if drawer {
            self.compact_streamers_open = true;
        } else if self.cfg(|c| c.streamers_collapsed) {
            self.set_cfg(|c| c.streamers_collapsed = false);
        }
    }

    fn collapse_streamers(&self, ui:&mut Ui, p:&Pal) {
        if w::button_compact(ui, p, "Свернуть панель стримеров", Kind::Soft, true).clicked() {
            self.set_cfg(|cfg| cfg.streamers_collapsed = true);
            ui.ctx().request_repaint();
        }
    }

    fn streamer_pane(&mut self, ui:&mut Ui, p:&Pal, now:f64) {
            // обновление из GitHub: кнопка появляется, только когда вышла версия новее
            if self.update.is_some() {
                self.update_action(ui, p, 268.0);
                ui.add_space(6.0);
            }
            let count=self.cfg(|c| c.streamers.iter().filter(|s| crate::youtube_live::can_watch(&s.login)).count());
            if count > 1 {
                self.streamer_header(ui, p);
            } else {
                ui.horizontal(|ui| {
                    w::title(ui, p, crate::t("Стримеры"), w::T_TITLE);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.collapse_streamers(ui,p));
                });
            }
            self.streamer_controls(ui,p,now,count);
    }

    fn compact_streamers(&mut self, ui:&mut Ui, p:&Pal, now:f64) {
        let viewport=ui.ctx().content_rect().size();
        let response=egui::Modal::new(Id::unique("compact_streamers"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(16))
            .show(ui.ctx(),|ui| {
                let count=self.cfg(|c| c.streamers.iter().filter(|s| crate::youtube_live::can_watch(&s.login)).count());
                ui.set_width((viewport.x-42.0).clamp(200.0,398.0));
                ui.set_height((viewport.y-54.0).clamp(210.0, if count == 0 { 350. } else { 524. }));
                let close=ui.horizontal(|ui|{
                    w::title(ui,p,crate::t("Стримеры"),w::T_TITLE);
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
                let (a, b) = (crate::t("Включить всем"), crate::t("Выключить всем"));
                let (wa, wb) = (w::button_width(ui, a), w::button_width(ui, b));
                let extra = (ui.available_width() - 8.0 - wa - wb) / 2.0;
                if w::button_exact(ui, p, a, Kind::Soft, wa + extra).on_hover_text(crate::t("Включить автоклипы для всех каналов в списке")).clicked() {
                    self.watch_all(true);
                }
                if w::button_exact(ui, p, b, Kind::Soft, wb + extra).on_hover_text(crate::t("Выключить автоклипы для всех каналов. Список стримеров сохранится.")).clicked() {
                    self.watch_all(false);
                }
            });}
    }

    fn add_streamer(&mut self, login: String) {
        if crate::channel_filter::blocked(&login) {
            self.say_err(crate::channel_filter::message());
            return;
        }
        if !crate::youtube_live::can_watch(&login) {
            self.say_hint(crate::youtube_live::import_disabled());
            return;
        }
        if self.cfg(|c| c.streamers.iter().any(|s| live_options::same_login(&s.login, &login))) {
            self.say_hint(crate::tf!("{login} уже в списке."));
            return;
        }
        let site = crate::kick::site(&login);
        self.say(crate::tf!("Ищу {} на {site}…", crate::kick::slug(&login)));
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let r = match twitch::user_info(&login) {
                Ok(Some(u)) => Ok(u),
                Ok(None) => Err(crate::tf!("Канал {} на {site} не найден.", crate::kick::slug(&login))),
                Err(e) if crate::channel_filter::is_error(&e) => Err(e),
                Err(e) => Err(crate::tf!("{site} не ответил: {e}")),
            };
            let _ = tx.send(Event::Added(r));
        });
    }

    fn watch_all(&mut self, on: bool) {
        self.set_cfg(|c| c.streamers.iter_mut().filter(|s| crate::youtube_live::can_watch(&s.login)).for_each(|s| s.watch = on));
        self.eng.sync_watchers();
        if self.cfg(|c| c.streamers.is_empty()) {
            self.say_hint(crate::t("В списке пока нет стримеров."));
            return;
        }
        self.say_ok(if on { crate::t("Автоклипы включены для всех каналов.") } else { crate::t("Автоклипы выключены для всех каналов. Список стримеров сохранён.") });
    }

    // ---------- клипы ----------

    fn in_library(&self, c: &Clip, mode: usize) -> bool {
        if mode == VIDEO_LIST { self.video.source.includes(c) } else { c.home() == "Клипы" }
    }

    fn ask_delete(&mut self, sel: &[Clip], drafts: bool) {
        if sel.is_empty() {
            self.say_hint(crate::t("Сначала выбери клипы в списке. Несколько сразу: Ctrl или Shift и клик, либо «Выбрать все»."));
            return;
        }
        self.confirm_delete = Some((sel.iter().map(|c| c.id.clone()).collect(), drafts));
    }

    fn do_delete(&mut self, ids: Vec<String>) {
        if let Err(reason) = self.check_media_references() {
            self.say_hint(crate::tf!("Удаление отменено. {reason}"));
            return;
        }
        let protected=match self.eng.exports.try_protected_paths() {
            Ok(mut paths)=>{
                paths.extend(self.export_panel.recordings.local_files());
                paths
            },
            Err(reason)=>{
                self.say_hint(crate::tf!("Удаление отменено. {reason}"));
                return;
            }
        };
        let requested: HashSet<String> = ids.into_iter().collect();
        let mut keep = self.history.entries.iter().flat_map(|entry| entry.clip.media_references())
            .chain(self.editor.queue.iter().flat_map(Clip::media_references))
            .map(|path| store::path_key(Path::new(path))).collect::<HashSet<_>>();
        keep.extend(protected.iter().map(|p|store::path_key(Path::new(p))));
        // A selected draft can survive if a different file cannot be deleted.
        // Leave its active assets alone as well as assets of unselected drafts.
        keep.extend(self.editor.retained_media_paths(&HashSet::new()).iter()
            .map(|path| store::path_key(Path::new(path))));
        let attempted = {
            let mut s = self.store.lock().unwrap();
            s.ensure_catalog_removal().map(|()| {
                let (ready, files) = remove_requested_media(&s.clips, &requested, &keep, store::OwnedMedia::remove_owned);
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
                self.say_err(crate::tf!("Удаление не начато. Записи и файлы сохранены. {}", store::disk_hint(&error)));
                return;
            }
        };
        let (removed, saved_prefs) = match removed {
            Ok(saved) => saved,
            Err(error) => {
                self.say_err(crate::tf!("Не удалось обновить библиотеку. Записи и черновики оставлены для повтора. Уже удалено файлов: {}. {}", files.deleted, store::disk_hint(&error)));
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
            let revision = match self.thumbs.remove(id) {
                Some(Thumb::Ready(_, revision)) => revision,
                _ => None,
            };
            let thumb = clip_thumb::cache_path(id, revision.as_deref());
            if !keep.contains(&store::path_key(&thumb)){let _=std::fs::remove_file(thumb);}
        }
        let summary = crate::tf!("Удалено записей: {n}. Файлов с диска: {}.", files.deleted);
        let mut notes = Vec::new();
        if files.kept > 0 {
            notes.push(crate::tf!("Связанные файлы, исходники или файлы без подтверждённого происхождения оставлены на диске: {}.", files.kept));
        }
        if let Some(error) = files.first_error {
            notes.push(crate::tf!("Не удалось удалить файлов: {}. Их записи и черновики оставлены для повтора. {}", files.failed, store::disk_hint(&error)));
        }
        if !drafts_removed {
            notes.push(crate::t("Часть завершённых черновиков пока осталась на диске.").into());
        }
        if let Err(error) = saved_prefs {
            notes.push(crate::tf!("Ярлыки рабочего стола не обновились на диске. {}", store::disk_hint(&error)));
        }
        if notes.is_empty() { self.say_ok(summary); }
        else { self.say_hint(format!("{summary} {}", notes.join(" "))); }
    }

    /// Only a reviewed, non-empty choice may start cleanup.
    fn uninstall(&mut self, pick: uninstall::Plan) {
        if let Some(reason)=self.eng.exports.protection_error(){
            self.say_hint(crate::tf!("Очистка отменена. {reason}"));
            return;
        }
        if self.editor.is_exporting() || self.eng.exports.active_count()>0 || self.eng.exports.is_busy() || self.eng.is_busy() || self.eng.replay.saving() {
            self.say_hint(crate::t("Дождись завершения экспорта или другой задачи либо останови её перед удалением."));
            return;
        }
        if self.update_blocks_shutdown() { return; }
        if !self.editor.prepare_close() { return; }
        if self.update_state == UpdateState::Prepared {
            self.say_hint(crate::t("Сначала перезапусти программу для обновления."));
            return;
        }
        if !self.studio_link.suspend(){
            self.say_hint(crate::t("OBS сохраняет повтор или настройки. Дождись завершения и повтори."));
            return;
        }
        self.cancel_editor_open();
        self.close_live_player();
        self.eng.stop_all();
        // Drain before any removal. Successful cleanup exits without running
        // destructors. A cancelled or failed attempt must resume both services.
        self.preferences.stop();
        self.cleanup_after_save(pick);
        self.preferences = store::Preferences::start(&self.store);
        self.eng.resume_after_cleanup();
        self.studio_link.resume();
    }

    fn cleanup_after_save(&mut self, pick: uninstall::Plan) {
        let uninstall::Selection { settings, tools, clips_too } = pick.selection();
        if let Err(reason) = self.check_media_references() {
            self.say_hint(crate::tf!("Файлы сохранены. {reason}"));
            return;
        }
        let protected=match self.eng.exports.try_protected_paths() {
            Ok(mut paths)=>{
                paths.extend(self.export_panel.recordings.local_files());
                paths
            },
            Err(reason)=>{
                self.say_hint(crate::tf!("Очистка отменена. {reason}"));
                return;
            }
        };
        self.editor.stop_player();
        let (out, edited, clips) = {
            let st = self.store.lock().unwrap();
            (st.cfg.out_dir.clone(), st.cfg.edited_root(), st.clips.clone())
        };
        let app = store::app_dir();
        let referenced_elsewhere = self.history.entries.iter().map(|entry| &entry.clip)
            .chain(self.editor.recording_drafts()).chain(self.editor.queue.iter()).collect::<Vec<_>>();
        let mut originals = UninstallOriginals::from_clips(clips.iter().chain(referenced_elsewhere.iter().copied()));
        for path in protected { originals.protect_file(Path::new(&path)); }
        for clip in referenced_elsewhere { originals.protect_clip_media(clip); }
        for path in self.editor.retained_media_paths(&HashSet::new()) { originals.protect_file(Path::new(&path)); }
        for path in shared_catalog_media(&clips) { originals.protect_file(&path); }
        // Check the whole selection before processing any clip. Outputs and
        // catalog paths protect the profile but not their own selected media.
        let mut profile_only = UninstallOriginals::from_clips(std::iter::empty());
        for clip in &clips { profile_only.protect_clip_media(clip); }
        if !out.trim().is_empty() { profile_only.protect_tree(Path::new(&out)); }
        if !edited.as_os_str().is_empty() { profile_only.protect_tree(&edited); }
        if clips_too {
            let checked = self.store.lock().unwrap().ensure_catalog_removal();
            if let Err(error) = checked {
                self.say_err(crate::tf!("Файлы клипов оставлены на диске. {}", store::disk_hint(&error)));
                return;
            }
            // Keep the entire batch in the catalog if any media could not be
            // removed. On retry, already-missing files are a no-op.
            let removable = cleanup_candidates(&clips, |id| self.editor.keep_during_cleanup(id));
            let result = uninstall_clip_outputs(&out, &removable, &originals);
            if let Some(error) = result.first_error {
                self.say_err(crate::tf!("Не удалось удалить файлов: {}. Записи, черновики, настройки и инструменты оставлены для повтора. Уже удалено файлов: {}. {}", result.failed, result.deleted, store::disk_hint(&error)));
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
                self.say_err(crate::tf!("Файлы клипов обработаны, но не удалось обновить библиотеку или ярлыки. Остальные настройки и инструменты оставлены. {}", store::disk_hint(&error)));
                return;
            }
        }
        originals.paths.extend(profile_only.paths);
        originals.roots.extend(profile_only.roots);
        if settings && !originals.protects(&app.join("obs-connection.dat")) &&
            let Err(error)=crate::studio_link::remove_saved_connection(){
            self.say_err(crate::tf!("Настройки OBS не удалены. {} Чтобы сбросить их вручную, открой «OBS Studio» в настройках.",store::disk_hint(&error)));
            return;
        }
        let cleanup = uninstall_profile_entries(&app, settings, tools, &originals, crate::subs::verified_cached_model);
        if let Some(error) = cleanup.first_error {
            self.say_err(crate::tf!("Часть выбранных файлов не удалена: {}. Проверь доступ и повтори. {}", cleanup.failed, store::disk_hint(&error)));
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

    // ---------- записи ----------

    fn start_vod(&mut self, id: String) {
        if crate::channel_filter::blocked(&id) {
            self.say_err(crate::channel_filter::message());
            return;
        }
        let (title, duration) = self.vods.iter().find(|v| v.id == id)
            .map(|v| (v.title.clone(), Some(v.length as f64)))
            .unwrap_or_else(|| (if crate::kick::is_vod(&id) { crate::t("Запись Kick").into() } else { crate::tf!("Запись Twitch · {id}") }, None));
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
        if cfg!(fc_creator) {
            self.say_hint(crate::youtube_live::import_disabled());
            return;
        }
        if self.youtube.selected().is_some_and(|v| v.url == url && v.live) {
            if let Some(login)=crate::youtube_live::parse_login(&url) { self.add_streamer(login); }
            else { self.say_hint(crate::t("Вставь ссылку на эфир в поле «Стримеры».")); }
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
            yt_preview::Action::Edit(c) => self.open_editor(Some(*c), now),
            yt_preview::Action::None => {}
        }
        ui.horizontal(|ui| {
            if !self.youtube.direct && self.youtube.selected().is_some() {
                let target = self.yt_target();
                let label=if self.youtube.selected().is_some_and(|v|v.live) {crate::t("Добавить канал")} else {crate::t("Разобрать выбранный ролик…")};
                if w::button_dim(ui, p, label, Kind::Accent, target.is_some(), false).clicked() {
                    match target {
                        Some(url) => self.start_youtube(url),
                        None => self.say_hint(crate::t("Сначала выбери ролик в списке.")),
                    }
                }
            } else if self.youtube.direct && w::button(ui, p, "На YouTube", Kind::Soft).on_hover_text(crate::t("Открыть ролик в браузере")).clicked()
                && let Some(url) = self.yt_target() { ui.ctx().open_url(egui::OpenUrl::new_tab(url)); }
            if self.youtube.direct && (self.youtube.error.is_some() || self.youtube.selected().is_some_and(|v| v.live))
                && w::button(ui, p, "Обновить данные", Kind::Soft).clicked() {
                self.refresh_video_preview(ui.ctx());
                }
            w::help(ui, p, "Моменты ищутся по громкости: крики, смех, резкие звуки.\n\nЕсли на видео виден чат с Twitch, раскрой «Чат на видео», включи переключатель и покажи, где чат. Тогда моменты ищутся ещё и по скорости чата.\n\nПри первом обращении к YouTube программа один раз готовит всё нужное, это занимает до минуты.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, if self.yt_more { "Свернуть" } else { "Чат на видео" }, Kind::Soft).on_hover_text(crate::t("Настройка для роликов, где на видео виден чат с Twitch")).clicked() {
                    self.yt_more = !self.yt_more;
                }
            });
        });
        if !self.yt_more {
            self.youtube.cancel_chat_frame();
            return;
        }
        ui.horizontal(|ui| {
            w::label(ui, p, crate::t("На записи виден чат с Twitch"), w::T_TEXT, false);
            let mut on = self.cfg(|c| c.yt_chat);
            if w::toggle(ui, p, &mut on).changed() {
                self.set_cfg(|c| c.yt_chat = on);
            }
            let pending = self.youtube.loading_chat_frame();
            let label = if pending { crate::t("Отменить загрузку") } else { crate::t("Выделить чат") };
            if w::button(ui, p, label, Kind::Soft).clicked() {
                if pending {
                    self.youtube.cancel_chat_frame();
                } else if !self.youtube.request_chat_frame(ui.ctx()) {
                    self.say_hint(crate::t("Сначала выбери ролик YouTube."));
                }
            }
            let hint = if self.youtube.loading_chat_frame() {
                crate::t("Беру кадр из ролика…")
            } else if self.cfg(|c| c.yt_chat_rect.is_some()) {
                crate::t("область чата задана")
            } else {
                crate::t("область чата не задана")
            };
            w::label(ui, p, hint, w::T_HINT, true);
        });
        // Сначала обрабатываем смену карточки и отмену, затем ответ.
        if let Some(result) = self.youtube.take_chat_frame() {
            match result {
                Ok(image) => {
                    let tex = ui.ctx().load_texture("chatpick", image, egui::TextureOptions::LINEAR);
                    let rect = self.cfg(|c| c.yt_chat_rect).unwrap_or([0.72, 0.1, 1.0, 0.9]);
                    self.chat_pick = Some((tex, rect, None));
                    self.say(crate::t("Выдели чат на кадре."));
                }
                Err(reason) => self.say(crate::tf!("Кадр не получился: {reason}")),
            }
        }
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

const STREAMER_WIDTH: f32 = 300.;

// Keep the controls at their natural width while the entire card slides away.
// The winter themes share a single surface and a continuous snow ledge.
fn workspace_columns(surface: Rect, hidden: f32, festive: bool) -> Option<(Rect, Rect)> {
    let gap = if festive { 0. } else { w::GAP_L };
    let width = ((STREAMER_WIDTH + gap) * (1. - hidden.clamp(0.,1.))).min(surface.width() - 240.);
    if width < 1. || surface.height() <= 2. * w::GAP_L { return None; }
    let split = surface.left() + width;
    let pane = Rect::from_min_max(
        pos2(split - gap - STREAMER_WIDTH,surface.top()),
        pos2(split - gap,surface.bottom()));
    Some((pane,Rect::from_min_max(pos2(split,surface.top()),surface.max)))
}

#[test]
fn streamer_card_and_library_share_edges_at_every_window_size() {
    for (width, height) in [(1000., 590.), (1100., 687.5), (1360., 820.), (1920., 1080.)] {
        let surface=Rect::from_min_max(pos2(16.,62.),pos2(width-16.,height-48.));
        for hide in [0., 0.25, 0.5, 0.875] {
            let (pane, content)=workspace_columns(surface,hide,false).unwrap();
            assert_eq!(pane.y_range(),content.y_range());
            assert_eq!(pane.shrink(w::GAP_L).width(),268.);
            assert_eq!(content.left()-pane.right(),w::GAP_L);
            assert_eq!(content.right(),surface.right());
            if hide==0. {
                assert_eq!(pane.left(),surface.left());
                assert!(content.shrink(w::GAP_L).width() >= 620.);
            }
        }
        assert!(workspace_columns(surface,1.,false).is_none());
    }
}

#[test]
fn winter_uses_one_continuous_edge_and_current_frame_alignment() {
    for h in [59.,75.5,124.,208.] {
        let surface=Rect::from_min_max(pos2(16.,54.+h),pos2(1250.,720.));
        for hide in [0.,0.4,0.9] {
            let (pane, content)=workspace_columns(surface,hide,true).unwrap();
            let side=pane.shrink(w::GAP_L);
            let inner=content.shrink(w::GAP_L);
            assert_eq!(side.top(),inner.top());
            assert_eq!(side.bottom(),inner.bottom());
            assert_eq!(side.width(),268.);
            assert_eq!(inner.left()-side.right(),2.*w::GAP_L);
            assert_eq!(surface.right(),content.right());
        }
        assert!(workspace_columns(surface,1.,true).is_none());
    }
}

fn streamers_use_overlay(width: f32) -> bool {
    width < STREAMER_WIDTH + w::GAP_L + 620.0 + 32.0 + 2.0 * w::GAP_L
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
    // Include both outer insets and the text padding so the first date
    // and the last duration have equal clearance from the row edges.
    let gutter = if p.glass { 20. } else { 10. };
    let margin = 12. + 2. * gutter + 4. - 8.;
    let flex = (full - fixed - margin).max(120.);
    let cw = |c: &(&str, f32)| if c.1 == 0.0 { flex } else { c.1 };
    let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(100.0)), Sense::hover());
    if !p.glass { ui.painter().rect_filled(outer, CornerRadius::same(12), p.field); }
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(outer.shrink(6.0)).layout(egui::Layout::top_down(egui::Align::Min)));
    if rows.is_empty() {
        w::empty(&mut inner,p,if id=="vods" {'\u{e792}'}else{'\u{e2f2}'},empty,"");
        return false;
    }
    if p.festive && id == "vods" {
        w::winter::ledge(ui, ui.scope_id().with(("table", id)), outer, 14., 5.);
    }
    let (hr, _) = inner.allocate_exact_size(vec2(outer.width() - 12.0, 32.0), Sense::hover());
    cards::table_heading(&mut inner, p, hr);
    let mut x = hr.left() + gutter;
    for (k, c) in cols.iter().enumerate() {
        let (tx, align) = if k + 1 == cols.len() {
            (x + cw(c) - 8., Align2::RIGHT_CENTER)
        } else { (x + 4., Align2::LEFT_CENTER) };
        inner.painter().text(pos2(tx, hr.center().y), align, c.0, w::fb(w::T_HINT), p.muted);
        x += cw(c);
    }
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show_rows(&mut inner, 38.0, rows.len(), |ui, range| {
        for i in range {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = sel.as_deref() == Some(ids[i].as_str());
            let secondary = if p.glass {
                cards::table_row(ui, p, &resp, on, i + 1 == rows.len()).secondary
            } else {
                let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
                let st = ui.ctx().animate_bool_with_time(resp.id.with("s"), on, 0.15);
                let base = if i % 2 == 1 { p.stripe } else { p.field };
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), w::lerp(w::lerp(base, p.soft_hover, hov * 0.8), p.sel, st));
                p.text
            };
            let mut x = r.left() + gutter;
            for (k, c) in cols.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(x, r.top()), vec2(cw(c) - 8.0, r.height()));
                let raw = &rows[i][k];
                let title = p.glass && c.1 == 0.;
                let font = if title { w::fb(w::T_TEXT) } else { w::f(w::T_TEXT) };
                let ink = if title { p.text } else { secondary };
                let text = if c.1 == 0. {
                    cards::clip_title(ui.painter(), raw, font.clone(), cell.width() - 4.)
                } else {
                    fit_text(ui.painter(), raw, font.clone(), cell.width() - 4., false)
                };
                if text != *raw && ui.rect_contains_pointer(cell) {
                    resp.clone().on_hover_text(raw);
                }
                let g = ui.painter().layout_no_wrap(text, font, ink);
                let tx = if k + 1 == cols.len() { cell.right() - g.size().x } else { cell.left() + 4. };
                ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).galley(pos2(tx, cell.center().y - g.size().y / 2.), g, ink);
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
        return crate::tf!("Части по {part} с начала до конца. Последняя может быть короче.");
    };
    let count = crate::engine::slice_count(duration, seconds);
    let tail = duration - count.saturating_sub(1) as f64 * f64::from(seconds);
    let length = |n: f64| if n < 0.1 {
        crate::t("меньше 0,1 с").to_string()
    } else if n < 1.0 {
        crate::tf!("{:.2} с", n).replace('.', ",")
    } else {
        fmt_len(n)
    };
    if count <= 1 {
        crate::tf!("Одна часть · {}", length(tail))
    } else if (tail - f64::from(seconds)).abs() <= 1.0 / 30.0 {
        format!("{count} × {part}")
    } else {
        crate::tf!("{} × {part} и последняя часть {}", count - 1, length(tail))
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
    mut remove: impl FnMut(&store::OwnedMedia) -> std::io::Result<bool>,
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

#[cfg(test)]
pub(crate) fn remove_clip_files(c: &Clip, keep: impl Fn(&str) -> bool) -> RemovedFiles {
    remove_clip_files_with(c, keep, store::OwnedMedia::remove_owned)
}

fn remove_clip_files_with(
    c: &Clip,
    keep: impl Fn(&str) -> bool,
    mut remove: impl FnMut(&store::OwnedMedia) -> std::io::Result<bool>,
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
        match remove(&asset) {
            Ok(true) => result.deleted += 1,
            Ok(false) => result.kept += usize::from(path.is_file()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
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
    let (ready, out) = remove_requested_media(&catalog.clips,&requests,&HashSet::new(),|asset| {
        if store::path_key(Path::new(&asset.path)) == store::path_key(&blocked) { return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)); }
        asset.remove_owned()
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
    let (ready, out) = remove_requested_media(&catalog.clips,&requests,&protected,store::OwnedMedia::remove_owned);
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

/// One display rule for the same clip in the library, preview and export
/// queue. Playhead timestamps and "time remaining" have different rounding.
pub(crate) fn media_duration(seconds: f64) -> String {
    if seconds > 0. && seconds < 0.5 { return "< 0:01".into(); }
    fmt_len(seconds.round())
}

#[test]
fn media_duration_matches_short_fractional_and_long_exports() {
    for (duration, label) in [(0.01,"< 0:01"),(0.5,"0:01"),(22.967,"0:23"),
        (27.5,"0:28"),(28.433,"0:28"),(59.6,"1:00"),(3600.1,"1:00:00")] {
        assert_eq!(media_duration(duration),label);
    }
    assert_eq!(fmt_offset(28.433),"0:28.433");
}

pub fn fmt_len(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn fmt_offset(sec: f64) -> String {
    let millis = (sec.max(0.0) * 1000.0).round() as u64;
    let base = fmt_len((millis / 1000) as f64);
    if millis.is_multiple_of(1000) { return base; }
    format!("{base}.{:03}", millis % 1000).trim_end_matches('0').to_string()
}

pub fn human(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => crate::tf!("{:.1} млн", n as f64 / 1e6),
        n if n >= 1_000 => crate::tf!("{:.0} тыс", n as f64 / 1e3),
        n => n.to_string(),
    }
}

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
        match store::remove_matching(path, verify) {
            Ok(true) => result.deleted += 1,
            Ok(false) => result.kept += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => result.error(error),
        }
    };
    if tools {
        let current = app.join("models");
        if uninstall_plain_dir(&current) {
            remove_entry(&current.join(crate::subs::tiny::FILE), &verified_model);
        }
        for root in [current, app.join("tools")] {
            let models = root.join("whisper");
            if !uninstall_plain_dir(&root) || !uninstall_plain_dir(&models) { continue; }
            for (name, _) in crate::subs::MODEL_SHA {
                remove_entry(&models.join(name), &verified_model);
            }
        }
    }
    if settings {
        // Explicit settings formats only. Damaged/unknown data is left on
        // disk rather than trusted based on a matching filename.
        for name in ["presets.json","censor-words.json","config.json"] {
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
    uninstall_clip_outputs_with(out, clips, originals, store::OwnedMedia::remove_owned)
}

fn uninstall_clip_outputs_with(
    out: &str, clips: &[Clip], originals: &UninstallOriginals,
    mut remove: impl FnMut(&store::OwnedMedia) -> std::io::Result<bool>,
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
        if !originals.protects(&marker) && store::remove_matching(&marker, |path| {
            path.symlink_metadata().is_ok_and(|meta| uninstall_regular_file(&meta) && meta.len() == 11)
                && std::fs::read(path).is_ok_and(|bytes| bytes == b"FastClipper")
        }).unwrap_or(false) {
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
    !(inside(&store::app_dir()) || std::env::current_exe().map(|e| inside(&e)).unwrap_or(true))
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
fn isolated_app(run: impl FnOnce(App, egui::Context)) {
    const CHILD: &str = "FC_UI_ISOLATED";
    let Some(folder) = std::env::var_os(CHILD) else {
        let dir = crate::export_queue::testkit::temporary();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
            .env(CHILD, &dir.0)
            .env("FC_PROFILE_DIR", dir.0.join("profile"))
            .env("FC_TEST", &dir.0)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        return;
    };
    assert_eq!(store::app_dir(), std::path::Path::new(&folder).join("profile"));
    let ctx = egui::Context::default();
    let app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    run(app, ctx);
}

#[cfg(test)]
mod recording_transfer_tests;

#[cfg(test)]
mod uninstall_tests;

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
        ctx.run_ui(input,|ui|{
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
