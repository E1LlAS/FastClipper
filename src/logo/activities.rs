use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Phone,
    Movie,
    Blanket,
    Read,
    Tea,
    Ball,
    Type,
    Clap,
    Peek,
    Sweep,
}

impl Act {
    fn reach(self) -> f32 {
        match self {
            Self::Clap => 0.43,
            Self::Ball => 0.58,
            Self::Movie | Self::Type => 1.48,
            Self::Blanket => 0.58,
            _ => 0.78,
        }
    }

    fn put_away(self) -> f32 {
        self.reach() * 0.79
    }

    fn duration(self) -> f32 {
        match self {
            Self::Phone => 17.8,
            Self::Movie => 20.9,
            Self::Blanket => f32::INFINITY,
            Self::Read => 14.5,
            Self::Tea => 5.2,
            Self::Ball => 4.9,
            Self::Type => 13.8,
            Self::Clap => 2.0,
            Self::Peek => 7.4,
            Self::Sweep => 8.1,
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Routine {
    prefs: crate::store::ScenePrefs,
    act: Option<Act>,
    start: f64,
    t: f32,
    next: f64,
    next_clip: f64,
    pending_clap: bool,
    seen: Option<f64>,
    working: bool,
    job_at: f64,
    turn: usize,
    length: f32,
    variation: u32,
}

// Та же геометрия, что у большого Фастика, включая небольшую асимметрию глаз.
pub(super) fn helper(p: &Painter, c: Pos2, size: f32, look: f32, blink: f32, pal: &super::Pal) {
    let body = Rect::from_center_size(c, Vec2::splat(size));
    let radius = (size * 0.28).round() as u8;
    if !crate::w::paint_glass_mascot(p, pal, body, radius as f32) {
        p.rect_filled(body, CornerRadius::same(radius), pal.helper.body);
    }
    for x in [-0.12, 0.14] {
        let dim = vec2(0.13 + 0.07 * blink, 0.36 - 0.27 * blink) * size;
        p.rect_filled(
            Rect::from_center_size(c + vec2(x + 0.1 * look, 0.) * size, dim),
            CornerRadius::same((dim.x * 0.5).ceil() as u8),
            pal.helper.eyes,
        );
    }
}

impl Routine {
    fn enabled(&self, act: Act) -> bool {
        let p = self.prefs;
        match act {
            Act::Phone => p.phone,
            Act::Movie => p.movie,
            Act::Read => p.book,
            Act::Tea => p.tea,
            Act::Ball => p.ball,
            Act::Type => p.code,
            Act::Clap => p.clap,
            Act::Peek => p.helper && p.peek,
            Act::Sweep => p.helper && p.sweep,
            Act::Blanket => true,
        }
    }

    pub(super) fn configure(&mut self, prefs: crate::store::ScenePrefs) {
        if self.prefs == prefs {
            return;
        }
        let shorten = prefs.short && !self.prefs.short;
        self.prefs = prefs;
        if !prefs.clap {
            self.pending_clap = false;
        }
        if self.act.is_some_and(|a| !self.enabled(a)
            || (shorten && matches!(a, Act::Phone | Act::Movie))) {
            self.act = None;
            self.next = 0.;
        }
    }

    fn choose(&mut self, list: &[Act]) -> Option<Act> {
        for _ in list {
            let act = list[self.turn % list.len()];
            self.turn = self.turn.wrapping_add(1);
            if self.enabled(act) {
                return Some(act);
            }
        }
        None
    }

    pub(super) fn preview(&mut self, now: f64, clicked: bool) {
        if clicked {
            let acts = [
                Act::Phone,
                Act::Movie,
                Act::Type,
                Act::Read,
                Act::Tea,
                Act::Ball,
                Act::Clap,
                Act::Blanket,
                Act::Peek,
                Act::Sweep,
            ];
            if let Some(act) = self.choose(&acts) {
                self.begin(act, now);
            }
        }
        self.t = (now - self.start) as f32;
        if self.act.is_some_and(|a| self.t >= a.duration()) {
            self.act = None;
        }
    }
    pub(super) fn sleeping(&self) -> bool {
        self.act == Some(Act::Blanket)
    }
    pub(super) fn playing(&self) -> bool {
        self.act.is_some() && (self.act != Some(Act::Blanket) || self.t < 2.8)
    }

    fn begin(&mut self, act: Act, now: f64) {
        self.length = act.duration();
        self.variation = 0;
        self.act = Some(act);
        self.start = now;
        self.t = 0.;
    }

    pub(super) fn step(
        &mut self,
        now: f64,
        busy: bool,
        clip: Option<f64>,
        free: bool,
        idle: bool,
        still: f32,
        seed: u32,
        asleep: bool,
        may_start: bool,
    ) {
        if busy != self.working {
            self.working = busy;
            self.job_at = now + 0.65;
        }
        let fresh = clip != self.seen && clip.is_some_and(|at| (0.0..1.0).contains(&(now - at)));
        self.seen = clip;
        if !free {
            self.pending_clap = false;
            // После прерывания отсчитываем паузу от действия пользователя.
            if self.act.is_some() {
                self.next = self.next.min(now + 4.);
            }
            self.act = None;
            return;
        }
        if asleep && !(busy && self.prefs.code && now >= self.job_at) {
            if self.act != Some(Act::Blanket) {
                if !may_start { return; }
                self.begin(Act::Blanket, now);
            }
            self.t = (now - self.start) as f32;
            return;
        }
        if self.act == Some(Act::Blanket) {
            self.act = None;
        }
        if self.act.is_some() {
            self.t = (now - self.start) as f32;
            if self.t >= self.length || self.t < 0. {
                self.act = None;
            }
        }
        if self.prefs.clap && fresh && now >= self.next_clip && (may_start || self.act.is_some()) {
            self.pending_clap = true;
            self.next_clip = now + 8.;
            self.next = now + 9.;
        }
        let typing = self.prefs.code && busy && now >= self.job_at;
        if let Some(act) = self.act {
            // Сначала убрать текущий предмет, даже если его только начали доставать.
            if act != Act::Clap && (self.pending_clap || (typing && act != Act::Type)
                || (act == Act::Type && !busy && self.length.is_infinite())) {
                let end = self.t + act.put_away() * self.reach_phase(act);
                self.length = self.length.min(end);
                self.next = self.next.min(now + 4.);
            }
            return;
        }
        // Hover gates starting a new scene, never the existing epoch.
        if !may_start { return; }
        if self.pending_clap {
            self.pending_clap = false;
            self.begin(Act::Clap, now);
        } else if typing {
            self.begin(Act::Type, now);
            self.length = f32::INFINITY;
        } else if self.act.is_none()
            && !busy
            && idle
            && now >= self.next
            && (3.4..21.5).contains(&still)
        {
            let list = [
                Act::Phone,
                Act::Ball,
                Act::Movie,
                Act::Read,
                Act::Tea,
                Act::Peek,
                Act::Sweep,
            ];
            let Some(act) = self.choose(&list) else { return };
            self.begin(act, now);
            self.variation = seed ^ self.turn.wrapping_sub(1) as u32 ^ (now * 1000.) as u32;
            let roll = h01(self.variation, 13);
            self.length = match act {
                Act::Phone if !self.prefs.short => 60. + 240. * roll,
                Act::Movie if !self.prefs.short => 180. + 420. * roll,
                _ => act.duration(),
            };
            self.next = now
                + 11_f64.max(self.length as f64 + 4.)
                + ((seed as usize ^ self.turn) % 4) as f64;
        }
    }

    // Держим позу между жестами в реальном времени. Скорость самого жеста не меняется.
    fn action_time(&self) -> f32 {
        let t = self.local_t();
        match self.act {
            Some(Act::Phone) => match t {
                x if x < 1.38 => x,
                x if x < 4.38 => 1.38,
                x if x < 5.55 => x - 3.,
                x if x < 9.55 => 2.55,
                x if x < 11.55 => x - 7.,
                x if x < 12.15 => 4.55,
                x if x < 12.95 => x - 11.65,
                x if x < 16.75 => 1.3,
                _ => 1.3,
            },
            Some(Act::Movie) => {
                // На спокойных участках остаются блики, взгляд и попкорн.
                let cycle = (self.elapsed() / 34.) as u32;
                if cycle > 0 && h01(self.variation, cycle + 87) < 0.68 {
                    0.
                } else {
                    (t - 10.).max(0.)
                }
            }
            Some(Act::Type) => {
                // Возвращаемся к началу строки только после остановки обеих рук.
                if t < 9.55 {
                    (t % 3.18).min(1.63)
                } else {
                    t - 8.
                }
            }
            Some(Act::Read) => match t {
                x if x < 3.77 => x,
                x if x < 8.57 => (x - 3.77) % 1.6,

                _ => t - 8.57,
            },
            _ => t,
        }
    }

    // Как при клике: короткий замах, затем тот же пружинящий возврат.
    // Считаем по времени сцены, чтобы пропуск кадра не терял удар.
    pub(super) fn stretch(&self) -> f32 {
        let Some(act) = self.act else { return 0. };
        let u = self.local_t();
        let t = self.action_time();
        let spring = |dt: f32| {
            if dt < 0. {
                -0.44 * Self::beat(dt, -0.16, -0.055, 0.)
            } else {
                rebound(dt)
            }
        };
        let accent = match act {
            Act::Blanket => return 0.,
            Act::Phone => {
                0.072 * (spring(t - 0.76) + spring(t - 1.89))
                    - 0.061 * (spring(t - 2.93) + spring(t - 3.14))
                    + self.share() * (0.12 * spring(u - 7.7) + 0.083 * spring(u - 8.01))
            }
            Act::Movie => 0.17 * spring(t - 2.08) - 0.09 * spring(t - 2.5),
            Act::Type => -0.12 * spring(t - 3.06) + 0.053 * spring(t - 3.49),
            Act::Ball => -0.108 * (spring(t - 1.16) + spring(t - 2.41) + spring(t - 3.24)),
            Act::Clap => -0.16 * spring(t - 0.63),
            Act::Read => 0.078 * spring(u - 12.02) + 0.04 * spring(t - 1.81),
            Act::Tea => -0.056 * spring(t - 1.02) + 0.065 * spring(t - 3.41),
            Act::Peek => 0.117 * spring(t - 5.34),
            Act::Sweep => 0.086 * spring(t - 1.12) - 0.12 * spring(t - 5.7),
        };
        let reach = match act {
            Act::Peek | Act::Sweep => 0.,
            _ => 0.085 * spring(self.t - 0.43 * act.reach()),
        };
        (accent + reach) * self.amount(act)
    }

    pub(super) fn lid_open(&self) -> f32 {
        let t = self.local_t();
        let beat = Self::beat;
        let blink = match self.act {
            Some(Act::Clap) => beat(t, 0.59, 0.67, 0.8),
            Some(Act::Movie) => beat(self.action_time(), 2.38, 2.45, 2.57),
            Some(Act::Phone) => beat(t, 4.08, 4.15, 4.25) + beat(t, 10.1, 10.16, 10.27),
            Some(Act::Type) => beat(t, 6.05, 6.12, 6.23),
            Some(Act::Tea) => beat(t, 2.1, 2.25, 2.7),
            Some(Act::Peek) => beat(t, 3.03, 3.09, 3.2),
            Some(Act::Sweep) => beat(t, 5.62, 5.72, 5.84),
            Some(Act::Ball) => beat(t, 3.2, 3.27, 3.4),
            Some(Act::Read) => beat(t, 5.26, 5.32, 5.44) + beat(t, 11.77, 11.86, 12.),
            _ => 0.,
        };
        1. - blink
    }
    // Короткое приготовление, захват за корпусом, перенос через край и укладка.
    // При уборке тот же захват идёт обратно, чуть быстрее.
    fn reach_phase(&self, act: Act) -> f32 {
        (self.t / act.reach())
            .min((self.length - self.t) / act.put_away())
            .clamp(0., 1.)
    }
    fn elapsed(&self) -> f32 {
        (self.t - self.act.map_or(0., |a| a.reach() * 0.79)).max(0.)
    }
    fn local_t(&self) -> f32 {
        let Some(act) = self.act else { return 0. };
        let t = self.elapsed();
        // Отдельные часы для жестов. Доставать и убирать предмет нужно лишь раз.
        if self.length <= act.duration() {
            return t;
        }
        match act {
            Act::Phone | Act::Movie => {
                let period = if act == Act::Phone { 24. } else { 34. };
                let n = (t / period) as u32;
                let pause = if n == 0 {
                    0.
                } else {
                    h01(self.variation, n) * (period - 20.)
                };
                (t % period - pause).max(0.)
            }
            Act::Type => t % 12.72,
            _ => t,
        }
    }
    fn amount(&self, _act: Act) -> f32 {
        smooth(self.t / 0.28) * smooth((self.length - self.t) / 0.28)
    }

    // Одинаковая фаза управляет действием, взглядом и откликом предмета.
    fn beat(t: f32, start: f32, peak: f32, end: f32) -> f32 {
        smooth((t - start) / (peak - start)) * smooth((end - t) / (end - peak))
    }
    // Малыш прячется за корпусом, пока взгляд догоняет его прошлую позицию.
    fn peek(t: f32) -> (f32, f32, f32) {
        let hold = |a: f32, b: f32| smooth((t - a) / 0.31) * smooth((b - t) / 0.19);
        let x =
            0.625 * (-hold(0.28, 1.54) + hold(1.71, 2.95) - hold(3.08, 3.98) + hold(4.14, 6.93));
        let look = -hold(1.26, 2.32) + hold(2.68, 3.69) - hold(3.82, 4.76) + hold(4.8, 6.81);
        (x, look, Self::beat(t, 5.23, 5.55, 6.36))
    }
    fn sweep(t: f32) -> (f32, f32) {
        let up = smooth((t - 1.08) / 0.38) * smooth((5.52 - t) / 0.28);
        let x = -0.59 * smooth(t / 0.61) + 1.18 * smooth((t - 1.45) / 3.45);
        (x * smooth((7.36 - t) / 0.59), up)
    }

    fn watching_together(&self) -> bool {
        if !self.prefs.helper || !self.prefs.share { return false; }
        let cycle = (self.elapsed() / 24.) as u32;
        cycle == 0 || h01(self.variation, cycle + 71) > 0.42
    }
    fn share(&self) -> f32 {
        if !self.watching_together() {
            return 0.;
        }
        let u = self.local_t();
        smooth((u - 5.98) / 0.38) * smooth((10.18 - u) / 0.38)
    }
    fn laugh(t: f32) -> f32 {
        Self::beat(t, 7.63, 7.77, 7.95) + 0.64 * Self::beat(t, 7.95, 8.07, 8.25)
    }
    fn swipe(t: f32) -> f32 {
        Self::beat(t, 0.65, 0.79, 1.14) + Self::beat(t, 1.75, 1.93, 2.38)
    }
    fn tap(t: f32) -> f32 {
        Self::beat(t, 2.88, 2.98, 3.08) + Self::beat(t, 3.09, 3.18, 3.32)
    }
    fn shock(t: f32) -> f32 {
        Self::beat(t, 2.06, 2.18, 2.64)
    }
    fn sip(t: f32) -> f32 {
        Self::beat(t, 0.56, 1.05, 1.56) * 0.63
            + smooth((t - 1.82) / 0.52) * smooth((3.57 - t) / 0.54)
    }
    fn toss(&self) -> (f32, f32) {
        // Второй бросок заметно выше. Между бросками ладонь гасит удар.
        for (start, flight, side, height) in [
            (0.48, 0.68, -1., 0.78),
            (1.39, 1.02, 1., 1.),
            (2.64, 0.60, -1., 0.74),
        ] {
            if self.local_t() < start {
                return (side, 0.);
            }
            let u = (self.local_t() - start) / flight;
            if u < 1. {
                return (side * (1. - 2. * u), 4. * u * (1. - u) * height);
            }
        }
        (1., 0.)
    }
    fn catch(&self) -> f32 {
        [1.16, 2.41, 3.24]
            .into_iter()
            .map(|t| Self::beat(self.local_t(), t, t + 0.08, t + 0.23))
            .sum()
    }
    pub(super) fn lift(&self) -> f32 {
        match self.act {
            Some(Act::Clap) => 0.158 * self.amount(Act::Clap),
            Some(Act::Phone) => (0.03 + 0.163 * self.share()) * self.amount(Act::Phone),
            Some(a @ (Act::Type | Act::Movie | Act::Read | Act::Tea)) => 0.137 * self.amount(a),
            _ => 0.,
        }
    }
    pub(super) fn pose_offset(&self) -> Vec2 {
        let Some(act) = self.act else {
            return Vec2::ZERO;
        };
        let t = self.action_time();
        let beat = Self::beat;
        let (x, y) = match act {
            Act::Movie => (
                0.04 * Self::shock(t),
                -0.105 * Self::shock(t) + 0.04 * beat(t, 0.4, 1.7, 2.1),
            ),
            Act::Phone => (
                0.025 * beat(t, 2.18, 2.8, 3.35) - 0.055 * self.share(),
                -0.038 * Self::swipe(t)
                    - 0.055 * beat(t, 3.2, 3.4, 3.72)
                    - 0.058 * self.share() * Self::laugh(self.local_t()),
            ),
            Act::Type => (
                0.,
                0.055 * beat(t, 1.48, 2., 2.52) + 0.064 * beat(t, 3., 3.12, 3.33)
                    - 0.048 * beat(t, 3.33, 3.55, 3.98),
            ),
            Act::Clap => (0., 0.032 * beat(t, 0.59, 0.69, 0.94)),
            Act::Ball => (
                self.toss().0 * 0.054,
                0.032 * self.catch() - 0.055 * self.toss().1,
            ),
            Act::Read => (
                0.04 * beat(t, 1.25, 1.6, 2.14),
                0.028 * beat(t, 2.1, 2.55, 3.7),
            ),
            Act::Tea => (
                -0.055 * beat(t, 1., 1.16, 1.67),
                -0.04 * Self::sip(t) + 0.035 * beat(t, 3.12, 3.54, 4.),
            ),
            Act::Peek => {
                let (_, look, caught) = Self::peek(t);
                (0.037 * look, -0.062 * caught)
            }
            Act::Sweep => {
                let (_, up) = Self::sweep(t);
                (0., -0.252 * up + 0.037 * beat(t, 5.42, 5.54, 5.85))
            }
            Act::Blanket => (0., 0.),
        };
        let nod = match act {
            Act::Read => 0.073 * beat(self.local_t(), 10.97, 11.87, 12.18),
            Act::Phone => 0.039 * beat(self.local_t(), 14.4, 16., 16.8),
            Act::Movie => 0.031 * beat(self.local_t(), 7.7, 10., 12.),
            _ => 0.,
        };
        let phase = self.reach_phase(act);
        let lean = Self::beat(phase, 0., 0.35, 0.84);
        let dir = match act {
            Act::Ball => self.toss().0.signum(),
            Act::Phone | Act::Tea => 1.,
            Act::Blanket => 0.,
            _ => 0.,
        };
        let dip = if act == Act::Blanket {
            0.
        } else {
            0.046 * lean - 0.032 * beat(phase, 0.48, 0.68, 0.96)
        };
        vec2(x, y + nod) * self.amount(act) + vec2(-dir * lean * 0.063, dip)
    }
    pub(super) fn screen_light(&self, p: &Painter, body: Rect, bg: Option<Color32>) {
        let Some(act) = self.act else {
            return;
        };
        let t = self.action_time();
        let (color, f) = match self.act {
            Some(Act::Movie) => (
                Color32::from_rgb(180, 232, 255),
                0.42 * Self::shock(t)
                    + 0.12 * Self::beat(self.local_t(), 3.2, 3.58, 5.6)
                    + 0.16 * Self::beat(self.local_t(), 7.32, 8.52, 10.6)
                    + 0.12 * Self::beat(self.local_t(), 17.8, 18.3, 19.7),
            ),
            Some(Act::Phone) => (
                Color32::from_rgb(158, 239, 255),
                0.22 * Self::swipe(t)
                    + 0.12 * Self::beat(self.local_t(), 5.64, 6.41, 7.33)
                    + 0.17 * Self::beat(self.local_t(), 7.63, 7.94, 9.37),
            ),
            Some(Act::Type) => (
                Color32::from_rgb(114, 255, 194),
                0.31 * Self::beat(t, 3.2, 3.37, 3.93),
            ),
            _ => return,
        };
        let phase = self.reach_phase(act);
        let (source, base, gate) = match act {
            Act::Phone => (
                vec2(0.39 - 0.155 * self.share(), 0.16 + 0.17 * self.share()),
                0.37,
                smooth((phase - 0.43) / 0.37),
            ),
            Act::Movie => (vec2(0.30, 0.31), 0.38, smooth((phase - 0.68) / 0.23)),
            Act::Type => (vec2(0.26, 0.32), 0.28, smooth((phase - 0.68) / 0.23)),
            _ => return,
        };
        if gate <= 0.001 {
            return;
        }
        // Свет от дисплея с плавным спадом внутри скруглённого корпуса.
        let mut mesh = egui::epaint::Mesh::default();
        let size = body.size();
        let center = body.center() + source * size;
        let strength = (base + f) * gate;
        let shade = |v: Vec2| {
            let light = strength * (-3.9 * v.length_sq()).exp();
            // Glass already contains the wallpaper. Add only the screen glow.
            bg.map_or_else(|| color.gamma_multiply(light), |base| mix(base, color, light))
        };
        mesh.colored_vertex(center, shade(Vec2::ZERO));
        const SEG: u32 = 24;
        for ring in 1..=4 {
            for j in 0..SEG {
                let (dx, dy) = [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)][(j / 6) as usize];
                let a = ((j / 6) as f32 + (j % 6) as f32 / 5.) * std::f32::consts::FRAC_PI_2;
                let edge = vec2(0.218 * dx + 0.262 * a.cos(), 0.218 * dy + 0.262 * a.sin());
                let v = (edge - source) * (ring as f32 / 4.);
                mesh.colored_vertex(center + v * size, shade(v));
                let i = 1 + (ring - 1) * SEG + j;
                let next = 1 + (ring - 1) * SEG + (j + 1) % SEG;
                if ring == 1 {
                    mesh.add_triangle(0, i, next);
                } else {
                    mesh.add_triangle(i - SEG, i, next);
                    mesh.add_triangle(i - SEG, next, next - SEG);
                }
            }
        }
        p.add(Shape::mesh(mesh));
    }

    pub(super) fn expression(&self, base: Vec2) -> (Vec2, f32) {
        let Some(act) = self.act else {
            return (base, 0.);
        };
        let k = self.amount(act);
        let t = self.action_time();

        let (mut x, mut y, mut smile) = match act {
            Act::Ball => {
                let (x, h) = self.toss();
                (x, 0.32 - 1.6 * h, smooth((t - 3.35) * 6.))
            }
            Act::Peek => {
                let (_, look, caught) = Self::peek(t);
                (look, -0.24, caught)
            }
            Act::Sweep => (Self::sweep(t).0 * 1.6, 1., Self::beat(t, 5.5, 6.1, 6.76)),
            Act::Blanket => (0., -0.55, 0.),
            Act::Movie => (
                -0.75 * Self::beat(t, 0.32, 0.6, 1.06) - 0.8 * Self::beat(t, 2.26, 2.5, 2.91)
                    + 0.34,
                0.42 - 1.4 * Self::beat(t, 2.16, 2.48, 2.84),
                Self::beat(t, 2.94, 3.24, 4.11),
            ),
            Act::Phone => (
                0.69 - 0.29 * self.share(),
                0.49 - 0.78 * Self::swipe(t + 0.075)
                    - 0.44 * Self::beat(self.local_t(), 6.46, 6.66, 7.12)
                    + 0.28 * Self::beat(self.local_t(), 8.13, 8.34, 8.92)
                    - 0.9 * Self::beat(t, 3.26, 3.67, 4.29),
                Self::beat(t, 3.42, 3.8, 4.48),
            ),
            Act::Read => {
                let u = if t < 1.6 { t } else { (t - 2.17).max(0.) };
                let scan = (u / 0.8).fract();
                (
                    if (1.6..2.17).contains(&t) {
                        0.69 - 1.38 * smooth((t - 1.6) / 0.57)
                    } else {
                        -0.69 + 1.38 * smooth(scan / 0.89)
                    },
                    0.31,
                    0.,
                )
            }
            Act::Tea => (
                0.6 * (1. - Self::sip(t)),
                0.24,
                Self::beat(t, 2.27, 2.8, 3.64),
            ),
            Act::Type => (
                if t < 1.55 {
                    -0.5 + 0.9 * t / 1.55
                } else if t < 2.35 {
                    0.47
                } else {
                    -0.48 + 0.88 * smooth((t - 2.35) / 0.78)
                },
                0.38,
                0.,
            ),
            Act::Clap => (0., 0.15, smooth((t - 0.66) * 8.)),
        };
        if act == Act::Phone && self.watching_together() {
            let u = self.local_t();
            let left = |start: f32| smooth((u - start) / 0.1) * smooth((start + 0.54 - u) / 0.14);
            let noticed = left(2.22) + left(12.59);
            x = lerp(x, -0.98, noticed);
            y = lerp(y, -0.41, noticed);
            let glance = left(5.69) + left(9.03);
            x = lerp(x, 0.98, glance);
            y = lerp(y + 0.12 * self.share(), -0.54, glance);
            smile += Self::beat(u, 7.55, 7.88, 8.45);
        }
        if act == Act::Type && self.local_t() < 9.55 {
            let phase = self.local_t() % 3.18;
            x = -0.24 + 0.86 * Self::beat(phase, 0., 1.62, 3.18);
        }
        if act == Act::Movie {
            x += 0.46 * Self::beat(self.local_t(), 2.2, 2.54, 4.7)
                - 0.72 * Self::beat(self.local_t(), 7., 7.53, 10.67)
                + 0.48 * Self::beat(self.local_t(), 17.92, 18.19, 19.94);
        }
        let dir = match act {
            Act::Ball => self.toss().0.signum(),
            Act::Phone | Act::Tea => 1.,
            _ => 0.,
        };
        let look = if act == Act::Blanket {
            0.
        } else {
            Self::beat(self.reach_phase(act), 0., 0.27, 0.86)
        };
        let target = vec2(x, y) + (vec2(dir, 0.98) - vec2(x, y)) * look;
        (base + (target - base) * k, smile * k * (1. - look))
    }

    pub(super) fn paint_layer(
        &self,
        p: &Painter,
        r: Rect,
        s: f32,
        bg: Color32,
        body: Option<Silhouette>,
        pal: &super::Pal,
    ) {
        let helper = |p: &Painter, c, size, look, blink| helper(p, c, size, look, blink, pal);
        let behind = body.is_none();
        let Some(act) = self.act else {
            return;
        };
        let phase = self.reach_phase(act);
        if matches!(act, Act::Sweep | Act::Peek) {
            if behind {
                let t = self.local_t();
                let at = |x, y| r.center() + vec2(x, y) * s;
                let beat = Self::beat;
                if act == Act::Peek {
                    let (x, _, caught) = Self::peek(t);
                    let y = -0.12 + 0.13 * (t * 2.7).sin() - 0.15 * caught;
                    helper(
                        p,
                        at(x, y),
                        0.335 * s,
                        -x.signum(),
                        beat(t, 5.23, 5.35, 5.47),
                    );
                } else {
                    let (x, up) = Self::sweep(t);
                    let stroke = up * (t * 9.8).sin();
                    let y = 0.427 + 0.014 * stroke
                        - 0.29 * (1. - smooth(t / 0.7) * smooth((7.35 - t) / 0.61));
                    let edge = (x + 0.232 + 0.087 * stroke).min(0.666);
                    let bristle = at(edge, y + 0.207);
                    for i in 0..3 {
                        let spot = -0.16 + 0.225 * i as f32;
                        let trail = (edge + 0.095).max(spot);
                        let dust = up * smooth((0.72 - trail) / 0.14);
                        if dust > 0.02 {
                            p.circle_filled(
                                at(trail, 0.65 - 0.032 * (stroke + i as f32).abs()),
                                s * 0.026 * dust,
                                Color32::from_rgb(204, 182, 154),
                            );
                        }
                    }
                    let grip = at(x + 0.047, y - 0.188);
                    p.line_segment(
                        [bristle, grip],
                        Stroke::new(s * 0.037, Color32::from_rgb(180, 137, 99)),
                    );
                    p.rect_filled(
                        Rect::from_center_size(bristle, vec2(0.205, 0.102) * s),
                        2,
                        Color32::from_rgb(91, 204, 194),
                    );
                    for i in [-1., 0., 1.] {
                        let c = bristle + vec2(i * 0.063, 0.036) * s;
                        p.line_segment(
                            [c, c + vec2(0., 0.034) * s],
                            Stroke::new(s * 0.03, Color32::from_rgb(40, 151, 154)),
                        );
                    }
                    helper(
                        p,
                        at(x - 0.076, y - 0.012),
                        0.318 * s,
                        0.76,
                        beat(t, 5.44, 5.53, 5.72),
                    );
                    let hand = Rect::from_center_size(grip.lerp(bristle, 0.39), vec2(0.073, 0.092) * s);
                    if !crate::w::paint_glass_mascot(p, pal, hand, 2.) {
                        p.rect_filled(hand, 2, pal.helper.body);
                    }
                }
            }
            return;
        }
        // Малыш подсматривает за телефоном с двух сторон. Корпус скрывает его путь.
        if behind && act == Act::Phone {
            let u = self.local_t();

            let a = Self::beat(u, 1.4, 1.87, 3.8);
            let b = smooth((u - 5.22) / 0.46) * smooth((10.64 - u) / 0.46);
            let c = Self::beat(u, 12.4, 12.65, 14.4);
            let x = (0.585 * b - 0.615 * a - 0.616 * c) * phase;
            if x.abs() > 0.27 && self.watching_together() {
                helper(
                    p,
                    r.center()
                        + vec2(
                            x,
                            -0.23 + 0.133 * b - 0.076 * Self::laugh(u - 0.12)
                                + 0.018 * (u * 5.).sin(),
                        ) * s,
                    (0.33 + 0.041 * b) * s,
                    -x.signum(),
                    Self::beat(u, 2.4, 2.47, 2.56) + Self::beat(u, 7.73, 7.94, 8.22),
                );
            }
        }
        if phase <= 0. || behind != (phase < 0.44) {
            return;
        }
        let t = self.action_time();
        let lift = smooth(
            (phase - 0.44)
                / if matches!(act, Act::Movie | Act::Type) {
                    0.175
                } else {
                    0.38
                },
        );
        let out = smooth((phase - 0.16) / 0.28);
        let grip = smooth(phase / 0.29);
        let swing = (std::f32::consts::PI * lift).sin();
        let folded = 1. - smooth((phase - 0.58) / 0.38);
        let side = match act {
            Act::Ball => self.toss().0.signum(),
            Act::Tea | Act::Phone => 1.,
            _ => 0.,
        };
        let at_edge = if side != 0. {
            vec2(side * (0.08 + 0.54 * out), 0.125)
        } else {
            vec2(0., 0.13 + 0.47 * out)
        };
        let offset = match act {
            Act::Phone => at_edge - vec2(0.466, 0.209),
            Act::Tea => at_edge - vec2(0.24, 0.39),
            Act::Ball => at_edge - vec2(0.49 * self.toss().0, 0.179),
            Act::Clap => at_edge - vec2(0., 0.343),
            Act::Read => at_edge - vec2(0., 0.395),
            Act::Movie | Act::Type => at_edge - vec2(0., 0.445),
            Act::Peek | Act::Sweep => Vec2::ZERO,
            Act::Blanket => at_edge - vec2(0., 0.49),
        };
        let delta = offset * (1. - lift)
            + vec2(
                side * 0.035 * swing,
                if side == 0. {
                    0.026 * swing
                } else {
                    -0.078 * swing
                },
            );
        let pt = |x: f32, y: f32| {
            let y = match act {
                Act::Clap => lerp(y, 0.343 + (y - 0.343) * 0.22, folded),
                Act::Read => lerp(y, 0.395 + (y - 0.395) * 0.2, folded),
                Act::Type | Act::Movie => 0.445 + (y - 0.445) * (0.28 + 0.72 * lift),
                _ => y,
            };
            r.center() + (vec2(x, y) + delta) * s
        };
        let ink = Color32::from_rgb(28, 26, 48);
        let milk = Color32::from_rgb(255, 244, 218);
        let gold = Color32::from_rgb(255, 189, 46);
        let line = |a, b, w: f32, col| {
            p.line_segment([a, b], Stroke::new(s * w, col));
        };
        let block = |x, y, w: f32, h: f32, col| {
            let h = if act == Act::Clap {
                h * (1. - 0.78 * folded)
            } else {
                h
            };
            let bounds = Rect::from_center_size(pt(x, y), vec2(w, h) * s);
            if act == Act::Blanket {
                // На маленьком логотипе амплитуда дыхания меньше пикселя.
                p.add(egui::epaint::RectShape::filled(bounds, 2, col).with_round_to_pixels(false));
            } else {
                p.rect_filled(bounds, 2, col);
            }
        };
        let hand = |x: f32, y: f32| {
            let lead = if side == 0. {
                x.signum()
            } else if act == Act::Phone && x < 0.4
                || act == Act::Tea && x < 0.3
                || act == Act::Ball && x * side < 0.
            {
                -side
            } else {
                side
            };
            let start = vec2(lead * (0.21 + 0.39 * grip), 0.12 + 0.14 * grip);
            let take = if side != 0. && lead != side {
                smooth((phase - 0.44) / 0.39)
            } else {
                smooth((phase - 0.24) / 0.25)
            };
            let c = (r.center() + start * s).lerp(pt(x, y), take)
                + vec2(
                    0.,
                    if side != 0. && lead != side {
                        0.12 * (take * std::f32::consts::PI).sin()
                    } else {
                        0.
                    },
                ) * s;
            if behind {
                paint_hand(p, pal, c, s * 0.82, bg, 0.45, None);
                return;
            }

            if matches!(act, Act::Phone | Act::Type) {
                let dim = vec2(0.145, 0.177) * s;
                hand_fill(p, pal, Rect::from_center_size(c, dim), 2, bg, body, s);
            } else {
                paint_hand(p, pal, c, s * 0.82, bg, x.abs(), body);
            }
        };
        let beat = Self::beat;
        let silver = Color32::from_rgb(183, 195, 222);
        let laptop = |dx: f32, coding: bool| {
            let at = |x: f32, y: f32| pt(x + dx, y);
            let plate = |corners: [Pos2; 4], color| {
                // Bevel each joint by 0.64 pt in the header. At a shallow
                // angle an unbounded miter can project 15 pt past the lid.
                let mut points = Vec::with_capacity(8);
                for i in 0..4 {
                    for j in [(i + 3) % 4, (i + 1) % 4] {
                        let edge = (corners[j] - corners[i]).normalized();
                        points.push(corners[i] + edge * (0.02 * s));
                    }
                }
                p.add(Shape::convex_polygon(points, color, Stroke::new(s * 0.024, ink)));
            };
            let hinge = at(0.095, 0.565);
            let end = at(0.494, 0.445);
            let front = at(-0.426, 0.444);
            plate([front, at(-0.038, 0.322), end, hinge], silver);
            line(front, hinge, 0.054, ink);
            line(front, hinge, 0.026, silver);
            if phase > 0.63 {
                for row in 0..3 {
                    let x = -0.26 + row as f32 * 0.103;
                    let y = 0.44 + row as f32 * 0.024;
                    line(at(x, y), at(x + 0.29, y - 0.09), 0.042, ink);
                }
            }
            // Крышка наклонена от Фастика, клавиатура остаётся перед ним.
            let open = smooth((phase - 0.62) / 0.32);
            let angle = open * 1.83;
            let tip = at(
                0.095 - 0.521 * angle.cos(),
                0.565 - 0.121 * angle.cos() - 0.36 * angle.sin(),
            ) - hinge;
            let a = hinge + tip;
            let b = end + tip;

            plate([hinge, a, b, end], Color32::from_rgb(89, 101, 135));
            line(a, b, 0.038, silver);
            line(a, hinge, 0.049, silver);
            line(hinge, end, 0.034, ink);
            p.circle_filled(hinge, s * 0.032, silver);
            if coding && open > 0.55 {
                let mark = |x: f32, y: f32| {
                    hinge + (end - hinge) * (0.5 + x / 0.4) + tip * (0.5 - y / 0.38)
                };
                for d in [-1., 1.] {
                    for v in [-0.054, 0.054] {
                        line(mark(d * 0.141, 0.), mark(d * 0.074, v), 0.034, milk);
                    }
                }
                line(mark(0.015, -0.079), mark(-0.015, 0.079), 0.033, milk);
            }
        };
        match act {
            Act::Peek | Act::Sweep => return,
            Act::Blanket => {
                // Крошечный помощник вытягивает край одеяла, выглядывает и ныряет обратно.
                let tuck = 0.62 * smooth((t - 0.2) / 0.41) + 0.38 * smooth((t - 0.73) / 0.38);
                let top = 0.46 - 0.21 * tuck + 0.018 * (t * 2.35).sin();
                let blue = Color32::from_rgb(44, 76, 151);
                let sky = Color32::from_rgb(118, 190, 255);
                let bottom = 0.53;
                block(0., (top + bottom) * 0.5, 1.04, bottom - top, blue);
                for i in -2..=2 {
                    let x = i as f32 * 0.2;
                    line(pt(x, top), pt(x, bottom), 0.04, sky.gamma_multiply(0.55));
                }
                for j in 1..=2 {
                    let y = top + (bottom - top) * j as f32 / 3.;
                    line(pt(-0.49, y), pt(0.49, y), 0.035, sky.gamma_multiply(0.55));
                }
                block(0., top, 1.07, 0.11, sky);
                let peek = smooth((phase - 0.42) / 0.28) * smooth((2. - t) / 0.36);
                if self.prefs.helper && self.prefs.tuck && peek > 0.02 {
                    let x = -0.43 + 0.06 * tuck;
                    for d in [-0.1, 0.1] {
                        let hand = Rect::from_center_size(pt(x + d, top), vec2(0.083, 0.103) * (s * peek));
                        if !crate::w::paint_glass_mascot(p, pal, hand, 2.) {
                            block(x + d, top, 0.083 * peek, 0.103 * peek, pal.helper.body);
                        }
                    }
                    let y = top - 0.15 * peek - 0.046 * beat(t, 1.18, 1.33, 1.62);
                    helper(
                        p,
                        pt(x, y),
                        0.34 * s * peek,
                        tuck,
                        beat(t, 1.36, 1.44, 1.56),
                    );
                }
            }
            Act::Phone => {
                let swipe = Self::swipe(t);
                let tap = Self::tap(t);
                let u = self.local_t();
                let show = self.share();
                let back = beat(u, 8.24, 8.46, 8.98);
                let flick =
                    swipe - back * 0.82 + beat(u, 6.57, 6.74, 7.04) + beat(u, 13.65, 13.81, 14.22);
                let x = 0.466 - 0.016 * tap + 0.017 * flick - 0.187 * show;
                let y = 0.209 - 0.031 * flick
                    + 0.022 * tap
                    + 0.181 * show
                    + 0.009 * (self.t * 2.4).sin();
                let angle = 0.105 + 0.14 * flick - 0.055 * tap - 0.19 * show + 0.32 * (1. - lift);
                let (sn, cs) = angle.sin_cos();
                let rotate = |a: f32, b: f32| vec2(a * cs - b * sn, a * sn + b * cs);
                let at = |a, b| pt(x, y) + rotate(a, b) * s;
                let touch = rotate(-0.177 + 0.041 * tap, 0.115 - 0.194 * flick - 0.056 * tap);
                hand(x + touch.x, y + touch.y);
                // Тонкая рамка и две крупные линзы различимы даже на значке 32 px.
                let shell = |w: f32, h: f32, radius: f32, col| {
                    let mut points = Vec::with_capacity(32);
                    for (i, (a, b)) in [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)]
                        .into_iter()
                        .enumerate()
                    {
                        for k in 0..8 {
                            let theta = (i as f32 + k as f32 / 7.) * std::f32::consts::FRAC_PI_2;
                            points.push(at(
                                a * (w * 0.5 - radius) + radius * theta.cos(),
                                b * (h * 0.5 - radius) + radius * theta.sin(),
                            ));
                        }
                    }
                    p.add(Shape::convex_polygon(points, col, Stroke::NONE));
                };
                shell(0.309, 0.586, 0.074, ink);
                shell(0.275, 0.552, 0.057, Color32::from_rgb(224, 236, 250));
                shell(0.254, 0.531, 0.047, Color32::from_rgb(156, 189, 225));
                // Контуры линз остаются круглыми и при экспорте без атласа egui.
                let disc = |cx: f32, cy: f32, radius: f32, color| {
                    let points = (0..24)
                        .map(|i| {
                            let (dy, dx) = (std::f32::consts::TAU * i as f32 / 24.).sin_cos();
                            at(cx + radius * dx, cy + radius * dy)
                        })
                        .collect();
                    p.add(Shape::convex_polygon(points, color, Stroke::NONE));
                };
                let detailed = s * p.pixels_per_point() >= 60.;
                for dy in [-0.194, -0.086] {
                    if detailed {
                        disc(-0.06, dy, 0.052, Color32::from_rgb(206, 225, 247));
                    }
                    disc(-0.06, dy, 0.043, ink);
                    if detailed {
                        disc(-0.06, dy, 0.026, Color32::from_rgb(48, 62, 99));
                        disc(-0.071, dy - 0.011, 0.009, Color32::from_rgb(176, 202, 255));
                    }
                }
                disc(0.036, -0.14, 0.019, milk);
                let hold = rotate(0.126, 0.145);
                hand(x + hold.x, y + hold.y);
                let heart = beat(t, 3.18, 3.41, 4.27);
                if heart > 0.02 {
                    paint_heart(
                        p,
                        pt(x + 0.01, -0.175 - 0.29 * smooth((t - 3.18) / 1.1)),
                        s * 0.14 * heart,
                    );
                }
            }
            Act::Movie => {
                let shock = Self::shock(t);
                let hop = beat(t, 2.1, 2.46, 2.83);
                let bucket = 0.072 * shock;
                // Стакан сначала прячется за корпусом, затем выходит сбоку в руке.
                let shift = vec2(
                    0.385 - 0.61 * out + 0.225 * lift,
                    -0.32 * (1. - out) + 0.085 * (1. - lift),
                );
                let at = |x, y| r.center() + (vec2(x, y) + shift) * s;
                let block = |x, y, w, h, col| {
                    p.rect_filled(Rect::from_center_size(at(x, y), vec2(w, h) * s), 2, col);
                };

                block(
                    -0.385,
                    0.398 - bucket,
                    0.28,
                    0.32,
                    Color32::from_rgb(235, 50, 76),
                );
                for x in [-0.447, -0.323] {
                    block(x, 0.398 - bucket, 0.05, 0.28, milk);
                }
                let corn = |x, y| {
                    p.circle_filled(at(x, y), s * 0.074, gold);
                    p.circle_filled(at(x - 0.01, y - 0.014), s * 0.052, milk);
                };
                for (x, y) in [(-0.48, 0.23), (-0.38, 0.194), (-0.29, 0.222)] {
                    corn(x, y - bucket);
                }
                // Рука тянется за новой порцией. На напряжённом месте замирает и отдёргивается.
                let elapsed = self.local_t();
                let reach = beat(elapsed, 0.34, 0.65, 1.9)
                    + beat(elapsed, 9.84, 10.22, 12.76)
                    + beat(elapsed, 15.72, 16.17, 17.92);
                let bite = beat(elapsed, 0.68, 1.17, 1.8)
                    + 0.47 * smooth((elapsed - 10.23) / 0.51) * smooth((12.33 - elapsed) / 0.22)
                    + beat(elapsed, 16.18, 16.93, 17.81);
                let hx = -0.504 + 0.334 * bite;
                let hy = 0.36 - 0.112 * reach - 0.081 * bite - bucket;
                if (0.63..1.18).contains(&elapsed)
                    || (10.2..12.14).contains(&elapsed)
                    || (16.16..16.93).contains(&elapsed)
                {
                    corn(hx + 0.088, hy - 0.012);
                }
                paint_hand(p, pal, at(hx, hy), s * 0.82, bg, 0.4, body);
                corn(-0.42 - 0.07 * hop, 0.146 - 0.55 * hop);
                laptop(0.064, false);
                let pull = smooth((phase - 0.88) / 0.12);
                let a = smooth((phase - 0.62) / 0.32) * 1.83;
                hand(
                    lerp(
                        lerp(0.5, 0.558 - 0.49 * a.cos(), smooth((phase - 0.46) / 0.16)),
                        0.53,
                        pull,
                    ),
                    lerp(0.445 - 0.12 * a.cos() - 0.32 * a.sin(), 0.414, pull),
                );
            }
            Act::Type => {
                laptop(0., true);
                let enter = beat(t, 3., 3.12, 3.34);
                for side in [-1., 1.] {
                    let rhythm = if self.local_t() < 3.18 {
                        22.
                    } else if self.local_t() < 6.36 {
                        32.
                    } else {
                        18.
                    };
                    let burst = if t < 1.55 {
                        beat(t, 0.24, 0.64, 1.6)
                    } else {
                        beat(t, 2.14, 2.56, 3.)
                    };
                    let lift = burst * (side * (t * rhythm).sin()).max(0.)
                        + if side > 0. {
                            beat(t, 2.82, 3., 3.12)
                        } else {
                            0.
                        };
                    hand(
                        lerp(
                            if side < 0. {
                                -0.399
                            } else {
                                lerp(
                                    0.44,
                                    0.52 - 0.49 * (smooth((phase - 0.62) / 0.32) * 1.83).cos(),
                                    smooth((phase - 0.46) / 0.16),
                                )
                            },
                            -0.12 + side * 0.137 + 0.018 * lift,
                            smooth((phase - 0.86) / 0.14),
                        ),
                        lerp(
                            if side < 0. {
                                0.43
                            } else {
                                let a = smooth((phase - 0.62) / 0.32) * 1.83;
                                0.445 - 0.12 * a.cos() - 0.312 * a.sin()
                            },
                            0.329 - 0.031 * side - 0.102 * lift + 0.037 * enter,
                            smooth((phase - 0.86) / 0.14),
                        ),
                    );
                }
            }
            Act::Read => {
                let u = smooth((t - 1.56) / 0.59);
                let lift = (std::f32::consts::PI * u).sin();
                let tip = pt(0.36 * (1. - 2. * u), 0.20 - 0.185 * lift);
                if lift > 0.01 {
                    p.add(Shape::convex_polygon(
                        vec![pt(0., 0.295), tip, tip + vec2(0., 0.23 * s), pt(0., 0.55)],
                        milk,
                        Stroke::NONE,
                    ));
                }
                for side in [-1., 1.] {
                    let outer = 0.405 * side;
                    let a = pt(0., 0.29);
                    let b = pt(outer, 0.19);
                    p.add(Shape::convex_polygon(
                        vec![a, b, pt(outer, 0.48), pt(0., 0.581)],
                        if side < 0. {
                            Color32::from_rgb(17, 92, 102)
                        } else {
                            Color32::from_rgb(21, 135, 139)
                        },
                        Stroke::new(s * 0.023, ink),
                    ));
                    line(a, b, 0.046, milk);
                }
                line(pt(-0.23, 0.245), pt(-0.23, 0.391), 0.068, gold);
                hand(-0.416, 0.394);
                hand(0.411 - 0.18 * lift, 0.399 - 0.2 * lift);
            }
            Act::Tea => {
                let sip = Self::sip(t);
                let x = 0.24 - 0.22 * sip;
                let y = 0.39 - 0.15 * sip;
                p.circle_stroke(pt(x + 0.17, y), s * 0.075, Stroke::new(s * 0.045, milk));
                block(x, y, 0.34, 0.27, ink);
                block(x, y, 0.31, 0.24, milk);
                block(x, y - 0.10, 0.24, 0.05, Color32::from_rgb(115, 60, 35));
                for j in [0., 0.5] {
                    let f = (t * 1.3 + j).fract();
                    let a = pt(
                        x + 0.065 + (t * 7. + j * 6.).sin() * 0.035,
                        y - 0.17 - 0.21 * f,
                    );
                    line(
                        a,
                        a - vec2(0.035, 0.075) * s,
                        0.035,
                        Color32::WHITE
                            .gamma_multiply((1. - f) * (1. - sip) * smooth((phase - 0.7) / 0.3)),
                    );
                }
                hand(x + 0.23, y + 0.025);
                hand(x - 0.15, y + 0.1);
            }
            Act::Ball => {
                let (x, h) = self.toss();
                let catch = self.catch() * 0.09;
                for side in [-1., 1.] {
                    let hold = (side * x).max(0.);
                    hand(side * 0.49, 0.33 + hold * (catch - 0.19 * smooth(h / 0.29)));
                }
                let c = pt(0.49 * x, 0.179 + catch - 0.78 * h);
                p.circle_filled(c, s * 0.114, ink);
                p.circle_filled(c, s * 0.09, gold);
                p.circle_filled(c - vec2(0.025, 0.03) * s, s * 0.027, milk);
            }
            Act::Clap => {
                let open = smooth(t / 0.37) * (1. - smooth((t - 0.53) / 0.13));
                let y = 0.344 + 0.06 * smooth((t - 0.61) * 18.) * (1. - smooth((t - 0.7) * 7.));
                block(0., y + 0.07, 0.69, 0.32, ink);
                line(pt(-0.31, y + 0.22), pt(0.31, y + 0.22), 0.027, silver);
                let edge = |u: f32| pt(-0.34 + u * 0.68, y - 0.085 - 0.17 * open * u);
                line(edge(0.), edge(1.), 0.106, ink);
                for j in 0..4 {
                    let a = 0.06 + j as f32 * 0.24;
                    line(edge(a), edge(a + 0.12), 0.074, milk);
                }
                let check = smooth((t - 0.68) / 0.21);
                if check > 0. {
                    let a = pt(-0.11, y + 0.06);
                    let b = pt(-0.03, y + 0.13);
                    line(a, a.lerp(b, (check * 3.).min(1.)), 0.055, gold);
                    if check > 0.33 {
                        line(
                            b,
                            b.lerp(pt(0.12, y - 0.005), (check - 0.33) / 0.67),
                            0.055,
                            gold,
                        );
                    }
                }
                hand(-0.36, y + 0.10);
                hand(0.37, y - 0.08 - 0.17 * open);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_scenes_are_skipped_in_preview_and_header() {
        let mut r = Routine::default();
        let mut prefs = crate::store::ScenePrefs::default();
        prefs.phone = false;
        prefs.movie = false;
        prefs.helper = false;
        r.configure(prefs);
        r.preview(0., true);
        assert_eq!(r.act, Some(Act::Type));
        assert!(!r.watching_together());
        assert!(!r.enabled(Act::Sweep) && !r.enabled(Act::Peek));
        prefs.code = false;
        prefs.clap = false;
        prefs.book = false;
        prefs.tea = false;
        prefs.ball = false;
        r.configure(prefs);
        assert_eq!(r.act, None);
        r.step(1., false, Some(1.), true, true, 4., 1, false, true);
        r.step(2., true, None, true, false, 4., 1, false, true);
        r.step(3., true, None, true, false, 4., 1, false, true);
        assert_eq!(r.act, None);
        prefs.helper = true;
        prefs.peek = false;
        r.configure(prefs);
        r.step(5., false, None, true, true, 4., 1, false, true);
        assert_eq!(r.act, Some(Act::Sweep));
    }

    #[test]
    fn scene_preferences_survive_reload_with_missing_fields_enabled() {
        let cfg: crate::store::Config = serde_json::from_str(
            r#"{"scenes":{"short":true,"share":false,"tuck":false}}"#
        ).unwrap();
        let saved = serde_json::to_string(&cfg).unwrap();
        let loaded: crate::store::Config = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.scenes, cfg.scenes);
        assert!(loaded.scenes.helper && loaded.scenes.movie);
        let mut r = Routine::default();
        r.configure(loaded.scenes);
        r.step(0., false, None, true, true, 4., 1, false, true);
        assert_eq!(r.act, Some(Act::Phone));
        assert_eq!(r.length, Act::Phone.duration());
        assert!(!r.watching_together());
        r.step(1., false, None, false, true, 4., 1, false, true);
        r.turn = 2;
        r.step(25., false, None, true, true, 4., 1, false, true);
        assert_eq!(r.act, Some(Act::Movie));
        assert_eq!(r.length, Act::Movie.duration());
    }

    #[test]
    fn distant_cursor_does_not_interrupt_activities() {
        let input = Inp {
            ptr: Some(pos2(850., 500.)),
            c: pos2(32., 32.),
            size: 38.,
            win: Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.)),
            hovered: false,
            down: false,
            clicked: false,
            focused: true,
            busy: false,
            seed: 1,
            now: 0.,
            ppp: 1.,
        };
        let dt = 1. / 60.;
        let mut st = State {
            mode: Mode::Watch,
            ..State::default()
        };
        st.animate(&input, dt, dt);
        assert!(st.peer_left > 0.);
        for act in [
            Act::Phone,
            Act::Movie,
            Act::Type,
            Act::Read,
            Act::Ball,
            Act::Clap,
            Act::Tea,
            Act::Peek,
            Act::Sweep,
        ] {
            st.activity.begin(act, 0.);
            st.peer_in = 0.;
            let mut closed = 0;
            for frame in 0..(act.duration() * 60.) as usize {
                st.activity.t = frame as f32 * dt;
                st.animate(&input, dt, dt);
                assert_eq!(st.peer_left, 0.);
                if frame > 15 {
                    assert!(st.pose.squint < 0.01 && st.pose.h > 0.99);
                }
                closed = if st.activity.lid_open() < 0.95 {
                    closed + 1
                } else {
                    0
                };
                assert!(closed <= 36, "{act:?}");
            }
        }
        st.activity.act = None;
        st.animate(&input, dt, dt);
        assert!(st.peer_left > 0.);
    }
    #[test]
    fn reactions_settle_and_respect_the_held_pose() {
        let mut r = Routine::default();
        for act in [
            Act::Phone,
            Act::Movie,
            Act::Type,
            Act::Tea,
            Act::Clap,
            Act::Peek,
            Act::Sweep,
            Act::Read,
            Act::Ball,
            Act::Blanket,
        ] {
            r.begin(act, 0.);
            let mut range = (0_f32, 0_f32);
            for frame in 0..=(act.duration().min(22.) * 60.) as usize {
                r.t = frame as f32 / 60.;
                let b = r.stretch();
                assert!(
                    b.abs() <= 0.15 && (0.0..=1.0).contains(&r.lid_open()),
                    "{act:?} {}",
                    r.t
                );
                range = (range.0.min(b), range.1.max(b));
            }
            if act == Act::Blanket {
                assert_eq!(range, (0., 0.));
            } else {
                assert!(range.0 < -0.01 && range.1 > 0.01, "{act:?}");
                r.t = r.length;
                assert_eq!(r.stretch(), 0.);
            }
        }
    }
    #[test]
    fn assistant_activities_are_reachable_and_finish() {
        let mut r = Routine::default();
        for n in 0..10 {
            r.preview(n as f64, true);
            if n == 8 {
                assert_eq!(r.act, Some(Act::Peek));
            }
        }
        assert_eq!(r.act, Some(Act::Sweep));
        r.preview(18., false);
        assert!(!r.playing());
        assert_eq!(Routine::sweep(3.).1, 1.);
        assert_eq!(Routine::sweep(6.).1, 0.);
        r.preview(19., true);
        assert_eq!(r.act, Some(Act::Phone));
    }
    #[test]
    fn border_stays_inside_body() {
        let body = (Rect::from_min_size(Pos2::ZERO, Vec2::splat(38.)), 10);
        let hand = |x, y| (Rect::from_center_size(pos2(x, y), vec2(6., 8.)), 2);
        assert!(hand_overlap(hand(42., 18.), body, 0.55).is_empty());
        assert!(hand_overlap(hand(-2., -3.), body, 0.55).is_empty());
        for h in [hand(37., 18.), hand(35., 34.), hand(18., 18.)] {
            let points = hand_overlap(h, body, 0.55);
            assert!(points.len() > 2);
            for p in points {
                let (l, r) = rounded_span(body, p.y);
                assert!(body.0.contains(p) && (l..=r).contains(&p.x));
            }
        }
    }
    #[test]
    fn hover_preserves_all_activity_clocks() {
        for act in [Act::Phone,Act::Movie,Act::Blanket,Act::Read,Act::Tea,Act::Ball,
            Act::Type,Act::Clap,Act::Peek,Act::Sweep] {
            let mut r=Routine::default();
            r.begin(act,1.);
            for n in 1..110 {
                let t=n as f64/60.;
                r.step(1.+t,act==Act::Type,None,true,false,0.,1,act==Act::Blanket,n%12==0);
                assert_eq!(r.act,Some(act));
                assert_eq!(r.start,1.);
                assert!((r.t-t as f32).abs()<0.001);
            }
        }
    }

    #[test]
    fn hover_neither_starts_nor_restarts_a_phone() {
        let mut r = Routine::default();
        r.step(0., false, None, true, true, 4., 1, false, false);
        assert!(!r.playing());
        r.begin(Act::Phone, 1.);
        for (now, may_start) in [(2.6, true), (2.9, false), (3.4, true), (3.7, false)] {
            r.step(now, false, None, true, false, 0., 1, false, may_start);
            assert_eq!(r.act, Some(Act::Phone));
            assert_eq!(r.start, 1.);
            assert_eq!(r.t, (now - 1.) as f32);
            assert_eq!(r.reach_phase(Act::Phone), 1.);
        }
        r.step(3.9, false, None, false, false, 0., 1, false, false);
        assert!(!r.playing(), "intentional interruption must still work");
    }

    #[test]
    fn props_start_and_finish_behind_body() {
        for act in [
            Act::Phone,
            Act::Movie,
            Act::Tea,
            Act::Type,
            Act::Ball,
            Act::Clap,
            Act::Read,
        ] {
            let mut r = Routine::default();
            r.begin(act, 0.);
            assert_eq!(r.reach_phase(act), 0.);
            r.t = act.duration() / 2.;
            assert_eq!(r.reach_phase(act), 1.);
            r.t = act.duration();
            assert_eq!(r.reach_phase(act), 0.);
        }
    }
    #[test]
    fn long_sessions_keep_props_and_repeat_gestures() {
        for (turn, act, min, max, period) in [
            (0, Act::Phone, 60., 300., 24.),
            (2, Act::Movie, 180., 600., 34.),
        ] {
            let mut r = Routine {
                turn,
                ..Default::default()
            };
            r.step(0., false, None, true, true, 4., 77, false, true);
            assert_eq!(r.act, Some(act));
            assert!((min..=max).contains(&r.length));
            let end = r.length;
            let mut previous = Vec2::ZERO;
            let mut changed = false;
            for tick in 0..(end * 10.) as usize {
                let t = tick as f32 / 10.;
                r.step(t as f64, false, None, true, true, t + 4., 77, false, true);
                assert_eq!(r.act, Some(act));
                if t > period && t < end - act.put_away() {
                    assert_eq!(r.reach_phase(act), 1.);
                    let gaze = r.expression(Vec2::ZERO).0;
                    changed |= (gaze - previous).length() > 0.01 && previous != Vec2::ZERO;
                    previous = gaze;
                }
            }
            assert!(changed);
            r.step(end as f64, false, None, true, true, end, 77, false, true);
            assert!(!r.playing());
        }
    }

    #[test]
    fn held_pointer_does_not_cut_a_long_phone_scene() {
        let mut r = Routine::default();
        r.begin(Act::Phone, 0.);
        r.length = 290.;
        for now in [201., 201.5, 202., 290.] {
            r.step(now, false, None, true, false, 0., 4, false, false);
            assert_eq!(r.playing(), now < 290.);
        }
    }
    #[test]
    fn phone_is_put_away_before_typing() {
        let mut r = Routine::default();
        for t in [4., 7., 7.7, 8.] {
            r.step(t, t >= 7., None, true, true, 4., 77, false, true);
            assert_eq!(r.act, Some(Act::Phone));
        }
        assert!((0.4..0.6).contains(&r.reach_phase(Act::Phone)));
        r.step(8.4, true, None, true, true, 4., 77, false, true);
        assert_eq!(r.act, Some(Act::Type));
        assert_eq!(r.t, 0.);
    }
    #[test]
    fn folding_laptop_has_no_long_spikes_after_tessellation() {
        let ctx = egui::Context::default();
        let pal = crate::w::palette("light");
        let rect = Rect::from_min_size(pos2(16., 11.), Vec2::splat(32.));
        for act in [Act::Type, Act::Movie] {
            let mut s = State::default();
            s.activity.begin(act, 0.);
            for step in 1..=30 {
                s.activity.t = act.reach() * step as f32 / 30.;
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    s.paint(ui.painter(), rect, rect.width(), &pal, false);
                });
                out.textures_delta.clear();
                let mut panels = 0;
                for shape in out.shapes {
                    let Shape::Path(path) = &shape.shape else { continue };
                    if path.fill != Color32::from_rgb(89, 101, 135)
                        && path.fill != Color32::from_rgb(183, 195, 222)
                    {
                        continue;
                    }
                    panels += 1;
                    let bounds = shape.shape.visual_bounding_rect().expand(2.);
                    for batch in ctx.tessellate(vec![shape], out.pixels_per_point) {
                        if let egui::epaint::Primitive::Mesh(mesh) = batch.primitive {
                            assert!(mesh.vertices.iter().all(|v| bounds.contains(v.pos)), "{act:?} {step}");
                        }
                    }
                }
                assert_eq!(panels, 2, "{act:?} {step}");
            }
        }
    }

    #[test]
    fn job_keeps_laptop_open_until_finished() {
        let mut r = Routine::default();
        for t in [0., 1., 25., 130., 601.] {
            r.step(t, true, None, true, true, 4., 77, false, true);
        }
        assert_eq!(r.act, Some(Act::Type));
        assert_eq!(r.start, 1.);
        assert_eq!(r.reach_phase(Act::Type), 1.);
        r.step(602., false, None, true, true, 602., 77, false, true);
        let close = Act::Type.put_away() as f64;
        r.step(602. + close * 0.5, false, None, true, true, 602., 77, false, true);
        assert!((r.reach_phase(Act::Type) - 0.5).abs() < 0.001);
        r.step(
            602. + close + 0.01,
            false,
            None,
            true,
            true,
            603.,
            77,
            false,
            true,
        );
        assert!(!r.playing());
    }
    #[test]
    fn lingering_phone_yields_to_interaction() {
        let mut a = Routine::default();
        a.step(4., false, None, true, true, 4., 5, false, true);
        a.step(17., false, None, true, true, 17., 5, false, true);
        assert_eq!(a.act, Some(Act::Phone));
        assert_eq!(a.amount(Act::Phone), 1.);
        a.step(17.1, false, None, false, true, 0., 5, false, true);
        assert_eq!(a.act, None);
        a.preview(18., true);
        assert_eq!(a.act, Some(Act::Movie));
        a.preview(37., false);
        assert!(a.playing());
        a.preview(39., false);
        assert!(!a.playing());
    }
    #[test]
    fn idle_cycle_and_interruption() {
        let mut r = Routine::default();
        for (i, act) in [
            Act::Phone,
            Act::Ball,
            Act::Movie,
            Act::Read,
            Act::Tea,
            Act::Peek,
            Act::Sweep,
        ]
        .into_iter()
        .enumerate()
        {
            let now = 20. * i as f64;
            r.step(now, false, None, true, true, 4., 1, false, true);
            assert_eq!(r.act, Some(act));
            r.step(now + 0.5, false, None, false, true, 4.5, 1, false, true);
            assert!(!r.playing());
        }
    }
    #[test]
    fn new_clip_interrupts_typing_once() {
        let mut r = Routine::default();
        r.step(0., true, None, true, false, 0., 0, false, true);
        r.step(1., true, None, true, false, 0., 0, false, true);
        assert_eq!(r.act, Some(Act::Type));
        r.step(2., false, Some(2.), true, false, 0., 0, false, true);
        assert_eq!(r.act, Some(Act::Type));
        r.step(2.4, false, Some(2.), true, false, 0., 0, false, true);
        assert!((0.2..0.5).contains(&r.reach_phase(Act::Type)));
        r.step(3., false, Some(2.), true, false, 0., 0, false, true);
        assert_eq!(r.act, Some(Act::Clap));
        r.step(5., false, Some(5.), true, false, 0., 0, false, true);
        assert_eq!(r.act, None);
        r.step(14., false, Some(14.), false, true, 0., 0, false, true);
        r.step(14.1, false, Some(14.), true, true, 0., 0, false, true);
        assert_eq!(r.act, None);
    }
    #[test]
    fn sleep_has_no_timeout_in_either_view() {
        let mut r = Routine::default();
        for _ in 0..8 {
            r.preview(0., true);
        }
        r.preview(3600., false);
        assert!(r.sleeping() && !r.playing());
        r.preview(3601., true);
        assert_eq!(r.act, Some(Act::Peek));
        r.step(3640., false, None, true, true, 39., 0, true, true);
        r.step(7200., false, None, true, true, 3599., 0, true, true);
        assert!(r.sleeping() && !r.playing());
    }
    #[test]
    fn blanket_settles_and_releases() {
        let mut r = Routine::default();
        r.step(40., false, None, true, true, 40., 0, true, true);
        assert!(r.playing());
        r.step(44., false, None, true, true, 44., 0, true, true);
        assert_eq!(r.act, Some(Act::Blanket));
        assert!(!r.playing());
        r.step(45., false, None, true, true, 0., 0, false, true);
        assert_eq!(r.act, None);
    }
}

#[test]
fn settings_preview_clicks_cycle_without_locking_context() {
    let ctx = egui::Context::default();
    let p = crate::w::palette("oled");
    let frame = |events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO,vec2(600.,120.))),
            events, ..Default::default()
        };
        let mut act = None;
        let mut output = ctx.run_ui(input, |ui| {
            super::preview(ui,&p);
            let id = ui.scope_id().with("fastik_settings_preview");
            act = ui.ctx().data_mut(|d| d.get_temp::<Routine>(id)).and_then(|a| a.act);
        });
        output.textures_delta.clear();
        let _ = ctx.tessellate(output.shapes,output.pixels_per_point);
        act
    };
    assert_eq!(frame(vec![]),None);
    for (n,expected) in [Act::Phone,Act::Movie,Act::Type,Act::Read,Act::Tea,Act::Ball,
        Act::Clap,Act::Blanket,Act::Peek,Act::Sweep,Act::Phone].into_iter().enumerate() {
        let pos = pos2([25.,150.,71.][n%3],32.);
        let button = |pressed| egui::Event::PointerButton {
            pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()
        };
        frame(vec![egui::Event::PointerMoved(pos),button(true)]);
        assert_eq!(frame(vec![button(false)]),Some(expected));
        assert_eq!(frame(vec![]),Some(expected));
    }
}
