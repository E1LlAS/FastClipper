//! Сборка нескольких готовых клипов с одним размером кадра и общей звуковой дорожкой.
use crate::engine::{Engine, Event};
use crate::store::{self, Clip, Config};
use crate::w::{self, Kind, Pal};
use egui::{Context, Id, RichText};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, atomic::AtomicBool};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Vertical,
    Horizontal,
    Both,
}

impl Format {
    fn from_config(value: &str) -> Self {
        match value {
            "horizontal" => Self::Horizontal,
            "both" => Self::Both,
            _ => Self::Vertical,
        }
    }

    fn dimensions(self, quality: u32) -> Vec<(u32, u32)> {
        let short = match quality {
            480 | 720 | 1080 | 1440 => quality,
            _ => 1080,
        };
        let long = (short * 16).div_ceil(18) * 2;
        match self {
            Self::Vertical => vec![(short, long)],
            Self::Horizontal => vec![(long, short)],
            Self::Both => vec![(short, long), (long, short)],
        }
    }
}

pub struct Dialog {
    clips: Vec<Clip>,
    title: String,
    format: Format,
    cfg: Config,
    dragging: Option<usize>,
    job: Option<mpsc::Receiver<Result<Clip, String>>>,
    progress: Arc<Mutex<(String, f32)>>,
    result: Option<Clip>,
    error: String,
}

impl Dialog {
    pub fn new(clips: Vec<Clip>, cfg: &Config, has_draft: impl Fn(&str) -> bool) -> Result<Self, String> {
        if clips.len() < 2 {
            return Err(crate::t("Для подборки выбери хотя бы два клипа.").into());
        }
        // The compiler only reads rendered files. Draft sources might even
        // contain parts the editor deliberately cut or covered.
        if clips.iter().any(|clip| has_draft(&clip.id)) {
            return Err(crate::t("В подборке есть черновики. Сначала экспортируй их и выбери видео во вкладке «Готовые», чтобы сохранить монтаж.").into());
        }
        if let Some(clip) = clips.iter().find(|c| c.file().is_none()) {
            return Err(crate::tf!("Нет файла клипа «{}». Сначала восстанови его.", clip.title));
        }
        Ok(Self {
            clips,
            title: "Подборка".into(),
            format: Format::from_config(&cfg.format),
            cfg: cfg.clone(),
            dragging: None,
            job: None,
            progress: Arc::new(Mutex::new((String::new(), 0.0))),
            result: None,
            error: String::new(),
        })
    }

    /// Возвращает false, когда окно можно закрыть.
    pub(crate) fn processing(&self) -> bool { self.job.is_some() }

    pub(crate) fn poll_background(&mut self) -> bool {
        let pending = self.processing();
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(Ok(clip)) => {
                    self.result = Some(clip);
                    self.job = None;
                }
                Ok(Err(err)) => {
                    self.error = err;
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = crate::t("Сборка подборки прервалась.").into();
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        pending && !self.processing() && !self.error.is_empty()
    }

    pub fn show(&mut self, ctx: &Context, p: &Pal, eng: &Engine) -> bool {
        self.poll_background();
        let busy = self.job.is_some();
        let mut close = false;
        let mut start = false;
        let modal = egui::Modal::new(Id::unique("compilation"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22))
            .show(ctx, |ui| {
                let area = ui.ctx().content_rect().size();
                ui.set_width((area.x - 64.0).clamp(240.0, 520.0));
                w::title(ui, p, crate::t("Собрать подборку"), w::T_TITLE);
                if let Some(clip) = &self.result {
                    w::wrap(ui, p, crate::tf!("Готово: {} · {}", clip.title, crate::subs::stamp(clip.duration)), w::T_TEXT, false);
                    ui.horizontal_wrapped(|ui| {
                        if w::button(ui, p, "Открыть в редакторе", Kind::Accent).clicked() {
                            eng.emit(Event::OpenEditor(clip.clone()));
                            close = true;
                        }
                        if w::button(ui, p, "Закрыть", Kind::Soft).clicked() {
                            close = true;
                        }
                    });
                    return;
                }
                ui.add_space(w::GAP_S);
                let mut move_item = None;
                let mut row_rects = Vec::new();
                ui.add_enabled_ui(!busy, |ui| {
                    crate::w::edit_field(ui,p,true,egui::TextEdit::singleline(&mut self.title).hint_text(crate::t("Название подборки")).desired_width(f32::INFINITY));
                    ui.add_space(w::GAP_XS);
                    let total_duration = self.clips.iter().map(|clip| clip.duration.max(0.0)).sum();
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, crate::t("Порядок клипов"), w::T_TEXT, false);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            w::label(ui, p, crate::tf!("Всего {}", crate::app::fmt_offset(total_duration)), w::T_HINT, true);
                        });
                    });
                    w::modal_scroll((area.y - 340.0).clamp(88.0, 280.0)).id_salt("compilation_order").show(ui, |ui| {
                            for (i, clip) in self.clips.iter().enumerate() {
                                let row = egui::Frame::new().fill(p.field).corner_radius(8).inner_margin(6).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        // Keep the original drag label metrics and number; only the
                                        // grip's drawing comes from the shared app icon family.
                                        let font = egui::TextStyle::Body.resolve(ui.style());
                                        let mark = ui.painter().layout_no_wrap("☰".into(), font.clone(), p.muted).size().x;
                                        let format = egui::TextFormat { font_id: font, color: p.muted, ..Default::default() };
                                        let mut label = egui::text::LayoutJob::default();
                                        label.append("☰", 0., egui::TextFormat { color: egui::Color32::TRANSPARENT, ..format.clone() });
                                        label.append(&format!("  {}", i + 1), 0., format);
                                        let handle = ui.add(egui::Label::new(label).sense(egui::Sense::drag()))
                                            .on_hover_text(crate::t("Потяни, чтобы переставить клип"));
                                        w::icon_hover_for(ui, handle.rect.left_center() + egui::vec2(mark * 0.5, 0.), '\u{eae2}',
                                            (mark + 2.).clamp(9., 16.), p.muted, handle.id, handle.enabled() && handle.hovered() && !handle.dragged());
                                        if handle.hovered() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                                        }
                                        if handle.drag_started() {
                                            self.dragging = Some(i);
                                        }
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if w::button_dim(ui, p, "↓", Kind::Soft, i + 1 < self.clips.len(), true)
                                                .on_hover_text(crate::t("Ниже")).clicked() && i + 1 < self.clips.len() {
                                                move_item = Some((i, i + 1));
                                            }
                                            if w::button_dim(ui, p, "↑", Kind::Soft, i > 0, true)
                                                .on_hover_text(crate::t("Выше")).clicked() && i > 0 {
                                                move_item = Some((i, i - 1));
                                            }
                                            ui.label(RichText::new(crate::subs::stamp(clip.duration)).color(p.muted));
                                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                                ui.add(egui::Label::new(&clip.title).truncate()).on_hover_text(&clip.title);
                                            });
                                        });
                                    });
                                });
                                let visible = row.response.rect.intersect(ui.clip_rect());
                                if visible.is_positive() {
                                    row_rects.push((i, visible));
                                }
                            }
                        });
                    ui.add_space(w::GAP_S);
                    w::label(ui, p, crate::t("Формат"), w::T_TEXT, false);
                    let formats = [Format::Vertical, Format::Horizontal, Format::Both];
                    let mut selected = formats.iter().position(|v| *v == self.format).unwrap_or(0);
                    if w::seg(ui, p, "compilation_format", &["9:16", "16:9", "Оба"], &mut selected) {
                        self.format = formats[selected];
                    }
                });
                if let Some(from) = self.dragging {
                    if let Some(pos) = ui.ctx().pointer_hover_pos() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        if let Some(&(to, row)) = row_rects.iter().find(|(_, r)| r.contains(pos))
                            && from != to {
                            let y = if to > from { row.bottom() } else { row.top() };
                            ui.painter().hline(row.x_range(), y, egui::Stroke::new(2.0, p.accent));
                            if ui.input(|i| i.pointer.any_released()) {
                                move_item = Some((from, to));
                            }
                            }
                    }
                    if !ui.input(|i| i.pointer.primary_down()) {
                        self.dragging = None;
                    }
                }
                if let Some((from, to)) = move_item {
                    move_clip(&mut self.clips, from, to);
                }
                if !self.error.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&self.error).color(p.danger)).wrap());
                }
                if busy {
                    let (label, fraction) = self.progress.lock().unwrap().clone();
                    ui.add(egui::ProgressBar::new(fraction).text(label));
                    ctx.request_repaint_after(Duration::from_millis(120));
                } else if eng.is_busy() {
                    w::label(ui, p, crate::t("Дождись завершения текущей задачи."), w::T_HINT, true);
                }
                ui.add_space(w::GAP_S);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if busy {
                        if w::button(ui, p, "Остановить", Kind::Soft).clicked() {
                            eng.cancel();
                        }
                    } else {
                        let enabled = !eng.is_busy() && !self.title.trim().is_empty();
                        start = w::button_dim(ui, p, "Собрать подборку", Kind::Accent, enabled, false).clicked() && enabled;
                        close = w::button(ui, p, "Отмена", Kind::Soft).clicked();
                    }
                });
            });
        if start {
            self.error.clear();
            let title: String = self.title.trim().chars().take(100).collect();
            let (clips, cfg, format) = (self.clips.clone(), self.cfg.clone(), self.format);
            let (tx, rx) = mpsc::channel();
            self.job = Some(rx);
            let progress = self.progress.clone();
            *progress.lock().unwrap() = (crate::t("Готовлю подборку…").into(), 0.0);
            eng.start(move |e| {
                let report = |label: String, fraction: f64| {
                    *progress.lock().unwrap() = (label.clone(), fraction as f32);
                    e.progress(label, fraction);
                };
                let result = compile(&e, &clips, &title, format, &cfg, &report).and_then(|clip| e.add_clip(clip));
                match &result {
                    Ok(_) => report(crate::t("Подборка готова").into(), 1.0),
                    Err(err) => e.log(crate::tf!("Сборка подборки: {err}")),
                }
                let _ = tx.send(result);
            });
        }
        !(close || (!busy && modal.should_close()))
    }
}

fn move_clip<T>(clips: &mut Vec<T>, from: usize, to: usize) {
    if from != to && from < clips.len() && to < clips.len() {
        let clip = clips.remove(from);
        clips.insert(to, clip);
    }
}


const FPS: u32 = 30;
const SAMPLE_RATE: u32 = 48_000;

struct Input {
    path: String,
    version: store::RecordingVersion,
    dimensions: (u32, u32),
    frames: u64,
    start: f64,
    // Ordinal among audio streams, matching ffmpeg's 0:a:N.
    audio_track: Option<usize>,
}

struct Workspace(PathBuf);

impl Workspace {
    fn new(parent: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let location = parent.join(format!(".подборка-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&location).map_err(|e| e.to_string())?;
        Ok(Self(location))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn frames(duration: f64) -> u64 {
    (duration * f64::from(FPS)).round().max(1.0) as u64
}

fn seconds(frames: u64) -> f64 {
    frames as f64 / f64::from(FPS)
}

fn default_audio(voices: &[crate::cinema::Voice]) -> Option<usize> {
    (!voices.is_empty()).then(|| voices.iter().position(|v| v.default).unwrap_or(0))
}

fn clip_inputs(clip: &Clip) -> Vec<Input> {
    clip.files.iter().filter(|file| Path::new(file).is_file()).filter_map(|path| {
        let version = store::RecordingVersion::capture(path).ok()?;
        let (container_duration, dimensions, voices) = crate::ff::editor_info(path);
        let duration = crate::ff::video_duration_hint(path).unwrap_or(container_duration);
        (duration.is_finite() && duration > 0.0 && dimensions.0 > 0 && dimensions.1 > 0).then(|| Input {
            path: path.clone(),
            version,
            dimensions,
            frames: frames(duration), start: 0.,
            audio_track: default_audio(&voices),
        })
    }).collect()
}

fn closest_input(inputs: &[Input], size: (u32, u32)) -> &Input {
    let desired_ratio = f64::from(size.0) / f64::from(size.1);
    inputs.iter().min_by(|a, b| {
        let distance = |input: &Input| {
            let ratio = f64::from(input.dimensions.0) / f64::from(input.dimensions.1);
            (ratio / desired_ratio).ln().abs()
        };
        distance(a).total_cmp(&distance(b))
    }).expect("validated clip inputs")
}

fn encode_segment(input: &Input, size: (u32, u32), out: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<(), String> {
    let (width, height) = size;
    let frames = input.frames;
    input.version.verify(&input.path)?;
    let samples = frames.checked_mul(u64::from(SAMPLE_RATE / FPS)).ok_or(crate::t("Недопустимая длина фрагмента."))?;
    let video = format!("fps={FPS}:start_time=0,scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p,tpad=stop_mode=clone:stop_duration=0.1,trim=end_frame={frames},setpts=PTS-STARTPTS");
    let audio = format!("aformat=channel_layouts=stereo,aresample={SAMPLE_RATE}:async=1:first_pts=0,apad=whole_len={samples},atrim=end_sample={samples},asetpts=N/SR/TB");

    let mut args = Vec::<String>::new();
    if input.start > 0. {
        args.extend(["-ss".into(), format!("{:.9}",input.start)]);
    }
    args.extend(["-t".into(),format!("{:.9}",seconds(frames)+0.1),"-i".into(),input.path.clone()]);
    if input.audio_track.is_none() {
        args.extend(["-f", "lavfi", "-i", &format!("anullsrc=r=48000:cl=stereo:d={:.6}", seconds(frames) + 0.1)].map(String::from));
    }
    args.extend(["-map".into(), "0:v:0".into(), "-map".into(),
        input.audio_track.map_or_else(|| "1:a:0".into(), |i| format!("0:a:{i}")),
        "-vf".into(), video, "-af".into(), audio]);
    // Все части кодируются одинаково, чтобы их видеопотоки можно было соединить без ещё одного сжатия.
    args.extend(crate::ff::video_args(19, true, false).0);
    args.extend(["-bf", "0", "-c:a", "pcm_s16le", "-f", "nut"].map(String::from));
    args.push(out.to_string_lossy().into_owned());
    let output = crate::ff::run_monitored(&args, stop, Duration::from_secs(2 * 60 * 60), Some((seconds(frames), progress)));
    if crate::ff::ok(&output) {
        input.version.verify(&input.path)
    } else {
        Err(crate::ff::err_text(&output))
    }
}

/// Each part already uses the same dimensions, FPS and PCM format. Encode AAC once for the final file.
fn frame_count<'a>(inputs: impl Iterator<Item = &'a Input>) -> Result<u64, String> {
    inputs.map(|input| input.frames).try_fold(0u64, u64::checked_add)
        .filter(|&n| n > 0).ok_or_else(|| crate::t("Некорректная длительность подборки.").into())
}

fn join_segments(work: &Path, inputs: &[&Input], out: &Path, stop: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<(), String> {
    let list = work.join("clips.ffconcat");
    let mut contents = String::from("ffconcat version 1.0\n");
    for (i, input) in inputs.iter().enumerate() {
        contents.push_str(&format!("file part_{i:06}.nut\nduration {:.9}\n", seconds(input.frames)));
    }
    std::fs::write(&list, contents).map_err(|e| e.to_string())?;
    let duration = seconds(frame_count(inputs.iter().copied())?);
    let mut args = ["-f", "concat", "-safe", "1", "-i", &list.to_string_lossy(),
        "-map", "0:v:0", "-map", "0:a:0", "-c:v", "copy"].map(String::from).to_vec();
    args.extend(crate::ff::EXPORT_AAC.map(String::from));
    args.extend(["-movflags", "+faststart", &out.to_string_lossy()].map(String::from));
    let res = crate::ff::run_monitored(&args, stop, Duration::from_secs(3600), Some((duration, progress)));
    if crate::ff::ok(&res) {
        Ok(())
    } else {
        Err(crate::ff::err_text(&res))
    }
}

pub(crate) fn assemble(parts:&[crate::editor_ui::sequence::Part], size:(u32,u32), out:&Path, stop:&AtomicBool, mut progress:impl FnMut(f64)) -> Result<(),String>{
    let work=Workspace::new(out.parent().ok_or(crate::t("Недоступен каталог монтажа"))?)?;
    let inputs: Vec<_> = parts.iter().map(|p| Ok::<_, String>(Input {
        version: store::RecordingVersion::capture(&p.path)?,
        path: p.path.clone(),
        dimensions: size,
        frames: p.len,
        start: seconds(p.start),
        audio_track: p.audio,
    })).collect::<Result<_, _>>()?;
    let total = frame_count(inputs.iter())? as f64;
    let mut done=0.;
    for (i,input) in inputs.iter().enumerate(){
        if stop.load(std::sync::atomic::Ordering::Relaxed){return Err(crate::t("Отменено").into())}
        let part=work.0.join(format!("part_{i:06}.nut"));
        encode_segment(input,size,&part,stop,&mut |t|progress(0.9*(done+t*input.frames as f64)/total))?;
        done+=input.frames as f64;
    }
    if stop.load(std::sync::atomic::Ordering::Relaxed){return Err(crate::t("Отменено").into())}
    let joined=work.0.join("joined.mp4");
    join_segments(&work.0,&inputs.iter().collect::<Vec<_>>(),&joined,stop,&mut |t|progress(0.9+0.1*t))?;
    if stop.load(std::sync::atomic::Ordering::Relaxed){return Err(crate::t("Отменено").into())}
    std::fs::rename(joined,out).map_err(|e|e.to_string())
}

fn publish_outputs(clip: &mut Clip, complete: &[(PathBuf, PathBuf, f64)]) -> Result<(), String> {
    for (stage, target, _) in complete {
        if let Err(err) = store::publish_created(stage, target) {
            // Roll back only a file this transaction still owns. Never infer
            // ownership from the path or remove a colliding existing file.
            for owned in clip.owned_media() {
                let _ = owned.remove_owned();
            }
            return Err(crate::tf!("Не удалось сохранить подборку. {}", store::disk_hint(&err)));
        }
        clip.files.push(target.to_string_lossy().into_owned());
        let _ = clip.claim_created_file(target);
    }
    clip.src = clip.files.last().cloned().unwrap_or_default();
    Ok(())
}

fn compile(eng: &Engine, clips: &[Clip], title: &str, format: Format, cfg: &Config, report: &dyn Fn(String, f64)) -> Result<Clip, String> {
    let ff_step = |step: String| report(step, 0.01);
    crate::ff::ensure_ffmpeg(&ff_step)?;
    report(crate::t("Подборка: проверяю файлы").into(), 0.02);
    let mut prepared = Vec::with_capacity(clips.len());
    for clip in clips {
        if eng.stopped() {
            return Err(crate::t("Сборка остановлена.").into());
        }
        let inputs = clip_inputs(clip);
        if inputs.is_empty() {
            return Err(crate::tf!("Не удалось открыть «{}».", clip.title));
        }
        prepared.push(inputs);
    }

    let folder = Path::new(&cfg.out_dir).join("Подборки");
    let work = Workspace::new(&folder)?;
    let name = store::safe_name(title).trim_end_matches(['.', ' ']).chars().take(64).collect::<String>();
    let title_part = if name.is_empty() { "Подборка" } else { &name };
    let title_part = match clips.first() {
        Some(first) if clips.iter().all(|c| c.login == first.login) => store::layout::named(&first.login, title_part),
        _ => title_part.to_string(),
    };
    let batch = format!("{title_part}_{}_{:08x}", chrono::Local::now().format("%Y%m%d_%H%M%S"), rand::random::<u32>());
    let formats = format.dimensions(cfg.quality);
    let mut completed: Vec<(PathBuf, PathBuf, f64)> = Vec::new();
    for (i, size) in formats.iter().copied().enumerate() {
        let inputs: Vec<_> = prepared.iter().map(|inputs| closest_input(inputs, size)).collect();
        let total_frames = frame_count(inputs.iter().copied())?;
        let mut processed_frames = 0;
        let output_folder = work.0.join(format!("mode_{i}"));
        std::fs::create_dir(&output_folder).map_err(|e| e.to_string())?;
        let overall = |part: f64| 0.02 + 0.96 * (i as f64 + part) / formats.len() as f64;
        for (index, input) in inputs.iter().enumerate() {
            if eng.stopped() {
                return Err(crate::t("Сборка остановлена.").into());
            }
            let part = output_folder.join(format!("part_{index:06}.nut"));
            let progress = &mut |value: f64| {
                let fraction = (processed_frames as f64 + value * input.frames as f64) / total_frames as f64;
                report(crate::tf!("Подборка: клип {} из {}", index + 1, clips.len()), overall(0.85 * fraction));
            };
            progress(0.0);
            encode_segment(input, size, &part, &eng.stop, progress)
                .map_err(|e| crate::tf!("Клип «{}»: {e}", clips[index].title))?;
            processed_frames += input.frames;
        }
        let stage = output_folder.join("output.mp4");
        join_segments(&output_folder, &inputs, &stage, &eng.stop, &mut |value| {
            report(crate::t("Подборка: сохраняю видео").into(), overall(0.85 + 0.15 * value));
        })?;
        let duration = crate::ff::video_duration_hint(&stage.to_string_lossy()).unwrap_or_else(|| crate::ff::media_duration(&stage.to_string_lossy()));
        if !crate::export_queue::verification::duration_matches(seconds(total_frames), duration) {
            return Err(crate::t("Длительность подборки не совпала с монтажом. Проверь исходные файлы.").into());
        }
        let suffix = if size.1 > size.0 { "_9x16" } else { "" };
        completed.push((stage, folder.join(format!("{batch}{suffix}.mp4")), duration));
    }

    if eng.stopped() {
        return Err(crate::t("Сборка остановлена.").into());
    }
    let id = format!("{:016x}", rand::random::<u64>());
    let mut clip = Clip {
        id,
        duration: completed[0].2,
        source: "Подборка".into(),
        title: title.into(),
        desc: title.into(),
        ..Default::default()
    };
    clip.rest.insert("compilation".into(), true.into());
    // One card represents one snapshot. Recheck even the inputs that were
    // only used by the first format, before committing either output.
    for size in formats {
        for alternatives in &prepared {
            let input = closest_input(alternatives, size);
            input.version.verify(&input.path)?;
        }
    }
    publish_outputs(&mut clip, &completed)?;
    for file in clip.files.clone() {
        let description = Path::new(&file).with_extension("txt");
        match store::write_description(&description, &clip.desc) {
            Ok(()) => { let _ = clip.claim_created_file(&description); }
            Err(err) => eng.log(crate::tf!("Подборка без файла описания. {}", store::disk_hint(&err))),
        }
    }
    Ok(clip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires installed FFmpeg and ffprobe"]
    fn ffmpeg_compilation_preserves_order_duration_and_default_audio() {
        assert!(crate::ff::ffmpeg().is_some(), "FFmpeg must be installed before the test");
        let work = Workspace::new(&std::env::temp_dir()).unwrap();
        let red = work.0.join("red.mp4");
        let blue = work.0.join("blue.mp4");
        let run = |args: &[&str]| {
            let output = crate::ff::run(args);
            assert!(crate::ff::ok(&output), "{}", crate::ff::err_text(&output));
            output.stdout
        };
        run(&["-f", "lavfi", "-i", "color=c=red:s=320x180:r=30:d=0.7",
            "-f", "lavfi", "-i", "sine=frequency=432:sample_rate=48000:duration=0.7",
            "-f", "lavfi", "-i", "sine=frequency=864:sample_rate=48000:duration=0.7",
            "-map", "0:v:0", "-map", "1:a:0", "-map", "2:a:0",
            "-disposition:a:0", "0", "-disposition:a:1", "default",
            "-c:v", "libx264", "-c:a", "aac", &red.to_string_lossy()]);
        run(&["-f", "lavfi", "-i", "color=c=blue:s=180x320:r=30:d=0.5",
            "-c:v", "libx264", "-an", &blue.to_string_lossy()]);
        let clips: Vec<_> = [red, blue].into_iter().map(|path| Clip {
            title: path.file_stem().unwrap().to_string_lossy().into_owned(),
            files: vec![path.to_string_lossy().into_owned()],
            ..Default::default()
        }).collect();

        let cfg = Config {
            out_dir: work.0.to_string_lossy().into_owned(),
            quality: 480,
            ..Default::default()
        };
        let store = Arc::new(Mutex::new(store::Store { cfg: cfg.clone(), clips: Vec::new() }));
        let eng = Engine::new(store, crossbeam_channel::unbounded().0);
        let clip = compile(&eng, &clips, "Два клипа", Format::Both, &cfg, &|_, _| {}).unwrap();
        assert_eq!(clip.files.len(), 2);
        assert_eq!(clip.owned_media().len(), 4);
        assert!(clip.owned_media().iter().all(|m| m.still_owned().unwrap()));
        assert!((clip.duration - 1.2).abs() < 0.015, "{}", clip.duration);

        for (file, dimensions) in clip.files.iter().zip(Format::Both.dimensions(480)) {
            let (duration, frame, has_audio) = crate::ff::probe(file);
            assert_eq!(frame, dimensions);
            assert!(has_audio);
            assert!((duration - 1.2).abs() < 0.025, "{duration}");
            let color_at = |time| run(&["-ss", time, "-i", file, "-an", "-frames:v", "1",
                "-vf", "crop=2:2,scale=1:1,format=rgb24", "-f", "rawvideo", "pipe:1"]);
            let red = color_at("0.20");
            let blue = color_at("0.95");
            assert!(red[0] > 170 && red[2] < 50, "{red:?}");
            assert!(blue[2] > 170 && blue[0] < 50, "{blue:?}");

            let pcm_at = |time| {
                let samples = run(&["-ss", time, "-i", file, "-vn", "-t", "0.12",
                    "-ac", "1", "-f", "s16le", "pipe:1"]);
                assert!(samples.len() >= 10_000);
                samples.chunks_exact(2)
                    .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
                    .collect::<Vec<_>>()
            };
            let audio = pcm_at("0.30");
            assert!(audio.iter().map(|p| p.unsigned_abs()).max().unwrap() > 1000);
            let crossings = audio.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count();
            let frequency = crossings as f64 * 48_000. / audio.len() as f64;
            assert!((845. ..=885.).contains(&frequency), "joined {frequency:.1} Hz instead of default 864 Hz");
            assert!(pcm_at("0.92").iter().all(|p| p.unsigned_abs() < 20));
        }

        // Replace clip 1 after the first cut. No format of the second batch should escape.
        let replaced = std::cell::Cell::new(false);
        let result = compile(&eng, &clips, "Разные исходники", Format::Both, &cfg, &|step, _| {
            if step.contains("клип 2 из 2") && !replaced.replace(true) {
                std::fs::copy(&clips[1].files[0], &clips[0].files[0]).unwrap();
            }
        });
        assert!(replaced.get());
        assert!(result.err().is_some_and(|s| s.contains("изменилась")));
        assert_eq!(std::fs::read_dir(work.0.join("Подборки")).unwrap().count(), 4);
    }
    #[test]
    fn compilation_refuses_drafts_in_mixed_selection_before_reading_sources() {
        let clips = ["done", "draft"].map(|id| Clip { id: id.into(), ..Default::default() });
        let result = Dialog::new(clips.into(), &Config::default(), |id| id == "draft");
        assert!(result.err().is_some_and(|hint| hint.contains("Готовые")));
    }

    #[test]
    fn compilation_publication_does_not_overwrite_a_collision_and_rolls_back_owned_first_file() {
        let work = Workspace::new(&std::env::temp_dir()).unwrap();
        let one = work.0.join("first.staged");
        let two = work.0.join("second.staged");
        let created = work.0.join("new.mp4");
        let occupied = work.0.join("occupied.mp4");
        std::fs::write(&one, "new first").unwrap();
        std::fs::write(&two, "new second").unwrap();
        std::fs::write(&occupied, "pre-existing").unwrap();
        let mut clip = Clip::default();
        assert!(publish_outputs(&mut clip, &[(one, created.clone(), 1.), (two, occupied.clone(), 1.)]).is_err());
        assert_eq!(std::fs::read_to_string(occupied).unwrap(), "pre-existing");
        assert!(!created.exists());
    }

    #[test]
    fn compilation_audio_falls_back_to_first_only_if_no_stream_is_default() {
        use crate::cinema::Voice;
        assert_eq!(default_audio(&[]), None);
        assert_eq!(default_audio(&[Voice::default()]), Some(0));
        assert_eq!(default_audio(&[Voice::default(), Voice { default: true, ..Voice::default() }]), Some(1));
    }

    #[test]
    fn reordering_uses_the_visible_destination() {
        let mut clips = vec!["a", "b", "c"];
        move_clip(&mut clips, 0, 2);
        assert_eq!(clips, ["b", "c", "a"]);
        move_clip(&mut clips, 2, 0);
        assert_eq!(clips, ["a", "b", "c"]);
    }

    #[test]
    fn format_and_frame_duration() {
        assert_eq!(Format::Both.dimensions(1080), [(1080, 1920), (1920, 1080)]);
        assert_eq!(Format::Horizontal.dimensions(720), [(1280, 720)]);
        assert_eq!(frames(1.25), 38);
        assert_eq!(seconds(frames(1.0)), 1.0);
    }
}

