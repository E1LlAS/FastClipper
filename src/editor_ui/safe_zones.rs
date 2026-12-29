//! Preview decoration. The editor window owns the selection, never the project.
use super::*;

mod platform;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Platform {
    #[default]
    Off,
    TikTok,
    Shorts,
    Reels,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Guides {
    platform: Platform,
    frame_only: bool,
}

const HELP: &str = "Держи текст и лица внутри рамки. Кнопки и подписи показаны для примера. Их положение зависит от экрана и длины описания. Рамка и интерфейс видны только в превью. В полноэкранном просмотре открой это меню правой кнопкой мыши.";

impl Platform {
    // Conservative insets (left, top, actions, caption) relative to the
    // actual video, excluding bars. UI mockups are approximate.
    fn profile(self) -> (&'static str, [f32; 4]) {
        match self {
            Self::Off => (crate::t("Выкл."), [0.; 4]),
            Self::TikTok => ("TikTok", [0.06, 0.10, 0.18, 0.25]),
            Self::Shorts => ("Shorts", [0.06, 0.08, 0.16, 0.21]),
            Self::Reels => ("Reels", [0.06, 0.14, 0.15, 0.35]),
        }
    }

    fn regions(self, frame: Rect) -> Option<(Rect, [Rect; 4])> {
        if self == Self::Off || !frame.is_positive() || !frame.is_finite() {
            return None;
        }
        let [l, t, r, b] = self.profile().1;
        let inner = Rect::from_min_max(frame.min + frame.size() * vec2(l, t), frame.max - frame.size() * vec2(r, b));
        // Each pixel outside the guide is shaded just once, including corners.
        let bands = [
            Rect::from_min_max(frame.min, pos2(frame.right(), inner.top())),
            Rect::from_min_max(pos2(frame.left(), inner.top()), inner.left_bottom()),
            Rect::from_min_max(inner.right_top(), pos2(frame.right(), inner.bottom())),
            Rect::from_min_max(pos2(frame.left(), inner.bottom()), frame.max),
        ];
        Some((inner, bands))
    }
}

impl Guides {
    pub(super) fn menu(&mut self, ui: &mut Ui, p: &Pal) {
        use Platform::*;
        let options = [Off, TikTok, Shorts, Reels];
        let labels = options.map(|choice| choice.profile().0);
        ui.set_min_width(w::seg_width(ui, &labels));
        ui.horizontal(|ui| {
            w::label(ui, p, crate::t("Безопасные зоны"), w::T_HINT, true).on_hover_text(HELP);
            w::help(ui, p, HELP);
        });
        let mut selected = self.platform as usize;
        if w::seg_fit(ui, p, "output_safe_zones", &labels, &mut selected) {
            self.platform = options[selected];
            ui.ctx().request_repaint();
        }
        if self.platform != Off {
            let mut show = !self.frame_only;
            if w::check(ui, p, &mut show, "Интерфейс площадки")
                .on_hover_text(crate::t("Сними галочку, чтобы оставить только рамку. На маленьком превью часть деталей скрыта."))
                .changed()
            {
                self.frame_only = !show;
                ui.ctx().request_repaint();
            }
        }
    }

    pub(super) fn paint(self, painter: &egui::Painter, p: &Pal, frame: Rect) {
        let Some((inner, bands)) = self.platform.regions(frame) else { return };
        let pen = painter.with_clip_rect(frame);
        if !pen.clip_rect().is_positive() {
            return;
        }
        let show = !self.frame_only && frame.width() >= 120. && frame.height() >= 180.;
        if show {
            platform::scrim(&pen, frame, inner);
        } else {
            let tint = w::lerp(Color32::BLACK, p.accent, 0.24);
            for (area, a) in bands.into_iter().zip([46, 46, 76, 76]) {
                pen.rect_filled(area, 0, Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), a));
            }
        }

        // A two-tone contour stays legible on both bright and dark footage.
        let k = (frame.width().min(frame.height()) / 110.).clamp(0.65, 1.);
        let ink = w::lerp(p.accent, Color32::WHITE, 0.74);
        pen.rect_stroke(inner, 0, Stroke::new(2.8 * k, Color32::from_black_alpha(170)), StrokeKind::Outside);
        pen.rect_stroke(inner.expand(0.8 * k), 0, Stroke::new(1.2 * k, ink), StrokeKind::Outside);
        if show {
            platform::paint(&pen, self.platform, frame, inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Key, Modifiers, RawInput, Shape};

    #[test]
    fn masks_follow_the_video_at_each_scale_without_stacked_corners() {
        assert!(Platform::default().regions(Rect::EVERYTHING).is_none());
        assert!(Platform::Reels.regions(Rect::NOTHING).is_none());
        for size in [vec2(48., 85.), vec2(1080., 1920.), vec2(960., 540.)] {
            let rect = Rect::from_min_size(pos2(327., 65.), size);
            assert!(Platform::default().regions(rect).is_none());
            for guide in [Platform::TikTok, Platform::Shorts, Platform::Reels] {
                let (safe, bands) = guide.regions(rect).unwrap();
                let mut area = safe.area();
                for (i, band) in bands.iter().enumerate() {
                    assert!(rect.contains_rect(*band) && band.is_positive());
                    assert!(!band.intersect(safe).is_positive());
                    assert!(bands[..i].iter().all(|other| !other.intersect(*band).is_positive()));
                    area += band.area();
                }
                assert!((area / rect.area() - 1.).abs() < 1e-5);
                assert!(bands[2].width() > bands[1].width());
                assert!(bands[3].height() > bands[0].height());
            }
        }
    }

    fn paint(ctx: &Context, guides: Guides, frame: Rect, clip: Rect) -> Vec<epaint::ClippedShape> {
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(2560., 2160.))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            guides.paint(&ui.painter().with_clip_rect(clip), &w::palette("dark"), frame);
        });
        out.textures_delta.clear();
        out.shapes
    }

    #[test]
    fn off_frame_only_and_thumbnail_previews_have_no_feed_ui() {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let frame = Rect::from_min_size(pos2(101., 43.), vec2(360., 640.));
        assert!(paint(&ctx, Guides::default(), frame, frame).is_empty());
        for platform in [Platform::TikTok, Platform::Shorts, Platform::Reels] {
            let full = Guides { platform, frame_only: false };
            let simple = Guides { frame_only: true, ..full };
            let thumb = Rect::from_min_size(frame.min, vec2(90., 160.));
            for (guide, bounds) in [(simple, frame), (full, thumb)] {
                let shapes = paint(&ctx, guide, bounds, frame);
                assert!(!shapes.is_empty());
                assert!(shapes.iter().all(|s| matches!(s.shape, Shape::Rect(_))));
            }
            assert!(paint(&ctx, full, frame, Rect::NOTHING).is_empty());
            let clip = frame.shrink(36.);
            let cropped = paint(&ctx, full, frame, clip);
            assert!(cropped.iter().filter(|s| s.clip_rect.is_positive()).all(|s| clip.contains_rect(s.clip_rect)));
        }
    }

    #[test]
    fn platform_controls_stay_outside_the_safe_area_at_editor_and_fullscreen_sizes() {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        for size in [vec2(120., 180.), vec2(202., 359.), vec2(360., 640.), vec2(608., 1080.), vec2(960., 540.)] {
            let frame = Rect::from_min_size(pos2(247.5, 65.75), size);
            for (platform, title, action) in [
                (Platform::TikTok, "Для вас", "\u{ed52}"),
                (Platform::Shorts, "Shorts", "\u{e48e}"),
                (Platform::Reels, "Reels", "\u{e398}"),
            ] {
                let (safe, _) = platform.regions(frame).unwrap();
                let shapes = paint(&ctx, Guides { platform, frame_only: false }, frame, frame);
                let mut labels = Vec::new();
                for s in &shapes {
                    assert!(frame.contains_rect(s.clip_rect));
                    match &s.shape {
                        Shape::Mesh(mesh) => {
                            // Shading may neither tint the safe area nor double-coat the corners.
                            let mut area = safe.area();
                            for indices in mesh.indices.chunks_exact(3) {
                                let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[indices[i] as usize].pos);
                                assert!(!Rect::from_points(&[a, b, c]).intersect(safe).is_positive());
                                area += ((b - a).rot90().dot(c - a)).abs() * 0.5;
                            }
                            assert!((area / frame.area() - 1.).abs() < 1e-5);
                        }
                        Shape::Text(t) => {
                            let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                            assert!(
                                s.clip_rect.expand(1.1).contains_rect(ink),
                                "{platform:?} {size:?} {:?}",
                                t.galley.job.text
                            );
                            assert!(!ink.intersect(safe).is_positive());
                            labels.push(t.galley.job.text.as_str());
                        }
                        _ => {}
                    }
                }
                assert!(labels.iter().any(|text| text.starts_with("Описание")), "{platform:?} {size:?}");
                for label in [title, action] {
                    assert!(labels.contains(&label), "{platform:?} {size:?} {label:?}");
                }
            }
        }
    }

    #[test]
    fn platform_checkbox_switches_between_feed_and_frame_without_resetting_selection() {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let mut guides = Guides { platform: Platform::Shorts, frame_only: false };
        let draw = |guides: &mut Guides, events| {
            let input = RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 320.))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| guides.menu(ui, &w::palette("dark")));
            out.textures_delta.clear();
            out.shapes
        };
        let target = draw(&mut guides, vec![])
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == "Интерфейс площадки" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
            .unwrap();
        for expected in [true, false] {
            for pressed in [true, false] {
                draw(
                    &mut guides,
                    vec![
                        Event::PointerMoved(target),
                        Event::PointerButton {
                            pos: target,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(guides.frame_only, expected);
            assert_eq!(guides.platform, Platform::Shorts);
        }
    }

    #[test]
    fn keyboard_choice_reaches_fullscreen_without_changing_the_project() {
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed = EditorUi::new(store.clone(), Engine::new(store, crossbeam_channel::unbounded().0), ctx.clone());
        ed.e.dur = 10.;
        ed.e.b = 10.;
        ed.e.size = (1920, 1080);
        let before = draft_stamp(&ed.e, &ed.desc);
        let palette = w::palette("dark");
        let mut input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 640.))), ..Default::default() };
        ctx.run_ui(input.clone(), |ui| ed.screen.guides.menu(ui, &palette)).textures_delta.clear();
        let id = egui::Id::unique(("seg", "output_safe_zones")).with(2_usize);
        ctx.memory_mut(|m| m.request_focus(id));
        input.events.push(Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        ctx.run_ui(input.clone(), |ui| ed.screen.guides.menu(ui, &palette)).textures_delta.clear();
        assert_eq!(ed.screen.guides.platform, Platform::Shorts);
        input.events.clear();
        ed.test_watch_result();
        let frame = |ed: &mut EditorUi, events| {
            let mut out = ctx.run_ui(RawInput { events, ..input.clone() }, |ui| ed.playback_view(ui, &palette));
            out.textures_delta.clear();
            out
        };
        let out = frame(&mut ed, vec![]);
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "Shorts")));
        let click = |ed: &mut EditorUi, pos, button| {
            for pressed in [true, false] {
                frame(
                    ed,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE },
                    ],
                );
            }
        };
        click(&mut ed, pos2(404., 200.), egui::PointerButton::Secondary);
        frame(&mut ed, vec![]);
        let menu = frame(&mut ed, vec![]);
        let target = menu
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == "Reels" => Some(t.pos + t.galley.rect.center().to_vec2()),
                _ => None,
            })
            .expect("right-click opens the guide selector during full-screen playback");
        click(&mut ed, target, egui::PointerButton::Primary);
        assert_eq!(ed.screen.guides.platform, Platform::Reels);
        assert!(!ed.watching());
        ed.restore_window();
        assert_eq!(before, draft_stamp(&ed.e, &ed.desc));
    }
}
