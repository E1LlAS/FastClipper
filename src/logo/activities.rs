use super::*;
mod blanket;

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
            Self::Phone => 15.8,
            Self::Movie => 12.8,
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

// Keep the last rendered pose while an input or a preview click takes over.
// This contains no video frames and never holds the next interaction hostage.
pub(super) const RELEASE: f32 = 0.26;

#[derive(Clone, Copy)]
struct Departure {
    act: Act,
    t: f32,
    length: f32,
    variation: u32,
    at: f64,
    elapsed: f32,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Routine {
    prefs: crate::store::ScenePrefs,
    act: Option<Act>,
    departure: Option<Departure>,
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
    helper_gaze(p, c, size, vec2(look, 0.), blink, pal);
}

pub(super) fn helper_gaze(p: &Painter, c: Pos2, size: f32, gaze: Vec2, blink: f32, pal: &super::Pal) {
    let body = Rect::from_center_size(c, Vec2::splat(size));
    let radius = (size * 0.28).round() as u8;
    if !crate::w::paint_glass_mascot(p, pal, body, radius as f32) {
        moving_rect(p, body, radius, pal.helper.body);
    }
    // В шапке у напарника на глаз приходится всего 1–2 пикселя.
    // Независимое округление краёв превращало взгляд в чередование точек и щелей.
    let pixel = 1. / p.pixels_per_point();
    let dim = (vec2(0.13 + 0.07 * blink, 0.36 - 0.27 * blink) * size)
        .max(vec2(1.45, 1.05) * pixel);
    for x in [-0.12, 0.14] {
        moving_rect(
            p,
            Rect::from_center_size(c + (vec2(x, 0.) + gaze * 0.1) * size, dim),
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
        if self.departure.is_some_and(|d| !self.enabled(d.act)) {
            self.departure = None;
        }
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

    fn age_departure(&mut self, now: f64) {
        if let Some(old) = &mut self.departure {
            old.elapsed = (now - old.at) as f32;
            if !(0.0..RELEASE).contains(&old.elapsed) {
                self.departure = None;
            }
        }
    }

    fn retire(&mut self, now: f64) {
        let Some(act) = self.act.take() else { return };
        // Rapid clicks may replace a queued prop before it has appeared.
        if self.departure.is_none() && self.t > 0. && self.t < self.length {
            self.departure = Some(Departure {
                act, t: self.t, length: self.length, variation: self.variation,
                at: now, elapsed: 0.,
            });
        }
    }

    pub(super) fn settling(&self) -> bool { self.departure.is_some() }

    pub(super) fn clear_departure(&mut self) { self.departure = None; }

    pub(super) fn presentation(&self) -> (Self, f32) {
        let Some(d) = self.departure else { return (*self, 1.) };
        let remaining = 1. - smooth(d.elapsed / RELEASE);
        let mut old = *self;
        old.act = Some(d.act);
        old.t = d.t;
        old.length = d.length;
        old.variation = d.variation;
        (old, remaining)
    }

    pub(super) fn sleep_air(&self) -> Option<(f64, f32)> {
        if let Some(d) = self.departure {
            let k = 1. - smooth(d.elapsed / RELEASE);
            return (d.act == Act::Blanket).then_some((f64::from(d.t + d.elapsed), k));
        }
        self.sleeping().then_some((f64::from(self.t.max(0.)), 1.))
    }

    pub(super) fn preview_shut(&self) -> f32 {
        let (shown,k) = self.presentation();
        if shown.sleeping() { smooth(shown.t / 0.22) * k } else { 0. }
    }

    pub(super) fn preview(&mut self, now: f64, clicked: bool) {
        self.age_departure(now);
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
                self.retire(now);
                self.begin(act, now);
            }
        }
        self.t = ((now - self.start) as f32).max(0.);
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
        // The next scene's clock starts only when its first frame is visible.
        self.start = self.departure.map_or(now, |d| d.at + f64::from(RELEASE));
        self.t = 0.;
    }

    pub(super) fn fresh_clip(&self, now: f64, clip: Option<f64>) -> bool {
        self.prefs.clap
            && clip != self.seen
            && clip.is_some_and(|at| (0.0..1.0).contains(&(now - at)))
            && now >= self.next_clip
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
        self.age_departure(now);
        if busy != self.working {
            self.working = busy;
            self.job_at = now + 0.65;
        }
        let fresh = self.fresh_clip(now, clip);
        self.seen = clip;
        if !free {
            self.pending_clap = false;
            // После прерывания отсчитываем паузу от действия пользователя.
            if self.act.is_some() {
                self.next = self.next.min(now + 4.);
            }
            self.retire(now);
            return;
        }
        if asleep && !(busy && self.prefs.code && now >= self.job_at) {
            if self.act != Some(Act::Blanket) {
                if !may_start { return; }
                self.retire(now);
                self.begin(Act::Blanket, now);
            }
            self.t = if self.settling() { 0. } else { (now - self.start) as f32 };
            return;
        }
        if self.act == Some(Act::Blanket) {
            self.retire(now);
        }
        if self.act.is_some() {
            self.t = if self.settling() { 0. } else { (now - self.start) as f32 };
            if self.t >= self.length || self.t < 0. {
                self.act = None;
            }
        }
        if fresh && (may_start || self.act.is_some()) {
            self.pending_clap = true;
            self.next_clip = now + 8.;
            self.next = now + 9.;
        }
        let typing = self.prefs.code && busy && now >= self.job_at;
        if let Some(act) = self.act {
            // Сначала убрать текущий предмет, даже если его только начали доставать.
            if act != Act::Clap && (self.pending_clap || (typing && act != Act::Type)
                || (act == Act::Type && !busy && self.length.is_infinite())) {
                // An airborne ball must land before the hands lower. Otherwise
                // the return stroke changes sides as the ball passes the centre.
                let wait = if act == Act::Ball {
                    let t = self.elapsed();
                    Self::THROWS.iter().find_map(|&(at,flight,_)| {
                        (at <= t && t < at+flight).then_some(at+flight-t+0.1)
                    }).unwrap_or(0.)
                } else { 0. };
                let end = self.t + wait + act.put_away() * self.reach_phase(act);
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
                x if x < 17.55 => (x - 11.65).min(1.3),
                x if x < 20.53 => (x - 17.).min(1.3),
                _ => (t - 19.98).min(1.3),
            },
            Some(Act::Movie) if self.movie_surprise() => (t - 2.).max(0.),
            Some(Act::Movie) => 0.,
            Some(Act::Type) => {
                // Последнюю правку заканчиваем до открытия зелёного знака.
                (t - 7.41).max(0.)
            }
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
                const SECOND_TAP: f32 = 3140. / 1000.; // seconds
                0.072 * (spring(t - 0.76) + spring(t - 1.89))
                    - 0.061 * (spring(t - 2.93) + spring(t - SECOND_TAP))
                    + self.share() * (0.12 * spring(u - 7.7) + 0.083 * spring(u - 8.01))
            }
            Act::Movie => 0.17 * spring(t - 2.08) - 0.09 * spring(t - 2.5),
            Act::Type => -0.12 * spring(t - 3.06) + 0.053 * spring(t - 3.49),
            Act::Ball => -0.092 * Self::THROWS.iter()
                .map(|&(start, flight, _)| spring(t - start - flight)).sum::<f32>(),
            Act::Clap => -0.16 * spring(t - 0.63),
            Act::Read => 0.063 * spring(u - 12.02)
                + 0.035 * (spring(t - 1.81) + spring(t - 10.37)),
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
            Some(Act::Movie) => beat(self.action_time(), 2.09, 2.15, 2.23)
                + beat(t, 8.29, 8.36, 8.48) + beat(t, 14.2, 14.29, 14.42)
                + beat(t, 21.3, 21.36, 21.49) + beat(t, 28.7, 28.78, 28.91),
            Some(Act::Phone) => beat(t, 4.08, 4.15, 4.25) + beat(t, 10.1, 10.16, 10.27)
                + beat(t, 16.56, 16.65, 16.79),
            Some(Act::Type) => beat(t, 5.79, 5.86, 5.98),
            Some(Act::Tea) => beat(t, 2.1, 2.25, 2.7),
            Some(Act::Peek) => beat(t, 3.03, 3.09, 3.2),
            Some(Act::Sweep) => beat(t, 5.62, 5.72, 5.84),
            Some(Act::Ball) => beat(t, 3.45, 3.54, 3.66),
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
        // Короткое превью и так укладывается в один период. Не менять часы
        // при сокращении длинной сцены, когда пора убрать предмет.
        match act {
            Act::Phone | Act::Movie => {
                let period = if act == Act::Phone { 24. } else { 34. };
                let n = (t / period) as u32;
                let pause = if n == 0 {
                    0.
                } else {
                    h01(self.variation, n) * 2.4
                };
                (t % period - pause).max(0.)
            }
            Act::Type => t % 12.72,
            Act::Ball => {
                let last = (self.length - act.put_away() - act.reach()*0.79).max(0.);
                t.min(last)
            }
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
        // Здесь t отсчитывается от окончания замаха. К 6.78 малыш уже за спиной.
        let x = -0.65 * hold(0.28, 1.54) + 0.644 * hold(1.71, 2.95)
            - 0.598 * hold(3.08, 3.83) + 0.678 * hold(3.99, 6.58);
        let look = -hold(1.26, 2.32) + hold(2.68, 3.69) - hold(3.73, 4.61) + hold(4.65, 6.72);
        (x, look, Self::beat(t, 5.23, 5.55, 6.36))
    }

    fn peek_y(t: f32) -> f32 {
        0.055 - 0.29 * smooth((t - 1.43) / 0.51)
            + 0.38 * smooth((t - 2.79) / 0.48)
            - 0.31 * smooth((t - 3.63) / 0.57)
            + 0.054 * Self::beat(t, 5.22, 5.37, 5.81)
    }

    fn sweep(t: f32) -> (f32, f32) {
        let up = smooth((t - 1.08) / 0.39) * smooth((5.64 - t) / 0.43);
        let x = -0.661 * smooth(t / 0.61) + 1.226 * Self::sweep_progress(t);
        (x * smooth((7.14 - t) / 0.64), up)
    }

    fn sweep_progress(t: f32) -> f32 {
        smooth((t - 1.48) / 3.58)
    }

    // Рабочий ход ведёт пыль только вперёд. Назад щётка идёт над полом.
    fn brush(t: f32) -> (f32, f32) {
        let step = 5. * Self::sweep_progress(t);
        let f = step.fract();
        let (reach, back) = if (2.0..3.0).contains(&step) {
            // Середину дорожки проходим двумя короткими толчками.
            (
                2. + 0.54 * smooth(f / 0.24) + 0.46 * smooth((f - 0.41) / 0.27),
                0.48 * Self::beat(f, 0.24, 0.33, 0.45) + Self::beat(f, 0.68, 0.83, 1.),
            )
        } else {
            (step.floor() + smooth(f / 0.61), Self::beat(f, 0.61, 0.83, 1.))
        };
        // Пыль остаётся на месте, пока малыш подтягивает щётку к себе.
        (-0.388 + 0.244 * reach, back)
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
        // Телефон возвращается к лицу только после ответа малыша.
        smooth((u - 5.50) / 0.46) * smooth((10.86 - u) / 0.48)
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
    fn movie_surprise(&self) -> bool {
        let cycle = (self.elapsed() / 34.) as u32;
        cycle == 0 || h01(self.variation, cycle + 87) >= 0.68
    }

    // Подъём лапки, движение к лицу и размер зерна. В напряжённый момент
    // лапка замирает, а зерно начинает полёт из той же точки.
    fn popcorn(&self) -> (f32, f32, f32) {
        let u = self.local_t();
        if self.movie_surprise() && (2.43..4.64).contains(&u) {
            let reach = smooth((u - 2.43) / 0.39) * smooth((4.64 - u) / 0.50);
            let bite = 0.385 * smooth((u - 2.82) / 0.5) * smooth((4.36 - u) / 0.23);
            let held = if u < 4.13 { smooth((u - 2.75) / 0.11) } else { 0. };
            return (reach, bite, held);
        }
        for (start, duration) in [
            (0.32, 1.59), (2.48, 1.89), (7.64, 1.95), (14.37, 1.51),
            (22.36, 1.79), (29.16, 1.89),
        ] {
            let f = (u - start) / duration;
            if (0.0..1.0).contains(&f) {
                let reach = smooth(f / 0.22) * smooth((1. - f) / 0.28);
                let bite = smooth((f - 0.22) / 0.31) * smooth((0.93 - f) / 0.33);
                let held = smooth((f - 0.17) / 0.07) * smooth((0.60 - f) / 0.09);
                return (reach, bite, held);
            }
        }
        (0., 0., 0.)
    }

    fn popcorn_flight(t: f32) -> (f32, f32) {
        let u = ((t - 2.13) / 0.69).clamp(0., 1.);
        (u, 4. * u * (1. - u))
    }

    // Время отсчитывается от появления ноутбука. В двух паузах по 250 мс
    // обе ладони лежат на клавишах, взгляд поднимается к экрану.
    fn typing(u: f32) -> (f32, f32, f32) {
        let (start, end, rate) = if u < 3.83 {
            (0.19, 3.70, 18.5)
        } else if u < 7.83 {
            (3.95, 7.70, 22.8)
        } else {
            (7.95, 10.25, 16.8)
        };
        let dt = u - start;
        let scan = smooth(dt / (end - start)) * smooth((12.48 - u) / 0.92);
        let check = Self::beat(u, 3.52, 3.83, 4.15) + Self::beat(u, 7.48, 7.83, 8.13);
        let pulse = (dt * rate + 0.58 * (dt * 6.7).sin()).sin();
        let force = smooth(dt / 0.17) * smooth((end - u) / 0.13)
            * (1. - 0.89 * Self::beat(u, 1.29, 1.59, 2.02))
            * (1. - 0.79 * Self::beat(u, 5.24, 5.48, 5.89));
        (pulse * force, scan, check)
    }

    fn code_glow(t: f32) -> f32 {
        const GLOW_START: f32 = 3140. / 1000.; // seconds
        smooth((t - GLOW_START) / 0.13) * smooth((4.08 - t) / 0.32)
    }
    fn sip(t: f32) -> f32 {
        Self::beat(t, 0.56, 1.05, 1.56) * 0.63
            + smooth((t - 1.82) / 0.52) * smooth((3.57 - t) / 0.54)
    }
    fn clap_open(t: f32) -> f32 {
        smooth(t / 0.37) * (1. - smooth((t - 0.53) / 0.13))
    }

    fn tuck(t: f32) -> f32 {
        0.62 * smooth((t - 0.2) / 0.41) + 0.38 * smooth((t - 0.73) / 0.38)
    }

    // У страницы один ход от правого края к левому. Нумерация строк
    // не меняет фазу листания, даже если между кадрами прошло несколько строк.
    fn page_turn(t: f32) -> f32 {
        if t < 5. {
            smooth((t - 1.56) / 0.70)
        } else {
            // Вторая страница на 120 мс задерживается над корешком.
            let dt = t - 9.95;
            0.5 * smooth(dt / 0.375) + 0.5 * smooth((dt - 0.495) / 0.375)
        }
    }

    fn reading_gaze(t: f32) -> Vec2 {
        let line = |phase: f32, count: f32| {
            let n = phase.clamp(0., 1.) * count;
            let row = n.floor().min(count - 1.);
            let along = n - row;
            let back = if row < count - 1. { smooth((along - 0.84) / 0.16) } else { 0. };
            let x = -0.65 + 1.30 * smooth(along / 0.82) * (1. - back);
            vec2(x, 0.18 + 0.4 * (row + back) / (count - 1.))
        };
        match t {
            t if t < 1.56 => line(t / 1.56, 2.),
            t if (2.26..9.95).contains(&t) => {
                let reread = 0.39 * Self::beat(t, 5.63, 6.14, 7.36);
                line((t - 2.26 - reread) / 7.69, 7.)
            }
            t if t >= 10.82 => line((t - 10.82) / 2.46, 3.),
            _ => {
                let u = Self::page_turn(t);
                vec2(0.65 - 1.3 * u, 0.58 - 0.40 * u - 0.51 * (std::f32::consts::PI * u).sin())
            }
        }
    }

    // Запуск, время полёта, сторона ладони. Высота пропорциональна квадрату
    // времени полёта, поэтому мяч падает с одним и тем же ускорением.
    const BALL_X: f32 = 0.578;
    const THROWS: [(f32, f32, f32); 3] = [
        (0.36, 0.84, -1.),
        (1.46, 0.92, 1.),
        (2.60, 0.85, -1.),
    ];

    fn toss(&self) -> (f32, f32) {
        let t = self.local_t();
        for (start, flight, side) in Self::THROWS {
            if t < start {
                return (side, 0.);
            }
            let dt = t - start;
            if dt < flight {
                let h = 4. * dt * (flight - dt) / (0.92 * 0.92);
                return (side * (1. - 2. * dt / flight), h);
            }
        }
        (1., 0.)
    }
    fn catch(&self) -> f32 {
        let t = self.local_t();
        Self::THROWS.iter()
            .map(|&(start, flight, _)| {
                let dt = t - start - flight;
                Self::beat(dt, 0., 0.085, 0.215)
            })
            .sum()
    }
    pub(super) fn lift(&self) -> f32 {
        match self.act {
            Some(Act::Clap) => (0.158 + 0.045 * Self::clap_open(self.local_t())) * self.amount(Act::Clap),
            Some(Act::Phone) => (0.03 + 0.163 * self.share()) * self.amount(Act::Phone),
            Some(Act::Read) => {
                let turn = Self::page_turn(self.action_time());
                (0.137 + 0.025 * (std::f32::consts::PI * turn).sin()) * self.amount(Act::Read)
            }
            Some(Act::Type) => 0.174 * self.amount(Act::Type),
            Some(a @ (Act::Movie | Act::Tea)) => 0.137 * self.amount(a),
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
            Act::Type => {
                let (_, _, check) = Self::typing(self.local_t());
                (
                    0.025 * check,
                    0.032 * check + 0.041 * beat(t, 1.48, 2., 2.52)
                        + 0.055 * beat(t, 3., 3.12, 3.33) - 0.035 * beat(t, 3.33, 3.55, 3.98),
                )
            }
            Act::Clap => (0., 0.032 * beat(t, 0.59, 0.69, 0.94)),
            Act::Ball => {
                let (x, h) = self.toss();
                (x * (0.054 - 0.034 * smooth(h / 0.3)), 0.032 * self.catch() - 0.018 * h)
            }
            Act::Read => (
                0.037 * (beat(t, 1.25, 1.6, 2.14) + beat(t, 9.61, 10.07, 10.65)),
                0.028 * beat(t, 2.1, 2.55, 3.7),
            ),
            Act::Tea => (
                -0.055 * beat(t, 1., 1.16, 1.67),
                -0.04 * Self::sip(t) + 0.035 * beat(t, 3.12, 3.54, 4.),
            ),
            Act::Peek => {
                let (_, look, caught) = Self::peek(t);
                (0.037 * look, 0.035 * caught)
            }
            Act::Sweep => {
                let (_, up) = Self::sweep(t);
                let clearance = smooth((t - 2.36) / 0.72) * smooth((4.38 - t) / 0.7);
                (0., -0.238 * up - 0.073 * clearance + 0.024 * beat(t, 5.49, 5.68, 5.92))
            }
            Act::Blanket => (0., 0.),
        };
        let nod = match act {
            Act::Read => 0.073 * beat(self.local_t(), 10.97, 11.87, 12.18),
            Act::Phone => 0.039 * beat(self.local_t(), 13.4, 13.95, 14.4),
            Act::Movie => 0.031 * beat(self.local_t(), 8.52, 9.42, 10.36),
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
        let dip = if matches!(act, Act::Blanket | Act::Peek | Act::Sweep) {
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
                0.31 * Self::code_glow(t),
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
                (x * (1. - 0.39 * smooth(h / 0.25)), 0.32 - 0.92 * h, smooth((t - 3.58) * 6.))
            }
            Act::Peek => {
                let (_, look, caught) = Self::peek(t);
                (look, 2.7 * Self::peek_y((t - 0.45).max(0.)) * look.abs(), caught)
            }
            Act::Sweep => (Self::sweep(t).0 * 1.5, 1., Self::beat(t, 5.5, 6.1, 6.76)),
            Act::Blanket => (0., -0.55, 0.),
            Act::Movie => {
                let u = self.local_t();
                let (reach, bite, _) = self.popcorn();
                let (_, hop) = Self::popcorn_flight(t);
                let track = smooth((t - 2.08) / 0.19) * smooth((3.12 - t) / 0.29);
                let screen = 0.44 + 0.34 * Self::beat(u, 6.32, 6.72, 7.71)
                    - 0.67 * Self::beat(u, 10.22, 10.91, 13.95)
                    + 0.41 * Self::beat(u, 16.57, 17.2, 18.77)
                    - 0.55 * Self::beat(u, 25.55, 26.42, 27.87);
                let focus = if self.movie_surprise() {
                    smooth((u - 2.71) / 0.36) * smooth((4.77 - u) / 0.28)
                } else {
                    0.
                };
                let look = screen - 0.92 * reach * (1. - bite) * (1. - focus);
                (
                    lerp(look, -0.88, track),
                    0.42 - 1.43 * hop + 0.38 * Self::beat(t, 2.61, 2.83, 3.08),
                    Self::beat(t, 2.94, 3.24, 4.11) + 0.86 * Self::beat(u, 8.70, 9.21, 9.96),
                )
            }
            Act::Phone => (
                0.69 - 0.29 * self.share(),
                0.49 - 0.78 * Self::swipe(t + 0.075)
                    - 0.44 * Self::beat(self.local_t(), 6.46, 6.66, 7.12)
                    + 0.28 * Self::beat(self.local_t(), 8.13, 8.34, 8.92)
                    - 0.9 * Self::beat(t, 3.26, 3.67, 4.29),
                Self::beat(t, 3.42, 3.8, 4.48),
            ),
            Act::Read => {
                let gaze = Self::reading_gaze(t);
                (gaze.x, gaze.y, Self::beat(t, 6.27, 6.79, 7.45))
            }
            Act::Tea => (
                0.6 * (1. - Self::sip(t)),
                0.24,
                Self::beat(t, 2.27, 2.8, 3.64),
            ),
            Act::Type => {
                let u = self.local_t();
                let (_, scan, check) = Self::typing(u);
                let look = lerp(-0.26 + 0.68 * scan, 0.87, check);
                (look, 0.52 - 0.55 * check, 0.7 * Self::code_glow(t))
            }
            Act::Clap => (0., 0.15, smooth((t - 0.66) * 8.)),
        };
        if act == Act::Phone && self.watching_together() {
            let u = self.local_t();
            let left = |start: f32| smooth((u - start) / 0.1) * smooth((start + 0.54 - u) / 0.14);
            let noticed = left(2.22);
            x = lerp(x, -0.98, noticed);
            y = lerp(y, -0.41, noticed);
            let glance = left(5.69) + smooth((u - 9.03) / 0.25) * smooth((10.54 - u) / 0.36);
            x = lerp(x, 0.98, glance);
            y = lerp(y + 0.12 * self.share(), -0.54, glance);
            smile = Self::beat(u, 7.55, 7.88, 8.45) + Self::beat(u, 10.21, 10.68, 11.37);
        }
        let dir = match act {
            Act::Ball => self.toss().0.signum(),
            Act::Phone | Act::Tea => 1.,
            _ => 0.,
        };
        let look = if matches!(act, Act::Blanket | Act::Peek | Act::Sweep) {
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
        let helper = |p: &Painter, c, size, gaze, blink| helper_gaze(p, c, size, gaze, blink, pal);
        let behind = body.is_none();
        let Some(act) = self.act else {
            return;
        };
        if act == Act::Blanket {
            if !behind { self.blanket(p, r, s, pal); }
            return;
        }
        let phase = self.reach_phase(act);
        if matches!(act, Act::Sweep | Act::Peek) {
            if behind {
                let t = self.local_t();
                let at = |x, y| r.center() + vec2(x, y) * s;
                let beat = Self::beat;
                let visible = self.amount(act);
                if act == Act::Peek {
                    let (x, _, _) = Self::peek(t);
                    let y = Self::peek_y(t);
                    helper(
                        p,
                        at(x * visible, y * visible),
                        0.346 * s,
                        vec2(-x.signum(), -2.35 * y),
                        beat(t, 1.15, 1.21, 1.32) + beat(t, 5.23, 5.35, 5.47),
                    );
                } else {
                    let (x, up) = Self::sweep(t);
                    let x = x * visible;
                    let floor = smooth(t / 0.69) * smooth((7.11 - t) / 0.64) * visible;
                    let (front, retract) = Self::brush(t);
                    let y = 0.13 + 0.337 * floor;
                    // При нажатии ворс гнётся назад, концы остаются на полу.
                    // Скорость берём за те же 45 мс при любой частоте кадров.
                    let press = smooth((front - Self::brush(t - 0.045).0) / 0.038);
                    let bristle = at(
                        lerp(0.18, front - 0.09 * retract, floor),
                        y + 0.125 + 0.016 * press - 0.086 * retract,
                    );
                    let (head, tuft, crumb) = if pal.dark {
                        (Color32::from_rgb(95, 226, 205), Color32::from_rgb(38, 178, 169),
                         Color32::from_rgb(245, 196, 118))
                    } else {
                        (Color32::from_rgb(24, 153, 143), Color32::from_rgb(13, 91, 105),
                         Color32::from_rgb(138, 82, 35))
                    };
                    // У каждой крошки свой проход. На 32 px перед щёткой
                    // остаётся больше пикселя просвета даже у самой крупной.
                    for (spot, end, size) in [
                        (-0.146, 0.048, 0.041), (0.142, 0.424, 0.034), (0.566, 0.938, 0.039),
                    ] {
                        let trail = (front + 0.194).max(spot);
                        let dust = up * visible * smooth((end - trail) / 0.115);
                        if dust > 0.02 {
                            let roll = beat(trail - spot, 0., 0.048, 0.129);
                            p.circle_filled(
                                at(trail, 0.711 - size - 0.049 * roll),
                                s * size * dust,
                                crumb,
                            );
                        }
                    }
                    let grip = at(x + 0.111, y - 0.237 - 0.046 * retract);
                    for i in [-1., 0., 1.] {
                        let root = bristle + vec2(i * 0.071, 0.025) * s;
                        let tip = bristle + vec2(
                            i * 0.081 - 0.038 * press + 0.016 * retract,
                            0.094 - 0.016 * press,
                        ) * s;
                        p.line_segment(
                            [root, tip],
                            Stroke::new(s * 0.05, tuft),
                        );
                    }
                    moving_rect(
                        p,
                        Rect::from_center_size(bristle, vec2(0.224, 0.08) * s),
                        1,
                        head,
                    );
                    let glance = beat(t, 5.26, 5.94, 6.43);
                    helper(
                        p,
                        at(x + 0.019 * retract, y),
                        0.336 * s,
                        vec2(0.76 - 1.57 * glance, 0.50 - 1.32 * glance),
                        beat(t, 5.44, 5.53, 5.72),
                    );
                    // Древко проходит перед корпусом и под ладонью, не теряясь за щекой.
                    let wood = if pal.dark {
                        Color32::from_rgb(190, 135, 85)
                    } else {
                        Color32::from_rgb(112, 67, 38)
                    };
                    p.line_segment([grip, bristle], Stroke::new(s * 0.058, wood));
                    let hand = Rect::from_center_size(grip.lerp(bristle, 0.48), vec2(0.09, 0.105) * s);
                    if !super::glass_hand(p, pal, hand, 2, false) {
                        moving_rect(p, hand, 2, pal.helper.body);
                    }
                }
            }
            return;
        }
        // Малыш подсматривает за телефоном с двух сторон. Корпус скрывает его путь.
        if behind && act == Act::Phone {
            let u = self.local_t();

            let a = Self::beat(u, 1.4, 1.87, 3.8);
            let b = smooth((u - 5.37) / 0.46) * smooth((10.64 - u) / 0.46);
            let answer = Self::beat(u, 9.24, 9.64, 10.36);
            let x = (0.622 * b - 0.637 * a) * phase;
            if x.abs() > 0.27 && self.watching_together() {
                helper(
                    p,
                    r.center()
                        + vec2(
                            x,
                            -0.23 + 0.133 * b - 0.052 * Self::laugh(u - 0.12),
                        ) * s,
                    (0.33 + 0.041 * b) * s,
                    vec2(-x.signum(), 0.31 + 0.56 * b - 1.42 * answer),
                    Self::beat(u, 2.4, 2.47, 2.56)
                        + Self::beat(u, 7.73, 7.94, 8.22)
                        + Self::beat(u, 9.42, 9.54, 9.68),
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
            // Clear the round flank before moving the angled phone in front.
            let distance = if act == Act::Phone { 0.625 } else { 0.54 };
            vec2(side * (0.08 + distance * out), 0.125)
        } else {
            vec2(0., 0.13 + 0.47 * out)
        };
        let offset = match act {
            Act::Phone => at_edge - vec2(0.466, 0.209),
            Act::Tea => at_edge - vec2(0.24, 0.39),
            Act::Ball => at_edge - vec2(Self::BALL_X * self.toss().0, 0.137),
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
        let book_dip = if act == Act::Read {
            0.063 * (std::f32::consts::PI * Self::page_turn(t)).sin().max(0.)
        } else {
            0.
        };
        let pt = |x: f32, y: f32| {
            let y = match act {
                Act::Clap => lerp(y, 0.343 + (y - 0.343) * 0.22, folded),
                Act::Read => lerp(y + book_dip, 0.395 + (y - 0.395) * 0.2, folded),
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
            p.rect_filled(bounds, 2, col);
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
            // The layer handoff changes only occlusion. Approach the front
            // tint before reaching the edge and keep the same paw silhouette.
            let bg = if behind {
                mix(bg, Color32::WHITE, 0.18 * smooth((phase - 0.16) / 0.28))
            } else { bg };
            if matches!(act, Act::Phone | Act::Type) {
                let (dim, fill) = if act == Act::Type {
                    (vec2(0.177, 0.207), mix(bg, Color32::WHITE, 0.12))
                } else {
                    (vec2(0.145, 0.177), bg)
                };
                let radius = (s * 0.055).round().max(2.) as u8;
                hand_fill(p, pal, Rect::from_center_size(c, dim * s), radius, fill, body, s);
            } else {
                paint_hand(p, pal, c, s * 0.82, bg, x.abs(), body);
            }
        };
        let beat = Self::beat;
        let silver = Color32::from_rgb(183, 195, 222);
        let lid_tip = |open: f32| {
            let (sn, cs) = (open * 1.83).sin_cos();
            vec2(-0.521 * cs, -0.121 * cs - 0.36 * sn)
        };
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
            let extension = lid_tip(open);
            let tip = at(0.095 + extension.x, 0.565 + extension.y) - hinge;
            let a = hinge + tip;
            let b = end + tip;

            plate([hinge, a, b, end], Color32::from_rgb(89, 101, 135));
            line(a, b, 0.038, silver);
            line(a, hinge, 0.049, silver);
            if !coding && open > 0.35 {
                line(end, b, 0.032, silver.gamma_multiply(smooth((open - 0.35) / 0.36)));
            }
            line(hinge, end, 0.034, ink);
            p.circle_filled(hinge, s * 0.032, silver);
            if coding && open > 0.55 {
                let mark = |x: f32, y: f32| {
                    hinge + (end - hinge) * (0.5 + x / 0.4) + tip * (0.5 - y / 0.38)
                };
                let compact = s * p.pixels_per_point() < 45.;
                let glow = Self::code_glow(t);
                let code = mix(milk, Color32::from_rgb(114, 255, 194), glow);
                for d in [-1., 1.] {
                    for v in [-0.065, 0.065] {
                        line(mark(d * 0.141, 0.), mark(d * if compact { 0.046 } else { 0.074 }, v), 0.037, code);
                    }
                }
                if !compact {
                    line(mark(0.015, -0.079), mark(-0.015, 0.079), 0.033, code);
                }
            }
        };
        match act {
            Act::Peek | Act::Sweep | Act::Blanket => return,
            Act::Phone => {
                let swipe = Self::swipe(t);
                let tap = Self::tap(t);
                let u = self.local_t();
                let show = self.share();
                let back = beat(u, 8.24, 8.46, 8.98);
                let flick =
                    swipe - back * 0.82 + beat(u, 6.57, 6.74, 7.04) + beat(u, 13.65, 13.81, 14.22);
                let x = 0.466 + (-0.016 * tap + 0.017 * flick - 0.187 * show) * lift;
                let y = 0.209 - 0.031 * flick
                    + 0.022 * tap
                    + 0.181 * show
                    + 0.009 * (self.t * 2.4).sin();
                let angle = 0.105 + (0.14 * flick - 0.055 * tap - 0.19 * show) * lift + 0.09 * (1. - lift);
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
                let (center, heart) = if self.watching_together() {
                    // Ответ появляется над малышом и летит к Фастику независимо от телефона.
                    let pop = beat(u, 9.61, 10.01, 10.91) * smooth((phase - 0.65) / 0.35);
                    let pos = vec2(
                        0.645 - 0.298 * smooth((u - 10.02) / 0.82),
                        -0.445 - 0.211 * smooth((u - 9.61) / 1.03) - 0.028 * pop,
                    );
                    (r.center() + pos * s, 0.122 * pop)
                } else {
                    (
                        pt(x + 0.01, -0.175 - 0.29 * smooth((t - 3.18) / 1.1)),
                        0.14 * beat(t, 3.18, 3.41, 4.27),
                    )
                };
                if heart > 0.004 {
                    let mut painter = p.clone();
                    painter.multiply_opacity(smooth(heart / 0.05));
                    paint_heart(&painter, center, s * heart);
                }
            }
            Act::Movie => {
                let shock = Self::shock(t);
                let (flight, hop) = Self::popcorn_flight(t);
                let bucket = 0.072 * shock - 0.026 * beat(t, 2.82, 2.89, 3.04);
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
                let corn = |x, y, amount: f32| {
                    if amount > 0.02 {
                        p.circle_filled(at(x, y), s * 0.074 * amount, gold);
                        p.circle_filled(at(x - 0.01 * amount, y - 0.014 * amount), s * 0.052 * amount, milk);
                    }
                };
                for (x, y) in [(-0.48, 0.23), (-0.38, 0.194), (-0.29, 0.222)] {
                    corn(x, y - bucket, 1.);
                }
                let (reach, bite, held) = self.popcorn();
                let palm = |a, b| vec2(-0.504 + 0.342 * b, 0.36 - 0.106 * a - 0.051 * b);
                let kernel_offset = vec2(0.086, -0.012);
                let glove = palm(reach, bite);
                if (2.13..3.07).contains(&t) {
                    let from = palm(1., 0.385) + kernel_offset;
                    let fall = smooth((t - 2.82) / 0.25);
                    corn(
                        lerp(from.x, -0.421, flight) - 0.119 * hop,
                        lerp(from.y, 0.146, flight) - 0.55 * hop - bucket + 0.057 * fall,
                        1. - fall,
                    );
                } else {
                    corn(glove.x + kernel_offset.x, glove.y + kernel_offset.y - bucket, held);
                }
                paint_hand(p, pal, at(glove.x, glove.y - bucket), s * 0.82, bg, 0.4, body);
                laptop(0.064, false);
                // Лапка скользит вдоль внешнего ребра к нижнему углу крышки.
                // В покое её край на 32 px перекрывает рамку примерно на пиксель.
                let open = smooth((phase - 0.62) / 0.32);
                let settle = smooth((phase - 0.84) / 0.15);
                let along = smooth((phase - 0.46) / 0.16) * (1. - 0.84 * settle);
                let grip = vec2(0.494 + 0.064, 0.445) + lid_tip(open) * along;
                hand(grip.x + 0.039 * settle, grip.y + 0.016 * settle);
            }
            Act::Type => {
                laptop(0., true);
                let enter = beat(t, 3., 3.12, 3.34);
                let (pulse, scan, check) = Self::typing(self.local_t());
                for side in [-1., 1.] {
                    let lift = (side * pulse).max(0.)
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
                            -0.12 + side * (0.146 - 0.027 * lift) + 0.082 * (scan - 0.5) * (1. - check),
                            smooth((phase - 0.86) / 0.14),
                        ),
                        lerp(
                            if side < 0. {
                                0.43
                            } else {
                                let a = smooth((phase - 0.62) / 0.32) * 1.83;
                                0.445 - 0.12 * a.cos() - 0.312 * a.sin()
                            },
                            0.358 - 0.022 * side - 0.134 * lift + 0.037 * enter,
                            smooth((phase - 0.86) / 0.14),
                        ),
                    );
                }
            }
            Act::Read => {
                let u = Self::page_turn(t);
                let lift = (std::f32::consts::PI * u).sin().max(0.);
                // Лист изгибается у корешка. В профиль остаётся светлая кромка.
                if lift > 0.01 {
                    let spine = pt(0., 0.284);
                    let tip = pt(0.38 * (1. - 2. * u), 0.198 - 0.143 * lift);
                    let bend = tip + vec2(0.155 * lift, 0.075 * lift) * s;
                    // При переходе через вертикаль два ребра почти параллельны.
                    // Явная сетка исключает выброс вершины при сглаживании острого угла.
                    let mut page = egui::epaint::Mesh::default();
                    for point in [spine, tip, bend, pt(0., 0.55)] {
                        page.colored_vertex(point, milk);
                    }
                    page.add_triangle(0, 1, 2);
                    page.add_triangle(0, 2, 3);
                    page.add_triangle(0, 1, 3);
                    p.add(Shape::mesh(page));
                    line(spine, tip, 0.042, milk);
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
                let reach = Self::beat(t, 1.29, 1.58, 2.23) + Self::beat(t, 9.68, 9.97, 10.67);
                hand(0.411 - 0.19 * lift, 0.399 - 0.174 * reach - 0.091 * lift);
            }
            Act::Tea => {
                let sip = Self::sip(t);
                let x = 0.24 - 0.22 * sip;
                let y = 0.39 - 0.15 * sip - 0.0625 * beat(t, 0.56, 1.05, 1.56);
                // Наклон чашки и обеих лапок общий, уровень чая почти горизонтален.
                let (sn, cs) = (-0.245 * sip).sin_cos();
                let rotate = |a: f32, b: f32| vec2(a * cs - b * sn, a * sn + b * cs);
                let at = |a, b| pt(x, y) + rotate(a, b) * s;
                let handle = at(0.185, -0.024);
                p.circle_stroke(handle, s * 0.081, Stroke::new(s * 0.083, ink));
                p.circle_stroke(handle, s * 0.081, Stroke::new(s * 0.046, milk));
                let cup = [
                    (-0.17, -0.13), (0.17, -0.13), (0.152, 0.065), (0.12, 0.119),
                    (0.08, 0.137), (-0.08, 0.137), (-0.12, 0.119), (-0.152, 0.065),
                ];
                p.add(Shape::convex_polygon(
                    cup.into_iter().map(|(a, b)| at(a, b)).collect(),
                    milk,
                    Stroke::new(s * 0.027, ink),
                ));
                line(at(-0.12, -0.10), at(0.12, -0.10 + 0.036 * sip), 0.044, Color32::from_rgb(115, 60, 35));
                let steam = smooth((0.31 - sip) / 0.31) * smooth((phase - 0.7) / 0.3);
                if steam > 0.01 {
                    for j in [0., 0.5] {
                        let f = (t * 0.85 + j).fract();
                        // Пар сносит к ручке. При подъёме кружки он тает до встречи с глазом.
                        let a = at(0.088 + 0.071 * f, -0.166 - 0.235 * f);
                        let b = a + vec2(0.045, -0.066) * s;
                        let c = b + vec2(-0.034, -0.058) * s;
                        let fade = smooth(f / 0.21) * smooth((1. - f) / 0.54);
                        let color = Color32::WHITE.gamma_multiply(steam * fade * 0.92);
                        line(a, b, 0.051, color);
                        line(b, c, 0.044, color);
                    }
                }
                for (a, b) in [(0.221, 0.071), (-0.15, 0.09)] {
                    let palm = rotate(a, b);
                    hand(x + palm.x, y + palm.y);
                }
            }
            Act::Ball => {
                let (x, h) = self.toss();
                let catch = self.catch() * 0.091 + 0.06 * beat(t, 0.15, 0.27, Self::THROWS[0].0);
                for side in [-1., 1.] {
                    let follow = Self::THROWS.iter()
                        .filter(|&&(_, _, d)| d == side)
                        .map(|&(start, _, _)| beat(t - start, 0., 0.095, 0.34))
                        .sum::<f32>();
                    let hold = (side * x).max(0.);
                    hand(side * (Self::BALL_X - 0.042 * follow), 0.288 + hold * catch - 0.122 * follow);
                }
                let c = pt(Self::BALL_X * x, 0.137 + catch - 0.82 * h);
                p.circle_filled(c, s * 0.114, gold);
                p.circle_filled(c - vec2(0.025, 0.03) * s, s * 0.027, milk);
            }
            Act::Clap => {
                let open = Self::clap_open(t);
                let y = 0.344 + 0.06 * smooth((t - 0.61) * 18.) * (1. - smooth((t - 0.7) * 7.));
                block(0., y + 0.07, 0.69, 0.32, ink);
                line(pt(-0.31, y + 0.22), pt(0.31, y + 0.22), 0.031, silver);
                // Верхняя планка поворачивается вокруг шарнира, ладонь держит её конец.
                let (sn, cs) = (open * 0.395).sin_cos();
                let edge = |u: f32, v: f32| {
                    pt(-0.32 + u * cs + v * sn, y - 0.085 - u * sn + v * cs)
                };
                line(edge(0., 0.), edge(0.65, 0.), 0.116, ink);
                for j in 0..3 {
                    let a = 0.095 + j as f32 * 0.19;
                    line(edge(a, 0.028), edge(a + 0.077, -0.028), 0.064, milk);
                }
                p.circle_filled(edge(0., 0.), s * 0.04, silver);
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
                hand(-0.32 + 0.69 * cs, y - 0.085 - 0.69 * sn);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_timing_and_eye_contact_follow_props() {
        assert_eq!(Act::Phone.duration(), 15.8);
        let mut r = Routine::default();
        r.begin(Act::Movie, 0.);
        r.t = 5.635;
        assert!(Routine::popcorn_flight(r.action_time()).1 > 0.99);
        let top = r.expression(Vec2::ZERO).0;
        r.t = 5.99;
        let bottom = r.expression(Vec2::ZERO).0;
        assert!(top.x < -0.7 && top.y < -0.7 && bottom.x < -0.7 && bottom.y > 0.65);
        r.begin(Act::Type, 0.);
        for at in [5., 9.] {
            for tick in -7..=7 {
                r.t = at + tick as f32 / 60.;
                assert_eq!(Routine::typing(r.local_t()).0, 0.);
            }
            r.t = at;
            assert!(r.expression(Vec2::ZERO).0.x > 0.8);
        }
        for frame in 0..=24 {
            r.t = 11.90 + frame as f32 / 60.;
            assert_eq!(Routine::code_glow(r.action_time()), 1.);
            assert_eq!(r.reach_phase(Act::Type), 1.);
        }
        for t in [10.33, 10.385, 10.44] {
            assert_eq!(Routine::page_turn(t), 0.5);
        }
        r.begin(Act::Sweep, 0.);
        r.t = 4.;
        let under = r.pose_offset().y;
        r.t = 2.8;
        let clearance = 32. * (r.pose_offset().y - under);
        assert!((2.0..3.0).contains(&clearance));
    }

    #[test]
    fn catches_and_throws_share_the_same_clock_and_gravity() {
        let mut r = Routine::default();
        r.begin(Act::Ball, 0.);
        for (start, flight, hand) in Routine::THROWS {
            r.t = start + Act::Ball.put_away();
            let (x, y) = r.toss();
            assert!((x - hand).abs() < 0.001 && y.abs() < 0.001);
            r.t += flight * 0.5;
            let (x, y) = r.toss();
            assert!(x.abs() < 0.001 && (y / flight.powi(2) - 1. / 0.92_f32.powi(2)).abs() < 0.001);
            assert_eq!(r.catch(), 0.);
            r.t += flight * 0.5;
            let (x, y) = r.toss();
            assert!((x + hand).abs() < 0.001 && y.abs() < 0.001);
            r.t += 0.085;
            assert!(r.catch() > 0.99);
        }
    }

    #[test]
    fn helper_hides_before_cut_and_dust_never_follows_the_return_stroke() {
        for act in [Act::Peek, Act::Sweep] {
            let mut r = Routine::default();
            r.begin(act, 0.);
            r.t = act.duration() - 1. / 30.;
            let t = r.local_t();
            match act {
                Act::Peek => assert_eq!(Routine::peek(t), (0., 0., 0.)),
                Act::Sweep => assert_eq!(Routine::sweep(t), (0., 0.)),
                _ => unreachable!(),
            }
        }
        let mut trail = -1.;
        for tick in 0..(8 * 120) {
            let (mark, _) = Routine::brush(tick as f32 / 120.);
            assert!(mark >= trail);
            trail = mark;
        }
    }

    #[test]
    fn phone_reply_stays_above_the_helper() {
        let ctx = egui::Context::default();
        let pal = crate::w::palette("dark");
        let mut r = Routine::default();
        r.begin(Act::Phone, 0.);
        for size in [24., 32., 38., 51.] {
            let rect = Rect::from_center_size(pos2(80., 80.), Vec2::splat(size));
            let mut shared_frames = 0;
            for frame in 600..690 {
                r.t = frame as f32 / 60.;
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    let p = ui.painter();
                    r.paint_layer(p, rect, size, pal.logo, None, &pal);
                    r.paint_layer(p, rect, size, pal.logo, Some((rect, (size * 0.28) as u8)), &pal);
                });
                out.textures_delta.clear();
                let face = out.shapes.iter().find_map(|s| match &s.shape {
                    Shape::Rect(q) if q.fill == pal.helper.body => Some(q.rect),
                    _ => None,
                });
                let tip = out.shapes.iter().find_map(|s| match &s.shape {
                    Shape::Path(q) if q.fill == HEART_LINE => Some(s.shape.visual_bounding_rect().bottom()),
                    _ => None,
                });
                if let (Some(face), Some(tip)) = (face, tip) {
                    assert!(face.top() - tip >= 1., "size {size}, frame {frame}");
                    shared_frames += 1;
                }
            }
            assert!(shared_frames >= 20, "size {size}, frames {shared_frames}");
        }
    }

    #[test]
    fn two_full_page_turns_without_gaze_jumps() {
        let mut turns = 0;
        let mut lifted = false;
        let mut gaze = Routine::reading_gaze(0.);
        for tick in 1..(14 * 120) {
            let t = tick as f32 / 120.;
            let page = Routine::page_turn(t);
            let active = page > 0. && page < 1.;
            if active && !lifted {
                turns += 1;
            }
            lifted = active;
            let next = Routine::reading_gaze(t);
            assert!((gaze - next).length() < 0.15, "gaze jump at {t}");
            gaze = next;
        }
        assert_eq!(turns, 2);
    }

    #[test]
    fn turning_pages_have_no_off_canvas_vertices() {
        let ctx = egui::Context::default();
        let pal = crate::w::palette("dark");
        let mut r = Routine::default();
        r.begin(Act::Read, 0.);
        for size in [32., 51.] {
            let rect = Rect::from_center_size(pos2(80., 80.), Vec2::splat(size));
            let safe = rect.expand(size * 0.30);
            for frame in 0..(Act::Read.duration() * 60.) as usize {
                r.t = frame as f32 / 60.;
                if r.reach_phase(Act::Read) < 1. {
                    continue;
                }
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    r.paint_layer(
                        ui.painter(), rect, size, pal.logo, Some((rect, (size * 0.28) as u8)), &pal,
                    );
                });
                out.textures_delta.clear();
                for batch in ctx.tessellate(out.shapes, out.pixels_per_point) {
                    if let egui::epaint::Primitive::Mesh(mesh) = batch.primitive {
                        assert!(mesh.vertices.iter().all(|v| safe.contains(v.pos)), "{size} {}", r.t);
                    }
                }
            }
        }
    }

    #[test]
    fn fresh_clip_is_gated_before_and_after_a_clap() {
        let mut r = Routine::default();
        assert!(r.fresh_clip(5., Some(5.)));
        r.step(5., false, Some(5.), true, true, 0., 1, false, true);
        assert!(!r.fresh_clip(5.1, Some(5.)) && !r.fresh_clip(5.1, Some(5.1)));
        assert!(!r.fresh_clip(14., Some(13.)) && r.fresh_clip(14., Some(14.)));
        r.configure(crate::store::ScenePrefs { clap: false, ..Default::default() });
        assert!(!r.fresh_clip(15., Some(15.)));
    }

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
        let end = 18. + Act::Movie.duration() as f64;
        a.preview(end - 0.25, false);
        assert!(a.playing());
        a.preview(end + 0.01, false);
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
    fn interrupted_throw_always_lands_before_the_clapper_comes_out() {
        for (start, flight, hand) in Routine::THROWS {
            for progress in [0.04, 0.49, 0.51, 0.97] {
                let mut r = Routine::default();
                r.begin(Act::Ball, 10.);
                let clip = 10. + f64::from(Act::Ball.put_away() + start + flight * progress);
                let mut lowered = false;
                let mut last: Option<(f32, f32)> = None;
                for frame in 0..240 {
                    let now = clip + f64::from(frame) / 120.;
                    r.step(now, false, Some(clip), true, true, 0., 0, false, true);
                    if r.act == Some(Act::Clap) { break; }
                    assert_eq!(r.act, Some(Act::Ball));
                    let (x, y) = r.toss();
                    if let Some((old_x, old_y)) = last {
                        assert!((x - old_x).abs() < 0.03 && (y - old_y).abs() < 0.05);
                    }
                    last = Some((x, y));
                    if r.reach_phase(Act::Ball) < 0.99 {
                        assert!((x + hand).abs() < 0.001 && y.abs() < 0.001);
                        lowered = true;
                    }
                }
                assert!(lowered && r.act == Some(Act::Clap));
            }
        }
    }

    #[test]
    fn rapid_preview_changes_finish_the_last_visible_prop_once() {
        let mut r = Routine { turn: 7, ..Routine::default() };
        r.preview(0., true);
        r.preview(3., false);
        assert!(r.sleeping());
        r.preview(3., true);
        assert_eq!(r.act, Some(Act::Peek));
        assert_eq!(r.presentation().0.act, Some(Act::Blanket));
        assert_eq!(r.preview_shut(), 1.);
        r.preview(3.13, true);
        assert_eq!(r.act, Some(Act::Sweep));
        assert!((r.preview_shut() - 0.5).abs() < 0.001);
        r.preview(3.27, false);
        assert_eq!(r.presentation().0.act, Some(Act::Sweep));
        assert!(r.t < 0.02 && !r.settling());
    }

    #[test]
    fn a_clip_waking_a_sleeping_mascot_does_not_skip_the_next_entrance() {
        let mut r = Routine::default();
        r.step(40., false, None, true, true, 40., 0, true, true);
        r.step(44., false, None, true, true, 44., 0, true, true);
        for frame in 0..=32 {
            let now = 45. + f64::from(frame) / 120.;
            r.step(now, false, Some(45.), true, true, 0., 0, false, true);
            assert_eq!(r.act, Some(Act::Clap));
            assert!(r.t >= 0. && r.t < 0.01);
            assert_eq!(r.presentation().0.sleeping(), frame < 32);
        }
    }

    #[test]
    fn sleep_letters_start_with_the_nap_and_finish_with_the_blanket() {
        let mut r = Routine::default();
        for start in [41.3, 92.1, 2000.7] {
            r.step(start, false, None, true, true, 42., 0, true, true);
            assert_eq!(r.sleep_air(), Some((0., 1.)));
            r.step(start + 3., false, None, true, true, 45., 0, true, true);
            assert_eq!(r.sleep_air(), Some((3., 1.)));
            r.step(start + 3.01, false, None, true, true, 0., 0, false, true);
            r.step(start + 3.14, false, None, true, true, 0., 0, false, true);
            let (t, alpha) = r.sleep_air().unwrap();
            assert!((t - 3.13).abs() < 0.001 && (alpha - 0.5).abs() < 0.001);
            r.step(start + 3.32, false, None, true, true, 0., 0, false, true);
            assert_eq!(r.sleep_air(), None);
        }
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
        assert!(r.settling() && r.presentation().0.sleeping());
        r.step(45.13, false, None, true, true, 0., 0, false, true);
        assert!((r.presentation().1 - 0.5).abs() < 0.001);
        r.step(45.27, false, None, true, true, 0., 0, false, true);
        assert!(!r.settling() && !r.presentation().0.sleeping());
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
