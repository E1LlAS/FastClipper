use super::*;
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
fn empty_sweep_has_no_mass_and_a_full_ball_leaves_the_rest() {
    let mut b = Bank::seeded(10);
    b.start(0.1, 900.);
    b.roll(0.5, 900.);
    b.release(0.5, 900.);
    assert!(b.balls.is_empty());
    for (from, to, swept, untouched) in [(0.04, 0.96, 0.10, 0.87), (0.96, 0.04, 0.90, 0.13)] {
        let mut b = Bank::seeded(10);
        b.height.fill(MAX_DEPTH);
        b.start(from, 2560.);
        b.roll(to, 2560.);
        b.release(to, 2560.);
        assert!(b.balls[0].r > 95.);
        assert!(b.depth(swept) < 0.01 && b.depth(untouched) > 23.9);
    }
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
fn burst_spans_all_three_tiers_then_returns_powder_to_the_ledge() {
    let mut b = Bank::seeded(31);
    b.balls.push(Snowball::stack(0.5, &[40., 32., 19.]));
    for t in [1., 1.12, 1.24] {
        b.tap(Some(0), t, 950.);
    }
    assert!(b.balls.is_empty() && b.air.is_empty());
    assert!((100..=240).contains(&b.powder.len()));
    assert!(b.powder.iter().any(|f| f.lift < 20.));
    assert!(b.powder.iter().any(|f| f.lift > 135.));
    assert!(b.powder.iter().any(|f| f.velocity.x > 40.));
    assert!(b.powder.iter().any(|f| f.velocity.x < -40.));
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
    for (width, height) in [(128., 59.), (450., 95.), (960., 185.), (1600., 230.)] {
        let rail = Rect::from_min_max(pos2(0., 1.), pos2(width, height + 6.));
        for x in [0., 1.] {
            b.balls = vec![Snowball::stack(x, &radii)];
            b.resize(width);
            let wanted = b.fit(rail, height, None);
            assert!(wanted > 300.);
            let model = b.balls[0];
            assert_eq!(model.parts(), radii);
            let foot = b.foot(rail, height, model);
            for (p, r) in model.shown(b.scale).circles(foot, 0.) {
                assert!(rail.contains(p - vec2(r, r)) && rail.contains(p + vec2(r, r)));
                assert_eq!(b.pick(rail, height, p), Some(0));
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
                let shown = space(ui);
                self.floor = 54. + shown;
                let surface = Rect::from_min_max(pos2(0., self.floor), pos2(958., self.height));
                // Register adjacent buttons after the snow. An event must
                // still belong to exactly one widget at either boundary.
                ledge(ui, surface, now, true);
                for (i, y) in [28., self.floor + 24.].into_iter().enumerate() {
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
        let rail = Rect::from_min_max(pos2(4., 55.), pos2(954., self.floor + 6.));
        b.shown(bank.scale)
            .circles(bank.foot(rail, self.floor, b), 0.)[tier]
            .0
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p), button(p, true)]);
        self.frame(vec![button(p, false)]);
    }
}

#[test]
fn real_egui_clicks_on_any_tiers_break_only_the_same_snowman() {
    let mut app = Ledge::new(vec![
        Snowball::stack(0.25, &[10., 8., 7.]),
        Snowball::stack(0.75, &[9., 7.]),
    ]);
    app.click(app.center(0, 0));
    app.click(app.center(0, 2));
    assert_eq!(app.bank().balls.len(), 2);
    app.click(app.center(1, 0));
    app.click(app.center(1, 1));
    assert_eq!(app.bank().balls.len(), 2);
    app.click(pos2(4. + 950. * 0.75, app.floor - 50.));
    app.click(app.center(1, 0));
    app.click(app.center(1, 0));
    app.time += 0.65;
    app.click(app.center(1, 0));
    assert_eq!(app.bank().balls.len(), 2);
    app.click(app.center(0, 1));
    app.click(app.center(0, 2));
    assert_eq!(app.bank().balls.len(), 2);
    app.click(app.center(0, 0));
    assert_eq!(app.bank().balls.len(), 1);
    assert_eq!(app.bank().balls[0].x, 0.75);
    for _ in 0..3 {
        let p = app.center(0, 0);
        app.frame(vec![
            Event::PointerMoved(p),
            button(p, true),
            button(p, false),
        ]);
    }
    assert!(app.bank().balls.is_empty());
}

#[test]
fn real_egui_drag_after_two_clicks_moves_instead_of_breaking() {
    let radii = [10., 8., 7.];
    let mut app = Ledge::new(vec![Snowball::stack(0.25, &radii)]);
    app.click(app.center(0, 1));
    app.click(app.center(0, 2));
    let p = app.center(0, 0);
    let dest = p + vec2(475., 0.);
    app.frame(vec![Event::PointerMoved(p), button(p, true)]);
    app.frame(vec![Event::PointerMoved(dest)]);
    assert!(app.bank().drag.is_some());
    app.frame(vec![button(dest, false)]);
    let b = app.bank();
    assert!(b.drag.is_none() && b.air.is_empty() && b.taps.is_none());
    assert_eq!(b.balls[0].parts(), radii);
    assert!((b.balls[0].x - 0.75).abs() < 0.001);
    for _ in 0..2 {
        app.click(app.center(0, 2));
    }
    assert_eq!(app.bank().balls.len(), 1);
    app.click(app.center(0, 1));
    assert!(app.bank().balls.is_empty());
}

#[test]
fn giant_egui_snowman_stays_clickable_through_resize_and_collapse() {
    let mut app = Ledge::new(vec![Snowball::stack(0.5, &[64., 51., 36.])]);
    for _ in 0..30 {
        app.frame(vec![]);
    }
    assert!((210.0..=230.).contains(&(app.floor - 54.)));
    app.height = 500.;
    app.frame(vec![]);
    assert!(app.floor - 54. <= 80.);
    for tier in [2, 0, 1] {
        let p = app.center(0, tier);
        assert!(p.y > 55. && p.y < app.floor);
        app.click(p);
    }
    assert!(app.bank().balls.is_empty());
    for _ in 0..100 {
        app.frame(vec![]);
    }
    assert_eq!(app.floor, 54. + SPACE);
}

#[test]
fn egui_long_roll_tracks_the_original_ledge_and_preserves_a_large_ball_on_pickup() {
    let mut app = Ledge::new(vec![]);
    let mut bank = app.bank();
    bank.height.fill(20.);
    app.ctx
        .data_mut(|d| d.insert_temp(Id::unique("fc_snow_ledge"), bank));
    let p = pos2(42., app.floor - 5.);
    app.frame(vec![Event::PointerMoved(p), button(p, true)]);
    for n in 1..=24 {
        app.frame(vec![Event::PointerMoved(p + vec2(n as f32 * 36., 0.))]);
    }
    let size = app.bank().drag.unwrap().ball.r;
    assert!(size > 60.);
    app.frame(vec![button(p + vec2(864., 0.), false)]);
    for _ in 0..28 {
        app.frame(vec![]);
    }
    let (center, count, radius) = test_figure(&app.ctx).unwrap();
    assert_eq!((count, radius), (1, size));
    assert_eq!(app.bank().scale, 1.);
    assert!(center.y - radius > 54. && center.x + radius < 954.);
    app.frame(vec![Event::PointerMoved(center), button(center, true)]);
    for _ in 0..15 {
        app.frame(vec![Event::PointerMoved(pos2(425., -1000.))]);
    }
    let held = app.bank();
    assert!(held.scale > 0.5 && held.drag.unwrap().ball.r == size);
    app.frame(vec![button(pos2(425., -1000.), false)]);
    assert_eq!(app.bank().balls[0].r, size);
}

#[test]
fn egui_batched_three_clicks_count_once_per_release() {
    let mut app = Ledge::new(vec![Snowball::stack(0.5, &[10., 9., 7.])]);
    let p = app.center(0, 0);
    app.frame(vec![
        Event::PointerMoved(p),
        button(p, true),
        button(p, false),
        button(p, true),
        button(p, false),
        button(p, true),
        button(p, false),
    ]);
    assert!(app.bank().balls.is_empty());
}

#[test]
fn egui_header_and_workspace_remain_clickable_around_a_giant_tower() {
    let mut app = Ledge::new(vec![Snowball::stack(0.5, &[82., 71., 68.])]);
    for _ in 0..28 {
        app.frame(vec![]);
    }
    app.click(app.center(0, 0));
    app.click(app.center(0, 0));
    app.click(pos2(479., 28.));
    app.click(app.center(0, 0));
    app.click(pos2(479., app.floor + 24.));
    assert_eq!(app.button_hits, [1, 1]);
    assert_eq!(app.bank().balls.len(), 1);
    assert!(app.bank().taps.is_none());
}
