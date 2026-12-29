//! Snow resting on real, visible widget edges. Measurements are in points
//! from the window origin; unlike the floor, these supports move on scroll.
use super::*;

#[derive(Clone, Default)]
pub(super) struct Layout {
    field: Option<Rect>,
    dark: bool,
    moving: bool,
    edges: Vec<Edge>,
}
impl Layout {
    pub(super) fn begin(field: Rect, dark: bool, moving: bool) -> Self {
        Self { field: Some(field), dark, moving, edges: Vec::new() }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    key: Id,
    left: f32,
    right: f32,
    y: f32,
    max: f32,
    bounds: Rect,
    clip: Rect,
    layer: egui::LayerId,
}

pub(crate) fn ledge(ui: &Ui, key: Id, rect: Rect, inset: f32, depth: f32) {
    let clip = ui.clip_rect();
    if depth < 2. || rect.width() < 2. * inset + 18. || !rect.is_finite()
        || rect.top() < clip.top() - 0.5 || rect.top() >= clip.bottom()
        || !rect.intersects(clip) || ui.layer_id().order != egui::Order::Background { return; }
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    ctx.data_mut(|d| {
        let plan = d.get_temp_mut_or_default::<Layout>(id());
        let Some(field) = plan.field else { return };
        let left = (rect.left() + inset).max(clip.left()) - field.left();
        let right = (rect.right() - inset).min(clip.right()) - field.left();
        let y = rect.top() - field.top();
        let max = depth.min(y - 1.).min(rect.top() - clip.top() + 5.);
        if right - left < 18. || max < 2. || plan.edges.len() >= 96 { return; }
        let clip = Rect::from_min_max(pos2(clip.left(), clip.top() - 5.), clip.max).intersect(field);
        plan.edges.push(Edge { key, left, right, y, max, bounds: rect, clip, layer });
    });
}

#[derive(Default, Clone)]
pub(super) struct Shelves {
    list: Vec<Drift>,
    width: f32,
    // Esc may be pressed after a source card scrolled out of view. Retain
    // just the lost contact heights during that particular drag.
    lost: Vec<(u32, f32)>,
}
#[derive(Clone)]
struct Drift {
    e: Edge,
    h: Vec<f32>,
    cap: Vec<f32>,
    taken: Vec<f32>,
}

impl Drift {
    fn new(e: Edge) -> Self {
        let n = ((e.right-e.left) / 3.).ceil().clamp(8., 850.) as usize + 1;
        let phase = (e.key.value() % 997) as f32 * (std::f32::consts::TAU/997.);
        let cap: Vec<_> = (0..n).map(|i| {
            let t = i as f32 / (n - 1) as f32;
            let x = t * (e.right - e.left);
            let d = x.min(e.right - e.left - x).max(0.);
            let end = (d / (1.7 * e.max + 6.)).min(1.).sqrt();
            let h = 0.79 + 0.11*(x * 0.09 + phase).sin()
                + 0.09*(x * 0.041 - phase).cos() + 0.06*(x * 0.188 + phase).sin();
            e.max * end * h.min(1.)
        }).collect();
        let h = cap.iter().enumerate().map(|(i, h)| h * (0.72 + 0.07*(i as f32 * 0.22 + phase).cos())).collect();
        Self { e, h, cap, taken: vec![0.;n] }
    }

    fn width(&self) -> f32 { self.e.right - self.e.left }
    fn contains(&self, x: f32) -> bool { (self.e.left..=self.e.right).contains(&x) }
    fn step(&self) -> f32 { self.width() / (self.h.len() - 1) as f32 }
    fn depth(&self, x: f32) -> f32 {
        if !self.contains(x) { return 0.; }
        let u = (x - self.e.left) / self.step();
        let i = (u as usize).min(self.h.len() - 2);
        self.h[i] + (self.h[i+1] - self.h[i]) * (u-i as f32).min(1.)
    }

    fn deposit(&mut self, x: f32, depth: f32) -> bool {
        let w = 11. + 6. * depth;
        let dx = self.step();
        let lo = ((x-self.e.left-w)/dx).floor().max(0.) as usize;
        let hi = (((x-self.e.left+w)/dx).ceil() as usize).min(self.h.len()-1);
        let mut changed = false;
        for i in lo..=hi {
            let t = (self.e.left + i as f32 * dx - x) / w;
            let amount = (1.-t*t).max(0.).powi(2) * (1.12 + 1.65*depth);
            let new = (self.h[i] + amount).min(self.cap[i]);
            changed |= new > self.h[i] + 0.001;
            self.h[i] = new;
        }
        changed
    }

    fn scoop(&mut self, a: f32, b: f32, radius: f32, room: f32) -> f32 {
        if room <= 0. || (b-a).abs() <= 0.10 { return 0.; }
        let dx = self.step();
        let mut area = 0.;
        let reach = (radius * 0.54 + 7.).min(48.);
        for n in 0..self.h.len() {
            if area >= room { break; }
            let i = if a < b { n } else { self.h.len()-1-n };
            let x = self.e.left + i as f32 * dx;
            let gap = (x-x.clamp(a.min(b),a.max(b))).abs();
            let t = (gap/reach).min(1.);
            let weight = if gap < dx * 0.5 { 1. } else {
                (1.-t*t*(3.-2.*t)) * ((b-a).abs()/8.).min(1.)
            };
            let amount = (weight*self.h[i]).min((room-area)/dx);
            self.h[i] -= amount;
            self.taken[i] += amount;
            area += amount*dx;
        }
        area
    }

    // One antialiased strip for the entire ledge. No white rectangle is left
    // under an empty scoop, and the lateral falloff follows the rounded inset.
    fn mesh(&self, origin: Pos2, dark: bool, px: f32) -> egui::Mesh {
        let mut mesh = egui::Mesh::default();
        let (y, left) = (origin.y + self.e.y, origin.x + self.e.left);
        let white = hex(0xfafcff);
        let rim = if dark { hex(0xbdd4ef) } else { hex(0x99b7d5) };
        let outline = if dark { white } else { hex(0x88afcc) };
        let n = self.h.len();
        let step = self.step();
        for i in 0..n {
            let x = left + i as f32 * step;
            let h = self.h[i].min(0.5*self.h[i] + 0.25*(self.h[i.saturating_sub(1)] + self.h[(i+1).min(n-1)]) + 0.16);
            let alpha = (h / px).min(1.);
            let top = y - h;
            let edge = if dark { 0. } else { (px*0.9).min(h*0.35) };
            let start = mesh.vertices.len() as u32;
            for (at, c) in [
                (top-px*0.75, Color32::TRANSPARENT),
                (top, outline.gamma_multiply(alpha)),
                (top+edge, white.gamma_multiply(alpha)),
                (y-h*0.35, hex(0xe4efff).gamma_multiply(alpha)),
                (y, rim.gamma_multiply(alpha)),
                (y + px*0.67, Color32::TRANSPARENT),
            ] { mesh.colored_vertex(pos2(x, at), c); }
            if i>0 {
                for j in start..start+5 {
                    mesh.add_triangle(j-6, j-5, j);
                    mesh.add_triangle(j, j-5, j+1);
                }
            }
        }
        mesh
    }
}

impl Shelves {
    fn get(&self, key: Option<Id>) -> Option<&Drift> {
        let id = key?;
        self.list.iter().find(|d| d.e.key == id)
    }
    pub(super) fn depth(&self, key: Option<Id>, x: f32) -> f32 {
        self.get(key).map_or(0., |s| s.depth(x))
    }
    pub(super) fn land(&mut self, x: f32, from: f32, to: f32, depth: f32) -> bool {
        if to <= from { return false; }
        for d in &mut self.list {
            if !d.contains(x) || from>d.e.y || to<d.e.y-d.e.max { continue; }
            // Let some flakes reach lower tiers even beneath a full-width panel.
            if d.width() > self.width * 0.8 && depth < 0.65 { continue; }
            let y = d.e.y - d.depth(x);
            if from <= y && to >= y && d.deposit(x, depth) { return true; }
        }
        false
    }
    pub(super) fn undo(&mut self, restore: bool) {
        for d in &mut self.list {
            for i in 0..d.h.len() {
                if restore { d.h[i] = (d.h[i]+d.taken[i]).min(d.cap[i]); }
                d.taken[i] = 0.;
            }
        }
    }
    pub(super) fn scoop(&mut self, key: Id, a: f32, b: f32, r: f32, room: f32) -> f32 {
        self.list.iter_mut().find(|s| s.e.key==key).map_or(0., |s| s.scoop(a, b, r, room))
    }
    pub(super) fn band(&self, key: Option<Id>) -> Option<(f32, f32)> {
        self.get(key).map(|d| (d.e.left/self.width,d.e.right/self.width))
    }
    pub(super) fn snow_under(&self, b: Snowball) -> Option<f32> {
        self.get(b.shelf).map(|d| d.depth(b.x * self.width))
    }
    pub(super) fn lost_lift(&self, b: Snowball, span: f32) -> Option<f32> {
        if b.shelf.is_none() || self.get(b.shelf).is_some() { return None; }
        let y = self.lost.iter().find(|(seed, _)| *seed == b.seeds[0])?.1;
        Some((span - y).max(0.))
    }
    pub(super) fn support(&self, b: Snowball, span: f32) -> Option<f32> {
        let d = self.get(b.shelf)?;
        let sink=(b.r*0.25).clamp(0.65,4.);
        Some(span - d.e.y + (d.depth(b.x*self.width) - sink).max(0.))
    }
    pub(super) fn under(&self, x: f32, y: f32, tolerance: f32) -> Option<Id> {
        self.list.iter().filter(|d| d.contains(x) && y >= d.e.y-d.depth(x)-tolerance && y <= d.e.y+tolerance)
            .min_by(|a,b| (y-a.e.y).abs().total_cmp(&(y-b.e.y).abs())).map(|d|d.e.key)
    }
    pub(super) fn touch(&self, x: f32, y: f32) -> Option<Id> {
        let id = self.under(x,y,1.65)?;
        (self.depth(Some(id), x)>0.42 && y<=self.get(Some(id))?.e.y).then_some(id)
    }
    pub(super) fn crossing(&self, b: Snowball, span: f32, from: f32, to: f32) -> Option<Id> {
        if to > from { return None; }
        let x = b.x*self.width;
        for d in &self.list {
            if !d.contains(x) || d.e.y < b.height()+view::HEADROOM || span-from > d.e.y + 0.5
                || span-to < d.e.y-d.e.max { continue; }
            let bed = self.support(Snowball { shelf:Some(d.e.key), ..b },span)?;
            if to<=bed && from >= bed - 0.65 { return Some(d.e.key); }
        }
        None
    }
}

impl Bank {
    fn layout_shelves(&mut self, field: Rect, mut edges: Vec<Edge>, moving: bool) {
        edges.sort_by(|a,b| a.y.total_cmp(&b.y));
        let old_width = self.shelves.width.max(1.);
        let width = field.width();
        let mut old = std::mem::take(&mut self.shelves.list);
        let mut next = Vec::with_capacity(edges.len());
        for e in edges {
            if next.iter().any(|d: &Drift| d.e.key==e.key) { continue; }
            let Some(i) = old.iter().position(|d| d.e.key==e.key) else {
                next.push(Drift::new(e));
                continue;
            };
            let mut d = old.swap_remove(i);
            let scale = (e.right-e.left) / d.width();
            let relative = |x: f32| (e.left + (x * old_width - d.e.left) * scale) / width;
            if old_width != width || d.e.left != e.left || d.e.right != e.right {
                for b in self.balls.iter_mut().chain(&mut self.absorbed) {
                    if b.shelf == Some(e.key) { b.x = b.within_rail(relative(b.x), width); }
                }
                for f in &mut self.air {
                    if f.ball.shelf == Some(e.key) && let Some(plan) = &mut f.landing {
                        plan.x = relative(plan.x);
                    }
                }
                if let Some(b) = self.drag.as_mut().and_then(|d| d.source.as_mut())
                    && b.shelf==Some(e.key) { b.x=b.within_rail(relative(b.x), width); }
            }
            if (scale - 1.).abs() > 0.1 || (d.e.max - e.max).abs() > 0.25 {
                let mut changed = Drift::new(e);
                for i in 0..changed.h.len() {
                    let j = ((d.h.len()-1) as f32 * i as f32 / (changed.h.len()-1) as f32).round() as usize;
                    let ratio = changed.cap[i] / d.cap[j].max(0.01);
                    changed.h[i] = d.h[j] * ratio;
                    changed.taken[i] = d.taken[j] * ratio;
                }
                d = changed;
            }
            d.e=e;
            next.push(d);
        }
        self.shelves.width=width;
        self.shelves.list=next;
        if let Some(drag) = &mut self.drag {
            if self.shelves.get(drag.ball.shelf).is_none() { drag.ball.shelf = None; }
            for b in drag.source.iter().chain(&self.absorbed) {
                if let Some(d) = old.iter().find(|d| Some(d.e.key) == b.shelf) {
                    let sink = (b.r * 0.25).clamp(0.65, 4.);
                    let contact = d.e.y - (d.depth(b.x * old_width) - sink).max(0.);
                    self.shelves.lost.retain(|(seed, _)| *seed != b.seeds[0]);
                    self.shelves.lost.push((b.seeds[0], contact));
                }
            }
        } else {
            self.shelves.lost.clear();
        }
        // If a reserved card disappears, retain the two independent arcs
        // and reserve the next actual surface below each destination.
        for f in &mut self.air {
            let Some(plan) = f.landing else { continue };
            if f.ball.shelf.is_none() { continue; }
            let target = Snowball { x: plan.x, ..f.ball };
            if self.shelves.get(target.shelf).is_none_or(|d|
                d.e.y < target.height() + view::HEADROOM || self.span - f.lift > d.e.y + 0.65) {
                f.ball.shelf = self.shelves.crossing(target, self.span, f.lift, 0.);
            }
        }
        // A tab change, scroll or layout change must not leave a floating
        // figure. Release it at the previous contact and let gravity take over.
        for i in (0..self.balls.len()).rev() {
            let b = self.balls[i];
            let Some(key) = b.shelf else {continue};
            let previous = old.iter().find(|d| d.e.key==key);
            let supports = self.shelves.get(b.shelf);
            if supports.is_some_and(|s| s.contains(b.x*width) && s.e.y >= b.height()+view::HEADROOM) {
                continue;
            }
            let mut dropped=self.balls.swap_remove(i);
            let y=previous.or(supports).map_or(field.height(),|d| {
                let sink = (b.r * 0.25).clamp(0.65, 4.);
                d.e.y - (d.depth(b.x * old_width) - sink).max(0.)
            });
            dropped.shelf=None;
            let lift = (self.span - y).max(0.);
            self.air.push(play::Flight::launch(dropped,lift,Vec2::ZERO,false));
        }
        if !moving && !self.air.is_empty() { self.rest(width); }
    }
}

pub(super) fn finish(ctx: &egui::Context) -> Vec<Rect> {
    let Some(plan) = ctx.data_mut(|d| d.remove_temp::<Layout>(id())) else { return Vec::new() };
    let Some(field) = plan.field else { return Vec::new() };
    let px = 1. / ctx.pixels_per_point().max(0.5);
    let Some(mut snow) = ctx.data_mut(|d| d.remove_temp::<Bank>(id())) else { return Vec::new() };
    snow.layout_shelves(field,plan.edges,plan.moving);
    let mut cards = Vec::new();
    let mut strips = Vec::with_capacity(snow.shelves.list.len());
    for d in &snow.shelves.list {
        if d.e.bounds.height() > 70. && d.e.bounds.width() < 0.82 * field.width() {
            cards.push(d.e.bounds);
        }
        strips.push((d.e.layer, d.e.clip, egui::Shape::mesh(d.mesh(field.min,plan.dark,px))));
    }
    ctx.data_mut(|d| d.insert_temp(id(),snow));
    ctx.graphics_mut(|g| {
        for (layer, clip, shape) in strips {
            g.entry(layer).add(clip,shape);
        }
    });
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f32 = 960.;

    fn setup() -> (Bank, Rect, Edge, Edge) {
        let field = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 780.));
        let edge = |key: &'static str, left, right, y| Edge {
            key: Id::unique(key), left, right, y, max: 10.,
            bounds: Rect::from_min_max(pos2(left, y), pos2(right, y + 80.)),
            clip: field, layer: egui::LayerId::background(),
        };
        let high = edge("high-independent-drift", 340., 620., 265.);
        let low = edge("low-independent-drift", 250., 710., 495.);
        let mut bank = Bank::seeded(109);
        bank.span = field.height();
        bank.layout_shelves(field, vec![high, low], true);
        (bank, field, high, low)
    }

    fn stack(key: Id) -> Snowball {
        Snowball { shelf: Some(key), ..Snowball::from_parts(0.5, &[32., 24., 16.], &[31, 32, 33]) }
    }

    #[test]
    fn split_only_uses_the_source_card_and_never_its_neighbours_column() {
        let (mut bank, field, top, lower) = setup();
        let other = Snowball { shelf: Some(lower.key), ..Snowball::stack(0.5, &[109.]) };
        let tower = stack(top.key);
        bank.balls.extend([other, tower]);
        bank.split(1, WIDTH);
        assert_eq!(bank.balls.len(), 4);
        assert_eq!(bank.balls[0].seeds, other.seeds);
        for (i, &b) in bank.balls[1..].iter().enumerate() {
            assert_eq!(b.shelf, Some(top.key));
            assert_eq!(b.seeds[0], tower.seeds[i]);
            assert!(b.x * WIDTH - b.r >= top.left && b.x * WIDTH + b.r <= top.right);
            assert!(bank.support(b) > bank.support(other) + 200.);
        }
        // A wide window cannot make up for a narrow supporting card.
        let narrow = Edge { left: 442., right: 518., ..top };
        bank.balls = vec![other, tower];
        bank.layout_shelves(field, vec![narrow, lower], true);
        bank.split(1, WIDTH);
        assert!(matches!(bank.last_action, Some((Action::SplitBlocked, _))));
        assert_eq!(bank.balls.len(), 2);
        assert_eq!(bank.balls[1].seeds, tower.seeds);
    }

    #[test]
    fn a_full_floor_does_not_block_a_scoop_on_a_free_card() {
        let (mut bank, _, top, _) = setup();
        for i in 0..20 {
            bank.balls.push(Snowball::stack((24. + 48. * i as f32) / WIDTH, &[20., 14., 10.]));
        }
        bank.pick_up_on(None, 0.5, None, WIDTH);
        assert!(bank.drag.is_none());
        bank.pick_up_on(Some(top.key), 0.5, None, WIDTH);
        assert_eq!(bank.drag.unwrap().ball.shelf, Some(top.key));
        bank.cancel(WIDTH);
        assert_eq!(bank.balls.len(), 20);
    }

    #[test]
    fn shelf_pressure_survives_a_move_or_loss_of_its_support_mid_arc() {
        for vanished in [false, true] {
            for hz in [0, 24, 60, 144] {
                let (mut bank, field, top, low) = setup();
                let mut tower = stack(top.key);
                tower.squeeze = 1.;
                bank.collapse(tower, bank.support(tower), vec2(0., -bank.impact_speed(tower)), WIDTH);
                assert_eq!(bank.air.len(), 2);
                assert!(bank.air.iter().all(|f| f.ball.shelf == Some(top.key)));
                bank.physics(0.02, WIDTH);
                let moved = Edge { left: top.left + 38., right: top.right + 38., ..top };
                let surfaces = if vanished { vec![low] } else { vec![moved, low] };
                bank.layout_shelves(field, surfaces, hz > 0);
                for _ in 0..hz * 2 {
                    if bank.air.is_empty() { break; }
                    bank.physics(1. / hz as f32, WIDTH);
                }
                assert!(bank.air.is_empty(), "vanished={vanished} hz={hz}");
                assert_eq!(bank.balls.len(), 2);
                let bed = if vanished { low } else { moved };
                for &b in &bank.balls {
                    assert_eq!(b.shelf, Some(bed.key));
                    assert!(b.x * WIDTH - b.r >= bed.left && b.x * WIDTH + b.r <= bed.right);
                    assert_eq!(b.count(), 1);
                }
                for seed in [32, 33] {
                    assert!(bank.balls.iter().any(|b| b.seeds[0] == seed));
                }
            }
        }
    }

    #[test]
    fn escape_restores_moved_origins_or_drops_from_their_last_supported_height() {
        let (mut bank, field, top, lower) = setup();
        let b = Snowball { shelf: Some(top.key), ..Snowball::stack(0.5, &[18.]) };
        bank.balls.push(b);
        bank.pick_up(b.x, Some(0), WIDTH);
        bank.absorbed.push(Snowball { shelf: b.shelf, ..Snowball::stack(0.42, &[9.]) });
        let moved = Edge { left: top.left + 40., right: top.right + 40., ..top };
        bank.layout_shelves(field, vec![moved, lower], true);
        bank.cancel(WIDTH);
        assert_eq!(bank.balls.len(), 2);
        for (ball, x) in bank.balls.iter().zip([0.42, 0.5]) {
            assert!(((ball.x - x) * WIDTH - 40.).abs() < 0.01);
            assert_eq!(ball.shelf, Some(top.key));
        }
        let origin = bank.balls[1];
        let lift = bank.support(origin);
        bank.pick_up(origin.x, Some(1), WIDTH);
        bank.layout_shelves(field, vec![lower], true);
        bank.cancel(WIDTH);
        assert!(bank.balls.is_empty());
        assert_eq!(bank.air.len(), 2);
        let source = bank.air.iter().find(|f| f.ball.seeds == origin.seeds).unwrap();
        assert!((source.lift - lift).abs() < 0.01);
        for _ in 0..120 { bank.physics(1. / 60., WIDTH); }
        assert!(bank.air.is_empty());
        assert_eq!(bank.balls.len(), 2);
        assert!(bank.balls.iter().all(|b| b.shelf == Some(lower.key)));
    }
}
