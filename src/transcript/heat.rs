//! Recording map and actual video preview. Online playback loads only a bounded section.
use super::{
    Source, SourceVersion, Temporary,
    catalog::{Control, Info},
};
use crate::{
    engine::Engine,
    ff,
    moments::{
        Weights,
        track::{self, Layers, MAX_SECONDS, Track},
    },
    player::Player,
    w::{self, Kind, Pal},
};
use egui::{Align2, Color32, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2};
use std::time::Duration;
mod columns;

pub struct Analysis {
    pub info: Info,
    pub version: SourceVersion,
    pub duration: f64,
    pub track: Track,
    pub weights: Weights,
    pub cached: bool,
}
pub struct Media {
    path: String,
    size: (u32, u32),
    offset: f64,
    duration: f64,
    _temp: Option<Temporary>,
}
const SECTION: f64 = 45.;
impl Media {
    fn covers(&self, at: f64, until: f64, play: bool) -> bool {
        let end = self.offset + self.duration;
        at >= self.offset
            && at < end
            && (!play || self._temp.is_none() || end + 0.10 >= until.min(at + SECTION))
    }
}
pub fn media(
    engine: &Engine,
    info: &Info,
    version: &SourceVersion,
    from: f64,
    until: f64,
    task: &Control,
) -> Result<Media, String> {
    version.verify(&info.source)?;
    ff::ensure_ffmpeg(&|label| task.report(label, 0.))?;
    task.wait()?;
    let (path, offset, temp) = if let Some(file) = info.source.local_file() {
        (file.to_string(), 0., None)
    } else {
        let dir = Temporary::new()?;
        let path = dir.0.join("preview.mp4");
        let duration = (until - from).clamp(0.1, SECTION);
        task.report(
            crate::tf!(
                "Загружаю фрагмент для просмотра · {}",
                w::time_label(duration, 0)
            ),
            0.,
        );
        match &info.source {
            Source::Twitch(id) => {
                let url = crate::twitch::vod_urls(id, 480)?
                    .0
                    .ok_or(crate::t("Видеопоток недоступен."))?;
                let mut gpu = engine.cfg().gpu_encode;
                ff::slice_exact(
                    &url,
                    (from, duration),
                    &path,
                    None,
                    &mut gpu,
                    &task.stop,
                    |p| task.report(crate::t("Готовлю фрагмент для просмотра").into(), p),
                )?;
            }
            Source::YouTube(url) | Source::FileOrUrl(url) => {
                crate::extra::ensure_ytdlp(&|label| task.report(label, 0.))?;
                crate::extra::cut_url(url, from, duration, &path, 480, &task.stop, true)?;
            }
        }
        (path.to_string_lossy().into_owned(), from, Some(dir))
    };
    task.wait()?;
    let (duration, size, _) = ff::probe(&path);
    version.verify(&info.source)?;
    if duration < 0.05 || !duration.is_finite() || size.0 == 0 || size.1 == 0 {
        return Err(crate::t("Не удалось открыть кадры записи.").into());
    }
    Ok(Media {
        path,
        offset,
        duration,
        size,
        _temp: temp,
    })
}
pub fn analyze(
    engine: &Engine,
    mut info: Info,
    force: bool,
    task: &Control,
) -> Result<Analysis, String> {
    let source = info.source.clone();
    let version = SourceVersion::capture(&source)?;
    let cfg = engine.cfg();
    let selected = info.analysis_track.filter(|_| source.local_file().is_some());
    info.analysis_track = selected;
    let mut map = if force {
        None
    } else {
        let local = source.local_file().is_some();
        let neural = local && cfg.use_audio && cfg.live_for(&info.streamer).weights.neural
            && crate::store::neural() && crate::moments::yamnet::installed();
        Track::load_version(&source, &version.key, selected, cfg.use_audio, neural)
            // Default-track maps retain their original file key. Validate
            // actual capabilities before reusing them after a settings change.
            .filter(|data| !local || data.matches_audio_mode(cfg.use_audio, neural))
    };
    if info.streamer.is_empty()
        && let Some(data) = &map
    {
        info.streamer = data.login.clone();
    }
    let mut duration = map.as_ref().map_or(0., |m| m.points.len() as f64);
    if map.is_none() {
        task.report(crate::t("Проверяю запись").into(), 0.);
        info = info.enrich(&task.stop);
    }
    let weights = cfg.live_for(&info.streamer).weights;
    let cached = map.is_some();
    let mut track = if let Some(data) = map.take() {
        data
    } else {
        task.wait()?;
        ff::ensure_ffmpeg(&|label| task.report(label, 0.))?;
        let tmp = Temporary::new()?;
        let mut warning = String::new();
        let mut levels = vec![];
        let mut events = vec![];
        let mut no_audio_stream = false;
        let mut expected = None;
        if let Source::Twitch(id) = &source
            && let Ok(Some(v)) = crate::twitch::vod_info(id) {
            expected = Some(v.length as f64);
            }
        let audio = if cfg.use_audio || source.local_file().is_some() || expected.is_none() {
            super::audio_source(engine, &source, &tmp.0, expected, &|step| task.update(step))
        } else {
            Err(crate::t("Анализ звука выключен.").into())
        };
        match audio {
            Ok(path) => {
                let src = path.to_string_lossy();
                let (seconds, _, has_audio) = ff::probe_for_analysis(&src, selected)?;
                duration = seconds;
                if !seconds.is_finite() || seconds > MAX_SECONDS as f64 {
                    return Err(
                        crate::t("Не удалось прочитать длительность записи в пределах семи суток.").into(),
                    );
                }
                no_audio_stream = cfg.use_audio && !has_audio;
                if has_audio && cfg.use_audio {
                    (levels, events) = track::local_audio(&src, engine, &weights, selected, &|s| {
                        task.report(
                            crate::tf!("Анализ звука · {}", crate::app::fmt_len(s as f64)),
                            0.2 + 0.53 * (s as f64 / seconds.max(1.)).min(1.),
                        );
                    });
                    if selected.is_some() && levels.is_empty() {
                        task.wait()?;
                        return Err(crate::t("Не удалось прочитать выбранную звуковую дорожку.").into());
                    }
                    if weights.neural && events.is_empty() {
                        warning = crate::t("YAMNet недоступна. Показываю только измеренные сигналы.").into();
                    }
                } else {
                    warning = if !cfg.use_audio {
                        crate::t("Анализ звука выключен.").into()
                    } else {
                        crate::t("Нет звуковой дорожки.").into()
                    };
                }
            }
            Err(err) if expected.is_some() => warning = err,
            Err(err) => return Err(err),
        }
        task.wait()?;
        duration = expected.filter(|&t| t > 0.).unwrap_or(duration);
        if duration <= 0. || !duration.is_finite() || duration > MAX_SECONDS as f64 {
            return Err(crate::t("Не удалось определить длительность записи.").into());
        }
        let n = duration.ceil() as usize;
        let chat = if let Source::Twitch(id) = &source
            && cfg.use_chat
        {
            task.report(crate::t("Читаю доступную историю чата").into(), 0.74);
            track::chat(id, &info.streamer, n, &task.stop, |p| {
                task.report(crate::t("Читаю историю чата").into(), 0.74 + 0.23 * p)
            })
        } else {
            None
        };
        task.wait()?;
        let mut data = Track::build(n, &levels, &events, chat.as_ref());
        data.no_audio_stream = no_audio_stream;
        data.warning = warning;
        task.report(crate::t("Привязываю зрительские метки и клипы").into(), 0.98);
        data.attach(&source, &info.streamer, cfg.use_chat);
        data
    };
    track.overlay_source_commands(&source, selected);
    task.wait()?;
    version.verify(&source)?;
    if !cached
        && let Err(err) = track.save_version(&version.key, selected) {
        track.warning = crate::tf!("Карта не сохранена · {err}");
        }
    Ok(Analysis {
        info,
        version,
        duration,
        track,
        weights,
        cached,
    })
}

pub fn timestamp(t: f64) -> String {
    let sec = t.max(0.) as u64;
    format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
}

struct Playback {
    player: Player,
    texture: Option<TextureHandle>,
    media: Media,
}
impl Playback {
    fn new(media: Media) -> Self {
        let mut player = Player::default();
        player.open(&media.path, media.size);
        Self {
            player,
            media,
            texture: None,
        }
    }
    fn seek(&mut self, at: f64, play: bool, end: f64) {
        let t = (at - self.media.offset).clamp(0., (self.media.duration - 0.05).max(0.));
        if play {
            self.player.play(
                t,
                (end - self.media.offset).clamp(t + 0.01, self.media.duration.max(t + 0.01)),
            );
        } else {
            self.player.seek(t);
        }
    }
    fn ui(&mut self, ui: &mut Ui, p: &Pal, height: f32, position: &mut f64) {
        if let Some(frame) = self.player.poll() {
            let image = egui::ColorImage::from_rgb([frame.w, frame.h], &frame.rgb);
            if let Some(tex) = self.texture.as_mut() {
                tex.set(image, TextureOptions::LINEAR);
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "activity-video",
                    image,
                    TextureOptions::LINEAR,
                ));
            }
            *position = frame.pos + self.media.offset;
        }
        if self.player.playing || self.player.pending_frame() {
            ui.ctx().request_repaint_after(Duration::from_millis(25));
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter().rect_filled(r, 8., Color32::BLACK);
        if let Some(tex) = &self.texture {
            let size = tex.size_vec2();
            let scale = (r.width() / size.x).min(r.height() / size.y);
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(r.center(), size * scale),
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            let label = if self.player.pending_frame() || self.player.playing {
                crate::t("Открываю кадр…")
            } else {
                crate::t("Не удалось прочитать кадр")
            };
            w::icon_label(
                ui.painter(),
                r.center(),
                Align2::CENTER_CENTER,
                label,
                w::f(w::T_TEXT),
                Color32::WHITE,
            );
        }
        if let Some(error) = self.player.play_error.take() {
            w::wrap(ui, p, error, w::T_HINT, false);
        }
    }
}
#[derive(Clone, Copy)]
pub enum Action {
    Seek(f64, bool),
    Export(bool),
    Analyze,
}

pub struct Map {
    pub info: Info,
    pub version: SourceVersion,
    pub duration: f64,
    pub start: f64,
    pub end: f64,
    pub pos: f64,
    pub data: Track,
    pub weights: Weights,
    pub analyzed: bool,
    playback: Option<Playback>,
    layers: Layers,
    peak: Vec<(usize, i32)>,
    scores: Vec<i32>,
    columns: columns::Columns,
    has_voice: bool,
    gaps_note: String,
    selected_peak: std::cell::Cell<Option<(usize, usize, usize, u32)>>,
    left: f64,
    zoom: f64,
    anchor: Option<f64>,
    cached: bool,
}
// A scoped control (e.g. button_dim's add_enabled_ui) starts at the current
// cursor even if the remaining space is too narrow. Wrap the whole unit first.
fn room_for(ui: &mut Ui, width: f32) {
    if ui.available_size_before_wrap().x < width && ui.cursor().left() > ui.max_rect().left() {
        ui.end_row();
        ui.set_row_height(w::CTL_H);
    }
}

impl Map {
    pub fn from_analysis(data: Analysis, at: f64, before: u32, after: u32) -> Self {
        let mut view = Self::empty(
            data.info,
            data.version,
            data.duration,
            at,
            (at - before as f64).max(0.),
            (at + after as f64).min(data.duration),
        );
        view.data = data.track;
        view.analyzed = true;
        view.cached = data.cached;
        view.weights = data.weights;
        view.refresh();
        view
    }
    pub fn empty(
        info: Info,
        version: SourceVersion,
        duration: f64,
        pos: f64,
        start: f64,
        end: f64,
    ) -> Self {
        Self {
            info,
            version,
            duration,
            start,
            end,
            pos,
            playback: None,
            data: Track::default(),
            layers: Layers::default(),
            left: 0.,
            zoom: 1.,
            anchor: None,
            peak: vec![],
            scores: vec![],
            columns: Default::default(),
            has_voice: false,
            gaps_note: String::new(),
            selected_peak: Default::default(),
            analyzed: false,
            cached: false,
            weights: Weights::default(),
        }
    }
    fn refresh(&mut self) {
        self.scores = self
            .data
            .points
            .iter()
            .map(|p| p.signals(self.layers).rate(&self.weights))
            .collect();
        self.peak = Track::peaks_from_scores(&self.scores);
        self.columns = Default::default();
        self.selected_peak.set(None);
        self.has_voice = self.data.has_model || self.data.points.iter().any(|e| e.command);
        let missing = self.data.points.iter().filter(|p| p.chat_missing).count();
        self.gaps_note = if missing > 0 {
            crate::tf!(
                "История чата загружена частично. Штриховка показывает пропуски · {}",
                timestamp(missing as f64)
            )
        } else if self.data.has_chat && !self.data.coverage_known {
            crate::t("Полнота старой истории чата неизвестна. Пересчитай карту для проверки.").into()
        } else {
            String::new()
        };
    }
    pub fn stop(&mut self) {
        if let Some(view) = self.playback.as_mut() {
            view.player.stop();
        }
    }
    pub fn unload(&mut self) {
        self.playback = None;
    }
    pub fn set_media(&mut self, media: Media, at: f64, play: bool) -> Result<(), String> {
        self.version.verify(&self.info.source)?;
        if self.info.source.local_file().is_some() {
            self.duration = media.duration;
            self.end = self.end.min(self.duration);
        }
        self.pos = at.clamp(0., (self.duration - 0.05).max(0.));
        let mut view = Playback::new(media);
        // Player::open resets audio_track. Choose the original source stream
        // before the first seek/play, including when a preview is reopened.
        view.player.audio_track = self.info.analysis_track.filter(|_| {
            self.info.source.local_file() == Some(view.media.path.as_str())
        });
        view.seek(self.pos, play, self.play_until(self.pos));
        self.playback = Some(view);
        Ok(())
    }
    pub fn play_until(&self, at: f64) -> f64 {
        if at >= self.start && at < self.end - 0.05 {
            self.end
        } else {
            self.duration
        }
    }
    pub fn seek(&mut self, at: f64, play: bool) -> Result<bool, String> {
        if let Err(error) = self.version.verify(&self.info.source) {
            self.unload();
            return Err(error);
        }
        self.pos = at.clamp(0., (self.duration - 0.05).max(0.));
        let end = self.play_until(self.pos);
        if let Some(view) = self.playback.as_mut()
            && view.media.covers(self.pos, end, play)
        {
            view.seek(self.pos, play, end);
            return Ok(true);
        }
        self.unload();
        Ok(false)
    }
    fn span(&self) -> f64 {
        (self.duration / self.zoom).max(1.).min(self.duration)
    }
    fn center(&mut self, t: f64) {
        self.left = (t - self.span() * 0.5).clamp(0., (self.duration - self.span()).max(0.));
    }
    fn select(&mut self, t: f64, pad: (u32, u32)) {
        self.pos = t.clamp(0., (self.duration - 0.05).max(0.));
        self.start = (self.pos - pad.0 as f64).max(0.);
        self.end = (self.pos + pad.1 as f64).min(self.duration);
    }
    fn peak_step(&self, next: bool) -> Option<f64> {
        if next {
            self.peak
                .iter()
                .find(|(t, _)| *t as f64 > self.pos + 0.5)
                .or(self.peak.first())
        } else {
            self.peak
                .iter()
                .rev()
                .find(|(t, _)| (*t as f64) < self.pos - 0.5)
                .or(self.peak.last())
        }
        .map(|(t, _)| *t as f64)
    }
    pub fn rating(&self) -> (i32, String, u32) {
        let first = (self.start as usize).min(self.scores.len());
        let last = (self.end.ceil() as usize).min(self.scores.len());
        let (t, marks) = if let Some((a, b, t, marks)) = self.selected_peak.get()
            && (a, b) == (first, last)
        {
            (t, marks)
        } else {
            let Some(t) = (first..last).max_by_key(|&i| self.scores[i]) else {
                return (0, String::new(), 0);
            };
            let marks = self.data.points[first..last]
                .iter()
                .map(|p| p.marks)
                .max()
                .unwrap_or_default();
            self.selected_peak.set(Some((first, last, t, marks)));
            (t, marks)
        };
        let signal = self.data.points[t].signals(self.layers);
        (self.scores[t], signal.rated(&self.weights).1, marks)
    }
    fn timeline(&mut self, ui: &mut Ui, p: &Pal, pad: (u32, u32), enabled: bool) -> Option<Action> {
        let mut action = None;
        let mut lanes = vec![(crate::t("Интерес"), crate::w::mark(p), 0)];
        if self.layers.chat && self.data.has_chat {
            lanes.push((crate::t("Чат"), p.ok, 1));
        }
        if self.layers.sound && self.data.has_audio {
            lanes.push((crate::t("Звук"), p.muted, 2));
        }
        if self.layers.voice && self.has_voice {
            lanes.push((crate::t("Голос"), p.live, 3));
        }
        if self.layers.audience {
            lanes.push((crate::t("Зрители"), if p.glass {p.muted} else {p.accent_hover}, 4));
        }
        let pad_left = if ui.available_width() > 430. { 80. } else { 0. };
        let height = lanes.len() as f32 * 18. + 24.;
        let (outer, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let graph = Rect::from_min_max(outer.min + vec2(pad_left, 0.), outer.max - vec2(0., 22.));
        let painter = ui.painter();
        let span = self.span();
        let time = |x: f32| {
            self.left + span * ((x - graph.left()) / graph.width().max(1.)).clamp(0., 1.) as f64
        };
        let px = |t: f64| {
            graph.left() + graph.width() * ((t - self.left) / span.max(0.001)).clamp(0., 1.) as f32
        };
        let cols = (graph.width() / 3.).clamp(1., 1000.) as usize;
        let width = graph.width().max(1.) / cols as f32;
        self.columns
            .update(&self.data, &self.scores, self.layers, self.left, span, cols);
        let pick = |pt: egui::Pos2| {
            let col = (((pt.x - graph.left()) / width) as usize).min(cols - 1);
            let lane = (((pt.y - graph.top()) / 18.) as usize).min(lanes.len() - 1);
            self.columns.target(col, lanes[lane].2, time(pt.x))
        };
        for (row, &(title, _, _)) in lanes.iter().enumerate() {
            let y = graph.top() + row as f32 * 18.;
            if pad_left > 0. {
                w::icon_label(
                    painter,
                    pos2(outer.left(), y + 8.),
                    Align2::LEFT_CENTER,
                    title,
                    w::f(w::T_HINT),
                    p.muted,
                );
            }
            painter.rect_filled(
                Rect::from_min_size(pos2(graph.left(), y), vec2(graph.width(), 16.)),
                3.,
                p.field,
            );
        }
        for (col, bin) in self.columns.list.iter().enumerate() {
            let x = graph.left() + width * col as f32;
            for (row, &(_, color, layer)) in lanes.iter().enumerate() {
                let v = bin.heights[layer].clamp(0., 1.);
                if layer == 1 && bin.missing_chat {
                    let y = graph.top() + row as f32 * 18.;
                    painter.line_segment(
                        [pos2(x, y + 15.), pos2(x + width, y + 1.)],
                        Stroke::new(1., p.muted.gamma_multiply(0.75)),
                    );
                }
                if v <= 0.001 {
                    continue;
                }
                let h = if layer == 0 { 16. } else { (v * 16.).max(2.) };
                let y = graph.top() + row as f32 * 18. + 16. - h;
                let fill = if layer == 0 && v > 0.78 {
                    p.live
                } else {
                    color
                };
                painter.rect_filled(
                    Rect::from_min_size(pos2(x, y), vec2((width - 0.45).max(0.75), h)),
                    1.,
                    fill.gamma_multiply(0.22 + 0.78 * v),
                );
            }
        }
        let x1 = px(self.start);
        let x2 = px(self.end);
        if x2 > x1 {
            let r = Rect::from_min_max(pos2(x1, graph.top()), pos2(x2, graph.bottom()));
            painter.rect_filled(r, 2., crate::w::mark(p).gamma_multiply(0.12));
            painter.rect_stroke(r, 2., Stroke::new(1.5, crate::w::mark(p)), egui::StrokeKind::Inside);
        }
        if (self.left..=self.left + span).contains(&self.pos) {
            painter.vline(px(self.pos), graph.y_range(), Stroke::new(2., p.text));
        }
        let ticks = if graph.width() > 540. { 5 } else { 2 };
        for i in 0..=ticks {
            let t = self.left + span * i as f64 / ticks as f64;
            let align = if i == 0 {
                Align2::LEFT_BOTTOM
            } else if i == ticks {
                Align2::RIGHT_BOTTOM
            } else {
                Align2::CENTER_BOTTOM
            };
            painter.text(
                pos2(px(t), outer.bottom()),
                align,
                timestamp(t),
                w::f(w::T_HINT),
                p.muted,
            );
        }
        if let Some(point) = resp.hover_pos().filter(|point| graph.contains(*point)) {
            let target = if resp.dragged() {
                time(point.x)
            } else {
                pick(point)
            };
            let idx = (target as usize).min(self.data.points.len().saturating_sub(1));
            if let Some(row) = self.data.points.get(idx) {
                let signal = row.signals(self.layers);
                let mut detail = format!(
                    "{} · {}/100\n{}",
                    timestamp(idx as f64),
                    self.scores[idx],
                    signal.reason()
                );
                if self.data.has_chat && self.layers.chat && row.chat_missing {
                    detail.push_str(crate::t("\nИстория чата для этого участка недоступна."));
                } else if self.data.has_chat && self.layers.chat {
                    detail.push_str(&crate::tf!(
                        "\nСообщений за секунду {} · участников за 7 с {} · реакций {}",
                        row.messages, row.unique, row.responses
                    ));
                }
                resp.clone().on_hover_text(detail);
                painter.vline(
                    px(target),
                    graph.y_range(),
                    Stroke::new(1., p.text.gamma_multiply(0.6)),
                );
            }
        }
        if !enabled {
            return None;
        }
        if let Some(point) = resp.interact_pointer_pos() {
            let t = time(point.x);
            if resp.drag_started() {
                self.anchor = Some(
                    ui.input(|i| i.pointer.press_origin())
                        .map_or(t, |p| time(p.x)),
                );
            }
            if (resp.dragged() || resp.drag_stopped())
                && let Some(a) = self.anchor
            {
                self.start = a.min(t).min((self.duration - 0.05).max(0.));
                self.end = a.max(t).max(self.start + 0.05).min(self.duration);
            }
            if resp.clicked() && graph.contains(point) {
                self.select(pick(point), pad);
                action = Some(Action::Seek(self.pos, false));
            }
        }
        if resp.drag_stopped() && self.anchor.take().is_some() {
            action = Some(Action::Seek(self.start, false));
        }
        action
    }
    pub fn ui(&mut self, ui: &mut Ui, p: &Pal, pad: (u32, u32), enabled: bool) -> Option<Action> {
        let mut action = None;
        ui.add(
            egui::Label::new(
                egui::RichText::new(&self.info.title)
                    .font(w::fb(w::T_TEXT))
                    .color(p.text),
            )
            .truncate(),
        )
        .on_hover_text(&self.info.title);
        let height = (ui.ctx().content_rect().height() * 0.245).clamp(115., 260.);
        if let Some(view) = self.playback.as_mut() {
            let was_playing = view.player.playing;
            view.ui(ui, p, height, &mut self.pos);
            let boundary = view.media.offset + view.media.duration;
            if view.media._temp.is_some() && self.end > boundary + 0.1 && boundary > self.start {
                ui.horizontal_wrapped(|ui| {
                    w::label(
                        ui,
                        p,
                        crate::tf!("Загружено до {}", timestamp(boundary)),
                        w::T_HINT,
                        true,
                    );
                    let ended = was_playing
                        && !view.player.playing
                        && view.player.ended
                        && self.pos >= boundary - 0.75;
                    if enabled
                        && (ended || w::button(ui, p, "Продолжить отсюда", Kind::Soft).clicked())
                    {
                        action = Some(Action::Seek(boundary, true));
                    }
                });
            }
        }
        ui.horizontal_wrapped(|ui| {
            let playing = self.playback.as_ref().is_some_and(|v| v.player.playing);
            // The clock and peak navigation stay put when playback toggles.
            let play = if playing { "Пауза" } else { "Воспроизвести" };
            let slot = w::button_width(ui, "Воспроизвести").max(w::button_width(ui, "Пауза"));
            let total = timestamp(self.duration);
            let sample = format!("{total} / {total}").replace(|c: char| c.is_ascii_digit(), "8");
            let clock_w = ui.painter().layout_no_wrap(sample, w::f(w::T_TEXT), p.text).size().x.ceil();
            let compact = ui.available_width() < slot + clock_w + ui.spacing().item_spacing.x;
            let button = if compact {
                w::button_dim(ui, p, play, Kind::Soft, enabled, true)
            } else {
                ui.add_enabled_ui(enabled, |ui| w::button_exact(ui, p, play, Kind::Soft, slot)).inner
            };
            if button.clicked() && enabled {
                if playing {
                    self.stop();
                } else {
                    action = Some(Action::Seek(self.pos, true));
                }
            }
            let clock = format!("{} / {total}", timestamp(self.pos));
            let (r, response) = ui.allocate_exact_size(vec2(clock_w, w::CTL_H), Sense::hover());
            w::icon_label(ui.painter(), r.center(), Align2::CENTER_CENTER, &clock, w::f(w::T_TEXT), p.text);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, response.enabled(), &clock));
            if !self.peak.is_empty() {
                let pair = w::button_width(ui, "‹ Пик") + w::button_width(ui, "Пик ›") + ui.spacing().item_spacing.x;
                room_for(ui, pair);
                for (next, label) in [(false, "‹ Пик"), (true, "Пик ›")] {
                    if w::button_dim(ui, p, label, Kind::Soft, enabled, false).clicked()
                        && enabled
                        && let Some(t) = self.peak_step(next)
                    {
                        self.select(t, pad);
                        self.center(t);
                        action = Some(Action::Seek(t, false));
                    }
                }
            }
            let analyze = if self.analyzed { "Пересчитать" } else { "Построить карту" };
            let analyze_w = w::button_width(ui, analyze);
            room_for(ui, analyze_w);
            if w::button_dim(ui, p, analyze, Kind::Soft, enabled, false)
                .on_hover_text(crate::t("Для онлайн-записи нужен звук. Анализ использует настройки записей."))
                .clicked()
                && enabled
            {
                action = Some(Action::Analyze);
            }
        });
        if self.analyzed {
            ui.horizontal_wrapped(|ui| {
                let old = self.layers;
                if self.data.has_chat {
                    w::check(ui, p, &mut self.layers.chat, "Чат");
                }
                if self.data.has_audio {
                    w::check(ui, p, &mut self.layers.sound, "Звук");
                }
                if self.has_voice {
                    w::check(ui, p, &mut self.layers.voice, "Голос");
                }
                w::check(ui, p, &mut self.layers.audience, "Зрители");
                if old != self.layers {
                    self.refresh();
                }
                let max_zoom = (self.duration / 10.).max(1.);
                let zoom_w = ui.painter().layout_no_wrap(format!("×{max_zoom:.0}"), w::f(w::T_HINT), p.muted)
                    .size().x.ceil().max(20.);
                let controls_w = 2. * (w::CTL_H + 4. + ui.spacing().item_spacing.x) + zoom_w;
                room_for(ui, controls_w);
                if w::button_dim(ui, p, "−", Kind::Soft, self.zoom > 1., true).clicked() {
                    self.zoom = (self.zoom / 2.).max(1.);
                    self.center(self.pos);
                }
                ui.add_sized(vec2(zoom_w, w::CTL_H), egui::Label::new(
                    egui::RichText::new(format!("×{:.0}", self.zoom)).font(w::f(w::T_HINT)).color(p.muted)
                ));
                if w::button_dim(ui, p, "+", Kind::Soft, self.zoom < max_zoom, true).clicked() {
                    self.zoom = (self.zoom * 2.).min(max_zoom);
                    self.center(self.pos);
                }
            });
            if self.zoom > 1. {
                let max = self.duration - self.span();
                ui.spacing_mut().slider_width = ui.available_width().max(60.);
                w::number(ui,egui::Slider::new(&mut self.left, 0.0..=max).show_value(false));
            }
            if let Some(a) = self.timeline(ui, p, pad, enabled) {
                action = Some(a);
            }
            let mut notes = vec![];
            if self.cached {
                notes.push(crate::t("Карта из кэша"));
            }
            if !self.data.has_chat {
                notes.push(crate::t("История чата недоступна или отключена"));
            } else if !self.gaps_note.is_empty() {
                notes.push(&self.gaps_note);
            }
            if !self.data.has_audio {
                notes.push(crate::t("Нет данных громкости"));
            }
            if !self.data.has_model {
                notes.push(crate::t("Без YAMNet"));
            }
            if self.data.has_clips {
                notes.push(crate::t("Клипы из топ-100 канала за месяц"));
            } else {
                notes.push(crate::t("Нет данных о клипах зрителей"));
            }
            if !self.data.warning.is_empty() {
                notes.push(&self.data.warning);
            }
            w::wrap(ui, p, notes.join(" · "), w::T_HINT, true);
            w::wrap(
                ui,
                p,
                crate::t("Нажми для перехода или протяни по шкале, чтобы выделить отрезок."),
                w::T_HINT,
                true,
            );
        }
        ui.horizontal_wrapped(|ui| {
            let sample = w::time_label(self.duration, 2).replace(|c: char| c.is_ascii_digit(), "8");
            let field_font = ui.style().drag_value_text_style.resolve(ui.style());
            let field_w = (ui.painter().layout_no_wrap(sample, field_font, p.text).size().x
                + 2. * ui.spacing().button_padding.x).ceil().max(68.);
            let field = vec2(field_w, w::CTL_H);
            w::label(ui, p, crate::t("С"), w::T_TEXT, false);
            w::number(
                ui,
                w::time_field(&mut self.start, 2).min_size(field).range(0.0..=(self.end - 0.05).max(0.)),
            );
            let until = crate::t("По");
            let label_w = ui.painter().layout_no_wrap(until.into(), w::f(w::T_TEXT), p.text).size().x;
            let until_w = field_w + label_w.ceil() + ui.spacing().item_spacing.x;
            room_for(ui, until_w);
            w::label(ui, p, until, w::T_TEXT, false);
            w::number(
                ui,
                w::time_field(&mut self.end, 2).min_size(field)
                    .range((self.start + 0.05).min(self.duration)..=self.duration),
            );
            let length = crate::tf!("Длина {}", w::time_label((self.end - self.start).max(0.), 2));
            ui.add(egui::Label::new(egui::RichText::new(length).font(w::f(w::T_HINT)).color(p.muted)).extend());
            let start_w = w::button_width(ui, "С начала отрезка");
            room_for(ui, start_w);
            if w::button_dim(ui, p, "С начала отрезка", Kind::Soft, enabled, false).clicked()
                && enabled
            {
                action = Some(Action::Seek(self.start, true));
            }
        });
        ui.horizontal_wrapped(|ui| {
            let ok = enabled && self.end - self.start >= 0.049;
            if w::button_dim(ui, p, "Создать клип", Kind::Accent, ok, false).clicked() && ok
            {
                action = Some(Action::Export(false));
            }
            let compact = ui.available_size_before_wrap().x < w::button_width(ui, "В редактор");
            if compact {
                room_for(ui, w::CTL_H + 4.);
            }
            if w::button_dim(ui, p, "В редактор", Kind::Soft, ok, compact)
                .on_hover_text(crate::t("Сохранить отрезок и открыть его для монтажа"))
                .clicked()
                && ok
            {
                action = Some(Action::Export(true));
            }
            if self.analyzed {
                let (score, why, _) = self.rating();
                let peak = egui::RichText::new(crate::tf!("Пик {score}/100")).font(w::f(w::T_TEXT)).color(p.text);
                ui.add(egui::Label::new(peak).extend()).on_hover_text(why);
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "FC_TEST_VOICE: isolated 36 s fixture, game at 6..11, synthetic speech at 22..30"]
    fn analysis_voice_fixture() {
        use crate::engine::{Event, RecordingSource};
        use crate::store::{self, Config, Store};
        use std::{path::PathBuf, sync::{Arc, Mutex}, time::Instant};

        let input = PathBuf::from(std::env::var_os("FC_TEST_VOICE").unwrap());
        let profile = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap());
        assert!(profile.is_absolute() && profile == store::app_dir() && ff::ffmpeg().is_some());
        assert!(std::env::var_os("FC_TEST").is_some());
        let dir = profile.join(format!("voice-{:08x}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Две дорожки.mkv");
        std::fs::copy(&input, &file).unwrap();
        let path = file.to_str().unwrap();
        let voices = ff::editor_info(path).2;
        assert_eq!(voices.len(), 2);
        let mic = voices.iter().enumerate().position(|(i, v)| v.label(i).contains("Микрофон")).unwrap();
        let game = 1 - mic;
        let default = voices.iter().position(|v| v.default);
        let expected = std::env::var("FC_TEST_VOICE_DEFAULT").unwrap_or_else(|_| "0".into());
        assert_eq!(default, expected.parse().ok());
        eprintln!("mic={mic} game={game} default={default:?}");
        assert!(ff::probe_for_analysis(path, Some(2)).is_err());

        let neural = std::env::var_os("FC_TEST_VOICE_NEURAL").is_some();
        let model = neural && crate::moments::yamnet::installed();
        store::set_neural(true, true);
        let mut cfg = Config {
            out_dir: dir.to_string_lossy().into_owned(), format: "horizontal".into(),
            use_audio: true, neural_enabled: true, neural_cpu: true, gpu_encode: false,
            rate_clips: false, speech_title: false, context: false, pre: 2, post: 3,
            min_score: 1, sensitivity: 5, vod_top: 1, ..Default::default()
        };
        cfg.live.weights.neural = neural;
        let (tx, rx) = crossbeam_channel::unbounded();
        let engine = Engine::new(Arc::new(Mutex::new(Store { cfg: cfg.clone(), clips: vec![] })), tx);
        let task = Control::default();
        let mut info = Info::file(file.clone());
        // A pre-selection cache with no audio must never mask either track.
        Track::build(36, &[], &[], None).save(&info.source).unwrap();
        for (index, cached) in [(mic, false), (game, false), (mic, true)] {
            info.analysis_track = Some(index);
            let result = analyze(&engine, info.clone(), false, &task).unwrap();
            assert_eq!(result.cached, cached);
            assert!(result.track.has_audio);
            assert_eq!(result.track.has_model, model);
            let rows = &result.track.points;
            let peak = rows.iter().enumerate().max_by(|a,b| a.1.db.total_cmp(&b.1.db)).unwrap().0;
            let speech = rows[22..30].iter().map(|p| p.events.speech).max().unwrap();
            eprintln!("track={index} cached={cached} neural={neural} model={model} peak={peak} speech={speech}");
            assert!(if index == mic { (21..=30).contains(&peak) } else { (5..=11).contains(&peak) });
            if model { assert_eq!(speech > 50, index == mic); }
        }
        let loaded = analyze(&engine, info.clone(), false, &task).unwrap();
        let mut view = Map::from_analysis(loaded, 24., 1, 1);
        let preview = media(&engine, &info, &view.version, 23., 25., &task).unwrap();
        view.set_media(preview, 24., false).unwrap();
        assert_eq!(view.playback.as_ref().unwrap().player.audio_track, Some(mic));
        view.unload();

        let check_sound = |file: &str| {
            assert_eq!(ff::editor_info(file).2.len(), 1);
            let levels = ff::levels_on_track(file, None, None, Some(0), None, |_| {});
            assert!(levels.iter().any(|&db| db > -40.), "{file}: {levels:?}");
            eprintln!("clip stream=0 levels={levels:?} file={file}");
        };
        let mut map_cfg = cfg.clone();
        map_cfg.format = "both".into();
        let cut = super::super::save_labeled_clip(
            &engine, &info.source, &view.version, &map_cfg, (23., 2.), 24.,
            "Микрофон", "Карта активности", view.info.analysis_track, &|_, _| {},
        ).unwrap();
        assert_eq!(cut.source_audio_track(), Some(mic));
        assert_eq!(cut.files.len(), 2);
        for f in &cut.files { check_sound(f); }
        let other = Media { path: cut.src.clone(), size: (256, 144), offset: 0., duration: 2., _temp: None };
        view.set_media(other, 0., false).unwrap();
        assert_eq!(view.playback.as_ref().unwrap().player.audio_track, None);
        view.unload();

        engine.cut_recording_on_track(RecordingSource::FileOrUrl(path.into()), cfg, None, Some(mic));
        let start = Instant::now();
        while engine.is_busy() {
            assert!(start.elapsed().as_secs() < 90);
            std::thread::sleep(Duration::from_millis(40));
        }
        for event in rx.try_iter() {
            if let Event::Log(msg) = event { eprintln!("{msg}"); }
        }
        let clips = engine.store.lock().unwrap().clips.clone();
        assert_eq!(clips.len(), 1);
        let moment = clips[0].rest["moment_offset"].as_u64().unwrap();
        eprintln!("moment={moment} source_track={:?}", clips[0].source_audio_track());
        assert!((21..=30).contains(&moment));
        assert_eq!(clips[0].source_audio_track(), Some(mic));
        check_sound(&clips[0].src);
        let saved = analyze(&engine, info, false, &task).unwrap();
        assert!(saved.cached && saved.track.has_model == model);
        assert_eq!(std::fs::read(input).unwrap(), std::fs::read(file).unwrap());
    }

    #[test]
    #[ignore = "requires FC_TEST_ACTIVITY in a fresh test profile with verified YAMNet"]
    fn activity_switches_modes_on_a_single_source() {
        let path = std::env::var("FC_TEST_ACTIVITY").expect("single-track source");
        let info = Info::file(path.into());
        assert!(info.analysis_track.is_none());
        assert!(crate::moments::yamnet::installed());
        crate::store::set_neural(true, true);
        let engine = Engine::new(std::sync::Arc::new(std::sync::Mutex::new(crate::store::Store {
            cfg: crate::store::Config { neural_cpu: true, neural_enabled: true, ..Default::default() },
            clips: vec![],
        })), crossbeam_channel::unbounded().0);
        let task = Control::default();
        for (audio, model) in [(false, false), (true, false), (true, true), (true, false), (false, true)] {
            {
                let mut guard = engine.store.lock().unwrap();
                guard.cfg.use_audio = audio;
                guard.cfg.live.weights.neural = model;
            }
            for cached in [false, true] {
                let map = analyze(&engine, info.clone(), false, &task).unwrap();
                eprintln!("single input audio={audio} model={model} cached={}", map.cached);
                assert_eq!(map.cached, cached);
                assert_eq!(map.track.has_audio, audio);
                assert_eq!(map.track.has_model, audio && model);
            }
        }
    }

    #[test]
    #[ignore = "requires FC_TEST_ACTIVITY synthetic speech/noise fixture and verified local YAMNet"]
    fn activity_fixture_scans_reopens_and_previews() {
        let path = std::env::var("FC_TEST_ACTIVITY")
            .expect("Set FC_TEST_ACTIVITY to the generated 32 s local speech/noise file");
        let info = Info::file(path.into());
        let mut cfg = crate::store::Config {
            gpu_encode: false,
            use_audio: true,
            neural_enabled: true,
            ..Default::default()
        };
        cfg.live.weights.neural = true;
        let job = crate::live::SessionDir::new("activity-cut").unwrap();
        cfg.out_dir = job.0.to_string_lossy().into_owned();
        cfg.format = "horizontal".into();
        let settings = std::sync::Arc::new(std::sync::Mutex::new(crate::store::Store {
            cfg: cfg.clone(),
            clips: vec![],
        }));
        let engine = Engine::new(settings, crossbeam_channel::unbounded().0);
        let task = Control::default();
        let analysis = analyze(&engine, info.clone(), true, &task).unwrap();
        assert!(analysis.track.has_model && analysis.track.has_audio && !analysis.track.has_chat);
        assert!((31..=34).contains(&analysis.track.points.len()));
        let points = &analysis.track.points;
        let speech = points[3..11].iter().map(|p| p.events.speech).max().unwrap();
        let loud = points[23..27]
            .iter()
            .map(|p| p.events.effects)
            .max()
            .unwrap();
        assert!(speech > 60 && loud > 50, "speech={speech}, effects={loud}");
        assert!(points[23..27].iter().all(|p| p.events.vocal() < 20));
        let loaded = analyze(&engine, info.clone(), false, &task).unwrap();
        assert!(loaded.cached && loaded.track.has_model);
        assert_eq!(loaded.track.points.len(), points.len());
        let mut view = Map::from_analysis(loaded, 6., 2, 3);
        let media = media(&engine, &info, &view.version, view.start, view.end, &task).unwrap();
        assert_eq!(media.size, (480, 270));
        view.set_media(media, 6., false).unwrap();
        assert!(view.seek(12., false).unwrap());
        view.unload();
        let clip = super::super::save_labeled_clip(
            &engine,
            &info.source,
            &view.version,
            &cfg,
            (view.start, view.end - view.start),
            6.,
            "Проба",
            "Карта активности",
            view.info.analysis_track,
            &|_, _| {},
        )
        .unwrap();
        assert!((clip.duration - 5.).abs() < 0.2 && !clip.src.is_empty());
        assert_eq!(clip.rest["source_offset"].as_f64(), Some(4.0));
        eprintln!(
            "YAMNet · речь {speech} · эффекты {loud} · клип {:.2} секунд",
            clip.duration
        );
    }

    #[test]
    fn heat_controls_fit_narrow_and_wide_panels_without_changing_the_selection() {
        let ctx = egui::Context::default();
        let p = w::palette("dark");
        w::setup_fonts(&ctx);
        w::apply_style(&ctx, &p);
        let info = Info::new(Source::Twitch("123".into()), "test".into());
        let version = SourceVersion::capture(&info.source).unwrap();
        let mut map = Map::empty(info, version, 21600., 3600., 3599.25, 3601.50);
        for language in [crate::i18n::Language::Ru, crate::i18n::Language::En] {
            crate::i18n::set(language);
            for width in [240., 260., 280., 320., 360., 400., 430., 460., 520., 600., 850.] {
                for analyzed in [false, true] {
                    map.analyzed = analyzed;
                    map.peak = if analyzed { vec![(3600, 80)] } else { vec![] };
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 1200.))),
                        ..Default::default()
                    };
                    ctx.run_ui(input, |ui| {
                        ui.set_width(width);
                        assert!(map.ui(ui, &p, (10, 10), true).is_none());
                        assert!(
                            ui.min_rect().width() <= width + 1.,
                            "{language:?} width {width}, analyzed {analyzed}, {:?}", ui.min_rect()
                        );
                    }).textures_delta.clear();
                    assert_eq!((map.start, map.end), (3599.25, 3601.50));
                }
            }
        }
        crate::i18n::set(crate::i18n::Language::Ru);
    }

    #[test]
    fn peaks_zoom_and_selection_are_bounded_on_long_recordings() {
        let info = Info::new(Source::Twitch("123".into()), "test".into());
        let version = SourceVersion::capture(&info.source).unwrap();
        let mut map = Map::empty(info, version, 21600., 0., 0., 10.);
        map.peak = vec![(20, 75), (21593, 60)];
        assert_eq!(map.peak_step(false), Some(21593.));
        map.select(21593., (8, 15));
        map.zoom = 200.;
        map.center(map.pos);
        assert!(map.left + map.span() <= map.duration);
        assert_eq!(map.end, 21600.);
        assert_eq!(map.peak_step(true), Some(20.));
        map.select(0., (45, 5));
        assert_eq!(map.start, 0.);
        assert_eq!(timestamp(5077.), "01:24:37");
    }
    #[test]
    fn preview_reloads_for_an_extended_selection_or_seek_near_the_end() {
        let mut buffer = Media {
            path: String::new(),
            size: (1, 1),
            offset: 0.,
            duration: 10.,
            _temp: Some(Temporary::new().unwrap()),
        };
        assert!(buffer.covers(0., 10., true));
        assert!(!buffer.covers(0., 30., true));
        buffer.duration = 45.;
        assert!(buffer.covers(0., 90., true));
        assert!(!buffer.covers(44.9, 90., true));
        assert!(buffer.covers(44.9, 90., false));
        assert!(!buffer.covers(45., 90., true));
        buffer.offset = 45.;
        assert!(buffer.covers(45., 90., true));
        assert!(!buffer.covers(20., 90., true));
    }
    #[test]
    fn replaced_recording_never_reuses_a_search_or_map_selection() {
        let fixture = Temporary::new().unwrap();
        let path = fixture.0.join("recording.mp4");
        std::fs::write(&path, b"first recording").unwrap();
        let info = Info::file(path.clone());
        let old = SourceVersion::capture(&info.source).unwrap();
        let cache_dir = fixture.0.join("cache");
        let before = super::super::cache_path(&cache_dir, &info.source, "test-model", "ru").unwrap();
        let old_key = old.key.clone();
        let modified = path.metadata().unwrap().modified().unwrap();
        let mut map = Map::empty(info, old, 90., 0., 0., 60.);
        assert_eq!(map.seek(2., true), Ok(false));
        std::fs::rename(&path, fixture.0.join("old.mp4")).unwrap();
        std::fs::write(&path, b"other recording").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        // Even if length and mtime are unchanged, the file object differs.
        if map.version.local.is_some() {
            assert_eq!(map.seek(2., true), Err(super::super::STALE_SOURCE.into()));
            let fresh = Info::file(path.clone());
            assert_ne!(fresh.source.cache_id().unwrap(), old_key);
            assert_ne!(super::super::cache_path(&cache_dir, &fresh.source, "test-model", "ru").unwrap(), before);
        }
        std::fs::write(&path, b"different file length").unwrap();
        assert_eq!(map.seek(2., false), Err(super::super::STALE_SOURCE.into()));
    }
}
