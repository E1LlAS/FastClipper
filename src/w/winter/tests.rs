use super::*;

#[test]
fn drag_must_start_on_actual_snow_instead_of_an_empty_patch_of_sky() {
    let mut scene = Ledge::new(vec![]);
    let air = pos2(112., 230.);
    scene.frame(vec![Event::PointerMoved(air), button(air, true)]);
    scene.frame(vec![Event::PointerMoved(air + vec2(320., 40.))]);
    let bank = scene.bank();
    assert!(bank.drag.is_none() && bank.balls.is_empty());
}

#[test]
fn card_drifts_are_independent_and_snow_is_only_gathered_while_pressed() {
    let mut scene = Ledge::new(vec![]);
    let top = Id::unique("first_test_card");
    let low = Id::unique("second_test_card");
    let card_frame = |scene: &mut Ledge, events: Vec<Event>, upper: bool| {
        scene.time += 0.02;
        let frame = Rect::from_min_size(Pos2::ZERO, vec2(958., 900.));
        let mut out = scene.ctx.run_ui(egui::RawInput {
            screen_rect: Some(frame), time: Some(scene.time), events, focused: true, ..Default::default()
        }, |ui| {
            page(ui, scene.time, true);
            for (key, y) in [(top, 282.), (low, 560.)] {
                if key == top && !upper { continue; }
                let r = Rect::from_min_size(pos2(80., y), vec2(440., 127.));
                if ui.interact(r, key, egui::Sense::click()).clicked() { scene.button_hits[0] += 1; }
                ledge(ui, key, r, 12., 15.);
            }
        });
        out.textures_delta.clear();
    };
    let p = pos2(122., 279.);
    let q = pos2(360., 279.);
    card_frame(&mut scene, vec![], true);
    card_frame(&mut scene, vec![Event::PointerMoved(p)], true);
    card_frame(&mut scene, vec![Event::PointerMoved(q)], true);
    assert!(scene.bank().balls.is_empty() && scene.bank().drag.is_none());
    let button_pos = pos2(190., 325.);
    card_frame(&mut scene, vec![Event::PointerMoved(button_pos), button(button_pos, true)], true);
    card_frame(&mut scene, vec![button(button_pos, false)], true);
    assert_eq!(scene.button_hits[0], 1);
    let before = scene.bank();
    assert!(before.shelves.depth(Some(top), 220.) > 2.);
    assert!(before.shelves.depth(Some(low), 220.) > 2.);
    card_frame(&mut scene, vec![Event::PointerMoved(p), button(p, true)], true);
    card_frame(&mut scene, vec![Event::PointerMoved(q)], true);
    let lifted = scene.bank();
    assert!(lifted.drag.is_some_and(|d| d.ball.r > 7.));
    assert!(lifted.shelves.depth(Some(top), 220.) < 0.1);
    assert!(lifted.shelves.depth(Some(low), 220.) > 2.);
    card_frame(&mut scene, vec![button(q, false)], true);
    assert_eq!(scene.bank().balls[0].shelf, Some(top));
    card_frame(&mut scene, vec![], false);
    assert!(scene.bank().balls.is_empty());
    for _ in 0..68 { card_frame(&mut scene, vec![], false); }
    let landed = scene.bank();
    assert_eq!(landed.balls.len(), 1);
    assert_eq!(landed.balls[0].shelf, Some(low));
    assert_eq!(scene.button_hits[0], 1);
}

// Draw a thumbnail after page(), just as the real catalogue does. Neither
// the resting ball nor the head of the snowman may end up behind that image.
#[test]
fn weather_in_front_of_late_clip_thumbnail_and_button() {
    let ctx = egui::Context::default();
    let mut snow = Bank::seeded(71);
    snow.balls = vec![Snowball::stack(0.35, &[55.]), Snowball::stack(0.64, &[54., 39.])];
    ctx.data_mut(|d| d.insert_temp(id(), snow));
    for pass in 1..=2 {
        let frame = Rect::from_min_size(Pos2::ZERO, vec2(968., 660.));
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(frame), focused: true, ..Default::default()
        }, |ui| {
            page(ui, pass as f64 * 0.025, true);
            ui.painter().image(egui::TextureId::User(152), frame.shrink(66.),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Color32::WHITE);
            ui.painter().rect_filled(Rect::from_min_size(pos2(200., 177.), vec2(272., 32.)), 8, Color32::GOLD);
        });
        out.textures_delta.clear();
        if pass == 1 { continue; }
        let button = out.shapes.iter().rposition(|e| matches!(&e.shape,
            egui::Shape::Rect(r) if r.fill == Color32::GOLD)).unwrap();
        let front = &out.shapes[button + 1..];
        for x in [0.35, 0.64] {
            assert!(front.iter().any(|e| match &e.shape {
                egui::Shape::Mesh(m) => {
                    let r = m.calc_bounds();
                    r.height() > 84. && r.width() < 260. && r.x_range().contains(x * 968.)
                }
                _ => false,
            }), "a resting figure was hidden behind the library at {x}");
        }
        assert!(front.iter().any(|e| e.shape.visual_bounding_rect().width() > 590.
            && e.shape.visual_bounding_rect().height() > 420.),
            "the falling flakes must also draw after the button");
    }
}
fn filled(seed: u64, secs: u32) -> Bank {
    let mut b = Bank::seeded(seed);
    for i in 1..=secs * 20 {
        b.advance(i as f64 / 20., 950.);
    }
    b
}
#[test]
fn no_snow_before_impacts_and_no_repeating_template() {
    let a = Bank::seeded(10);
    assert!(a.height.iter().all(|h| *h == 0.));
    let b = filled(100, 9);
    let c = filled(101, 9);
    assert!(
        b.height
            .iter()
            .zip(c.height)
            .filter(|(x, y)| (**x - *y).abs() > 1.)
            .count()
            > N / 4
    );
    assert!(b.height.iter().all(|h| (0.0..=MAX_DEPTH).contains(h)));
}
#[test]
fn accumulation_remains_uneven_and_finite_over_time() {
    let b = filled(844, 180);
    let low = b.height.iter().copied().fold(MAX_DEPTH, f32::min);
    let high = b.height.iter().copied().fold(0f32, f32::max);
    assert!(
        high - low > 3. && low > 0. && high <= MAX_DEPTH,
        "{low}..{high}"
    );
    for n in 0..5000 {
        assert!((0.0..=MAX_DEPTH).contains(&b.depth(n as f32 / 4999.)));
    }
}
#[test]
fn drift_builds_smoothly_at_different_panel_widths() {
    for width in [460., 950., 1536., 2560.] {
        let mut b = Bank::seeded(623483);
        let mean = |b: &Bank| b.height.iter().sum::<f32>() / N as f32;
        let mut first = 0.;
        for i in 1..=1200 {
            let old = b.height;
            b.advance(i as f64 / 20., width);
            for (prev, h) in old.iter().zip(b.height) {
                assert!((h - prev).abs() < 0.9, "{width}, {i}: {prev} to {h}");
            }
            if i == 200 {
                first = mean(&b);
            }
        }
        assert!(first > 6.0 && mean(&b) > first + 4.0 && mean(&b) > 13.0);
        b.start(0.13, width);
        b.roll(0.48, width);
        b.release(0.48, width);
        let x = 0.13 + 8. / width;
        assert!(b.depth(x) < 0.3);
        for i in 1..=200 {
            b.advance(60. + i as f64 / 20., width);
        }
        assert!(b.depth(x) > 1.0);
    }
}
#[test]
fn snow_conforms_to_the_window_rounded_corner() {
    let r = Rect::from_min_size(pos2(50., 110.), vec2(1080., 550.));
    assert_eq!(paint::edge(r, 98.), (110., 1.));
    assert!(paint::edge(r, 58.).0 > 110.);
    assert_eq!(paint::edge(r, 54.).1, 0.);
    assert_eq!(paint::edge(r, r.right() - 6.), paint::edge(r, 56.));
}
#[test]
fn roll_stack_move_and_refill() {
    let mut b = filled(156, 15);
    b.start(0.1, 900.);
    b.roll(0.24, 900.);
    let size = b.drag.unwrap().ball.r;
    assert!(size > 4.);
    assert!(b.depth(0.118) < 0.2);
    b.release(0.24, 900.);
    b.start(0.42, 900.);
    b.roll(0.51, 900.);
    b.release(0.24, 900.);
    assert_eq!(b.balls.len(), 1);
    assert!(b.balls[0].head > 0.);
    b.start(0.24, 1300.);
    b.release(0.72, 1300.);
    assert_eq!(b.balls[0].x, 0.72);
    assert!(b.balls[0].head > 0.);
    for i in 1..=400 {
        b.advance(15. + i as f64 / 20., 1300.);
    }
    assert!(b.depth(0.17) > 0.);
}

#[test]
fn stack_two_or_three_and_move_without_losing_grip() {
    let mut b = filled(61, 14);
    for (i, x) in [0.10, 0.42, 0.61].into_iter().enumerate() {
        b.start(x, 925.);
        b.roll(x + 0.07, 925.);
        b.release(0.29, 925.);
        assert_eq!(b.balls.len(), 1);
        let f = b.balls[0];
        assert_eq!(f.head > 0., i >= 1);
        assert_eq!(f.torso > 0., i == 2);
        assert!(f.height() >= f.r * 2.);
    }
    b.start(0.29, 925.);
    b.roll(0.66, 925.);
    b.cancel(925.);
    assert_eq!(b.balls[0].x, 0.29);
    b.start(0.29, 925.);
    b.release(0.72, 925.);
    assert!(b.balls[0].torso > 0.);
    assert_eq!(b.balls[0].x, 0.72);
}
#[test]
fn empty_sweep_adds_no_mass_and_rolling_continues_through_a_deep_bank() {
    let mut b = Bank::seeded(10);
    b.start(0.1, 900.);
    b.roll(0.5, 900.);
    b.release(0.5, 900.);
    assert!(b.balls.is_empty());
    for (from, to) in [(0.04, 0.96), (0.96, 0.04)] {
        let mut b = Bank::seeded(10);
        b.height.fill(MAX_DEPTH);
        b.start(from, 2560.);
        b.roll(from + 0.72 * (to - from), 2560.);
        let interim = b.drag.unwrap();
        assert!(interim.area > 38_000.);
        b.roll(to, 2560.);
        b.release(to, 2560.);
        assert!(b.balls[0].r > interim.ball.r + 10.);
        assert!(b.depth(0.10) < 0.01 && b.depth(0.87) < 0.01);
        let first = b.balls[0];
        b.height.fill(MAX_DEPTH);
        b.start(first.x, 2560.);
        b.roll(from, 2560.);
        assert!(b.drag.unwrap().ball.r > first.r);
        b.cancel(2560.);
        assert_eq!(b.balls[0].r, first.r);
        assert_eq!(b.balls[0].x, first.x);
        assert!(b.height.iter().all(|h| (*h - MAX_DEPTH).abs() < 0.001));
    }
}
#[test]
fn window_limit_preserves_overflow_and_the_collected_snow_when_resizing() {
    let mut b = Bank::seeded(71);
    let width = 2560.;
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, 360.));
    b.height.fill(MAX_DEPTH);
    b.radius_limit = view::ball_limit(screen);
    b.start(0.04, width);
    b.roll(0.95, width);
    let giant = b.drag.unwrap().ball;
    assert!(giant.r > 105. && (giant.r - b.radius_limit).abs() < 0.001);
    assert!(b.depth(0.10) < 0.01 && b.depth(0.88) > 23.9);
    let rest = b.height;
    b.roll(0.99, width);
    assert_eq!(b.height, rest);
    b.release(0.6, width);
    let smaller = Rect::from_min_size(Pos2::ZERO, vec2(720., 280.));
    b.radius_limit = view::ball_limit(smaller);
    assert!(b.visible(b.balls[0], smaller.width()).r * 2. <= 0.62 * smaller.height());
    b.start(0.6, smaller.width());
    b.roll(0.94, smaller.width());
    assert_eq!(b.drag.unwrap().ball.r, giant.r);
    assert_eq!(b.height, rest);
    b.cancel(smaller.width());
    assert_eq!(b.balls[0].r, giant.r);
}

#[test]
fn ordinary_moves_land_and_flicks_collide_even_at_low_frame_rates() {
    let mut b = filled(513, 15);
    b.start(0.1, 950.);
    b.roll(0.21, 950.);
    b.drop_at(0.5, 950., 12., egui::Vec2::ZERO, true);
    assert!(b.balls.is_empty() && !b.air.is_empty());
    b.advance(15.20, 950.);
    assert_eq!(b.balls.len(), 1);
    b.start(0.73, 950.);
    b.roll(0.85, 950.);
    b.drop_at(0.43, 950., 6., vec2(880., -25.), true);
    b.advance(15.40, 950.);
    assert!(
        b.air.is_empty() && b.balls.is_empty() && !b.powder.is_empty(),
        "balls {:?}, remaining flights {}",
        b.balls,
        b.air.len()
    );
    for i in 1..=15 {
        b.advance(15.4 + i as f64 / 20., 950.);
    }
    assert!(b.powder.is_empty());
}

#[test]
fn giant_balls_grow_only_from_collected_snow_and_keep_exact_radii() {
    let mut b = Bank::seeded(71);
    b.height.fill(20.);
    b.start(0., 950.);
    b.roll(0.40, 950.);
    let mid = b.drag.unwrap().ball.r;
    assert!((35.0..55.).contains(&mid));
    b.roll(1., 950.);
    let large = b.drag.unwrap().ball.r;
    assert!(large > 65.);
    b.roll(0., 950.);
    assert_eq!(b.drag.unwrap().ball.r, large, "bare rail must not add mass");
    b.release(0.5, 950.);
    let radii = [large, 44., 29.];
    for &r in &radii[1..] {
        b.balls.push(Snowball::stack(0.8, &[r]));
        b.start(0.8, 950.);
        b.release(0.5, 950.);
    }
    b.rest(950.);
    assert_eq!(b.balls[0].parts(), radii);
    b.start(0.5, 950.);
    b.release(0.25, 950.);
    assert_eq!(b.balls[0].parts(), radii);
    assert_eq!(b.balls[0].x, 0.25);
}

#[test]
fn giant_load_crushes_a_small_base_but_a_larger_one_holds() {
    for base in [32., 52.] {
        let mut b = Bank::seeded(51);
        b.balls.push(Snowball::stack(0.5, &[base, 64.]));
        b.rest(950.);
        assert_eq!(b.balls.len(), 1);
        assert!(b.air.is_empty());
        assert_eq!(
            b.balls[0].parts(),
            if base < 40. {
                [64., 0., 0.]
            } else {
                [base, 64., 0.]
            }
        );
    }
}

#[test]
fn deleting_the_top_ball_returns_only_its_powder_to_the_ledge() {
    let mut b = Bank::seeded(31);
    b.balls.push(Snowball::stack(0.5, &[40., 32., 19.]));
    b.remove_tier(0, 2, 950.);
    assert_eq!(b.balls.len(), 1);
    assert_eq!(b.balls[0].parts(), [40., 32., 0.]);
    assert!(b.air.is_empty());
    assert!(!b.powder.is_empty());
    let mass = b.powder.iter().map(|f| f.returned).sum::<f32>();
    assert!((mass - 0.38 * 19. * 19.).abs() < 0.01);
    for _ in 0..120 {
        b.physics(1. / 60., 950.);
    }
    assert!(b.powder.is_empty());
    assert!(b.fresh.iter().sum::<f32>() > 0.);
}
#[test]
fn giant_towers_and_edge_drops_fit_the_same_circles_used_for_picking() {
    let mut b = Bank::seeded(42);
    b.height.fill(22.);
    let radii = [88., 69., 48.];
    let height = SPACE;
    for width in [128., 450., 960., 1600.] {
        let rail = Rect::from_min_max(pos2(0., 1.), pos2(width, height + 6.));
        for x in [0., 1.] {
            b.balls = vec![Snowball::stack(x, &radii)];
            b.resize(width);
            let model = b.balls[0];
            assert_eq!(model.parts(), radii);
            let foot = b.foot(rail, height, model);
            for (p, r) in b.visible(model, width).circles(foot, 0.) {
                assert!(rail.contains(p - vec2(r, r)) && rail.contains(p + vec2(r, r)));
                assert_eq!(b.pick_tier(rail, height, p).map(|p| p.0), Some(0));
            }
        }
    }
}

use egui::{Context, Event, PointerButton, RawInput};
struct Ledge {
    ctx: Context,
    time: f64,
    floor: f32,
    height: f32,
    button_hits: [usize; 2],
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

impl Ledge {
    fn new(balls: Vec<Snowball>) -> Self {
        let ctx = Context::default();
        let mut bank = Bank::seeded(72);
        bank.balls = balls;
        bank.last = 1.;
        ctx.data_mut(|d| d.insert_temp(Id::unique("fc_snow_ledge"), bank));
        let mut this = Self {
            ctx,
            time: 1.,
            floor: 0.,
            height: 900.,
            button_hits: [0; 2],
        };
        this.frame(vec![]);
        this
    }

    fn bank(&self) -> Bank {
        self.ctx
            .data(|d| d.get_temp(Id::unique("fc_snow_ledge")))
            .unwrap()
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.03;
        let now = self.time;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(958., self.height))),
            time: Some(now),
            events,
            focused: true,
            ..Default::default()
        };
        self.ctx
            .run_ui(raw, |ui| {
                self.floor = self.height;
                page(ui, now, true);
                for (i, y) in [28., self.floor - 118.].into_iter().enumerate() {
                    let rect = Rect::from_center_size(pos2(479., y), vec2(120., 30.));
                    if ui
                        .interact(rect, Id::unique(("test_neighbour", i)), Sense::click())
                        .clicked()
                    {
                        self.button_hits[i] += 1;
                    }
                }
            })
            .textures_delta
            .clear();
    }

    fn center(&self, slot: usize, tier: usize) -> Pos2 {
        let bank = self.bank();
        let b = bank.balls[slot];
        let rail = Rect::from_min_max(pos2(0., 0.), pos2(958., self.floor));
        bank.visible(b, rail.width())
            .circles(bank.foot(rail, self.floor, b), 0.)[tier]
            .0
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p), button(p, true)]);
        self.frame(vec![button(p, false)]);
    }
}

#[test]
fn hovering_across_snow_and_a_simple_press_in_the_air_never_gather() {
    let mut app = Ledge::new(vec![]);
    let mut bank = app.bank();
    bank.height.fill(15.);
    app.ctx.data_mut(|d| d.insert_temp(Id::unique("fc_snow_ledge"), bank));
    let bed = pos2(85., app.floor - 5.);
    for x in [0., 130., 245., 390.] {
        app.frame(vec![Event::PointerMoved(bed + vec2(x, 0.))]);
    }
    let sky = bed - vec2(0., 37.);
    app.frame(vec![Event::PointerMoved(sky), button(sky, true)]);
    app.frame(vec![Event::PointerMoved(sky + vec2(1., 1.))]);
    assert!(app.bank().drag.is_none());
    app.frame(vec![button(sky, false)]);
    let bank = app.bank();
    assert!(bank.balls.is_empty() && bank.gathered.iter().all(|&h| h == 0.));
}

#[test]
fn a_giant_does_not_change_the_size_or_hitbox_of_an_adjacent_snowman() {
    let mut bank = Bank::seeded(10);
    let rail = Rect::from_min_max(pos2(0., 1.), pos2(1000., SPACE + 6.));
    let mut neighbor = Snowball::stack(0.25, &[11., 9., 7.]);
    neighbor.bob = 0.;
    bank.balls.push(neighbor);
    let visible = bank.visible(neighbor, rail.width());
    let foot = bank.foot(rail, SPACE, neighbor);
    let head = visible.circles(foot, 0.)[2].0;
    let giant = Snowball::stack(0.75, &[144.]);
    bank.balls.push(giant);
    assert_eq!(bank.visible(neighbor, rail.width()).parts(), visible.parts());
    assert_eq!(bank.pick_tier(rail, SPACE, head), Some((0,2)));
    assert_eq!(bank.pick_tier(rail, SPACE, pos2(750., 20.)), Some((1,0)));
    assert_eq!(bank.visible(giant, rail.width()).r, giant.r);
}

#[test]
fn real_egui_click_splits_only_the_selected_stack_and_keeps_each_radius() {
    for tier in 0..3 {
        let mut app = Ledge::new(vec![
            Snowball::stack(0.25, &[11., 9., 7.]),
            Snowball::stack(0.75, &[10., 8.]),
        ]);
        app.click(app.center(0, tier));
        let b = app.bank();
        assert_eq!(b.balls.len(), 4);
        let mut radii: Vec<_> = b.balls.iter().filter(|b| b.head == 0.).map(|b| b.r).collect();
        radii.sort_by(f32::total_cmp);
        assert_eq!(radii, [7., 9., 11.]);
        assert!(b.balls.iter().any(|b| b.x == 0.75 && b.count() == 2));
    }
}

#[test]
fn right_click_on_the_middle_ball_only_removes_that_part() {
    let mut app = Ledge::new(vec![Snowball::stack(0.64, &[32., 24., 16.])]);
    let pos = app.center(0, 1);
    for pressed in [true, false] {
        app.frame(vec![Event::PointerMoved(pos), Event::PointerButton {
            pos, button: PointerButton::Secondary, pressed, modifiers: Default::default(),
        }]);
    }
    for _ in 0..40 { app.frame(vec![]); }
    assert_eq!(app.bank().balls.len(), 1);
    assert_eq!(app.bank().balls[0].parts(), [32., 16., 0.]);
}

#[test]
fn real_egui_can_carry_a_whole_stack_across_controls_and_drop_it_from_high_up() {
    let radii = [24., 19., 13.];
    let mut app = Ledge::new(vec![Snowball::stack(0.25, &radii)]);
    let p = app.center(0, 0);
    app.frame(vec![Event::PointerMoved(p), button(p, true)]);
    for point in [pos2(238., 30.), pos2(479., 28.), pos2(718.5, 96.)] {
        app.frame(vec![Event::PointerMoved(point)]);
        let held = app.bank();
        assert!(held.drag.is_some());
        let rail = Rect::from_min_size(Pos2::ZERO, vec2(958., app.floor));
        assert_eq!(held.hint_at(rail, Some(point), false),
            crate::t("Прижми к полу, чтобы разломить  ·  Отпусти, чтобы бросить  ·  Esc — отменить"));
    }
    for _ in 0..10 { app.frame(vec![]); }
    let dest = pos2(718.5, 96.);
    app.frame(vec![button(dest, false)]);
    let b = app.bank();
    assert!(b.drag.is_none() && b.balls.is_empty());
    assert!(b.air[0].lift > 700., "flight begins at the cursor");
    for _ in 0..110 {
        app.frame(vec![]);
        if test_settled(&app.ctx) { break; }
    }
    let b = app.bank();
    assert!(b.air.is_empty());
    // At over 700 pt, impact breaks the base. Both upper layers roll
    // apart from the same landing point and remain usable.
    assert_eq!(b.balls.len(), 2);
    assert!(b.balls.iter().any(|b| b.x < 0.75 && b.r == radii[1]));
    assert!(b.balls.iter().any(|b| b.x > 0.75 && b.r == radii[2]));
    assert_eq!(app.button_hits, [0, 0]);
}

#[test]
fn steady_descent_holds_the_stack_and_real_pressure_breaks_it_before_release() {
    for tier in 0..3 {
        let tower = Snowball::stack(0.23, &[23., 17., 12.]);
        let mut app = Ledge::new(vec![tower]);
        let p = app.center(0, tier);
        app.frame(vec![Event::PointerMoved(p), button(p, true)]);
        for dy in [-20., -46., -18., 0., 5.] {
            app.frame(vec![Event::PointerMoved(p + vec2(0., dy))]);
            assert_eq!(app.bank().drag.unwrap().ball.count(), 3);
        }
        let down = p + vec2(0., 16.);
        app.frame(vec![Event::PointerMoved(down)]);
        let b = app.bank();
        assert!(b.drag.is_none() && b.press.is_none());
        assert_eq!(b.air.len(), 2);
        assert!(b.powder.len() > 20);
        for _ in 0..10 { app.frame(vec![]); }
        app.frame(vec![button(down, false)]);
        for _ in 0..22 { app.frame(vec![]); }
        let b = app.bank();
        assert_eq!(b.balls.len(), 2);
        assert!(b.balls.iter().all(|it| it.count() == 1));
        assert_eq!(app.button_hits, [0, 0]);
    }
}

#[test]
fn pressure_survivors_land_separately_and_can_be_reassembled_by_hand() {
    let rail = Rect::from_min_size(Pos2::ZERO, vec2(1360., 820.));
    let w = rail.width();
    for x in [0., 0.16, 0.5, 0.84, 1.] {
        for depth in [0., 23.] {
            for hz in [0, 24, 60, 144] {
                let mut bank = Bank::seeded(109);
                bank.span = rail.height();
                bank.height.fill(depth);
                let mut tower = Snowball::from_parts(x, &[96., 74., 56.], &[31_938_187, 793_638_105, 315_238]);
                tower.x = tower.within_rail(x, w);
                tower.squeeze = 1.;
                bank.collapse(tower, bank.support(tower), vec2(0., -bank.impact_speed(tower)), w);
                assert_eq!(bank.air.len(), 2);
                assert!(bank.air[0].velocity.x * bank.air[1].velocity.x <= 0.);
                if hz == 0 {
                    bank.rest(w);
                } else {
                    for _ in 0..(2 * hz) {
                        bank.physics(1. / hz as f32, w);
                        assert!(bank.balls.iter().all(|b| b.count() == 1));
                    }
                }
                assert!(bank.air.is_empty());
                assert_eq!(bank.balls.len(), 2, "{x}/{depth}/{hz}");
                assert!((bank.balls[0].x - bank.balls[1].x).abs() * w > 136.);
                for (i, &ball) in bank.balls.iter().enumerate() {
                    let foot = bank.foot(rail, rail.bottom(), ball);
                    let p = foot - vec2(0., ball.r);
                    assert_eq!(bank.pick_tier(rail, rail.bottom(), p), Some((i, 0)));
                }
                let head = bank.balls.iter().position(|b| b.r == 56.).unwrap();
                let base_x = bank.balls[1 - head].x;
                bank.pick_up(bank.balls[head].x, Some(head), w);
                bank.release(base_x, w);
                assert_eq!(bank.balls.len(), 1);
                assert_eq!(bank.balls[0].parts(), [74., 56., 0.]);
                assert_eq!(&bank.balls[0].seeds[..2], &tower.seeds[1..]);
            }
        }
    }
}

#[test]
fn surviving_snowballs_deflect_off_an_unrelated_tower_at_either_wall() {
    let width = 958.;
    for hz in [24, 60, 144] {
        for (x, wall, seed) in [(0.07, 0.17, 11), (0.93, 0.83, 10)] {
            let mut bank = Bank::seeded(10);
            bank.span = 820.;
            let mut tower = Snowball::from_parts(x, &[42., 32., 23.], &[seed, 21, 31]);
            tower.squeeze = 1.;
            let other = Snowball::from_parts(wall, &[38., 30., 22.], &[41, 42, 43]);
            bank.balls.push(other);
            bank.collapse(tower, 0., vec2(0., -bank.impact_speed(tower)), width);
            let parts = other.circles(pos2(wall * width, 0.), 0.);
            let mut closest = f32::INFINITY;
            for _ in 0..3 * hz {
                bank.physics(1. / hz as f32, width);
                for f in &bank.air {
                    let center = pos2(f.ball.x * width, -f.lift - f.ball.r);
                    for (at, r) in parts {
                        closest = closest.min(center.distance(at) - r - f.ball.r);
                    }
                }
                if bank.air.is_empty() { break; }
            }
            assert!((0.0..8.).contains(&closest), "gap {closest}, {hz} Hz, x={x}");
            assert!(bank.air.is_empty());
            assert_eq!(bank.balls.len(), 3);
            assert_eq!(bank.balls[0].seeds, other.seeds);
            assert_eq!(bank.balls[0].x, wall);
            for seed in [21, 31] {
                assert!(bank.balls.iter().any(|b| b.count() == 1 && b.seeds[0] == seed));
            }
        }
    }
}

#[test]
fn reserving_new_ground_mid_arc_never_jumps_at_touchdown() {
    let width = 958.;
    for hz in [24, 60, 144] {
        let mut bank = Bank::seeded(10);
        bank.span = 820.;
        let mut tower = Snowball::from_parts(0.5, &[42., 32., 23.], &[11, 21, 31]);
        tower.squeeze = 1.;
        bank.collapse(tower, 0., vec2(0., -bank.impact_speed(tower)), width);
        let reserved = bank.air[0].landing.unwrap().x;
        for _ in 0..hz / 3 { bank.physics(1. / hz as f32, width); }
        let newcomer = Snowball::from_parts(reserved, &[22.], &[51]);
        bank.balls.push(newcomer);
        let mut previous = bank.air[0].ball.x;
        for _ in 0..2 * hz {
            bank.physics(1. / hz as f32, width);
            let part = bank.air.iter().map(|f| &f.ball).chain(&bank.balls)
                .find(|b| b.seeds[0] == 21).unwrap();
            let shift = (part.x - previous).abs() * width;
            assert!(shift < 500. / hz as f32 + 0.5, "{shift} at {hz} Hz");
            previous = part.x;
            if bank.air.is_empty() { break; }
        }
        assert!(bank.air.is_empty());
        assert_eq!(bank.balls.len(), 3);
        assert!(bank.balls.iter().all(|b| b.count() == 1));
        assert_eq!(bank.balls[0].x, reserved);
        assert!((previous - reserved).abs() * width > 54.);
    }
}

#[test]
fn last_five_pixels_allow_a_hold_but_never_turn_a_sideways_carry_into_pressure() {
    let tower = Snowball::stack(0.24, &[23., 17., 12.]);
    for gap in 1..=5 {
        let mut app = Ledge::new(vec![tower]);
        let origin = pos2(app.center(0, 0).x, app.floor - gap as f32);
        let at = pos2(origin.x, app.floor - 1.);
        app.frame(vec![Event::PointerMoved(origin), button(origin, true)]);
        app.frame(vec![Event::PointerMoved(at)]);
        let edge = app.bank();
        let rail = Rect::from_min_size(Pos2::ZERO, vec2(958., app.floor));
        assert_eq!(edge.hint_at(rail, Some(at), false),
            crate::t("Удерживай у нижнего края, чтобы разломить  ·  Esc — отменить"));
        for _ in 0..3 { app.frame(vec![]); }
        assert!(app.bank().air.is_empty());
        for _ in 0..23 { app.frame(vec![]); }
        let bank = app.bank();
        assert!(bank.drag.is_none() && bank.press.is_none());
        assert!(matches!(bank.last_action, Some((Action::Crumbled, _))), "gap {gap}");
        assert_eq!(bank.air.len() + bank.balls.len(), 2);
        app.frame(vec![button(at, false)]);
    }
    let mut app = Ledge::new(vec![tower]);
    let p = pos2(app.center(0, 0).x, app.floor - 1.);
    app.frame(vec![Event::PointerMoved(p), button(p, true)]);
    app.frame(vec![Event::PointerMoved(p + vec2(60., 0.))]);
    for _ in 0..29 { app.frame(vec![]); }
    assert_eq!(app.bank().drag.unwrap().ball.parts(), tower.parts());
    assert!(app.bank().air.is_empty());
}

#[test]
fn portrait_looks_at_eye_level_and_eases_back_to_rest() {
    let b = Snowball::stack(0.84, &[96., 74., 56.]);
    let foot = pos2(1142., 820.);
    let head = b.circles(foot, 0.)[2].0;
    assert!(head.distance(foot) > 275.);
    for side in [-1., 1.] {
        let (direction, weight) = b.gaze(foot, Some(head + vec2(60. * side, 0.)));
        assert_eq!(direction, vec2(side, 0.));
        assert_eq!(weight, 1.);
    }
    let weight = |gap| b.gaze(foot, Some(head - vec2(0., gap + b.head))).1;
    assert_eq!(weight(0.), 1.);
    assert!(weight(180.) > weight(210.) && weight(210.) > weight(255.));
    assert!(weight(274.) < 0.001);
    assert_eq!(weight(276.), 0.);
}

#[test]
fn broken_base_leaves_chunks_low_grit_and_a_little_dust() {
    let mut bank = Bank::seeded(39);
    bank.shatter(0.84, 96., 96., 0, 1360., 1.);
    let pieces = &bank.powder;
    let dust = pieces.iter().filter(|p| p.shape.is_none()).count();
    assert!((3..=12).contains(&dust));
    assert!(pieces.iter().filter(|p| p.shape.is_none())
        .all(|p| p.lift < 19. && p.velocity.y < 28. && p.life < 0.34));
    assert!(pieces.iter().filter(|p| p.r > 10. && p.shape.is_some()).count() >= 4);
    assert!(pieces.iter().filter(|p| p.lift < 42.).count() > 20);
    assert!(pieces.iter().all(|p| p.lift < 150.));
    for _ in 0..120 { bank.physics(1. / 60., 1360.); }
    assert!(bank.powder.is_empty() && bank.fresh.iter().sum::<f32>() > 0.);
}

#[test]
fn a_full_rail_rejects_new_snow_before_scooping_and_keeps_every_figure() {
    let rail = Rect::from_min_size(Pos2::ZERO, vec2(1800., 820.));
    let width = rail.width();
    let mut bank = Bank::seeded(109);
    bank.span = rail.height();
    bank.height.fill(16.);
    for i in 0..MAX {
        let parts = if i == 0 { &[14., 11., 8.][..] } else { &[8.][..] };
        bank.balls.push(Snowball::stack((i + 1) as f32 * 0.03, parts));
    }
    let before = bank.balls.clone();
    let next = bank.next_shape;
    bank.press = Some(pos2(1692., 816.));
    bank.start(0.94, width);
    bank.roll(0.86, width);
    bank.release(0.86, width);
    assert!(bank.drag.is_none() && bank.press.is_none());
    assert_eq!(bank.balls.len(), MAX);
    assert_eq!(bank.height, [16.; N]);
    assert_eq!(bank.next_shape, next);
    assert_eq!(bank.hint_at(rail, None, false),
        crate::t("Нет места для снежка. Убери шар правой кнопкой мыши"));
    for (old, current) in before.iter().zip(&bank.balls) {
        assert_eq!((old.x, old.parts(), old.seeds), (current.x, current.parts(), current.seeds));
    }

    // An existing ball can still be thrown. Its slot stays reserved even
    // though the ball is no longer in the list of resting figures.
    bank.pick_up(before[1].x, Some(1), width);
    bank.drop_at(0.83, width, 105., Vec2::ZERO, true);
    assert_eq!((bank.balls.len(), bank.air.len()), (MAX - 1, 1));
    bank.pick_up(0.98, None, width);
    assert!(bank.drag.is_none());
    bank.rest(width);
    assert_eq!(bank.balls.len(), MAX);
    assert_eq!(bank.balls[0].seeds, before[0].seeds);
    assert_eq!(bank.balls.last().unwrap().seeds, before[1].seeds);

    // Merging two existing balls frees a slot for a genuinely new scoop.
    let dest = bank.balls[1].x;
    bank.pick_up(bank.balls[2].x, Some(2), width);
    bank.release(dest, width);
    assert_eq!(bank.balls.len(), MAX - 1);
    bank.pick_up(0.92, None, width);
    bank.roll(0.96, width);
    assert!(bank.drag.is_some_and(|d| d.area > 0.));
    bank.release(0.96, width);
    assert_eq!(bank.balls.len(), MAX);
    assert_eq!(bank.balls[0].seeds, before[0].seeds);
    bank.split(0, width);
    assert_eq!(bank.balls.len(), MAX + 2);
    for seed in before[0].seeds {
        assert!(bank.balls.iter().any(|b| b.seeds[0] == seed));
    }
    bank.pick_up(0.89, None, width);
    assert!(bank.drag.is_none());
}

#[test]
fn no_scoop_when_completed_towers_fill_a_narrow_window_below_the_count_limit() {
    let mut bank = Bank::seeded(109);
    bank.span = 820.;
    bank.height.fill(20.);
    for x in [27., 69., 111., 153.] {
        bank.balls.push(Snowball::stack(x / 180., &[18., 13., 8.]));
    }
    bank.pick_up(0.5, None, 180.);
    assert!(bank.drag.is_none());
    assert_eq!(bank.height, [20.; N]);
    assert!(matches!(bank.last_action, Some((Action::Full, _))));
    bank.remove_tier(0, 2, 180.);
    bank.pick_up(0.5, None, 180.);
    assert!(bank.drag.is_some());
}

#[test]
fn landing_on_another_ball_uses_speed_at_contact_even_at_the_break_threshold() {
    let width = 1100.;
    let base = Snowball::from_parts(0.5, &[32.], &[71]);
    let shot = Snowball::from_parts(0.22, &[18.], &[72]);
    let level = base.contact(shot);
    assert!((level - 57.88).abs() < 0.001);
    let threshold = Bank::seeded(109).impact_speed(shot);
    assert!((threshold - 800.4264).abs() < 0.001);
    let critical = level + threshold * threshold / (2. * impact::GRAVITY);
    for hz in [24, 30, 60, 90, 120, 144, 240, 480] {
        for (height, breaks) in [
            (433., false), (critical - 0.001, false), (critical, true), (critical + 0.001, true),
        ] {
            let mut bank = Bank::seeded(109);
            bank.span = 900.;
            bank.balls.extend([base, shot]);
            bank.pick_up(shot.x, Some(1), width);
            bank.drop_at(base.x, width, height, Vec2::ZERO, true);
            assert_eq!(bank.air.len(), 1);
            for _ in 0..2 * hz {
                bank.physics(1. / hz as f32, width);
                if bank.air.is_empty() { break; }
            }
            assert!(bank.air.is_empty());
            assert_eq!(bank.balls.len(), 1);
            let result = bank.balls[0];
            assert_eq!(result.seeds[0], base.seeds[0]);
            assert_eq!(result.head == 0., breaks, "lift {height}, {hz} Hz");
            if !breaks {
                assert_eq!(result.head, shot.r);
                assert_eq!(result.seeds[1], shot.seeds[0]);
            }
        }
    }
}

#[test]
fn a_drop_is_about_speed_not_frame_rate_or_mouse_release_timing() {
    for hz in [24, 30, 60, 120, 144, 240] {
        for r in [&[18., 14.][..], &[18., 14., 10.], &[25.]] {
            let model = Snowball::stack(0.32, r);
            for (height, flick_y, breaks) in [(70., 0., false), (480., 0., true), (99., 1500., true)] {
                let mut b = Bank::seeded(109);
                b.span = 900.;
                b.balls.push(model);
                b.pick_up(0.32, Some(0), 1100.);
                b.drop_at(0.6, 1100., height, vec2(0., flick_y), true);
                for _ in 0..hz * 3 {
                    b.physics(1. / hz as f32, 1100.);
                }
                assert!(b.air.is_empty());
                if breaks {
                    assert_eq!(b.balls.len(), r.len() - 1, "{hz} Hz, {height}, {r:?}");
                    for i in 1..r.len() {
                        assert!(b.balls.iter().any(|ball| ball.r == r[i] && ball.seeds[0] == model.seeds[i]));
                    }
                } else {
                    assert_eq!(b.balls.len(), 1);
                    assert_eq!(b.balls[0].parts(), model.parts());
                    assert_eq!(b.balls[0].seeds, model.seeds);
                }
            }
        }
    }
}

#[test]
fn shape_follows_the_original_layer_when_split_merged_or_removed() {
    let mut b = Bank::seeded(10);
    b.span = 820.;
    let tower = Snowball::stack(0.38, &[33., 26., 20.]);
    b.balls.push(tower);
    b.split(0, 1320.);
    for (i, ball) in b.balls.iter().enumerate() {
        assert_eq!(tower.seeds[i], ball.seeds[0]);
    }
    for _ in 0..2 {
        b.pick_up(0.38, Some(1), 1320.);
        b.release(0.38, 1320.);
    }
    assert_eq!(b.balls[0].seeds, tower.seeds);
    b.remove_tier(0, 1, 1320.);
    b.rest(1320.);
    assert_eq!(&b.balls[0].seeds[..2], &[tower.seeds[0], tower.seeds[2]]);
}

#[test]
fn giant_egui_snowman_stays_clickable_without_moving_the_workspace() {
    let mut app = Ledge::new(vec![Snowball::stack(0.3, &[64., 51., 36.])]);
    for _ in 0..30 { app.frame(vec![]); }
    assert_eq!(app.floor, 900.);
    app.height = 500.;
    app.frame(vec![]);
    for tier in 0..3 {
        let p = app.center(0, tier);
        assert!(p.y > 55. && p.y < app.floor);
    }
    app.click(app.center(0, 2));
    assert_eq!(app.bank().balls.len(), 3);
    assert_eq!(app.floor, 500.);
}

#[test]
fn egui_long_roll_keeps_size_and_an_outside_release_returns_it_to_the_same_place() {
    let mut app = Ledge::new(vec![]);
    let mut bank = app.bank();
    bank.height.fill(20.);
    app.ctx.data_mut(|d| d.insert_temp(id(), bank));
    let p = pos2(42., app.floor - 5.);
    app.frame(vec![Event::PointerMoved(p), button(p, true)]);
    for n in 1..=24 {
        app.frame(vec![Event::PointerMoved(p + vec2(n as f32 * 36., 0.))]);
        assert_eq!(app.floor, 900.);
    }
    let size = app.bank().drag.unwrap().ball.r;
    assert!(size > 60.);
    app.frame(vec![button(p + vec2(864., 0.), false)]);
    for _ in 0..50 { app.frame(vec![]); }
    let (center, count, radius) = test_figure(&app.ctx).unwrap();
    assert_eq!((count, radius), (1, size));
    let b = app.bank();
    assert_eq!(b.visible(b.balls[0], 950.).r, size);
    assert!(center.y > 54. && center.y < app.floor && center.x + radius < 954.);
    app.frame(vec![Event::PointerMoved(center), button(center, true)]);
    app.frame(vec![Event::PointerMoved(pos2(425., -1000.))]);
    assert!(app.bank().drag.is_some());
    app.frame(vec![button(pos2(425., -1000.), false)]);
    assert_eq!(app.bank().balls[0].r, size);
    assert_eq!(app.bank().balls[0].x, b.balls[0].x);
}

#[test]
fn simultaneous_down_and_up_only_split_once() {
    let mut app = Ledge::new(vec![Snowball::stack(0.5, &[10., 9., 7.])]);
    let p = app.center(0, 0);
    app.frame(vec![Event::PointerMoved(p), button(p, true), button(p, false)]);
    assert_eq!(app.bank().balls.len(), 3);
}

#[test]
fn batched_pointer_moves_cannot_retarget_a_press_or_a_click() {
    let tower = Snowball::stack(0.5, &[82., 71., 68.]);
    for start in [pos2(130., 200.), pos2(479., 782.)] {
        // The second press is on an interactive control over the snowman.
        let mut scene = Ledge::new(vec![tower]);
        let base = scene.center(0, 0);
        scene.frame(vec![Event::PointerMoved(start), button(start, true), Event::PointerMoved(base)]);
        scene.frame(vec![Event::PointerMoved(base + vec2(15., 0.))]);
        assert!(scene.bank().drag.is_none());
        assert_eq!(scene.bank().balls.len(), 1);
    }
    let mut scene = Ledge::new(vec![tower, Snowball::stack(0.8, &[19., 13.])]);
    let a = scene.center(0, 0);
    let b = scene.center(1, 0);
    scene.frame(vec![Event::PointerMoved(a), button(a, true), button(a, false), Event::PointerMoved(b)]);
    let bank = scene.bank();
    assert_eq!(bank.balls.len(), 4);
    assert!(bank.balls.iter().any(|b| b.x == 0.8 && b.count() == 2));
}

#[test]
fn escape_belongs_to_the_held_ball_only_during_a_snow_drag() {
    let mut scene = Ledge::new(vec![Snowball::stack(0.25, &[18., 11.])]);
    let start = scene.center(0, 0);
    scene.frame(vec![Event::PointerMoved(start), button(start, true),
        Event::PointerMoved(start + vec2(45., -90.))]);
    assert!(scene.bank().drag.is_some());
    let escape = |pressed| Event::Key {
        key: egui::Key::Escape, physical_key: None, pressed, repeat: false,
        modifiers: Default::default(),
    };
    scene.frame(vec![escape(true)]);
    assert!(!scene.ctx.input(|i| i.key_pressed(egui::Key::Escape)));
    assert_eq!(scene.bank().balls.len(), 1);
    scene.frame(vec![button(start, false), escape(false)]);
    scene.frame(vec![escape(true)]);
    assert!(scene.ctx.input(|i| i.key_pressed(egui::Key::Escape)));
}

#[test]
fn button_hit_slop_does_not_also_split_or_drag_the_snowman() {
    let tower = Snowball::stack(0.5, &[82., 71., 68.]);
    let mut scene = Ledge::new(vec![tower]);
    // The lower button is 30 pt high, centred at floor - 118.
    let edge = pos2(479., scene.floor - 103.);
    let near = edge + vec2(0., 2.);
    let free = edge + vec2(0., 17.);
    scene.click(near);
    assert_eq!(scene.button_hits, [0, 1]);
    assert_eq!(scene.bank().balls.len(), 1);
    scene.frame(vec![Event::PointerMoved(near), button(near, true), Event::PointerMoved(free)]);
    assert!(scene.bank().drag.is_none());
    scene.frame(vec![button(free, false)]);
    scene.frame(vec![Event::PointerMoved(near), button(near, true), button(near, false), Event::PointerMoved(free)]);
    assert_eq!(scene.bank().balls.len(), 1);
    scene.click(free);
    assert_eq!(scene.bank().balls.len(), 3);
}

#[test]
fn egui_header_and_workspace_remain_clickable_around_a_giant_tower() {
    let mut app = Ledge::new(vec![Snowball::stack(0.5, &[82., 71., 68.])]);
    for _ in 0..28 { app.frame(vec![]); }
    let control = pos2(479., app.floor - 118.);
    app.click(pos2(479., 28.));
    app.click(control);
    assert_eq!(app.button_hits, [1, 1]);
    assert_eq!(app.bank().balls.len(), 1);
    app.frame(vec![Event::PointerMoved(control), button(control, true)]);
    app.frame(vec![Event::PointerMoved(pos2(800., 360.))]);
    assert!(app.bank().drag.is_none());
    app.frame(vec![button(pos2(800., 360.), false)]);
    assert_eq!(app.bank().balls[0].parts(), [82., 71., 68.]);
}

#[test]
fn snow_falls_in_every_quarter_and_a_pressed_sweep_collects_only_real_flakes() {
    let mut app = Ledge::new(vec![]);
    let mut bank = app.bank();
    for q in 0..4 {
        assert!(bank.flakes.iter().any(|f| (f.y * 4.) as i32 == q));
    }
    let count = bank.flakes.len();
    // Collect real snow first. Starting a drag on empty air cannot create
    // a ball, even with airborne flakes sweeping through that pixel.
    let p = pos2(44., 342.);
    let dest = pos2(854., 342.);
    for f in &mut bank.flakes {
        f.y = p.y / app.floor;
    }
    app.ctx.data_mut(|d| d.insert_temp(id(), bank));
    let ground = pos2(20., app.floor - 3.);
    app.ctx.data_mut(|d| d.get_temp_mut_or_default::<Bank>(id()).height.fill(12.));
    app.frame(vec![Event::PointerMoved(ground), button(ground, true)]);
    app.frame(vec![Event::PointerMoved(ground + vec2(24., 0.))]);
    app.frame(vec![Event::PointerMoved(p)]);
    app.frame(vec![Event::PointerMoved(dest)]);
    assert_eq!(app.bank().flakes.len(), count);
    assert!(app.bank().drag.unwrap().ball.r > 15.);
    assert!(app.bank().flakes.iter().any(|f| f.y < 0.));
    app.frame(vec![Event::Key {
        key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false,
        modifiers: Default::default(),
    }]);
    app.frame(vec![button(dest, false)]);
    let b = app.bank();
    assert!(b.drag.is_none() && b.balls.is_empty() && b.air.is_empty());
}

#[test]
fn the_hovered_ball_wins_over_the_previous_stack_in_both_directions() {
    let mut scene = Ledge::new(vec![
        Snowball::stack(0.20, &[40., 24., 26.]),
        Snowball::stack(0.80, &[48.]),
    ]);
    let mut b = scene.bank();
    let field = Rect::from_min_max(pos2(0., 0.), pos2(958., scene.floor));
    let stack = b.visible(b.balls[0], field.width());
    assert!(stack.head < stack.torso && stack.torso < stack.r);
    assert_eq!(b.balls[0].parts(), [40., 24., 26.]);
    b.last_action = Some((Action::Stack, b.last));
    let stack_tip = b.hint_at(field, None, false);
    let single_tip = b.hint_at(field, Some(scene.center(1, 0)), true);
    assert_ne!(stack_tip, "");
    assert_ne!(stack_tip, single_tip);
    b.last_action = Some((Action::Single, b.last));
    assert_eq!(b.hint_at(field, Some(scene.center(0, 2)), true), stack_tip);
    assert_eq!(b.hint_at(field, None, false), single_tip);
    b.last += 4.1;
    assert_eq!(b.hint_at(field, None, false), "");
    scene.frame(vec![]);
}

#[test]
fn a_horizontal_roll_absorbs_only_loose_balls_and_escape_returns_them() {
    let mut app = Ledge::new(vec![
        Snowball::stack(0.12, &[22.]),
        Snowball::stack(0.4, &[13.]),
        Snowball::stack(0.6, &[22., 14.]),
    ]);
    let p = app.center(0, 0);
    app.frame(vec![Event::PointerMoved(p), button(p, true)]);
    app.frame(vec![Event::PointerMoved(pos2(820., p.y))]);
    let b = app.bank();
    assert_eq!(b.balls.len(), 1);
    assert_eq!(b.balls[0].count(), 2);
    assert!(b.drag.unwrap().ball.r >= 22f32.hypot(13.));
    app.frame(vec![Event::Key {
        key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false,
        modifiers: Default::default(),
    }]);
    app.frame(vec![button(pos2(820., p.y), false)]);
    let b = app.bank();
    assert_eq!(b.balls.len(), 3);
    assert!(b.balls.iter().any(|b| b.x == 0.12 && b.r == 22.));
    assert!(b.balls.iter().any(|b| b.x == 0.40 && b.r == 13.));
}

#[test]
fn full_window_air_collection_stops_at_45_percent_and_rolling_at_62() {
    let mut b = Bank::seeded(912);
    let width = 1220.;
    let rail = Rect::from_min_size(Pos2::ZERO, vec2(width, 420.));
    b.span = rail.height();
    b.radius_limit = view::ball_limit(rail);
    b.start(0.1, width);
    let at = rail.center();
    for _ in 0..24 {
        b.flakes = vec![fall::Flake { x: 0.5, y: 0.5, depth: 0.8, ..Default::default() }; 300];
        b.gather_air(rail, at, at);
    }
    let air = b.drag.unwrap().ball.r;
    assert!((air - 0.225 * (rail.height() - view::HEADROOM)).abs() < 0.01);
    assert!(b.flakes.iter().all(|f| f.y == 0.5), "no excess consumption");
    for x in [0.99, 0.01, 0.99] { b.height.fill(MAX_DEPTH); b.roll(x, width); }
    assert!(b.drag.unwrap().ball.r > air);
    assert!((b.drag.unwrap().ball.r - b.radius_limit).abs() < 0.01);
    let bed = b.height;
    b.roll(0.04, width);
    assert_eq!(b.height, bed);
}

fn crowded_row(width: f32, centres: [f32; 4]) -> Bank {
    let mut bank = Bank::seeded(109);
    bank.span = 820.;
    bank.balls = centres.map(|x| Snowball::stack(x / width, &[54., 39., 24.])).to_vec();
    bank
}

fn check_row_spacing(bank: &Bank, width: f32) {
    for (i, b) in bank.balls.iter().enumerate() {
        for other in &bank.balls[..i] {
            let distance = (b.x - other.x).abs() * width;
            assert!(distance + 0.002 >= 1.07 * (b.r + other.r), "{distance}, {b:?}, {other:?}");
        }
    }
}

#[test]
fn crowded_split_keeps_all_centres_and_seeds_until_both_parts_fit() {
    let width = 540.;
    let mut bank = crowded_row(width, [81., 207., 333., 459.]);
    let before = bank.balls.clone();
    bank.split(1, width);
    assert_eq!(bank.balls.len(), before.len());
    for (old, now) in before.iter().zip(&bank.balls) {
        assert_eq!((old.x, old.parts(), old.seeds), (now.x, now.parts(), now.seeds));
    }
    assert!(bank.air.is_empty() && bank.powder.is_empty());
    let rail = Rect::from_min_size(Pos2::ZERO, vec2(width, bank.span));
    assert_eq!(bank.hint_at(rail, Some(pos2(207., bank.span - 54.)), true),
        crate::t("Освободи место для разборки"));

    // Both pieces fit at the left wall only after the first tower leaves.
    bank.balls.remove(0);
    bank.split(0, width);
    assert_eq!(bank.balls.len(), 5);
    assert_eq!(bank.balls[0].x, before[1].x);
    for (tier, i) in [0, 3, 4].into_iter().enumerate() {
        assert_eq!(bank.balls[i].count(), 1);
        assert_eq!(bank.balls[i].r, before[1].parts()[tier]);
        assert_eq!(bank.balls[i].seeds[0], before[1].seeds[tier]);
    }
    check_row_spacing(&bank, width);
}

#[test]
fn crowded_pressure_and_impact_reserve_the_gap_and_finish_in_bounded_time() {
    // The first row has only 1.62 pt to spare after allowing for the
    // handmade outlines. In the second row just one piece can survive.
    for (width, centres, keep) in [
        (540., [81., 207., 333., 459.], 2),
        (496., [70., 188., 306., 424.], 1),
    ] {
        for hz in [0, 24, 60, 144] {
            for squeeze in [0., 1.] {
                for parity in [0, 1] {
                    let mut bank = crowded_row(width, centres);
                    let mut tower = bank.balls.remove(1);
                    let neighbours = bank.balls.clone();
                    tower.seeds[0] = (tower.seeds[0] & !1) | parity;
                    tower.squeeze = squeeze;
                    let speed = bank.impact_speed(tower) + 1.;
                    bank.collapse(tower, 0., vec2(0., -speed), width);
                    assert_eq!(bank.air.len(), keep);
                    if hz == 0 {
                        bank.rest(width);
                    } else {
                        for _ in 0..2 * hz {
                            bank.physics(1. / hz as f32, width);
                            if bank.air.is_empty() { break; }
                        }
                    }
                    assert!(bank.air.is_empty(), "width={width}, hz={hz}, parity={parity}");
                    assert_eq!(bank.balls.len(), 3 + keep);
                    for (old, now) in neighbours.iter().zip(&bank.balls) {
                        assert_eq!((old.x, old.parts(), old.seeds), (now.x, now.parts(), now.seeds));
                    }
                    for tier in 1..=keep {
                        assert!(bank.balls[3..].iter().any(|b| b.count() == 1
                            && b.r == tower.parts()[tier] && b.seeds[0] == tower.seeds[tier]));
                    }
                    check_row_spacing(&bank, width);
                }
            }
        }
    }
}

#[test]
fn both_skies_reach_header_sides_and_bottom_over_late_controls() {
    let field = Rect::from_min_size(Pos2::ZERO, vec2(960., 640.));
    let spots = [pos2(480., 2.), pos2(2., 320.), pos2(958., 320.), pos2(480., 638.)];
    for dark in [false, true] {
        let ctx = Context::default();
        ctx.plugin_or_default::<composite::SnowOverlay>();
        let mut bank = Bank::seeded(88);
        bank.last = 1.;
        bank.flakes = spots.map(|p| fall::Flake {
            x: p.x / field.width(), y: p.y / field.height(), depth: 0.94, ..Default::default()
        }).to_vec();
        ctx.data_mut(|d| d.insert_temp(id(), bank));
        let input = RawInput { screen_rect: Some(field), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            page(ui, 1., dark);
            for p in spots {
                ui.painter().rect_filled(Rect::from_center_size(p, vec2(64., 24.)), 3, Color32::GOLD);
            }
        });
        out.textures_delta.clear();
        let last = out.shapes.iter().rposition(|s| matches!(&s.shape,
            egui::Shape::Rect(r) if r.fill == Color32::GOLD)).unwrap();
        for p in spots {
            assert!(out.shapes[last + 1..].iter().any(|s| {
                let egui::Shape::Vec(group) = &s.shape else { return false };
                let [egui::Shape::Mesh(mesh)] = group.as_slice() else { return false };
                s.clip_rect.contains(p) && mesh.vertices.chunks_exact(4).any(|quad| {
                    let center = Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>()).center();
                    center.distance(p) < 0.01 && quad[0].color.a() > 0
                })
            }), "snow cut off at {p:?}, dark={dark}");
        }
    }
}

#[test]
fn snowman_keeps_an_uneven_outline_two_sewn_buttons_and_no_mouth() {
    let foot = pos2(450., 600.);
    for parts in [&[100., 74.][..], &[100., 85., 74.]] {
        let ball = Snowball::stack(0.5, parts);
        let seed = ball.seeds[0];
        let left = figure::edge_radius(ball.r, vec2(-1., 0.), seed);
        let right = figure::edge_radius(ball.r, vec2(1., 0.), seed);
        assert!((left - right).abs() > 1.);
        assert!([left, right].into_iter().all(|r| (93.0..107.0).contains(&r)));
        let circles = ball.circles(foot, 0.);
        let (head, radius) = circles[parts.len() - 1];
        for dark in [false, true] {
            let ctx = Context::default();
            let mut out = ctx.run_ui(RawInput::default(), |ui| {
                figure::carried(ui.painter(), ball, foot, None, dark);
            });
            out.textures_delta.clear();
            let mesh = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if m.calc_bounds().height() > 200. => Some(m),
                _ => None,
            }).unwrap();
            let features = |at: Pos2, ink: Color32| mesh.vertices.iter()
                .any(|v| v.pos.distance(at) < 9. && v.color == ink);
            for side in [-1., 1.] {
                let at = circles[0].0 + vec2(side, 10. + side * 21.);
                assert!(features(at, hex(0x23252e)));
                for sign in [-1., 1.] {
                    assert!(mesh.vertices.iter().any(|v| v.color == hex(0xc3d2db)
                        && v.pos.distance(at) < 6. && (v.pos.x - at.x) * sign > 1.));
                }
                assert!(features(head + vec2(side * 0.28, -0.13) * radius, hex(0x21242f)));
            }
            let chin = Rect::from_center_size(head + vec2(0., 0.46) * radius, vec2(0.78, 0.28) * radius);
            assert!(!mesh.vertices.iter().any(|v| chin.contains(v.pos)
                && v.color.a() > 200 && v.color.r() < 110));
        }
    }
}

#[test]
fn full_screen_sky_stays_above_video_but_never_takes_playback_input() {
    let field=Rect::from_min_size(Pos2::ZERO,vec2(1024.,640.));
    let point=field.center();
    for dark in [true,false] {
        let ctx=egui::Context::default();
        ctx.plugin_or_default::<super::composite::SnowOverlay>();
        let mut clicks=0;
        for (frame,events) in [
            vec![Event::PointerMoved(point)],
            vec![Event::PointerMoved(point),button(point,true)],
            vec![Event::PointerMoved(point),button(point,false)],
        ].into_iter().enumerate() {
            let time=1.+frame as f64/30.;
            let mut out=ctx.run_ui(egui::RawInput{
                screen_rect:Some(field),time:Some(time),events,focused:true,..Default::default()
            },|ui|{
                sky_only(ui,time,dark);
                let video=ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,Id::unique("fullscreen_test")));
                video.rect_filled(field,0,Color32::BLACK);
                if ui.interact(field,Id::unique("toggle_playback"),egui::Sense::click()).clicked(){
                    clicks+=1;
                }
            });
            out.textures_delta.clear();
            let video=out.shapes.iter().rposition(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.rect==field)).unwrap();
            assert!(out.shapes[video+1..].iter().any(|s|matches!(&s.shape,egui::Shape::Vec(v)
                if v.iter().any(|shape| matches!(shape,egui::Shape::Mesh(m) if !m.vertices.is_empty())))));
            assert!(ctx.data(|d|d.get_temp::<Bank>(id())).unwrap().drag.is_none());
        }
        assert_eq!(clicks,1);
    }
}
