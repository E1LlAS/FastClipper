//! Opt-in, single-process QA of the production mascot. Run this exact ignored
//! test on its own: job notifications and performance preferences are globals.
//! No window, compositor, store, decoding, OS input or FC_TEST repaint loop.
use crate::{logo, performance, store, w};
use egui::{Color32, Context, Event, RawInput, Rect, Shape, Vec2, pos2, vec2};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Scene {
    Gaze,
    Click,
    Work,
    Export,
    Analysis,
    Highlight,
    Sleep,
    Calm,
    Game,
}

use Scene::*;

#[derive(Clone, Copy)]
struct Frame {
    time: f64,
    draw_ms: f64,
    delay: f64,
    fingerprint: u64,
    vertices: usize,
    evidence: bool,
    eye: Option<egui::Pos2>,
    ink: Option<egui::Pos2>,
    top: f32,
}

struct Stage {
    ctx: Context,
    pal: w::Pal,
    scene: Scene,
    size: f32,
    scale: f32,
    pressed: bool,
    hover: bool,
}

impl Stage {
    fn new(scene: Scene, theme: &str, size: f32, scale: f32) -> Self {
        logo::CALM.store(scene == Calm, Relaxed);
        performance::apply(&if scene == Game {
            serde_json::from_str(r#"{"game":2}"#).unwrap()
        } else {
            Default::default()
        });
        let mut stage = Self {
            ctx: Context::default(),
            pal: w::palette(theme),
            scene,
            size,
            scale,
            pressed: false,
            hover: false,
        };
        // Same state machine and clock as the live header. For Sleep, advance
        // through genuine inactivity without a pointer or a focused background job.
        if scene == Sleep {
            for i in 0..=88 {
                stage.draw(-44. + i as f64 / 2.);
            }
        } else {
            for i in -48..0 {
                stage.draw(i as f64 / 60.);
            }
        }
        match scene {
            Calm | Game | Export => logo::milestones::exports(3, 0),
            Analysis => logo::milestones::analyzed(Duration::from_secs(31)),
            Highlight => logo::milestones::clip(&store::Clip { score: 97, ..Default::default() }),
            _ => {}
        }
        stage
    }

    fn draw(&mut self, time: f64) -> Frame {
        let scene = self.scene;
        let size = self.size;
        let now = time + 45.;
        let area = Rect::from_min_size(pos2(16., 11.), Vec2::splat(size));
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(960., 640.))),
            // Warm up without focus, then measure visible breathing. A hidden
            // or background mascot must not drive the window repaint loop.
            focused: scene != Sleep || time >= 0.,
            time: Some(now),
            ..Default::default()
        };
        raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(self.scale);
        if scene == Gaze {
            // Trace an arc just below the hit box without starting a hover gesture.
            let a = (4.4 * time) as f32;
            raw.events.push(Event::PointerMoved(
                area.center() + vec2(0.9 + 1.55 * a.sin(), 1. + 0.3 * a.cos()) * size,
            ));
        } else if scene == Click {
            if time < 0. {
                raw.events.push(Event::PointerMoved(area.center()));
            }
            let pressed = (0.10..0.25).contains(&time);
            if pressed != self.pressed {
                raw.events.push(Event::PointerButton {
                    pos: area.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
                self.pressed = pressed;
            }
        } else if scene == Work {
            // Passing over a busy mascot must not restart its laptop scene.
            let hover = (0.65..1.55).contains(&time);
            if hover != self.hover {
                raw.events.push(Event::PointerMoved(if hover { area.center() } else { pos2(220., 180.) }));
                self.hover = hover;
            }
        }
        let start = Instant::now();
        let mut out = self.ctx.run_ui(raw, |ui| {
            let mut mascot = ui.new_child(
                egui::UiBuilder::new()
                    .scope_id(egui::Id::unique("main_mascot_fixed"))
                    .max_rect(area)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            mascot.set_clip_rect(ui.ctx().content_rect());
            logo::active_logo(&mut mascot, &self.pal, size, now, matches!(scene, Work | Game | Calm), None);
        });
        let ui_ms = start.elapsed().as_secs_f64() * 1000.;
        // No GPU backend here. Acknowledge the font atlas updates explicitly.
        out.textures_delta.clear();
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay.as_secs_f64();
        let mut eye = None;
        let mut top = None;
        let mut paper = false;
        let mut lens = false;
        let mut sparkle = false;
        let mut laptop = false;
        let mut blanket = false;
        // Observe actual primitives to distinguish a working scene from a
        // moving idle face. Use the same blanket marker as logo's regression.
        let white = Color32::from_rgb(253, 251, 242);
        for s in &out.shapes {
            match &s.shape {
                Shape::Rect(r) => {
                    if r.fill == self.pal.logo && r.rect.width() > size * 0.75 {
                        top = Some(r.rect.top());
                    }
                    if r.fill == self.pal.logo_eyes && r.rect.width() < size * 0.3 && eye.is_none() {
                        eye = Some(r.rect.center());
                    }
                    paper |= r.fill == white;
                }
                Shape::Circle(c) => lens |= c.fill == white,
                Shape::Path(p) => {
                    // The cuff stays rounded even when one corner is lifted.
                    blanket |= p.fill == Color32::from_rgb(118, 190, 255)
                        && p.points.len() == 22
                        && Rect::from_points(&p.points).width() > size * 0.9;
                    laptop |= p.fill == Color32::from_rgb(89, 101, 135);
                    sparkle |= p.fill
                        == if self.pal.dark {
                            Color32::from_rgb(255, 215, 88)
                        } else {
                            Color32::from_rgb(182, 111, 12)
                        };
                }
                _ => {}
            }
        }
        let top = top.expect("mascot body missing");
        let evidence = match scene {
            Gaze => eye.is_some(),
            Click => top < area.top() - size * 0.025,
            Work => laptop,
            Export => paper,
            Analysis => lens,
            Highlight => sparkle,
            Sleep => blanket,
            Calm => !laptop && !paper,
            Game => laptop && !paper,
        };
        let start = Instant::now();
        let meshes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let draw_ms = ui_ms + start.elapsed().as_secs_f64() * 1000.;
        let mut hash = DefaultHasher::new();
        let mut vertices = 0;
        let mut ink = Rect::NOTHING;
        for primitive in meshes {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                vertices += mesh.vertices.len();
                mesh.indices.hash(&mut hash);
                for v in mesh.vertices {
                    assert!(v.pos.is_finite(), "non-finite vertex in {scene:?} at {time:.4}s, {size}pt");
                    // In the gaze scene only the eyes use this ink, so their
                    // combined painted centre can be tracked after tessellation.
                    if scene == Gaze && v.color == self.pal.logo_eyes {
                        ink.extend_with(v.pos);
                    }
                    // Compare the output of pixel snapping, not invisible changes
                    // in the animation clock. Ignore <0.01 physical px differences.
                    for x in [v.pos.x, v.pos.y] {
                        ((x * self.scale * 100.).round() as i32).hash(&mut hash);
                    }
                    v.color.to_array().hash(&mut hash);
                }
            }
        }
        assert!(vertices > 0);
        let ink = ink.is_positive().then(|| ink.center());
        Frame { time, draw_ms, delay, fingerprint: hash.finish(), vertices, evidence, eye, ink, top }
    }
}

fn capture(stage: &mut Stage, wall: bool) -> Vec<Frame> {
    let length = match stage.scene {
        Work | Game => 3.2,
        Gaze | Sleep => 2.6,
        _ => 1.75,
    };
    if !wall {
        return (0..(length * 60.) as usize).map(|i| stage.draw(i as f64 / 60.)).collect();
    }
    let mut frames = Vec::new();
    let clock = Instant::now();
    loop {
        let t = clock.elapsed().as_secs_f64();
        if t >= length {
            break;
        }
        let f = stage.draw(t);
        frames.push(f);
        // Wait on a real monotonic clock. Honor repaint requests with a 60 Hz
        // ceiling. Only an actual input or test end may interrupt a longer wait.
        let input = match stage.scene {
            Gaze => t + 1. / 60.,
            Click if t < 0.10 => 0.10,
            Click if t < 0.25 => 0.25,
            Work if t < 0.65 => 0.65,
            Work if t < 1.55 => 1.55,
            _ => length,
        };
        let due = (t + f.delay.max(1. / 60.)).min(input).min(length);
        std::thread::sleep(Duration::from_secs_f64((due - clock.elapsed().as_secs_f64()).max(0.)));
    }
    frames
}

fn percentile(data: impl Iterator<Item = f64>, percent: usize) -> f64 {
    let mut v: Vec<_> = data.collect();
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return 0.;
    }
    v[(v.len() * percent).div_ceil(100) - 1]
}

#[test]
#[ignore = "requires a fresh FC_TEST directory and isolated FC_PROFILE_DIR, run alone"]
fn fastik_motion() {
    let path = |name| std::path::PathBuf::from(std::env::var_os(name).expect("isolated QA paths required"));
    let dir = path("FC_TEST");
    assert!(dir.is_dir() && dir.is_absolute() && dir.read_dir().unwrap().next().is_none());
    assert_eq!(path("FC_PROFILE_DIR"), dir.join("profile"));
    assert!(std::env::var_os("FC_LOGO_DEMO").is_none());
    let mut trace = String::from(
        "clock,theme,pt,dpi,scene,t_ms,interval_ms,requested_ms,draw_ms,vertices,mesh_changed,scene_marker,eye_x,eye_y,body_top,ink_x,ink_y\n",
    );
    let mut stats = String::from(
        "clock,theme,pt,dpi,scene,frames,markers,changed,hold_max_ms,interval_p50_ms,interval_p95_ms,interval_max_ms,over_50ms,draw_p95_ms,draw_max_ms,request_max_ms,eye_span_pt\n",
    );
    let mut failures = vec![];
    for (wall, theme, size, scale) in [
        (false, "dark", 32., 1.),
        (false, "ny_dark", 32., 1.5),
        (false, "light", 64., 2.),
        (true, "dark", 32., 1.),
    ] {
        let clock = if wall { "wall" } else { "fixed60" };
        for scene in [Gaze, Click, Work, Export, Analysis, Highlight, Sleep, Calm, Game] {
            let key = format!("{clock},{theme},{size},{scale},{scene:?}");
            let frames = capture(&mut Stage::new(scene, theme, size, scale), wall);
            let mut last_change = 0.;
            let mut longest = 0_f64;
            let mut changed = 0;
            let mut intervals = vec![];
            let mut x = egui::Rangef::NOTHING;
            for (i, f) in frames.iter().enumerate() {
                let dt = if i == 0 { 0. } else { (f.time - frames[i - 1].time) * 1000. };
                if i > 0 {
                    intervals.push(dt);
                }
                let diff = i > 0 && f.fingerprint != frames[i - 1].fingerprint;
                longest = longest.max(f.time - last_change);
                if diff {
                    last_change = f.time;
                    changed += 1;
                }
                if let Some(eye) = f.eye {
                    x.min = x.min.min(eye.x);
                    x.max = x.max.max(eye.x);
                }
                let eye = f.eye.map_or(",".to_owned(), |p| format!("{:.5},{:.5}", p.x, p.y));
                let ink = f.ink.map_or(",".to_owned(), |p| format!("{:.5},{:.5}", p.x, p.y));
                writeln!(
                    trace,
                    "{key},{:.4},{dt:.4},{:.4},{:.4},{},{diff},{},{eye},{:.5},{ink}",
                    f.time * 1000.,
                    f.delay * 1000.,
                    f.draw_ms,
                    f.vertices,
                    f.evidence,
                    f.top
                )
                .unwrap();
            }
            let n = frames.len();
            let evidence = frames.iter().filter(|f| f.evidence).count();
            let delay = percentile(frames.iter().map(|f| f.delay * 1000.), 100);
            let span = (x.max - x.min).max(0.);
            let dt = |q| percentile(intervals.iter().copied(), q);
            let draw = |q| percentile(frames.iter().map(|f| f.draw_ms), q);
            let slow = intervals.iter().filter(|&&d| d > 50.).count();
            // A continuously moving target used to leave the tessellated eyes
            // parked for 200–400 ms even though the input pose kept changing.
            let gaze_stalled = scene == Gaze
                && !wall
                && frames.windows(4).any(|group| {
                    let Some(start) = group[0].ink else { return true };
                    group.iter().all(|f| f.ink.is_some_and(|p| p.distance(start) * scale < 0.01))
                });
            writeln!(stats, "{key},{n},{evidence},{changed},{:.3},{:.3},{:.3},{:.3},{slow},{:.4},{:.4},{delay:.3},{span:.4}",
                longest*1000., dt(50), dt(95), dt(100), draw(95), draw(100)).unwrap();
            // The wall clock and OS load are observations, never a hard-coded
            // hardware speed guarantee. Verify content and requested wakeups.
            if evidence == 0
                || (scene != Calm && changed < 3)
                || (matches!(scene, Calm | Work | Game | Sleep) && evidence != n)
                || (scene == Gaze && span < size * 0.05)
                || gaze_stalled
                || (matches!(scene, Sleep | Work | Export | Analysis | Highlight) && delay > 34.)
                || (scene == Game && delay > 42.)
            {
                failures.push(key);
            }
        }
    }
    logo::CALM.store(false, Relaxed);
    performance::apply(&Default::default());
    std::fs::write(dir.join("frames.csv"), trace).unwrap();
    std::fs::write(dir.join("timing.csv"), &stats).unwrap();
    println!("{stats}");
    assert!(failures.is_empty(), "scene, motion or scheduling check failed: {failures:?}");
}
