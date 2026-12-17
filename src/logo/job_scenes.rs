use super::*;
use crate::w::{self, Kind};
use std::sync::{Mutex, atomic::AtomicUsize};
use std::time::Instant;

static SPEECH: AtomicUsize = AtomicUsize::new(0);
static HOT: AtomicUsize = AtomicUsize::new(0);
static NOTICE: Mutex<Option<Notice>> = Mutex::new(None);
static CTX: Mutex<Option<egui::Context>> = Mutex::new(None);
mod playback;

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub(crate) enum Scene { Headphones = 1, Shield = 2, Fan = 3, Screening = 4 }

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

pub(crate) const FASTIK: [Scene; 2] = [Scene::Headphones, Scene::Fan];
pub(crate) const TOGETHER: [Scene; 2] = [Scene::Shield, Scene::Screening];

impl Scene {
    fn pref(self, p: &mut crate::store::ScenePrefs) -> &mut bool {
        match self {
            Self::Headphones => &mut p.headphones, Self::Fan => &mut p.fan,
            Self::Shield => &mut p.shield, Self::Screening => &mut p.screening,
        }
    }
    fn enabled(self, p: crate::store::ScenePrefs) -> bool {
        let mut p=p;
        (!TOGETHER.contains(&self) || p.helper) && *self.pref(&mut p)
    }
    fn title(self) -> &'static str {
        match self {
            Self::Headphones => "Наушники при распознавании",
            Self::Fan => "Вентилятор под нагрузкой",
            Self::Shield => "Закрывать глаза при 18+",
            Self::Screening => "Показывать готовый ролик",
        }
    }
    fn explanation(self) -> &'static str {
        match self {
            Self::Headphones => "Фастик надевает наушники, пока программа распознаёт речь.",
            Self::Fan => "Один короткий порыв, если текущий экспорт сильно загрузил видеокодировщик. Это не температура.",
            Self::Shield => "Сценка после того, как визуальная проверка нашла участок 18+. Не меняет настройки самой проверки.",
            Self::Screening => "После сохранения Фастик показывает до двух секунд ролика без звука. Кнопка «Показать» использует только рисунок.",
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
                    let play=w::button(ui,p,"Показать",Kind::Soft).on_hover_text("Показать сценку без запуска обработки");
                    play.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, play.enabled(),
                        format!("Показать: {}",scene.title())));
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
    if let Some((scene, started)) = demo.filter(|(_, t)| (0.0..4.0).contains(&(now - t)))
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
            let offset=if scene==Scene::Headphones {vec2(-13.,1.)} else {vec2(-13.,-6.)};
            let r=Rect::from_center_size(area.center()+offset,Vec2::splat(40.));
            let painter = ui.painter().with_clip_rect(area);
            painter.rect_filled(area,8,p.field);
            let st=State::default();
            let elapsed = (now-started) as f32;
            if let Some(body) = st.paint_acting(&painter,r,r.width(),p,p.festive,acting(scene,elapsed)) {
                draw_scene(&painter,r,body,p,scene,None,elapsed);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
}

fn wake() {
    if let Some(ctx) = CTX.lock().unwrap().as_ref() { ctx.request_repaint(); }
}

pub(crate) struct Active(&'static AtomicUsize);
impl Active {
    fn new(n: &'static AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::Relaxed);
        wake();
        Self(n)
    }
}
impl Drop for Active {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::Relaxed); wake(); }
}
pub(crate) fn speech() -> Active { Active::new(&SPEECH) }

const SHIELD_READY: usize = 1;
const SHOW_READY: usize = 2;
const FAN_READY: usize = 4;
static READY: AtomicUsize = AtomicUsize::new(0);

struct Notice {
    at: Instant,
    kind: Scene,
    file: Option<std::path::PathBuf>,
}

fn permissions(p: crate::store::ScenePrefs, focused: bool, calm: bool) -> usize {
    if calm { return 0; }
    let mut bits = if p.fan { FAN_READY } else { 0 };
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
#[cfg(any(windows, test))]
fn fan_state(previous_high: &mut bool, spinning: bool, load: u32) -> bool {
    let high = (95..=100).contains(&load);
    let next = (spinning && (90..=100).contains(&load)) || (*previous_high && high);
    *previous_high = high;
    next
}
struct GpuStop(std::sync::Arc<AtomicBool>);
impl Drop for GpuStop {
    fn drop(&mut self) { self.0.store(true, Ordering::Relaxed); }
}
pub(crate) fn watch_gpu(pid: u32) -> impl Drop {
    #[cfg(not(windows))]
    let _ = pid;
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    {
        let stop = stop.clone();
        let _ = std::thread::Builder::new().name("fastik-gpu".into()).spawn(move || {
            let mut previous_high = false;
            let mut hot = None;
            while !stop.load(Ordering::Relaxed) {
                if READY.load(Ordering::Acquire) & FAN_READY == 0 {
                    hot = None;
                    previous_high = false;
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let sample = gpu_load(pid, &stop);
                let Some(load) = sample else { break; };
                if stop.load(Ordering::Relaxed) { break; }
                let next = fan_state(&mut previous_high,hot.is_some(),load);
                if next && hot.is_none() { hot = Some(Active::new(&HOT)); }
                if !next { hot = None; }
                for _ in 0..16 {
                    if stop.load(Ordering::Relaxed) { break; }
                    std::thread::sleep(Duration::from_millis(125));
                }
            }
        });
    }
    GpuStop(stop)
}
#[cfg(windows)]
fn gpu_load(pid: u32, stop: &AtomicBool) -> Option<u32> {
    use std::process::{Command, Stdio};
    // This Windows provider is optional; unsupported or unavailable never means 100%.
    let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    if !exe.is_absolute() || !exe.is_file() { return None; }
    // PID is supplied by the actual FFmpeg child, not from user input or media.
    let script = format!(
        "$ErrorActionPreference='Stop'; Get-CimInstance -OperationTimeoutSec 2 -ClassName Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -Filter \"Name LIKE 'pid_{pid}_%engtype_VideoEncode'\" | Select-Object -First 256 | ForEach-Object {{ if ($null -ne $_.UtilizationPercentage) {{ $_.Name + ',' + $_.UtilizationPercentage }} }}"
    );
    let mut command = Command::new(exe);
    crate::ff::hide(&mut command);
    let mut child = command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let began = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) || began.elapsed() >= Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => { let _ = child.kill(); let _ = child.wait(); return None; }
        }
    }
    let output = child.wait_with_output().ok()?;
    // No matching instance on one sample can occur before hardware encoding starts.
    // Keep monitoring, but a missing instance cannot animate the fan.
    output.status.success().then(|| read_load(pid, &output.stdout).unwrap_or(0))
}
#[cfg(any(windows, test))]
fn read_load(pid: u32, output: &[u8]) -> Option<u32> {
    let owner = format!("pid_{pid}_");
    String::from_utf8_lossy(output).lines().filter_map(|line| {
        let (name, value) = line.trim().rsplit_once(',')?;
        let instance = name.strip_prefix(&owner)?;
        let (_, engine) = instance.rsplit_once("_engtype_")?;
        if !engine.eq_ignore_ascii_case("VideoEncode") { return None; }
        value.trim().parse::<u32>().ok().filter(|&n| n <= 100)
    }).max()
}
const FAN_SECONDS: f32 = 2.45;
const HEADPHONES_MOVE_SECONDS: f32 = 3.0;

#[derive(Clone, Default)]
struct CueClock {
    speech: Option<f64>,
    fan: Option<f64>,
}

impl CueClock {
    fn update(&mut self, now: f64, speech: bool, fan: bool) {
        for (start, active) in [(&mut self.speech, speech), (&mut self.fan, fan)] {
            if !active { *start = None; }
            else if start.is_none_or(|t| now < t) { *start = Some(now); }
        }
    }

    fn choose(&self, now: f64, note: Option<(Scene,Instant)>, prefs: crate::store::ScenePrefs) -> Option<(Scene,f32)> {
        if let Some((kind,at))=note.filter(|(kind,_)|kind.enabled(prefs)) {
            return Some((kind,at.elapsed().as_secs_f32()));
        }
        let elapsed=|start: Option<f64>|start.map(|t|(now-t).max(0.) as f32);
        if prefs.fan && let Some(t)=elapsed(self.fan).filter(|time|*time<FAN_SECONDS) {
            return Some((Scene::Fan,t));
        }
        prefs.headphones.then(||elapsed(self.speech)).flatten()
            .map(|t|(Scene::Headphones,t))
    }
}
pub(super) struct Cue {
    pub kind: Scene,
    elapsed: f32,
    movie: Option<playback::Frame>,
}

/// Called even in calm mode and on hidden frames so an earlier export cannot
/// resurface after re-enabling a setting or switching back to this window.
pub(super) fn prepare(ui: &Ui, p: &Pal, now: f64) -> Option<Cue> {
    *CTX.lock().unwrap() = Some(ui.ctx().clone());
    let focused = ui.input(|i| i.focused && i.viewport().minimized != Some(true)
        && i.viewport().occluded != Some(true));
    let calm = CALM.load(Ordering::Relaxed);
    let allowed = focused && !calm;
    let mut slot = NOTICE.lock().unwrap();
    READY.store(permissions(p.scenes, focused, calm), Ordering::Release);
    if slot.as_ref().is_some_and(|n| !allowed || !n.kind.enabled(p.scenes) || n.at.elapsed() >= Duration::from_secs(5)) {
        *slot = None;
    }
    let notice = slot.as_ref().map(|n| (n.kind,n.at));
    let event = notice.filter(|(kind,_)| *kind == Scene::Screening).map(|(_,at)|at);
    let file = slot.as_mut().and_then(|n|n.file.take());
    drop(slot);
    let movie = playback::poll(ui.ctx(), now, event, file);
    let id = egui::Id::unique("fastik_job_clock");
    let (kind,elapsed)=ui.ctx().data_mut(|d| {
        let clock=d.get_temp_mut_or_insert_with::<CueClock>(id,CueClock::default);
        // Keep separate clocks for current jobs behind higher priority drawings.
        // Focus/occlusion still drops private Notices and their photos above.
        clock.update(now, SPEECH.load(Ordering::Relaxed) > 0, HOT.load(Ordering::Relaxed) > 0);
        allowed.then(||clock.choose(now,notice,p.scenes)).flatten()
    })?;
    Some(Cue {kind,elapsed,movie})
}

pub(super) fn cue_acting(cue: &Cue) -> Option<Acting> { acting(cue.kind,cue.elapsed) }

pub(super) fn paint(ui: &Ui, r: Rect, body: Silhouette, p: &Pal, cue: &Cue) {
    // Stay on the mascot's own layer, below modal windows.
    let painter = ui.painter().with_clip_rect(r.expand(r.width() * 0.62).intersect(ui.ctx().content_rect()));
    draw_scene(&painter,r,body,p,cue.kind,cue.movie.as_ref(),cue.elapsed);
    if cue.kind != Scene::Headphones || cue.elapsed < HEADPHONES_MOVE_SECONDS {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

mod art;
use art::draw_scene;

#[test]
fn no_private_media_when_hidden_disabled_or_calm() {
    use crate::store::ScenePrefs as P;
    let fan=P {fan:true,..P::default()};
    assert_eq!(permissions(fan,true,true),0);
    assert_eq!(permissions(fan,false,false),FAN_READY);
    assert_eq!(permissions(P{helper:false,..fan},true,false),FAN_READY);
    assert_eq!(permissions(P{screening:false,fan:false,..P::default()},true,false),SHIELD_READY);
    assert_eq!(permissions(fan,true,false),SHIELD_READY|SHOW_READY|FAN_READY);
}

#[test]
fn ongoing_jobs_get_one_pose_sequence_even_if_another_cue_temporarily_wins() {
    use crate::store::ScenePrefs as P;
    let prefs=P {fan:true,..P::default()};
    let mut cues=CueClock::default();
    cues.update(1.,true,false);
    assert_eq!(cues.choose(1.25,None,prefs),Some((Scene::Headphones,0.25)));
    cues.update(2.,true,true);
    assert_eq!(cues.choose(2.5,None,prefs),Some((Scene::Fan,0.5)));
    let note=(Scene::Shield,Instant::now());
    assert_eq!(cues.choose(2.75,Some(note),prefs).map(|x|x.0),Some(Scene::Shield));
    assert_eq!(cues.choose(2.75,Some(note),P {helper:false,..prefs}),Some((Scene::Fan,0.75)));
    assert_eq!(cues.choose(5.,None,prefs),Some((Scene::Headphones,4.)));
    cues.update(12.,true,true);
    assert_eq!(cues.choose(12.,None,prefs),Some((Scene::Headphones,11.)));
    cues.update(13.,false,true);
    assert_eq!(cues.choose(13.,None,prefs),None);
    cues.update(14.,true,false);
    assert_eq!(cues.choose(14.,None,prefs),Some((Scene::Headphones,0.)));
    let old: P = serde_json::from_str("{\"phone\":false,\"cable\":true}").unwrap();
    assert!(!old.phone && old.headphones && !old.fan && old.shield && old.screening);
    assert!(!serde_json::to_string(&old).unwrap().contains("cable"));
    assert_eq!(read_load(42, b"pid_421_luid_a_engtype_VideoEncode,99\npid_42_luid_a_engtype_3D,100\npid_42_luid_b_engtype_VideoEncode,83"), Some(83));
    assert_eq!(read_load(42, b"pid_42_luid_a_engtype_VideoDecode,100\npid_42_luid_b_engtype_VideoEncode,101"), None);
}

#[test]
fn each_job_scene_paints_at_header_size() {
    let ctx=egui::Context::default();
    let p=crate::w::palette("OLED");
    let r=Rect::from_min_size(pos2(20.,20.),Vec2::splat(32.));
    for scene in [Scene::Headphones,Scene::Shield,Scene::Fan,Scene::Screening] {
        let mut out=ctx.run_ui(egui::RawInput::default(),|ui| {
            draw_scene(ui.painter(),r,(r,9),&p,scene,None,0.3);
        });
        out.textures_delta.clear();
        assert!(out.shapes.len()>=2,"{scene:?} has no art");
    }
}

#[test]
fn gpu_gust_needs_sustained_encoder_load() {
    let mut previous_high = false;
    let mut spinning = false;
    for (load,expected) in [(95,false),(93,false),(100,false),(96,true),(90,true),(89,false),(99,false),(99,true),(0,false)] {
        spinning = fan_state(&mut previous_high,spinning,load);
        assert_eq!(spinning,expected,"sample {load}");
    }
}
