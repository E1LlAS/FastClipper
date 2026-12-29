use super::*;
use crate::w::{self, Kind};
use std::sync::{Mutex, atomic::AtomicUsize};
use std::time::Instant;

static NOTICE: Mutex<Option<Notice>> = Mutex::new(None);
static CTX: Mutex<Option<egui::Context>> = Mutex::new(None);
mod playback;
// Preview and header use the same acting clock, including the final release.
const SCENE_SECONDS: f64 = 4.;
const SCREEN_OPEN: f32 = 0.81;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub(crate) enum Scene { Shield = 2, Screening = 4 }

/// Transient scene acting only. Never written back into the interactive mascot state.
#[derive(Clone, Copy, Default)]
pub(super) struct Acting {
    pub(super) gaze: Vec2,
    pub(super) shut: f32,
    pub(super) squint: f32,
    pub(super) smile: f32,
    pub(super) brow: f32,
    pub(super) squash: f32,
    pub(super) lean: Vec2,
}

pub(super) fn acting(scene: Scene, elapsed: f32) -> Option<Acting> {
    art::acting(scene,elapsed)
}

pub(crate) const TOGETHER: [Scene; 2] = [Scene::Shield, Scene::Screening];

impl Scene {
    fn pref(self, p: &mut crate::store::ScenePrefs) -> &mut bool {
        match self {
            Self::Shield => &mut p.shield, Self::Screening => &mut p.screening,
        }
    }
    fn enabled(self, p: crate::store::ScenePrefs) -> bool {
        let mut p=p;
        (!TOGETHER.contains(&self) || p.helper) && *self.pref(&mut p)
    }
    fn title(self) -> &'static str {
        match self {
            Self::Shield => crate::t("Закрывать глаза при 18+"),
            Self::Screening => crate::t("Показывать готовый ролик"),
        }
    }
    fn explanation(self) -> &'static str {
        match self {
            Self::Shield => crate::t("Сценка после того, как визуальная проверка нашла участок 18+. Не меняет настройки самой проверки."),
            Self::Screening => crate::t("После сохранения Фастик показывает до двух секунд ролика без звука. Кнопка «Показать» использует только рисунок."),
        }
    }
}

pub(crate) fn settings(ui: &mut Ui, p: &Pal, prefs: &mut crate::store::ScenePrefs, scenes: &[Scene]) {
    let group = ui.scope_id().with("job_scene_options");
    let now = ui.input(|i| i.time);
    let allowed = !scenes.contains(&Scene::Shield) || prefs.helper;
    let top = ui.next_widget_position().y;
    let mut right = ui.next_widget_position().x;
    let mut started_here = false;
    for &scene in scenes {
        ui.push_id(scene as u8, |ui| {
            let play = ui.add_enabled_ui(allowed, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut check = |ui: &mut Ui| {
                        let on = scene.pref(prefs);
                        let check = w::check(ui,p,on,scene.title()).on_hover_text(scene.explanation());
                        check.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, check.enabled(), *on, scene.title()));
                        if check.has_focus() {
                            ui.painter().rect_stroke(check.rect.shrink(1.),6,Stroke::new(1.5,p.text),egui::StrokeKind::Inside);
                        }
                    };
                    if ui.available_width() >= 370. {
                        ui.allocate_ui_with_layout(vec2(239., w::CTL_H),egui::Layout::left_to_right(egui::Align::Center),
                            |ui| { ui.set_min_width(239.); check(ui); });
                    } else { check(ui); }
                    let play=w::button(ui,p,"Показать",Kind::Soft).on_hover_text(crate::t("Показать сценку без запуска обработки"));
                    play.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, play.enabled(),
                        crate::tf!("Показать: {}",scene.title())));
                    right = right.max(play.rect.right());
                    play.clicked()
                }).inner
            }).inner;
            if play && allowed {
                started_here = true;
                ui.ctx().data_mut(|d| d.insert_temp(group, (scene, now)));
            }
        });
    }
    let demo = ui.ctx().data(|d| d.get_temp::<(Scene,f64)>(group));
    if let Some((scene, started)) = demo.filter(|(_, t)| (0.0..SCENE_SECONDS).contains(&(now - t)))
        && scenes.contains(&scene) && allowed {
        // Keep the settings controls stationary. On small windows use a single
        // area below the group instead of inserting rows between buttons.
        let room = ui.max_rect().right() - right - 16.;
        let area = if room >= 100. {
            Rect::from_min_size(pos2(right+16.,top),vec2(room.min(160.),72.))
        } else {
            ui.allocate_exact_size(vec2(ui.available_width().min(160.),76.),Sense::hover()).0
        };
        if started_here { ui.scroll_to_rect(area,None); }
        if ui.is_rect_visible(area) {
            // The rigid headband needs a little extra headroom while it is
            // lifted. Keep the same size, not a rescaled prop.
            let offset=vec2(-10.,-2.);
            let r=Rect::from_center_size(area.center()+offset,Vec2::splat(40.));
            let painter = ui.painter().with_clip_rect(area);
            painter.rect_filled(area,8,p.field);
            let st=State::default();
            let elapsed = (now-started) as f32;
            if let Some(body) = st.paint_acting(&painter,r,r.width(),p,p.festive,acting(scene,elapsed)) {
                draw_scene(&painter,r,body,p,scene,None,elapsed);
            }
            request_motion_frame(ui, 1. / 30.);
        }
    }
}

fn wake() {
    if let Some(ctx) = CTX.lock().unwrap().as_ref() { ctx.request_repaint(); }
}

const SHIELD_READY: usize = 1;
const SHOW_READY: usize = 2;
static READY: AtomicUsize = AtomicUsize::new(0);

struct Notice {
    at: Instant,
    kind: Scene,
    file: Option<std::path::PathBuf>,
}

fn permissions(p: crate::store::ScenePrefs, focused: bool, calm: bool) -> usize {
    if calm { return 0; }
    let mut bits=0;
    if focused && p.helper {
        if p.shield { bits |= SHIELD_READY; }
        if p.screening { bits |= SHOW_READY; }
    }
    bits
}

fn notice(kind: Scene, flag: usize, file: Option<&std::path::Path>) {
    if CALM.load(Ordering::Relaxed) { return; }
    let mut slot = NOTICE.lock().unwrap();
    if READY.load(Ordering::Acquire) & flag == 0 { return; }
    *slot = Some(Notice { at: Instant::now(), kind, file: file.map(|p| p.to_owned()) });
    drop(slot);
    wake();
}

pub(crate) fn shield() { notice(Scene::Shield, SHIELD_READY, None); }
pub(crate) fn screening(file: &std::path::Path) { notice(Scene::Screening, SHOW_READY, Some(file)); }

/// A hidden header never calls prepare. Revoke posting permission while
/// holding the same lock as notice(), then drop any in-flight local strip.
pub(super) fn suspend(ctx: &egui::Context) {
    {
        let mut slot = NOTICE.lock().unwrap();
        READY.store(0, Ordering::Release);
        *slot = None;
    }
    playback::cancel(ctx);
}
#[cfg(any(windows, test))]
pub(super) struct Cue {
    pub kind: Scene,
    elapsed: f32,
    movie: Option<playback::Frame>,
}

/// Called even in calm mode and on hidden frames so an earlier export cannot
/// resurface after re-enabling a setting or switching back to this window.
pub(super) fn prepare(ui: &Ui, p: &Pal, now: f64) -> Option<Cue> {
    *CTX.lock().unwrap() = Some(ui.ctx().clone());
    let focused = super::interactive(ui) && !crate::performance::gaming()
        && ui.style().animation_time > 0.;
    let calm = CALM.load(Ordering::Relaxed);
    let allowed = focused && !calm;
    let mut slot = NOTICE.lock().unwrap();
    READY.store(permissions(p.scenes, focused, calm), Ordering::Release);
    if slot.as_ref().is_some_and(|n| !allowed || !n.kind.enabled(p.scenes) || n.at.elapsed() >= Duration::from_secs_f64(SCENE_SECONDS)) {
        *slot = None;
    }
    let notice = slot.as_ref().map(|n| (n.kind,n.at));
    let event = notice.filter(|(kind,_)| *kind == Scene::Screening).map(|(_,at)|at);
    let file = slot.as_mut().and_then(|n|n.file.take());
    drop(slot);
    // Load in the background as the screen unfolds. Hold the first frame
    // until the aperture is open, including when decoding finishes early.
    let media_time = event.map_or(now, |at| {
        (at.elapsed().as_secs_f64() - f64::from(SCREEN_OPEN)).max(0.)
    });
    let movie = playback::poll(ui.ctx(), media_time, event, file);
    let (kind,at)=notice?;
    let elapsed=at.elapsed().as_secs_f32();
    Some(Cue {kind,elapsed,movie})
}

pub(super) fn cue_acting(cue: &Cue) -> Option<Acting> { acting(cue.kind,cue.elapsed) }

pub(super) fn paint(ui: &Ui, r: Rect, body: Silhouette, p: &Pal, cue: &Cue) {
    // Stay on the mascot's own layer, below modal windows.
    let painter = ui.painter().with_clip_rect(r.expand(r.width() * 0.62).intersect(ui.ctx().content_rect()));
    draw_scene(&painter,r,body,p,cue.kind,cue.movie.as_ref(),cue.elapsed);
        request_motion_frame(ui, 1. / 30.);
}

mod art;
use art::draw_scene;

#[test]
fn no_private_media_when_hidden_disabled_or_calm() {
    use crate::store::ScenePrefs as P;
    let fan=P::default();
    assert_eq!(permissions(fan,true,true),0);
    assert_eq!(permissions(fan,false,false),0);
    assert_eq!(permissions(P{helper:false,..fan},true,false),0);
    assert_eq!(permissions(P{screening:false,..P::default()},true,false),SHIELD_READY);
    assert_eq!(permissions(fan,true,false),SHIELD_READY|SHOW_READY);
}

#[test]
fn each_job_scene_paints_at_header_size() {
    let ctx=egui::Context::default();
    let p=crate::w::palette("OLED");
    let r=Rect::from_min_size(pos2(20.,20.),Vec2::splat(32.));
    for scene in TOGETHER {
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui| {
            draw_scene(ui.painter(),r,(r,9),&p,scene,None,0.3);
        });
        out.textures_delta.clear();
        assert!(out.shapes.len()>=2,"{scene:?} has no art");
    }
}
