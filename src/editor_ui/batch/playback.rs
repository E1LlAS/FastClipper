//! Single-use review of the prepared *edit*. The original video is never a fallback.
use super::*;
use crate::{clip_player::Preview, export_progress::Progress, live::SessionDir};
use egui::{Context, Key, Ui};
use std::sync::mpsc;

#[cfg(test)]
mod tests;

struct Movie {
    file: store::PendingFile,
    _folder: Arc<SessionDir>,
}

pub(super) struct Playback {
    index: usize,
    // Drop the player before the temporary file it reads.
    player: Preview,
    movie: Option<Movie>,
    progress: Arc<Progress>,
    pending: Option<mpsc::Receiver<Result<Movie, String>>>,
    error: String,
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

fn render(request: Request, progress: &Progress) -> Result<Movie, String> {
    // At most one preview encoder even if the user browses rapidly.
    static ENCODER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _slot = ENCODER.lock().unwrap_or_else(|e| e.into_inner());
    progress.check()?;
    let folder = SessionDir::new("batch-play")?;
    let file = request.render_preview(&folder.0.join("preview.mp4"), progress)?;
    Ok(Movie {
        file,
        _folder: folder,
    })
}

impl Playback {
    fn start(ctx: &Context, index: usize, request: Request, player: Preview) -> Self {
        let (send, pending) = mpsc::sync_channel(1);
        let progress = Arc::new(Progress::default());
        let running = progress.clone();
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("batch-playback".into())
            .spawn(move || {
                let item = render(request, &running);
                let _ = send.send(item);
                ctx.request_repaint();
            });
        let (pending, error) = match started {
            Ok(_) => (Some(pending), String::new()),
            Err(e) => (None, e.to_string()),
        };
        Self {
            index,
            player,
            movie: None,
            pending,
            progress,
            error,
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(pending) = &self.pending else {
            return;
        };
        match pending.try_recv() {
            Ok(Ok(movie)) => {
                self.player
                    .load(ctx, vec![movie.file.path().to_string_lossy().into_owned()]);
                self.movie = Some(movie);
            }
            Ok(Err(reason)) => self.error = reason,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.error = crate::t("Не удалось подготовить предпросмотр.").into()
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(120));
                return;
            }
        }
        self.pending = None;
    }

    fn content(&mut self, ui: &mut Ui, p: &Pal, h: f32) -> bool {
        if self.movie.is_some() {
            self.player.ui(ui, p, h);
            return false;
        }
        let mut retry = false;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), h),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.add_space((h * 0.5 - 40.).max(0.));
                if self.error.is_empty() {
                    let meter = self.progress.snapshot();
                    let title = meter.stage.title();
                    let label = if meter.fraction > 0. {
                        format!("{title} · {:.0}%", meter.fraction * 100.)
                    } else {
                        title.to_owned()
                    };
                    w::label(ui, p, label, w::T_TEXT, false);
                    ui.add(
                        egui::ProgressBar::new(meter.fraction as f32)
                            .desired_width(ui.available_width().min(340.))
                            .desired_height(5.)
                            .fill(w::mark(p)),
                    );
                } else {
                    w::modal_scroll((h * 0.38).max(38.)).show(ui, |ui| {
                        w::wrap(ui, p, &self.error, w::T_TEXT, false);
                    });
                    retry = w::button(ui, p, "Повторить", Kind::Soft).clicked();
                }
            },
        );
        retry
    }
}

#[cfg(debug_assertions)]
impl EditorUi {
    pub(crate) fn test_movie_ready(&self) -> bool {
        let view = self
            .batch
            .as_ref()
            .and_then(|b| b.playback.as_ref())
            .expect("movie view");
        assert!(view.error.is_empty(), "{}", view.error);
        view.movie.is_some()
    }
    pub(crate) fn test_review_movie(&mut self, ctx: &Context, step: u8) {
        let batch = self.batch.as_mut().expect("batch");
        if step == 0 {
            batch.play_clip(ctx, 0);
        } else {
            assert!(batch.playback.is_none());
            self.batch = None;
            self.tool = 2;
            self.e.subs = [
                (1, "Ты это тоже видел?"),
                (2, "Да, давай ещё раз!"),
                (1, "Смотри на левый край."),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (speaker, text))| subs::Phrase {
                translation: None,
                speaker,
                t0: i as f64 * 1.5,
                t1: (i + 1) as f64 * 1.5,
                text: text.into(),
            })
            .collect();
            self.e.speaker_colors = true;
            self.sub_sel = Some(0);
        }
    }
}

impl Batch {
    pub(super) fn play_clip(&mut self, ctx: &Context, index: usize) {
        let Some(row) = self.list.get(index).and_then(|row| row.output.as_ref()) else {
            return;
        };
        if self.job.is_some() || self.sending() {
            return;
        }
        let player = self
            .playback
            .take()
            .map(|mut view| {
                view.player.stop();
                std::mem::take(&mut view.player)
            })
            .unwrap_or_default();
        self.inspected = Some(index);
        self.playback = Some(Playback::start(ctx, index, row.request.clone(), player));
        ctx.request_repaint();
    }

    pub(super) fn show_playback(&mut self, ctx: &Context, p: &Pal) {
        let Some(view) = self.playback.as_mut() else {
            return;
        };
        view.poll(ctx);
        let index = view.index;
        let ready: Vec<_> = self
            .list
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.output.as_ref().map(|_| i))
            .collect();
        let Some(at) = ready.iter().position(|&n| n == index) else {
            self.playback = None;
            return;
        };
        let row = self.list[index].output.as_ref().unwrap();
        let mut change = None;
        let mut back = false;
        let modal = egui::Modal::new(egui::Id::unique("batch_templates"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(16))
            .show(ctx, |ui| {
                let screen = ctx.content_rect().size();
                ui.set_width((screen.x - 62.).clamp(280., 900.));
                ui.horizontal(|ui| {
                    let return_button = w::button(ui, p, "К списку", Kind::Soft);
                    if return_button.clicked() {
                        back = true;
                    }
                    let width = (ui.available_width()
                        - return_button.rect.width()
                        - ui.spacing().item_spacing.x)
                        .max(28.);
                    let title = &row.request.clip.title;
                    let response = ui.add_sized(
                        [width, w::CTL_H],
                        egui::Label::new(
                            egui::RichText::new(title)
                                .color(p.text)
                                .font(w::fb(w::T_TEXT)),
                        )
                        .truncate(),
                    );
                    crate::clip_player::Preview::title_tip(response, p, title);
                });
                let key = |k| crate::clip_player::key(ui, k);
                if key(Key::Space) && view.movie.is_some() {
                    view.player.toggle();
                }
                let previous = key(Key::ArrowLeft);
                let next = key(Key::ArrowRight);
                let info = if row.privacy_review {
                    crate::t("Проверь маски личных данных в редакторе.")
                } else if row.request.edit.look.sharp {
                    crate::t("Предпросмотр без нейросетевого увеличения.")
                } else {
                    ""
                };
                if !info.is_empty() {
                    w::wrap(ui, p, info, w::T_HINT, true);
                }
                let h = (screen.y - if info.is_empty() { 146. } else { 184. }).clamp(126., 700.);
                if view.content(ui, p, h) {
                    change = Some(index);
                }
                ui.horizontal(|ui| {
                    let compact = ui.available_width() < 370.;
                    let width = if compact {
                        w::CTL_H + 4.
                    } else {
                        w::button_width(ui, "Предыдущий").max(w::button_width(ui, "Следующий"))
                    };
                    let center =
                        (ui.available_width() - 2. * width - 2. * ui.spacing().item_spacing.x)
                            .max(52.);
                    let prev = ui
                        .add_enabled_ui(at > 0, |ui| {
                            w::button_exact(
                                ui,
                                p,
                                if compact {
                                    "‹"
                                } else {
                                    "Предыдущий"
                                },
                                Kind::Soft,
                                width,
                            )
                        })
                        .inner
                        .on_hover_text(crate::t("Предыдущий клип · ←"));
                    if at > 0 && (prev.clicked() || previous) {
                        change = Some(ready[at - 1]);
                    }
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(center, w::CTL_H), egui::Sense::hover());
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{} / {}", at + 1, ready.len()),
                        w::fb(w::T_TEXT),
                        p.text,
                    );
                    let more = at + 1 < ready.len();
                    let forward = ui
                        .add_enabled_ui(more, |ui| {
                            w::button_exact(
                                ui,
                                p,
                                if compact { "›" } else { "Следующий" },
                                Kind::Soft,
                                width,
                            )
                        })
                        .inner
                        .on_hover_text(crate::t("Следующий клип · →"));
                    if more && (forward.clicked() || next) {
                        change = Some(ready[at + 1]);
                    }
                });
            });
        if back || modal.should_close() {
            self.playback = None;
            ctx.request_repaint();
        } else if let Some(i) = change {
            self.play_clip(ctx, i);
        }
    }
}
