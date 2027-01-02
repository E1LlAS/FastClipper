//! Pick public lines or compose local ones. Fetching an archive is always explicit.
use super::*;
use crate::chat_lines::{self, ChatGroup, ChatLine, ChatStyle, MAX_LINES};

mod feed;
mod inspector;
mod source;
#[cfg(test)]
mod tests;

struct Request {
    cancel: Arc<AtomicBool>,
    response: std::sync::mpsc::Receiver<Result<Vec<ChatLine>, String>>,
    range: (f64, f64),
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct LineEdit {
    layer: usize,
    row: usize,
    original: ChatLine,
    draft_name: String,
    draft_text: String,
}

#[derive(Default)]
pub(super) struct Panel {
    live: Vec<ChatLine>,
    archive: Option<((f64, f64), Vec<ChatLine>)>,
    archive_active: bool,
    archive_available: bool,
    pending: Option<Request>,
    note: String,
    query: String,
    follow: feed::Follow,
    mode: usize,
    nickname: String,
    message: String,
    editing: Option<LineEdit>,
    focus_row: Option<(usize, usize)>,
    pub(super) separate_source: bool,
    settings: ChatGroup,
    font_size: f32,
    pub(super) new_group: bool,
}

impl Panel {
    pub(super) fn open(clip: &Clip) -> Self {
        let live = chat_lines::local(clip);
        let archive_available = chat_lines::load::available(clip);
        Self {
            mode: usize::from(live.is_empty() && !archive_available),
            live,
            archive_available,
            font_size: 56.,
            ..Default::default()
        }
    }

    pub(super) fn for_source(clip: &Clip, edit: &Edit) -> Self {
        let mut panel = Self::open(clip);
        if let Some(reel) = &edit.reel {
            panel.live = reel.chat_lines(&panel.live);
            panel.archive_available = false;
            panel.mode = usize::from(panel.live.is_empty());
        }
        panel
    }

    // Replace just the input feed. Text being composed, selected layers
    // and their appearance belong to the current edit, not to the file.
    pub(super) fn refresh_source(&mut self, clip: &Clip, edit: &Edit) {
        let fresh = Self::for_source(clip, edit);
        self.pending = None;
        self.archive = None;
        self.archive_active = false;
        self.archive_available = fresh.archive_available;
        self.live = fresh.live;
        self.note.clear();
        self.query.clear();
        self.follow = feed::Follow::default();
        if fresh.mode == 1
            || (self.editing.is_none() && self.nickname.is_empty() && self.message.is_empty())
        {
            self.mode = fresh.mode;
        }
    }

    fn lines(&self) -> &[ChatLine] {
        if self.archive_active
            && let Some((_, lines)) = &self.archive
        {
            return lines;
        }
        &self.live
    }

    fn range(a: f64, b: f64, cursor: f64) -> (f64, f64) {
        let start = (cursor - 120.).clamp(a, (b - 240.).max(a));
        (start, (start + 240.).min(b))
    }

    pub(super) fn poll(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(req) = &self.pending else {
            return;
        };
        let result = match req.response.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err(crate::t("Не удалось загрузить чат. Попробуй позже.").into())
            }
        };
        match result {
            Ok(lines) if !lines.is_empty() => {
                self.archive = Some((req.range, lines));
                self.query.clear();
                self.archive_active = true;
                self.follow = feed::Follow::default();
                self.note.clear();
            }
            Ok(_) => self.note = crate::t("Для этого отрезка нет архива чата.").into(),
            Err(err) => self.note = err,
        }
        self.pending = None;
    }

    fn begin_edit(&mut self, layer: usize, row: usize, line: ChatLine) {
        self.finish_edit();
        self.mode = 1;
        self.editing = Some(LineEdit {
            layer,
            row,
            draft_name: std::mem::replace(&mut self.nickname, line.author.clone()),
            draft_text: std::mem::replace(&mut self.message, line.text.clone()),
            original: line,
        });
    }

    pub(super) fn finish_edit(&mut self) {
        if let Some(edit) = self.editing.take() {
            self.nickname = edit.draft_name;
            self.message = edit.draft_text;
        }
    }
}

impl EditorUi {
    pub(crate) fn editing_chat(&self) -> bool {
        self.tool == CHAT_TOOL
            && self.time_sel.is_none()
            && !self.output_options
            && self.board.is_none()
    }

    pub(super) fn chat_layer(&self) -> Option<usize> {
        if let Some(Layer::Text(i)) = self.e.layer
            && self.e.texts.get(i)?.chat.is_some()
        {
            Some(i)
        } else {
            None
        }
    }

    // Opening a draft does not restore ephemeral UI selection. Prefer a
    // group actually on screen, then the one closest to the playhead.
    pub(super) fn nearest_chat_layer(&self) -> Option<usize> {
        let now = self.player.now_pos() - self.e.a;
        let mut closest = None;
        for (index, t) in self.e.texts.iter().enumerate().rev() {
            let Some(g) = t.chat.as_ref() else {
                continue;
            };
            if g.schedule_on(t.at, &self.e, &|s| s).mask(now).is_some() {
                return Some(index);
            }
            for i in 0..g.entries.len().min(MAX_LINES) {
                let d = (g.at(t.at, i) - now).abs();
                if closest.is_none_or(|(_, best)| d < best) {
                    closest = Some((index, d));
                }
            }
        }
        closest.map(|(i, _)| i)
    }

    fn load_chat(&mut self) {
        if !self.chat.archive_available || self.chat.pending.is_some() {
            return;
        }
        let Some(clip) = self.clip.clone() else {
            return;
        };
        let range = Panel::range(self.e.a, self.e.b, self.player.now_pos());
        if range.1 <= range.0 {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let ctx = self.ctx.clone();
        let (tx, response) = std::sync::mpsc::sync_channel(1);
        let launch = std::thread::Builder::new()
            .name("clip-chat".into())
            .spawn(move || {
                let result = chat_lines::load::fetch(&clip, range.0, range.1, &flag);
                if !flag.load(Ordering::Relaxed) {
                    let _ = tx.send(result);
                    ctx.request_repaint();
                }
            });
        if launch.is_err() {
            self.chat.note = crate::t("Не удалось загрузить чат. Попробуй позже.").into();
        } else {
            self.chat.note.clear();
            self.chat.pending = Some(Request {
                cancel,
                response,
                range,
            });
        }
    }

    pub(crate) fn chat_entry(&self, clip: &Clip) -> Option<chat_lines::ReadFrom> {
        use chat_lines::ReadFrom;
        if clip.edited() {
            return None;
        }
        let edit = if self.current_clip_id() == Some(clip.id.as_str()) {
            Some(&self.e)
        } else {
            self.drafts.get(&clip.id).map(|draft| &draft.edit)
        };
        let local = chat_lines::local(clip);
        if let Some(reel) = edit.and_then(|e| e.reel.as_ref()) {
            return (!reel.chat_lines(&local).is_empty()).then_some(ReadFrom::Current);
        }
        if !local.is_empty() {
            return Some(ReadFrom::Current);
        }
        chat_lines::load::available(clip).then_some(ReadFrom::Archive)
    }

    pub(crate) fn open_chat_view(&mut self, view: crate::chat_lines::ReadFrom) {
        if self.chat.live.is_empty() && !self.chat.archive_available {
            return;
        }
        // A reassembled timeline has its own clock. Keep the saved cursor
        // there, and leave the project's trim and all existing groups intact.
        if !self.chat.live.is_empty() {
            // A late archive reply must not replace the saved transcript.
            self.chat.pending = None;
            self.chat.note.clear();
            self.chat.archive_active = false;
        } else if view == chat_lines::ReadFrom::Archive && self.chat.archive_available {
            let at = self.player.now_pos();
            if self.chat.archive.as_ref().is_some_and(|((a, b), _)| (*a..*b).contains(&at)) {
                self.chat.pending = None;
                self.chat.archive_active = true;
                self.chat.note.clear();
            } else {
                self.chat.archive_active = false;
                if self.chat.pending.as_ref().is_some_and(|req| !(req.range.0..req.range.1).contains(&at)) {
                    self.chat.pending = None;
                }
                self.load_chat();
            }
        }
        if let chat_lines::ReadFrom::At(at) = view && self.e.reel.is_none() {
            self.show_chat_at(at);
        }
        // A previous visit may have left only a monitor or the output tab
        // visible. The external command always opens the transcript itself.
        if self.large_preview.is_some() {
            self.preview_mode(None);
        }
        self.reveal_inspector(Favorite::Panel(CHAT_TOOL));
        self.chat.mode = 0;
        self.chat.query.clear();
        self.chat.follow = Default::default();
    }

    fn show_chat_at(&mut self, time: f64) {
        let at = time.clamp(self.e.a, (self.e.b - 0.001).max(self.e.a));
        if self.timeline_zoom > 1. {
            self.zoom_timeline(1., inserted_time(at, self.e.a, &self.e.pauses()), None);
        }
        self.seek_preview(at);
    }

    fn update_chat_layer(&mut self, i: usize) {
        let Some(t) = self.e.texts.get_mut(i) else {
            return;
        };
        let Some(g) = t.chat.as_ref() else {
            return;
        };
        self.chat.settings = ChatGroup {
            style: g.style,
            seconds: g.seconds,
            limit: g.limit,
            sequence: g.sequence,
            ..Default::default()
        };
        self.chat.font_size = t.size;
        t.length = Some(g.length_on(self.e.a + t.at, self.e.reel.as_ref()));
        t.text = crate::tf!("Чат · {}", g.entries.len());
    }

    pub(super) fn add_line(&mut self, line: ChatLine) -> bool {
        let span = self.e.span();
        if span <= 0. || !line.at.is_finite() || line.at < self.e.a || line.at >= self.e.b {
            return false;
        }
        if self.e.cut_at(line.at - self.e.a).is_some() {
            self.say(crate::t("Этот момент вырезан. Выбери другой кадр."));
            return false;
        }
        self.commit_step();
        let mut row = 0;
        let mut cursor = line.at;
        let at = cursor - self.e.a;
        let mut i = self.chat_layer();
        if i.is_none() && !self.chat.new_group {
            i = self.nearest_chat_layer();
        }
        let index = if let Some(i) = i {
            let t = &mut self.e.texts[i];
            let Some(g) = t.chat.as_mut() else {
                return false;
            };
            let (insertion, _) = g.insertion(t.at, at);
            if !g.push(&mut t.at, at, line) {
                self.say(crate::t(
                    "В группе до 12 сообщений. Создай ещё одну группу.",
                ));
                return false;
            }
            row = insertion;
            cursor = self.e.a + g.at(t.at, insertion);
            i
        } else {
            let mut group = self.chat.settings.clone();
            let mut start = at;
            if !group.push(&mut start, at, line) {
                return false;
            }
            let fonts = paint::available();
            let font = fonts
                .iter()
                .find(|f| f.as_str() == "Segoe UI Bold")
                .or_else(|| fonts.first())
                .cloned()
                .unwrap_or_default();
            let size = if self.chat.font_size > 0. {
                self.chat.font_size
            } else {
                56.
            };
            let index = self.e.texts.len();
            self.e.texts.push(Text {
                chat: Some(group),
                text: String::new(),
                font,
                size,
                color: "#ffffff".into(),
                x: 0.5,
                y: 0.65,
                anim: TEXT_ANIMS[0].into(),
                out: edit::TEXT_OUTS[0].into(),
                at: start,
                length: None,
            });
            index
        };
        self.chat.new_group = false;
        self.chat.focus_row = Some((index, row));
        self.update_chat_layer(index);
        self.select_text(index);
        self.show_chat_at(cursor);
        true
    }

    fn remove_chat_line(&mut self, index: usize) {
        let Some(i) = self.chat_layer() else {
            return;
        };
        self.commit_step();
        let t = &mut self.e.texts[i];
        let Some(g) = t.chat.as_mut() else {
            return;
        };
        g.remove(&mut t.at, index);
        if self.chat.editing.is_some() {
            self.chat.finish_edit();
        }
        if g.entries.is_empty() {
            self.delete_selected();
        } else {
            self.update_chat_layer(i);
        }
    }

    fn own_source_time(&self) -> f64 {
        self.player
            .now_pos()
            .clamp(self.e.a, (self.e.b - 1. / 30.).max(self.e.a))
    }

    fn own_display_time(&self) -> f64 {
        let at = self.own_source_time();
        if self.chat.new_group {
            return at;
        }
        let Some(i) = self.chat_layer().or_else(|| self.nearest_chat_layer()) else {
            return at;
        };
        let t = &self.e.texts[i];
        let Some(g) = t.chat.as_ref() else {
            return at;
        };
        self.e.a + g.insertion(t.at, at - self.e.a).1
    }

    fn save_own_line(&mut self) -> bool {
        let at = self.own_source_time();
        let Some(mut message) = ChatLine::new(at, &self.chat.nickname, &self.chat.message, None)
        else {
            return false;
        };
        message.manual = true;
        if let Some(edit) = &self.chat.editing {
            let (i, j, expected) = (edit.layer, edit.row, edit.original.clone());
            if self.chat_layer() != Some(i) {
                return false;
            }
            self.commit_step();
            let t = &mut self.e.texts[i];
            let Some(g) = &mut t.chat else {
                return false;
            };
            let Some(entry) = g.entries.get_mut(j) else {
                return false;
            };
            // Never replace a different row after undo, removal or a group switch.
            if entry.line != expected || !entry.line.manual {
                return false;
            }
            message.at = entry.line.at;
            entry.line = message;
            let when = self.e.a + g.at(t.at, j);
            self.show_chat_at(when);
            self.chat.finish_edit();
        } else {
            if !self.add_line(message) {
                return false;
            }
            self.chat.message.clear();
        }
        true
    }
}

#[cfg(debug_assertions)]
impl EditorUi {
    pub(crate) fn test_chat_pos(&self) -> f64 {
        self.player.now_pos()
    }
    pub(crate) fn test_chat_sync(&self) -> bool {
        self.chat.follow.enabled(&self.chat.query)
    }
    pub(crate) fn test_chat_panel(&mut self, manual: bool) {
        self.set_tool(CHAT_TOOL, 0.);
        self.chat.mode = usize::from(manual);
    }
}
