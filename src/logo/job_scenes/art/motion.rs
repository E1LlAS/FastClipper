use super::*;

/// Ладонь Shield тянется от края Фастика чуть вверх, к глазам малыша.
pub(super) fn palm(painter: &Painter, body: Silhouette, p: &Pal, wrist: Pos2, tip: Pos2, size: f32) {
    let radius = size * 0.073;
    let reach = tip - wrist;
    if reach.length() + 2. * radius < 1. {
        return;
    }
    if p.glass {
        // Стеклянный проход принимает осевой прямоугольник. Сохраняем
        // привязку к запястью и фактическую длину жеста при выглядывании.
        let rect = Rect::from_center_size(
            wrist.lerp(tip, 0.5),
            vec2(reach.x.abs() + 2. * radius, 2. * radius),
        );
        hand_fill(
            painter,
            p,
            rect,
            radius.round().max(1.) as u8,
            p.logo,
            Some(body),
            size,
        );
        return;
    }
    let along = reach.normalized();
    let down = vec2(-along.y, along.x);
    let contour = |r: f32| {
        let mut points = Vec::with_capacity(22);
        for (center, side) in [(wrist, -1.), (tip, 1.)] {
            for step in 0..=10 {
                let (s, c) = (std::f32::consts::PI * step as f32 / 10.).sin_cos();
                points.push(center + (along * s - down * c) * (r * side));
            }
        }
        points
    };
    // Как в hand_fill, тёмный кант виден только поверх маленького напарника.
    let clip = body.0.intersect(painter.clip_rect());
    if clip.is_positive() {
        painter.with_clip_rect(clip).add(Shape::convex_polygon(
            contour(radius + (size * 0.013).clamp(0.55, 1.15)),
            mix(p.logo, Color32::BLACK, 0.42),
            Stroke::NONE,
        ));
    }
    painter.add(Shape::convex_polygon(
        contour(radius),
        mix(p.logo, Color32::WHITE, 0.18),
        Stroke::NONE,
    ));
}

pub(super) fn grip(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, size: f32, visibility: f32) {
    let dim = vec2(0.145, 0.177) * size * visibility;
    let radius = (size * visibility * 0.051).round().max(1.) as u8;
    if dim.x < 1. {
        return;
    }
    // Ладони вырастают из нижнего края экрана. Заливка остаётся
    // непрерывной и там, где рука находится перед корпусом.
    let rect = Rect::from_center_size(c, dim);
    hand_fill(painter, p, rect, radius, p.logo, Some(body), size * visibility);
}

/// Лицо, помощник и руки используют одни часы. Вход и выход занимают
/// одинаковое место и на рисунке в настройках, и при просмотре ролика.
#[derive(Default)]
pub(super) struct Stage {
    pub face: Acting,
    pub entry: f32,
    pub friend: Vec2,
    pub look: Vec2,
    pub blink: f32,
    pub grip: f32,
    pub cover: f32,
    pub peek: f32,
    pub screen: f32,
}

pub(super) fn stage(scene: Scene, t: f32) -> Stage {
    let g = |a, b, c, d| gesture(t, a, b, c, d);
    let mut scene_pose = Stage {
        entry: g(0.05, 0.45, 3.44, 3.94),
        ..Default::default()
    };
    let face = &mut scene_pose.face;
    match scene {
        Scene::Shield => {
            // Сначала заметил малыша. Прикрывает глаза и удерживает ладонь
            // в контакте, когда малыш один раз пробует выглянуть.
            let guard = g(0.42, 0.68, 2.67, 3.04);
            let peek = g(1.39, 1.62, 1.97, 2.18);
            let check = g(1.51, 1.73, 2.01, 2.27);
            let relief = g(2.84, 3.07, 3.33, 3.64);
            let together = g(0.14, 0.44, 3.42, 3.84);
            face.gaze = vec2(0.94 * together, 0.61 * together - 0.63 * check);
            face.lean = vec2(-0.049 * together + 0.037 * check, 0.024 * guard - 0.041 * check);
            face.brow = -0.44 * guard;
            face.squint = 0.28 * check;
            face.shut = g(0.32, 0.38, 0.392, 0.50);
            face.smile = 0.96 * relief;
            face.squash = 0.38 * g(0.56, 0.69, 0.72, 0.95) - 0.46 * relief;
            scene_pose.friend = vec2(0.663 + 0.097 * peek, 0.157 - 0.083 * peek - 0.044 * relief);
            scene_pose.look = vec2(-0.81 * together + 1.12 * peek, 0.);
            // Малыш выскальзывает из-под ладони. Фастик реагирует с задержкой,
            // а ладонь догоняет взгляд и снова прикрывает оба глаза.
            scene_pose.peek = g(1.39, 1.60, 1.95, 2.13);
            scene_pose.blink = g(0.51, 0.64, 2.77, 3.01) * (1. - scene_pose.peek) + g(3.21, 3.28, 3.30, 3.42);
            scene_pose.grip = g(0.23, 0.47, 3.03, 3.36);
            scene_pose.cover = guard;
        }
        Scene::Screening => {
            // Смотрят вниз, малыш догоняет взгляд. После показа они
            // переглядываются и по очереди кивают.
            let together = g(0.08, 0.39, 3.46, 3.86);
            let watch = g(0.31, 0.62, 2.61, 2.91);
            let glance = g(2.62, 2.89, 3.16, 3.57);
            let nod = g(2.96, 3.11, 3.13, 3.34);
            let expect = g(0.64, 1.02, 1.18, 1.65);
            let answer = g(2.77, 2.92, 2.96, 3.17);
            let scan = g(1.04, 1.31, 1.53, 1.93);
            face.gaze = vec2(
                0.79 * together * (1. - watch) + (0.32 - 0.58 * scan) * watch,
                0.79 * watch + 0.18 * glance,
            );
            face.lean = vec2(-0.054 * together + 0.02 * glance, -0.032 * watch + 0.034 * nod);
            face.shut = g(1.78, 1.85, 1.86, 1.95);
            face.smile = g(2.96, 3.12, 3.35, 3.63);
            face.squash = 0.39 * nod;
            // Малыш видит экран чуть позже Фастика, затем подаётся ближе
            // и первым переводит взгляд обратно на Фастика.
            let look_down = g(0.42, 0.73, 2.52, 2.80);
            let closer = g(1.93, 2.20, 2.29, 2.61);
            scene_pose.friend = vec2(
                0.688 - 0.035 * watch - 0.032 * expect - 0.011 * closer,
                0.034 + 0.104 * expect + 0.023 * watch + 0.11 * answer - 0.039 * scan + 0.042 * closer,
            );
            scene_pose.look = vec2(
                -0.72 * together - 0.21 * look_down - 0.24 * glance + 0.12 * scan,
                1.04 * look_down - 0.21 * glance,
            );
            scene_pose.blink = g(1.19, 1.25, 1.27, 1.34) + g(2.78, 2.91, 2.98, 3.11);
            // The hands reach under the body first and let go last.
            scene_pose.grip = g(0.09, 0.29, 3.71, 3.93);
            scene_pose.screen = g(0.22, SCREEN_OPEN, 3.20, 3.79);
            // Фастик чуть приподнимается, освобождая место под корпусом.
            let transfer = 4. * scene_pose.screen * (1. - scene_pose.screen);
            face.lean.y -= 0.065 * transfer;
        }
    }
    scene_pose
}

/// Both hands attach to one rigid phone. The entire screen clears the lower
/// edge before it comes forward, so the change in depth is invisible.
pub(super) struct Phone {
    pub rect: Rect,
    pub behind: bool,
}
impl Phone {
    pub fn from_pose(r: Rect, body: Rect, progress: f32) -> Self {
        let size = r.width();
        let lower = smooth(progress / 0.5);
        let lift = smooth((progress - 0.5) * 2.);
        let scale = 0.81 + 0.19 * lift;
        let dim = vec2(0.724, 0.45) * size * scale;
        let arc = 4. * lift * (1. - lift);
        let x = r.center().x + size * (-0.069 * (1. - lower) + 0.035 * lift + 0.04 * arc);
        let below = body.bottom() + size * 0.011 + dim.y * 0.5;
        let tucked = body.bottom() - dim.y * 0.5 - size * 0.025;
        let y = lerp(lerp(tucked, below, lower), r.center().y + size * 0.472, lift);
        Self {
            rect: Rect::from_center_size(pos2(x, y), dim),
            behind: progress < 0.5,
        }
    }

    pub fn hand(&self, body: Rect, side: f32, reach: f32) -> Pos2 {
        let wrist = body.center() + vec2(side * 0.415, 0.255) * body.width();
        let hold = self.rect.center() + self.rect.size() * vec2(side * 0.49, 0.21);
        wrist.lerp(hold, reach)
    }
}

pub(super) fn acting(scene: Scene, t: f32) -> Option<Acting> {
    (0.0..SCENE_SECONDS as f32)
        .contains(&t)
        .then(|| stage(scene, t).face)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partners_share_contact_and_leave_the_header_cleanly() {
        // The helper briefly peeks while both hands stay in contact.
        let before = stage(Scene::Shield, 1.20);
        let peek = stage(Scene::Shield, 1.72);
        let after = stage(Scene::Shield, 2.30);
        for pose in [&before, &peek, &after] {
            assert_eq!((pose.cover, pose.grip), (1., 1.));
            assert!(pose.face.gaze.x > 0.8);
        }
        for closed in [&before, &after] {
            assert_eq!((closed.blink, closed.peek), (1., 0.));
            assert!(peek.friend.y < closed.friend.y && peek.friend.x > closed.friend.x);
        }
        assert_eq!((peek.blink, peek.peek), (0., 1.));
        assert!(peek.friend.y < 0.12 && peek.face.gaze.y < before.face.gaze.y);
        let first = stage(Scene::Screening, 2.93);
        assert!(first.blink > 0.9 && first.face.smile == 0.);
        assert!(stage(Scene::Screening, 3.15).face.smile > 0.95);
        let display = stage(Scene::Screening, SCREEN_OPEN);
        assert_eq!((display.screen, display.grip), (1., 1.));
        assert!(display.face.gaze.y > 0.7 && display.look.x < -0.5 && display.look.y > 0.9);
        let lean_in = stage(Scene::Screening, 2.21);
        assert!(lean_in.friend.y > stage(Scene::Screening, 1.95).friend.y + 0.03);
        assert!(lean_in.look.y > 1. && first.look.y < 0.);
        for scene in TOGETHER {
            for t in [0., SCENE_SECONDS as f32 - 0.01] {
                let a = stage(scene, t);
                assert_eq!((a.grip, a.cover, a.screen, a.entry), (0., 0., 0., 0.));
                assert_eq!((a.face.gaze, a.face.lean), (Vec2::ZERO, Vec2::ZERO));
            }
            assert!(acting(scene, SCENE_SECONDS as f32).is_none());
        }
    }

    #[test]
    fn grip_is_solid_even_when_the_screen_opens_in_front_of_the_body() {
        let ctx = egui::Context::default();
        for theme in ["light", "dark"] {
            let pal = crate::w::palette(theme);
            let body = Rect::from_center_size(pos2(32., 27.), Vec2::splat(32.));
            for scale in [0.33, 0.65, 1.] {
                let pos = pos2(43., 36.);
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    grip(ui.painter(), (body, 9), &pal, pos, 32., scale);
                });
                out.textures_delta.clear();
                assert!(out.shapes.iter().any(|a| matches!(&a.shape, Shape::Rect(r)
                    if r.rect.contains(pos) && r.fill.a() > 235)));
            }
        }
    }
}

#[cfg(test)]
mod phone_tests {
    use super::*;
    #[test]
    fn phone_keeps_its_aspect_and_palm_contacts_while_changing_depth() {
        for size in [24., 32., 40., 96.] {
            let r = Rect::from_center_size(pos2(50., 50.), Vec2::splat(size));
            let mut last = Phone::from_pose(r, r, 0.);
            let mut transfers = 0;
            for frame in 1..480 {
                let pose = stage(Scene::Screening, frame as f32 / 120.);
                let body = r.translate(pose.face.lean * size);
                let phone = Phone::from_pose(r, body, pose.screen);
                if phone.behind != last.behind {
                    assert!(phone.rect.top() >= body.bottom() && last.rect.top() >= body.bottom());
                    transfers += 1;
                }
                assert!(phone.rect.center().distance(last.rect.center()) < size * 0.06);
                if size == 32. {
                    // The icon's centre sits 27 points below the top of a 54pt toolbar.
                    assert!(phone.rect.bottom() <= r.center().y + 27.);
                }
                assert!((phone.rect.aspect_ratio() - 0.724 / 0.45).abs() < 0.0001);
                if pose.grip == 1. {
                    for side in [-1., 1.] {
                        assert!(phone.rect.contains(phone.hand(body, side, pose.grip)));
                    }
                }
                last = phone;
            }
            assert_eq!(transfers, 2);
        }
    }
}
