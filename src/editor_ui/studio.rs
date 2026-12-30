//! Optional editor controls. Keep the existing frame, sound and blur
//! inspectors compact. Only active data adds rows to the timeline.
use super::*;
use edit::studio::{
    self as effects, follow,
    keys::{Curve, Key, Param, Target},
    models::Model,
    portrait, privacy, stems,
};
use std::sync::{Mutex, atomic::AtomicUsize};
static RUNNING: AtomicUsize = AtomicUsize::new(0);
struct ActiveJob;
impl ActiveJob {
    fn begin() -> Self {
        RUNNING.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for ActiveJob {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}
use std::time::{Duration, Instant};
mod camera;
mod hidden;
mod keyframes;
mod preview;
mod sound;

#[derive(Default)]
pub(super) struct State {
    pub(super) preview: preview::Preview,
    job: Option<Job>,
    current: Option<Arc<follow::Candidates>>,
    candidate_tex: Option<TextureHandle>,
    candidate: usize,
    settings: follow::Settings,
    portrait: portrait::Options,
    privacy: privacy::Options,
    sample: Option<stems::Mix>,
    selected: Option<usize>,
    private_drag: Option<hidden::Drag>,
    pub(super) private_edit: bool,
    open_follow: bool,
    open_portrait: bool,
    open_privacy: bool,
    open_sound: bool,
    scope: [Scope; 4],
    key: keyframes::KeyUi,
    status: Option<(Task, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Follow,
    Portrait,
    Privacy,
    Voice,
}
enum Outcome {
    People(follow::Candidates),
    Motion(follow::PathTrack),
    Cutout(portrait::Cutout),
    Privacy(f64, f64, Vec<privacy::Area>),
    Voice(stems::Mix, bool),
}
struct Job {
    task: Task,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<String>>,
    rx: crossbeam_channel::Receiver<effects::Result<Outcome>>,
    source: String,
    layout: String,
    audio: usize,
    revision: Option<(u64, std::time::SystemTime)>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
#[derive(Clone, Copy, Default)]
struct Scope {
    mode: usize,
    custom: Option<(f64, f64)>,
}
impl Scope {
    fn show(&mut self, ui: &mut Ui, p: &Pal, e: &Edit, at: f64) -> (f64, f64) {
        let scene = e.scene_at(at);
        let mut choices = vec![
            (0, crate::t("Выбранный отрезок")),
            (1, crate::t("Весь исходник")),
            (2, crate::t("Задать границы")),
        ];
        if !e.scenes.is_empty() {
            choices.push((3, crate::t("Текущая сцена")))
        }
        if self.mode >= choices.len() {
            self.mode = 0;
        }
        combo(ui, p, crate::t("Область"), &mut self.mode, &choices);
        let range = match self.mode {
            1 => (0., e.dur),
            2 => {
                let range = self.custom.get_or_insert((e.a, e.b));
                let min = 0.034f64.min(e.dur.max(0.));
                range.0 = range.0.clamp(0., (e.dur - min).max(0.));
                range.1 = range.1.clamp((range.0 + min).min(e.dur), e.dur);
                let hi = (range.1 - min).max(0.);
                let lo = (range.0 + min).min(e.dur);
                for (title, v, lo, hi) in
                    [(crate::t("С"), &mut range.0, 0., hi), (crate::t("До"), &mut range.1, lo, e.dur)]
                {
                    ui.horizontal_wrapped(|ui| {
                        w::form_label(ui, p, title, 28., true);
                        w::stepper(ui, p, v, 0.1, lo, hi, 2, crate::t(" с"));
                        if w::button(ui, p, "Здесь", Kind::Soft).clicked() {
                            *v = at.clamp(lo, hi);
                        }
                    });
                }
                *range
            }
            3 => (
                e.scenes.get(scene).map_or(e.a, |s| s.at.max(e.a)),
                e.scenes.get(scene + 1).map_or(e.b, |s| s.at.min(e.b)),
            ),
            _ => (e.a, e.b),
        };
        w::label(
            ui,
            p,
            format!(
                "{} – {} · {}",
                t_fmt(range.0),
                t_fmt(range.1),
                t_fmt((range.1 - range.0).max(0.))
            ),
            w::T_HINT,
            true,
        );
        range
    }
}
/// The same label column keeps camera, privacy and audio controls aligned.
/// Long names can use a second line without pushing the value off the edge.
fn field_label(ui: &mut Ui, p: &Pal, title: &str) -> egui::Response {
    let width = (ui.available_width() * 0.39).clamp(72., 118.);
    ui.allocate_ui(vec2(width, w::CTL_H), |ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(egui::RichText::new(title).font(w::f(w::T_HINT)).color(p.muted)).wrap())
    }).inner
}

fn combo<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &Pal,
    title: &str,
    value: &mut T,
    choices: &[(T, &str)],
) -> bool {
    let old = *value;
    ui.horizontal(|ui| {
        let name = choices
            .iter()
            .find(|(k, _)| *k == *value)
            .map_or(crate::t("Выбрать"), |k| k.1);
        let label = field_label(ui, p, title);
        egui::ComboBox::from_id_salt(("studio-choice", title))
            .selected_text(name)
            .width(ui.available_width())
            .truncate()
            .show_combo(ui, |ui| {
                for &(k, name) in choices {
                    ui.fc_value(value, k, name);
                }
            })
            .response
            .labelled_by(label.id);
    });
    old != *value
}
fn number(
    ui: &mut Ui,
    p: &Pal,
    title: &str,
    val: &mut f64,
    lo: f64,
    hi: f64,
    step: f64,
    unit: &str,
) -> bool {
    ui.horizontal(|ui| {
        let label = field_label(ui, p, title);
        ui.spacing_mut().interact_size.x = 68.;
        tools::fit_value_slider(ui, 0.);
        w::number(
            ui,
            egui::Slider::new(val, lo..=hi).step_by(step).suffix(unit),
        )
        .labelled_by(label.id)
        .changed()
    })
    .inner
}
fn knob(ui: &mut Ui, p: &Pal, title: &str, val: &mut f32, lo: f64, hi: f64, step: f64, unit: &str) {
    let mut v = *val as f64;
    if number(ui, p, title, &mut v, lo, hi, step, unit) {
        *val = v as f32
    }
}
fn disclosure(ui: &mut Ui, p: &Pal, title: &str, open: &mut bool, applied: bool) -> bool {
    let mark = if *open { "−" } else { "+" };
    let label = if applied {
        crate::tf!("{mark}  {title} · в клипе")
    } else {
        format!("{mark}  {title}")
    };
    if w::button(ui, p, &label, Kind::Soft)
        .on_hover_text(if *open {
            crate::t("Свернуть настройки")
        } else {
            crate::t("Раскрыть настройки")
        })
        .clicked()
    {
        *open = !*open;
    }
    *open
}
fn model_download_note(m: Model) -> String {
    crate::tf!(
        "При запуске загрузится {} · {}. Обработка на этом компьютере.",
        m.label(),
        crate::transfer::size(m.size())
    )
}

#[test]
fn voice_model_note_matches_the_download_in_both_languages() {
    use crate::i18n::{self, Language};
    let model = Model::Voice;
    for (language, amount) in [(Language::Ru, "29,7 МБ"), (Language::En, "29.7 MB")] {
        i18n::set(language);
        assert!(model_download_note(model).contains(amount));
        let status = crate::transfer::file_progress(model.label(), 1_000_000, model.size());
        assert!(status.contains(amount), "{status}");
    }
    i18n::set(Language::Ru);
}

fn model_note(ui: &mut Ui, p: &Pal, m: Model) -> bool {
    let available = m
        .path()
        .metadata()
        .is_ok_and(|v| v.is_file() && v.len() == m.size());
    if !available {
        w::wrap(ui, p, model_download_note(m), w::T_HINT, true);
    }
    available
}

impl EditorUi {
    fn scope(&mut self, ui: &mut Ui, p: &Pal, task: Task) -> (f64, f64) {
        let at = self.player.now_pos();
        self.studio.scope[task as usize].show(ui, p, &self.e, at)
    }
    fn studio_start(
        &mut self,
        task: Task,
        neural: bool,
        run: impl FnOnce(&Edit, &effects::Work) -> effects::Result<Outcome> + Send + 'static,
    ) {
        if self.studio.job.is_some() {
            return;
        }
        self.commit_step();
        let e = self.e.clone();
        let ctx = self.ctx.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(crate::t("Готовлю обработку…").to_string()));
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.studio.status = None;
        self.studio.job = Some(Job {
            task,
            stop: stop.clone(),
            progress: progress.clone(),
            rx,
            revision: cam_file(&e.path),
            source: e.path.clone(),
            layout: analysis_scope::visual_layout_key(&e),
            audio: e.audio_track.unwrap_or(0),
        });
        let active = ActiveJob::begin();
        std::thread::spawn(move || {
            let _active = active;
            let report = |text: String| {
                if let Ok(mut s) = progress.lock() {
                    *s = text;
                }
            };
            let result = (|| {
                let _guard = if neural {
                    report(crate::t("Ожидаю доступную модель…").into());
                    Some(crate::performance::acquire_ai(&stop)?)
                } else {
                    None
                };
                effects::check(&stop)?;
                run(
                    &e,
                    &effects::Work {
                        stop: &stop,
                        step: &report,
                        start: Instant::now(),
                    },
                )
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.ctx.request_repaint_after(Duration::from_millis(100));
    }
    fn studio_progress(&mut self, ui: &mut Ui, p: &Pal, task: Task, neural: bool) -> bool {
        if let Some(job) = &self.studio.job {
            let text = job.progress.lock().map(|s| s.clone()).unwrap_or_default();
            w::wrap(ui, p, text, w::T_HINT, false);
            if !job.stop.load(Ordering::Acquire)
                && w::button(ui, p, "Отменить обработку", Kind::Soft).clicked()
            {
                job.stop.store(true, Ordering::Release);
            }
            return false;
        }
        if let Some((kind, note)) = &self.studio.status
            && *kind == task
        {
            w::wrap(ui, p, note, w::T_HINT, true);
        }
        if neural && !store::neural() {
            w::wrap(
                ui,
                p,
                crate::t("Включи нейросети в настройках программы."),
                w::T_HINT,
                true,
            );
            return false;
        }
        self.e.dur > 0.
    }
    pub(crate) fn studio_running(&self) -> bool {
        self.studio.job.is_some() || RUNNING.load(Ordering::Acquire) > 0
    }

    pub(super) fn poll_studio(&mut self) {
        let Some(job) = &self.studio.job else { return };
        let result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Err(crate::t("Обработка прервана. Попробуй более короткий отрезок.").into())
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {
                self.ctx.request_repaint_after(Duration::from_millis(120));
                return;
            }
        };
        let job = self.studio.job.take().unwrap();
        let task = job.task;
        let changed = job.source != self.e.path
            || job.revision != cam_file(&self.e.path)
            || if task == Task::Voice {
                job.audio != self.e.audio_track.unwrap_or(0)
            } else {
                job.layout != analysis_scope::visual_layout_key(&self.e)
            };
        let result = if job.stop.load(Ordering::Acquire) {
            Err(crate::t("Обработка отменена.").into())
        } else if changed {
            Err(crate::t("Исходник, рамки или озвучка изменились. Запусти обработку заново.").into())
        } else {
            result
        };
        self.commit_step();
        let status = match result {
            Err(e) => e,
            Ok(Outcome::People(c)) => {
                self.studio.candidate = 0;
                self.studio.candidate_tex = None;
                self.studio.current = Some(Arc::new(c));
                crate::t("Выбери человека на кадре.").into()
            }
            Ok(Outcome::Motion(path)) => {
                let n = path.points.len();
                self.e
                    .studio
                    .follows
                    .retain(|p| p.slot != path.slot || p.from < path.from || p.to > path.to);
                self.e.studio.follows.push(path);
                self.studio.current = None;
                self.studio.candidate_tex = None;
                self.tracks_preview = 1;
                crate::tf!("Автокадрирование завершено. Точек движения · {n}. Проверь переходы между сценами.")
            }
            Ok(Outcome::Cutout(c)) => {
                self.e
                    .studio
                    .cutouts
                    .retain(|old| old.slot != c.slot || old.from < c.from || old.to > c.to);
                self.e.studio.cutouts.push(c);
                self.tracks_preview = 1;
                crate::t("Фон обработан. Проверь края при движении.").into()
            }
            Ok(Outcome::Voice(mix, preview)) => {
                if preview {
                    self.studio.sample = Some(mix);
                    crate::t("Проба готова. Сравни звук до и после разделения.").into()
                } else {
                    self.e.studio.mix = Some(mix);
                    self.studio.sample = None;
                    crate::t("Голос отделён. Настрой громкость двух дорожек.").into()
                }
            }
            Ok(Outcome::Privacy(from, to, list)) => {
                let count = list.len();
                let first = list.first().map(|a| a.from);
                self.e.studio.privacy.replace_range(from, to, list);
                self.studio.selected = first
                    .and_then(|t| self.e.studio.privacy.areas.iter().position(|a| a.from == t));
                self.studio.private_edit = true;
                self.tracks_preview = 1;
                if let Some(at) = first {
                    self.seek_preview(at)
                }
                crate::tf!("Найдено областей · {count}. Проверь видео вручную.")
            }
        };
        self.commit_step();
        self.studio.preview.invalidate();
        self.studio.status = Some((task, status.clone()));
        self.say(status);
    }
}
