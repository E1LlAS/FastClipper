use super::*;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver, TryRecvError};

mod inline;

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
impl Reel {
    pub(super) fn relocate_original(&mut self, path: &str, source: &SourceId) {
        if self.original == path {
            return;
        }
        // A separate insert can contain the very same bytes. Only relink
        // copies of the verified original, keeping each source interval.
        for part in &mut self.parts {
            if part.path == self.original && &part.id == source {
                path.clone_into(&mut part.path);
            }
        }
        path.clone_into(&mut self.original);
    }

    /// Match each copy of an original part. Never put its chat on inserted footage.
    pub(super) fn chat_lines(&self, source:&[crate::chat_lines::ChatLine]) -> Vec<crate::chat_lines::ChatLine> {
        let mut start=0u64;
        let mut out=Vec::new();
        for part in &self.parts {
            if part.path==self.original {
                let left=sec(part.start);
                let right=left+sec(part.len);
                let from=source.partition_point(|m|m.at<left);
                for line in source[from..].iter().take_while(|m|m.at<right) {
                    let mut line=line.clone();
                    line.at=sec(start)+line.at-left;
                    out.push(line);
                    if out.len()==4800 {return out;}
                }
            }
            start=start.saturating_add(part.len);
        }
        out
    }

    /// Project a message's display interval onto the original footage.
    /// An insert suspends its clock. A missing part of the original consumes
    /// that time, and a repeated part belongs to a separate transcript row.
    pub(crate) fn chat_windows(&self, at: f64, duration: f64, mut visit: impl FnMut(f64, f64, f64)) {
        let mut cursor = 0u64;
        let mut until = None;
        let mut previous_end = None;
        for part in &self.parts {
            let left = sec(cursor);
            cursor = cursor.saturating_add(part.len);
            if sec(cursor) <= at || part.path != self.original || part.len == 0 {
                continue;
            }
            if previous_end.is_some_and(|end| part.start < end) {
                break;
            }
            let start = at.max(left);
            let source = sec(part.start);
            // Use the scheduled start, including a manual group move or
            // sequence delay. Never display a line early to fill an insert.
            let end = *until.get_or_insert(source + (at - left) + duration);
            if source >= end {
                break;
            }
            let right = sec(cursor).min(left + (end - source));
            if right > start {
                visit(start, right, source + (start - left));
            }
            let source_end = part.start.saturating_add(part.len);
            if sec(source_end) >= end {
                break;
            }
            previous_end = Some(source_end);
        }
    }
}

pub(super) fn keep_sources(e: &Edit, out:&mut Vec<String>) {
    if let Some(reel)=&e.reel {
        out.push(reel.original.clone());
        out.extend(reel.parts.iter().map(|p|p.path.clone()));
    }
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
            return Err(crate::t("Проверь границы фрагмента").into());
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
            return Err(crate::t("Исходник изменился.").into());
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
            return Err(crate::t("Сборка остановлена или не все кадры прочитаны. Монтаж сохранён.").into());
        }
    };
    apply_reel(&mut e, line, media.source().clone());
    e.path = media.path().to_string();
    e.has_audio = true;
    e.audio_track = None;
    e.src_ss = None;
    Ok(e)
}
fn media_duration(e: &Edit) -> f64 {
    e.reel.as_ref().map_or(e.dur, |r| r.duration)
}

fn apply_reel(e: &mut Edit, line: Line, proof: SourceId) {
    let original = original(e).to_owned();
    let duration = media_duration(e);
    remap(e, &line);
    e.reel = Some(Reel { original, duration, proof, parts: line.parts });
    refresh_chat_lengths(e);
}

pub(super) fn refresh_chat_lengths(e: &mut Edit) {
    let Some(reel) = e.reel.as_ref() else { return };
    for text in &mut e.texts {
        if let Some(chat) = &text.chat {
            text.length = Some(chat.length_on(e.a + text.at, Some(reel)));
        }
    }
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
    let old_marks=std::mem::take(&mut e.markers);
    for &(l,r,t) in &spans {
        for &at in &old_marks {
            let time=at-e.a;
            if time>=l && time<r {e.markers.push(t+time-l);}
        }
    }
    let banner_indices = e.remap_studio(&spans);
    let map = |a: f64, b: f64| -> Vec<(f64, f64, f64)> {
        spans
            .iter()
            .filter_map(|&(l, r, t)| {
                let x = a.max(l);
                let y = b.min(r);
                (y - x > 0.00001).then_some((t + x - l, t + y - l, x))
            })
            .collect()
    };
    macro_rules! timed {
        ($items:expr, $origin:expr) => {
            $items = std::mem::take(&mut $items)
                .into_iter()
                .flat_map(|v| {
                    map(v.t0 - $origin, v.t1 - $origin).into_iter().map(move |(t0, t1, _)| {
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
    // Cuts and signals start at the in-point. Imported, recognized and typed
    // captions use source seconds (sub_at / sub_frames), just like markers.
    // The new reel starts at zero, even when the previous edit was trimmed.
    timed!(e.ranges, 0.);
    let source_start = e.a;
    timed!(e.subs, source_start);
    timed!(e.caption_marks, source_start);
    let span = e.span();
    macro_rules! regions {
        ($items:expr, $adjust:expr) => {{
            let mut indices = Vec::with_capacity($items.len());
            for v in std::mem::take(&mut $items) {
                let start = $items.len();
                if v.length.is_none() && v.at <= 0. {
                    $items.push(v);
                } else {
                    for (a, b, old) in map(v.at, v.length.map_or(span, |d| v.at + d)) {
                        let mut item = v.clone();
                        item.at = a;
                        item.length = Some(b - a);
                        ($adjust)(&mut item,old-v.at,old-v.at+(b-a),a-old-source_start,source_start+v.at);
                        $items.push(item);
                    }
                }
                indices.push(start..$items.len());
            }
            indices
        }};
    }
    let text_indices = regions!(e.texts, |item:&mut Text,from,to,shift,origin| {
        if let Some(chat)=&mut item.chat {
            item.at+=chat.retain_window(from,to,shift,origin,e.reel.as_ref());
            item.length=Some(chat.length());
            item.text=crate::tf!("Чат · {}",chat.entries.len());
        }
    });
    let blur_indices = regions!(e.blurs, |_:&mut edit::BlurRegion,_,_,_,_| {});
    // Custom layer order is indexed, not keyed by path. Copying an earlier
    // banner or dropping a text must not exchange foreground and background.
    if !e.track_order.is_empty() {
        use crate::edit::VideoTrack::*;
        for layer in std::mem::take(&mut e.track_order) {
            match layer {
                Banner(i) => if let Some(copies)=banner_indices.get(i) {
                    e.track_order.extend(copies.clone().map(Banner));
                },
                Text(i) => if let Some(copies)=text_indices.get(i) {
                    e.track_order.extend(copies.clone().map(Text));
                },
                Blur(i) => if let Some(copies)=blur_indices.get(i) {
                    e.track_order.extend(copies.clone().map(Blur));
                },
                Subs => e.track_order.push(Subs),
            }
        }
    }
    // remap_studio and track_order both count every intersecting layer.
    // Drop empty chat gaps only after their new indices have been installed.
    for i in (0..e.texts.len()).rev() {
        if !e.texts[i].chat.as_ref().is_some_and(|g|g.entries.is_empty()){continue;}
        e.texts.remove(i);
        e.studio.remove_object(edit::studio::keys::Target::Label(i));
        e.track_order.retain_mut(|track|{
            if let VideoTrack::Text(index)=track {
                if *index==i {return false;}
                if *index>i {*index-=1;}
            }
            true
        });
    }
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
    if let Some(m) = &mut e.music {
        m.at = point(m.at).unwrap_or(0.);
    }
    e.remap_scenes(&spans);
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
    label: &'static str,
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
    // Preserve the initial arrangement even if the bounded undo history rolls off.
    original: Vec<Part>,
    confirm_discard: bool,
    undo: Vec<Line>,
    redo: Vec<Line>,
    job: Option<Job>,
    note: String,
    player: Player,
    texture: Option<TextureHandle>,
    shown: Option<(usize, u64)>,
    grab: Option<(Line, bool, f32)>,
    zoom: f32,
    muted: bool,
}
impl Drop for Board {
    fn drop(&mut self) {
        self.player.stop();
    }
}
impl Board {
    fn dirty(&self) -> bool {
        self.line.parts != self.original
    }

    pub(super) fn processing(&self) -> bool { self.job.is_some() }

    pub(super) fn pending(&self) -> bool {
        self.job.is_some() || self.grab.is_some() || self.dirty()
    }

    // Returns true only for a clean, idle board. A second Escape cancels the
    // question; accepting a destructive action requires its own button.
    pub(super) fn request_close(&mut self) -> bool {
        self.pause();
        if self.job.is_some() || self.grab.is_some() {
            self.note = crate::t("Сначала заверши действие на дорожке или останови обработку.").into();
            self.confirm_discard = false;
            return false;
        }
        self.confirm_discard = self.dirty();
        !self.confirm_discard
    }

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
        label: &'static str,
        work: impl FnOnce(&AtomicBool, &std::sync::atomic::AtomicU32) -> Result<Done, String>
        + Send
        + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(std::sync::atomic::AtomicU32::new(0));
        self.job = Some(Job {
            label,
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
    pub(super) fn insert_files(&mut self,ctx:egui::Context,files:Vec<PathBuf>)->Result<(),String>{
        if self.job.is_some(){return Err(crate::t("Дождись завершения текущей вставки.").into())}
        if self.grab.is_some(){return Err(crate::t("Сначала отпусти край фрагмента.").into())}
        if self.confirm_discard{return Err(crate::t("Сначала вернись к монтажу дорожки.").into())}
        self.files(ctx,files);
        Ok(())
    }
    fn files(&mut self, ctx: egui::Context, files: Vec<PathBuf>) {
        self.pause();
        self.worker(ctx, crate::t("Вставляю"), move |stop, pct| {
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
    fn strip(&mut self, ui: &mut Ui, p: &Pal) {
        let width = ui.available_width() * self.zoom;
        egui::ScrollArea::horizontal()
            .id_salt("splice")
            .max_height(84.)
            .show(ui, |ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(width, 72.), Sense::click_and_drag());
                if resp.is_pointer_button_down_on() {self.pause();}
                let paint = ui.painter_at(r);
                let k = r.width() / self.line.total() as f32;
                let x = |n: u64| r.left() + k * n as f32;
                let seconds=sec(self.line.total());
                let step=[0.1,0.2,0.5,1.,2.,5.,10.,15.,30.,60.,120.,300.,600.,1800.,3600.].into_iter()
                    .find(|dt|dt/seconds*width as f64>=68.).unwrap_or(3600.);
                for n in 0..=(seconds/step) as usize {
                    let t=step*n as f64;
                    let at=x(frame(t));
                    if at+60.<=r.right() {
                        paint.text(pos2(at,r.top()),Align2::LEFT_TOP,t_fmt(t),w::f(11.),p.muted);
                    }
                }
                let mut pos = 0;
                let mut edge = None;
                for (i, part) in self.line.parts.iter().enumerate() {
                    let b = Rect::from_min_max(
                        pos2(x(pos), r.top() + 19.),
                        pos2(x(pos + part.len), r.bottom() - 5.),
                    );
                    pos += part.len;
                    if !ui.is_rect_visible(b) {
                        continue;
                    }
                    let selected = i == self.line.selection;
                    let fg = if selected && !p.glass { p.on_accent } else { p.text };
                    if p.glass {
                        let surface = b.shrink2(vec2(b.width().min(2.) * 0.45, 0.));
                        let hot = resp.hover_pos().is_some_and(|pt| b.contains(pt));
                        w::glass_piece(&paint, p, surface, 6., if selected {1.} else if hot {0.52} else {0.13}, None);
                        if selected && b.width() > 8. {
                            paint.rect_stroke(surface, 6, Stroke::new(1.25, p.text.gamma_multiply(0.84)), StrokeKind::Inside);
                        }
                    } else {
                        let bg = if selected { p.accent } else { p.soft_hover };
                        paint.rect_filled(b, 5, bg);
                        paint.rect_stroke(b, 5, Stroke::new(1., p.card), StrokeKind::Inside);
                    }
                    let visible = b.intersect(ui.clip_rect());
                    if visible.width() > 32. {
                        let area = visible.shrink2(vec2(11., 5.));
                        let text = paint.with_clip_rect(area);
                        let mut name = egui::text::LayoutJob::simple_singleline(part.name(), w::fb(13.), fg);
                        name.wrap = egui::text::TextWrapping::truncate_at_width(area.width());
                        let name = text.layout_job(name);
                        let duration = text.layout_no_wrap(crate::tf!("{:.2} с", sec(part.len)), w::f(11.), fg);
                        let two_lines = duration.size().x <= area.width();
                        let y = b.center().y - if two_lines { 8. } else { 0. };
                        text.galley(pos2(area.left(), w::label_top(&text, &name, y)), name, fg);
                        if two_lines {
                            let y = w::label_top(&text, &duration, b.center().y + 9.);
                            text.galley(pos2(area.left(), y), duration, fg);
                        }
                    }
                    if selected && b.width() > 19. {
                        for left in [true, false] {
                            let hx = if left { b.left() + 5. } else { b.right() - 5. };
                            paint.rect_filled(
                                Rect::from_center_size(pos2(hx, b.center().y), vec2(2., 21.)),
                                1,
                                fg,
                            );
                            if resp.hover_pos().is_some_and(|pt| pt.y>=b.top() && (pt.x - hx).abs() < 5.) {
                                edge = Some(left);
                            }
                        }
                    }
                }
                let cx = x(self.line.cursor).clamp(r.left() + 1., r.right() - 1.);
                let pin = pos2(cx, r.top() + 16.);
                paint.line_segment(
                    [pin, pos2(cx, r.bottom())],
                    Stroke::new(2., p.danger),
                );
                paint.circle_filled(pin, 3., p.danger);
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
    pub(super) fn suspend(&mut self) {
        self.player.stop();
        self.shown=None;
    }
}

impl EditorUi {
    pub(crate) fn can_leave_board(&mut self)->bool {
        if self.board.as_mut().is_some_and(|board| !board.request_close()) {
            self.ctx.request_repaint();
            return false;
        }
        self.board=None;
        true
    }

    pub(super) fn start_board(&mut self) {
        self.start_board_at(self.player.now_pos());
    }

    fn start_board_at(&mut self,at:f64) {
        if self.board.is_some() {return;}
        if self.exporting.is_some() || self.export_check.is_some() {
            self.say(crate::t("Дождись завершения экспорта."));
            return;
        }
        let Some(id) = self.active_source.clone() else {
            self.say(crate::t("Сначала открой видео."));
            return;
        };
        let line = Line::new(&self.e, id, at);
        if line.parts.is_empty() {
            self.say(crate::t("Слишком короткий фрагмент."));
            return;
        }
        self.stop_player();
        self.picking_bg=None;
        self.ctx.request_repaint();
        self.commit_step();
        self.timeline_tools.open = None;
        self.board = Some(Board {
            original: line.parts.clone(),
            confirm_discard: false,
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
            muted: false,
        });
    }
    pub(super) fn split_at(&mut self,at:f64) {
        if self.line_drag.is_some() || self.track_drag.is_some() {return;}
        self.start_board_at(at);
        if let Some(board)=&mut self.board {board.split_here();}
    }

    pub(super) fn can_split_at(&self,at:f64)->bool {
        let n=frame(at-self.e.a);
        n>0 && n<frame(self.e.b).saturating_sub(frame(self.e.a))
            && !boundaries(&self.e).any(|cut|frame(cut-self.e.a)==n)
    }

    pub(super) fn insert_at(&mut self,at:f64) {
        if self.line_drag.is_some() || self.track_drag.is_some() {return;}
        if self.watching(){self.toggle_play();}
        // A cancelled file picker must leave the current project and selection intact.
        if let Some(files)=rfd::FileDialog::new().add_filter(crate::t("Видео"),edit::VID_EXT).pick_files()
            && !files.is_empty() {
            self.start_board_at(at);
            if let Some(board)=&mut self.board {board.files(self.ctx.clone(),files);}
        }
    }

    pub(super) fn source_context(&mut self,ui:&mut Ui,p:&Pal,resp:&egui::Response,area:Rect,to_source:impl Fn(f32)->f64) {
        let key=resp.id.with("source_context_seconds");
        if resp.secondary_clicked() {
            let at=resp.interact_pointer_pos().filter(|pt|area.contains(*pt)).map(|pt|to_source(pt.x));
            ui.data_mut(|d|d.insert_temp(key,at));
        }
        let Some(at)=ui.data(|d|d.get_temp::<Option<f64>>(key)).flatten() else{return};
        if self.line_drag.is_some() || self.track_drag.is_some() || self.track_selection.suspended {return;}
        egui::Popup::context_menu(resp).id(key.with("menu")).show(|menu|{
            w::label(menu,p,crate::tf!("Основная дорожка · {}",t_fmt(at)),w::T_HINT,true);
            let split=self.can_split_at(at);
            if w::button_dim(menu,p,"Разделить",Kind::Soft,split,false)
                .on_disabled_hover_text(crate::t("Выбери точку внутри фрагмента.")).clicked() && split {
                self.split_at(at);menu.close();
            }
            if w::button(menu,p,"Вставить видео",Kind::Soft).clicked() {
                menu.close();self.insert_at(at);
            }
        });
    }

    pub(super) fn poll_board_job(&mut self) {
        let Some(mut board) = self.board.take() else {
            return;
        };
        if let Some(job) = &board.job {
            let result = job.rx.try_recv();
            if !matches!(result, Err(TryRecvError::Empty)) {
                let stopped = job.stop.load(Ordering::Acquire);
                board.job = None;
                match result {
                    _ if stopped => board.note = crate::t("Остановлено. Изменения можно продолжить.").into(),
                    Ok(Ok(Done::Insert(parts))) => board.change(|l| l.insert(parts)),
                    Ok(Ok(Done::Built(e))) => {
                        self.commit_step();
                        let previous = self.e.clone();
                        let separated=previous.studio.mix.is_some();
                        self.restore(*e);
                        self.undo.push(previous);
                        self.redo.clear();
                        self.seek_preview(sec(board.line.cursor).min((self.e.b - 0.04).max(0.)));
                        self.remember_draft(true);
                        self.ctx.request_repaint();
                        self.say(if separated{crate::t("Монтаж применён. Для новой дорожки повтори разделение звука. Ctrl+Z вернёт предыдущую.")}
                            else{crate::t("Монтаж применён. Ctrl+Z вернёт исходную дорожку.")});
                        return;
                    }
                    Ok(Err(err)) => board.note = err,
                    _ => board.note = crate::t("Не удалось собрать дорожку").into(),
                }
            }
        }
        self.board = Some(board);
    }

    pub(super) fn show_board(&mut self, ui: &mut Ui, p: &Pal) {
        self.poll_board_job();
        let Some(mut board) = self.board.take() else {
            return;
        };
        let mut full=false;
        let discard=ui.push_id("splice_inline",|ui|board.controls(ui,p,&self.e,&self.keys,&mut full)).inner;
        if full {self.toggle_cinema();}
        if !discard { self.board = Some(board); }
        else {
            drop(board);
            self.resume_after_board();
        }
    }

    pub(super) fn resume_after_board(&mut self) {
        // Opening the splice view cancels any in-flight still request. A
        // repaint alone can leave the old image under the new playhead.
        self.seek_preview(self.player.now_pos());
        self.ctx.request_repaint();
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
    fn caption_fixture() -> (Edit, Line) {
        let id = serde_json::from_value(serde_json::json!({"sha256":vec![1u8;32],"bytes":50})).unwrap();
        let mut edit = Edit::from_probe("source.mp4", (24., (960,540), vec![])).0;
        edit.a = 3.;
        edit.b = 19.;
        edit.subs = [
            (1., 2.8, "before"),
            (4.5, 6., "first"),
            (8.1, 10.3, "second"),
            (12., 15., "third"),
            (15.98, 17.48, "manual"),
            (21., 23., "outside"),
        ].into_iter().map(|(t0,t1,text)|crate::subs::Phrase{translation: None, speaker: 0, t0,t1,text:text.into()}).collect();
        let line = Line::new(&edit, id, 11.);
        (edit, line)
    }

    #[test]
    fn chat_review_relink_preserves_original_parts_and_skips_inserted_footage() {
        use crate::chat_lines::ChatLine;
        let (_, mut line) = caption_fixture();
        line.split();
        let source = line.parts[0].id.clone();
        let mut insert = line.parts[0].clone();
        insert.path = "other.mp4".into();
        line.parts.insert(1, insert);
        let proof = serde_json::from_value(serde_json::json!({"sha256":vec![2u8;32],"bytes":71})).unwrap();
        let mut reel = Reel { original: "source.mp4".into(), duration: 24., proof, parts: line.parts };
        let rows = [5., 13.].map(|at| ChatLine::new(at, "Alex", "hello", None).unwrap());
        let before = reel.chat_lines(&rows);
        assert_eq!(before.iter().map(|m| m.at).collect::<Vec<_>>(), [2., 18.]);
        reel.relocate_original("moved.mp4", &source);
        let restored: Reel = serde_json::from_slice(&serde_json::to_vec(&reel).unwrap()).unwrap();
        assert_eq!(restored.chat_lines(&rows), before);
        assert_eq!(restored.original, "moved.mp4");
        assert_eq!(restored.parts.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
            ["moved.mp4", "other.mp4", "moved.mp4"]);
    }

    fn insert_other(e: &mut Edit, at: f64, seconds: f64) {
        let id: SourceId = serde_json::from_value(serde_json::json!({
            "sha256": vec![3u8; 32], "bytes": 61
        })).unwrap();
        let mut line = Line::new(e, id.clone(), at);
        let mut insert = Part::from(e, id.clone());
        insert.path = "insert.mp4".into();
        insert.len = frame(seconds);
        line.insert(vec![insert]);
        apply_reel(e, line, id);
    }

    fn chat_splice(pick_before: bool) -> EditorUi {
        let mut ed = super::super::responsive_editor_tests::test_editor();
        ed.e = Edit::from_probe("source.mp4", (24., (320, 180), vec![])).0;
        ed.e.mode = "frame".into();
        ed.e.a = 2.;
        ed.e.b = 22.;
        let row = crate::chat_lines::ChatLine::new(10., "Guest", "Moment", None).unwrap();
        if pick_before {
            assert!(ed.add_line(row.clone()));
        }
        insert_other(&mut ed.e, 12., 5.);
        if !pick_before {
            let rows = ed.e.reel.as_ref().unwrap().chat_lines(&[row]);
            assert_eq!(rows[0].at, 8.);
            assert!(ed.add_line(rows[0].clone()));
        }
        ed
    }

    #[test]
    fn chat_review_pick_before_or_after_insert_matches_every_preview_and_export_frame() {
        for before in [true, false] {
            let ed = chat_splice(before);
            let edit: Edit = serde_json::from_slice(&serde_json::to_vec(&ed.e).unwrap()).unwrap();
            if !before {
                assert_eq!(edit.texts.len(), 1);
                assert_eq!(edit.texts[0].length, Some(9.));
            }
            let schedules: Vec<_> = edit.texts.iter().map(|text| {
                edit.chat_schedule(text.chat.as_ref().unwrap(), text.at).0
            }).collect();
            for f in 0..750 {
                let shown = schedules.iter().any(|s| s.mask(f as f64 / 30.).is_some());
                assert_eq!(shown, (240..300).contains(&f) || (450..510).contains(&f),
                    "picked before {before}, frame {f}");
            }
            // Build the actual timed PNG list. No media file or decoder is needed.
            let dir = crate::live::SessionDir::new("chat-splice").unwrap();
            let (_, inputs, _) = edit.try_graph(&dir.0, &[]).unwrap();
            let list = inputs.iter().find(|p| p.ends_with(".txt")).unwrap();
            let data = std::fs::read_to_string(list).unwrap();
            let durations: Vec<f64> = data.lines().filter_map(|s| s.strip_prefix("duration "))
                .map(|s| s.parse::<f64>().unwrap()).collect();
            assert_eq!(durations, [8., 2., 5., 2., 8.]);
        }
    }

    #[test]
    fn chat_review_second_splice_and_trim_keep_the_resumed_piece() {
        let mut ed = chat_splice(false);
        insert_other(&mut ed.e, 16., 1.);
        ed.move_start(9.);
        ed.e.ranges.push(crate::edit::Range {
            t0: 0.5, t1: 1., cut: true, beep: 0., sound: Default::default(),
        });
        let schedules: Vec<_> = ed.e.texts.iter().map(|text| {
            ed.e.chat_schedule(text.chat.as_ref().unwrap(), text.at).0
        }).collect();
        for f in 0..300 {
            let shown = schedules.iter().any(|s| s.mask(f as f64 / 30.).is_some());
            assert_eq!(shown, f < 15 || (165..195).contains(&f) || (225..255).contains(&f),
                "frame {f}");
        }
    }

    #[test]
    fn chat_review_second_splice_does_not_subtract_deleted_original_frames_twice() {
        let mut ed = super::super::responsive_editor_tests::test_editor();
        let (mut edit, mut line) = caption_fixture();
        edit.subs.clear();
        // The source is trimmed to 3..19. Remove 11..12, then select
        // a four-second line at 9. Its last second is still present.
        line.split();
        line.trim(true, frame(12.));
        let id = line.parts[0].id.clone();
        apply_reel(&mut edit, line, id);
        ed.e = edit;
        let row = crate::chat_lines::ChatLine::new(9., "Guest", "Moment", None).unwrap();
        let rows = ed.e.reel.as_ref().unwrap().chat_lines(&[row]);
        assert!(ed.add_line(rows[0].clone()));
        for splice in [false, true] {
            if splice {
                insert_other(&mut ed.e, 12., 1.);
            }
            let text = &ed.e.texts[0];
            let schedule = ed.e.chat_schedule(text.chat.as_ref().unwrap(), text.at).0;
            assert_eq!(schedule.mask(6.), Some(1));
            assert_eq!(schedule.mask(8.99), Some(1));
            assert_eq!(schedule.mask(9.), None);
        }
    }

    #[test]
    fn chat_review_insert_preserves_sequence_delays_manual_rows_and_visibility_caps() {
        let mut ed = chat_splice(false);
        let mut manual = crate::chat_lines::ChatLine::new(17., "Me", "Manual", None).unwrap();
        manual.manual = true;
        assert!(ed.add_line(crate::chat_lines::ChatLine::new(16., "B", "Next", None).unwrap()));
        assert!(ed.add_line(manual));
        let text = &mut ed.e.texts[0];
        let g = text.chat.as_mut().unwrap();
        g.sequence = true;
        g.entries[0].visible_for = Some(2.5);
        assert_eq!([g.at(text.at, 0), g.at(text.at, 1), g.at(text.at, 2)], [8., 9.5, 11.]);
        refresh_chat_lengths(&mut ed.e);
        let text = &ed.e.texts[0];
        let (schedule, encoded, _) = ed.e.chat_schedule(text.chat.as_ref().unwrap(), text.at);
        assert_eq!(encoded, 7);
        assert_eq!(schedule.mask(9.49), Some(1));
        assert_eq!(schedule.mask(9.5), Some(3));
        assert_eq!(schedule.mask(10.), None);
        assert_eq!(schedule.mask(11.), Some(4));
        assert_eq!(schedule.mask(14.99), Some(4));
        assert_eq!(schedule.mask(15.), Some(3));
        assert_eq!(schedule.mask(15.5), Some(2));
        assert_eq!(schedule.mask(18.5), None);

        // Trim into the inserted video and commit another edit. The manual
        // row now comes first, before either original row resumes at 15.
        ed.move_start(12.);
        insert_other(&mut ed.e, 20., 1.);
        let text = &ed.e.texts[0];
        assert_eq!(text.at, 0.);
        let group = text.chat.as_ref().unwrap();
        assert!(group.entries[0].line.manual);
        let schedule = ed.e.chat_schedule(group, text.at).0;
        assert_eq!(schedule.mask(0.), Some(1));
        assert_eq!(schedule.mask(3.), Some(6));
        assert_eq!(schedule.mask(3.5), Some(4));
    }

    #[test]
    fn chat_keeps_only_the_played_messages_in_duplicated_parts() {
        use crate::chat_lines::{ChatGroup,ChatLine};
        let (mut edit,mut line)=caption_fixture();
        let mut layer:Text=serde_json::from_value(serde_json::json!({
            "text":"Chat","font":"Arial","size":56.,"color":"#ffffff","x":0.5,"y":0.4
        })).unwrap();
        let mut group=ChatGroup::default();
        for (at,msg) in [(2.,"before"),(10.,"kept")] {
            group.push(&mut layer.at,at,ChatLine::new(at+edit.a,"Alex",msg,None).unwrap());
        }
        let source: Vec<_> = group.entries.iter().map(|e|e.line.clone()).collect();
        layer.length=Some(group.length());
        layer.chat=Some(group);
        edit.texts=vec![layer];
        edit.track_order=vec![VideoTrack::Text(0), VideoTrack::Subs];
        line.split();
        line.parts.remove(0);
        line.parts.push(line.parts[0].clone());
        remap(&mut edit,&line);
        let reel=Reel {original:"source.mp4".into(),duration:24.,proof:line.parts[0].id.clone(),parts:line.parts};
        let local = reel.chat_lines(&source);
        assert_eq!(local.len(),2);
        assert_eq!(edit.texts.len(),2);
        for (i,t) in edit.texts.iter().enumerate(){
            let g=t.chat.as_ref().unwrap();
            assert_eq!(g.entries.len(),1);
            let line=&g.entries[0].line;
            assert_eq!(line.text,"kept");
            assert_eq!(t.at,2.+8.*i as f64);
            assert_eq!(line.at,t.at);
            assert_eq!(line,&local[i]);
            assert_eq!(t.length,Some(4.));
            assert_eq!(g.schedule(t.at,16.,&|s|s).mask(t.at-0.01),None);
        }
        assert_eq!(edit.track_order,[VideoTrack::Text(0),VideoTrack::Text(1),VideoTrack::Subs]);
    }

    #[test]
    fn copied_media_preserves_pause_keys_and_order_after_removing_first_layer() {
        use crate::edit::{Banner,VideoTrack};
        use crate::edit::studio::keys::{Target,Param,Key,Curve};
        let (mut edit,mut line)=caption_fixture();
        let banner=|name:&str,t:f64,pause:bool| Banner {
            path:name.into(), x:0.5,y:0.5,w:0.25,t,d:1.,max:2.,video:false,pause,aspect:1.,
            anim:"Без анимации".into(),out:"Без анимации".into(),
            vol:0.,sound:false,blur:false,chroma:None,
        };
        edit.banners=vec![banner("removed.png",2.,false),banner("pause.png",8.,true),banner("mark.png",10.,false)];
        edit.track_order=vec![VideoTrack::Banner(2),VideoTrack::Subs,VideoTrack::Banner(1),VideoTrack::Banner(0)];
        for i in 0..3 {
            for at in [0.,1.] {
                edit.studio.put_key(Target::Banner(i),Param::X,Key{
                    at,value:0.1*(i+1) as f64 + at*0.2,curve:Curve::Linear,
                });
            }
        }
        line.split();
        line.parts=vec![line.parts[1].clone(),line.parts[1].clone()];
        remap(&mut edit,&line);
        assert_eq!(edit.banners.iter().map(|b|(b.path.as_str(),b.t,b.pause)).collect::<Vec<_>>(),
            [("pause.png",0.,true),("pause.png",8.,true),("mark.png",2.,false),("mark.png",10.,false)]);
        assert_eq!(edit.video_tracks(),[VideoTrack::Banner(2),VideoTrack::Banner(3),VideoTrack::Subs,
            VideoTrack::Banner(0),VideoTrack::Banner(1)]);
        for (i,want) in [0.3,0.3,0.4,0.4].into_iter().enumerate() {
            let v=edit.studio.value(Target::Banner(i),Param::X,0.5,-1.);
            assert!((want-v).abs()<1e-6,"{i} {v}");
        }
        assert!(edit.studio.track(Target::Banner(4),Param::X).is_none());
    }

    #[test]
    #[ignore="requires local FFmpeg and FC_PROFILE_DIR"]
    fn repeated_shot_matches_camera_and_watermark_in_the_export() {
        use crate::edit::{Banner, studio::keys::{Target,Param,Key,Curve}};
        let dir = crate::live::SessionDir::new("camera-repeat-qa").unwrap();
        let base=dir.0.join("camera.mp4");
        let sticker=dir.0.join("mark.png");
        let path=dir.0.join("output.mp4");
        let run=|args:&[&str]|{
            let out=crate::ff::run(args);
            assert!(crate::ff::ok(&out),"{}",crate::ff::err_text(&out));
            out.stdout
        };
        run(&["-f","lavfi","-i","nullsrc=s=320x180:r=30:d=6,geq=lum=24+0.52*X+0.1*Y:cb=128:cr=128",
            "-f","lavfi","-i","sine=frequency=440","-shortest","-c:v","libx264","-crf","12","-c:a","aac",&base.to_string_lossy()]);
        run(&["-f","lavfi","-i","color=c=red:s=64x64","-frames:v","1",&sticker.to_string_lossy()]);
        let stop=AtomicBool::new(false);
        let source=PreparedMedia::read(&base.to_string_lossy(),true,&stop).unwrap();
        let mut edit=source.opened.clone();
        edit.mode="split".into();
        edit.a=1.; edit.b=5.; edit.default_rects();
        assert!(edit.install_camera_motion(0,vec![
            (1.,[0.05,0.10,0.37,0.62]),(4.5,[0.59,0.20,0.77,0.4925]),
        ]));
        edit.banners.push(Banner{path:sticker.to_string_lossy().into(),x:0.5,y:0.75,w:0.12,
            t:2.4,d:1.2,max:6.,video:false,pause:false,aspect:1.,anim:"Без анимации".into(),
            out:"Без анимации".into(),vol:0.,sound:false,blur:false,chroma:None});
        for (at,value) in [(0.,-22.),(1.2,22.)] {
            edit.studio.put_key(Target::Banner(0),Param::X,Key{at,value,curve:Curve::Linear});
        }
        let mut line=Line::new(&edit,source.source().clone(),3.);
        line.split();
        line.parts.push(line.parts[1].clone());
        let progress=std::sync::atomic::AtomicU32::new(0);
        let result=assemble(edit.clone(),line,&dir.0,&stop,&progress).unwrap();
        assert_eq!(result.banners.len(),2);
        result.export(&path).unwrap();
        let pixels=run(&["-i",&path.to_string_lossy(),"-map","0:v:0","-vf","scale=108:192:flags=area,format=rgb24",
              "-f","rawvideo","pipe:1"]);
        const W:usize=108;
        const H:usize=192;
        assert_eq!(pixels.len(),W*H*3*180);
        let mut marks=[0;2];
        let mut max_error=0.0f64;
        for (f,data) in pixels.chunks_exact(W*H*3).enumerate() {
            let at=sec(f as u64);
            let old=if f<120 {at+1.} else {at-1.};
            let uv=edit.regions_at(1080.,1920.,old).into_iter().find_map(|(_,s)| {
                if let crate::edit::Src::Frame(uv)=s { Some(uv) } else { None }
            }).unwrap();
            let x=(f64::from(uv[0])+f64::from(uv[2]))*160.;
            let y=(f64::from(uv[1])+f64::from(uv[3]))*90.;
            let expected=(24.+0.52*x+0.1*y-16.)*255./219.;
            let sample=data[(48*W+54)*3+1] as f64;
            max_error=max_error.max((sample-expected).abs());
            assert!((sample-expected).abs()<9.,"frame={f} observed={sample} expected={expected}");
            let red:Vec<_>=data[144*W*3..145*W*3].chunks_exact(3).enumerate()
                .filter_map(|(i,p)|(p[0]>165 && p[1]<75 && p[2]<75).then_some(i)).collect();
            let t=old-3.4;
            if (0.04..1.16).contains(&t){
                assert!(!red.is_empty(),"watermark missing on frame {f}");
                let mid=red.iter().sum::<usize>() as f64/red.len() as f64;
                let want=(0.28+0.44*t/1.2)*W as f64;
                assert!((mid-want).abs()<3.0,"watermark offset at {f}: {mid} vs {want}");
                marks[usize::from(f>=120)]+=1;
            }else if !(-0.04..1.24).contains(&t){
                assert!(red.is_empty(),"stray watermark on frame {f}");
            }
        }
        assert!(marks[0]>=32 && marks[0]==marks[1]);
        eprintln!("camera frames=180 worst level error={max_error:.2} watermark frames={marks:?}");
    }

    fn moving_camera() -> (Edit, Line) {
        let (mut edit,line)=caption_fixture();
        edit.mode="split".into();
        edit.default_rects();
        assert!(edit.install_camera_motion(0,vec![
            (4., [0.1,0.12,0.4,0.6]), (14., [0.45,0.16,0.65,0.48]),
            (17., [0.22,0.1,0.52,0.58]),
        ]));
        (edit,line)
    }

    fn preview_x(edit:&Edit,at:f64)->f32 {
        edit.regions_at(1080.,1920.,at).into_iter().find_map(|(_,s)| {
            if let crate::edit::Src::Frame(uv)=s { Some(uv[0]) } else { None }
        }).unwrap()
    }

    #[test]
    fn split_keeps_camera_ramps_and_a_copy_replays_the_same_motion() {
        let (mut edit,mut line)=moving_camera();
        let before=edit.clone();
        line.split();
        line.parts.push(line.parts[1].clone());
        remap(&mut edit,&line);
        for f in 0..720 {
            let at=sec(f);
            let old=if f<480 {3.+at} else {11.+at-16.};
            assert!((preview_x(&edit,at)-preview_x(&before,old)).abs()<1e-5,"frame {f}");
        }
    }

    #[test]
    fn inserted_clip_between_moving_camera_parts_does_not_get_a_crossfade() {
        let (mut edit,mut line)=moving_camera();
        let before=edit.clone();
        let mut added=line.parts[0].clone();
        added.len=frame(7.);
        added.old=None;
        line.insert(vec![added]);
        remap(&mut edit,&line);
        let at_cut=preview_x(&before,11.-1./30.);
        for f in 0..690 {
            let at=sec(f);
            let old=if f<240 {preview_x(&before,3.+at)} else if f<450 {at_cut} else {preview_x(&before,at-4.)};
            assert!((preview_x(&edit,at)-old).abs()<1e-5,"frame {f}");
        }
    }

    #[test]
    fn caption_censor_tracks_trim_and_duplicated_parts() {
        let (mut edit,mut line)=caption_fixture();
        edit.ranges=vec![crate::edit::Range{t0:9.,t1:10.,cut:false,beep:0.5,sound:Default::default()}];
        edit.remember_caption_word(crate::subs::Word{t0:12.,t1:13.,text:"third".into(),alignment:None});
        line.split();
        line.parts.push(line.parts[1].clone());
        remap(&mut edit,&line);
        for at in [9.5,17.5] {
            let cue=edit.sub_at(at).unwrap();
            assert_eq!(cue.text,"third");
            assert_eq!(edit.caption_text(cue),"*****");
        }
        assert_eq!(edit.ranges.len(),2);
        assert_eq!(edit.caption_marks.len(),2);
    }

    #[test]
    fn caption_translation_draft_stamp_and_repeated_segments_preserve_the_chosen_pair() {
        let (mut edit, mut line) = caption_fixture();
        let original = super::super::draft_stamp(&edit, "");
        edit.caption_language = "uk".into();
        let language = super::super::draft_stamp(&edit, "");
        assert_ne!(original, language);
        edit.caption_mode = crate::edit::CaptionMode::Both;
        let both = super::super::draft_stamp(&edit, "");
        assert_ne!(language, both);
        edit.subs[3].translation = Some(crate::subs::Translation {
            source: "third".into(), text: "третій".into(), manual: true, language: "uk".into(),
        });
        assert_ne!(both, super::super::draft_stamp(&edit, ""));
        line.split();
        line.parts.push(line.parts[1].clone());
        remap(&mut edit, &line);
        for at in [9.5, 17.5] {
            let cue = edit.sub_at(at).unwrap();
            assert_eq!(edit.visible_caption(cue), "third\nтретій");
            assert!(cue.translation.as_ref().unwrap().manual);
        }
    }

    #[test]
    fn trimmed_reel_preserves_source_subtitles_when_second_half_is_duplicated() {
        let (mut edit, mut line) = caption_fixture();
        edit.ranges = vec![crate::edit::Range{ t0: 1.5, t1: 2., cut:true, beep:0., sound:Default::default() }];
        line.split();
        line.parts.push(line.parts[1].clone());
        remap(&mut edit, &line);
        assert_eq!((edit.a,edit.b), (0.,24.));
        assert_eq!(edit.ranges[0].t0, 1.5);
        assert_eq!(edit.subs.len(), 6);
        for (at, text) in [(1.66,"first"), (6.,"second"), (9.5,"third"), (13.7,"manual"), (17.5,"third"), (21.7,"manual")] {
            assert_eq!(edit.sub_at(at).unwrap().text, text);
        }
        assert!((edit.subs[3].t0 - 12.98).abs() < 1e-6);
        assert!((edit.subs[5].t1 - 22.48).abs() < 1e-6);
        assert!(edit.sub_at(0.7).is_none());
    }

    #[test]
    fn insertion_splits_a_crossing_caption_and_never_extends_it_over_new_footage() {
        let (mut edit, mut line) = caption_fixture();
        edit.subs = vec![crate::subs::Phrase {translation: None, speaker: 0, t0:9., t1:14., text:"a".into()}];
        let mut added = line.parts[0].clone();
        added.len = frame(7.);
        added.old = None;
        line.insert(vec![added]);
        remap(&mut edit, &line);
        assert_eq!(edit.subs.iter().map(|p|(p.t0,p.t1)).collect::<Vec<_>>(), [(6.,8.),(15.,18.)]);
        assert!(edit.sub_at(10.).is_none());
    }

    #[test]
    fn caption_times_follow_reordered_trimmed_sections_and_clip_at_edges() {
        let (mut edit, mut line) = caption_fixture();
        edit.subs = vec![crate::subs::Phrase{translation: None, speaker: 0, t0:2.,t1:4.,text:"left".into()},crate::subs::Phrase{translation: None, speaker: 0, t0:17.,t1:22.,text:"right".into()}];
        line.split();
        line.reorder(0);
        remap(&mut edit, &line);
        assert_eq!(edit.subs.iter().map(|p|(p.t0,p.t1)).collect::<Vec<_>>(), [(6.,8.),(8.,9.)]);
        assert_eq!(edit.sub_at(7.5).unwrap().text,"right");
        assert_eq!(edit.sub_at(8.5).unwrap().text,"left");
    }

    #[test]
    fn pending_splices_cannot_be_lost_by_close_switch_or_shutdown() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store, crossbeam_channel::unbounded().0), ctx);
        ed.e.dur = 10.;
        ed.e.b = 10.;
        ed.e.size = (1920,1080);
        ed.e.path = "single-track-fixture.mp4".into();
        ed.active_source = Some(serde_json::from_value(serde_json::json!({"sha256":vec![0u8;32],"bytes":20})).unwrap());
        ed.start_board();
        let b = ed.board.as_mut().unwrap();
        assert!(b.request_close());
        b.line.seek(90);
        b.split_here();
        assert!(b.dirty() && !b.request_close());
        assert!(ed.background_jobs_active());
        assert!(!ed.prepare_close());
        ed.start_board();
        let b = ed.board.as_mut().unwrap();
        assert_eq!(b.line.parts.len(), 2);
        assert!(b.confirm_discard);
        b.confirm_discard = false;
        b.history(false);
        assert!(!b.dirty() && b.request_close());
        let (_tx,rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        b.job = Some(Job{label:"Собираю",rx,stop:stop.clone(),percent:Default::default()});
        assert!(!ed.prepare_close() && ed.background_jobs_active());
        assert!(!stop.load(Ordering::Acquire));
        let b = ed.board.as_mut().unwrap();
        assert!(!b.request_close() && !b.confirm_discard);
        b.job = None;
        b.history(true);
        assert!(b.dirty());
        b.undo.clear(); // history cap has been reached
        assert!(b.pending() && !b.request_close());
    }
    #[test]
    fn plate_styles_roundtrip_and_resize() {
        let mut e = Edit::default();
        let ph = Phrase {
            translation: None,
            speaker: 0,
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
            translation: None,
            speaker: 0,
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
