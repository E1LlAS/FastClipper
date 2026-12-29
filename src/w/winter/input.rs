//! Snow observes pointer events only on unused space. It registers no widget
//! over the application, so an input, scrubber or modal keeps its own gesture.
use super::*;

fn free_space(ui: &Ui, at: Pos2, latest: Pos2) -> bool {
    let ctx = ui.ctx();
    if ctx.layer_id_at(at).is_some_and(|layer| layer != ui.layer_id()) {
        return false;
    }
    // The interaction snapshot only covers the last position in this pass.
    // Consult the full hit list only for a button event followed by motion.
    if at != latest {
        if ctx.interaction_snapshot(|s| s.clicked.is_some()) { return false; }
        let radius = ctx.global_style().interaction.interact_radius;
        return !ctx.interactive_rects_last_pass().iter()
            .any(|r| r.contains(at) || (r.height() <= 64. && r.distance_sq_to_pos(at) <= radius * radius));
    }
    // egui includes the nearest click/drag target in this set even when
    // the pointer is just outside its painted rectangle.
    let ids = ctx.interaction_snapshot(|s| s.contains_pointer.iter().copied().collect::<Vec<_>>());
    !ids.into_iter().any(|id| ctx.read_response(id).is_some_and(|r| r.enabled() && r.sense.interactive()
        // The narrow bank above a large card remains draggable, while a
        // small button keeps egui's extra hit area all around its label.
        && (r.interact_rect.height() <= 64. || r.interact_rect.contains(at))))
}

fn button_point(ui: &Ui, which: egui::PointerButton, down: bool) -> Option<Pos2> {
    ui.input(|i| i.events.iter().rev().find_map(|event| match event {
        egui::Event::PointerButton { pos, button, pressed, .. }
            if *button == which && *pressed == down => Some(*pos),
        _ => None,
    }))
}

impl Bank {
    pub(super) fn hint_at(&self, field: Rect, at: Option<Pos2>, hover: bool) -> &'static str {
        if self.floor_since.is_some() {
            return crate::t("Удерживай у нижнего края, чтобы разломить  ·  Esc — отменить");
        }
        if self.drag.is_some_and(|d| d.ball.head > 0.) {
            return crate::t("Прижми к полу, чтобы разломить  ·  Отпусти, чтобы бросить  ·  Esc — отменить");
        }
        if self.drag.is_some() {
            return crate::t("Отпусти, чтобы бросить  ·  Esc — отменить");
        }
        let recent = self.last_action.filter(|(_, when)| self.last - when < 4.).map(|(action, _)| action);
        if recent == Some(Action::Full) {
            return crate::t("Нет места для снежка. Убери шар правой кнопкой мыши");
        }
        if recent == Some(Action::SplitBlocked) {
            return crate::t("Освободи место для разборки");
        }
        let target = at.filter(|_| hover)
            .and_then(|p| self.pick_tier(field, field.bottom(), p))
            .map(|(i, _)| if self.balls[i].head > 0. { Action::Stack } else { Action::Single });
        match target.or(recent) {
            Some(Action::Stack) => crate::t("Зажми и потяни к полу — разломить  ·  Клик — разобрать  ·  ПКМ — убрать шар"),
            Some(Action::Single) if self.balls.len() == 1 => crate::t("Скатай второй снежок и положи его на первый"),
            Some(Action::Single) => crate::t("Положи снежки друг на друга  ·  ПКМ — убрать снежок"),
            Some(Action::Crumbled) => crate::t("Снеговик рассыпался. Из оставшегося снега можно слепить нового"),
            Some(Action::Burst) => crate::t("Снежок рассыпался. Скатай ещё один"),
            Some(Action::Split) => crate::t("Теперь шары можно двигать отдельно  ·  ПКМ — убрать шар"),
            None if self.balls.is_empty() && self.air.is_empty() && self.elapsed < 10. =>
                crate::t("Зажми снег и потяни вбок, чтобы скатать снежок"),
            Some(Action::Removed) | None if hover => crate::t("Зажми левую кнопку и веди мышью, чтобы скатать снежок"),
            _ => "",
        }
    }

    /// Rolling all the way through a loose ball absorbs it. Holding above
    /// it, or stopping at its centre, still stacks the two on release.
    fn roll_through(&mut self, from: f32, to: f32, width: f32) {
        let Some(d) = &mut self.drag else {return};
        if d.ball.head > 0. || d.ball.r < 2.8 { return; }
        let start = d.source.map_or(play::SEED_R, |s| s.r);
        let dir = (to - from).signum();
        for i in (0..self.balls.len()).rev() {
            let other = self.balls[i];
            if other.head > 0. || other.shelf != d.ball.shelf { continue; }
            let pass = other.x + dir * (other.r + 4.) / width;
            if (from - pass) * dir > 0. || (to - pass) * dir <= 0. { continue; }
            let r = d.ball.r.hypot(other.r);
            if r > self.radius_limit.min(width * 0.31) { continue; }
            self.absorbed.push(self.balls.remove(i));
            d.area = play::sweep_capacity(start, r);
            d.ball.r = r;
        }
    }

    fn breeze(&mut self, ui: &Ui, field: Rect, at: Pos2) {
        let unit = fall::scale(field.width(), field.height());
        let mut path = [(at, at, 0_f64, 0_f64); 12];
        let mut n = 0;
        // egui provides all positions but one time per frame. Apportion it
        // across the events, coalescing short moves before visiting flakes.
        ui.input(|input| {
            let points = input.events.iter().filter_map(|e| match e {
                egui::Event::PointerMoved(p) => Some(*p),
                _ => None,
            });
            let count = points.clone().count();
            if count == 0 { return; }
            let start = self.wind_point.map_or(input.time, |(_, t)| t.max(input.time - 0.080));
            for (i, p) in points.enumerate() {
                let t = start + (input.time - start) * (i + 1) as f64 / count as f64;
                let Some((a, since)) = self.wind_point.replace((p, t)) else { continue };
                let d = a.distance(p);
                if d <= 0.08 || (t - since >= 0.180 && d >= 80. * unit) { continue; }
                if n > 0 && (n == path.len() || p.distance_sq(path[n - 1].0) < (28. * unit).powi(2)) {
                    path[n - 1].1 = p;
                    path[n - 1].3 = t;
                } else {
                    path[n] = (a, p, since, t);
                    n += 1;
                }
            }
        });
        for &(from, to, start, stop) in &path[..n] {
            self.lift_flakes(field, from, to, (stop - start) as f32);
        }
    }

    /// Sweep the path between input events, not just the current pixel. A
    /// flake contributes once and then re-enters from above the window.
    pub(super) fn gather_air(&mut self, field: Rect, from: Pos2, to: Pos2) {
        let Some(d) = &mut self.drag else { return };
        let limit = self.radius_limit * (0.45 / 0.62);
        if d.ball.head > 0. || d.ball.r >= limit { return; }
        let travel = to - from;
        let length = travel.length_sq().max(0.01);
        let start = d.source.map_or(play::SEED_R, |b| b.r);
        let unit = fall::scale(field.width(), field.height());
        let initial = d.ball.r;
        for f in &mut self.flakes {
            if f.y < 0. { continue; }
            let at = field.left_top() + field.size() * vec2(f.x, f.y);
            let closest = from + travel * ((at - from).dot(travel) / length).clamp(0., 1.);
            let r = f.radius(unit);
            if closest.distance_sq(at) > (d.ball.r + r).powi(2) { continue; }
            let patch = (5. + 16. * (r / unit).powf(1.37)) * unit * unit;
            d.ball.r = (d.ball.r * d.ball.r + 1.05 * patch).sqrt().min(limit);
            f.return_to_sky(field.height(), &mut self.seed);
            if d.ball.r >= limit { break; }
        }
        if d.ball.r > initial {
            // Rolling below uses packed area. Keep the radius continuous
            // when a catch in mid-air is followed by a sweep on the ground.
            d.area = play::sweep_capacity(start, d.ball.r);
        }
    }

    fn grab(&mut self, field: Rect, origin: Pos2) {
        let floor = field.bottom();
        let width = field.width();
        let x = (origin.x - field.left()) / width;
        let slot = self.pick_tier(field, floor, origin).map(|(i, _)| i);
        let shelf = self.shelves.touch(origin.x - field.left(), origin.y - field.top());
        if slot.is_none() && shelf.is_none()
            && (floor - origin.y > self.depth(x) + 2. || self.depth(x) <= 0.42) {
            self.press = None;
            return;
        }
        let offset = slot.map_or(egui::Vec2::ZERO, |i| {
            let model = self.balls[i];
            let base = self.visible(model, width).circles(self.foot(field, floor, model), 0.)[0].0;
            base - origin
        });
        self.pick_up_on(shelf, x, slot, width);
        if let Some(d) = &mut self.drag {
            d.offset = offset;
            d.origin = origin;
            d.previous = origin + offset;
        }
    }

    // At a maximised window's last pixel there may be no downward travel
    // at all. A deliberate hold against that edge substitutes for travel.
    // Leaving the window or sliding sideways immediately releases pressure.
    fn floor_pressure(&mut self, field: Rect, at: Pos2) -> f32 {
        let Some(start) = self.press.filter(|&start| {
            let room = field.bottom() - start.y;
            field.contains(at) && room < 8. && field.bottom() - at.y <= 1.15
                && at.y >= start.y && (at.x - start.x).abs() <= 1.5
                && (at.y - start.y >= 0.4 || room <= 1.15)
                && self.drag.map_or_else(
                    || self.pick_tier(field, field.bottom(), start).is_some_and(|(i, _)| self.balls[i].head > 0.),
                    |d| d.ball.head > 0.,
                )
        }) else {
            self.floor_since = None;
            return 0.;
        };
        let since = *self.floor_since.get_or_insert(self.last);
        let duration = if at.y - start.y >= 0.4 { 0.37 } else { 0.66 };
        ((self.last - since) / duration).clamp(0., 1.) as f32
    }

    fn carry(
        &mut self, field: Rect, mouse: Pos2, down: bool, moving: bool, velocity: egui::Vec2,
        floor_pressure: f32,
    ) -> Option<(Snowball, Pos2)> {
        let drag = self.drag?;
        let floor = field.bottom();
        let width = field.width();
        let raw = mouse + drag.offset;
        let center = field.clamp(raw);
        let x = ((center.x - field.left()) / width).clamp(0., 1.);
        let grab_radius = drag.source.map_or(0., |b| self.visible(b, width).r);
        let at_floor = |pos: Pos2| {
            let u = (pos.x - field.left()) / width;
            pos.y + grab_radius >= floor - self.depth(u).max(5.) - 5.
        };
        // A roll only sweeps the physical surface touched on both ends.
        // A grab in open space can't clear every card in the same column.
        let shelf_at = |p: Pos2| {
            let px = p.x-field.left();
            let y = p.y-field.top();
            self.shelves.under(px, y + grab_radius, 4.)
                .or_else(|| self.shelves.under(px, y, 3.))
                .or_else(|| self.shelves.under(px, y + drag.ball.r, 3.))
        };
        let near = shelf_at(center);
        let prior = shelf_at(drag.previous);
        let rolling = drag.ball.head == 0. && ((at_floor(center) && at_floor(drag.previous))
            || (near.is_some() && near==prior));
        if let Some(d) = &mut self.drag {
            d.ball.shelf = near;
        }
        if down && rolling {
            self.roll(x, width);
            self.roll_through(drag.last, x, width);
        } else if down && moving {
            self.gather_air(field, drag.previous, center);
        }
        let d = self.drag.as_mut()?;
        d.previous = center;
        d.last = x;
        let mut ball = d.ball;
        ball.x = ball.within_rail(x, width);
        if let Some(level) = self.shelves.support(ball,self.span)
            && self.span - level < view::HEADROOM + ball.height() { ball.shelf=None; }
        if let Some(d) = &mut self.drag { d.ball.shelf=ball.shelf; }
        let mut shown = self.visible(ball, width);
        if ball.head > 0. && field.contains(mouse) {
            // Only sustained pressure past the resting surface counts.
            // Horizontal carries through a taller drift and gentle landings
            // should keep the stack intact. Adapt the stroke for tiny bases.
            let room = (floor - drag.origin.y).max(0.);
            let stroke = (shown.r * 0.53).clamp(7., 24.).min((room * 0.72).max(6.));
            let travel = mouse.y - drag.origin.y;
            let depth = raw.y + shown.r + self.support(ball) - floor;
            let compression = (travel.min(depth) / stroke).max(floor_pressure);
            shown.squeeze = compression.clamp(0., 1.);
            if compression >= 1. {
                self.drag = None;
                self.press = None;
                self.floor_since = None;
                ball.squeeze = 1.;
                self.collapse(ball, self.support(ball), vec2(0., -self.impact_speed(ball)), width);
                return None;
            }
        }
        let foot = (center.y + shown.r).max(field.top() + view::HEADROOM + shown.height());
        let mut lift = if ball.shelf.is_some() { self.support(ball) } else { (floor-foot).max(self.support(ball)) };
        if let Some(i) = self.stack_target(ball, width, lift) {
            let base = self.balls[i];
            let level = self.support(base) + self.visible(base, width).contact(shown);
            if base.count() + ball.count() <= 3 && lift < level + 12. {
                ball.x = ball.within_rail(base.x, width);
                ball.shelf=base.shelf;
                if let Some(d) = &mut self.drag {d.ball.shelf=base.shelf;}
                lift = level;
            }
        }
        if down {
            if shown.r < 2.8 { return None; }
            let feet = pos2(field.left() + ball.x * width, floor - lift);
            return Some((shown, feet));
        }
        // A release on a physical support is a placement, even after a
        // fast ground roll. A release in open air starts at its actual Y.
        let release = if lift <= self.support(ball) + 1. { 0. } else { lift };
        self.drop_at(ball.x, width, release, velocity, moving);
        None
    }

    pub(super) fn pointer(
        &mut self, ui: &Ui, field: Rect, mouse: Option<Pos2>, moving: bool,
    ) -> (Option<(Snowball, Pos2)>, bool) {
        let width = field.width();
        let (down, pressed, released, click, secondary, escape, speed) = ui.input(|i| (
            i.pointer.primary_down(), i.pointer.primary_pressed(), i.pointer.primary_released(),
            i.pointer.primary_clicked(), i.pointer.secondary_clicked(),
            i.key_pressed(egui::Key::Escape), i.pointer.velocity(),
        ));
        if escape || (mouse.is_none() && !down) || ui.ctx().dragged_id().is_some() {
            if escape && self.drag.is_some() {
                // Escape cancels the held snow, without also leaving the editor.
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            }
            self.wind_point = None;
            self.press = None;
            self.floor_since = None;
            self.cancel(width);
            return (None, false);
        }
        let Some(latest) = mouse else {
            self.wind_point = None;
            self.floor_since = None;
            return (None, false);
        };
        if moving { self.breeze(ui, field, latest); } else { self.wind_point = None; }
        // A quick click, its release and the next mouse move may all arrive
        // together. Use the actual press and release for picking and dropping.
        let at = if released && !down {
            button_point(ui, egui::PointerButton::Primary, false).unwrap_or(latest)
        } else if secondary {
            button_point(ui, egui::PointerButton::Secondary, false).unwrap_or(latest)
        } else { latest };
        let over = field.contains(at) && free_space(ui, at, latest);
        if pressed {
            self.floor_since = None;
            self.press = button_point(ui, egui::PointerButton::Primary, true).filter(|&start| {
                if start == at { over } else { field.contains(start) && free_space(ui, start, latest) }
            });
        }
        let origin = self.press;
        if !down { self.press = None; }
        let pressure = self.floor_pressure(field, at);
        if self.floor_since.is_some() && !moving {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(32));
        }
        if self.drag.is_none() && down && let Some(start) = origin
            && (start.distance_sq(at) >= 3.5 * 3.5 || pressure >= 0.38)
        {
            self.grab(field, start);
        }
        if self.drag.is_some() {
            if !down && (!released || !ui.ctx().content_rect().contains(at)) {
                self.cancel(width);
                return (None, false);
            }
            let held = self.carry(field, at, down, moving, speed, pressure);
            return (held, false);
        }
        if !over { return (None, false); }
        let hit = self.pick_tier(field, field.bottom(), at);
        if let Some((index, tier)) = hit {
            if secondary { self.remove_tier(index, tier, width); }
            else if click && origin.is_some() { self.split(index, width); }
        }
        let x = (at.x - field.left()) / width;
        let drift = self.shelves.touch(at.x-field.left(), at.y-field.top()).is_some();
        (None, hit.is_some() || drift || (self.depth(x) > 0.42 && at.y >= field.bottom() - self.depth(x) - 2.))
    }
}
