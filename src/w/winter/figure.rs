//! Snowmen are made from the user's own two or three snowballs.
use super::*;
use std::sync::LazyLock;

// One permanent handful of measurements per ball. A seam or a change in
// projection must never reroll them. All radii are fractions of the original.
#[derive(Clone, Copy)]
struct Packing {
    crown: f32,
    base: f32,
    side: f32,
    tilt: f32,
    taper: f32,
    width: f32,
    crumb_offset: usize,
}

impl Packing {
    fn new(seed: u32) -> Self {
        let n = (seed ^ 0x9e37_79b9).wrapping_mul(0x85eb_ca6b);
        let n = (n ^ (n >> 16)).wrapping_mul(0xc2b2_ae35);
        let n = n ^ (n >> 16);
        let u = |shift: u32| ((n >> shift) & 31) as f32 / 31.;
        Self {
            base: 0.405 + 0.076 * u(0),
            crown: 0.275 + 0.14 * u(5),
            side: (0.046 + 0.008 * u(10)) * if n >> 31 == 0 { -1. } else { 1. },
            tilt: 0.124 * (u(15) - 0.5),
            taper: 0.010 + 0.023 * u(20),
            width: 0.015 * (u(25) - 0.5),
            crumb_offset: n as usize % STEPS,
        }
    }

    fn radius(self, r: f32, v: Vec2) -> f32 {
        // Press the base flatter than the crown and push one cheek out.
        // The x² factor holds both poles fixed. No high-frequency ripples,
        // clamps at the shoulders or changes of shape as the ball grows.
        let xx = v.x * v.x;
        let yy = v.y * v.y;
        let press = if v.y > 0. { self.base } else { self.crown };
        let cheek = self.side * v.x * (xx * xx - yy);
        let slant = self.width + v.y * (self.taper + self.tilt * v.x);
        r * (1. + xx * (yy * yy * yy * press + cheek + xx * slant))
    }
}

pub(super) fn edge_radius(r: f32, dir: Vec2, seed: u32) -> f32 {
    Packing::new(seed).radius(r, dir.normalized())
}

// Share the diffuse sky lighting across all sizes and both palettes.
// The light does not follow the shape's radius or its texture.
const STEPS: usize = 192;
const RINGS: [f32; 5] = [0.34, 0.63, 0.83, 0.95, 1.];
struct Sample {
    dir: Vec2,
    color: [[Color32; RINGS.len()]; 2],
}

fn snow_color(v: Vec2, dark: bool) -> Color32 {
    let rr = v.length_sq();
    let z = (1. - 0.94 * rr).max(0.).sqrt();
    let light = 0.59 * z - 0.32 * v.x - 0.72 * v.y;
    let rim = if dark { 0. } else {
        // On mint panels the lit shoulder can disappear into the card.
        // Cool a broad part of that slope, leaving the crown and core white.
        let facing = (-0.80 * v.x - 0.60 * v.y).max(0.);
        let t = ((rr - 0.17) / 0.83).clamp(0., 1.);
        let slope = t * t * (3. - 2. * t);
        rr * rr * rr * (0.127 + 0.175 * light) + slope * facing * (0.177 + 0.207 * light.max(0.))
    };
    let shade = if dark { hex(0xabc4d8) } else { hex(0x94b1ca) };
    lerp(shade, hex(0xfffefa), 0.605 + 0.405 * light - rim)
}

static SURFACE: LazyLock<[Sample; STEPS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let dir = Vec2::angled(i as f32 * std::f32::consts::TAU / STEPS as f32);
        let color = [false, true].map(|dark| RINGS.map(|t| snow_color(dir * t, dark)));
        Sample { dir, color }
    })
});

// Six broad impressions, smoothly joined around the rim. Independent
// radii at every vertex made the loose snow look like spiky ice.
fn crumb_radius(seed: u32, turn: f32) -> f32 {
    let phase = turn * 6.;
    let k = phase.floor() as u32;
    let t = phase.fract();
    let radius = |i: u32| 0.82 + 0.30 * (seed.rotate_left(i % 6 * 5) & 31) as f32 / 31.;
    let left = 0.5 * (1. - t) * (1. - t);
    let right = 0.5 * t * t;
    radius(k + 5) * left + radius(k) * (1. - left - right) + radius(k + 1) * right
}

// One broken face on a larger chunk. Its shoulders have unequal slopes;
// the whole outline rotates with the fragment's seed. No pointed teeth.
fn broken_face(seed: u32, turn: f32) -> f32 {
    let d = turn - 0.34375;
    let left = 0.134 + 0.038 * ((seed >> 8) & 31) as f32 / 31.;
    let right = 0.091 + 0.034 * ((seed >> 13) & 31) as f32 / 31.;
    let depth = 0.33 + 0.10 * ((seed >> 18) & 31) as f32 / 31.;
    let t = (1. - d.abs() / if d < 0. { left } else { right }).max(0.);
    depth * t * t * (3. - 2. * t)
}

// One mesh for a figure, including its features and internal contact shadows.
#[derive(Default)]
struct Brush {
    mesh: egui::Mesh,
    path: egui::epaint::tessellator::Path,
    pixel: f32,
    dark: bool,
}

impl Brush {
    fn new(p: &Painter, dark: bool) -> Self {
        Self { pixel: 1. / p.pixels_per_point().max(0.5), dark, ..Default::default() }
    }

    fn dot(&mut self, at: Pos2, r: f32, ink: Color32) {
        self.path.clear();
        self.path.add_circle(at, r);
        self.path.fill(self.pixel.min(r * 1.5), ink, &mut self.mesh);
    }

    fn line(&mut self, points: &[Pos2], width: f32, ink: Color32) {
        self.path.clear();
        self.path.add_open_points(points);
        self.path.stroke_open(self.pixel, &Stroke::new(width, ink).into(), &mut self.mesh);
    }

    fn rounded(&mut self, points: &[Pos2], width: f32, ink: Color32) {
        self.line(points, width, ink);
        self.dot(points[0], width * 0.5, ink);
        self.dot(points[points.len() - 1], width * 0.5, ink);
    }

    fn soft(&mut self, at: Pos2, size: Vec2, ink: Color32) {
        let m = &mut self.mesh;
        let base = m.vertices.len() as u32;
        m.colored_vertex(at, ink);
        let table = &*SURFACE;
        // A tiny clump fits a single fan, with no second ring to tessellate.
        if size.x.max(size.y) < 3.2 * self.pixel {
            for i in 0..8 {
                let v = table[i * (STEPS / 8)].dir * size;
                m.colored_vertex(at + v, Color32::TRANSPARENT);
                m.add_triangle(base, base + 1 + i as u32, base + 1 + (i as u32 + 1) % 8);
            }
            return;
        }
        let middle = ink.gamma_multiply(0.38);
        for i in 0..=16 {
            let v = table[i * (STEPS / 16) % STEPS].dir * size;
            m.colored_vertex(at + v * 0.51, middle);
            m.colored_vertex(at + v, Color32::TRANSPARENT);
            if i > 0 {
                let b = m.vertices.len() as u32 - 1;
                m.add_triangle(base, b - 3, b - 1);
                m.add_triangle(b - 3, b - 2, b);
                m.add_triangle(b - 3, b, b - 1);
            }
        }
    }

    fn sphere(&mut self, c: Pos2, r: f32, seed: u32) {
        let packing = Packing::new(seed);
        let pixels = r / self.pixel;
        let stride = if pixels < 13. { 8 } else if pixels < 32. { 4 } else if pixels < 72. { 2 } else { 1 };
        let table = &*SURFACE;
        let m = &mut self.mesh;
        let base = m.vertices.len() as u32;
        let count = STEPS / stride;
        let cols = (RINGS.len() + 1) as u32;
        m.reserve_vertices(count * cols as usize + 1);
        m.reserve_triangles(count * (cols as usize * 2 - 1));
        m.colored_vertex(c, snow_color(Vec2::ZERO, self.dark));
        let aa = (self.pixel * 0.54).min(r * 0.30);
        for i in (0..STEPS).step_by(stride) {
            let sample = &table[i];
            let v = sample.dir;
            let radius = packing.radius(r, v);
            for (j, t) in RINGS.into_iter().enumerate() {
                let at = c + v * ((radius - aa) * t);
                m.colored_vertex(at, sample.color[usize::from(self.dark)][j]);
            }
            m.colored_vertex(c + v * (radius + aa), Color32::TRANSPARENT);
            let here = base + 1 + (i / stride) as u32 * cols;
            let next = base + 1 + ((i / stride + 1) % count) as u32 * cols;
            m.add_triangle(base, here, next);
            for j in 1..cols {
                m.add_triangle(here + j - 1, here + j, next + j);
                m.add_triangle(here + j - 1, next + j, next + j - 1);
            }
        }

        // A few low-contrast patches of powder follow the actual shoulders.
        // Fade in at larger sizes, when they can read as texture rather than dots.
        let crumbs = [(114, 0.78, 0.096), (119, 0.87, 0.052), (45, 0.91, 0.035),
            (5, 0.85, 0.056), (83, 0.80, 0.077), (85, 0.90, 0.038),
            (152, 0.87, 0.054), (54, 0.65, 0.108), (22, 0.90, 0.039)];
        for (j, (i, reach, size)) in crumbs.into_iter().enumerate() {
            let fade = ((pixels - 22. - 4. * j as f32) / 14.).min(1.);
            if fade <= 0. { break; }
            let v = table[(i + packing.crumb_offset) % STEPS].dir;
            let at = c + v * ((0.79 + 0.195 * reach) * packing.radius(r, v));
            let d = (size * r * 0.51).min(4.5);
            self.soft(at + vec2(0.17, 0.21) * d, vec2(1.33, 1.07) * d, hex(0x6184a2).gamma_multiply(0.10 * fade));
            self.fragment(at, d * 0.72, seed.rotate_left(i as u32), 0.42 * fade);
        }
    }

    fn fragment(&mut self, at: Pos2, r: f32, seed: u32, fade: f32) {
        if r < self.pixel {
            self.soft(at, vec2(1.45, 1.12) * r, Color32::WHITE.gamma_multiply(fade));
            return;
        }
        let shade = if self.dark { hex(0xb4cbdc) } else { hex(0x8ba9c0) };
        let snow = hex(0xfffefa);
        let steps = if r > 8. * self.pixel { 32 } else if r > 3. * self.pixel { 16 } else { 8 };
        let squash = 0.69 + 0.24 * (seed & 31) as f32 / 31.;
        let shear = ((seed >> 5) & 31) as f32 * 0.016 - 0.248;
        let aa = (self.pixel * 0.78).min(r * 0.38);
        let m = &mut self.mesh;
        let root = m.vertices.len() as u32;
        m.colored_vertex(at, lerp(shade, snow, 0.91).gamma_multiply(fade));
        for i in 0..steps {
            let angle = (seed as usize % STEPS + i * (STEPS / steps)) % STEPS;
            let v = SURFACE[angle].dir;
            let offset = vec2(v.x + shear * v.y, v.y * squash);
            let turn = i as f32 / steps as f32;
            let chip = if steps == 32 { broken_face(seed, turn) } else { 0. };
            let size = r * crumb_radius(seed, turn) * (1. - chip);
            let color = lerp(shade, snow, 0.62 - 0.34 * v.y - 0.13 * v.x - 0.45 * chip);
            m.colored_vertex(at + offset * (size - aa), color.gamma_multiply(fade));
            m.colored_vertex(at + offset * (size + aa), Color32::TRANSPARENT);
            let a = root + 1 + 2 * i as u32;
            let b = root + 1 + 2 * ((i + 1) % steps) as u32;
            m.add_triangle(root, a, b);
            m.add_triangle(a, a + 1, b);
            m.add_triangle(a + 1, b + 1, b);
        }
    }

    fn button(&mut self, at: Pos2, base: f32, side: f32) {
        let r = (base * 0.078).max(self.pixel * 0.84).min(base * 0.15);
        let pixels = r / self.pixel;
        if pixels > 1.7 {
            self.soft(at + vec2(0.10, 0.30) * r, vec2(1.47, 1.38) * r, hex(0x324865).gamma_multiply(0.36));
        }
        self.dot(at, r, hex(0x23252e));
        if pixels > 1.6 {
            self.dot(at, r - (0.17 * r).max(0.53 * self.pixel), hex(0x393e48));
        }
        if pixels > 2.0 {
            let holes = hex(0xc3d2db).gamma_multiply(((pixels - 2.) / 1.25).min(1.));
            let offset = vec2(0.345, 0.103 * side) * r;
            for hole in [at - offset, at + offset] {
                self.dot(hole, (0.167 * r).max(self.pixel * 0.47), holes);
            }
        }
    }

    fn carrot(&mut self, at: Pos2, head: f32, look: f32) {
        // Foreshorten continuously through a round, front-facing nose.
        let turn = look + 0.40;
        let reach = head * 0.243 * turn / (0.22 + turn * turn).sqrt();
        let delta = vec2(reach, head * 0.025);
        let axis = delta.normalized();
        let across = axis.rot90();
        let r = (0.091 * head).max(0.84 * self.pixel).min(0.15 * head);
        let tip = at + delta;
        let end = r * (1. - 0.77 * (delta.length() / (2.24 * r)).min(1.));
        let root_arc = [(-0.02, 1.), (-0.70, 0.73), (-1., 0.), (-0.76, -0.71), (0., -1.)];
        let tip_arc = [(0., -1.), (0.76, -0.69), (1., 0.), (0.67, 0.74), (0., 1.)];
        let mut outline = [at; 10];
        for i in 0..5 {
            let (x, y) = root_arc[i];
            outline[i] = at + (axis * x + across * y) * r;
            let (x, y) = tip_arc[i];
            outline[5 + i] = tip + (axis * x + across * y) * end;
        }
        self.soft(at + delta * 0.35 + vec2(0., 0.74 * r), vec2(2.42, 1.39) * r, hex(0x78483f).gamma_multiply(0.36));
        self.path.clear();
        self.path.add_line_loop(&outline);
        let start = self.mesh.vertices.len();
        self.path.fill(self.pixel.min(r * 0.75), Color32::WHITE, &mut self.mesh);
        for v in &mut self.mesh.vertices[start..] {
            let tone = 0.5 + 0.52 * (v.pos.y - at.y) / r;
            v.color = lerp(hex(0xfa9a40), hex(0xcc571e), tone).gamma_multiply(v.color.a() as f32 / 255.);
        }
        if r > 3.0 * self.pixel && reach.abs() > r {
            for t in [0.12, 0.55] {
                let x = at + delta * t;
                self.line(&[x - vec2(0., r * 0.48), x + vec2(-0.07, -0.10) * r],
                    (0.09 * r).max(0.57 * self.pixel), hex(0x9d371e).gamma_multiply(0.62));
            }
        }
    }

    fn face(&mut self, head: Pos2, radius: f32, look: f32, tilt: f32) {
        let face = head + vec2(0.185 * look, 0.092 * tilt) * radius;
        let eye = (radius * 0.070 + 0.12 * self.pixel).max(0.82 * self.pixel).min(radius * 0.14);
        for s in [-1., 1.] {
            let at = face + vec2(s * 0.283, -0.135) * radius;
            if eye > 1.65 * self.pixel {
                self.soft(at + vec2(0.16, 0.18) * eye, vec2(1.84, 2.15) * eye, hex(0x355473).gamma_multiply(0.21));
            }
            let start = self.mesh.vertices.len();
            self.dot(at, eye, hex(0x21242f));
            for v in &mut self.mesh.vertices[start..] {
                v.pos.y += (v.pos.y - at.y) * 0.285;
            }
        }
        self.carrot(face + vec2(-0.025, 0.119) * radius, radius, look);
    }

    fn branches(&mut self, chest: Pos2, size: f32, look: f32, bounce: f32) {
        let twig = if self.dark { hex(0xb78d68) } else { hex(0x795138) };
        let (reach, width) = view::twig(size, self.pixel);
        for s in [-1., 1.] {
            let root = chest + vec2(s * size * 0.75, -0.065 * size);
            let bend = chest + vec2(s * (size + reach * 0.26), -reach * (0.27 + s * 0.20 + bounce * 0.21));
            let tip = chest + vec2(s, -0.64 - s * (0.32 + 0.22 * look) - 0.32 * bounce) * reach
                + vec2(s * size, 0.);
            let fork = bend.lerp(tip, 0.31);
            let bud = fork + vec2(-0.074 * s, -0.49) * reach
                - vec2(0., ((21. - size) / 11.).clamp(0., 1.));
            self.line(&[root, bend, fork], width, twig);
            self.line(&[bend.lerp(fork, 0.77), fork, tip], width * 0.82, twig);
            self.line(&[fork, bud], width * 0.72, twig);
            self.dot(tip, width * 0.41, twig);
            self.dot(bud, width * 0.36, twig);
        }
    }

    fn seam(&mut self, lower: (Pos2, f32), upper: (Pos2, f32)) -> (Pos2, f32) {
        let ((c, r), (h, head)) = (lower, upper);
        let d = h.distance(c).max(0.01);
        let join = ((d * d + r * r - head * head) / (2. * d)).clamp(0., r);
        let neck = c + (h - c) * (join / d);
        let half = ((r - join) * (r + join)).sqrt();
        let size = r.min(head);
        self.soft(neck + vec2(0.055, 0.18) * size, vec2(half * 1.12, size * 0.37),
            hex(0x56718c).gamma_multiply(0.35));
        (neck, half)
    }

    fn scarf(&mut self, neck: Pos2, half: f32, size: f32, bounce: f32) {
        let w = (size * 0.294).min(30.);
        let wool = if self.dark { hex(0xe94635) } else { hex(0xd33627) };
        let fold = if self.dark { hex(0xb72d27) } else { hex(0xa02621) };
        let light = lerp(wool, hex(0xff9a70), 0.31);
        let x = half + w * 0.13;
        let knot = neck + vec2(x * 0.58, w * 0.22);
        let tail = |t: f32| knot + vec2(0.53 * t - (0.95 - 0.42 * bounce) * t * t, 1.93 * t) * w;
        self.soft(tail(0.58) + vec2(0.18, 0.14) * w, vec2(0.78, 1.6) * w,
            hex(0x423958).gamma_multiply(0.42));
        let end = [tail(0.), tail(0.25), tail(0.5), tail(0.75), tail(1.)];
        self.rounded(&end, 0.87 * w, fold);
        self.rounded(&end.map(|a| a - vec2(0.06 * w, 0.)), 0.73 * w, wool);
        if w > 6. * self.pixel {
            for s in [-0.23, 0., 0.22] {
                let fringe = tail(1.) + vec2(s, 0.17) * w;
                self.rounded(&[fringe, fringe + vec2(-0.15, 0.35 - s * 0.24) * w], 0.115 * w, fold);
            }
        }
        let band = |t: f32| neck + vec2(x * t, w * (0.25 - 0.32 * t * t - 0.075 * t));
        let wrap = [-1., -0.5, 0., 0.5, 1.].map(band);
        self.rounded(&wrap, w, fold);
        self.rounded(&wrap.map(|v| v - vec2(0., w * 0.11)), w * 0.82, wool);
        if w > 5. * self.pixel {
            let top = wrap.map(|v| v - vec2(0., 0.23 * w));
            self.line(&top, w * 0.095, light);
            for t in [-0.88, -0.67, -0.46, -0.25, -0.04, 0.17, 0.92] {
                let c = band(t);
                self.line(&[c + vec2(-0.07, 0.06) * w, c + vec2(0.02, 0.21) * w],
                    w * 0.08, light);
            }
        }
        self.dot(knot + vec2(0., w * 0.10), w * 0.53, fold);
        self.dot(knot - vec2(0.04, 0.05) * w, w * 0.48, light);
    }
}

#[test]
fn packed_snow_keeps_the_selected_radius_at_both_poles() {
    for r in [8., 13., 28., 51., 136., 320.] {
        for pixel in [1., 0.8, 0.5] {
            for seed in [0, 1, 25, 888, u32::MAX] {
                let mut art = Brush { pixel, dark: seed == 1, ..Default::default() };
                art.sphere(Pos2::ZERO, r, seed);
                assert!(art.mesh.is_valid());
                let bounds = art.mesh.calc_bounds();
                let extent = r + pixel * 0.54;
                assert!((bounds.top() + extent).abs() < 0.01);
                assert!((bounds.bottom() - extent).abs() < 0.01);
                let limit = extent + 0.07 * r;
                assert!(bounds.left() >= -limit && bounds.right() <= limit);
            }
        }
    }
}

fn body(p: &Painter, b: Snowball, feet: Pos2, gaze: Vec2, dark: bool) -> egui::Mesh {
    let (look, tilt) = (gaze.x, gaze.y);
    let circles = b.circles(feet, look);
    let mut art = Brush::new(p, dark);
    let (c, r) = circles[0];
    if b.head <= 0. {
        art.sphere(c, r, b.seeds[0]);
    } else {
        let bounce = (b.bob * std::f32::consts::PI).sin();
        let stacked = b.torso > 0.;
        let chest = circles[usize::from(stacked)];
        let head = circles[b.count() - 1];
        art.branches(chest.0, chest.1, look, bounce);
        let start = art.mesh.vertices.len();
        art.sphere(c, r, b.seeds[0]);
        for s in [-1., 1.] {
            art.button(c + vec2(0.009 * s, 0.096 + s * 0.207) * r, r, s);
        }
        if b.squeeze > 0. {
            // Flatten the same handful of snow about its new centre. Its
            // bottom stays fixed at the foot, including on cancellation.
            let sy = b.base_height() / r;
            for v in &mut art.mesh.vertices[start..] {
                let dy = v.pos.y - c.y;
                v.pos.y = c.y + dy * sy;
                v.pos.x += (v.pos.x - c.x) * (0.014 + 0.009 * dy / r) * b.squeeze;
            }
            if b.squeeze > 0.4 {
                let fade = (b.squeeze - 0.4) / 0.6;
                for (j, (x, y, d)) in [(-0.69, 0.09, 0.066), (-0.81, 0.06, 0.032),
                    (0.72, 0.14, 0.043), (0.60, 0.08, 0.073), (0.91, 0.045, 0.022)].into_iter().enumerate()
                {
                    let at = feet + vec2(x * (0.84 + fade * 0.29), -y) * r;
                    art.fragment(at, (r * d * fade).max(0.68), b.seeds[0].rotate_left(4 * j as u32), fade);
                }
            }
        }
        if stacked {
            art.seam(circles[0], chest);
            art.sphere(chest.0, chest.1, b.seeds[1]);
        }
        let (neck, half) = art.seam(chest, head);
        art.sphere(head.0, head.1, b.seeds[b.count() - 1]);
        art.face(head.0, head.1, look, tilt);
        if stacked {
            art.scarf(neck, half, chest.1.min(head.1), bounce);
        }
    }
    art.mesh
}

#[test]
fn both_arms_fit_at_the_wall_even_in_a_bounce() {
    let ctx = egui::Context::default();
    let p = ctx.layer_painter(carry_layer());
    for parts in [&[74., 56.][..], &[96., 74., 56.], &[12., 9.], &[22., 11., 8.]] {
        let mut b = Snowball::stack(0.5, parts);
        b.bob = 0.5;
        for squeeze in [0., 0.8] {
            b.squeeze = squeeze;
            for x in [0., 1.] {
                let feet = pos2(b.within_rail(x, 1360.) * 1360., 820.);
                let mesh = body(&p, b, feet, vec2(x * 2. - 1., 0.), true);
                let bounds = mesh.calc_bounds();
                assert!(bounds.left() >= 0. && bounds.right() <= 1360., "{bounds:?}");
                assert!((bounds.bottom() - feet.y).abs() < 1.);
            }
        }
    }
}

// One opaque silhouette, below popups. At the end of the pass the overlay
// masks only the pixels that would cover controls or text.
pub(super) fn carried(p: &Painter, b: Snowball, feet: Pos2, target: Option<Pos2>, dark: bool) {
    let (direction, weight) = b.gaze(feet, target);
    let art = egui::Shape::mesh(body(p, b, feet, direction * weight, dark));
    p.ctx().layer_painter(carry_layer()).with_clip_rect(p.clip_rect()).add(art);
}

pub(super) fn scene(
    p: &Painter,
    snow: &Bank,
    rail: Rect,
    floor: f32,
    pointer: Option<Pos2>,
    dark: bool,
) -> super::clearance::Footprints {
    let mut footprints = super::clearance::Footprints::default();
    let at = |x: f32| rail.left() + x * rail.width();
    let clip = p.clip_rect().intersect(rail);
    let p = &p.with_clip_rect(clip);
    let slot = (!snow.balls.is_empty()).then(|| p.add(egui::Shape::Noop));
    let mut shadows = Brush::new(p, dark);
    for (i, &b) in snow.balls.iter().enumerate() {
        let x = at(b.x);
        let depth = if b.shelf.is_some() { snow.shelves.depth(b.shelf, x - rail.left()) } else { snow.depth(b.x) };
        let foot = snow.foot(rail, floor, b);
        let b = snow.visible(b, rail.width());
        // Keep the bottom embedded in the drift instead of drawing a second
        // figure with a hard cut across the face when the bank grows.
        let sink = (depth * 0.16).min((b.r * 0.17).min(1.45));
        let cutoff = (foot.y - sink).min(floor);
        // A single feathered footprint fits above the bottom of the work
        // area even on a bare panel. Let the drift show through its edges.
        let ry = (b.r * 0.144 + 0.62).clamp(1.7, 6.4);
        let shade = if dark {
            lerp(hex(0x020a12), hex(0x416687), (depth * 0.4).min(1.))
        } else { hex(0x466989) };
        let center = pos2(x + b.r * 0.115, cutoff.min(floor - ry));
        shadows.soft(center, vec2(b.r * 0.995, ry), shade.gamma_multiply(0.68));
        let sub = p.with_clip_rect(Rect::from_min_max(clip.min, pos2(clip.right(), cutoff)));
        let gaze = snow.resting_gaze(i, rail, floor, pointer);
        footprints.include(b, foot);
        sub.add(egui::Shape::mesh(body(&sub, b, foot, gaze, dark)));
    }
    if let Some(slot) = slot {
        p.set(slot, egui::Shape::mesh(shadows.mesh));
    }
    for f in &snow.air {
        let ground = snow.support(f.ball).min(f.lift);
        let above = (f.lift - ground).max(0.);
        // Keep the apparent size constant in flight, even near the ceiling.
        let body = snow.visible(f.ball, rail.width());
        let y = (floor - ground - above).max(rail.top() + view::HEADROOM + body.height());
        footprints.include(body, pos2(at(f.ball.x), y));
        carried(
            p,
            body,
            pos2(at(f.ball.x), y),
            pointer,
            dark,
        );
    }
    if !snow.powder.is_empty() {
        let mut powder = Brush::new(p, dark);
        for f in &snow.powder {
            let at = pos2(at(f.x), floor - f.lift);
            let fade = (f.life * 4.).min(1.);
            if let Some(seed) = f.shape {
                powder.fragment(at, f.r, seed, fade);
            } else {
                let mist = f.returned > 0.;
                let color = if !dark { hex(0x98b7cf) } else if mist { hex(0xc9dce6) } else { Color32::WHITE };
                let footprint = if mist { vec2(1.42, 0.43) } else { vec2(1.63, 1.33) };
                let alpha = if mist { 0.10 } else { 0.92 };
                powder.soft(at, footprint * f.r, color.gamma_multiply(alpha * fade));
            }
        }
        p.add(egui::Shape::mesh(powder.mesh));
    }
    footprints
}

#[test]
fn daylight_shoulder_is_cool_and_gradual_on_the_lit_side() {
    for angle in [2.28, 2.56, 2.88, std::f32::consts::PI] {
        let dir = Vec2::angled(angle);
        let edge = snow_color(dir, false);
        let slope = snow_color(dir * 0.95, false);
        let mid = snow_color(dir * 0.83, false);
        assert!(edge.r() < 200 && edge.b() > edge.r() + 22);
        assert!(edge.r() < slope.r() && slope.r() < mid.r());
        assert!(mid.r() < snow_color(dir * 0.63, false).r());
        assert!(slope.r() - edge.r() < 15);
    }
}

#[test]
fn a_large_crumb_has_one_shallow_asymmetric_break() {
    for seed in [0, 0x134e6d, 0x7c1fff, 0xaaa555, u32::MAX] {
        let chips: [f32; 32] = std::array::from_fn(|i| broken_face(seed, i as f32 / 32.));
        assert_eq!(chips.windows(2).filter(|pair| pair[0] == 0. && pair[1] > 0.).count(), 1);
        assert!(chips[11] > 0.32 && chips[11] < 0.44);
        assert!(chips[9] > chips[13]);
        assert!(chips.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 0.23));
    }
}

#[test]
fn loose_snow_has_a_rounded_continuous_rim() {
    for seed in [0, 1, 0x134e6d, 0x7c1fff, 0xaaa555, u32::MAX] {
        assert_eq!(crumb_radius(seed, 0.), crumb_radius(seed, 1.));
        let samples: [f32; 32] = std::array::from_fn(|i| crumb_radius(seed, i as f32 / 32.));
        for i in 0..32 {
            let curvature = samples[(i + 31) % 32] + samples[(i + 1) % 32] - 2. * samples[i];
            assert!(curvature.abs() < 0.023);
        }
    }
}
