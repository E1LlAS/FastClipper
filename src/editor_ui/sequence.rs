use super::*;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver, TryRecvError};

const RATE: f64 = 30.;
fn frame(t: f64) -> u64 {
    (t * RATE).round() as u64
}
fn sec(n: u64) -> f64 {
    n as f64 / RATE
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Part {
    pub path: String,
    pub start: u64,
    pub len: u64,
    pub audio: Option<usize>,
    size: (u32, u32),
    max: u64,
    id: SourceId,
    // Source coordinates in the edit before this transaction, for overlay edits.
    #[serde(skip)]
    old: Option<u64>,
}
impl Part {
    fn name(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn slice(&self, offset: u64, len: u64) -> Self {
        let mut p = self.clone();
        p.start += offset;
        p.len = len;
        p.old = p.old.map(|x| x + offset);
        p
    }
    fn from(e: &Edit, id: SourceId) -> Self {
        let max = frame(e.dur).max(1);
        Self {
            path: e.path.clone(),
            start: 0,
            len: max,
            max,
            size: e.size,
            id,
            audio: e.has_audio.then_some(e.audio_track.unwrap_or(0)),
            old: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Reel {
    pub(super) original: String,
    pub(super) duration: f64,
    pub(super) proof: SourceId,
    parts: Vec<Part>,
}
pub(super) fn original(e: &Edit) -> &str {
    e.reel.as_ref().map_or(&e.path, |r| &r.original)
}
pub(super) fn media(e: &Edit) -> crate::history::Media {
    let mut m = crate::history::Media::from_edit(e);
    if let Some(r) = &e.reel {
        m.duration = r.duration;
    }
    m
}
pub(super) fn boundaries(e: &Edit) -> impl Iterator<Item = f64> + '_ {
    e.reel
        .iter()
        .flat_map(|r| r.parts.iter().take(r.parts.len().saturating_sub(1)))
        .scan(0u64, |n, p| {
            *n += p.len;
            Some(sec(*n))
        })
}
#[derive(Clone, PartialEq)]
struct Line {
    parts: Vec<Part>,
    cursor: u64,
    selection: usize,
}
impl Line {
    fn total(&self) -> u64 {
        self.parts.iter().map(|p| p.len).sum()
    }
    fn start(&self, i: usize) -> u64 {
        self.parts[..i].iter().map(|p| p.len).sum()
    }
    fn select(&mut self, i: usize) {
        self.selection = i.min(self.parts.len() - 1);
        self.cursor = self.start(self.selection);
    }
    fn seek(&mut self, n: u64) {
        self.cursor = n.min(self.total());
        let mut end = 0;
        self.selection = self
            .parts
            .iter()
            .position(|p| {
                end += p.len;
                self.cursor < end
            })
            .unwrap_or(self.parts.len() - 1);
    }
    fn split(&mut self) -> usize {
        self.seek(self.cursor);
        let i = self.selection;
        let p = &self.parts[i];
        let a = self.cursor - self.start(i);
        if a == 0 {
            return i;
        }
        if a >= p.len {
            return i + 1;
        }
        let halves = [p.slice(0, a), p.slice(a, p.len - a)];
        self.parts.splice(i..=i, halves);
        self.selection = i + 1;
        i + 1
    }
    fn insert(&mut self, parts: Vec<Part>) {
        let i = self.split();
        self.parts.splice(i..i, parts);
        self.select(i);
    }
    fn remove(&mut self) {
        if self.parts.len() > 1 {
            self.parts.remove(self.selection);
            self.select(self.selection);
        }
    }
    fn reorder(&mut self, to: usize) {
        let p = self.parts.remove(self.selection);
        self.parts.insert(to, p);
        self.select(to);
    }
    fn trim(&mut self, left: bool, n: u64) {
        let i = self.selection;
        let p = &mut self.parts[i];
        if left {
            let end = p.start + p.len;
            let next = n.min(end - 1);
            p.old = p
                .old
                .map(|x| x.saturating_add(next).saturating_sub(p.start));
            p.start = next;
            p.len = end - next;
        } else {
            p.len = n.clamp(p.start + 1, p.max) - p.start;
        }
        self.cursor = self.start(i) + if left { 0 } else { self.parts[i].len - 1 };
    }
    fn new(e: &Edit, id: SourceId, cursor: f64) -> Self {
        let src = e
            .reel
            .as_ref()
            .map_or_else(|| vec![Part::from(e, id)], |r| r.parts.clone());
        let mut parts = vec![];
        let mut pos = 0;
        for p in src {
            let left = frame(e.a).max(pos);
            let right = frame(e.b).min(pos + p.len);
            if left < right {
                let mut segment = p.slice(left - pos, right - left);
                segment.old = Some(left);
                parts.push(segment);
            }
            pos += p.len;
        }
        let mut line = Self {
            parts,
            cursor: 0,
            selection: 0,
        };
        if !line.parts.is_empty() {
            line.seek(frame(cursor - e.a));
        }
        line
    }
}

// The original files stay untouched. Each commit is built once, from original
// in/out points. Preview, voice, analysis and export read the same time base.
fn assemble(
    mut e: Edit,
    line: Line,
    root: &Path,
    stop: &AtomicBool,
    progress: &std::sync::atomic::AtomicU32,
) -> Result<Edit, String> {
    let mut locks = HashMap::new();
    for p in &line.parts {
        if p.len == 0 || p.start.checked_add(p.len).is_none_or(|n| n > p.max) {
            return Err("Проверь границы фрагмента".into());
        }
        if !locks.contains_key(&p.path) {
            locks.insert(
                &p.path,
                (
                    draft_source::lock_source(Path::new(&p.path), Some(&p.id), stop)?,
                    &p.id,
                ),
            );
        } else if locks[&p.path].1 != &p.id {
            return Err("Исходник изменился.".into());
        }
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let out = root.join(format!("track-{:032x}.mp4", rand::random::<u128>()));
    let size = (e.size.0 & !1, e.size.1 & !1);
    crate::compilation::assemble(&line.parts, size, &out, stop, |t| {
        progress.store((t * 100.) as u32, Ordering::Relaxed)
    })?;
    let result = PreparedMedia::read(&out.to_string_lossy(), false, stop);
    let media = match result {
        Ok(m)
            if (m.duration() - sec(line.total())).abs() < 0.1 && !stop.load(Ordering::Acquire) =>
        {
            m
        }
        _ => {
            let _ = std::fs::remove_file(out);
            return Err("Сборка остановлена или не все кадры прочитаны. Монтаж сохранён.".into());
        }
    };
    let original = original(&e).to_owned();
    let duration = media_duration(&e);
    remap(&mut e, &line);
    e.reel = Some(Reel {
        original,
        duration,
        proof: media.source().clone(),
        parts: line.parts,
    });
    e.path = media.path().to_string();
    e.has_audio = true;
    e.audio_track = None;
    e.src_ss = None;
    Ok(e)
}
fn media_duration(e: &Edit) -> f64 {
    e.reel.as_ref().map_or(e.dur, |r| r.duration)
}

fn remap(e: &mut Edit, line: &Line) {
    let mut spans: Vec<(f64, f64, f64)> = vec![];
    let mut new = 0.;
    for p in &line.parts {
        if let Some(old) = p.old {
            let a = sec(old) - e.a;
            let b = a + sec(p.len);
            if let Some(last) = spans.last_mut().filter(|last| {
                (last.1 - a).abs() < 0.00001 && (last.2 + last.1 - last.0 - new).abs() < 0.00001
            }) {
                last.1 = b;
            } else {
                spans.push((a, b, new));
            }
        }
        new += sec(p.len);
    }
    let map = |a: f64, b: f64| -> Vec<(f64, f64)> {
        spans
            .iter()
            .filter_map(|&(l, r, t)| {
                let x = a.max(l);
                let y = b.min(r);
                (y - x > 0.00001).then_some((t + x - l, t + y - l))
            })
            .collect()
    };
    macro_rules! timed {
        ($items:expr) => {
            $items = std::mem::take(&mut $items)
                .into_iter()
                .flat_map(|v| {
                    map(v.t0, v.t1).into_iter().map(move |(t0, t1)| {
                        let mut item = v.clone();
                        item.t0 = t0;
                        item.t1 = t1;
                        item
                    })
                })
                .collect();
            $items.sort_by(|a, b| a.t0.total_cmp(&b.t0));
        };
    }
    timed!(e.ranges);
    timed!(e.subs);
    let span = e.span();
    macro_rules! regions {
        ($items:expr) => {
            $items = std::mem::take(&mut $items)
                .into_iter()
                .flat_map(|v| {
                    if v.length.is_none() && v.at <= 0. {
                        return vec![v];
                    }
                    map(v.at, v.length.map_or(span, |d| v.at + d))
                        .into_iter()
                        .map(|(a, b)| {
                            let mut item = v.clone();
                            item.at = a;
                            item.length = Some(b - a);
                            item
                        })
                        .collect()
                })
                .collect();
        };
    }
    regions!(e.texts);
    regions!(e.blurs);
    for b in &mut e.blurs {
        if b.auto {
            b.review = true;
        }
    }
    let point = |x: f64| {
        spans
            .iter()
            .find(|&&(l, r, _)| l <= x && x < r)
            .map(|&(l, _, t)| t + x - l)
    };
    e.banners.retain_mut(|b| {
        if let Some(at) = point(b.t) {
            b.t = at;
            true
        } else {
            false
        }
    });
    if let Some(m) = &mut e.music {
        m.at = point(m.at).unwrap_or(0.);
    }
    if !e.scenes.is_empty() {
        e.save_scene();
        let mut scenes = vec![];
        for &(a, b, t) in &spans {
            let mut base = e.scenes[e.scene_at(e.a + a)].clone();
            base.at = t;
            base.camera_tween = None;
            scenes.push(base);
            for s in &e.scenes {
                if s.at > e.a + a && s.at < e.a + b {
                    let mut x = s.clone();
                    x.at = t + s.at - e.a - a;
                    x.camera_tween = None;
                    scenes.push(x);
                }
            }
        }
        if let Some(first) = scenes.first_mut() {
            first.at = 0.;
            e.rects = first.rects.clone();
        }
        e.scenes = scenes;
        e.scene = 0;
    }
    e.words.clear();
    e.speech_origin = None;
    e.speech_signals.clear();
    e.visual_coverage = None;
    e.a = 0.;
    e.b = sec(line.total());
    e.dur = e.b;
}

enum Done {
    Insert(Vec<Part>),
    Built(Box<Edit>),
}
struct Job {
    rx: Receiver<Result<Done, String>>,
    stop: Arc<AtomicBool>,
    percent: Arc<std::sync::atomic::AtomicU32>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
pub(super) struct Board {
    line: Line,
    undo: Vec<Line>,
    redo: Vec<Line>,
    job: Option<Job>,
    note: String,
    player: Player,
    texture: Option<TextureHandle>,
    shown: Option<(usize, u64)>,
    grab: Option<(Line, bool, f32)>,
    zoom: f32,
}
impl Drop for Board {
    fn drop(&mut self) {
        self.player.stop();
    }
}
impl Board {
    fn change(&mut self, f: impl FnOnce(&mut Line)) {
        let prev = self.line.clone();
        f(&mut self.line);
        if prev.parts != self.line.parts {
            self.record(prev);
        }
    }
    fn record(&mut self, prev: Line) {
        self.undo.push(prev);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.shown = None;
        self.note.clear();
    }
    fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(line) = from.pop() {
            to.push(std::mem::replace(&mut self.line, line));
            self.shown = None;
        }
    }
    fn worker(
        &mut self,
        ctx: egui::Context,
        work: impl FnOnce(&AtomicBool, &std::sync::atomic::AtomicU32) -> Result<Done, String>
        + Send
        + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(std::sync::atomic::AtomicU32::new(0));
        self.job = Some(Job {
            rx,
            stop: stop.clone(),
            percent: percent.clone(),
        });
        self.note.clear();
        std::thread::spawn(move || {
            let _ = tx.send(work(&stop, &percent));
            ctx.request_repaint();
        });
    }
    fn files(&mut self, ctx: egui::Context, files: Vec<PathBuf>) {
        self.worker(ctx, move |stop, pct| {
            let mut result = vec![];
            for (i, file) in files.iter().enumerate() {
                let m = PreparedMedia::read(&file.to_string_lossy(), true, stop)?;
                let mut p = Part::from(&m.opened, m.source().clone());
                if !m.voices.is_empty() {
                    p.audio = Some(m.voices.iter().position(|v| v.default).unwrap_or(0));
                }
                result.push(p);
                pct.store(((i + 1) * 100 / files.len()) as u32, Ordering::Relaxed);
            }
            Ok(Done::Insert(result))
        });
    }
    fn preview(&mut self, ui: &mut Ui, p: &Pal) {
        let i = self.line.selection;
        let part = &self.line.parts[i];
        let at = part.start + (self.line.cursor - self.line.start(i)).min(part.len - 1);
        if self.shown != Some((i, at)) {
            if self.player.path != part.path {
                self.texture = None;
                self.player.open(&part.path, part.size);
            }
            self.player.seek(sec(at));
            self.shown = Some((i, at));
        }
        if let Some(f) = self.player.poll() {
            let im = ColorImage::from_rgb([f.w, f.h], &f.rgb);
            self.texture = Some(ui.ctx().load_texture(
                "sequence_preview",
                im,
                TextureOptions::LINEAR,
            ));
        }
        if self.player.pending_frame() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(32));
        }
        let h = (ui.ctx().content_rect().height() * 0.30).clamp(96., 310.);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        ui.painter().rect_filled(r, 9, Color32::BLACK);
        if let Some(t) = &self.texture {
            let s = t.size_vec2();
            let sz = s * (r.width() / s.x).min(r.height() / s.y);
            ui.painter().image(
                t.id(),
                Rect::from_center_size(r.center(), sz),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        ui.horizontal(|ui| {
            w::title(
                ui,
                p,
                format!(
                    "{} / {}",
                    w::time_label(sec(self.line.cursor), 2),
                    w::time_label(sec(self.line.total()), 2)
                ),
                w::T_TEXT,
            );
            ui.label(egui::RichText::new(format!("{} · {}", i + 1, part.name())).color(p.muted))
                .on_hover_text(&part.path);
        });
    }
    fn strip(&mut self, ui: &mut Ui, p: &Pal) {
        let width = ui.available_width() * self.zoom;
        egui::ScrollArea::horizontal()
            .id_salt("splice")
            .max_height(72.)
            .show(ui, |ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(width, 60.), Sense::click_and_drag());
                let paint = ui.painter_at(r);
                let k = r.width() / self.line.total() as f32;
                let x = |n: u64| r.left() + k * n as f32;
                let mut pos = 0;
                let mut edge = None;
                for (i, part) in self.line.parts.iter().enumerate() {
                    let b = Rect::from_min_max(
                        pos2(x(pos), r.top() + 7.),
                        pos2(x(pos + part.len), r.bottom() - 5.),
                    );
                    pos += part.len;
                    if !ui.is_rect_visible(b) {
                        continue;
                    }
                    let selected = i == self.line.selection;
                    let bg = if selected { p.accent } else { p.soft_hover };
                    let fg = if selected { p.on_accent } else { p.text };
                    paint.rect_filled(b, 5, bg);
                    paint.rect_stroke(b, 5, Stroke::new(1., p.card), StrokeKind::Inside);
                    if b.width() > 32. {
                        let text = paint.with_clip_rect(b.shrink(7.).intersect(ui.clip_rect()));
                        text.text(
                            b.left_center() + vec2(11., -8.),
                            Align2::LEFT_CENTER,
                            part.name(),
                            w::fb(13.),
                            fg,
                        );
                        text.text(
                            b.left_center() + vec2(11., 9.),
                            Align2::LEFT_CENTER,
                            format!("{:.2} с", sec(part.len)),
                            w::f(11.),
                            fg,
                        );
                    }
                    if selected && b.width() > 19. {
                        for left in [true, false] {
                            let hx = if left { b.left() + 5. } else { b.right() - 5. };
                            paint.rect_filled(
                                Rect::from_center_size(pos2(hx, b.center().y), vec2(2., 21.)),
                                1,
                                fg,
                            );
                            if resp.hover_pos().is_some_and(|pt| (pt.x - hx).abs() < 5.) {
                                edge = Some(left);
                            }
                        }
                    }
                }
                let cx = x(self.line.cursor).clamp(r.left() + 1., r.right() - 1.);
                paint.line_segment(
                    [pos2(cx, r.top()), pos2(cx, r.bottom())],
                    Stroke::new(2., p.danger),
                );
                paint.circle_filled(pos2(cx, r.top() + 4.), 4., p.danger);
                if edge.is_some() || self.grab.is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if let Some(pt) = resp.interact_pointer_pos() {
                    if resp.is_pointer_button_down_on()
                        && self.grab.is_none()
                        && !resp.dragged()
                        && let Some(left) = edge
                    {
                        self.grab = Some((self.line.clone(), left, pt.x));
                    }
                    if let Some((before, left, at)) = &self.grab {
                        let scale = width / before.total() as f32;
                        let item = &before.parts[before.selection];
                        let anchor = if *left {
                            item.start
                        } else {
                            item.start + item.len
                        };
                        self.line = before.clone();
                        self.line.trim(
                            *left,
                            (anchor as f64 + ((pt.x - at) / scale).round() as f64).max(0.) as u64,
                        );
                    } else if resp.clicked() || resp.dragged() {
                        let mut n = ((pt.x - r.left()) / k).round() as u64;
                        if !ui.input(|s| s.modifiers.alt) {
                            let mut sum = 0;
                            for a in &self.line.parts {
                                sum += a.len;
                                if n.abs_diff(sum) as f32 * k < 5. {
                                    n = sum;
                                    break;
                                }
                            }
                        }
                        self.line.seek(n);
                    }
                }
                if !resp.is_pointer_button_down_on()
                    && let Some((before, _, _)) = self.grab.take()
                    && before.parts != self.line.parts
                {
                    self.record(before);
                }
            });
    }
    fn controls(&mut self, ui: &mut Ui, p: &Pal, edit: &Edit, apply: bool) -> bool {
        if let Some(job) = &self.job {
            ui.add(
                egui::ProgressBar::new(job.percent.load(Ordering::Relaxed) as f32 / 100.)
                    .show_percentage(),
            );
            if w::button(ui, p, "Остановить", Kind::Soft).clicked() {
                job.stop.store(true, Ordering::Release);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(80));
            return false;
        }
        self.preview(ui, p);
        self.strip(ui, p);
        let i = self.line.selection;
        let last = self.line.parts.len() - 1;
        let offset = self.line.cursor - self.line.start(i);
        let part = self.line.parts[i].clone();
        let (undo, redo, del, split, step) = ui.input_mut(|input| {
            use egui::{Key, Modifiers as M};
            (
                input.consume_key(M::COMMAND, Key::Z),
                input.consume_key(M::COMMAND | M::SHIFT, Key::Z),
                input.consume_key(M::NONE, Key::Delete),
                input.consume_key(M::COMMAND, Key::B),
                if input.consume_key(M::NONE, Key::ArrowLeft) {
                    -1
                } else if input.consume_key(M::NONE, Key::ArrowRight) {
                    1
                } else {
                    0
                },
            )
        });
        let mut files = None;
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Вставить видео", Kind::Accent)
                .on_hover_text("Вставка в позицию курсора со сдвигом правой части")
                .clicked()
            {
                files = rfd::FileDialog::new()
                    .add_filter("Видео", edit::VID_EXT)
                    .pick_files();
            }
            let can = offset > 0 && offset < part.len;
            if (btn_if(ui, p, "Разделить", Kind::Soft, can)
                .on_hover_text("Ctrl+B")
                .clicked()
                || split)
                && can
            {
                self.change(|l| {
                    l.split();
                });
            }
            if w::button(ui, p, "Дублировать", Kind::Soft).clicked() {
                self.change(|l| {
                    l.parts.insert(i + 1, part.clone());
                    l.select(i + 1);
                });
            }
            if (btn_if(ui, p, "Удалить", Kind::Ghost, last > 0).clicked() || del) && last > 0
            {
                self.change(Line::remove);
            }
            if btn_if(ui, p, "Отменить", Kind::Soft, !self.undo.is_empty()).clicked() || undo
            {
                self.history(false);
            }
            if btn_if(ui, p, "Вернуть", Kind::Soft, !self.redo.is_empty()).clicked() || redo
            {
                self.history(true);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "В начало", Kind::Soft).clicked() {
                self.line.seek(0);
            }
            if w::button(ui, p, "В конец", Kind::Soft).clicked() {
                self.line.seek(self.line.total());
            }
            if w::button(ui, p, "‹", Kind::Soft)
                .on_hover_text("На кадр назад")
                .clicked()
                || step < 0
            {
                self.line.seek(self.line.cursor.saturating_sub(1));
            }
            if w::button(ui, p, "›", Kind::Soft)
                .on_hover_text("На кадр вперёд")
                .clicked()
                || step > 0
            {
                self.line.seek(self.line.cursor + 1);
            }
            if w::button(ui, p, "−", Kind::Soft).clicked() {
                self.zoom = (self.zoom / 2.).max(1.);
            }
            if w::button(ui, p, "+", Kind::Soft).clicked() {
                self.zoom = (self.zoom * 2.).min(64.);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if btn_if(ui, p, "Левее", Kind::Soft, i > 0).clicked() {
                self.change(|l| l.reorder(i - 1));
            }
            if btn_if(ui, p, "Правее", Kind::Soft, i < last).clicked() {
                self.change(|l| l.reorder(i + 1));
            }
            if btn_if(
                ui,
                p,
                "Начало здесь",
                Kind::Soft,
                offset > 0 && offset < part.len,
            )
            .clicked()
            {
                self.change(|l| l.trim(true, part.start + offset));
            }
            if btn_if(ui, p, "Конец здесь", Kind::Soft, offset + 1 < part.len).clicked() {
                self.change(|l| l.trim(false, part.start + offset + 1));
            }
        });
        w::wrap(
            ui,
            p,
            "Тяни края фрагмента для обрезки. Курсор прилипает к стыкам. Alt отключает привязку. Сборка — 30 кадр/с.",
            w::T_HINT,
            true,
        );
        if !self.note.is_empty() {
            ui.colored_label(p.danger, &self.note);
        }

        if let Some(list) = files {
            self.files(ui.ctx().clone(), list);
        } else if apply {
            let e = edit.clone();
            let line = self.line.clone();
            let dir = store::app_dir().join("timeline");
            self.worker(ui.ctx().clone(), move |stop, progress| {
                assemble(e, line, &dir, stop, progress).map(|e| Done::Built(Box::new(e)))
            });
        }
        false
    }
}

impl EditorUi {
    pub(super) fn start_board(&mut self) {
        if self.exporting.is_some() {
            self.say("Дождись завершения экспорта.");
            return;
        }
        let Some(id) = self.active_source.clone() else {
            self.say("Сначала открой видео.");
            return;
        };
        let line = Line::new(&self.e, id, self.player.now_pos());
        if line.parts.is_empty() {
            self.say("Слишком короткий фрагмент.");
            return;
        }
        self.stop_player();
        self.commit_step();
        self.timeline_tools.open = None;
        self.board = Some(Board {
            line,
            undo: vec![],
            redo: vec![],
            job: None,
            note: String::new(),
            player: Player::default(),
            texture: None,
            shown: None,
            grab: None,
            zoom: 1.,
        });
    }
    pub(super) fn show_board(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut board) = self.board.take() else {
            return;
        };
        if let Some(job) = &board.job {
            let result = job.rx.try_recv();
            if !matches!(result, Err(TryRecvError::Empty)) {
                let stopped = job.stop.load(Ordering::Acquire);
                board.job = None;
                match result {
                    _ if stopped => board.note = "Остановлено. Изменения можно продолжить.".into(),
                    Ok(Ok(Done::Insert(parts))) => board.change(|l| l.insert(parts)),
                    Ok(Ok(Done::Built(e))) => {
                        self.commit_step();
                        let previous = self.e.clone();
                        self.restore(*e);
                        self.undo.push(previous);
                        self.redo.clear();
                        self.seek_preview(sec(board.line.cursor).min((self.e.b - 0.04).max(0.)));
                        self.remember_draft(true);
                        self.say("Монтаж применён. Ctrl+Z вернёт исходную дорожку.");
                        return;
                    }
                    Ok(Err(err)) => board.note = err,
                    _ => board.note = "Не удалось собрать дорожку".into(),
                }
            }
        }
        let bounds = ui.ctx().content_rect();
        let mut close = false;
        egui::Modal::new(egui::Id::unique("single_track_editor"))
            .frame(w::card(p).inner_margin(16))
            .show(ui.ctx(), |ui| {
                ui.set_width((bounds.width() - 52.).clamp(240., 846.));
                let mut apply = false;
                ui.horizontal(|ui| {
                    w::title(ui, p, "Основная дорожка", w::T_HEAD);
                    if board.job.is_none() {
                        apply = btn_if(ui, p, "Применить", Kind::Accent, !board.undo.is_empty()).clicked();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::button(ui, p, "Закрыть", Kind::Soft)
                            .on_hover_text("Отменить неприменённые изменения")
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                egui::ScrollArea::vertical()
                    .min_scrolled_height((bounds.height() - 110.).clamp(90., 460.))
                    .max_height((bounds.height() - 110.).max(90.))
                    .show(ui, |ui| {
                        board.controls(ui, p, &self.e, apply);
                    });
            })
            .inner;
        if !close && !ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.board = Some(board);
        }
    }
}
impl Board {
    pub(super) fn split_here(&mut self) {
        self.change(|l| {
            l.split();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plate_styles_roundtrip_and_resize() {
        let mut e = Edit::default();
        let ph = Phrase {
            t0: 0.,
            t1: 2.,
            text: "Клип".into(),
        };
        let s = &mut e.sub;
        s.plate = true;
        s.plate_color = "#d12145".into();
        s.plate_alpha = 100;
        s.size = 44.;
        let old = serde_json::to_value(&*s).unwrap();
        let render = |e: &Edit| e.sub_image(&ph, 1080, e.sub_state(&ph, None));
        let a = render(&e);
        assert!(a.pixels().any(|v| v.0 == [209, 33, 69, 255]));
        e.sub.size = 110.;
        e.sub.pad_y = 35;
        let b = render(&e);
        assert!(b.height() > a.height());
        let mut legacy = old.clone();
        for key in ["pad_x", "pad_y", "radius", "plate_color", "plate_alpha"] {
            legacy.as_object_mut().unwrap().remove(key);
        }
        let sub = serde_json::from_value::<edit::SubStyle>(legacy).unwrap();
        assert_eq!(sub.plate_alpha, 59);
        assert_eq!(sub.plate_color, "Чёрный");
    }
    #[test]
    #[ignore = "requires local FFmpeg"]
    fn native_splice_three_positions_trim_reorder_and_export() {
        let temp = crate::live::SessionDir::new("splice-check").unwrap();
        let root = &temp.0;
        let stop = AtomicBool::new(false);
        let progress = std::sync::atomic::AtomicU32::new(0);
        let run = |args: &[&str]| {
            let output = crate::ff::run(args);
            assert!(crate::ff::ok(&output), "{}", crate::ff::err_text(&output));
            output.stdout
        };
        let make = |name: &str, src: &str| {
            let path = root.join(name);
            run(&[
                "-f",
                "lavfi",
                "-i",
                src,
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                &path.to_string_lossy(),
            ]);
            PreparedMedia::read(&path.to_string_lossy(), true, &stop).unwrap()
        };
        let a = make(
            "основа.mp4",
            "color=red:s=320x180:r=30:d=1[r];color=lime:s=320x180:r=30:d=1[g];[r][g]concat=n=2:v=1:a=0",
        );
        let b = make("ролик 2.mp4", "color=blue:s=180x320:r=30:d=1");
        let part = Part::from(&b.opened, b.source().clone());
        let mut e = a.opened.clone();
        e.mode = "frame".into();
        e.a = 0.;
        e.b = 2.;
        e.subs.push(Phrase {
            t0: 0.6,
            t1: 1.6,
            text: "Тест".into(),
        });
        let mut line = Line::new(&e, a.source().clone(), 1.);
        line.insert(vec![part.clone()]);
        assert_eq!(
            line.parts.iter().map(|p| p.len).collect::<Vec<_>>(),
            [30, 30, 30]
        );
        let mut draft = line.clone();
        draft.trim(true, 6);
        draft.trim(false, 27);
        assert_eq!(draft.total(), 81);
        draft.reorder(0);
        assert_eq!(draft.parts[0].start, 6);
        draft.remove();
        assert_eq!(draft.total(), 60);
        for (n, i) in [(0, 0), (60, 2)] {
            draft.seek(n);
            draft.insert(vec![part.clone()]);
            assert_eq!(draft.selection, i);
            draft.remove();
        }
        let mut result = assemble(e.clone(), line.clone(), root, &stop, &progress).unwrap();
        assert_eq!(result.subs.len(), 2);
        assert!((result.subs[1].t0 - 2.).abs() < 0.001);
        assert_eq!(original(&result), a.path());
        let saved: Edit = serde_json::from_slice(&serde_json::to_vec(&result).unwrap()).unwrap();
        assert_eq!(boundaries(&saved).collect::<Vec<_>>(), [1., 2.]);
        let check = |file: &str| {
            let bytes = run(&[
                "-i",
                file,
                "-vf",
                "crop=4:4,scale=1:1,format=rgb24",
                "-f",
                "rawvideo",
                "pipe:1",
            ]);
            assert_eq!(bytes.len(), 90 * 3);
            for (n, pixel) in bytes.chunks_exact(3).enumerate() {
                let channel = if n < 30 {
                    0
                } else if n < 60 {
                    2
                } else {
                    1
                };
                assert!(pixel[channel] > 150, "frame {n}: {pixel:?}");
            }
        };
        check(&result.path);
        result.sub.plate = true;
        result.sub.plate_color = "Жёлтый".into();
        result.sub.plate_alpha = 100;
        result.sub.y = 0.8;
        let out = root.join("экспорт.mp4");
        result.export(&out).unwrap();
        check(&out.to_string_lossy());
        assert!(a.is_current() && b.is_current());
        assert!(assemble(e, line, root, &AtomicBool::new(true), &progress).is_err());
    }
}
