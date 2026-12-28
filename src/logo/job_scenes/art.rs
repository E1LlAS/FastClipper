use super::*;
mod motion;

pub(super) fn acting(scene: Scene, elapsed: f32) -> Option<Acting> {
    motion::acting(scene, elapsed)
}

pub(super) fn draw_scene(
    painter: &Painter,
    r: Rect,
    body: Silhouette,
    p: &Pal,
    scene: Scene,
    movie: Option<&playback::Frame>,
    elapsed: f32,
) {
    let size = r.width();
    let x = |a: f32, b: f32| r.center() + vec2(a, b) * size;
    let pose = motion::stage(scene, elapsed);
    if pose.entry <= 0. && pose.grip <= 0. {
        return;
    }
    let friend_size = size * 0.394;
    let start = pos2(body.0.right() - friend_size * 0.52, body.0.center().y);
    let friend = start.lerp(r.center() + pose.friend * size, pose.entry);
    // Малыш выглядывает из-за прямой части правого края. Размер и расстояние
    // между глазами остаются теми же на всём пути.
    let mut visible = painter.clip_rect();
    visible.min.x = visible.min.x.max(body.0.right() - 0.35);
    if friend.x + friend_size * 0.5 > visible.left() {
        activities::helper_gaze(
            &painter.with_clip_rect(visible),
            friend,
            friend_size,
            pose.look,
            pose.blink,
            p,
        );
    }
    let ink = Color32::from_rgb(35, 32, 49);
    let accent = Color32::from_rgb(209, 197, 255);
    let outline = if p.dark { accent } else { ink };
    match scene {
        Scene::Shield => {
            if pose.grip < 0.055 {
                return;
            }
            // Запястье остаётся на краю Фастика. Малыш ускользает вверх и вправо
            // из-под кончика лапки, а вторая рука придерживает его за нижний угол.
            let wrist = x(0.36, 0.26).lerp(
                pos2(
                    body.0.right() + size * 0.009,
                    friend.y + size * (0.026 + 0.086 * pose.peek),
                ),
                pose.cover,
            );
            let tip = x(0.428, 0.22).lerp(
                friend + vec2(0.031 - 0.186 * pose.peek, -0.014 + 0.090 * pose.peek) * size,
                pose.cover,
            ) - vec2(0., 0.035) * size * (4. * pose.cover * (1. - pose.cover));
            let support = x(0.40, 0.36).lerp(
                friend + vec2(-0.151 + 0.059 * pose.peek, 0.203 + 0.036 * pose.peek) * size,
                pose.cover,
            );
            motion::grip(painter, body, p, support, size * 0.87, pose.grip * pose.cover);
            let partner = (
                Rect::from_center_size(friend, Vec2::splat(friend_size)),
                (friend_size * 0.28).round() as u8,
            );
            motion::palm(
                painter,
                partner,
                p,
                wrist,
                wrist.lerp(tip, pose.grip),
                size * pose.grip,
            );
        }
        Scene::Screening => {
            let phone = motion::Phone::from_pose(r, body.0, pose.screen);
            let screen = phone.rect;
            let clip = if phone.behind {
                let mut visible = painter.clip_rect();
                visible.min.y = visible.min.y.max(body.0.bottom());
                painter.with_clip_rect(visible)
            } else {
                painter.clone()
            };
            if screen.intersects(clip.clip_rect()) {
                let unit = screen.width() / 0.724;
                // The bezel and content move as one piece. The screen never
                // gets a second, independently cropped outline.
                let radius = (unit * 0.102).round().max(1.) as u8;
                moving_rect(&clip, screen, radius, outline);
                moving_rect(&clip, screen.shrink(unit * 0.029), radius.saturating_sub(1), ink);
                let view = Rect::from_center_size(screen.center(), vec2(0.64, 0.36) * unit);
                let phase = if let Some(frame) = movie {
                    clip.image(frame.texture, view, frame.uv, Color32::WHITE);
                    frame.phase
                } else {
                    // Синтетический рисунок без доступа к файлам.
                    let phase = smooth((elapsed - SCREEN_OPEN) / 2.34);
                    moving_rect(&clip, view, 2, Color32::from_rgb(81, 89, 163));
                    clip.circle_filled(
                        view.left_top()
                            + vec2(
                                view.width() * (0.18 + 0.63 * phase),
                                view.height() * (0.47 - 0.26 * 4. * phase * (1. - phase)),
                            ),
                        unit * 0.056,
                        Color32::from_rgb(255, 209, 94),
                    );
                    clip.add(Shape::convex_polygon(
                        vec![view.left_bottom(), view.center(), view.right_bottom()],
                        Color32::from_rgb(85, 201, 170),
                        Stroke::NONE,
                    ));
                    phase
                };
                let bar = view.left_bottom() - vec2(0., 0.55);
                if phase > 0.01 {
                    clip.line_segment(
                        [bar, bar + vec2(view.width() * phase, 0.)],
                        Stroke::new(1.1, Color32::WHITE),
                    );
                }
            }
            for d in [-1., 1.] {
                let hand = phone.hand(body.0, d, pose.grip);
                motion::grip(painter, body, p, hand, size * 0.98, pose.grip);
            }
        }
    }
}

#[test]
fn both_actors_and_two_hands_use_the_glass_pass() {
    let ctx = egui::Context::default();
    let mut cfg = crate::store::Config::default();
    cfg.glass_wallpaper = "black".into();
    for theme in ["glass_dark", "glass_light"] {
        let p = crate::w::configured(theme, &cfg);
        for size in [32., 40.] {
            let r = Rect::from_center_size(pos2(40., 34.), Vec2::splat(size));
            for scene in TOGETHER {
                for elapsed in [1.01, 1.73, 2.4] {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        let painter = ui.painter();
                        let pose = acting(scene, elapsed);
                        let body = State::default()
                            .paint_acting(painter, r, size, &p, false, pose)
                            .unwrap();
                        draw_scene(painter, r, body, &p, scene, None, elapsed);
                    });
                    out.textures_delta.clear();
                    let passes = out
                        .shapes
                        .iter()
                        .filter(|s| matches!(&s.shape, Shape::Callback(_)))
                        .count();
                    assert_eq!(passes, 4, "{theme}, {scene:?}, {size}px, {elapsed}s");
                }
            }
        }
    }
}
